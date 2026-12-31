//! A parameter as a plugin describes it: its id, names and unit, the range of its plain values, its default, how hosts
//! may automate it and, if the plugin wants, how its value reads as text. Hosts hold every parameter as a normalized
//! value from 0 to 1; the range maps it to the plain value the plugin and its text use, along its taper: a
//! frequency's or a time's control gives each doubling as much travel as the last.

use crate::parameters::Values;

/// The plain values a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Range {
    /// Any value from `min` to `max`, both finite, linearly.
    Linear {
        /// The lowest value.
        min: f64,
        /// The highest value.
        max: f64,
    },
    /// Any value from `min` to `max`, both finite and above 0, evenly in ratio: each doubling takes as much of the control, as a
    /// frequency's or a time's does.
    Logarithmic {
        /// The lowest value.
        min: f64,
        /// The highest value.
        max: f64,
    },
    /// Any value from `min` to `max`, both finite, the normalized value being the linear position raised to `factor`,
    /// finite and above 0: below 1 the low end takes more of the control, above 1 the high end does.
    Skewed {
        /// The lowest value.
        min: f64,
        /// The highest value.
        max: f64,
        /// The power the linear position is raised to.
        factor: f64,
    },
    /// The whole numbers from `min` to `max`.
    Steps {
        /// The lowest step.
        min: i32,
        /// The highest step.
        max: i32,
    },
    /// Off (0) or on (1).
    Toggle,
    /// One of the choices, by index, shown by its label.
    Choice(&'static [&'static str]),
    /// One of the choices, by index, shown by its label, in a range of `slots` values, so that choices added later in
    /// the slots left move no saved value or automation of the earlier ones: a value is `index / (slots - 1)` of the
    /// way. VST3, CLAP and AAX hosts, which save normalized values, get it as steps, not a list, and a value a host
    /// sets in a slot left reads as the last choice: a host that lists a parameter's steps lists the last choice again
    /// for each slot left. AU hosts save plain values, which slots keep no more in place, so an AU lists the choices
    /// alone, as a choice's. Fewer slots than choices, or no choice, do not build.
    SlottedChoice {
        /// The choices' labels, in the order of their values.
        labels: &'static [&'static str],
        /// How many values the range has, the choices' and those left for later ones.
        slots: u32,
    },
    /// Any value along a taper of the plugin's own: functions or segments of their own scales, −∞ at the least, and a
    /// value of its own name at the most.
    Tapered(Taper),
}

/// A taper of a plugin's own from a least to a most plain value, as `Range::Tapered` takes it: a pair of functions
/// between the normalized value and the plain one, or segments of the control, each linear or logarithmic. Made with
/// [`Taper::new`] or [`Taper::from_segments`], and the `with_*` builders.
///
/// With `with_negative_infinity`, the least value is −∞ (`f64::NEG_INFINITY`), at normalized 0: a level that falls to
/// silence. A plain value at or below the least is −∞, as the processor reads it, and the formats that take plain
/// values give their hosts the least for it. With `with_top_label`, the most value reads as a name of its own, as
/// "Auto" or "Brickwall" at a control's end.
///
/// Two tapers of functions are equal where their functions are at the same addresses, as copies of one taper are; two
/// made apart from the same functions may not be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taper {
    min: f64,
    max: f64,
    map: Map,
    negative_infinity: bool,
    top_label: Option<&'static str>,
}

/// How a taper maps the normalized value to the plain one. Two maps of functions are the same where their functions
/// are at the same addresses: one function may have more than one, so that copies of one taper are equal, and tapers
/// made apart may not be.
#[derive(Debug, Clone, Copy)]
enum Map {
    /// The plugin's functions: the plain value of a normalized one, and the normalized value of a plain one.
    Functions {
        plain: fn(f64) -> f64,
        normalized: fn(f64) -> f64,
    },
    /// Segments of the control, in order.
    Segments(&'static [Segment]),
}

impl PartialEq for Map {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Map::Functions { plain, normalized },
                Map::Functions {
                    plain: other_plain,
                    normalized: other_normalized,
                },
            ) => {
                std::ptr::fn_addr_eq(*plain, *other_plain)
                    && std::ptr::fn_addr_eq(*normalized, *other_normalized)
            }
            (Map::Segments(segments), Map::Segments(others)) => segments == others,
            _ => false,
        }
    }
}

/// A segment of a taper's control: from where the last ended (0 for the first) to the normalized value `until`, the
/// plain values from `from` to `to`, linearly or evenly in ratio, or the one value `from` where `to` is the same, as a
/// discrete value at the control's end. Made with `linear` or `logarithmic`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    until: f64,
    from: f64,
    to: f64,
    logarithmic: bool,
}

impl Segment {
    /// A segment ending at the normalized value `until`, its plain values from `from` to `to`, linearly.
    pub const fn linear(until: f64, from: f64, to: f64) -> Self {
        Self {
            until,
            from,
            to,
            logarithmic: false,
        }
    }

    /// A segment ending at the normalized value `until`, its plain values from `from` to `to`, both above 0, evenly
    /// in ratio, as a frequency's.
    pub const fn logarithmic(until: f64, from: f64, to: f64) -> Self {
        Self {
            until,
            from,
            to,
            logarithmic: true,
        }
    }

    /// The plain value `along` the segment, from 0 at its start to 1 at its end; its ends exactly at 0 and 1.
    fn plain(&self, along: f64) -> f64 {
        if along <= 0.0 {
            self.from
        } else if along >= 1.0 {
            self.to
        } else if self.logarithmic {
            self.from * (self.to / self.from).powf(along)
        } else {
            self.from + along * (self.to - self.from)
        }
    }

    /// How far along the segment `plain` is, from 0 at its start to 1 at its end; its end, for a segment of one value.
    fn along(&self, plain: f64) -> f64 {
        if self.from == self.to {
            1.0
        } else if self.logarithmic {
            (plain / self.from).ln() / (self.to / self.from).ln()
        } else {
            (plain - self.from) / (self.to - self.from)
        }
    }
}

impl Taper {
    /// A taper from `min` to `max`, both finite and `min` below `max`, as the plugin's build checks, the plain value
    /// of a normalized one `plain(normalized)` and the normalized value of a plain one `normalized(plain)`, each the
    /// other's inverse and rising with its argument. The plain values are kept from `min` to `max`, and the normalized
    /// ones from 0 to 1, whatever the functions give.
    pub const fn new(
        min: f64,
        max: f64,
        plain: fn(f64) -> f64,
        normalized: fn(f64) -> f64,
    ) -> Self {
        Self {
            min,
            max,
            map: Map::Functions { plain, normalized },
            negative_infinity: false,
            top_label: None,
        }
    }

    /// A taper of `segments`, in order, from the first's start to the last's end. Each ends past the last, the last at
    /// 1, and starts at or above where the last ended; its values rise or hold one value, and a logarithmic one's are
    /// above 0. A value between two segments, where the second starts above where the first ended, is taken as the
    /// first's end. The plugin's build checks this.
    pub const fn from_segments(segments: &'static [Segment]) -> Self {
        let (min, max) = match segments {
            [first, .., last] => (first.from, last.to),
            [only] => (only.from, only.to),
            [] => (0.0, 0.0),
        };
        Self {
            min,
            max,
            map: Map::Segments(segments),
            negative_infinity: false,
            top_label: None,
        }
    }

    /// The taper, its least value −∞. A processor that smooths the value smooths its gain, or another value of finite
    /// numbers: a ramp to or from −∞ has no values between, and `Smoothed` jumps to and from it at once.
    pub const fn with_negative_infinity(mut self) -> Self {
        self.negative_infinity = true;
        self
    }

    /// The taper, its most value reading as `label`. CLAP and AAX hosts show it without the unit; VST3 and AU hosts
    /// show the unit beside it, as beside every value.
    pub const fn with_top_label(mut self, label: &'static str) -> Self {
        self.top_label = Some(label);
        self
    }

    /// The least plain value the formats give their hosts, −∞'s with `with_negative_infinity`.
    pub const fn min(&self) -> f64 {
        self.min
    }

    /// The most plain value.
    pub const fn max(&self) -> f64 {
        self.max
    }

    /// Whether the least value is −∞.
    pub const fn has_negative_infinity(&self) -> bool {
        self.negative_infinity
    }

    /// The name the most value reads as; `None` for its number.
    pub const fn top_label(&self) -> Option<&str> {
        self.top_label
    }

    /// Whether the taper maps its values: its least below its most, both finite, and its segments as
    /// [`Taper::from_segments`] says.
    pub(crate) const fn maps(&self) -> bool {
        if !(self.min.is_finite() && self.max.is_finite() && self.min < self.max) {
            return false;
        }
        let Map::Segments(segments) = self.map else {
            return true;
        };
        let (mut start, mut reached) = (0.0, self.min);
        let mut index = 0;
        while index < segments.len() {
            let segment = &segments[index];
            let rises =
                segment.from.is_finite() && segment.to.is_finite() && segment.from <= segment.to;
            let positive = !segment.logarithmic || segment.from > 0.0;
            if !(rises && positive && segment.until > start && segment.from >= reached) {
                return false;
            }
            (start, reached) = (segment.until, segment.to);
            index += 1;
        }
        start == 1.0
    }

    /// Whether `plain` is −∞ on the taper: at or below the least of one that has it, or the least as `f32` holds it,
    /// which AU and AAX hosts, keeping values in `f32`, give back for it.
    fn at_negative_infinity(&self, plain: f64) -> bool {
        self.negative_infinity && (plain <= self.min || plain == f64::from(self.min as f32))
    }

