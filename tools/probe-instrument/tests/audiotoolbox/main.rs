//! The instrument probe's AU bundle opened through AudioToolbox itself, as a host opens it: a unit without an editor
//! names no Cocoa view, which a host that finds one waits for. plughost asks for a view controller when the view a
//! unit names gives none, so this reads the property where an AU host reads it.

#![cfg(target_os = "macos")]

mod errors;

use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;

type OsStatus = i32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
type CfStringRef = *const c_void;
type Factory = unsafe extern "C" fn(*const ComponentDescription) -> *mut c_void;

#[repr(C)]
struct ComponentDescription {
    component_type: u32,
    sub_type: u32,
    manufacturer: u32,
    flags: u32,
    flags_mask: u32,
}

const GLOBAL_SCOPE: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_CocoaUI`.
const COCOA_UI: u32 = 31;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
const RTLD_NOW: i32 = 2;
const UTF8: u32 = 0x0800_0100;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentRegister(
        description: *const ComponentDescription,
        name: CfStringRef,
        version: u32,
        factory: Factory,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(component: AudioComponent, unit: *mut AudioUnit) -> OsStatus;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> OsStatus;
    fn AudioUnitGetPropertyInfo(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        size: *mut u32,
        writable: *mut u8,
    ) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CfStringRef;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// A four-character code as AudioToolbox takes it.
fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// The instrument probe's AU bundle's code, which `cargo plugframe au` built.
fn bundle_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../target/bundles/plugframe Probe Instrument.component/Contents/MacOS/plugframe Probe Instrument",
    )
}

/// The instrument probe's AU, registered in this process from its bundle's factory.
fn component() -> AudioComponent {
    let path = CString::new(bundle_binary().into_os_string().into_encoded_bytes())
        .expect(errors::BUNDLE_PATH);
    // SAFETY: the path and the names are nul-terminated; the bundle stays loaded for the process.
    unsafe {
        let bundle = dlopen(path.as_ptr(), RTLD_NOW);
        assert!(!bundle.is_null(), "{}", errors::BUNDLE_BUILT);
        let factory = dlsym(bundle, c"PF_AUFactory".as_ptr());
        assert!(!factory.is_null(), "{}", errors::BUNDLE_BUILT);
        let factory: Factory = std::mem::transmute::<*mut c_void, Factory>(factory);
        let description = ComponentDescription {
            component_type: code(b"aumu"),
            sub_type: code(b"PfIn"),
            manufacturer: code(b"Pfrm"),
            flags: 0,
            flags_mask: 0,
        };
        let name = CFStringCreateWithCString(
            std::ptr::null(),
            c"plugframe: plugframe Probe Instrument".as_ptr(),
            UTF8,
        );
        let component = AudioComponentRegister(&description, name, 1, factory);
        assert!(!component.is_null(), "{}", errors::UNIT_OPENS);
        component
    }
}

#[test]
fn a_unit_without_an_editor_names_no_cocoa_view() {
    let component = component();
    let mut unit: AudioUnit = std::ptr::null_mut();
    // SAFETY: the component is registered; the unit is disposed of below.
    let status = unsafe { AudioComponentInstanceNew(component, &raw mut unit) };
    assert_eq!(status, 0, "{}", errors::UNIT_OPENS);
    let mut size = 0u32;
    let mut writable = 0u8;
    // SAFETY: the unit is alive, and the size and the flag are locals.
    let status = unsafe {
        AudioUnitGetPropertyInfo(
            unit,
            COCOA_UI,
            GLOBAL_SCOPE,
            0,
            &raw mut size,
            &raw mut writable,
        )
    };
    // SAFETY: the unit is alive and disposed of once.
    unsafe { AudioComponentInstanceDispose(unit) };
    assert_eq!(status, INVALID_PROPERTY);
}
