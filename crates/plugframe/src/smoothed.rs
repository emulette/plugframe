//! A value that moves to each new target smoothly, so that a parameter's change does not click: linearly over a fixed
//! time (`Smoothed::new`), as a one-pole filter does, by a time constant (`Smoothed::one_pole`), or by a fixed ratio
//! each sample over a fixed time (`Smoothed::multiplicative`), which moves a cutoff, a Q or a gain evenly in octaves or
//! decibels. It gives a value for each sample, one by one (`Smoothed::advance`) or a slice of them (`Smoothed::fill`), or
//! the one after so many samples (`Smoothed::skip`). Allocates nothing: use it on the audio thread.

/// Where a one-pole value settles at its target: within this much of it, relative to the target where the target's
/// size is above 1. 10^-5 is -100 dB of a gain of 1, and a hundredth of a hertz of a cutoff of 1 kHz.
const SETTLED: f32 = 1e-5;

/// How a value moves to its target.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// By the same step each sample, over the ramp's length.
    Linear,
    /// By this share of what is left each sample, as a one-pole filter.
    OnePole { kept: f32 },
    /// By the same ratio each sample, over the ramp's length.
    Multiplicative,
}

/// A value moving toward its target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smoothed {
    current: f32,
    target: f32,
    /// What each sample of a ramp adds, or multiplies by where `multiplying`.
    step: f32,
    /// Whether the ramp multiplies by its step.
    multiplying: bool,
    /// The samples left in the ramp; for a one-pole value, 1 until it settles.
    left: u32,
    /// The samples a ramp takes.
    length: u32,
    kind: Kind,
}

impl Smoothed {
    /// A value at `value`, whose ramps are linear and take `seconds` at `sample_rate`.
    pub fn new(value: f32, seconds: f64, sample_rate: f64) -> Self {
        Self {
            current: value,
            target: value,
            step: 0.0,
            multiplying: false,
            left: 0,
            length: (seconds * sample_rate).round().max(1.0) as u32,
            kind: Kind::Linear,
        }
    }

    /// A value at `value` that moves toward each target as a one-pole low-pass filter does, of time constant `seconds`
    /// at `sample_rate`: each sample keeps α = e^(−1 / (`seconds` · `sample_rate`)) of what is left, so that it is 63 %
    /// of the way after `seconds`, and 99 % after 4.6 times that. It slows as it nears the target, which it takes once
    /// within 10^-5 of it, relative to the target where the target's size is above 1, or once what is left moves it by
    /// less than an `f32` can hold. A new target moves from where the value is. Where `seconds` · `sample_rate` is not above 0, as with a time constant or a sample rate of 0, each
    /// target is taken at once.
    pub fn one_pole(value: f32, seconds: f64, sample_rate: f64) -> Self {
        let samples = seconds * sample_rate;
        let kept = if samples > 0.0 {
            (-1.0 / samples).exp() as f32
        } else {
            0.0
        };
        Self {
            kind: Kind::OnePole { kept },
            ..Self::new(value, 0.0, 1.0)
        }
    }

    /// A value at `value` whose ramps take `seconds` at `sample_rate`, as `new`'s do, multiplying the value by the same
    /// ratio each sample rather than adding the same step: a cutoff or a Q moves evenly in octaves, a linear gain
    /// evenly in decibels. Only a value and a target both above 0 have a ratio between them: a ramp from or to 0 or
    /// below is linear.
    pub fn multiplicative(value: f32, seconds: f64, sample_rate: f64) -> Self {
        Self {
            kind: Kind::Multiplicative,
            ..Self::new(value, seconds, sample_rate)
        }
    }

    /// Moves from where the value is now toward `target`; a target it has already does nothing. A value jumps at once
    /// to a target that is not finite, as −∞ dB, and from one, which no ramp passes through.
    pub fn set_target(&mut self, target: f32) {
        if target == self.target {
            return;
        }
        self.target = target;
        if !target.is_finite() || !self.current.is_finite() {
            self.current = target;
            self.left = 0;
            return;
        }
        match self.kind {
            Kind::OnePole { .. } => self.left = 1,
            Kind::Multiplicative if self.current > 0.0 && target > 0.0 => {
                self.left = self.length;
                self.multiplying = true;
                let ratio = f64::from(target) / f64::from(self.current);
                self.step = ratio.powf(1.0 / f64::from(self.length)) as f32;
            }
            Kind::Linear | Kind::Multiplicative => {
                self.left = self.length;
                self.multiplying = false;
                self.step = (target - self.current) / self.length as f32;
            }
        }
    }

