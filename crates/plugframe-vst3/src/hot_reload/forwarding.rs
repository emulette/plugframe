// Written by gen_forwarding.py beside it, from the vst3 crate's bindings and the interfaces
// plugframe-vst3 declares; edit that, not this.

#![allow(
    non_snake_case,
    clippy::all,
    unused_unsafe,
    reason = "written for every method alike, by its C++ name"
)]

use vst3::Steinberg::Vst::CString;
use vst3::Steinberg::Vst::ChannelContext::*;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::com_scrape_types::Guid;
use vst3::{ComPtr, Interface};

use super::{Image, Proxy, ViewProxy};
use crate::orchestral::*;
use crate::presonus::*;

/// Every interface the shell's component has.
pub(super) type All = (
    IComponent,
    IAudioProcessor,
    IProcessContextRequirements,
    IEditController,
    IUnitInfo,
    IParameterFunctionName,
    IInfoListener,
    IRemapParamID,
    IEditControllerHostEditing,
    IMidiMapping,
    INoteExpressionController,
    INoteExpressionPhysicalUIMapping,
    IGainReductionInfo,
    IInfo,
);

/// The interfaces a component may lack, as bits of `OFFERED`.
pub(super) const OPTIONAL: [Guid; 13] = [
    IAudioProcessor::IID,
    IProcessContextRequirements::IID,
    IEditController::IID,
    IUnitInfo::IID,
    IParameterFunctionName::IID,
    IInfoListener::IID,
    IRemapParamID::IID,
    IEditControllerHostEditing::IID,
    IMidiMapping::IID,
    INoteExpressionController::IID,
    INoteExpressionPhysicalUIMapping::IID,
    IGainReductionInfo::IID,
    IInfo::IID,
];

/// An instance of an image, with each of its interfaces.
pub(super) struct Instance {
    /// The copy of the library the instance comes from.
    pub(super) image: &'static Image,
    pub(super) component: Option<ComPtr<IComponent>>,
    pub(super) processor: Option<ComPtr<IAudioProcessor>>,
    pub(super) context_requirements: Option<ComPtr<IProcessContextRequirements>>,
    pub(super) controller: Option<ComPtr<IEditController>>,
    pub(super) unit_info: Option<ComPtr<IUnitInfo>>,
    pub(super) function_name: Option<ComPtr<IParameterFunctionName>>,
    pub(super) info_listener: Option<ComPtr<IInfoListener>>,
    pub(super) remap: Option<ComPtr<IRemapParamID>>,
    pub(super) host_editing: Option<ComPtr<IEditControllerHostEditing>>,
    pub(super) midi_mapping: Option<ComPtr<IMidiMapping>>,
    pub(super) note_expression: Option<ComPtr<INoteExpressionController>>,
    pub(super) note_expression_mapping: Option<ComPtr<INoteExpressionPhysicalUIMapping>>,
    pub(super) gain_reduction: Option<ComPtr<IGainReductionInfo>>,
    pub(super) articulations: Option<ComPtr<IInfo>>,
}

impl Instance {
    /// The instance of `image` that `component` is, with the interfaces it has.
    pub(super) fn of(image: &'static Image, component: ComPtr<IComponent>) -> Self {
        Self {
            image,
            processor: component.cast(),
            context_requirements: component.cast(),
            controller: component.cast(),
            unit_info: component.cast(),
            function_name: component.cast(),
            info_listener: component.cast(),
            remap: component.cast(),
            host_editing: component.cast(),
            midi_mapping: component.cast(),
            note_expression: component.cast(),
            note_expression_mapping: component.cast(),
            gain_reduction: component.cast(),
            articulations: component.cast(),
            component: Some(component),
        }
    }

    /// The optional interfaces the instance has, as bits of `OFFERED`.
    pub(super) fn offered(&self) -> u32 {
        [
            self.processor.is_some(),
            self.context_requirements.is_some(),
            self.controller.is_some(),
            self.unit_info.is_some(),
            self.function_name.is_some(),
            self.info_listener.is_some(),
            self.remap.is_some(),
            self.host_editing.is_some(),
            self.midi_mapping.is_some(),
            self.note_expression.is_some(),
            self.note_expression_mapping.is_some(),
            self.gain_reduction.is_some(),
            self.articulations.is_some(),
        ]
        .iter()
        .enumerate()
        .filter(|(_, has)| **has)
        .fold(0, |bits, (bit, _)| bits | (1 << bit))
    }
}

impl IComponentTrait for Proxy {
    unsafe fn getControllerClassId(&self, classId: *mut TUID) -> tresult {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getControllerClassId(classId) }
    }

    unsafe fn setIoMode(&self, mode: IoMode) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setIoMode(mode) }
    }

    unsafe fn getBusCount(&self, r#type: MediaType, dir: BusDirection) -> int32 {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getBusCount(r#type, dir) }
    }

    unsafe fn getBusInfo(
        &self,
        r#type: MediaType,
        dir: BusDirection,
        index: int32,
        bus: *mut BusInfo,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getBusInfo(r#type, dir, index, bus) }
    }

    unsafe fn getRoutingInfo(
        &self,
        inInfo: *mut RoutingInfo,
        outInfo: *mut RoutingInfo,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getRoutingInfo(inInfo, outInfo) }
    }

    unsafe fn activateBus(
        &self,
        r#type: MediaType,
        dir: BusDirection,
        index: int32,
        state: TBool,
    ) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_activateBus(r#type, dir, index, state) }
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setActive(state) }
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.setState(state) }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let instance = self.hold();
        let target = instance.component.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getState(state) }
    }
}

