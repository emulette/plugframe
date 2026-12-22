//! The pages of parameters a CLAP host maps its controller's knobs to (`remote-controls`), as the plugin lists them in
//! `ClapPlugin::REMOTE_CONTROLS`.

use clack_extensions::remote_controls::{
    PluginRemoteControlsImpl, RemoteControlsPage, RemoteControlsPageWriter,
};
use clack_plugin::utils::ClapId;
use plugframe::{BYPASS, Parameter};

use crate::ClapPlugin;
use crate::plugin::MainThread;
use crate::text;

/// The knobs of a page.
const KNOBS: usize = 8;

/// A page of up to eight of the plugin's parameters, which a CLAP host maps its controller's knobs to, in order, as
/// Bitwig Studio does. Made with [`RemoteControls::new`] and listed in `ClapPlugin::REMOTE_CONTROLS`.
#[derive(Debug, Clone, Copy)]
pub struct RemoteControls {
    name: &'static str,
    section: &'static str,
    ids: &'static [&'static str],
}

impl RemoteControls {
    /// A page named `name` of the parameters whose ids are `ids`, one a knob: at most eight, each a parameter's id,
    /// `bypass` among them, or `""` for a knob left without one. A page of more ids, or of an id of no parameter, does
    /// not build.
    pub const fn new(name: &'static str, ids: &'static [&'static str]) -> Self {
        Self {
            name,
            section: "",
            ids,
        }
    }

    /// Lists the page in the section named `section`, for a host that shows pages by section; in none by default.
    pub const fn in_section(self, section: &'static str) -> Self {
        Self { section, ..self }
    }
}

/// Whether `a` and `b` are the same text, as a constant.
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// The parameter of `parameters`, or the bypass, whose id is `id`.
fn parameter(parameters: &'static [Parameter], id: &str) -> Option<&'static Parameter> {
    parameters
        .iter()
        .chain([&BYPASS])
        .find(|parameter| parameter.id() == id)
}

/// Panics if a page of `pages` has more than eight ids, or an id of none of `parameters` but the bypass's. Evaluated
/// as a constant, it stops the plugin's build.
pub(crate) const fn check(parameters: &[Parameter], pages: &[RemoteControls]) {
    let mut page = 0;
    while page < pages.len() {
        let ids = pages[page].ids;
        if ids.len() > KNOBS {
            panic!("a page of remote controls has more than eight ids, one for each of its knobs");
        }
        let mut knob = 0;
        while knob < ids.len() {
            let id = ids[knob];
            let mut known = id.is_empty() || same(id, BYPASS.id());
            let mut index = 0;
            while !known && index < parameters.len() {
                known = same(parameters[index].id(), id);
                index += 1;
            }
            if !known {
                panic!(
                    "a page of remote controls has an id that names no parameter of the plugin, nor the bypass: give it one that does, or \"\" for a knob left empty"
                );
            }
            knob += 1;
        }
        page += 1;
    }
}

impl<P: ClapPlugin> PluginRemoteControlsImpl for MainThread<'_, P> {
    fn count(&self) -> u32 {
        P::REMOTE_CONTROLS.len() as u32
    }

    /// The page at `index`, its id its index.
    fn get(&self, index: u32, writer: &mut RemoteControlsPageWriter) {
        let Some(page) = P::REMOTE_CONTROLS.get(index as usize) else {
            return;
        };
        let mut param_ids = [None; KNOBS];
        for (knob, id) in param_ids.iter_mut().zip(page.ids) {
            *knob =
                parameter(P::PARAMETERS, id).map(|parameter| ClapId::new(parameter.numeric_id()));
        }
        writer.set(&RemoteControlsPage {
            section_name: text::fitting(page.section, text::NAME_BYTES).as_bytes(),
            page_id: ClapId::new(index),
            page_name: text::fitting(page.name, text::NAME_BYTES).as_bytes(),
            param_ids,
            is_for_preset: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use clack_extensions::remote_controls::RemoteControlsPage;
    use clap_sys::ext::remote_controls::{CLAP_EXT_REMOTE_CONTROLS, clap_remote_controls_page};
    use plugframe::{Parameters, Plugin, PluginError, Range, Setup};

    use super::*;
    use crate::testing::{Passing, offers, with_main_thread};

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new("drive", "Drive", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
        Parameter::new("mix", "Mix", Range::Linear { min: 0.0, max: 1.0 }, 1.0),
    ];

    /// A drive and a mix on two pages, the second in a section, when `PAGES` says so.
    struct Paged<const PAGES: bool>;

    impl<const PAGES: bool> Plugin for Paged<PAGES> {
        const NAME: &'static str = "Paged";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Passing;

        fn new() -> Self {
            Paged
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl<const PAGES: bool> ClapPlugin for Paged<PAGES> {
        const ID: &'static str = "dev.plugframe.test.paged";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static std::ffi::CStr] = &[];
        const REMOTE_CONTROLS: &'static [RemoteControls] = if PAGES {
            &[
                RemoteControls::new("Main", &["drive", "", "mix"]),
                RemoteControls::new("Out", &["bypass"]).in_section("Output"),
            ]
        } else {
            &[]
        };
    }

    /// The page at `index` as the host reads it: its section, id, name and parameters' ids.
    fn page(
        main_thread: &MainThread<'_, Paged<true>>,
        index: u32,
    ) -> (Vec<u8>, u32, Vec<u8>, [Option<u32>; 8]) {
        let mut buffer = MaybeUninit::<clap_remote_controls_page>::zeroed();
        let mut writer = RemoteControlsPageWriter::from_raw_buf(&mut buffer);
        main_thread.get(index, &mut writer);
        // SAFETY: `get` sets every field of the page for the index of one.
        let page = RemoteControlsPage::from_raw(unsafe { buffer.assume_init_ref() })
            .expect("the test panics");
        (
            page.section_name.to_vec(),
            page.page_id.get(),
            page.page_name.to_vec(),
            page.param_ids.map(|id| id.map(ClapId::get)),
        )
    }

    #[test]
    fn a_plugin_lists_its_pages_in_order_and_one_without_pages_offers_none() {
        assert!(offers::<Paged<true>>(CLAP_EXT_REMOTE_CONTROLS));
        assert!(!offers::<Paged<false>>(CLAP_EXT_REMOTE_CONTROLS));
        with_main_thread::<Paged<true>, _>(|main_thread| {
            assert_eq!(main_thread.count(), 2);
            let (drive, mix) = (PARAMETERS[0].numeric_id(), PARAMETERS[1].numeric_id());
            assert_eq!(
                page(main_thread, 0),
                (
                    Vec::new(),
                    0,
                    b"Main".to_vec(),
                    [Some(drive), None, Some(mix), None, None, None, None, None]
                )
            );
            assert_eq!(
                page(main_thread, 1),
                (
                    b"Output".to_vec(),
                    1,
                    b"Out".to_vec(),
                    [
                        Some(BYPASS.numeric_id()),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None
                    ]
                )
            );
        });
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn a_page_of_an_unknown_id_fails_the_check() {
        check(
            &PARAMETERS,
            &[RemoteControls::new("Main", &["drive", "tone"])],
        );
    }

    #[test]
    #[should_panic(expected = "more than eight")]
    fn a_page_of_more_than_eight_ids_fails_the_check() {
        check(&PARAMETERS, &[RemoteControls::new("Main", &["drive"; 9])]);
    }
}
