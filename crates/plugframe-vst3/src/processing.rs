//! Whether the host processes, as the controller asks before it takes a value (`setParamNormalized`): from a block to
//! the end of processing, or until no more blocks come, as a host may leave a plugin on that it gives no blocks, one the
//! user bypassed or one it runs only as it plays.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use plugframe::ProcessMode;

/// How long after a block a host that processes in time with playback has stopped, in milliseconds: the longest blocks
/// hosts give, of 8192 frames, last 372 ms at 22.05 kHz.
pub(crate) const STOPPED_MS: u64 = 500;

/// Whether the host processes. The audio thread notes when each block came, as the controller may be told a value long
/// after the last one with nothing having looked for blocks since. It reads the system's monotonic clock, which takes no
/// lock.
pub(crate) struct HostProcessing {
    /// When the host counts as stopped if no block comes before, in milliseconds since `made`; 0 while it is.
    until: AtomicU64,
    made: Instant,
}

impl Default for HostProcessing {
    fn default() -> Self {
        Self {
            until: AtomicU64::new(0),
            made: Instant::now(),
        }
    }
}

impl HostProcessing {
    /// The time now, as `block` and `is_on` take it.
    pub(crate) fn now(&self) -> Duration {
        self.made.elapsed()
    }

    /// On the audio thread, as a block in `mode` starts. Offline, any time may pass until the next, and only the host's
    /// word ends processing. Nothing here locks or allocates.
    pub(crate) fn block(&self, now: Duration, mode: ProcessMode) {
        let until = if mode == ProcessMode::Offline {
            u64::MAX
        } else {
            milliseconds(now).saturating_add(STOPPED_MS)
        };
        self.until.store(until, Ordering::Relaxed);
    }

    /// The host said that processing stops.
    pub(crate) fn stop(&self) {
        self.until.store(0, Ordering::Relaxed);
    }

    pub(crate) fn is_on(&self, now: Duration) -> bool {
        milliseconds(now) < self.until.load(Ordering::Relaxed)
    }
}

pub(crate) fn milliseconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processing_ends_as_the_host_says_so_or_in_time_with_playback_once_no_block_comes() {
        let at = Duration::from_millis;
        let host = HostProcessing::default();
        assert!(!host.is_on(at(0)), "before a block");
        for mode in [ProcessMode::Realtime, ProcessMode::Prefetch] {
            host.block(at(1000), mode);
            assert!(host.is_on(at(1000 + STOPPED_MS - 1)), "{mode:?}");
            host.block(at(1000 + STOPPED_MS - 1), mode);
            assert!(host.is_on(at(1000 + STOPPED_MS)), "{mode:?}, blocks come");
            assert!(!host.is_on(at(1000 + 2 * STOPPED_MS)), "{mode:?}, none do");
        }
        host.block(at(5000), ProcessMode::Offline);
        assert!(host.is_on(at(5000 + 100 * STOPPED_MS)), "a slow render");
        host.stop();
        assert!(!host.is_on(at(5000)));
    }
}