impl IAudioProcessorTrait for Proxy {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        numIns: int32,
        outputs: *mut SpeakerArrangement,
        numOuts: int32,
    ) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setBusArrangements(inputs, numIns, outputs, numOuts) }
    }

    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: int32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.processor.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getBusArrangement(dir, index, arr) }
    }

    unsafe fn canProcessSampleSize(&self, symbolicSampleSize: int32) -> tresult {
        let instance = self.hold();
        let target = instance.processor.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.canProcessSampleSize(symbolicSampleSize) }
    }

    unsafe fn getLatencySamples(&self) -> uint32 {
        let instance = self.hold();
        let target = instance.processor.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getLatencySamples() }
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setupProcessing(setup) }
    }

    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setProcessing(state) }
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let instance = self.hold();
        let target = instance.processor.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.process(data) }
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        let instance = self.hold();
        let target = instance.processor.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getTailSamples() }
    }
}

impl IProcessContextRequirementsTrait for Proxy {
    unsafe fn getProcessContextRequirements(&self) -> uint32 {
        let instance = self.hold();
        let target = instance.context_requirements.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProcessContextRequirements() }
    }
}

impl IEditControllerTrait for Proxy {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.setComponentState(state) }
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.setState(state) }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getState(state) }
    }

    unsafe fn getParameterCount(&self) -> int32 {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParameterCount() }
    }

    unsafe fn getParameterInfo(&self, paramIndex: int32, info: *mut ParameterInfo) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParameterInfo(paramIndex, info) }
    }

    unsafe fn getParamStringByValue(
        &self,
        id: ParamID,
        valueNormalized: ParamValue,
        string: *mut String128,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParamStringByValue(id, valueNormalized, string) }
    }

    unsafe fn getParamValueByString(
        &self,
        id: ParamID,
        string: *mut TChar,
        valueNormalized: *mut ParamValue,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParamValueByString(id, string, valueNormalized) }
    }

    unsafe fn normalizedParamToPlain(
        &self,
        id: ParamID,
        valueNormalized: ParamValue,
    ) -> ParamValue {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.normalizedParamToPlain(id, valueNormalized) }
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plainValue: ParamValue) -> ParamValue {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.plainParamToNormalized(id, plainValue) }
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParamNormalized(id) }
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        let instance = self.hold();
        let target = instance.controller.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.setParamNormalized(id, value) }
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setComponentHandler(handler) }
    }

    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_createView(name) }
    }
}

impl IUnitInfoTrait for Proxy {
    unsafe fn getUnitCount(&self) -> int32 {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getUnitCount() }
    }

    unsafe fn getUnitInfo(&self, unitIndex: int32, info: *mut UnitInfo) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getUnitInfo(unitIndex, info) }
    }

    unsafe fn getProgramListCount(&self) -> int32 {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProgramListCount() }
    }

    unsafe fn getProgramListInfo(&self, listIndex: int32, info: *mut ProgramListInfo) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProgramListInfo(listIndex, info) }
    }

    unsafe fn getProgramName(
        &self,
        listId: ProgramListID,
        programIndex: int32,
        name: *mut String128,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProgramName(listId, programIndex, name) }
    }

    unsafe fn getProgramInfo(
        &self,
        listId: ProgramListID,
        programIndex: int32,
        attributeId: CString,
        attributeValue: *mut String128,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProgramInfo(listId, programIndex, attributeId, attributeValue) }
    }

    unsafe fn hasProgramPitchNames(&self, listId: ProgramListID, programIndex: int32) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.hasProgramPitchNames(listId, programIndex) }
    }

    unsafe fn getProgramPitchName(
        &self,
        listId: ProgramListID,
        programIndex: int32,
        midiPitch: int16,
        name: *mut String128,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getProgramPitchName(listId, programIndex, midiPitch, name) }
    }

    unsafe fn getSelectedUnit(&self) -> UnitID {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getSelectedUnit() }
    }

    unsafe fn selectUnit(&self, unitId: UnitID) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.selectUnit(unitId) }
    }

    unsafe fn getUnitByBus(
        &self,
        r#type: MediaType,
        dir: BusDirection,
        busIndex: int32,
        channel: int32,
        unitId: *mut UnitID,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getUnitByBus(r#type, dir, busIndex, channel, unitId) }
    }

    unsafe fn setUnitProgramData(
        &self,
        listOrUnitId: int32,
        programIndex: int32,
        data: *mut IBStream,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.unit_info.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.setUnitProgramData(listOrUnitId, programIndex, data) }
    }
}