    /// The value for the next sample.
    pub fn advance(&mut self) -> f32 {
        if self.left == 0 {
            return self.current;
        }
        if let Kind::OnePole { kept } = self.kind {
            let before = self.current;
            self.current = self.target + (self.current - self.target) * kept;
            self.settle(before);
            return self.current;
        }
        self.left -= 1;
        self.current = if self.left == 0 {
            self.target
        } else if self.multiplying {
            self.current * self.step
        } else {
            self.current + self.step
        };
        self.current
    }

    /// Writes the next values, one a sample, as `advance` gives them.
    pub fn fill(&mut self, values: &mut [f32]) {
        for (index, value) in values.iter_mut().enumerate() {
            if self.settled() {
                values[index..].fill(self.current);
                return;
            }
            *value = self.advance();
        }
    }

    /// Moves on by `samples` without giving the values between, and gives the value it comes to, as the last of so many
    /// calls of `advance` within rounding: for a coefficient worked out once a block. For 0 samples, the current value.
    pub fn skip(&mut self, samples: usize) -> f32 {
        if self.left == 0 || samples == 0 {
            return self.current;
        }
        // In f64, so that a power or a product of many samples adds no rounding of its own.
        let current = f64::from(self.current);
        if let Kind::OnePole { kept } = self.kind {
            let target = f64::from(self.target);
            let kept = f64::from(kept).powf(samples as f64);
            let before = self.current;
            self.current = (target + (current - target) * kept) as f32;
            self.settle(before);
            return self.current;
        }
        let samples = u32::try_from(samples).map_or(self.left, |samples| samples.min(self.left));
        self.left -= samples;
        self.current = if self.left == 0 {
            self.target
        } else if self.multiplying {
            (current * f64::from(self.step).powf(f64::from(samples))) as f32
        } else {
            (current + f64::from(self.step) * f64::from(samples)) as f32
        };
        self.current
    }

    /// Takes a one-pole value to its target once it is within `SETTLED` of it, or once it did not move from `before`:
    /// a step smaller than half the spacing of `f32`s at the value rounds to none, as every step after it would. At
    /// 48 kHz a time constant of 10 ms stops so, a little farther from a target of 1 than `SETTLED`.
    fn settle(&mut self, before: f32) {
        let near = (self.current - self.target).abs() <= SETTLED * self.target.abs().max(1.0);
        if near || self.current == before {
            self.current = self.target;
            self.left = 0;
        }
    }

    /// The value `advance` last gave, or `skip` came to, without advancing.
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
    fn a_value_jumps_to_and_from_infinity() {
        for mut value in [
            Smoothed::new(0.0, 0.004, 1_000.0),
            Smoothed::one_pole(0.0, 0.004, 1_000.0),
            Smoothed::multiplicative(1.0, 0.004, 1_000.0),
        ] {
            value.set_target(f32::NEG_INFINITY);
            assert!(value.settled());
            assert_eq!(value.advance(), f32::NEG_INFINITY);
            value.set_target(-6.0);
            assert_eq!(value.advance(), -6.0);
            value.set_target(-12.0);
            assert!(!value.settled());
            assert!(value.advance().is_finite());
        }
    }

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

    #[test]
    fn a_one_pole_value_keeps_its_share_of_what_is_left_each_sample() {
        // A time constant of 4 samples.
        let mut value = Smoothed::one_pole(0.0, 0.004, 1_000.0);
        value.set_target(1.0);
        let kept = (-0.25f64).exp() as f32;
        let first = value.advance();
        assert!((first - (1.0 - kept)).abs() < 1e-6);
        let second = value.advance();
        assert!((second - (1.0 - kept * kept)).abs() < 1e-6);
        // 63 % of the way after the time constant.
        value.advance();
        assert!((value.advance() - (1.0 - (-1.0f32).exp())).abs() < 1e-5);
        assert!(!value.settled());
    }

    #[test]
    fn a_one_pole_value_settles_at_its_target_and_takes_each_at_once_without_a_time() {
        let mut value = Smoothed::one_pole(0.0, 0.004, 1_000.0);
        value.set_target(1_000.0);
        let mut samples = 0;
        while !value.settled() {
            value.advance();
            samples += 1;
        }
        assert_eq!(value.current(), 1_000.0);
        // Within 10^-5 of 1,000 is ln(10^5) time constants, rounded up.
        assert_eq!(samples, (4.0 * 1e5f64.ln()).ceil() as usize);
        let mut at_once = Smoothed::one_pole(0.0, 0.0, 48_000.0);
        at_once.set_target(0.5);
        assert_eq!(at_once.advance(), 0.5);
        assert!(at_once.settled());
    }

