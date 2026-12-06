//! A value that ramps linearly to each new target over a fixed time, so that a parameter's change does not click.
//! Allocates nothing: use it on the audio thread.

/// A value ramping toward its target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smoothed {
    current: f32,
    target: f32,
    step: f32,
    /// The samples left in the ramp.
    left: u32,
    /// The samples a ramp takes.
    length: u32,
}

impl Smoothed {
    /// A value at `value`, whose ramps take `seconds` at `sample_rate`.
    pub fn new(value: f32, seconds: f64, sample_rate: f64) -> Self {
        Self {
            current: value,
            target: value,
            step: 0.0,
            left: 0,
            length: (seconds * sample_rate).round().max(1.0) as u32,
        }
    }

    /// Ramps from where the value is now to `target`; a target it has already does nothing.
    pub fn set_target(&mut self, target: f32) {
        if target == self.target {
            return;
        }
        self.target = target;
        self.left = self.length;
        self.step = (target - self.current) / self.length as f32;
    }

    /// The value for the next sample.
    pub fn advance(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.current = if self.left == 0 {
                self.target
            } else {
                self.current + self.step
            };
        }
        self.current
    }

    /// The value `advance` last gave, without advancing.
    pub fn current(&self) -> f32 {
        self.current
    }

    /// Whether the value is at its target.
    pub fn settled(&self) -> bool {
        self.left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ramp_reaches_its_target_in_its_length() {
        let mut value = Smoothed::new(0.0, 0.004, 1_000.0);
        value.set_target(1.0);
        let ramp: Vec<f32> = (0..5).map(|_| value.advance()).collect();
        assert_eq!(ramp, [0.25, 0.5, 0.75, 1.0, 1.0]);
        assert!(value.settled());
    }

    #[test]
    fn a_new_target_ramps_from_where_the_value_is() {
        let mut value = Smoothed::new(0.0, 0.004, 1_000.0);
        value.set_target(1.0);
        value.advance();
        value.advance();
        value.set_target(0.0);
        assert_eq!(value.advance(), 0.375);
    }
}
