//! A parameter as a plugin describes it: its id, names and unit, the range of its plain values, its default, how hosts
//! may automate it and, if the plugin wants, how its value reads as text. Hosts hold every parameter as a normalized
//! value from 0 to 1; the range maps it to the plain value the plugin and its text use, along its taper: a
//! frequency's or a time's control gives each doubling as much travel as the last.

/// The plain values a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Range {
    /// Any value from `min` to `max`, linearly.
    Linear {
        /// The lowest value.
        min: f64,
        /// The highest value.
        max: f64,
    },
    /// Any value from `min` to `max`, both above 0, evenly in ratio: each doubling takes as much of the control, as a
    /// frequency's or a time's does.
    Logarithmic {
        /// The lowest value.
        min: f64,
        /// The highest value.
        max: f64,
    },
    /// Any value from `min` to `max`, the normalized value being the linear position raised to `factor`, above 0: below
    /// 1 the low end takes more of the control, above 1 the high end does.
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

/// How a parameter's plain value reads as text, without its unit; the plugin's own in place of plugframe's.
pub(crate) type Format = fn(f64) -> String;
/// The plain value of text a user types, without the unit; `None` if it is not one. The plugin's own in place of
/// plugframe's.
pub(crate) type Parse = fn(&str) -> Option<f64>;

/// A parameter of the plugin. Made with `new` and the `with_*` builders, and read with the accessor of each property's
/// name, all but the plugin's own text and parse.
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
    pub(crate) format: Option<Format>,
    pub(crate) parse: Option<Parse>,
    pub(crate) in_presets: bool,
    pub(crate) group: &'static str,
}

