//! The parameters as CLAP hosts see them: plain values, from each parameter's least to its most, each in the module of
//! its group, the changes hosts send as events, each at its frame, and the values of the read-only ones, which the
//! plugin sends. After a change to a parameter that changes the latency, the main thread asks the host once to restart
//! an active plugin whose latency changed, which activates it again with the new latency.

use std::ffi::CStr;
use std::fmt;
use std::fmt::Write;
use std::sync::atomic::Ordering;

use clack_extensions::params::{
    ParamDisplayWriter, ParamInfo, ParamInfoFlags, ParamInfoWriter, ParamRescanFlags,
    PluginAudioProcessorParams, PluginMainThreadParams,
};
use clack_plugin::events::Pckn;
use clack_plugin::events::event_types::ParamValueEvent;
use clack_plugin::events::io::{InputEvents, OutputEvents};
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::utils::{ClapId, Cookie};
use plugframe::wrapper;

use crate::ClapPlugin;
use crate::plugin::{MainThread, Shared};
use crate::processor::AudioProcessor;
use crate::text;

/// A change of a parameter the host sends.
enum Taken {
    /// To the normalized value.
    Value(f64),
    /// Of the modulation's amount, in plain units.
    Modulation(f64),
}

/// Takes the parameter changes in `events`, each as `take` gets it: the parameter's index, the event's frame within the
/// block, and the change; the modulations only of the modulatable parameters. A modulation of one note, key or channel
/// is left out, as plugframe has no parameter of one note. A parameter that changes the latency changes at once;
/// whether one did. Allocates nothing.
fn take_changes<P: ClapPlugin>(
    events: &InputEvents,
    shared: &Shared<'_, P>,
    mut take: impl FnMut(usize, usize, Taken),
) -> bool {
    let instance = &shared.instance;
    let mut latency = false;
    for event in events {
        let value = match event.as_core_event() {
            Some(CoreEventSpace::ParamValue(value)) => value,
            Some(CoreEventSpace::ParamMod(modulation)) => {
                if let Some((index, parameter)) = modulation
                    .param_id()
                    .and_then(|id| instance.parameters.by_id(id.get()))
                    && parameter.modulatable()
                    && modulation.pckn().matches_all()
                {
                    take(
                        index,
                        event.header().time() as usize,
                        Taken::Modulation(modulation.amount()),
                    );
                }
                continue;
            }
            _ => continue,
        };
        let Some((index, parameter)) = value
            .param_id()
            .and_then(|id| instance.parameters.by_id(id.get()))
        else {
            continue;
        };
        if parameter.changes_latency() {
            latency |= instance.parameters.set_plain(index, value.value());
        } else {
            take(
                index,
                event.header().time() as usize,
                Taken::Value(parameter.normalized(value.value())),
            );
        }
    }
    latency
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// After a state or a preset set the parameters: the host reads their values again, an active plugin whose latency
    /// they changed asks to be restarted, and a host that shows the plugin's curves is told they changed.
    pub(crate) fn values_changed(&self) {
        if let Some(params) = &self.params {
            params.rescan(&self.host, ParamRescanFlags::VALUES);
        }
        self.restart_if_latency_changed();
        self.tell_curves(true);
    }

    /// Asks the host to restart the plugin if it is active and the latency changed, as a CLAP host takes a new latency
    /// only as it activates the plugin; once, until the host activates it again.
    pub(crate) fn restart_if_latency_changed(&self) {
        if self.shared.active.load(Ordering::Acquire)
            && self.shared.instance.latency_changes()
            && !self.shared.restart_asked.swap(true, Ordering::AcqRel)
        {
            self.host.request_restart();
        }
    }
}

