//! The plugin class as its own edit controller: the parameters, read and set by the host on its UI thread, the program
//! change parameter that chooses a factory preset, the hidden parameters of the MIDI controllers, for a plugin that
//! takes notes and MIDI, listed last, and the editor's view, for a plugin that has an editor.

use std::ffi::CStr;
use std::ptr;
use std::rc::Rc;
use std::slice;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use plugframe::wrapper::KeptEditor;
use plugframe::{panics, wrapper};
use vst3::ComRef;
use vst3::Steinberg::Vst::{
    IComponentHandler, IEditControllerHostEditingTrait, IEditControllerTrait, ParamID, ParamValue,
    ParameterInfo, String128, TChar, ViewType,
};
use vst3::Steinberg::{
    FIDString, IBStream, IPlugView, kInternalError, kInvalidArgument, kResultFalse, kResultOk,
    tresult,
};

use crate::Vst3Plugin;
use crate::component::{Component, Handler};
use crate::midi;
use crate::parameters;
use crate::programs;
use crate::strings;
use crate::view::View;

/// The units a `String128` holds.
const STRING_UNITS: usize = 128;

/// Whether `id` is the program change parameter's, which a plugin with factory presets has.
fn is_program<P: Vst3Plugin>(id: ParamID) -> bool {
    id == programs::PROGRAM_ID && !P::PRESETS.is_empty()
}

impl<P: Vst3Plugin> Component<P> {
    /// How many parameters hosts list before the MIDI controllers': the plugin's, the bypass, and the program change
    /// parameter, for a plugin with factory presets.
    fn own_parameter_count(&self) -> usize {
        let parameters = &self.shared.instance.parameters;
        programs::parameter_index(parameters, P::PRESETS)
            .map_or(parameters.count(), |index| index + 1)
    }
}

/// The text the host passes, up to its nul and no further than a `String128` holds; `None` for null.
///
/// # Safety
///
/// `string` is null or a nul-terminated string.
pub(crate) unsafe fn host_text(string: *const TChar) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let mut length = 0;
    // SAFETY: the caller passes a nul-terminated string, checked not null above: every unit up to its nul is readable,
    // and the loop stops at the nul.
    while length < STRING_UNITS && unsafe { *string.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: the `length` units before the nul were read above.
    Some(String::from_utf16_lossy(unsafe {
        slice::from_raw_parts(string, length)
    }))
}

impl<P: Vst3Plugin> IEditControllerHostEditingTrait for Component<P> {
    /// Marks an explicit choice of a program.
    ///
    /// # Safety
    ///
    /// The host calls on the UI thread while the controller is connected.
    unsafe fn beginEditFromHost(&self, id: ParamID) -> tresult {
        if is_program::<P>(id) {
            self.first_program_edit.set(Some(true));
        }
        kResultOk
    }

    /// Ends the host's edit of the parameter.
    ///
    /// # Safety
    ///
    /// The host calls on the UI thread while the controller is connected.
    unsafe fn endEditFromHost(&self, id: ParamID) -> tresult {
        if is_program::<P>(id) {
            self.first_program_edit.set(None);
        }
        kResultOk
    }
}

