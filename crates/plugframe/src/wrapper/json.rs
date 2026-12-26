//! The JSON the adapters write of a plugin for cargo-plugframe, as text: a string of it, and the factory presets.

use super::Instance;
use crate::{Plugin, Preset, PresetTag, StateKind};

/// The factory presets of `P` for the files hosts keep presets in, in JSON: what each says of itself, and in
/// hexadecimal the state an instance saves that is made for it alone and the preset applied to; null for one that is not
/// applied.
pub fn presets_json<P: Plugin>() -> String {
    let presets: Vec<String> = P::PRESETS
        .iter()
        .enumerate()
        .map(|(index, preset)| {
            let instance = Instance::<P>::at_defaults();
            let state = if instance.apply_preset(index) {
                let state = instance.save(StateKind::Preset);
                let digits: String = state.iter().map(|byte| format!("{byte:02x}")).collect();
                json_string(&digits)
            } else {
                "null".to_owned()
            };
            format!(
                "{{\"Name\":{},\"Creator\":{},\"Description\":{},\"Instruments\":{},\"Styles\":{},\
                 \"Characters\":{},\"State\":{state}}}",
                json_string(preset.name()),
                json_string(preset.creator()),
                json_string(preset.description()),
                tags(preset, |tag| match tag {
                    PresetTag::Instrument(text) => Some(text),
                    PresetTag::Style(_) | PresetTag::Character(_) => None,
                }),
                tags(preset, |tag| match tag {
                    PresetTag::Style(text) => Some(text),
                    PresetTag::Instrument(_) | PresetTag::Character(_) => None,
                }),
                tags(preset, |tag| match tag {
                    PresetTag::Character(text) => Some(text),
                    PresetTag::Instrument(_) | PresetTag::Style(_) => None,
                }),
            )
        })
        .collect();
    format!("[{}]", presets.join(","))
}

/// The texts of the tags of `preset` that `of_kind` takes, in order, as a JSON array.
fn tags(preset: &Preset, of_kind: fn(PresetTag) -> Option<&'static str>) -> String {
    let texts: Vec<String> = preset
        .tags()
        .iter()
        .copied()
        .filter_map(of_kind)
        .map(json_string)
        .collect();
    format!("[{}]", texts.join(","))
}

/// `text` as a JSON string, quoted.
pub fn json_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character if character < ' ' => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, Parameter, Parameters, PluginError, Processor, Range, Setup};

    struct Silent;

    impl Processor for Silent {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    /// A plugin whose settings are a byte, which it refuses over 9: its first preset's is 7, its second's 10.
    struct Set(std::sync::atomic::AtomicU8);

    impl Plugin for Set {
        const NAME: &'static str = "Set";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            0.0,
        )];
        const PRESETS: &'static [Preset] = &[
            Preset::new("seven", "Seven \"7\"", &[("gain", 6.0)])
                .with_creator("Someone")
                .with_description("Loud")
                .with_tags(&[
                    PresetTag::Style("Jazz"),
                    PresetTag::Character("Soft"),
                    PresetTag::Instrument("Piano"),
                    PresetTag::Character("Clean"),
                ]),
            Preset::new("ten", "Ten", &[]),
        ];
        type Processor = Silent;

        fn new() -> Self {
            Self(std::sync::atomic::AtomicU8::new(0))
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Silent, PluginError> {
            Ok(Silent)
        }

        fn preset_state(&self, index: usize) -> Option<Vec<u8>> {
            Some(vec![[7, 10][index]])
        }

        fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            match bytes {
                [0..=9] => Ok(()),
                _ => Err("no setting".into()),
            }
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            vec![self.0.load(std::sync::atomic::Ordering::Relaxed)]
        }

        fn restore(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            self.0.store(bytes[0], std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    #[test]
    fn each_preset_says_what_it_is_and_has_the_state_of_an_instance_it_is_applied_to() {
        let applied = Instance::<Set>::at_defaults();
        assert!(applied.apply_preset(0));
        let state: String = applied
            .save(StateKind::Preset)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            presets_json::<Set>(),
            [
                r#"[{"Name":"Seven \"7\"","Creator":"Someone","Description":"Loud","Instruments":["Piano"],"#,
                r#""Styles":["Jazz"],"Characters":["Soft","Clean"],"State":""#,
                &state,
                r#""},{"Name":"Ten","Creator":"","Description":"","Instruments":[],"Styles":[],"Characters":[],"#,
                r#""State":null}]"#,
            ]
            .concat()
        );
    }

    #[test]
    fn a_text_s_quotes_backslashes_and_control_characters_are_escaped_and_the_rest_is_as_it_is() {
        assert_eq!(
            json_string("게인 \"Gain\" \\ a\n🎚"),
            r#""게인 \"Gain\" \\ a\u000A🎚""#
        );
    }
}