impl<P: ClapPlugin> PluginMainThreadParams for MainThread<'_, P> {
    fn count(&self) -> u32 {
        self.shared.instance.parameters.count() as u32
    }

    fn get_info(&self, param_index: u32, info: &mut ParamInfoWriter) {
        let parameters = &self.shared.instance.parameters;
        let index = param_index as usize;
        let (Some(parameter), Some((name, _))) = (
            parameters.info(index),
            self.shared.instance.parameter_names(index),
        ) else {
            return;
        };
        let mut flags = ParamInfoFlags::empty();
        if parameter.automatable() {
            flags |= ParamInfoFlags::IS_AUTOMATABLE;
        }
        if parameter.step_count() > 0 {
            flags |= ParamInfoFlags::IS_STEPPED;
        }
        if wrapper::range_shape(&parameter.range()).list {
            flags |= ParamInfoFlags::IS_ENUM;
        }
        if index == parameters.bypass_index() {
            flags |= ParamInfoFlags::IS_BYPASS;
        }
        if parameter.modulatable() {
            flags |= ParamInfoFlags::IS_MODULATABLE;
        }
        if parameter.is_read_only() {
            flags |= ParamInfoFlags::IS_READONLY;
        }
        if parameter.is_hidden() {
            flags |= ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY;
        }
        if parameter.is_wrapping() {
            flags |= ParamInfoFlags::IS_PERIODIC;
        }
        let (min, max) = parameter.bounds();
        info.set(&ParamInfo {
            id: ClapId::new(parameter.numeric_id()),
            flags,
            cookie: Cookie::empty(),
            name: text::fitting(&name, text::NAME_BYTES).as_bytes(),
            module: text::fitting(parameter.group(), text::PATH_BYTES).as_bytes(),
            min_value: min,
            max_value: max,
            default_value: wrapper::host_plain(parameter, parameter.default()),
        });
    }

    fn get_value(&self, param_id: ClapId) -> Option<f64> {
        let parameters = &self.shared.instance.parameters;
        let (index, parameter) = parameters.by_id(param_id.get())?;
        Some(wrapper::host_plain(parameter, parameters.plain(index)))
    }

    fn value_to_text(
        &self,
        param_id: ClapId,
        value: f64,
        writer: &mut ParamDisplayWriter,
    ) -> fmt::Result {
        let instance = &self.shared.instance;
        let (index, _) = instance
            .parameters
            .by_id(param_id.get())
            .ok_or(fmt::Error)?;
        let value = instance.value_text(index, value, true).ok_or(fmt::Error)?;
        writer.write_str(text::fitting(&value.text, writer.remaining_len()))
    }

    fn text_to_value(&self, param_id: ClapId, text: &CStr) -> Option<f64> {
        let instance = &self.shared.instance;
        let (index, parameter) = instance.parameters.by_id(param_id.get())?;
        let plain = instance.parse_value(index, text.to_str().ok()?)?;
        Some(wrapper::host_plain(parameter, plain))
    }

    /// Changes the host sends while the plugin is inactive: the next activation takes the latency they give. The
    /// editor's edits go out.
    fn flush(&self, input: &InputEvents, output: &mut OutputEvents) {
        let parameters = &self.shared.instance.parameters;
        // Inactive, nothing is modulated: activation starts every amount at 0.
        take_changes(input, self.shared, |index, _, taken| {
            if let Taken::Value(normalized) = taken {
                wrapper::set_by_host(parameters, index, normalized);
            }
        });
        self.shared.edits.send(output, self.shared.host);
        self.shared.ask_to_tell_curves();
    }
}

impl<P: ClapPlugin> AudioProcessor<'_, P> {
    /// Takes the changes the host sends while the plugin is active, each from its frame of the block to come; after a
    /// change of a parameter that changes the latency, the main thread's call asks the host to restart the plugin if
    /// the latency changed.
    pub(crate) fn take_changes(&mut self, input: &InputEvents) {
        self.take_changes_from(input, |frame| frame);
    }

    /// Takes the changes as `take_changes` does, each from the frame of the block to come that `from` gives for its
    /// event's.
    fn take_changes_from(&mut self, input: &InputEvents, from: impl Fn(usize) -> usize) {
        let shared = self.shared;
        let active = &mut self.active;
        if take_changes(input, shared, |index, frame, taken| match taken {
            Taken::Value(normalized) => {
                active.change_at(&shared.instance.parameters, index, from(frame), normalized);
            }
            Taken::Modulation(amount) => active.modulate_at(index, from(frame), amount),
        }) {
            shared.host.request_callback();
        }
    }

    /// Sends the host the value of each read-only parameter that is not the one it was last given, as events at the
    /// start of the block; those it has no room for come with the next block. Allocates nothing.
    pub(crate) fn send_shown(&self, output: &mut OutputEvents) {
        let instance = &self.shared.instance;
        let parameters = &instance.parameters;
        instance.shown.give(parameters, |index, normalized| {
            parameters.info(index).is_some_and(|parameter| {
                let event = ParamValueEvent::new(
                    0,
                    ClapId::new(parameter.numeric_id()),
                    Pckn::match_all(),
                    wrapper::host_plain(parameter, parameter.plain(normalized)),
                );
                output.try_push(event).is_ok()
            })
        });
    }
}