    /// Whether `plain` is the most: at or above it, or the most as `f32` holds it, which AU and AAX hosts, keeping
    /// values in `f32`, give back for it.
    fn at_most(&self, plain: f64) -> bool {
        plain >= self.max || plain == f64::from(self.max as f32)
    }

    /// The plain value of `normalized`, from 0 to 1.
    fn plain(&self, normalized: f64) -> f64 {
        let plain = match self.map {
            Map::Functions { plain, .. } => plain(normalized),
            Map::Segments(segments) => {
                let mut start = 0.0;
                let mut plain = self.max;
                for segment in segments {
                    if normalized <= segment.until {
                        plain = segment.plain((normalized - start) / (segment.until - start));
                        break;
                    }
                    start = segment.until;
                }
                plain
            }
        };
        let plain = if plain.is_nan() {
            self.min
        } else {
            plain.clamp(self.min, self.max)
        };
        if (normalized <= 0.0 && self.negative_infinity) || self.at_negative_infinity(plain) {
            f64::NEG_INFINITY
        } else {
            plain
        }
    }

    /// The normalized value of `plain`, from the least to the most.
    fn normalized(&self, plain: f64) -> f64 {
        if self.at_most(plain) {
            return 1.0;
        }
        let normalized = match self.map {
            Map::Functions { normalized, .. } => normalized(plain),
            Map::Segments(segments) => {
                let mut start = 0.0;
                let mut normalized = 1.0;
                for segment in segments {
                    if plain < segment.from {
                        normalized = start;
                        break;
                    }
                    if plain == segment.to {
                        normalized = segment.until;
                        break;
                    }
                    if plain < segment.to {
                        normalized = start + segment.along(plain) * (segment.until - start);
                        break;
                    }
                    start = segment.until;
                }
                normalized
            }
        };
        if normalized.is_nan() {
            0.0
        } else {
            normalized.clamp(0.0, 1.0)
        }
    }
}

/// How hosts may automate a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Automation {
    /// Hosts may automate the parameter.
    Automatable,
    /// Hosts do not automate the parameter; the user and the editor still change it.
    NotAutomatable,
    /// The parameter changes the plugin's latency: hosts do not automate it, and a change of it tells the host the
    /// latency again.
    ChangesLatency,
}

impl Automation {
    /// That of a parameter no host sets: not automatable, but one that changes the latency stays so, for the check to
    /// refuse.
    const fn without_host(self) -> Self {
        match self {
            Self::ChangesLatency => Self::ChangesLatency,
            Self::Automatable | Self::NotAutomatable => Self::NotAutomatable,
        }
    }
}

/// How the ring of lights around a control surface's knob shows a parameter's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ring {
    /// A dot at the value.
    Dot,
    /// From the centre of the knob's travel out to the value, as the boost or cut of a gain whose 0 dB is there.
    BoostCut,
    /// From where the knob's travel starts up to the value, as a level's or a mix's.
    Wrap,
    /// From the centre to both sides alike, as a stereo width's or a filter's Q.
    Spread,
}

/// What a parameter does that a host may find it by, to set it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Function {
    /// The switch to a mode of lower latency: VST3's `LowLatencyMode`, which Cubase and Nuendo turn on while they
    /// record with Constrain Delay Compensation, and off after; a plugin without it is left as it is. The parameter is a
    /// `Range::Toggle` with `Automation::ChangesLatency`, on for the lower latency, or the build fails. plugframe keeps
    /// it in presets, as any parameter: a mode for recording rather than for the sound is left out with
    /// `excluded_from_presets`.
    LowLatencyMode,
    /// How far the plugin turns the sound down now: VST3's `Comp:GainReduction`, for a host that shows it beside the
    /// plugin. The parameter is read-only (`Parameter::read_only`), in decibels of gain, at most 0: 0 for none, -6 for
    /// 6 dB down; the build fails for one that is not read-only or whose range goes above 0. A host's own meter of it, as
    /// Pro Tools' and REAPER's, shows `Plugin::GAIN_REDUCTION_METER`'s instead.
    GainReduction,
    /// How much of the output is the processed sound: VST3's `DryWetMix`, from the input alone at normalized 0 to the
    /// processed sound alone at 1. The build fails for a read-only parameter, as for each of the functions below.
    DryWetMix,
    /// The switch that has the plugin set its other parameters at random: VST3's `Randomize`. The parameter is a
    /// `Range::Toggle`, or the build fails: a host turns it on, and the plugin then changes the others and turns it off
    /// again, as through its `ParameterEdits`.
    Randomize,
    /// A panner's position from left, normalized 0, to right, 1: VST3's `PanPosCenterX`.
    PannerX,
    /// A panner's position from front, normalized 0, to rear, 1: VST3's `PanPosCenterY`. `Parameter::reversed` gives a
    /// range whose most value is the front that direction.
    PannerY,
    /// A panner's position from bottom, normalized 0, to top, 1: VST3's `PanPosCenterZ`.
    PannerZ,
    /// The switch that takes the plugin's equalizer out, on for out: the button control surfaces have for it, in AAX. The
    /// parameter is a `Range::Toggle`, automatable, or the build fails. Pro Tools lists the plugin under EQ too, besides
    /// the category its manifest gives.
    EqualizerBypass,
    /// The switch that takes the plugin's dynamics out, on for out, as `EqualizerBypass` its equalizer: Pro Tools lists
    /// the plugin under Dynamics too.
    DynamicsBypass,
}

/// How a parameter's plain value reads as text, without its unit; the plugin's own in place of plugframe's.
pub(crate) type Format = fn(f64) -> String;
/// The plain value of text a user types, without the unit; `None` if it is not one. The plugin's own in place of
/// plugframe's.
pub(crate) type Parse = fn(&str) -> Option<f64>;
/// `Format` reading the plugin's other parameters' values besides.
pub(crate) type FormatOf = fn(f64, &Values<'_>) -> String;
/// `Parse` reading the plugin's other parameters' values besides.
pub(crate) type ParseOf = fn(&str, &Values<'_>) -> Option<f64>;

/// The plugin's own text and parse of a parameter's values, in place of plugframe's.
#[derive(Debug, Clone, Copy)]
pub(crate) enum OwnText {
    /// Of the value alone (`Parameter::with_text`).
    Alone(Format, Parse),
    /// Of the value and the other parameters' values (`Parameter::with_text_of`).
    Of(FormatOf, ParseOf),
}

/// A parameter of the plugin. Made with `new` and the `with_*` builders, and read with the accessor of each property's
/// name, all but the plugin's own text and parse; a property that is or is not, as `read_only`, reads as `is_read_only`.
#[derive(Debug, Clone, Copy)]
pub struct Parameter {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) short_name: &'static str,
    pub(crate) unit: &'static str,
    pub(crate) range: Range,
    pub(crate) default: f64,
    pub(crate) automation: Automation,
    pub(crate) decimals: usize,
    pub(crate) own_text: Option<OwnText>,
    pub(crate) modulatable: bool,
    pub(crate) in_presets: bool,
    pub(crate) for_experts: bool,
    pub(crate) dependents: Option<&'static [&'static str]>,
    pub(crate) read_only: bool,
    pub(crate) hidden: bool,
    pub(crate) wrapping: bool,
    pub(crate) interval: Option<f64>,
    pub(crate) reversed: bool,
    pub(crate) ring: Option<Ring>,
    pub(crate) group: &'static str,
    pub(crate) function: Option<Function>,
}

/// The most steps a continuous parameter's control surface knob takes, the most the AAX Validator accepts, and the
/// decimals past which more would only reach it.
const SURFACE_STEPS: u32 = 2_048;
const SURFACE_DECIMALS: usize = 4;
/// How many units in the last place on each side `normalized` looks for the value that gives a plain value back.
/// Measured on ranges between 1e-6 and 1e6, skews by a factor up to 8 need at most 14 and the other ranges 3; of a skew
/// by 10 or more, a few values near the least need more, up to 25 by 20, and are not found.
const ROUND_TRIP_STEPS: usize = 16;
/// How far from a whole count, relative to it, a range's count of intervals is taken as whole: well above what the
/// division of two rounded decimals is off, as 3.6 by 0.1, and well below any part of an interval meant.
const WHOLE_INTERVALS: f64 = 1e-9;
/// The decimals the text of a continuous value shows unless `with_decimals` says otherwise.
pub(crate) const DEFAULT_DECIMALS: usize = 1;
const ON: &str = "On";
const OFF: &str = "Off";
/// −∞ as plugframe writes it, and as it reads it besides `NEGATIVE_INFINITY_SIGN`.
const NEGATIVE_INFINITY: &str = "-inf";
const NEGATIVE_INFINITY_SIGN: &str = "-∞";
const MINUS_SIGN: char = '−';
/// The numeric ids hosts give their own parameters start at 2^31 in VST3; a plugin's stay below.
const ID_MASK: u32 = 0x7FFF_FFFF;
const FNV_OFFSET: u32 = 0x811C_9DC5;
const FNV_PRIME: u32 = 0x0100_0193;

/// The numeric id of a parameter whose id is `id`: its FNV-1a hash, below 2^31.
pub(crate) const fn numeric_id_of(id: &str) -> u32 {
    // A plugin's build hashes every id, and the compiler limits the steps it takes: a slice pattern and a product
    // widened to 64 bits, which cannot overflow, take fewer than indexing and `wrapping_mul`, for the same hash.
    let mut bytes = id.as_bytes();
    let mut hash = FNV_OFFSET;
    while let [byte, rest @ ..] = bytes {
        hash = ((hash ^ *byte as u32) as u64 * FNV_PRIME as u64) as u32;
        bytes = rest;
    }
    hash & ID_MASK
}

