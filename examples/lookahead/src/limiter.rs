//! The gain of a lookahead limiter, which the plugin applies to the audio it delays by the same lookahead.

/// The largest of the last `window` values pushed, kept as a ring of the values that can still be the largest: the
/// oldest is the largest, and a new value pushes out every smaller one before it. It allocates only as it is made.
struct Peaks {
    /// How many values the window spans.
    window: u64,
    /// How many values were pushed, which tells how old an entry is.
    pushed: u64,
    /// The entries' values, falling from the oldest to the newest.
    values: Vec<f32>,
    /// When each entry was pushed.
    times: Vec<u64>,
    /// The ring's slot of the oldest entry.
    head: usize,
    /// How many entries there are.
    len: usize,
}

impl Peaks {
    /// An empty window of `window` values.
    fn new(window: usize) -> Self {
        Self {
            window: window as u64,
            pushed: 0,
            values: vec![0.0; window],
            times: vec![0; window],
            head: 0,
            len: 0,
        }
    }

    /// Forgets every value pushed.
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Pushes `value`; the largest of the window it ends.
    fn push(&mut self, value: f32) -> f32 {
        let slots = self.values.len();
        while self.len > 0 && self.times[self.head] + self.window <= self.pushed {
            self.head = (self.head + 1) % slots;
            self.len -= 1;
        }
        while self.len > 0 && self.values[(self.head + self.len - 1) % slots] <= value {
            self.len -= 1;
        }
        let slot = (self.head + self.len) % slots;
        self.values[slot] = value;
        self.times[slot] = self.pushed;
        self.len += 1;
        self.pushed += 1;
        self.values[self.head]
    }
}

/// The mean of the last values pushed, from a running sum; as many as it was made for, which start as 1.
struct Average {
    values: Vec<f64>,
    /// The ring's slot of the oldest value, which the next one replaces.
    position: usize,
    sum: f64,
}

impl Average {
    /// The mean of `window` values, all 1.
    fn new(window: usize) -> Self {
        Self {
            values: vec![1.0; window],
            position: 0,
            sum: window as f64,
        }
    }

    /// Makes every value 1 again.
    fn clear(&mut self) {
        self.values.fill(1.0);
        self.position = 0;
        self.sum = self.values.len() as f64;
    }

    /// Pushes `value`; the mean of the values it ends.
    fn push(&mut self, value: f64) -> f64 {
        self.sum += value - self.values[self.position];
        self.values[self.position] = value;
        self.position = (self.position + 1) % self.values.len();
        self.sum / self.values.len() as f64
    }
}

/// How much of the way to a higher target the gain goes each frame, so that it covers 63% of it in `release_ms`.
fn coefficient(release_ms: f64, sample_rate: f64) -> f64 {
    1.0 - (-1.0 / (release_ms * 0.001 * sample_rate)).exp()
}

/// The gain for a limiter that looks `lookahead` frames ahead. Each input frame pushed gives the gain for the frame
/// `lookahead` before it, which the plugin outputs now, delayed by exactly that: the gain is made from the frame it is
/// for and the `lookahead` that follow, so it is already down when a peak reaches the output.
///
/// Three stages make it. The window's largest peak gives the gain it needs to stay at the ceiling. That gain falls at
/// once and rises toward the need at the release's rate. A mean over the last `lookahead + 1` of those gains turns each
/// fall into a ramp as long as the lookahead, which ends as the peak reaches the output. Every gain in the mean was
/// made from a window that holds the frame being output, so none is above what that frame needs, and neither is their
/// mean: no frame comes out above the ceiling. A change of the ceiling reaches the gain over the next lookahead.
pub struct Limiter {
    peaks: Peaks,
    average: Average,
    /// The ceiling as an amplitude.
    ceiling: f64,
    sample_rate: f64,
    /// How far the released gain moves toward a higher target each frame.
    coefficient: f64,
    /// The gain after the release: it falls to the need at once and rises toward it at the release's rate.
    released: f64,
}

impl Limiter {
    /// A limiter looking `lookahead` frames ahead at `sample_rate`, with the ceiling as an amplitude and the release's
    /// time constant in ms.
    pub fn new(lookahead: usize, sample_rate: f64, ceiling: f64, release_ms: f64) -> Self {
        Self {
            peaks: Peaks::new(lookahead + 1),
            average: Average::new(lookahead + 1),
            ceiling,
            sample_rate,
            coefficient: coefficient(release_ms, sample_rate),
            released: 1.0,
        }
    }

    /// Takes a new ceiling, as an amplitude, and release time constant, in ms, for the frames that follow.
    pub fn set(&mut self, ceiling: f64, release_ms: f64) {
        self.ceiling = ceiling;
        self.coefficient = coefficient(release_ms, self.sample_rate);
    }

    /// Forgets the audio it saw: no peaks, no gain reduction.
    pub fn clear(&mut self) {
        self.peaks.clear();
        self.average.clear();
        self.released = 1.0;
    }

    /// Takes in the newest frame, whose largest sample across the channels is `peak` in magnitude; the gain for the
    /// frame `lookahead` before it.
    pub fn gain(&mut self, peak: f32) -> f32 {
        let loudest = f64::from(self.peaks.push(peak));
        let needed = (self.ceiling / loudest).min(1.0);
        self.released = if needed < self.released {
            needed
        } else {
            self.released + (needed - self.released) * self.coefficient
        };
        self.average.push(self.released) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOKAHEAD: usize = 64;
    const CEILING: f64 = 0.25;

    /// Noise that swells and fades, so that peaks come in every size and spacing.
    fn signal(length: usize) -> Vec<f32> {
        let mut state = 1u32;
        (0..length)
            .map(|frame| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                noise * (frame as f32 / 50.0).sin().abs()
            })
            .collect()
    }

    #[test]
    fn no_frame_comes_out_above_the_ceiling_delayed_by_the_lookahead() {
        let input = signal(20_000);
        let mut limiter = Limiter::new(LOOKAHEAD, 48_000.0, CEILING, 50.0);
        let mut limited = false;
        for (frame, &sample) in input.iter().enumerate() {
            let gain = f64::from(limiter.gain(sample.abs()));
            let delayed = frame
                .checked_sub(LOOKAHEAD)
                .map_or(0.0, |at| f64::from(input[at]));
            assert!(
                (delayed * gain).abs() <= CEILING + 1e-6,
                "frame {frame}: {} is above the ceiling",
                delayed * gain
            );
            limited |= gain < 1.0;
        }
        assert!(limited);
    }

    #[test]
    fn a_cleared_limiter_has_no_gain_reduction() {
        let mut limiter = Limiter::new(LOOKAHEAD, 48_000.0, CEILING, 50.0);
        for _ in 0..1_000 {
            limiter.gain(1.0);
        }
        assert!(limiter.gain(1.0) < 1.0);
        limiter.clear();
        assert_eq!(limiter.gain(0.1), 1.0);
    }
}
