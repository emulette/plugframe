//! A bar that shows a level.

use std::ops::RangeInclusive;
use std::time::Duration;

use egui::{
    AsIdSalt, IdSalt, Rect, Response, Role, Sense, Stroke, Ui, Vec2, Widget, WidgetInfo, lerp, vec2,
};

/// How fast the bar falls by default, in dB a second: over the default range in three seconds, slowly enough to read a
/// short peak and soon enough to follow the music.
const FALL: f32 = 20.0;

/// The bar's size by default, in points, standing.
const SIZE: Vec2 = vec2(12.0, 120.0);

/// The width of the peak's line, in points.
const PEAK_LINE: f32 = 2.0;

/// A bar that shows a level in dBFS: it rises to a higher one at once and falls to a lower one at an even speed, with a
/// line at the last peak where it is to hold one. What is above 0 dB, in a range that goes on there, is in the style's
/// colour for errors.
///
/// It takes the level as it is in each frame: of an atomic that the processor writes with each block's peak, or the
/// plain value of a read-only parameter (`EditorContext::plain`). It asks for frames of its own only while the bar or
/// the line moves; that the level changed is the editor's to say, with `EguiEditor::redraw_when`. An atomic that holds
/// a block's peak alone misses those of the blocks between two frames: a processor that raises it, and an editor that
/// takes it with a `swap` in `redraw_when`, miss none.
///
/// ```
/// use std::sync::atomic::{AtomicU32, Ordering};
/// use std::time::Duration;
///
/// use plugframe_ui::egui::Ui;
/// use plugframe_ui::widgets::LevelMeter;
///
/// /// `level` holds the bits of the last block's peak in dBFS.
/// fn output(ui: &mut Ui, level: &AtomicU32) {
///     let level_db = f32::from_bits(level.load(Ordering::Relaxed));
///     ui.add(
///         LevelMeter::new("output", level_db)
///             .with_range(-60.0..=6.0)
///             .with_peak_hold(Duration::from_secs(1)),
///     );
/// }
/// ```
#[must_use = "a widget is drawn with `Ui::add`"]
#[derive(Debug, Clone)]
pub struct LevelMeter {
    id: IdSalt,
    level_db: f32,
    range: RangeInclusive<f32>,
    fall: f32,
    peak_hold: Duration,
    horizontal: bool,
    size: Option<Vec2>,
}

/// What a meter shows, which egui's memory keeps from a frame to the next.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Shown {
    level: f32,
    peak: f32,
    /// When it was drawn, by egui's time in seconds, and whether the bar was falling.
    at: f64,
    falls: bool,
    /// When the bar left the peak.
    left_at: f64,
}

/// What a meter waits for to move on by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Next {
    /// The next frame.
    Frame,
    /// The end of the peak's hold, in as many seconds.
    HoldEnds(f64),
    /// Another level.
    Nothing,
}

impl LevelMeter {
    /// A standing meter from -60 to 0 dB, which shows `level_db`: −∞ and what is no number are its range's least. `id`
    /// tells it from the other meters in its `Ui`.
    pub fn new(id: impl AsIdSalt, level_db: f32) -> Self {
        Self {
            id: IdSalt::new(id),
            level_db,
            range: -60.0..=0.0,
            fall: FALL,
            peak_hold: Duration::ZERO,
            horizontal: false,
            size: None,
        }
    }

    /// The meter, from the least of `range` to its most, in dB. A range with an end that is not finite shows no level, as
    /// an empty one.
    pub fn with_range(mut self, range: RangeInclusive<f32>) -> Self {
        // No level is a part of an endless range, nor does one fall to its least.
        let is_finite = (range.end() - range.start()).is_finite();
        self.range = if is_finite { range } else { 0.0..=0.0 };
        self
    }

    /// The meter, falling by `db_per_second`, 20 by default. `f32::INFINITY` shows each level as it is, for one that
    /// falls already, as a worker may keep it.
    pub fn with_fall(mut self, db_per_second: f32) -> Self {
        self.fall = db_per_second;
        self
    }

    /// The meter, with a line that stands at a peak for `hold` once the bar left it, then falls as the bar does. There
    /// is none by default.
    pub fn with_peak_hold(mut self, hold: Duration) -> Self {
        self.peak_hold = hold;
        self
    }

    /// The meter, lying, its least at the left.
    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    /// The meter, `size` points large, whichever way it goes; 12 by 120 by default.
    pub fn with_size(mut self, size: Vec2) -> Self {
        self.size = Some(size);
        self
    }

