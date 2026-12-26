//! The parameters hosts find by what they do (`IParameterFunctionName`): a plugin's parameter with a
//! `plugframe::Function`, in the root unit, where Cubase looks, or in its own group's unit.

use std::ffi::CStr;

use plugframe::{Function, panics};
use vst3::Steinberg::Vst::FunctionNameType::{
    kCompGainReduction, kDryWetMix, kLowLatencyMode, kPanPosCenterX, kPanPosCenterY,
    kPanPosCenterZ, kRandomize,
};
use vst3::Steinberg::Vst::{IParameterFunctionNameTrait, ParamID, UnitID, kNoParamId, kRootUnitId};
use vst3::Steinberg::{
    FIDString, kInternalError, kInvalidArgument, kResultFalse, kResultOk, tresult,
};

use crate::Vst3Plugin;
use crate::component::Component;

/// Each function with the name VST3 has for it.
const FUNCTIONS: [(FIDString, Function); 7] = [
    (kLowLatencyMode, Function::LowLatencyMode),
    (kCompGainReduction, Function::GainReduction),
    (kDryWetMix, Function::DryWetMix),
    (kRandomize, Function::Randomize),
    (kPanPosCenterX, Function::PannerX),
    (kPanPosCenterY, Function::PannerY),
    (kPanPosCenterZ, Function::PannerZ),
];

/// The function VST3 names `name`; `None` for one plugframe does not give.
fn function(name: &CStr) -> Option<Function> {
    FUNCTIONS
        .iter()
        // SAFETY: the SDK's function names are nul-terminated constants.
        .find(|&&(each, _)| unsafe { CStr::from_ptr(each) } == name)
        .map(|&(_, function)| function)
}

impl<P: Vst3Plugin> IParameterFunctionNameTrait for Component<P> {
    unsafe fn getParameterIDFromFunctionName(
        &self,
        unit_id: UnitID,
        function_name: FIDString,
        param_id: *mut ParamID,
    ) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable id or null.
            let Some(param_id) = (unsafe { param_id.as_mut() }) else {
                return kInvalidArgument;
            };
            *param_id = kNoParamId;
            if function_name.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: the host passes a nul-terminated name, checked not null above.
            let Some(function) = function(unsafe { CStr::from_ptr(function_name) }) else {
                return kResultFalse;
            };
            let parameters = &self.shared.instance.parameters;
            let found = (0..parameters.count()).find(|&index| {
                parameters
                    .info(index)
                    .is_some_and(|parameter| parameter.function() == Some(function))
            });
            match found {
                Some(index)
                    if unit_id == kRootUnitId || unit_id == parameters.group(index) as UnitID =>
                {
                    *param_id = parameters
                        .info(index)
                        .map_or(kNoParamId, |parameter| parameter.numeric_id());
                    kResultOk
                }
                _ => kResultFalse,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_char;

    use plugframe::{Automation, Parameter, Parameters, Plugin, PluginError, Range, Setup};

    use super::*;
    use crate::stream::tests::Passing;

    const fn of_function(id: &'static str, function: Function) -> Parameter {
        let range = Range::Linear {
            min: -1.0,
            max: 1.0,
        };
        Parameter::new(id, "", range, 0.0).with_function(function)
    }

    const PARAMETERS: [Parameter; 8] = [
        Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            0.0,
        ),
        Parameter::new("low_latency", "Low Latency", Range::Toggle, 0.0)
            .with_automation(Automation::ChangesLatency)
            .with_function(Function::LowLatencyMode)
            .with_group("Timing"),
        Parameter::new(
            "reduction",
            "Reduction",
            Range::Linear {
                min: -60.0,
                max: 0.0,
            },
            0.0,
        )
        .read_only()
        .with_function(Function::GainReduction),
        of_function("mix", Function::DryWetMix),
        Parameter::new("randomize", "Randomize", Range::Toggle, 0.0)
            .with_function(Function::Randomize),
        of_function("x", Function::PannerX),
        of_function("y", Function::PannerY),
        of_function("z", Function::PannerZ),
    ];
    const GAIN: [Parameter; 1] = [PARAMETERS[0]];

    /// A gain, with a parameter of each function when `SWITCH` says so, the low latency switch in a group.
    struct Switching<const SWITCH: bool>;

    impl<const SWITCH: bool> Plugin for Switching<SWITCH> {
        const NAME: &'static str = "Switching";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = if SWITCH { &PARAMETERS } else { &GAIN };
        type Processor = Passing;

        fn new() -> Self {
            Switching
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl<const SWITCH: bool> Vst3Plugin for Switching<SWITCH> {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// What the component gives for `name` in `unit`.
    fn found<P: Vst3Plugin>(unit: UnitID, name: &CStr) -> (tresult, ParamID) {
        let component = Component::<P>::new();
        let mut id = 0;
        // SAFETY: the name is nul-terminated and the id writable.
        let result = unsafe {
            component.getParameterIDFromFunctionName(unit, name.as_ptr() as *const c_char, &mut id)
        };
        (result, id)
    }

    #[test]
    fn a_function_s_parameter_is_found_in_the_root_unit_and_its_own() {
        // SAFETY: the SDK's function names are nul-terminated constants.
        let low_latency = unsafe { CStr::from_ptr(kLowLatencyMode) };
        let switch = PARAMETERS[1].numeric_id();
        assert_eq!(
            found::<Switching<true>>(kRootUnitId, low_latency),
            (kResultOk, switch)
        );
        assert_eq!(
            found::<Switching<true>>(1, low_latency),
            (kResultOk, switch)
        );
        assert_eq!(
            found::<Switching<true>>(2, low_latency),
            (kResultFalse, kNoParamId)
        );
        for (name, index) in [
            (c"Comp:GainReduction", 2),
            (c"DryWetMix", 3),
            (c"Randomize", 4),
            (c"PanPosCenterX", 5),
            (c"PanPosCenterY", 6),
            (c"PanPosCenterZ", 7),
        ] {
            assert_eq!(
                found::<Switching<true>>(kRootUnitId, name),
                (kResultOk, PARAMETERS[index].numeric_id()),
                "{name:?}"
            );
        }
        assert_eq!(
            found::<Switching<true>>(kRootUnitId, c"Comp:GainReductionMax"),
            (kResultFalse, kNoParamId)
        );
        assert_eq!(
            found::<Switching<false>>(kRootUnitId, low_latency),
            (kResultFalse, kNoParamId)
        );
    }
}