impl Parameter {
    /// A parameter named `name`, automatable, without unit, showing one decimal.
    pub const fn new(id: &'static str, name: &'static str, range: Range, default: f64) -> Self {
        Self {
            id,
            name,
            short_name: name,
            unit: "",
            range,
            default,
            automation: Automation::Automatable,
            decimals: DEFAULT_DECIMALS,
            own_text: None,
            modulatable: false,
            in_presets: true,
            for_experts: false,
            dependents: None,
            read_only: false,
            hidden: false,
            wrapping: false,
            interval: None,
            reversed: false,
            ring: None,
            group: "",
            function: None,
        }
    }

    /// Leaves the parameter out of presets, the host's and the factory's, as a setting of the view rather than of the
    /// sound is; a project's state still holds it.
    pub const fn excluded_from_presets(self) -> Self {
        Self {
            in_presets: false,
            ..self
        }
    }

    /// A value the plugin shows its hosts, as a gain reduction or a tempo it found: hosts read it, and neither they nor
    /// the editor set it, and no state or preset holds it. The processor sets it with `Block::show`; until then it is
    /// at its default. It is not automatable, and one that is modulatable, given `Automation` again, or named by a
    /// factory preset does not build.
    ///
    /// VST3 and CLAP hosts are given the value after each block that changed it, and AU hosts read it as they ask. AAX
    /// has no parameter a host only reads, and Pro Tools would automate and save one: it is not among the parameters
    /// there, where `Plugin::METERS` shows levels. cargo-plugframe's README says which of clap-validator's tests fail a
    /// plugin whose value follows the sound.
    pub const fn read_only(self) -> Self {
        Self {
            read_only: true,
            automation: self.automation.without_host(),
            in_presets: false,
            ..self
        }
    }

    /// The plugin's own: hosts neither show nor set it. Its editor, a preset and a state do, as any parameter. It is not
    /// automatable, and one that is modulatable, read-only, given `Automation` again or a function (`with_function`) does
    /// not build.
    ///
    /// AU and AAX hosts are not told of it, and VST3 and CLAP ones that it is hidden and theirs to read alone. An edit of
    /// it, the editor's or one of the plugin's `ParameterEdits`, is none to the host, which records no automation and no
    /// undo of it: as the edit ends, the host is told that the plugin's state changed (`Notice::State`).
    pub const fn hidden(self) -> Self {
        Self {
            hidden: true,
            automation: self.automation.without_host(),
            ..self
        }
    }

    /// Set apart for expert users: AU hosts that show a simpler view leave it out there
    /// (`kAudioUnitParameterFlag_ExpertMode`). The other formats have nothing like it.
    pub const fn for_experts(self) -> Self {
        Self {
            for_experts: true,
            ..self
        }
    }