    /// `level` within the range.
    fn within(&self, level: f32) -> f32 {
        let least = *self.range.start();
        if level.is_nan() {
            return least;
        }
        level.min(*self.range.end()).max(least)
    }

    /// What it shows at `now`, `before` being what it last did, and what it waits for.
    fn shown(&self, before: Option<Shown>, now: f64) -> (Shown, Next) {
        let given = self.within(self.level_db);
        let before = before.unwrap_or(Shown {
            level: given,
            peak: given,
            at: now,
            falls: false,
            left_at: now,
        });
        // A level that stood until this frame, which nothing was drawn for, starts to fall in it.
        let fell_for = if before.falls { now - before.at } else { 0.0 };
        let level = self.fallen(before.level, fell_for).max(given);
        let left_at = if before.level >= before.peak && !before.falls {
            now
        } else {
            before.left_at
        };
        let hold_ends = left_at + self.peak_hold.as_secs_f64();
        let peak = if now > hold_ends || self.peak_hold.is_zero() {
            self.fallen(before.peak, now - hold_ends.max(before.at))
        } else {
            self.within(before.peak)
        };
        let peak = peak.max(level);
        let can_fall = self.fall > 0.0;
        let shown = Shown {
            level,
            peak,
            at: now,
            falls: can_fall && level > given,
            left_at,
        };
        let next = if !can_fall || (!shown.falls && peak <= level) {
            Next::Nothing
        } else if shown.falls || now >= hold_ends {
            Next::Frame
        } else {
            Next::HoldEnds(hold_ends - now)
        };
        (shown, next)
    }

    /// Where the fall takes `level` in `seconds`.
    fn fallen(&self, level: f32, seconds: f64) -> f32 {
        // What falls at once has fallen after no time too, where ∞ times 0 is no number.
        if self.fall == f32::INFINITY {
            return *self.range.start();
        }
        self.within(level - self.fall.max(0.0) * seconds.max(0.0) as f32)
    }

