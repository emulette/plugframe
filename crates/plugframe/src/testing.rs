//! A host for a plugin's tests, without a format: the instance as a format's adapter holds it, set up and processed
//! block by block as a host does, its editor's context and its state, so that a plugin's tests need neither a format
//! nor `wrapper`.
//!
//! ```
//! # use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup};
//! # struct Silence;
//! # impl Processor for Silence {
//! #     fn process(&mut self, block: &mut Block<'_, '_>) {
//! #         for channel in block.channels() {
//! #             channel.fill(0.0);
//! #         }
//! #     }
//! #     fn reset(&mut self) {}
//! # }
//! # struct Mute;
//! # impl Plugin for Mute {
//! #     const NAME: &'static str = "Mute";
//! #     const VENDOR: &'static str = "plugframe";
//! #     const VERSION: &'static str = "0";
//! #     const PARAMETERS: &'static [Parameter] = &[];
//! #     type Processor = Silence;
//! #     fn new() -> Self {
//! #         Mute
//! #     }
//! #     fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Silence, PluginError> {
//! #         Ok(Silence)
//! #     }
//! # }
//! use plugframe::testing::TestHost;
//! use plugframe::{ProcessMode, Transport};
//!
//! let mut host = TestHost::<Mute>::new();
//! host.activate(48_000.0, 512, ProcessMode::Realtime).unwrap();
//! let mut left = [0.5f32; 64];
//! let mut right = [0.5f32; 64];
//! host.process(&mut [&mut left, &mut right], Transport::default());
//! assert!(left.iter().all(|&sample| sample == 0.0));
//! ```

use std::rc::Rc;
use std::sync::Arc;

use crate::block::Transport;
use crate::editor::{EditorContext, HostEdits, NoHost};
use crate::parameters::Parameters;
use crate::plugin::{Plugin, PluginError, ProcessMode, Role, StateKind};
use crate::wrapper::{Active, Instance, Processing};

/// One instance of `P`, as a host holds it: stereo unless `with_channels` says otherwise, its editor's edits reaching
/// the host `with_host` gives, or none.
pub struct TestHost<P: Plugin> {
    instance: Instance<P>,
    host: Rc<dyn HostEdits>,
    /// The processor, from `activate` to `deactivate`, and the mode processing was set up in.
    active: Option<(Active<P>, ProcessMode)>,
}

impl<P: Plugin> Default for TestHost<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: Plugin> TestHost<P> {
    /// A new instance, stereo, its parameters where the plugin's `initial_values` sets them, and its edits reaching no
    /// host: they set the parameters alone.
    pub fn new() -> Self {
        Self {
            instance: Instance::new(),
            host: Rc::new(NoHost),
            active: None,
        }
    }

    /// The instance with `channels` main channels, mono or stereo, as a host sets its buses before processing.
    pub fn with_channels(self, channels: usize) -> Self {
        self.instance.set_channels(channels);
        self
    }

    /// The instance with its editor's edits, and those through the context outside it, reaching `host`, as a test that
    /// records them gives.
    pub fn with_host(mut self, host: Rc<dyn HostEdits>) -> Self {
        self.host = host;
        self
    }

    pub fn plugin(&self) -> &P {
        &self.instance.plugin
    }

    pub fn parameters(&self) -> &Arc<Parameters> {
        &self.instance.parameters
    }

    /// Tells the plugin what the instance is to its host, as an AAX host does before processing is set up.
    pub fn set_role(&self, role: Role) {
        self.instance.plugin.set_role(role);
    }

    /// Gives the plugin its context outside the editor, as an AAX host does on its main thread.
    pub fn give_host_context(&self) {
        self.instance.plugin.host_context(self.editor_context());
    }

    /// The context an editor of the instance reads and changes it through, with the latency and set-up processing has.
    pub fn editor_context(&self) -> EditorContext {
        self.instance.editor_context(Rc::clone(&self.host))
    }

    /// Sets processing up at `sample_rate`, in blocks of up to `max_frames`, in `mode`, and makes the processor, as a
    /// host does as processing starts; the latency the host is told.
    pub fn activate(
        &mut self,
        sample_rate: f64,
        max_frames: usize,
        mode: ProcessMode,
    ) -> Result<u32, PluginError> {
        self.active = None;
        self.instance.set_up(Processing {
            sample_rate,
            max_frames,
            mode,
        });
        let (active, latency) = self.instance.activate()?;
        self.active = Some((active, mode));
        Ok(latency)
    }

    /// Ends processing, dropping the processor, as a host does as processing stops.
    pub fn deactivate(&mut self) {
        self.active = None;
    }

    /// Whether the instance has a processor: `activate` made one, and `deactivate` has not dropped it.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Processes `channels` in place as one host block with `transport`, without a key; nothing while the instance is
    /// not active.
    pub fn process(&mut self, channels: &mut [&mut [f32]], transport: Transport) {
        self.process_keyed(channels, None, transport);
    }

    /// Processes `channels` in place as `process` does, with `key` as the block's key input, each of its channels as
    /// long as the block's; `None` for no key, as a host that gives none. A plugin without a key input
    /// (`Plugin::SIDECHAIN` false) gets none, as from every host.
    pub fn process_keyed(
        &mut self,
        channels: &mut [&mut [f32]],
        key: Option<&[&[f32]]>,
        transport: Transport,
    ) {
        let Some((active, mode)) = &mut self.active else {
            return;
        };
        active.hold_key(key.filter(|_| P::SIDECHAIN));
        active.process(channels, &self.instance.parameters, transport, *mode);
    }