/// The most steps a continuous parameter's control surface knob takes, the most the AAX Validator accepts, and the
/// decimals past which more would only reach it.
const SURFACE_STEPS: u32 = 2_048;
const SURFACE_DECIMALS: usize = 4;
/// How many units in the last place on each side `normalized` looks for the value that gives a plain value back.
const ROUND_TRIP_STEPS: usize = 16;
const ON: &str = "On";
const OFF: &str = "Off";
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
            decimals: 1,
            format: None,
            parse: None,
            in_presets: true,
            group: "",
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

    /// Lists the parameter in the group named `group` in hosts that group parameters: a VST3 unit, a CLAP module, an
    /// Audio Unit clump. Parameters of one group need not be next to each other.
    pub const fn with_group(self, group: &'static str) -> Self {
        Self { group, ..self }
    }

    /// Gives the parameter `short_name` where hosts have little room, in place of its name.
    pub const fn with_short_name(self, short_name: &'static str) -> Self {
        Self { short_name, ..self }
    }

    /// Shows `unit` after the value, as `dB`.
    pub const fn with_unit(self, unit: &'static str) -> Self {
        Self { unit, ..self }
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
    pub const fn with_text(self, format: Format, parse: Parse) -> Self {
        Self {
            format: Some(format),
            parse: Some(parse),
            ..self
        }
    }

    /// The id sessions save the parameter by, which never changes. Its hash is the parameter's numeric id in VST3 and
    /// CLAP.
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

    /// Whether presets hold it: a project's state always does.
    pub const fn in_presets(&self) -> bool {
        self.in_presets
    }

    /// The group hosts list it in, as `EQ`; empty for none, at the top level.
    pub const fn group(&self) -> &'static str {
        self.group
    }

    /// The parameter's numeric id in VST3 and CLAP: the FNV-1a hash of its id, below 2^31.
    pub const fn numeric_id(&self) -> u32 {
        numeric_id_of(self.id)
    }

    /// How many steps there are from the least value to the most: 0 for a continuous one.
    pub fn step_count(&self) -> u32 {
        match self.range {
            Range::Linear { .. } | Range::Logarithmic { .. } | Range::Skewed { .. } => 0,
            Range::Steps { min, max } => max.abs_diff(min),
            Range::Toggle => 1,
            Range::Choice(labels) => labels.len().saturating_sub(1) as u32,
        }
    }

    /// How many steps a control surface's knob takes over the whole range, at most 2,048: a stepped parameter's steps,
    /// and a continuous one's range counted in its text's last decimal, from 1 (a gain from -24 to 12 dB at one decimal
    /// takes 360). A stepped parameter of more steps keeps its whole values; the knob moves over more than one a step.
    pub fn surface_steps(&self) -> u32 {
        match self.range {
            Range::Linear { min, max }
            | Range::Logarithmic { min, max }
            | Range::Skewed { min, max, .. } => {
                let steps = (max - min) * 10f64.powi(self.decimals.min(SURFACE_DECIMALS) as i32);
                steps.round().clamp(1.0, f64::from(SURFACE_STEPS)) as u32
            }
            _ => self.step_count().min(SURFACE_STEPS),
        }
    }

    /// The least and the most plain value.
    pub fn bounds(&self) -> (f64, f64) {
        match self.range {
            Range::Linear { min, max }
            | Range::Logarithmic { min, max }
            | Range::Skewed { min, max, .. } => (min, max),
            Range::Steps { min, max } => (f64::from(min), f64::from(max)),
            Range::Toggle | Range::Choice(_) => (0.0, f64::from(self.step_count())),
        }
    }

    /// The plain value of `normalized`, which is clamped from 0 to 1; a stepped parameter's is its nearest step.
    pub fn plain(&self, normalized: f64) -> f64 {
        let normalized = if normalized.is_nan() {
            0.0
        } else {
            normalized.clamp(0.0, 1.0)
        };
        let (min, max) = self.bounds();
        match self.range {
            Range::Logarithmic { .. } => min * (max / min).powf(normalized),
            Range::Skewed { factor, .. } => min + (max - min) * normalized.powf(factor.recip()),
            Range::Linear { .. } => min + normalized * (max - min),
            Range::Steps { .. } | Range::Toggle | Range::Choice(_) => {
                (min + normalized * (max - min)).round()
            }
        }
    }

    /// The normalized value of `plain`, which is clamped to the range; a stepped parameter's is its nearest step's. A
    /// plain value `plain` gave comes back as itself, to the bit, so that a state saved, taken back and saved again is
    /// the same.
    pub fn normalized(&self, plain: f64) -> f64 {
        let (min, max) = self.bounds();
        if max <= min || plain.is_nan() {
            return 0.0;
        }
        let plain = match self.range {
            Range::Steps { .. } | Range::Toggle | Range::Choice(_) => plain.clamp(min, max).round(),
            Range::Linear { .. } | Range::Logarithmic { .. } | Range::Skewed { .. } => {
                plain.clamp(min, max)
            }
        };
        let normalized = self.mapped(plain, min, max);
        // A taper's power or logarithm can land a few units in the last place off the value whose plain value this
        // is; the nearest one that gives it back is taken instead.
        if self.plain(normalized) == plain {
            return normalized;
        }
        let (mut below, mut above) = (normalized, normalized);
        for _ in 0..ROUND_TRIP_STEPS {
            below = below.next_down();
            above = above.next_up();
            if self.plain(below) == plain {
                return below;
            }
            if self.plain(above) == plain {
                return above;
            }
        }
        normalized
    }

    /// `plain`, within the range from `min` to `max`, along the taper.
    fn mapped(&self, plain: f64, min: f64, max: f64) -> f64 {
        match self.range {
            Range::Logarithmic { .. } => (plain / min).ln() / (max / min).ln(),
            Range::Skewed { factor, .. } => ((plain - min) / (max - min)).powf(factor),
            Range::Linear { .. } => (plain - min) / (max - min),
            Range::Steps { .. } | Range::Toggle | Range::Choice(_) => {
                (plain.round() - min) / (max - min)
            }
        }
    }

    /// The default's normalized value.
    pub fn default_normalized(&self) -> f64 {
        self.normalized(self.default)
    }

    /// `plain` as hosts show it, without the unit: the plugin's own text, or a continuous value to its decimals, a
    /// step's number, `On` or `Off`, or the choice's label; plugframe's number for a value that rounds to 0 has no
    /// sign.
    pub fn text(&self, plain: f64) -> String {
        let plain = self.plain(self.normalized(plain));
        if let Some(format) = self.format {
            return format(plain);
        }
        match self.range {
            Range::Linear { .. } | Range::Logarithmic { .. } | Range::Skewed { .. } => {
                decimal_text(plain, self.decimals)
            }
            Range::Steps { .. } => decimal_text(plain, 0),
            Range::Toggle if plain >= 0.5 => ON.to_owned(),
            Range::Toggle => OFF.to_owned(),
            Range::Choice(labels) => labels
                .get(plain as usize)
                .map_or_else(String::new, |label| (*label).to_owned()),
        }
    }

    /// The plain value of `text` as a user types it, with or without the unit, read by the plugin's own parse or
    /// plugframe's; `None` if it is not one.
    pub fn parse(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        let number = text.strip_suffix(self.unit).unwrap_or(text).trim();
        if let Some(parse) = self.parse {
            return parse(number)
                .filter(|plain| !plain.is_nan())
                .map(|plain| self.plain(self.normalized(plain)));
        }
        match self.range {
            Range::Linear { .. }
            | Range::Logarithmic { .. }
            | Range::Skewed { .. }
            | Range::Steps { .. } => {
                let plain: f64 = number.parse().ok()?;
                plain
                    .is_finite()
                    .then(|| self.plain(self.normalized(plain)))
            }
            Range::Toggle if text.eq_ignore_ascii_case(ON) => Some(1.0),
            Range::Toggle if text.eq_ignore_ascii_case(OFF) => Some(0.0),
            Range::Toggle => None,
            Range::Choice(labels) => labels
                .iter()
                .position(|label| label.eq_ignore_ascii_case(text))
                .map(|index| index as f64),
        }
    }

    /// Whether hosts may automate the parameter.
    pub fn automatable(&self) -> bool {
        self.automation == Automation::Automatable
    }

    /// Whether a change of the parameter changes the plugin's latency.
    pub fn changes_latency(&self) -> bool {
        self.automation == Automation::ChangesLatency
    }
}

/// `plain` to `decimals` decimals, a value that rounds to 0 without the minus sign Rust's formatting keeps from a value
/// just below 0, or from -0.
fn decimal_text(plain: f64, decimals: usize) -> String {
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
        ];
        for range in tapers {
            let parameter = Parameter::new("p", "P", range, 0.0);
            for step in 0..=10_000 {
                let plain = parameter.plain(f64::from(step) / 10_000.0 + 1e-9);
                assert_eq!(
                    parameter.plain(parameter.normalized(plain)).to_bits(),
                    plain.to_bits(),
                    "{range:?} at {plain}"
                );
            }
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
}
