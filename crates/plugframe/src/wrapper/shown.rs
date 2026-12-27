//! The values of the read-only parameters a host was given, so that it is given each again only once it changed.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::parameter::Parameter;
use crate::parameters::Parameters;

/// The normalized value the host was last given of each read-only parameter (`Parameter::read_only`), for a format
/// that gives its hosts values from the audio thread. The host reads the default as it takes the parameters.
pub struct Shown {
    /// Each parameter's index and the value, as `f64` bits.
    given: Box<[(usize, AtomicU64)]>,
}

impl Shown {
    /// The host knows each read-only parameter of `list` at its default.
    pub fn new(list: &[Parameter]) -> Self {
        Self {
            given: list
                .iter()
                .enumerate()
                .filter(|(_, parameter)| parameter.is_read_only())
                .map(|(index, parameter)| {
                    let default = parameter.default_normalized();
                    (index, AtomicU64::new(default.to_bits()))
                })
                .collect(),
        }
    }

    /// Has `give` give the host each read-only parameter whose value in `parameters` is not the one it was last given:
    /// its index and its normalized value. `give` says whether the host took it; one it did not comes again the next
    /// time. Called on the audio thread, one call at a time; allocates nothing.
    pub fn give(&self, parameters: &Parameters, mut give: impl FnMut(usize, f64) -> bool) {
        for (index, given) in &self.given {
            let value = parameters.normalized(*index);
            if value.to_bits() != given.load(Ordering::Relaxed) && give(*index, value) {
                given.store(value.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::Range;

    #[test]
    fn a_value_is_given_once_it_changed_until_the_host_takes_it() {
        const LIST: [Parameter; 3] = [
            Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
            Parameter::new("level", "Level", Range::Linear { min: 0.0, max: 1.0 }, 0.0).read_only(),
            Parameter::new("step", "Step", Range::Linear { min: 0.0, max: 1.0 }, 0.0)
                .with_interval(0.5)
                .read_only(),
        ];
        let parameters = Parameters::new(&LIST);
        let shown = Shown::new(&LIST);
        let given = |takes: bool| {
            let mut given = Vec::new();
            shown.give(&parameters, |index, value| {
                given.push((index, value));
                takes
            });
            given
        };
        parameters.set_normalized(0usize, 0.5);
        assert_eq!(given(true), [], "a host's own, and a default");
        parameters.show(1, 0.25);
        assert_eq!(given(false), [(1, 0.25)]);
        assert_eq!(given(true), [(1, 0.25)]);
        assert_eq!(given(true), []);

        parameters.show(2, 0.31);
        assert_eq!(given(true), [(2, 0.5)]);
        parameters.show(2, 0.34);
        assert_eq!(given(true), [], "the same interval");
    }
}