impl<P: Vst3Plugin> IEditControllerTrait for Component<P> {
    unsafe fn setComponentState(&self, _state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // The component state is this object's own, already applied by `setState`.
            kResultOk
        })
    }

    /// The controller keeps no state of its own: the parameters are the component's.
    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn getParameterCount(&self) -> i32 {
        panics::caught(0, || {
            let controllers = if P::MIDI_INPUT { midi::COUNT } else { 0 };
            (self.own_parameter_count() + controllers) as i32
        })
    }

    unsafe fn getParameterInfo(&self, param_index: i32, info: *mut ParameterInfo) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable parameter info or null.
            let Some(info) = (unsafe { info.as_mut() }) else {
                return kInvalidArgument;
            };
            if P::MIDI_INPUT
                && let Some(id) = usize::try_from(param_index)
                    .ok()
                    .and_then(|index| index.checked_sub(self.own_parameter_count()))
                    .and_then(midi::id_at)
            {
                midi::info(id, info);
                return kResultOk;
            }
            let parameters = &self.shared.instance.parameters;
            let program = programs::parameter_index(parameters, P::PRESETS);
            if program.is_some() && usize::try_from(param_index).ok() == program {
                programs::parameter_info(P::PRESETS, info);
                return kResultOk;
            }
            let Some((index, parameter, (name, short_name))) =
                usize::try_from(param_index).ok().and_then(|index| {
                    let names = self.shared.instance.parameter_names(index)?;
                    Some((index, parameters.info(index)?, names))
                })
            else {
                return kInvalidArgument;
            };
            parameters::info(parameters, index, parameter, (&name, &short_name), info);
            kResultOk
        })
    }

    unsafe fn getParamStringByValue(
        &self,
        id: ParamID,
        value_normalized: ParamValue,
        string: *mut String128,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable string or null.
            let Some(string) = (unsafe { string.as_mut() }) else {
                return kInvalidArgument;
            };
            if is_program::<P>(id) {
                let preset = &P::PRESETS[programs::preset_index(P::PRESETS, value_normalized)];
                strings::copy_utf16(preset.name(), string);
                return kResultOk;
            }
            if Self::is_controller(id) {
                strings::copy_utf16(&midi::text(id, value_normalized), string);
                return kResultOk;
            }
            let parameters = &self.shared.instance.parameters;
            let Some(value) = parameters.by_id(id).and_then(|(index, parameter)| {
                let plain = parameter.plain(value_normalized);
                self.shared.instance.value_text(index, plain, false)
            }) else {
                return kInvalidArgument;
            };
            strings::copy_utf16(&value.text, string);
            kResultOk
        })
    }

    unsafe fn getParamValueByString(
        &self,
        id: ParamID,
        string: *mut TChar,
        value_normalized: *mut ParamValue,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a nul-terminated string or null.
            let Some(text) = (unsafe { host_text(string) }) else {
                return kInvalidArgument;
            };
            // SAFETY: the host passes a writable value or null.
            let Some(value_normalized) = (unsafe { value_normalized.as_mut() }) else {
                return kInvalidArgument;
            };
            if is_program::<P>(id) {
                return match P::PRESETS
                    .iter()
                    .position(|preset| preset.name() == text.trim())
                {
                    Some(index) => {
                        *value_normalized = programs::normalized(P::PRESETS, index);
                        kResultOk
                    }
                    None => kResultFalse,
                };
            }
            if Self::is_controller(id) {
                return match midi::parse(id, &text) {
                    Some(value) => {
                        *value_normalized = value;
                        kResultOk
                    }
                    None => kResultFalse,
                };
            }
            let parameters = &self.shared.instance.parameters;
            let Some((index, parameter)) = parameters.by_id(id) else {
                return kInvalidArgument;
            };
            match self.shared.instance.parse_value(index, &text) {
                Some(plain) => {
                    *value_normalized = parameter.normalized(plain);
                    kResultOk
                }
                None => kResultFalse,
            }
        })
    }

    unsafe fn normalizedParamToPlain(
        &self,
        id: ParamID,
        value_normalized: ParamValue,
    ) -> ParamValue {
        panics::caught(0.0, || {
            if is_program::<P>(id) {
                return programs::preset_index(P::PRESETS, value_normalized) as f64;
            }
            if Self::is_controller(id) {
                return value_normalized;
            }
            let parameters = &self.shared.instance.parameters;
            parameters.by_id(id).map_or(0.0, |(_, parameter)| {
                wrapper::host_plain(parameter, parameter.plain(value_normalized))
            })
        })
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plain_value: ParamValue) -> ParamValue {
        panics::caught(0.0, || {
            if is_program::<P>(id) {
                let index = if plain_value.is_nan() {
                    0.0
                } else {
                    plain_value.max(0.0).round()
                };
                return programs::normalized(P::PRESETS, index as usize);
            }
            if Self::is_controller(id) {
                return plain_value;
            }
            let parameters = &self.shared.instance.parameters;
            parameters
                .by_id(id)
                .map_or(0.0, |(_, parameter)| parameter.normalized(plain_value))
        })
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        panics::caught(0.0, || {
            if is_program::<P>(id) {
                // The program change parameter is at its default, the first preset, before the host chose one.
                return self
                    .shared
                    .program()
                    .map_or(0.0, |index| programs::normalized(P::PRESETS, index));
            }
            if Self::is_controller(id) {
                return self.controller_value(id);
            }
            let parameters = &self.shared.instance.parameters;
            parameters
                .index_of(id)
                .map_or(0.0, |index| parameters.normalized(index))
        })
    }

    /// A value of the program change parameter chooses a factory preset. A MIDI controller's value is the host's to
    /// read back alone: the processor takes the controller's changes as events.
    ///
    /// While the host processes, a parameter stays as the processor has it, which the host sends each change at its
    /// frame: a host tells the controller its automation besides, at any time, and set here it would be heard ahead of
    /// its frame, or take the processor back to a value it is past. The transport says nothing of it: a host may
    /// render automation without one. One that changes the latency is set, as the host is told the latency from here.
    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        panics::caught(kInternalError, || {
            if is_program::<P>(id) {
                let edit = self.first_program_edit.get();
                // A restart can have the host send the program back within this very call.
                if edit == Some(true) {
                    self.first_program_edit.set(Some(false));
                }
                let index = programs::preset_index(P::PRESETS, value);
                let accepted = self.shared.choose_program(index, edit == Some(true));
                // Outside a gesture the controller acknowledges the sync and lets the host read back the program.
                return if accepted || edit.is_none() {
                    kResultOk
                } else {
                    kResultFalse
                };
            }
            if Self::is_controller(id) {
                self.set_controller_value(id, value);
                return kResultOk;
            }
            let Some(index) = self.shared.instance.parameters.index_of(id) else {
                return kInvalidArgument;
            };
            if self.shared.processing.load(Ordering::Relaxed)
                && !self.shared.instance.changes_latency(index)
            {
                return kResultOk;
            }
            wrapper::set_by_host(&self.shared.instance.parameters, index, value);
            // The host may have sent the same value to the processor first: the latency is checked whatever the
            // value was.
            if self.shared.instance.changes_latency(index) {
                self.shared.latency_may_have_changed();
            }
            kResultOk
        })
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid handler or null.
            let handler =
                unsafe { ComRef::from_raw(handler) }.map(|handler| Handler(handler.to_com_ptr()));
            self.shared.set_handler(handler);
            #[cfg(target_os = "linux")]
            self.handler_changed();
            kResultOk
        })
    }

    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        panics::caught(ptr::null_mut(), || {
            if name.is_null() {
                return ptr::null_mut();
            }
            // SAFETY: the host passes a nul-terminated view name, checked not null above, as is the SDK constant.
            let (name, editor) =
                unsafe { (CStr::from_ptr(name), CStr::from_ptr(ViewType::kEditor)) };
            if name != editor {
                return ptr::null_mut();
            }
            let mut kept = self.editor.borrow_mut();
            if kept.is_none() {
                *kept = self
                    .shared
                    .instance
                    .plugin
                    .editor()
                    .map(|editor| Rc::new(KeptEditor::new(editor)));
            }
            match kept.as_ref() {
                Some(editor) => View::create(
                    Rc::clone(editor),
                    Arc::clone(&self.shared),
                    #[cfg(target_os = "linux")]
                    self.run_loop(),
                ),
                None => ptr::null_mut(),
            }
        })
    }
}