impl<P: ClapPlugin> PluginAudioProcessorParams for AudioProcessor<'_, P> {
    /// The changes take effect at once, in their order: a flush is no block their times would be frames of, and at a
    /// frame of the next block they would come after that block's own.
    fn flush(&mut self, input: &InputEvents, output: &mut OutputEvents) {
        self.take_changes_from(input, |_| 0);
        self.shared.edits.send(output, self.shared.host);
        self.shared.ask_to_tell_curves();
    }
}

#[cfg(test)]
mod tests {
    use clap_sys::ext::params::{
        CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE, CLAP_PARAM_IS_HIDDEN, CLAP_PARAM_IS_PERIODIC,
        CLAP_PARAM_IS_READONLY, CLAP_PARAM_IS_STEPPED, clap_param_info, clap_param_info_flags,
        clap_plugin_params,
    };

    use clack_extensions::params::PluginAudioProcessorParams;
    use clack_plugin::events::Pckn;
    use clack_plugin::events::event_types::{ParamModEvent, ParamValueEvent};
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::utils::ClapId;

    use crate::ClapPlugin;
    use crate::testing::{
        BARE_HOST, GAIN, Metering, Modulated, Recorded, process_in_place, with_initialized,
        with_processor,
    };

    #[test]
    fn a_flush_on_the_audio_thread_leaves_nothing_for_the_next_block_to_take_later() {
        let id = ClapId::new(GAIN[0].numeric_id());
        with_processor::<Modulated, _>(|processor, main_thread| {
            let mut flushed = EventBuffer::new();
            flushed.push(&ParamValueEvent::new(16, id, Pckn::match_all(), 0.5));
            flushed.push(&ParamValueEvent::new(32, id, Pckn::match_all(), 0.25));
            flushed.push(&ParamModEvent::new(32, id, Pckn::match_all(), 0.125));
            let mut sent = EventBuffer::new();
            processor.flush(&flushed.as_input(), &mut sent.as_output());
            let parameters = &main_thread.shared.instance.parameters;
            assert_eq!(parameters.plain(0usize), 0.25, "the last one, at once");
            let mut input = EventBuffer::new();
            input.push(&ParamValueEvent::new(0, id, Pckn::match_all(), 0.75));
            let mut channels = [vec![vec![0.0; 64]; 2]];
            let (status, _) = process_in_place(processor, 64, &mut channels, &input);
            assert!(status.is_ok());
            let parts = main_thread.shared.instance.plugin.parts();
            let read: Vec<_> = parts.iter().map(|part| (part.frames, part.gain)).collect();
            assert_eq!(read, [(64, 0.875)], "the block's own value, modulated");
            assert_eq!(parameters.plain(0usize), 0.75);
        });
    }

    /// The flags a host reads of `P`'s parameters, in order, the bypass's not among them.
    fn flags<P: ClapPlugin>() -> Vec<clap_param_info_flags> {
        with_initialized::<P, _>(const { &BARE_HOST }, |plugin| {
            // SAFETY: clack's functions of the plugin it made, called on the test's thread, its main thread; the
            // extension it gives for the id is a `clap_plugin_params`, and the info is plain data, valid zeroed.
            unsafe {
                let params = (*plugin).get_extension.expect("the test panics")(
                    plugin,
                    CLAP_EXT_PARAMS.as_ptr(),
                )
                .cast::<clap_plugin_params>();
                let get_info = (*params).get_info.expect("the test panics");
                (0..P::PARAMETERS.len() as u32)
                    .map(|index| {
                        let mut info: clap_param_info = std::mem::zeroed();
                        assert!(get_info(plugin, index, &mut info));
                        info.flags
                    })
                    .collect()
            }
        })
    }

    #[test]
    fn a_parameter_s_flags_say_what_a_host_may_do_with_it() {
        assert_eq!(
            flags::<Metering>(),
            [
                CLAP_PARAM_IS_AUTOMATABLE,
                CLAP_PARAM_IS_READONLY,
                CLAP_PARAM_IS_AUTOMATABLE | CLAP_PARAM_IS_STEPPED | CLAP_PARAM_IS_PERIODIC,
                CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY,
            ]
        );
    }
}