    /// The other parameters, by their ids, that change as this one does, as those a macro moves: AU hosts read them
    /// again when it changes. The plugin still changes them itself, as with [`ParameterEdits`](crate::ParameterEdits).
    /// The other formats have nothing like it.
    ///
    /// The build fails for an empty list, an id of no parameter, one listed twice, the parameter's own, and that of a
    /// hidden parameter, which hosts are not told of.
    pub const fn with_dependents(self, ids: &'static [&'static str]) -> Self {
        Self {
            dependents: Some(ids),
            ..self
        }
    }

    /// Its most value lies next to its least, as an angle's or a phase's: a host's control, a surface's knob say, may
    /// turn on past an end to the other. VST3, CLAP and AAX hosts are told so; AU has no word for it. Its range is one
    /// from a least to a most, continuous or in steps: the build fails for a toggle or a choice, and for a taper with
    /// −∞ or a top label.
    pub const fn wrapping(self) -> Self {
        Self {
            wrapping: true,
            ..self
        }
    }

    /// Its plain values fall on multiples of `interval` from the least, as a gain's on each 0.5 dB, the most among them
    /// though it be none. The processor, the text and the editor have the rounded values alone. A taper's −∞ and its
    /// top label's value are none that another is rounded to.
    ///
    /// For a continuous range: the build fails for steps, a toggle or a choice, for an interval that is not finite, above
    /// 0 and at most as wide as the range, and for a default that is none of the values. Hosts are given a continuous
    /// parameter still, so that one given an interval in a later version keeps its automation: VST3's steps are as far
    /// from each other along the control, as only a linear range's intervals are, and a host may show many as a long
    /// list.
    pub const fn with_interval(self, interval: f64) -> Self {
        Self {
            interval: Some(interval),
            ..self
        }
    }

    /// Its control runs from the most value to the least, as a threshold's that lowers as it is turned up: normalized 0
    /// is the most value and 1 the least. The build fails for a toggle or a choice.
    ///
    /// VST3 and AAX hosts, which take normalized values, show and automate it so, and an editor's slider follows them.
    /// CLAP and AU hosts take plain values, whose least is to be below the most, and get the range as it is. A released
    /// parameter that is given this turns the automation that VST3 and AAX sessions hold around.
    pub const fn reversed(self) -> Self {
        Self {
            reversed: true,
            ..self
        }
    }

    /// Shows the value on the ring of lights around a control surface's knob as `ring` says. AAX alone has a word for it;
    /// without it Pro Tools' surfaces show a dot.
    pub const fn with_ring(self, ring: Ring) -> Self {
        Self {
            ring: Some(ring),
            ..self
        }
    }

    /// Lists the parameter in the group named `group` in hosts that group parameters: a VST3 unit, a CLAP module, an
    /// Audio Unit clump. Parameters of one group need not be next to each other.
    ///
    /// `group` may be a path, its steps apart by `/`: a parameter of `EQ/Low` is in Low, within EQ, in VST3 and CLAP
    /// hosts, whether another parameter is in EQ itself or not. AU's clumps are not within each other: a host has one
    /// named `EQ/Low`. An empty step, as in `EQ//Low` or `/Low`, fails the build.
    pub const fn with_group(self, group: &'static str) -> Self {
        Self { group, ..self }
    }

    /// Lets hosts find the parameter by `function`, which no other parameter of the plugin has, or the build fails.
    pub const fn with_function(self, function: Function) -> Self {
        Self {
            function: Some(function),
            ..self
        }
    }

    /// Gives the parameter `short_name` where hosts have little room, in place of its name: VST3 hosts as its short title,
    /// AAX hosts on control surfaces, and AU hosts that ask for a name in fewer characters than its name has, cut to as
    /// many as they ask for. CLAP has the name alone.
    pub const fn with_short_name(self, short_name: &'static str) -> Self {
        Self { short_name, ..self }
    }

    /// Shows `unit` after the value, as `dB`.
    ///
    /// AU hosts know `Hz`, `dB`, `ms`, `s` and `%` by themselves, and may write such a value as they write their own.
    /// They are told a unit as one of these where that loses nothing of the text: not with a text of the parameter's own
    /// (`with_text`, `with_text_of`), with other decimals than one (`with_decimals`), or for a taper with −∞ or a top
    /// label. Any other unit they show as it is given.
    pub const fn with_unit(self, unit: &'static str) -> Self {
        Self { unit, ..self }
    }

    /// Lets a CLAP host modulate the parameter (`CLAP_PARAM_IS_MODULATABLE`): add an amount to its value, in plain units,
    /// as a modulator does, without changing the value itself. The processor's blocks read the value with the amount
    /// added (`Block::plain`, `normalized`, `value`), within the range and on its steps, and `Block::unmodulated` reads
    /// it without; a block splits at a modulation within it as at a change. The amount goes back to 0 as processing is
    /// set up and after a state is taken back; a reset, as a CLAP host's sleep or its `reset` brings, keeps it. A modulatable parameter may change often, so read it in
    /// each block, through `Smoothed` where it moves the sound. The other formats have no modulation. A parameter
    /// that changes the latency (`Automation::ChangesLatency`) does not build modulatable.
    pub const fn with_modulation(self) -> Self {
        Self {
            modulatable: true,
            ..self
        }
    }

    /// Lets hosts automate the parameter as `automation` says, in place of automatable.
    pub const fn with_automation(self, automation: Automation) -> Self {
        Self { automation, ..self }
    }

    /// Shows `decimals` decimals in the text of a continuous value, in place of one.
    pub const fn with_decimals(self, decimals: usize) -> Self {
        Self { decimals, ..self }
    }

    /// Reads values as `format` writes them and typed text as `parse` reads it, both without the unit, in place of
    /// plugframe's; values and parsed text are still clamped to the range and snapped to its steps.
    /// [`text`](crate::text) has pairs for the common ones, as a frequency, a pan or a note, which have the unit in the
    /// text.
    pub const fn with_text(self, format: Format, parse: Parse) -> Self {
        Self {
            own_text: Some(OwnText::Alone(format, parse)),
            ..self
        }
    }

    /// Reads values as `format` writes them and typed text as `parse` reads it, both without the unit, as `with_text`
    /// does, each given the plugin's other parameter values too (`Values`): for a parameter whose meaning or unit
    /// follows another's, as a drive that reads in decibels of gain or of reduction as a choice says. Leave its unit
    /// empty and put the unit in the text where it changes.
    ///
    /// The formats ask for a value's text with the values the parameters have as they ask: a host shows a past point of
    /// an automation lane with the other parameters' values now, and may not ask again when another parameter
    /// changes, keeping the text it showed until the parameter itself changes. Where no values are given
    /// (`text`, `parse`), the other parameters are at their defaults.
    pub const fn with_text_of(self, format: FormatOf, parse: ParseOf) -> Self {
        Self {
            own_text: Some(OwnText::Of(format, parse)),
            ..self
        }
    }

    /// The id sessions save the parameter by, which never changes. Its hash is the parameter's numeric id in VST3, CLAP
    /// and AU.
    pub const fn id(&self) -> &'static str {
        self.id
    }

    /// The name hosts show.
    pub const fn name(&self) -> &str {
        self.name
    }

    /// The name where hosts have little room: the name, unless `with_short_name` gave another.
    pub const fn short_name(&self) -> &str {
        self.short_name
    }

    /// The unit shown after the value, as `dB`; empty for none.
    pub const fn unit(&self) -> &str {
        self.unit
    }

    /// The plain values it takes.
    pub const fn range(&self) -> Range {
        self.range
    }

    /// The plain value a new instance starts at.
    pub const fn default(&self) -> f64 {
        self.default
    }

    /// How hosts may automate it.
    pub const fn automation(&self) -> Automation {
        self.automation
    }

    /// How many decimals the text of a continuous value shows.
    pub const fn decimals(&self) -> usize {
        self.decimals
    }

    /// Whether hosts and the editor only read it (`read_only`).
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Whether it is the plugin's own, which hosts neither show nor set (`hidden`).
    pub const fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Whether its most value lies next to its least (`wrapping`).
    pub const fn is_wrapping(&self) -> bool {
        self.wrapping
    }

    /// What its plain values are multiples of, from the least (`with_interval`); `None` for none.
    pub const fn interval(&self) -> Option<f64> {
        self.interval
    }

    /// Whether normalized 0 is the most value (`reversed`).
    pub const fn is_reversed(&self) -> bool {
        self.reversed
    }

    /// How a control surface's ring of lights shows it (`with_ring`); `None` where that is left to the surface.
    pub const fn ring(&self) -> Option<Ring> {
        self.ring
    }

    /// Whether hosts set it: neither a read-only parameter nor a hidden one.
    pub(crate) const fn is_the_hosts(&self) -> bool {
        !self.read_only && !self.hidden
    }

    /// Whether presets hold it: a project's state holds every parameter but a read-only one.
    pub const fn in_presets(&self) -> bool {
        self.in_presets
    }

    /// Whether it is set apart for expert users (`for_experts`).
    pub const fn is_for_experts(&self) -> bool {
        self.for_experts
    }

    /// The ids of the parameters that change as it does (`with_dependents`); empty for none.
    pub const fn dependents(&self) -> &'static [&'static str] {
        match self.dependents {
            Some(ids) => ids,
            None => &[],
        }
    }

    /// The group hosts list it in, as `EQ`; empty for none, at the top level.
    pub const fn group(&self) -> &str {
        self.group
    }

    /// What hosts may find it by; `None` by default.
    pub const fn function(&self) -> Option<Function> {
        self.function
    }

    /// The parameter's numeric id in VST3, CLAP and AU: the FNV-1a hash of its id, below 2^31.
    pub const fn numeric_id(&self) -> u32 {
        numeric_id_of(self.id)
    }

    /// How many steps there are from the least value to the most: 0 for a continuous one.
    pub fn step_count(&self) -> u32 {
        match self.range {
            Range::Linear { .. }
            | Range::Logarithmic { .. }
            | Range::Skewed { .. }
            | Range::Tapered(_) => 0,
            Range::Steps { min, max } => max.abs_diff(min),
            Range::Toggle => 1,
            Range::Choice(labels) => labels.len().saturating_sub(1) as u32,
            Range::SlottedChoice { slots, .. } => slots.saturating_sub(1),
        }
    }

    /// How many steps a control surface's knob takes over the whole range, at most 2,048: a stepped parameter's steps,
    /// one with an interval's intervals (`with_interval`), and another continuous one's range counted in its text's
    /// last decimal, no finer than the fourth, from 1 (a gain from -24 to 12 dB at one decimal takes 360). A stepped
    /// parameter of more steps keeps its whole values; the knob moves over more than one a step.
    pub fn surface_steps(&self) -> u32 {
        match self.range {
            Range::Linear { min, max }
            | Range::Logarithmic { min, max }
            | Range::Skewed { min, max, .. }
            | Range::Tapered(Taper { min, max, .. }) => {
                let steps = match self.interval {
                    Some(interval) => intervals(min, max, interval),
                    None => (max - min) * 10f64.powi(self.decimals.min(SURFACE_DECIMALS) as i32),
                };
                steps.round().clamp(1.0, f64::from(SURFACE_STEPS)) as u32
            }
            _ => self.step_count().min(SURFACE_STEPS),
        }
    }

    /// The labels of a choice's choices, by index: `None` for a range of another kind. A slotted choice's are its
    /// choices alone, without the slots left for later ones, which `bounds` and `step_count` count.
    pub const fn choices(&self) -> Option<&'static [&'static str]> {
        match self.range {
            Range::Choice(labels) | Range::SlottedChoice { labels, .. } => Some(labels),
            _ => None,
        }
    }

    /// The least and the most plain value, as the formats give them to their hosts: a taper's least at or below which
    /// its values are −∞, for one that has it.
    pub fn bounds(&self) -> (f64, f64) {
        match self.range {
            Range::Linear { min, max }
            | Range::Logarithmic { min, max }
            | Range::Skewed { min, max, .. }
            | Range::Tapered(Taper { min, max, .. }) => (min, max),
            Range::Steps { min, max } => (f64::from(min), f64::from(max)),
            Range::Toggle | Range::Choice(_) | Range::SlottedChoice { .. } => {
                (0.0, f64::from(self.step_count()))
            }
        }
    }

    /// The plain value of `normalized`, which is clamped from 0 to 1, from the least to the most, or from the most to the
    /// least of a reversed parameter; a stepped parameter's is its nearest step, one with an interval's its nearest
    /// multiple, and a taper's that has −∞ `f64::NEG_INFINITY` at its least.
    pub fn plain(&self, normalized: f64) -> f64 {
        // Not a number reads as the least value.
        let along = if normalized.is_nan() {
            0.0
        } else if self.reversed {
            1.0 - normalized.clamp(0.0, 1.0)
        } else {
            normalized.clamp(0.0, 1.0)
        };
        self.plain_along(along)
    }

    /// The plain value `along` the range, from 0 at the least to 1 at the most.
    fn plain_along(&self, along: f64) -> f64 {
        let along = along.clamp(0.0, 1.0);
        let (min, max) = self.bounds();
        // Rounding can take a sum or a product a few units in the last place past the most.
        match self.range {
            Range::Logarithmic { .. } => self.spaced((min * (max / min).powf(along)).min(max)),
            Range::Skewed { factor, .. } => {
                self.spaced((min + (max - min) * along.powf(factor.recip())).min(max))
            }
            Range::Linear { .. } => self.spaced((min + along * (max - min)).min(max)),
            Range::Tapered(taper) => self.spaced(taper.plain(along)),
            Range::Steps { .. } | Range::Toggle | Range::Choice(_) => {
                (min + along * (max - min)).round()
            }
            Range::SlottedChoice { labels, .. } => {
                (min + along * (max - min)).round().min(last_choice(labels))
            }
        }
    }

    /// `plain`, a value of the continuous range, at the nearest multiple of the interval from the least, or at the most
    /// where that is nearer; as it is without an interval. −∞ and a top label's value stay, and no other becomes one.
    fn spaced(&self, plain: f64) -> f64 {
        let Some(interval) = self.interval else {
            return plain;
        };
        let (min, max) = self.bounds();
        let (endless, labelled) = match self.range {
            Range::Tapered(taper) => (taper.negative_infinity, taper.top_label.is_some()),
            _ => (false, false),
        };
        if (endless && plain == f64::NEG_INFINITY) || plain >= max {
            return plain;
        }
        if let Range::Tapered(taper) = self.range
            && labelled
            && taper.at_most(plain)
        {
            return plain;
        }
        let last = intervals(min, max, interval);
        let least = if endless { 1.0 } else { 0.0 };
        let most = if labelled { last - 1.0 } else { last };
        // An interval as wide as such a taper leaves no multiple between its ends.
        if least > most {
            return if endless { f64::NEG_INFINITY } else { max };
        }
        let at = |multiple: f64| {
            if multiple >= last {
                max
            } else {
                min + multiple * interval
            }
        };
        let below = ((plain - min) / interval).floor().clamp(least, most);
        let above = (below + 1.0).min(most);
        let (below, above) = (at(below), at(above));
        if plain - below < above - plain {
            below
        } else {
            above
        }
    }

    /// The normalized value of `plain`, which is clamped to the range; a stepped parameter's is its nearest step's, and
    /// −∞, or a value at or below the least of a taper that has it, is at the least. A plain value `plain` gave comes
    /// back as itself, to the bit, so that a state saved, taken back and saved again is the same.
    pub fn normalized(&self, plain: f64) -> f64 {
        let along = self.along(plain);
        if !self.reversed {
            return along;
        }
        nearest(1.0 - along, |normalized| {
            self.plain(normalized) == self.plain_along(along)
        })
    }

    /// How far along the range `plain` is, from 0 at the least to 1 at the most.
    fn along(&self, plain: f64) -> f64 {
        let (min, max) = self.bounds();
        if max <= min || plain.is_nan() {
            return 0.0;
        }
        if let Range::Tapered(taper) = self.range
            && taper.at_negative_infinity(plain)
        {
            return 0.0;
        }
        let plain = match self.range {
            Range::Steps { .. } | Range::Toggle | Range::Choice(_) => plain.clamp(min, max).round(),
            Range::SlottedChoice { labels, .. } => {
                plain.clamp(min, max.min(last_choice(labels))).round()
            }
            Range::Linear { .. }
            | Range::Logarithmic { .. }
            | Range::Skewed { .. }
            | Range::Tapered(_) => plain.clamp(min, max),
        };
        let normalized = self.mapped(plain, min, max);
        // A taper's power or logarithm can land a few units in the last place off the value whose plain value this
        // is; the nearest one that gives it back is taken instead.
        nearest(normalized, |along| self.plain_along(along) == plain)
    }

    /// `plain`, within the range from `min` to `max`, along the taper.
    fn mapped(&self, plain: f64, min: f64, max: f64) -> f64 {
        match self.range {
            Range::Logarithmic { .. } => (plain / min).ln() / (max / min).ln(),
            Range::Skewed { factor, .. } => ((plain - min) / (max - min)).powf(factor),
            Range::Linear { .. } => (plain - min) / (max - min),
            Range::Tapered(taper) => taper.normalized(plain),
            Range::Steps { .. }
            | Range::Toggle
            | Range::Choice(_)
            | Range::SlottedChoice { .. } => (plain.round() - min) / (max - min),
        }
    }

    /// The default's normalized value.
    pub fn default_normalized(&self) -> f64 {
        self.normalized(self.default)
    }

    /// `plain` as hosts show it, without the unit: the plugin's own text, or a continuous value to its decimals, a
    /// step's number, `On` or `Off`, the choice's label, a taper's `-inf` or its top label; plugframe's number for a
    /// value that rounds to 0 has no sign. A text that reads other parameters (`with_text_of`) reads their defaults.
    pub fn text(&self, plain: f64) -> String {
        self.text_in(plain, &Values::DEFAULTS)
    }

    /// `plain` as `text` gives it, a text that reads other parameters (`with_text_of`) reading them in `values`.
    pub fn text_in(&self, plain: f64, values: &Values<'_>) -> String {
        let plain = self.plain(self.normalized(plain));
        match self.own_text {
            Some(OwnText::Alone(format, _)) => return format(plain),
            Some(OwnText::Of(format, _)) => return format(plain, values),
            None => {}
        }
        match self.range {
            Range::Linear { .. } | Range::Logarithmic { .. } | Range::Skewed { .. } => {
                decimal_text(plain, self.decimals)
            }
            Range::Tapered(taper) => match taper.top_label {
                _ if plain == f64::NEG_INFINITY => NEGATIVE_INFINITY.to_owned(),
                Some(label) if taper.at_most(plain) => label.to_owned(),
                _ => decimal_text(plain, self.decimals),
            },
            Range::Steps { .. } => decimal_text(plain, 0),
            Range::Toggle if plain >= 0.5 => ON.to_owned(),
            Range::Toggle => OFF.to_owned(),
            Range::Choice(labels) | Range::SlottedChoice { labels, .. } => labels
                .get(plain as usize)
                .map_or_else(String::new, |label| (*label).to_owned()),
        }
    }

    /// The plain value of `text` as a user types it, with or without the unit, read by the plugin's own parse or
    /// plugframe's, which reads a taper's `-inf` or `-∞` and its top label too; `None` if it is not one. A parse that
    /// reads other parameters (`with_text_of`) reads their defaults.
    pub fn parse(&self, text: &str) -> Option<f64> {
        self.parse_in(text, &Values::DEFAULTS)
    }

    /// The plain value of `text` as `parse` reads it, a parse that reads other parameters (`with_text_of`) reading them
    /// in `values`.
    pub fn parse_in(&self, text: &str, values: &Values<'_>) -> Option<f64> {
        let text = text.trim();
        let number = self.without_unit(text);
        let own = match self.own_text {
            Some(OwnText::Alone(_, parse)) => Some(parse(number)),
            Some(OwnText::Of(_, parse)) => Some(parse(number, values)),
            None => None,
        };
        if let Some(parsed) = own {
            return self.taken(parsed);
        }
        // A label is matched as typed first, as one may end in the unit's text itself.
        match self.range {
            Range::Tapered(taper) if taper.negative_infinity && reads_negative_infinity(number) => {
                Some(f64::NEG_INFINITY)
            }
            Range::Tapered(Taper {
                top_label: Some(label),
                max,
                ..
            }) if is(text, label) || is(number, label) => Some(max),
            Range::Linear { .. }
            | Range::Logarithmic { .. }
            | Range::Skewed { .. }
            | Range::Tapered(_)
            | Range::Steps { .. } => {
                let plain: f64 = number.parse().ok()?;
                plain
                    .is_finite()
                    .then(|| self.plain(self.normalized(plain)))
            }
            Range::Toggle if is(text, ON) || is(number, ON) => Some(1.0),
            Range::Toggle if is(text, OFF) || is(number, OFF) => Some(0.0),
            Range::Toggle => None,
            Range::Choice(labels) | Range::SlottedChoice { labels, .. } => labels
                .iter()
                .position(|label| is(text, label))
                .or_else(|| labels.iter().position(|label| is(number, label)))
                .map(|index| index as f64),
        }
    }

    /// `text` as a user types it, without the unit after it and the spaces around it.
    pub(crate) fn without_unit<'t>(&self, text: &'t str) -> &'t str {
        let text = text.trim();
        text.strip_suffix(self.unit).unwrap_or(text).trim()
    }

    /// The value a plugin's parse gave, within the range and on a step; `None` where it gave none, or NaN.
    pub(crate) fn taken(&self, parsed: Option<f64>) -> Option<f64> {
        parsed
            .filter(|plain| !plain.is_nan())
            .map(|plain| self.plain(self.normalized(plain)))
    }

    /// `plain` as `text` gives it and the unit after a space, as a host or a widget shows a value in one text, but for
    /// a taper's top label, which names a value of its own ("Auto", not "Auto dB").
    pub fn text_with_unit(&self, plain: f64) -> String {
        self.text_with_unit_in(plain, &Values::DEFAULTS)
    }

    /// `plain` as `text_with_unit` gives it, a text that reads other parameters (`with_text_of`) reading them in
    /// `values`.
    pub fn text_with_unit_in(&self, plain: f64, values: &Values<'_>) -> String {
        let text = self.text_in(plain, values);
        let top = match self.range {
            Range::Tapered(taper) if taper.top_label.is_some() => {
                self.own_text.is_none() && taper.at_most(self.plain(self.normalized(plain)))
            }
            _ => false,
        };
        if top {
            text
        } else {
            self.with_unit_after(text)
        }
    }

    /// `text` with the unit after a space, or alone for a parameter without one.
    pub(crate) fn with_unit_after(&self, text: String) -> String {
        if self.unit.is_empty() {
            text
        } else {
            format!("{text} {}", self.unit)
        }
    }

    /// Whether hosts may automate the parameter.
    pub fn automatable(&self) -> bool {
        self.automation == Automation::Automatable
    }

    /// Whether a CLAP host may modulate the parameter (`with_modulation`).
    pub const fn modulatable(&self) -> bool {
        self.modulatable
    }

    /// Whether a change of the parameter changes the plugin's latency.
    pub fn changes_latency(&self) -> bool {
        self.automation == Automation::ChangesLatency
    }
}