    /// How far `level` is along the range, from 0 to 1.
    fn share(&self, level: f32) -> f32 {
        let (least, most) = (*self.range.start(), *self.range.end());
        if most > least {
            ((level - least) / (most - least)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The part of `bar` from `least` to `most`, in dB.
    fn part(&self, bar: Rect, least: f32, most: f32) -> Rect {
        let [from, to] = [least, most].map(|level| self.share(level));
        let mut part = bar;
        if self.horizontal {
            part.min.x = lerp(bar.left()..=bar.right(), from);
            part.max.x = lerp(bar.left()..=bar.right(), to);
        } else {
            part.min.y = lerp(bar.bottom()..=bar.top(), to);
            part.max.y = lerp(bar.bottom()..=bar.top(), from);
        }
        part
    }
}

impl Widget for LevelMeter {
    fn ui(self, ui: &mut Ui) -> Response {
        let size = self
            .size
            .unwrap_or(if self.horizontal { SIZE.yx() } else { SIZE });
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let id = ui.make_persistent_id(self.id);
        let now = ui.input(|input| input.time);
        let before = ui.data(|data| data.get_temp(id));
        let (shown, next) = self.shown(before, now);
        ui.data_mut(|data| data.insert_temp(id, shown));
        match next {
            Next::Frame => ui.ctx().request_repaint(),
            // A hold longer than a duration holds is for good.
            Next::HoldEnds(seconds) => {
                if let Ok(after) = Duration::try_from_secs_f64(seconds) {
                    ui.ctx().request_repaint_after(after);
                }
            }
            Next::Nothing => {}
        }
        response.widget_info(|| WidgetInfo {
            value: Some(f64::from(self.within(self.level_db))),
            ..WidgetInfo::new(Role::Meter)
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }

        let visuals = ui.visuals();
        let (fill, over) = (visuals.selection.bg_fill, visuals.error_fg_color);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);
        let least = *self.range.start();
        painter.rect_filled(self.part(rect, least, shown.level.min(0.0)), 0.0, fill);
        if shown.level > 0.0 {
            painter.rect_filled(self.part(rect, 0.0, shown.level), 0.0, over);
        }
        if shown.peak > shown.level {
            let colour = if shown.peak > 0.0 {
                over
            } else {
                visuals.text_color()
            };
            let line = Stroke::new(PEAK_LINE, colour);
            let at = self.part(rect, least, shown.peak);
            // Whole at the range's ends too.
            if self.horizontal {
                painter.vline(at.right() - PEAK_LINE / 2.0, rect.y_range(), line);
            } else {
                painter.hline(rect.x_range(), at.top() + PEAK_LINE / 2.0, line);
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A meter of `level` that falls by 10 dB a second and holds a peak for two.
    fn meter(level: f32) -> LevelMeter {
        LevelMeter::new("meter", level)
            .with_fall(10.0)
            .with_peak_hold(Duration::from_secs(2))
    }

    /// The level and the peak shown, and what it waits for, after each of `given`: when it is drawn, and the level.
    fn follow(given: &[(f64, f32)]) -> Vec<(f32, f32, Next)> {
        let mut before = None;
        let step = |&(now, level): &(f64, f32)| {
            let (shown, next) = meter(level).shown(before, now);
            before = Some(shown);
            (shown.level, shown.peak, next)
        };
        given.iter().map(step).collect()
    }

    #[test]
    fn it_rises_at_once_and_falls_evenly_the_peak_after_its_hold() {
        use Next::{Frame, HoldEnds, Nothing};
        let quiet = f32::NEG_INFINITY;
        let shown = follow(&[
            (0.0, -30.0),
            // The level stood for a while with nothing drawn: it falls from when it is lower.
            (5.0, -10.0),
            (9.0, -25.0),
            (9.5, -25.0),
            (10.5, -25.0),
            (11.0, -25.0),
            (12.0, -25.0),
            (12.5, -25.0),
            // A higher one takes the peak with it.
            (13.0, -5.0),
            (14.0, quiet),
            (24.0, quiet),
        ]);
        let expected = [
            (-30.0, -30.0, Nothing),
            (-10.0, -10.0, Nothing),
            (-10.0, -10.0, Frame),
            (-15.0, -10.0, Frame),
            (-25.0, -10.0, HoldEnds(0.5)),
            (-25.0, -10.0, Frame),
            (-25.0, -20.0, Frame),
            (-25.0, -25.0, Nothing),
            (-5.0, -5.0, Nothing),
            (-5.0, -5.0, Frame),
            (-60.0, -60.0, Nothing),
        ];
        assert_eq!(shown, expected);
    }

    #[test]
    fn a_level_that_falls_already_is_shown_as_it_is() {
        let meter = |level| LevelMeter::new("meter", level).with_fall(f32::INFINITY);
        let (loud, _) = meter(-3.0).shown(None, 0.0);
        let (shown, next) = meter(-40.0).shown(Some(loud), 0.0);
        assert_eq!(
            (shown.level, shown.peak, next),
            (-40.0, -40.0, Next::Nothing)
        );
    }

    #[test]
    fn no_level_or_range_gives_a_part_outside_the_bar() {
        let bar = Rect::from_min_size(egui::Pos2::ZERO, SIZE);
        for range in [
            -60.0..=6.0,
            0.0..=0.0,
            6.0..=-60.0,
            f32::NAN..=0.0,
            f32::NEG_INFINITY..=0.0,
            -60.0..=f32::INFINITY,
            f32::MIN..=f32::MAX,
        ] {
            for level in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -20.0] {
                let meter = meter(level).with_range(range.clone());
                let (shown, _) = meter.shown(None, 0.0);
                let part = meter.part(bar, *range.start(), shown.level);
                assert!(bar.contains_rect(part), "{level} in {range:?}: {part:?}");
            }
        }
        assert_eq!(meter(f32::NAN).shown(None, 0.0).0.level, -60.0);
        // A level falls no further than there is a least to fall to.
        let endless = |level| meter(level).with_range(f32::NEG_INFINITY..=0.0);
        let (loud, _) = endless(-3.0).shown(None, 0.0);
        let (_, next) = endless(f32::NEG_INFINITY).shown(Some(loud), 0.0);
        assert_eq!(next, Next::Nothing);
    }

    #[test]
    fn it_asks_for_frames_only_while_it_moves() {
        let egui = egui::Context::default();
        let delay = |time, level| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = egui.run_ui(input, |ui| {
                ui.add(LevelMeter::new("meter", level));
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        // egui's own first frames.
        for frame in 0..5 {
            delay(f64::from(frame), -10.0);
        }
        assert_eq!(delay(10.0, -10.0), Duration::MAX);
        assert_eq!(delay(11.0, -40.0), Duration::ZERO);
        assert_eq!(delay(12.0, -40.0), Duration::ZERO);
        // At the level, and with nothing left to move.
        delay(20.0, -40.0);
        assert_eq!(delay(21.0, -40.0), Duration::MAX);
    }
}
