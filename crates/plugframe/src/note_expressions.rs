//! The note expressions a plugin has VST3 hosts list for its notes, in their note expression lanes.

use crate::event::Expression;
use crate::hashes::Hashes;
use crate::parameter::Parameter;
use crate::parameters::index_in;

/// A note expression as a VST3 host lists it for the plugin's notes (`Plugin::NOTE_EXPRESSIONS`): which one it is, its
/// names, its unit, its value before the host changes it, and the parameter it belongs to. Made with `new` or
/// `custom`, and read with the accessor of each property's name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteExpressionLane {
    expression: Expression,
    name: &'static str,
    short_name: &'static str,
    unit: &'static str,
    default: f32,
    bipolar: bool,
    parameter: Option<&'static str>,
}

impl NoteExpressionLane {
    /// The seven expressions plugframe names, in the order of `Expression`.
    pub const ALL: [Self; 7] = [
        Self::new(Expression::Volume),
        Self::new(Expression::Pan),
        Self::new(Expression::Tuning),
        Self::new(Expression::Vibrato),
        Self::new(Expression::Expression),
        Self::new(Expression::Brightness),
        Self::new(Expression::Pressure),
    ];

    /// `expression`, one plugframe names, with the name, the unit and the default it has: a volume in decibels at 0 dB,
    /// a tuning in semitones at 0, a pan and a brightness at the middle, an expression at its most, and a vibrato and a
    /// pressure at 0. One of the plugin's own (`Expression::Custom`) has no name yet: `custom` gives it one.
    pub const fn new(expression: Expression) -> Self {
        let (name, short_name, unit, default) = match expression {
            Expression::Volume => ("Volume", "Vol", "dB", 1.0),
            Expression::Pan => ("Pan", "Pan", "", 0.5),
            Expression::Tuning => ("Tuning", "Tun", "st", 0.0),
            Expression::Vibrato => ("Vibrato", "Vib", "", 0.0),
            Expression::Expression => ("Expression", "Expr", "", 1.0),
            Expression::Brightness => ("Brightness", "Brt", "", 0.5),
            Expression::Pressure => ("Pressure", "Pres", "", 0.0),
            Expression::Custom(_) => ("", "", "", 0.0),
        };
        Self {
            expression,
            name,
            short_name,
            unit,
            default,
            bipolar: matches!(expression, Expression::Pan | Expression::Tuning),
            parameter: None,
        }
    }

    /// The plugin's own expression `Expression::Custom(number)`, named `name`, 0 before the host changes it. Its number
    /// is what a host's project keeps of it, so that it never changes.
    pub const fn custom(number: u8, name: &'static str) -> Self {
        Self::new(Expression::Custom(number)).with_name(name)
    }

    /// The name hosts show, and the short one too until `with_short_name` gives another.
    pub const fn with_name(mut self, name: &'static str) -> Self {
        self.name = name;
        self.short_name = name;
        self
    }

    /// The name hosts show where they have little room, given after `with_name`, which sets it too.
    pub const fn with_short_name(mut self, short_name: &'static str) -> Self {
        self.short_name = short_name;
        self
    }

    /// The unit hosts show after a value.
    pub const fn with_unit(mut self, unit: &'static str) -> Self {
        self.unit = unit;
        self
    }

    /// The value a note has before the host changes it, in the expression's range (`Expression::range`).
    pub const fn with_default(mut self, default: f32) -> Self {
        self.default = default;
        self
    }

    /// Has hosts show it from its middle, as a pan's or a tuning's, which are so from the start.
    pub const fn bipolar(mut self) -> Self {
        self.bipolar = true;
        self
    }

    /// The parameter this expression is the note's own value of, by the parameter's id: a VST3 host shows them
    /// together, and the value's text is the parameter's, and so is the unit where the expression has none.
    pub const fn with_parameter(mut self, id: &'static str) -> Self {
        self.parameter = Some(id);
        self
    }

    /// The expression, which the plugin gets its changes as.
    pub const fn expression(&self) -> Expression {
        self.expression
    }

    /// The name hosts show.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The name hosts show where they have little room.
    pub const fn short_name(&self) -> &'static str {
        self.short_name
    }

    /// The unit hosts show after a value; empty for none.
    pub const fn unit(&self) -> &'static str {
        self.unit
    }

    /// The value a note has before the host changes it, in the expression's range.
    pub const fn default(&self) -> f32 {
        self.default
    }

    /// Whether hosts show it from its middle.
    pub const fn is_bipolar(&self) -> bool {
        self.bipolar
    }

    /// The id of the parameter it is the note's own value of, if it is one's.
    pub const fn parameter(&self) -> Option<&'static str> {
        self.parameter
    }
}