/// How many intervals of `interval` there are from `min` to `max`, the last one shorter where the range is no multiple
/// of it; a quotient that a range of whole intervals misses by its rounding counts as whole.
fn intervals(min: f64, max: f64, interval: f64) -> f64 {
    let quotient = (max - min) / interval;
    let whole = quotient.round();
    if (quotient - whole).abs() <= whole * WHOLE_INTERVALS {
        whole
    } else {
        quotient.ceil()
    }
}

/// `normalized`, or the nearest value within `ROUND_TRIP_STEPS` of it that `gives_back` holds for, where it does not for
/// `normalized` itself; `normalized` where it does for none.
fn nearest(normalized: f64, gives_back: impl Fn(f64) -> bool) -> f64 {
    if gives_back(normalized) {
        return normalized;
    }
    let (mut below, mut above) = (normalized, normalized);
    for _ in 0..ROUND_TRIP_STEPS {
        below = below.next_down();
        above = above.next_up();
        if gives_back(below) {
            return below;
        }
        if gives_back(above) {
            return above;
        }
    }
    normalized
}

/// Whether `text` is `label`, in any case.
fn is(text: &str, label: &str) -> bool {
    text.eq_ignore_ascii_case(label)
}

/// Whether `text` is −∞ as a user types it: `-inf`, `-infinity` or `-∞`, with an ASCII hyphen or a minus sign, in any
/// case.
fn reads_negative_infinity(text: &str) -> bool {
    let text = text.replacen(MINUS_SIGN, "-", 1);
    text == NEGATIVE_INFINITY_SIGN || text.parse::<f64>() == Ok(f64::NEG_INFINITY)
}

/// The value of the last of a slotted choice's `labels`: a value in a slot past it reads as it.
fn last_choice(labels: &[&str]) -> f64 {
    labels.len().saturating_sub(1) as f64
}

/// `plain` to `decimals` decimals, a value that rounds to 0 without the minus sign Rust's formatting keeps from a value
/// just below 0, or from -0.
pub(crate) fn decimal_text(plain: f64, decimals: usize) -> String {
    let text = format!("{plain:.decimals$}");
    match text.strip_prefix('-') {
        Some(unsigned) if unsigned.bytes().all(|byte| matches!(byte, b'0' | b'.')) => {
            unsigned.to_owned()
        }
        _ => text,
    }
}