    /// Sets the parameter at `index`, an index or a `Param`, to `normalized` from frame `frame` of the next block on, as
    /// a host's automation within a block does; at once while the instance is not active.
    pub fn change_at(&mut self, index: impl Into<usize>, frame: usize, normalized: f64) {
        let index = index.into();
        match &mut self.active {
            Some((active, _)) => {
                active.change_at(&self.instance.parameters, index, frame, normalized);
            }
            None => {
                self.instance.parameters.set_normalized(index, normalized);
            }
        }
    }

    /// How far the processor lowered the gain over the last block, in decibels; 0 while the instance is not active.
    pub fn gain_reduction(&self) -> f32 {
        self.active
            .as_ref()
            .map_or(0.0, |(active, _)| active.gain_reduction())
    }

    /// Clears what the processor holds, as a host's reset does.
    pub fn reset(&mut self) {
        if let Some((active, _)) = &mut self.active {
            active.reset();
        }
    }

    /// The latency the host was last told.
    pub fn latency(&self) -> u32 {
        self.instance.latency()
    }

    /// Whether the parameters give a latency other than the one the host was last told, as after an edit of a
    /// parameter that changes it: a host then activates the instance again.
    pub fn latency_changes(&self) -> bool {
        self.instance.latency_changes()
    }

    /// The state a host saves for `kind`.
    pub fn save(&self, kind: StateKind) -> Vec<u8> {
        self.instance.save(kind)
    }

    /// Takes back a state `save` gave.
    pub fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        self.instance.restore(bytes, kind)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::block::Block;
    use crate::param::Param;
    use crate::parameter::{Automation, Parameter, Range};
    use crate::plugin::{Processor, Setup};

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 1.0),
        Parameter::new("delay", "Delay", Range::Steps { min: 0, max: 4 }, 0.0)
            .with_automation(Automation::ChangesLatency),
    ];
    const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
    const DELAY: Param<i32> = Param::new(&PARAMETERS, 1);

    /// The input times the gain, plus the key's first channel; its gain reduction the gain's, in decibels.
    struct Keyed {
        reduction: f32,
    }

    impl Processor for Keyed {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let gain = block.value(GAIN) as f32;
            let key = block.key().map(|key| key[0]);
            for channel in block.channels() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = *sample * gain + key.map_or(0.0, |key| key[frame]);
                }
            }
            self.reduction = -20.0 * gain.log10();
        }

        fn gain_reduction(&self) -> f32 {
            self.reduction
        }

        fn reset(&mut self) {}
    }

    struct Tested {
        roles: Mutex<Vec<Role>>,
    }

    impl Plugin for Tested {
        const NAME: &'static str = "Tested";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const SIDECHAIN: bool = true;
        type Processor = Keyed;

        fn new() -> Self {
            Tested {
                roles: Mutex::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.value(DELAY) as u32
        }

        fn set_role(&self, role: Role) {
            self.roles
                .lock()
                .expect(crate::errors::TEST_LOCK)
                .push(role);
        }
    }

    #[test]
    fn a_test_host_processes_blocks_with_the_key_and_reads_the_gain_reduction() {
        let mut host = TestHost::<Tested>::new().with_channels(1);
        host.set_role(Role::AudioSuite);
        assert_eq!(
            host.plugin()
                .roles
                .lock()
                .expect(crate::errors::TEST_LOCK)
                .as_slice(),
            [Role::AudioSuite]
        );
        let mut samples = [1.0f32; 4];
        // Not active: nothing is processed.
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(samples, [1.0; 4]);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Offline).ok(),
            Some(0)
        );
        host.change_at(GAIN, 0, 0.5);
        let key = [0.25f32; 4];
        host.process_keyed(&mut [&mut samples], Some(&[&key]), Transport::default());
        assert_eq!(samples, [0.75; 4]);
        assert!((host.gain_reduction() - 6.02).abs() < 0.01);
        // The editor's context reads the set-up and the latency.
        let context = host.editor_context();
        assert_eq!(context.latency(), Some(0));
        assert_eq!(context.setup().map(|setup| setup.channels), Some(1));
    }

    /// `Tested`'s processor, without a key input.
    struct Unkeyed;

    impl Plugin for Unkeyed {
        const NAME: &'static str = "Unkeyed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Keyed;

        fn new() -> Self {
            Unkeyed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }
    }

    #[test]
    fn a_plugin_without_a_key_input_gets_no_key() {
        let mut host = TestHost::<Unkeyed>::new().with_channels(1);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(0)
        );
        let mut samples = [1.0f32; 4];
        let key = [0.25f32; 4];
        host.process_keyed(&mut [&mut samples], Some(&[&key]), Transport::default());
        assert_eq!(samples, [1.0; 4]);
    }

    #[test]
    fn a_test_host_saves_restores_and_tells_a_new_latency() {
        let mut host = TestHost::<Tested>::new();
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(0)
        );
        host.deactivate();
        assert!(!host.is_active());
        host.change_at(DELAY, 0, 1.0);
        assert!(host.latency_changes());
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(4)
        );
        let saved = host.save(StateKind::Project);
        let other = TestHost::<Tested>::new();
        assert!(other.restore(&saved, StateKind::Project).is_ok());
        assert_eq!(other.parameters().value(DELAY), 4);
    }
}
