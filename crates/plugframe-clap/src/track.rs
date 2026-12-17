//! The track the host has the plugin on (`track-info`): asked as the plugin is made and each time the host says it
//! changed, and told the plugin (`Plugin::set_track`).

use clack_extensions::track_info::{
    PluginTrackInfoImpl, TrackInfo, TrackInfoBuffer, TrackInfoFlags,
};
use plugframe::{Track, TrackKind, panics};

use crate::ClapPlugin;
use crate::plugin::MainThread;

/// The track `info` gives.
fn track(info: &TrackInfo<'_, '_>) -> Track {
    let flags = info.flags();
    let kind = if flags.contains(TrackInfoFlags::IS_FOR_MASTER) {
        TrackKind::Master
    } else if flags.contains(TrackInfoFlags::IS_FOR_RETURN_TRACK) {
        TrackKind::Return
    } else if flags.contains(TrackInfoFlags::IS_FOR_BUS) {
        TrackKind::Bus
    } else {
        TrackKind::Plain
    };
    let mut track = Track::default();
    track.name = info
        .name()
        .map(|name| String::from_utf8_lossy(name).into_owned());
    track.color = info
        .color()
        .map(|color| [color.red, color.green, color.blue, color.alpha]);
    track.kind = kind;
    track
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// Asks the host for the track, and tells the plugin; nothing for a host without `track-info`, or that tells
    /// none.
    pub(crate) fn tell_track(&self) {
        let Some(track_info) = self.track_info else {
            return;
        };
        let mut host = self.host;
        let mut buffer = TrackInfoBuffer::new();
        let got = track_info.get(&mut host, &mut buffer);
        crate::survey::track(self.shared.survey_id(), got.as_ref());
        let Some(info) = got else {
            return;
        };
        let track = track(&info);
        panics::caught((), || self.shared.instance.plugin.set_track(&track));
    }
}

impl<P: ClapPlugin> PluginTrackInfoImpl for MainThread<'_, P> {
    fn changed(&self) {
        crate::survey::line!(self.shared.survey_id(), "track-info.changed");
        self.tell_track();
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use clack_plugin::entry::DefaultPluginFactory as _;
    use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
    use clap_sys::color::clap_color;
    use clap_sys::ext::track_info::{
        CLAP_EXT_TRACK_INFO, CLAP_TRACK_INFO_HAS_TRACK_COLOR, CLAP_TRACK_INFO_HAS_TRACK_NAME,
        CLAP_TRACK_INFO_IS_FOR_RETURN_TRACK, clap_host_track_info, clap_track_info,
    };
    use clap_sys::host::clap_host;
    use plugframe::{Parameter, Parameters, Plugin, PluginError, Setup};

    use super::*;
    use crate::errors::TEST_PANICS;
    use crate::plugin::Clap;
    use crate::testing::{BARE_HOST, GAIN, Passing};

    /// Whether the host's track is renamed.
    static RENAMED: AtomicBool = AtomicBool::new(false);

    /// Writes the track: "Vocals", or "Lead" once renamed, red, a return track.
    ///
    /// # Safety
    ///
    /// `info` is writable, as CLAP gives it.
    unsafe extern "C" fn get(_host: *const clap_host, info: *mut clap_track_info) -> bool {
        let name: &[u8] = if RENAMED.load(Ordering::Relaxed) {
            b"Lead"
        } else {
            b"Vocals"
        };
        let mut told = clap_track_info {
            flags: CLAP_TRACK_INFO_HAS_TRACK_NAME
                | CLAP_TRACK_INFO_HAS_TRACK_COLOR
                | CLAP_TRACK_INFO_IS_FOR_RETURN_TRACK,
            name: [0; 256],
            color: clap_color {
                alpha: 255,
                red: 200,
                green: 30,
                blue: 10,
            },
            audio_channel_count: 0,
            audio_port_type: std::ptr::null(),
        };
        for (unit, byte) in told.name.iter_mut().zip(name) {
            *unit = *byte as c_char;
        }
        // SAFETY: the caller passes a writable track info.
        unsafe { info.write(told) };
        true
    }

    static HOST_TRACK_INFO: clap_host_track_info = clap_host_track_info { get: Some(get) };

    /// The host's track-info extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_TRACK_INFO {
            std::ptr::from_ref(&HOST_TRACK_INFO).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        ..BARE_HOST
    };

    /// Notes each track it is told.
    struct Tracked(Mutex<Vec<Track>>);

    impl Plugin for Tracked {
        const NAME: &'static str = "Tracked";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Tracked(Mutex::default())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn set_track(&self, track: &Track) {
            self.0.lock().expect(TEST_PANICS).push(track.clone());
        }
    }

    impl ClapPlugin for Tracked {
        const ID: &'static str = "dev.plugframe.test.tracked";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    #[test]
    fn the_plugin_is_told_the_track_as_it_is_made_and_as_it_changes() {
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let shared = Clap::<Tracked>::new_shared(unsafe { HostSharedHandle::from_raw(raw) })
            .expect(TEST_PANICS);
        // SAFETY: as above.
        let main_thread = Clap::<Tracked>::new_main_thread(
            unsafe { HostMainThreadHandle::from_raw(raw) },
            &shared,
        )
        .expect(TEST_PANICS);
        RENAMED.store(true, Ordering::Relaxed);
        main_thread.changed();
        let told = shared.instance.plugin.0.lock().expect(TEST_PANICS).clone();
        let names: Vec<_> = told.iter().map(|track| track.name.as_deref()).collect();
        assert_eq!(names, [Some("Vocals"), Some("Lead")]);
        assert_eq!(told[0].color, Some([200, 30, 10, 255]));
        assert_eq!(told[0].kind, TrackKind::Return);
    }

    #[test]
    fn a_host_that_tells_nothing_of_the_track_tells_none() {
        let told = track(&TrackInfo::new());
        assert_eq!(told, Track::default());
    }
}