#[cfg(test)]
mod tests {

    const STRAIGHT: [Segment; 1] = [Segment::linear(1.0, -60.0, 0.0)];
    const BENT: [Segment; 2] = [
        Segment::linear(0.5, -60.0, -24.0),
        Segment::linear(1.0, -24.0, 0.0),
    ];

    #[test]
    fn a_numeric_id_is_the_fnv_1a_hash_of_the_id_below_2_31() {
        let ids = ["", "bypass", "plugframe.program", "band_12_frequency", "ü"];
        let hashes = [
            0x011C_9DC5,
            0x5DCB_1CAD,
            0x0163_A9A8,
            0x603C_6C0D,
            0x119D_D44A,
        ];
        for (id, hash) in ids.into_iter().zip(hashes) {
            assert_eq!(numeric_id_of(id), hash, "{id}");
        }
    }

    #[test]
    fn a_plain_value_of_any_taper_comes_back_to_the_bit() {
        let tapers = [
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            Range::Logarithmic {
                min: 10.0,
                max: 1_000.0,
            },
            Range::Skewed {
                min: 0.0,
                max: 100.0,
                factor: 0.3,
            },
            Range::Tapered(
                Taper::from_segments(&BENT)
                    .with_negative_infinity()
                    .with_top_label("Auto"),
            ),
        ];
        for range in tapers {
            let parameter = Parameter::new("p", "P", range, 0.0);
            for parameter in [
                parameter,
                parameter.reversed(),
                parameter.with_interval(0.1),
                parameter.with_interval(0.7).reversed(),
            ] {
                for step in 0..=10_000 {
                    let plain = parameter.plain(f64::from(step) / 10_000.0 + 1e-9);
                    assert_eq!(
                        parameter.plain(parameter.normalized(plain)).to_bits(),
                        plain.to_bits(),
                        "{parameter:?} at {plain}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_value_passes_the_most_and_one_a_state_holds_just_above_it_is_the_most() {
        let ranges = [
            Range::Linear {
                min: -1.0,
                max: 0.3,
            },
            Range::Logarithmic {
                min: 30.0,
                max: 16_000.0,
            },
            Range::Skewed {
                min: -1.0,
                max: 0.3,
                factor: 0.5,
            },
        ];
        for range in ranges {
            let parameter = Parameter::new("p", "P", range, 0.0);
            let (_, max) = parameter.bounds();
            let above = max.next_up().next_up();
            for (parameter, end) in [
                (parameter, 1.0),
                (parameter.reversed(), 0.0),
                (parameter.with_interval(0.1), 1.0),
                (parameter.with_interval(0.1).reversed(), 0.0),
            ] {
                assert_eq!(parameter.plain(end), max, "{parameter:?}");
                for plain in [max, above] {
                    let normalized = parameter.normalized(plain);
                    assert_eq!(normalized, end, "{parameter:?}");
                    assert_eq!(parameter.plain(normalized), max, "{parameter:?}");
                }
            }
        }
    }

    #[test]
    fn values_fall_on_the_interval_s_multiples_from_the_least_and_on_the_most() {
        let of = |max| {
            let range = Range::Linear { min: -1.0, max };
            Parameter::new("p", "P", range, 0.0).with_interval(3.0)
        };
        let uneven = of(9.0);
        for (plain, spaced) in [
            (-1.0, -1.0),
            (0.4, -1.0),
            (0.6, 2.0),
            (7.9, 8.0),
            (8.4, 8.0),
            (8.6, 9.0),
            (f64::NEG_INFINITY, -1.0),
        ] {
            assert_eq!(uneven.plain(uneven.normalized(plain)), spaced, "{plain}");
        }
        assert_eq!(uneven.text(3.0), "2.0");
        assert_eq!(uneven.parse("3"), Some(2.0));
        assert_eq!(uneven.step_count(), 0, "continuous to a host");
        assert_eq!(uneven.surface_steps(), 4);
        assert_eq!(of(8.0).surface_steps(), 3);
        // 3.6 by 0.1 is not 36 in `f64`.
        let range = Range::Linear { min: 0.0, max: 3.6 };
        let fine = Parameter::new("p", "P", range, 0.0).with_interval(0.1);
        assert_eq!(fine.surface_steps(), 36);
    }

    #[test]
    fn no_value_is_rounded_to_negative_infinity_or_the_top_label_s() {
        let taper = Taper::from_segments(&STRAIGHT)
            .with_negative_infinity()
            .with_top_label("Auto");
        let level =
            |interval| Parameter::new("p", "P", Range::Tapered(taper), 0.0).with_interval(interval);
        let spaced = level(6.0);
        assert_eq!(spaced.plain(0.0), f64::NEG_INFINITY);
        assert_eq!(spaced.plain(0.01), -54.0);
        assert_eq!(spaced.plain(0.99), -6.0);
        assert_eq!(spaced.plain(1.0), 0.0);
        assert_eq!(spaced.text(-0.5), "-6.0");
        assert_eq!(spaced.text(0.0), "Auto");
        // Between its ends an interval as wide as the range leaves no value.
        assert_eq!(level(60.0).plain(0.5), f64::NEG_INFINITY);
    }

    #[test]
    fn a_reversed_parameter_runs_from_the_most_to_the_least() {
        let of = |range| Parameter::new("p", "P", range, 0.0).reversed();
        let threshold = of(Range::Linear {
            min: -60.0,
            max: 0.0,
        });
        assert_eq!(threshold.plain(0.0), 0.0);
        assert_eq!(threshold.plain(0.25), -15.0);
        assert_eq!(threshold.plain(1.0), -60.0);
        assert_eq!(threshold.normalized(-15.0), 0.25);
        assert_eq!(threshold.default_normalized(), 0.0);
        assert_eq!(threshold.bounds(), (-60.0, 0.0), "as CLAP and AU take it");
        assert_eq!(threshold.plain(f64::NAN), -60.0);
        let steps = of(Range::Steps { min: 1, max: 5 });
        assert_eq!((steps.plain(0.0), steps.plain(0.25)), (5.0, 4.0));
        assert_eq!(steps.normalized(4.0), 0.25);
        let endless = of(Range::Tapered(
            Taper::from_segments(&STRAIGHT).with_negative_infinity(),
        ));
        assert_eq!(endless.plain(1.0), f64::NEG_INFINITY);
        assert_eq!(endless.normalized(f64::NEG_INFINITY), 1.0);
    }

    #[test]
    fn a_slotted_choice_keeps_its_choices_values_as_choices_are_added() {
        let shape = |labels| {
            Parameter::new(
                "shape",
                "Shape",
                Range::SlottedChoice { labels, slots: 24 },
                0.0,
            )
        };
        let two = shape(&["Bell", "Shelf"]);
        let three = shape(&["Bell", "Shelf", "Notch"]);
        assert_eq!(two.step_count(), 23);
        assert_eq!(two.bounds(), (0.0, 23.0));
        assert_eq!(two.normalized(1.0), 1.0 / 23.0);
        assert_eq!(two.normalized(1.0), three.normalized(1.0));
        assert_eq!(three.plain(2.0 / 23.0), 2.0);
        // A value in a slot left for later choices reads as the last choice.
        assert_eq!(two.plain(5.0 / 23.0), 1.0);
        assert_eq!(two.normalized(5.0), two.normalized(1.0));
        assert_eq!(two.text(5.0), "Shelf");
        assert_eq!(two.parse("shelf"), Some(1.0));
        assert_eq!(two.parse("Notch"), None);
    }

    #[test]
    fn a_choice_lists_its_labels_and_another_range_none() {
        let labels: &[&str] = &["Bell", "Shelf"];
        let slotted = Range::SlottedChoice { labels, slots: 24 };
        for range in [Range::Choice(labels), slotted] {
            assert_eq!(
                Parameter::new("shape", "Shape", range, 0.0).choices(),
                Some(labels)
            );
        }
        for range in [Range::Toggle, Range::Steps { min: 0, max: 3 }] {
            assert_eq!(Parameter::new("other", "Other", range, 0.0).choices(), None);
        }
    }

    #[test]
    fn a_continuous_range_takes_a_surface_step_per_last_decimal() {
        let gain = Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            0.0,
        );
        assert_eq!(gain.surface_steps(), 360);
        assert_eq!(gain.with_decimals(0).surface_steps(), 36);
        let frequency = Parameter::new(
            "frequency",
            "Frequency",
            Range::Logarithmic {
                min: 20.0,
                max: 20_000.0,
            },
            1_000.0,
        );
        assert_eq!(frequency.surface_steps(), 2_048);
        assert_eq!(
            Parameter::new("mode", "Mode", Range::Choice(&["A", "B", "C"]), 0.0).surface_steps(),
            2
        );
        let wide = |min, max| Parameter::new("offset", "Offset", Range::Steps { min, max }, 0.0);
        assert_eq!(wide(0, 4_096).surface_steps(), 2_048);
        assert_eq!(wide(i32::MIN, i32::MAX).surface_steps(), 2_048);
    }

    use super::*;

    const GAIN: Parameter = Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )
    .with_unit("dB");
    const MODE: Parameter = Parameter::new("mode", "Mode", Range::Choice(&["A", "B", "C"]), 1.0);

    #[test]
    fn a_linear_value_round_trips_through_its_normalized_value() {
        assert_eq!(GAIN.plain(GAIN.normalized(-6.0)), -6.0);
        assert_eq!(GAIN.default_normalized(), 24.0 / 36.0);
        assert_eq!(GAIN.plain(2.0), 12.0);
    }

    #[test]
    fn a_value_that_rounds_to_0_shows_no_sign() {
        assert_eq!(GAIN.text(-0.04), "0.0");
        assert_eq!(GAIN.text(-0.05), "-0.1");
        assert_eq!(GAIN.text(-6.0), "-6.0");
        assert_eq!(GAIN.with_decimals(2).text(-0.004), "0.00");
        // 0 of this range comes back from its normalized value just below 0, which rounds to -0.
        let offset = Parameter::new("offset", "Offset", Range::Steps { min: -15, max: 7 }, 0.0);
        assert_eq!(offset.text(0.0), "0");
        assert_eq!(offset.text(-1.0), "-1");
    }

    #[test]
    fn a_choice_snaps_to_its_nearest_step() {
        assert_eq!(MODE.plain(0.4), 1.0);
        assert_eq!(MODE.normalized(1.6), 1.0);
        assert_eq!(MODE.text(2.0), "C");
        assert_eq!(MODE.parse("b"), Some(1.0));
    }

    #[test]
    fn text_is_parsed_with_or_without_its_unit() {
        assert_eq!(GAIN.text(-3.04), "-3.0");
        assert_eq!(GAIN.parse("-3.5 dB"), Some(-3.5));
        assert_eq!(GAIN.parse("-3.5"), Some(-3.5));
        assert_eq!(GAIN.parse("loud"), None);
        let toggle = Parameter::new("mute", "Mute", Range::Toggle, 0.0).with_unit("dB");
        assert_eq!(toggle.parse("On dB"), Some(1.0));
        assert_eq!(toggle.parse("off"), Some(0.0));
        let choice =
            Parameter::new("slope", "Slope", Range::Choice(&["12", "24 dB"]), 0.0).with_unit("dB");
        assert_eq!(choice.parse("12 dB"), Some(0.0));
        assert_eq!(choice.parse("24 dB"), Some(1.0));
        assert_eq!(choice.parse("24"), None);
    }

    const FREQUENCY: Parameter = Parameter::new(
        "frequency",
        "Frequency",
        Range::Logarithmic {
            min: 20.0,
            max: 20_000.0,
        },
        1_000.0,
    );
    const TIME: Parameter = Parameter::new(
        "time",
        "Time",
        Range::Skewed {
            min: 0.0,
            max: 100.0,
            factor: 0.5,
        },
        25.0,
    );

    fn close(actual: f64, expected: f64) -> bool {
        (actual - expected).abs() < 1e-9
    }

    #[test]
    fn a_logarithmic_range_gives_each_doubling_as_much_travel() {
        assert!(close(FREQUENCY.normalized(20.0), 0.0));
        assert!(close(FREQUENCY.normalized(20_000.0), 1.0));
        // 632.5 Hz is halfway in ratio from 20 Hz to 20 kHz.
        assert!(close(FREQUENCY.plain(0.5), (20.0f64 * 20_000.0).sqrt()));
        let step = FREQUENCY.normalized(200.0) - FREQUENCY.normalized(100.0);
        assert!(close(
            FREQUENCY.normalized(4_000.0) - FREQUENCY.normalized(2_000.0),
            step
        ));
        assert!(close(FREQUENCY.plain(FREQUENCY.normalized(440.0)), 440.0));
    }

    #[test]
    fn a_skewed_range_gives_the_low_end_more_travel_below_a_factor_of_1() {
        assert!(close(TIME.normalized(25.0), 0.5));
        assert!(close(TIME.plain(0.5), 25.0));
        assert!(close(TIME.plain(TIME.normalized(80.0)), 80.0));
        assert!(close(TIME.default_normalized(), 0.5));
    }

    fn decibels(gain: f64) -> String {
        if gain <= 0.0 {
            "-inf".to_owned()
        } else {
            format!("{:.1}", 20.0 * gain.log10())
        }
    }

    fn gain_of(text: &str) -> Option<f64> {
        if text.eq_ignore_ascii_case("-inf") {
            return Some(0.0);
        }
        text.parse::<f64>().ok().map(|db| 10f64.powf(db / 20.0))
    }

    #[test]
    fn the_plugin_s_own_text_reads_and_parses_values() {
        let level = Parameter::new("level", "Level", Range::Linear { min: 0.0, max: 2.0 }, 1.0)
            .with_unit("dB")
            .with_text(decibels, gain_of);
        assert_eq!(level.text(0.0), "-inf");
        assert_eq!(level.text(1.0), "0.0");
        assert_eq!(level.parse("-inf dB"), Some(0.0));
        assert!(close(
            level.parse("-6 dB").unwrap_or_default(),
            10f64.powf(-6.0 / 20.0)
        ));
        // Parsed values are clamped to the range.
        assert_eq!(level.parse("+20"), Some(2.0));
        assert_eq!(level.parse("loud"), None);
    }

    /// An output level as a mixer's fader reads it: from -24 dB at 0.2 to +12 dB at 1 linearly in decibels, and below
    /// 0.2 an amplitude going as the square of the position, to silence at 0.
    fn level_db(position: f64) -> f64 {
        if position >= 0.2 {
            -24.0 + (position - 0.2) / 0.8 * 36.0
        } else {
            -24.0 + 40.0 * (position / 0.2).log10()
        }
    }

    fn level_position(db: f64) -> f64 {
        if db >= -24.0 {
            0.2 + (db + 24.0) / 36.0 * 0.8
        } else {
            0.2 * 10f64.powf((db + 24.0) / 40.0)
        }
    }

    const LEVEL: Parameter = Parameter::new(
        "level",
        "Level",
        Range::Tapered(Taper::new(-100.0, 12.0, level_db, level_position).with_negative_infinity()),
        0.0,
    )
    .with_decimals(1)
    .with_unit("dB");

    const THRESHOLD_SEGMENTS: [Segment; 3] = [
        Segment::logarithmic(0.3, 1.0, 10.0),
        Segment::linear(0.9, 10.0, 59.9),
        Segment::linear(1.0, 60.0, 60.0),
    ];
    const THRESHOLD: Parameter = Parameter::new(
        "threshold",
        "Threshold",
        Range::Tapered(Taper::from_segments(&THRESHOLD_SEGMENTS).with_top_label("Auto")),
        10.0,
    )
    .with_unit("ms");

    #[test]
    fn segments_give_their_ends_exactly() {
        const SEGMENTS: [Segment; 2] = [
            Segment::linear(0.998_333_333_333_333_3, -48.0, -0.1),
            Segment::linear(1.0, 0.0, 0.0),
        ];
        let taper = Taper::from_segments(&SEGMENTS);
        assert_eq!(taper.plain(0.0), -48.0);
        assert_eq!(taper.plain(SEGMENTS[0].until), -0.1);
        assert_eq!(taper.normalized(-0.1), SEGMENTS[0].until);
        assert_eq!(taper.normalized(-48.0), 0.0);
        assert_eq!(taper.plain(1.0), 0.0);
        const LOGARITHMIC: [Segment; 1] = [Segment::logarithmic(1.0, 20.0, 20_000.0)];
        let taper = Taper::from_segments(&LOGARITHMIC);
        assert_eq!(taper.plain(1.0), 20_000.0);
        assert_eq!(taper.normalized(20_000.0), 1.0);
    }

    #[test]
    fn a_most_given_back_in_f32_reads_as_the_most_and_its_label() {
        const SEGMENTS: [Segment; 2] = [
            Segment::linear(0.9, 0.0, 0.6),
            Segment::linear(1.0, 0.7, 0.7),
        ];
        let parameter = Parameter::new(
            "amount",
            "Amount",
            Range::Tapered(Taper::from_segments(&SEGMENTS).with_top_label("Auto")),
            0.0,
        );
        let most = f64::from(0.7f32);
        assert!(most < 0.7);
        assert_eq!(parameter.normalized(most), 1.0);
        assert_eq!(parameter.plain(parameter.normalized(most)), 0.7);
        assert_eq!(parameter.text(most), "Auto");
        // A value only near the most, as a host that keeps `f64` gives, is its own.
        let near = 0.7 - 1e-12;
        assert_eq!(parameter.plain(parameter.normalized(near)), 0.6);
    }

    #[test]
    fn a_top_label_has_no_unit_where_the_taper_gives_its_most_as_f32_holds_it() {
        let parameter = Parameter::new(
            "amount",
            "Amount",
            Range::Tapered(
                Taper::new(
                    0.0,
                    0.7,
                    |normalized| normalized * f64::from(0.7f32),
                    |plain| plain / f64::from(0.7f32),
                )
                .with_top_label("Auto"),
            ),
            0.0,
        )
        .with_unit("dB");
        assert_eq!(parameter.text(0.7), "Auto");
        assert_eq!(parameter.text_with_unit(0.7), "Auto");
    }

    #[test]
    fn a_least_given_back_in_f32_reads_as_negative_infinity() {
        fn db(position: f64) -> f64 {
            -100.1 + position * 112.1
        }
        fn position(db: f64) -> f64 {
            (db + 100.1) / 112.1
        }
        let level = Parameter::new(
            "level",
            "Level",
            Range::Tapered(Taper::new(-100.1, 12.0, db, position).with_negative_infinity()),
            0.0,
        );
        let least = level.bounds().0;
        assert_ne!(f64::from(least as f32), least);
        assert_eq!(
            level.plain(level.normalized(f64::from(least as f32))),
            f64::NEG_INFINITY
        );
        assert_eq!(level.text(f64::from(least as f32)), "-inf");
        assert!(level.plain(level.normalized(-100.0)).is_finite());
    }

    #[test]
    fn a_taper_of_functions_reads_each_position_as_its_functions_do() {
        for step in 1..=1_000 {
            let position = f64::from(step) / 1_000.0;
            let expected = level_db(position);
            let plain = LEVEL.plain(position);
            if expected <= -100.0 {
                assert_eq!(plain, f64::NEG_INFINITY, "{position}");
            } else {
                assert!(
                    (plain - expected).abs() < 1e-9,
                    "{position}: {plain} {expected}"
                );
                assert_eq!(LEVEL.plain(LEVEL.normalized(plain)), plain, "{position}");
            }
        }
        assert!((LEVEL.normalized(-24.0) - 0.2).abs() < 1e-12);
        assert!((LEVEL.normalized(LEVEL.default()) - level_position(0.0)).abs() < 1e-12);
    }

    #[test]
    fn negative_infinity_is_at_0_and_comes_back() {
        assert_eq!(LEVEL.plain(0.0), f64::NEG_INFINITY);
        assert_eq!(LEVEL.normalized(f64::NEG_INFINITY), 0.0);
        assert_eq!(LEVEL.normalized(-100.0), 0.0);
        assert_eq!(LEVEL.normalized(-500.0), 0.0);
        assert_eq!(
            LEVEL.plain(LEVEL.normalized(f64::NEG_INFINITY)),
            f64::NEG_INFINITY
        );
        assert_eq!(LEVEL.bounds(), (-100.0, 12.0));
        assert_eq!(LEVEL.text(f64::NEG_INFINITY), "-inf");
        assert_eq!(LEVEL.text(-100.0), "-inf");
        assert_eq!(LEVEL.text(-6.0), "-6.0");
        for text in [
            "-inf",
            "-INF",
            "-∞",
            "−∞",
            "-infinity",
            "−inf",
            "-inf dB",
            "-200",
            "-200 dB",
        ] {
            assert_eq!(LEVEL.parse(text), Some(f64::NEG_INFINITY), "{text}");
        }
        assert_eq!(LEVEL.parse("inf"), None);
        assert_eq!(LEVEL.text_with_unit(f64::NEG_INFINITY), "-inf dB");
        assert_eq!(LEVEL.text_with_unit(-6.0), "-6.0 dB");
        assert!(
            LEVEL
                .parse("-6")
                .is_some_and(|plain| (plain + 6.0).abs() < 1e-9)
        );
        assert_eq!(LEVEL.surface_steps(), 1_120);
        assert_eq!(LEVEL.step_count(), 0);
    }

    #[test]
    fn segments_meet_at_their_bounds_and_the_end_reads_as_its_label() {
        let at = |normalized: f64| THRESHOLD.plain(normalized);
        assert_eq!(at(0.0), 1.0);
        assert!((at(0.3) - 10.0).abs() < 1e-12);
        assert!((at(0.15) - 10f64.sqrt()).abs() < 1e-12);
        assert!((at(0.9) - 59.9).abs() < 1e-12);
        assert_eq!(at(0.95), 60.0);
        assert_eq!(at(1.0), 60.0);
        for plain in [1.0, 10.0, 30.0, 59.9, 60.0] {
            let back = at(THRESHOLD.normalized(plain));
            assert!((back - plain).abs() < 1e-9, "{plain}: {back}");
            assert_eq!(at(THRESHOLD.normalized(back)), back, "{plain}");
        }
        assert!((THRESHOLD.normalized(10.0) - 0.3).abs() < 1e-12);
        assert_eq!(THRESHOLD.normalized(60.0), 1.0);
        // Between the last continuous value and the end's, a value is the continuous one's.
        assert!((at(THRESHOLD.normalized(59.95)) - 59.9).abs() < 1e-12);
        assert_eq!(THRESHOLD.text(60.0), "Auto");
        assert_eq!(THRESHOLD.text_with_unit(60.0), "Auto");
        assert_eq!(THRESHOLD.text_with_unit(30.0), "30.0 ms");
        assert_eq!(THRESHOLD.parse("auto"), Some(60.0));
        assert_eq!(THRESHOLD.parse("Auto ms"), Some(60.0));
        let endless = Taper::from_segments(&THRESHOLD_SEGMENTS).with_top_label("Endless");
        let decay = Parameter::new("decay", "Decay", Range::Tapered(endless), 10.0).with_unit("s");
        for text in ["Endless", "endless s"] {
            assert_eq!(decay.parse(text), Some(60.0), "{text}");
        }
        assert_eq!(THRESHOLD.text(30.0), "30.0");
        assert_eq!(THRESHOLD.bounds(), (1.0, 60.0));
        assert_eq!(THRESHOLD.normalized(f64::NEG_INFINITY), 0.0);
    }

    /// A filter's slope: 0 to 96 dB/oct over 0 to 0.9 in three straight runs, 96 to 0.9005, and a brickwall, read as
    /// 100, above.
    fn slope(position: f64) -> f64 {
        const POINTS: [(f64, f64); 4] = [(0.0, 0.0), (0.6, 36.0), (0.7, 48.0), (0.9, 96.0)];
        if position > 0.9005 {
            return 100.0;
        }
        let mut lower = POINTS[0];
        for upper in POINTS {
            if position <= upper.0 && upper.0 > lower.0 {
                return lower.1 + (position - lower.0) / (upper.0 - lower.0) * (upper.1 - lower.1);
            }
            lower = upper;
        }
        96.0
    }

    fn slope_position(per_octave: f64) -> f64 {
        const POINTS: [(f64, f64); 4] = [(0.0, 0.0), (0.6, 36.0), (0.7, 48.0), (0.9, 96.0)];
        if per_octave > 96.0 {
            return 1.0;
        }
        let mut lower = POINTS[0];
        for upper in POINTS {
            if per_octave <= upper.1 && upper.1 > lower.1 {
                return lower.0
                    + (per_octave - lower.1) / (upper.1 - lower.1) * (upper.0 - lower.0);
            }
            lower = upper;
        }
        0.0
    }

    #[test]
    fn a_taper_of_functions_keeps_a_discrete_end_and_its_label() {
        let parameter = Parameter::new(
            "slope",
            "Slope",
            Range::Tapered(
                Taper::new(0.0, 100.0, slope, slope_position).with_top_label("Brickwall"),
            ),
            12.0,
        );
        for (position, per_octave) in [
            (0.0, 0.0),
            (0.6, 36.0),
            (0.7, 48.0),
            (0.9, 96.0),
            (0.9004, 96.0),
        ] {
            assert!(
                (parameter.plain(position) - per_octave).abs() < 1e-9,
                "{position}"
            );
        }
        assert_eq!(parameter.plain(0.9006), 100.0);
        assert_eq!(parameter.normalized(100.0), 1.0);
        assert_eq!(parameter.text(parameter.plain(0.95)), "Brickwall");
        assert_eq!(parameter.parse("brickwall"), Some(100.0));
        assert_eq!(parameter.text(parameter.plain(0.6)), "36.0");
        for step in 0..=900 {
            let plain = parameter.plain(f64::from(step) / 1_000.0);
            assert_eq!(
                parameter.plain(parameter.normalized(plain)),
                plain,
                "{step}"
            );
        }
    }

    /// A drive that reads as decibels of gain or of reduction, as `DRIVE_KIND` says, reduction by default.
    const DRIVE_PARAMETERS: [Parameter; 2] = [
        Parameter::new("kind", "Kind", Range::Choice(&["Gain", "Reduction"]), 1.0),
        Parameter::new(
            "drive",
            "Drive",
            Range::Linear {
                min: 0.0,
                max: 24.0,
            },
            0.0,
        )
        .with_text_of(drive_text, drive_parse),
    ];
    const DRIVE_KIND: crate::Param<usize> = crate::Param::new(&DRIVE_PARAMETERS, 0);

    fn drive_text(plain: f64, values: &Values<'_>) -> String {
        match values.value(DRIVE_KIND) {
            0 => format!("+{plain:.1} dB"),
            _ => format!("{plain:.1} dB less"),
        }
    }

    fn drive_parse(text: &str, values: &Values<'_>) -> Option<f64> {
        let number = match values.value(DRIVE_KIND) {
            0 => text.strip_prefix('+')?.strip_suffix(" dB")?,
            _ => text.strip_suffix(" dB less")?,
        };
        number.parse().ok()
    }

    #[test]
    fn a_text_of_other_values_reads_them_as_given_or_at_their_defaults() {
        static LIST: [Parameter; 2] = DRIVE_PARAMETERS;
        let drive = LIST[1];
        let parameters = crate::Parameters::new(&LIST);
        // At the kind's default without values, and as the values have it with them.
        assert_eq!(drive.text(6.0), "6.0 dB less");
        assert_eq!(drive.text_with_unit(6.0), "6.0 dB less");
        assert_eq!(drive.parse("3.0 dB less"), Some(3.0));
        parameters.set_value(DRIVE_KIND, 0);
        let values = parameters.values();
        assert_eq!(drive.text_in(6.0, &values), "+6.0 dB");
        assert_eq!(drive.text_with_unit_in(6.0, &values), "+6.0 dB");
        assert_eq!(drive.parse_in("+3.0 dB", &values), Some(3.0));
        assert_eq!(drive.parse_in("3.0 dB less", &values), None);
        // Clamped to the range, as the plugin's own text alone is.
        assert_eq!(drive.text_in(30.0, &values), "+24.0 dB");
        assert_eq!(drive.parse_in("+30 dB", &values), Some(24.0));
    }
}