/// How many expressions there are: those plugframe names, and one of the plugin's own for each number.
const EXPRESSIONS: usize = NoteExpressionLane::ALL.len() + 256;

/// The place of `expression` among all there are.
const fn place(expression: Expression) -> usize {
    match expression {
        Expression::Volume => 0,
        Expression::Pan => 1,
        Expression::Tuning => 2,
        Expression::Vibrato => 3,
        Expression::Expression => 4,
        Expression::Brightness => 5,
        Expression::Pressure => 6,
        Expression::Custom(number) => NoteExpressionLane::ALL.len() + number as usize,
    }
}

/// Panics if `lanes` list an expression twice, one without a name, one whose default is not in its range, or one of a
/// parameter `parameters` have not or hide from hosts. Evaluated as a constant, it stops the plugin's build. `ids` are
/// `Hashes::ids(parameters)`.
pub(crate) const fn check(lanes: &[NoteExpressionLane], parameters: &[Parameter], ids: &Hashes) {
    let mut listed = [false; EXPRESSIONS];
    let mut each = 0;
    while each < lanes.len() {
        let lane = &lanes[each];
        let place = place(lane.expression);
        if listed[place] {
            panic!(
                "a note expression is listed twice (NOTE_EXPRESSIONS): list each once, and give each of the plugin's own a number of its own"
            );
        }
        listed[place] = true;
        if lane.name.is_empty() {
            panic!(
                "a note expression has no name (NOTE_EXPRESSIONS), which hosts show the user it by: make one of the plugin's own with NoteExpressionLane::custom"
            );
        }
        let range = lane.expression.range();
        if !(lane.default >= *range.start() && lane.default <= *range.end()) {
            panic!(
                "a note expression's default is not in its range (NOTE_EXPRESSIONS): Expression::range gives it"
            );
        }
        if let Some(id) = lane.parameter {
            match index_in(parameters, ids, id) {
                Some(index) if !parameters[index].is_hidden() => {}
                _ => panic!(
                    "a note expression is of a parameter the plugin has not, or hides from hosts (NOTE_EXPRESSIONS): with_parameter takes the id of one of PARAMETERS"
                ),
            }
        }
        each += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::Range;

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new("drive", "Drive", Range::Toggle, 0.0),
        Parameter::new("inside", "Inside", Range::Toggle, 0.0).hidden(),
    ];

    fn check(lanes: &[NoteExpressionLane]) {
        super::check(lanes, &PARAMETERS, &Hashes::ids(&PARAMETERS));
    }

    #[test]
    fn the_seven_and_the_plugin_s_own_pass_and_so_does_an_empty_list() {
        check(&[]);
        check(&NoteExpressionLane::ALL);
        check(&[
            NoteExpressionLane::new(Expression::Volume).with_default(4.0),
            NoteExpressionLane::custom(0, "Drive").with_parameter("drive"),
            NoteExpressionLane::custom(255, "Grain").with_default(1.0),
        ]);
    }

    #[test]
    #[should_panic(expected = "listed twice")]
    fn an_expression_listed_twice_is_refused() {
        check(&[
            NoteExpressionLane::custom(3, "Drive"),
            NoteExpressionLane::custom(3, "Grain"),
        ]);
    }

    #[test]
    #[should_panic(expected = "has no name")]
    fn an_expression_of_the_plugin_s_own_without_a_name_is_refused() {
        check(&[NoteExpressionLane::new(Expression::Custom(0))]);
    }

    #[test]
    #[should_panic(expected = "not in its range")]
    fn a_default_out_of_the_range_is_refused() {
        check(&[NoteExpressionLane::new(Expression::Tuning).with_default(121.0)]);
    }

    #[test]
    #[should_panic(expected = "not in its range")]
    fn a_default_that_is_no_number_is_refused() {
        check(&[NoteExpressionLane::new(Expression::Pan).with_default(f32::NAN)]);
    }

    #[test]
    #[should_panic(expected = "of a parameter the plugin has not")]
    fn a_parameter_there_is_not_is_refused() {
        check(&[NoteExpressionLane::custom(0, "Drive").with_parameter("driev")]);
    }

    #[test]
    #[should_panic(expected = "or hides from hosts")]
    fn a_hidden_parameter_is_refused() {
        check(&[NoteExpressionLane::custom(0, "Inside").with_parameter("inside")]);
    }
}
