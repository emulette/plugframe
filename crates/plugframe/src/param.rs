//! A handle to one of the plugin's parameters: its index, typed by its range, so that the processor and the editor read
//! and set it as the value it is (a gain as `f64`, a switch as `bool`, a choice as its index) rather than as a plain
//! `f64`. A handle is made as a constant from the plugin's parameters; one whose type does not fit the parameter's
//! range stops the build.

use std::marker::PhantomData;

use crate::parameter::{Parameter, Range};

mod sealed {
    pub trait Sealed {}
    impl Sealed for f64 {}
    impl Sealed for i32 {}
    impl Sealed for bool {}
    impl Sealed for usize {}
}

/// The kinds of range a value type reads.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Continuous,
    Steps,
    Toggle,
    Choice,
}

impl Kind {
    const fn of(range: &Range) -> Self {
        match range {
            Range::Linear { .. }
            | Range::Logarithmic { .. }
            | Range::Skewed { .. }
            | Range::Tapered(_) => Kind::Continuous,
            Range::Steps { .. } => Kind::Steps,
            Range::Toggle => Kind::Toggle,
            Range::Choice(_) | Range::SlottedChoice { .. } => Kind::Choice,
        }
    }
}

/// A parameter's value as the plugin reads it: `f64` for a linear, logarithmic, skewed or tapered range, `i32` for
/// whole-number steps, `bool` for a toggle, `usize` for a choice's index.
pub trait Value: sealed::Sealed + Copy {
    #[doc(hidden)]
    const KIND: Kind;
    /// The value of the plain value `plain`, which the parameter's range keeps to its values.
    fn from_plain(plain: f64) -> Self;
    /// The plain value of the value.
    fn to_plain(self) -> f64;
}

impl Value for f64 {
    const KIND: Kind = Kind::Continuous;

    fn from_plain(plain: f64) -> Self {
        plain
    }

    fn to_plain(self) -> f64 {
        self
    }
}

impl Value for i32 {
    const KIND: Kind = Kind::Steps;

    fn from_plain(plain: f64) -> Self {
        plain.round() as i32
    }

    fn to_plain(self) -> f64 {
        f64::from(self)
    }
}

impl Value for bool {
    const KIND: Kind = Kind::Toggle;

    fn from_plain(plain: f64) -> Self {
        plain >= 0.5
    }

    fn to_plain(self) -> f64 {
        f64::from(u8::from(self))
    }
}

impl Value for usize {
    const KIND: Kind = Kind::Choice;

    fn from_plain(plain: f64) -> Self {
        plain.round() as usize
    }

    fn to_plain(self) -> f64 {
        self as f64
    }
}

/// The parameter at an index of the plugin's parameters, read as `T`. It stands for the index wherever plugframe takes
/// one.
#[derive(Debug)]
pub struct Param<T: Value> {
    index: usize,
    /// The parameter's default plain value, which a text read without the plugin's values reads (`Values`).
    default: f64,
    value: PhantomData<fn() -> T>,
}

impl<T: Value> Clone for Param<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Value> Copy for Param<T> {}

impl<T: Value> Param<T> {
    /// The parameter at `index` of `parameters`, the plugin's `PARAMETERS`. As a constant, an index past the last or a
    /// type that does not read the parameter's range stops the build.
    ///
    /// # Panics
    ///
    /// Where `index` is past the last parameter, or `T` does not read the parameter's range.
    pub const fn new(parameters: &[Parameter], index: usize) -> Self {
        if Kind::of(&parameters[index].range) as u8 != T::KIND as u8 {
            panic!(
                "a parameter handle's type does not fit the parameter's range: f64 reads a linear, logarithmic, skewed or tapered range, i32 steps, bool a toggle, usize a choice"
            );
        }
        Self {
            index,
            default: parameters[index].default,
            value: PhantomData,
        }
    }

    /// The parameter's index, as hosts list the parameters.
    pub const fn index(self) -> usize {
        self.index
    }

    /// The parameter's default plain value.
    pub(crate) const fn default_plain(self) -> f64 {
        self.default
    }
}

impl Param<bool> {
    /// The host bypass, which plugframe adds after `parameters`, the plugin's `PARAMETERS`.
    pub const fn bypass(parameters: &[Parameter]) -> Self {
        Self {
            index: parameters.len(),
            default: 0.0,
            value: PhantomData,
        }
    }
}

impl<T: Value> From<Param<T>> for usize {
    fn from(param: Param<T>) -> Self {
        param.index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameters::Parameters;

    const LIST: [Parameter; 4] = [
        Parameter::new(
            "gain",
            "Gain",
            Range::Logarithmic {
                min: 0.25,
                max: 4.0,
            },
            1.0,
        ),
        Parameter::new("taps", "Taps", Range::Steps { min: -2, max: 6 }, 0.0),
        Parameter::new("phase", "Phase", Range::Toggle, 0.0),
        Parameter::new("mode", "Mode", Range::Choice(&["A", "B", "C"]), 0.0),
    ];
    const GAIN: Param<f64> = Param::new(&LIST, 0);
    const TAPS: Param<i32> = Param::new(&LIST, 1);
    const PHASE: Param<bool> = Param::new(&LIST, 2);
    const MODE: Param<usize> = Param::new(&LIST, 3);
    const BYPASS: Param<bool> = Param::bypass(&LIST);

    #[test]
    fn each_handle_reads_and_sets_its_parameter_as_its_type() {
        let parameters = Parameters::new(&LIST);
        assert_eq!(parameters.value(GAIN), 1.0);
        assert!(parameters.set_value(GAIN, 2.0));
        assert!((parameters.value(GAIN) - 2.0).abs() < 1e-12);
        assert!(parameters.set_value(TAPS, -2));
        assert_eq!(parameters.value(TAPS), -2);
        assert!(parameters.set_value(PHASE, true));
        assert!(parameters.value(PHASE));
        assert!(parameters.set_value(MODE, 2));
        assert_eq!(parameters.value(MODE), 2);
        assert!(!parameters.value(BYPASS));
        assert!(parameters.set_value(BYPASS, true));
        assert!(parameters.bypassed());
    }

    #[test]
    #[should_panic(expected = "does not fit")]
    fn a_type_that_does_not_read_the_range_fails() {
        Param::<bool>::new(&LIST, 0);
    }
}