    #[test]
    fn a_one_pole_value_whose_steps_round_to_none_settles_at_its_target() {
        // A second at 48 kHz, 100 time constants, by `advance`, by `fill` and by `skip` a sample at a time.
        let run: [fn(&mut Smoothed); 3] = [
            |value| {
                for _ in 0..48_000 {
                    value.advance();
                }
            },
            |value| value.fill(&mut [0.0; 48_000]),
            |value| {
                for _ in 0..48_000 {
                    value.skip(1);
                }
            },
        ];
        for run in run {
            for (from, target) in [(0.0, 1.0), (1.0, 0.7), (100.0, 1_000.0)] {
                let mut value = Smoothed::one_pole(from, 0.01, 48_000.0);
                value.set_target(target);
                run(&mut value);
                assert!(value.settled(), "{from} to {target}");
                assert_eq!(value.current(), target);
            }
        }
    }

    #[test]
    fn a_multiplicative_ramp_moves_by_the_same_ratio_each_sample_to_its_target() {
        // From 100 Hz to 1,600 Hz, four octaves, in 4 samples: an octave each.
        let mut value = Smoothed::multiplicative(100.0, 0.004, 1_000.0);
        value.set_target(1_600.0);
        let ramp: Vec<f32> = (0..5).map(|_| value.advance()).collect();
        for (got, expected) in ramp.iter().zip([200.0, 400.0, 800.0, 1_600.0, 1_600.0]) {
            assert!((got - expected).abs() < 1e-3, "{got} for {expected}");
        }
        assert_eq!(ramp[3], 1_600.0, "the ramp ends at its target exactly");
        assert!(value.settled());
    }

    /// A value of each kind on its way from 100 to 1,600 over 100 samples, or with a time constant of as many, and a
    /// multiplicative one whose ramp to 0 is linear.
    fn moving() -> [Smoothed; 4] {
        let mut values = [
            Smoothed::new(100.0, 0.1, 1_000.0),
            Smoothed::one_pole(100.0, 0.1, 1_000.0),
            Smoothed::multiplicative(100.0, 0.1, 1_000.0),
            Smoothed::multiplicative(100.0, 0.1, 1_000.0),
        ];
        for (value, target) in values.iter_mut().zip([1_600.0, 1_600.0, 1_600.0, 0.0]) {
            value.set_target(target);
        }
        values
    }

    #[test]
    fn values_filled_are_those_advanced_to_the_bit() {
        for mut filled in moving() {
            let mut advanced = filled;
            // Within a ramp, onto its end, past it, and until the one-pole value settled.
            for samples in [0, 1, 60, 39, 7, 2_000, 5] {
                let mut values = vec![f32::NAN; samples];
                filled.fill(&mut values);
                for value in values {
                    assert_eq!(value.to_bits(), advanced.advance().to_bits());
                }
                assert_eq!(filled, advanced);
            }
            assert!(filled.settled());
        }
    }

    #[test]
    fn a_skip_comes_to_the_value_as_many_samples_advanced_come_to() {
        for start in moving() {
            for samples in [0, 1, 37, 99, 100, 101, 5_000, usize::MAX] {
                // Every kind has settled after thousands, and stays where it is from there.
                let mut advanced = start;
                for _ in 0..samples.min(5_000) {
                    advanced.advance();
                }
                let mut skipped = start;
                let value = skipped.skip(samples);
                assert_eq!(value, skipped.current());
                assert_eq!(skipped.settled(), advanced.settled(), "{samples}");
                if advanced.settled() {
                    assert_eq!(skipped, advanced, "{samples}: at the target exactly");
                }
                let difference = (value - advanced.current()).abs();
                assert!(difference < 0.02, "{samples}: {difference}");
            }
            // In parts, onto a ramp's end exactly.
            let mut parts = start;
            for samples in [30, 0, 45, 25] {
                parts.skip(samples);
            }
            let mut whole = start;
            whole.skip(100);
            assert!((parts.current() - whole.current()).abs() < 0.02);
            assert_eq!(parts.settled(), whole.settled());
        }
    }

    #[test]
    fn a_multiplicative_ramp_to_or_from_zero_is_linear() {
        let mut value = Smoothed::multiplicative(1.0, 0.004, 1_000.0);
        value.set_target(0.0);
        let ramp: Vec<f32> = (0..4).map(|_| value.advance()).collect();
        assert_eq!(ramp, [0.75, 0.5, 0.25, 0.0]);
        value.set_target(1.0);
        let ramp: Vec<f32> = (0..4).map(|_| value.advance()).collect();
        assert_eq!(ramp, [0.25, 0.5, 0.75, 1.0]);
    }
}