impl IParameterFunctionNameTrait for Proxy {
    unsafe fn getParameterIDFromFunctionName(
        &self,
        unitID: UnitID,
        functionName: FIDString,
        paramID: *mut ParamID,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.function_name.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getParameterIDFromFunctionName(unitID, functionName, paramID) }
    }
}

impl IInfoListenerTrait for Proxy {
    unsafe fn setChannelContextInfos(&self, list: *mut IAttributeList) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setChannelContextInfos(list) }
    }
}

impl IRemapParamIDTrait for Proxy {
    unsafe fn getCompatibleParamID(
        &self,
        pluginToReplaceUID: *const TUID,
        oldParamID: ParamID,
        newParamID: *mut ParamID,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.remap.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getCompatibleParamID(pluginToReplaceUID, oldParamID, newParamID) }
    }
}

impl IEditControllerHostEditingTrait for Proxy {
    unsafe fn beginEditFromHost(&self, paramID: ParamID) -> tresult {
        let instance = self.hold();
        let target = instance.host_editing.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.beginEditFromHost(paramID) }
    }

    unsafe fn endEditFromHost(&self, paramID: ParamID) -> tresult {
        let instance = self.hold();
        let target = instance.host_editing.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.endEditFromHost(paramID) }
    }
}

impl IMidiMappingTrait for Proxy {
    unsafe fn getMidiControllerAssignment(
        &self,
        busIndex: int32,
        channel: int16,
        midiControllerNumber: CtrlNumber,
        id: *mut ParamID,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.midi_mapping.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getMidiControllerAssignment(busIndex, channel, midiControllerNumber, id) }
    }
}

impl INoteExpressionControllerTrait for Proxy {
    unsafe fn getNoteExpressionCount(&self, busIndex: int32, channel: int16) -> int32 {
        let instance = self.hold();
        let target = instance.note_expression.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getNoteExpressionCount(busIndex, channel) }
    }

    unsafe fn getNoteExpressionInfo(
        &self,
        busIndex: int32,
        channel: int16,
        noteExpressionIndex: int32,
        info: *mut NoteExpressionTypeInfo,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.note_expression.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getNoteExpressionInfo(busIndex, channel, noteExpressionIndex, info) }
    }

    unsafe fn getNoteExpressionStringByValue(
        &self,
        busIndex: int32,
        channel: int16,
        id: NoteExpressionTypeID,
        valueNormalized: NoteExpressionValue,
        string: *mut String128,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.note_expression.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe {
            target.getNoteExpressionStringByValue(busIndex, channel, id, valueNormalized, string)
        }
    }

    unsafe fn getNoteExpressionValueByString(
        &self,
        busIndex: int32,
        channel: int16,
        id: NoteExpressionTypeID,
        string: *const TChar,
        valueNormalized: *mut NoteExpressionValue,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.note_expression.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe {
            target.getNoteExpressionValueByString(busIndex, channel, id, string, valueNormalized)
        }
    }
}

impl INoteExpressionPhysicalUIMappingTrait for Proxy {
    unsafe fn getPhysicalUIMapping(
        &self,
        busIndex: int32,
        channel: int16,
        list: *mut PhysicalUIMapList,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.note_expression_mapping.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getPhysicalUIMapping(busIndex, channel, list) }
    }
}

impl IGainReductionInfoTrait for Proxy {
    unsafe fn getGainReductionValueInDb(&self) -> f64 {
        let instance = self.hold();
        let target = instance.gain_reduction.as_ref();
        let Some(target) = target else {
            return Default::default();
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getGainReductionValueInDb() }
    }
}

impl IInfoTrait for Proxy {
    unsafe fn getVariationsInfo(
        &self,
        busIndex: int32,
        channel: int16,
        info: *mut ClassificationVariations,
    ) -> tresult {
        let instance = self.hold();
        let target = instance.articulations.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getVariationsInfo(busIndex, channel, info) }
    }
}

impl IPlugViewTrait for ViewProxy {
    unsafe fn isPlatformTypeSupported(&self, r#type: FIDString) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.isPlatformTypeSupported(r#type) }
    }

    unsafe fn attached(&self, parent: *mut ::std::ffi::c_void, r#type: FIDString) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_attached(parent, r#type) }
    }

    unsafe fn removed(&self) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_removed() }
    }

    unsafe fn onWheel(&self, distance: f32) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.onWheel(distance) }
    }

    unsafe fn onKeyDown(&self, key: char16, keyCode: int16, modifiers: int16) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.onKeyDown(key, keyCode, modifiers) }
    }

    unsafe fn onKeyUp(&self, key: char16, keyCode: int16, modifiers: int16) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.onKeyUp(key, keyCode, modifiers) }
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.getSize(size) }
    }

    unsafe fn onSize(&self, newSize: *mut ViewRect) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_onSize(newSize) }
    }

    unsafe fn onFocus(&self, state: TBool) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.onFocus(state) }
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        // SAFETY: the shell's own function, with the host's arguments.
        unsafe { self.special_setFrame(frame) }
    }

    unsafe fn canResize(&self) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.canResize() }
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        let inner = self.inner();
        let target = inner.as_ref();
        let Some(target) = target else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own interface, with the host's arguments.
        unsafe { target.checkSizeConstraint(rect) }
    }
}
