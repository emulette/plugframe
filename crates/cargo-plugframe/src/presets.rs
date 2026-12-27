//! The factory presets as the files a host keeps presets in: `.vstpreset` for VST3 hosts and, on macOS, `.aupreset` for
//! AU hosts, in `target/bundles/<bundle name>.presets/<vendor>/<plugin>`, which a plugin's installer copies to where
//! hosts look. Each holds the state the plugin saves with the preset applied, which the library cargo built gives.

use std::fs;
use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::bundle::{self, Format, xml};
use crate::cargo;
use crate::describe::{self, What};
use crate::errors::{Error, PresetsError};
use crate::package::Package;

/// The version of the `.vstpreset` format.
const VST3_VERSION: i32 = 1;
/// The bytes of a `.vstpreset` before its first chunk: its mark, its version, the class id and the list's offset.
const VST3_HEADER: usize = 4 + 4 + CLASS_ID_LENGTH + 8;
const CLASS_ID_LENGTH: usize = 32;

/// A preset, as the plugin's library describes it.
struct Preset {
    name: String,
    creator: String,
    description: String,
    instruments: Vec<String>,
    styles: Vec<String>,
    characters: Vec<String>,
    state: Vec<u8>,
}

/// Builds the package's library and writes its factory presets as files, in place of those written before.
pub(crate) fn write(package: &Package, build: &cargo::Build) -> Result<(), Error> {
    let vst3 = bundle::formats(package)?
        .iter()
        .any(|format| matches!(format, Format::Vst3));
    #[cfg(target_os = "macos")]
    let au = package.au.as_ref();
    #[cfg(not(target_os = "macos"))]
    let au = None::<&crate::package::Au>;
    if !vst3 && au.is_none() {
        return Err(PresetsError::NoFormat.into());
    }
    // One build for both formats: a second library built at the first one's path would open as the first, which stays
    // open.
    let library = if au.is_some() {
        crate::glue::dynamic_library(&cargo::build_static_library(package, build)?)?
    } else {
        cargo::build_library(package, build)?
    };
    let mut files = Vec::new();
    if vst3 {
        files.extend(vst3_files(&describe::vst3(&library, What::Presets)?)?);
    }
    #[cfg(target_os = "macos")]
    if let Some(au) = au {
        files.extend(au_files(package, au, &describe::au_presets(&library)?)?);
    }
    let folder = package
        .target_directory
        .join("bundles")
        .join(format!("{}.presets", package.bundle_name));
    lay_out(&folder, &files)?;
    Ok(())
}

/// A file to write: the folders it is in and its name, and its bytes.
struct File {
    path: [String; 3],
    bytes: Vec<u8>,
}

/// Writes `files` into `folder`, made anew.
fn lay_out(folder: &Path, files: &[File]) -> Result<(), PresetsError> {
    let failed = |path: &Path, error| PresetsError::NotWritten {
        path: path.to_path_buf(),
        error,
    };
    bundle::replace(folder, failed, |staging| {
        for File {
            path: [vendor, plugin, name],
            bytes,
        } in files
        {
            let folder = staging.join(vendor).join(plugin);
            fs::create_dir_all(&folder).map_err(|error| failed(&folder, error))?;
            let file = folder.join(name);
            // The destination volume knows which Unicode spellings denote the same file.
            fs::File::create_new(&file)
                .and_then(|mut output| output.write_all(bytes))
                .map_err(|error| failed(&file, error))?;
        }
        Ok(())
    })
}

/// The presets of `list`, the library's description of them.
///
/// # Errors
///
/// No presets, one the plugin did not apply, whose state is null, and two whose files would have one name.
fn presets(list: &Value) -> Result<Vec<Preset>, PresetsError> {
    let mut presets: Vec<Preset> = Vec::new();
    for listed in list.as_array().into_iter().flatten() {
        let texts = |key: &str| -> Vec<String> {
            let texts = listed[key].as_array().into_iter().flatten();
            texts.map(text).collect()
        };
        let name = text(&listed["Name"]);
        let Some(state) = listed["State"].as_str().and_then(from_hexadecimal) else {
            return Err(PresetsError::NotApplied(name));
        };
        let file = file_name(&name);
        if let Some(other) = presets
            .iter()
            .find(|other| file_name(&other.name).to_lowercase() == file.to_lowercase())
        {
            return Err(PresetsError::SameFile {
                one: other.name.clone(),
                other: name,
                file,
            });
        }
        presets.push(Preset {
            name,
            creator: text(&listed["Creator"]),
            description: text(&listed["Description"]),
            instruments: texts("Instruments"),
            styles: texts("Styles"),
            characters: texts("Characters"),
            state,
        });
    }
    if presets.is_empty() {
        return Err(PresetsError::NoPresets);
    }
    Ok(presets)
}

/// The text `value` holds, empty for none.
fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// The bytes `text` gives two hexadecimal digits each; `None` for a text that is none.
fn from_hexadecimal(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|pair| {
            let digit = |byte: u8| char::from(byte).to_digit(16);
            u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok()
        })
        .collect()
}

/// `name` as the name of a file or a folder on every system: the characters one refuses as `_`, without the dots and
/// spaces at its end.
fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|character| match character {
            '\\' | '*' | '?' | '/' | ':' | '<' | '>' | '|' | '"' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect();
    match name.trim_end_matches(['.', ' ']) {
        "" => "_".to_owned(),
        name if crate::package::device_name(name) => format!("_{name}"),
        name => name.to_owned(),
    }
}

/// The `.vstpreset` files of the plugin `described`, in the folders hosts look for them by: its vendor's and its own.
fn vst3_files(described: &Value) -> Result<Vec<File>, PresetsError> {
    let plugin = text(&described["Name"]);
    let vendor = text(&described["Vendor"]);
    let files = presets(&described["Presets"])?
        .into_iter()
        .map(|preset| File {
            path: [
                file_name(&vendor),
                file_name(&plugin),
                format!("{}.vstpreset", file_name(&preset.name)),
            ],
            bytes: vstpreset(
                &text(&described["CID"]),
                &preset.state,
                &meta_info(
                    &plugin,
                    &vendor,
                    &text(&described["Sub Categories"]),
                    &preset,
                ),
            ),
        });
    Ok(files.collect())
}

/// A `.vstpreset` of the class `class_id`, 32 digits, with the component's `state` and the XML `info`: a header, the
/// chunks, and the list of where each is, all numbers from their low byte on. The controller of a plugin of plugframe's
/// keeps no state of its own, and a file has no chunk for it.
fn vstpreset(class_id: &str, state: &[u8], info: &str) -> Vec<u8> {
    let chunks = [(b"Comp", state), (b"Info", info.as_bytes())];
    let list = VST3_HEADER + state.len() + info.len();
    let mut file = Vec::new();
    file.extend_from_slice(b"VST3");
    file.extend_from_slice(&VST3_VERSION.to_le_bytes());
    file.extend_from_slice(class_id.as_bytes());
    file.extend_from_slice(&(list as i64).to_le_bytes());
    for (_, data) in chunks {
        file.extend_from_slice(data);
    }
    file.extend_from_slice(b"List");
    file.extend_from_slice(&(chunks.len() as i32).to_le_bytes());
    let mut offset = VST3_HEADER;
    for (id, data) in chunks {
        file.extend_from_slice(id);
        file.extend_from_slice(&(offset as i64).to_le_bytes());
        file.extend_from_slice(&(data.len() as i64).to_le_bytes());
        offset += data.len();
    }
    file
}

/// What a `.vstpreset` says of `preset` and its plugin for a host's browser, by the attributes of the SDK's
/// `vstpresetkeys.h`: the plugin's are not for the user to change, the preset's are.
fn meta_info(plugin: &str, vendor: &str, subcategories: &str, preset: &Preset) -> String {
    let first = |texts: &[String]| texts.first().cloned().unwrap_or_default();
    let attributes = [
        ("MediaType", "VstPreset".to_owned(), true),
        ("PlugInCategory", subcategories.to_owned(), true),
        ("PlugInName", plugin.to_owned(), true),
        ("PlugInVendor", vendor.to_owned(), true),
        ("MediaAuthor", preset.creator.clone(), false),
        ("MediaComment", preset.description.clone(), false),
        ("MusicalInstrument", first(&preset.instruments), false),
        ("MusicalStyle", first(&preset.styles), false),
        ("MusicalCharacter", preset.characters.join("|"), false),
    ];
    let attributes: String = attributes
        .iter()
        .filter(|(_, value, _)| !value.is_empty())
        .map(|(id, value, protected)| {
            let flags = if *protected { "writeProtected" } else { "" };
            format!(
                "\t<Attribute id=\"{id}\" value=\"{}\" type=\"string\" flags=\"{flags}\"/>\n",
                xml(value)
            )
        })
        .collect();
    format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<MetaInfo>\n{attributes}</MetaInfo>\n"
    )
}

#[cfg(target_os = "macos")]
use apple::au_files;

/// The AU's files.
#[cfg(target_os = "macos")]
mod apple {
    use serde_json::Value;

    use super::{File, file_name, presets};
    use crate::bundle::xml;
    use crate::errors::PresetsError;
    use crate::package::{Au, Package};

    /// How many characters of base64 a line of a property list holds, as Apple's tools write no longer ones.
    const BASE64_LINE: usize = 76;

    /// The `.aupreset` files of the presets `list` describes, in the folders hosts look for them by: the unit's
    /// vendor's and its own name's.
    pub(super) fn au_files(
        package: &Package,
        au: &Au,
        list: &Value,
    ) -> Result<Vec<File>, PresetsError> {
        let unit_type = crate::au::unit_type(package.kind, au.kind);
        let files = presets(list)?.into_iter().map(|preset| File {
            path: [
                file_name(&au.vendor),
                file_name(&package.bundle_name),
                format!("{}.aupreset", file_name(&preset.name)),
            ],
            bytes: aupreset(
                [unit_type, &au.subtype, &au.manufacturer],
                &preset.name,
                &preset.state,
            )
            .into_bytes(),
        });
        Ok(files.collect())
    }

    /// An `.aupreset`: the class info, as an XML property list, of the unit of `codes`, its type, subtype and
    /// manufacturer, whose state `PF_AU.cpp` takes back from `PlugframeState`.
    pub(super) fn aupreset(codes: [&str; 3], name: &str, state: &[u8]) -> String {
        let [unit_type, subtype, manufacturer] = codes.map(number);
        let state: String = base64(state)
            .as_bytes()
            .chunks(BASE64_LINE)
            .map(|line| format!("\t{}\n", String::from_utf8_lossy(line)))
            .collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>PlugframeState</key>
	<data>
{state}	</data>
	<key>manufacturer</key>
	<integer>{manufacturer}</integer>
	<key>name</key>
	<string>{}</string>
	<key>subtype</key>
	<integer>{subtype}</integer>
	<key>type</key>
	<integer>{unit_type}</integer>
	<key>version</key>
	<integer>0</integer>
</dict>
</plist>
"#,
            xml(name)
        )
    }

    /// The number of the four characters of `code`, the first its high byte.
    fn number(code: &str) -> u32 {
        code.bytes()
            .fold(0, |number, byte| (number << 8) | u32::from(byte))
    }

    /// `bytes` in base64.
    pub(super) fn base64(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        bytes
            .chunks(3)
            .flat_map(|chunk| {
                let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
                let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
                [18, 12, 6, 0]
                    .into_iter()
                    .enumerate()
                    .map(move |(at, shift)| {
                        // A chunk of n bytes has n + 1 digits.
                        if at > chunk.len() {
                            '='
                        } else {
                            char::from(DIGITS[(bits >> shift & 63) as usize])
                        }
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CLASS_ID: &str = "0123456789ABCDEF0011223344556677";

    /// A made-up plugin's description, as plugframe-vst3 gives it.
    fn described() -> Value {
        json!({
            "CID": CLASS_ID,
            "Name": "Gain/Pro",
            "Vendor": "A & B",
            "Sub Categories": "Fx|EQ",
            "Presets": [
                {
                    "Name": "Soft \"Keys\"",
                    "Creator": "Someone",
                    "Description": "One line\nand <another>",
                    "Instruments": ["Piano|A. Piano", "Strings"],
                    "Styles": ["Jazz"],
                    "Characters": ["Soft", "Clean"],
                    "State": "00ff7F",
                },
                {
                    "Name": "Plain",
                    "Creator": "",
                    "Description": "",
                    "Instruments": [],
                    "Styles": [],
                    "Characters": [],
                    "State": "",
                },
            ],
        })
    }

    #[test]
    fn a_vstpreset_holds_the_class_the_state_and_what_the_preset_says_where_its_list_says() {
        let files = vst3_files(&described()).expect("the description is whole");
        let [file, plain] = &files[..] else {
            panic!("a file a preset");
        };
        assert_eq!(file.path, ["A & B", "Gain_Pro", "Soft _Keys_.vstpreset"]);
        let bytes = &file.bytes;
        assert_eq!(&bytes[..4], b"VST3");
        assert_eq!(bytes[4..8], [1, 0, 0, 0]);
        assert_eq!(&bytes[8..40], CLASS_ID.as_bytes());
        let number = |at: usize| {
            let bytes = bytes[at..at + 8].try_into().expect("eight bytes");
            usize::try_from(i64::from_le_bytes(bytes)).expect("an offset or a length")
        };
        let list = number(40);
        assert_eq!(&bytes[list..list + 4], b"List");
        assert_eq!(bytes[list + 4..list + 8], [2, 0, 0, 0]);
        assert_eq!(bytes.len(), list + 8 + 2 * 20);
        let chunk = |entry: usize, id: &[u8; 4]| {
            let at = list + 8 + entry * 20;
            assert_eq!(&bytes[at..at + 4], id);
            let start = number(at + 4);
            &bytes[start..start + number(at + 12)]
        };
        assert_eq!(chunk(0, b"Comp"), [0x00, 0xff, 0x7f]);
        let info = chunk(1, b"Info");
        assert_eq!(
            String::from_utf8_lossy(info),
            concat!(
                "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<MetaInfo>\n",
                "\t<Attribute id=\"MediaType\" value=\"VstPreset\" type=\"string\" flags=\"writeProtected\"/>\n",
                "\t<Attribute id=\"PlugInCategory\" value=\"Fx|EQ\" type=\"string\" flags=\"writeProtected\"/>\n",
                "\t<Attribute id=\"PlugInName\" value=\"Gain/Pro\" type=\"string\" flags=\"writeProtected\"/>\n",
                "\t<Attribute id=\"PlugInVendor\" value=\"A &amp; B\" type=\"string\" flags=\"writeProtected\"/>\n",
                "\t<Attribute id=\"MediaAuthor\" value=\"Someone\" type=\"string\" flags=\"\"/>\n",
                "\t<Attribute id=\"MediaComment\" value=\"One line&#10;and &lt;another&gt;\" type=\"string\" flags=\"\"/>\n",
                "\t<Attribute id=\"MusicalInstrument\" value=\"Piano|A. Piano\" type=\"string\" flags=\"\"/>\n",
                "\t<Attribute id=\"MusicalStyle\" value=\"Jazz\" type=\"string\" flags=\"\"/>\n",
                "\t<Attribute id=\"MusicalCharacter\" value=\"Soft|Clean\" type=\"string\" flags=\"\"/>\n",
                "</MetaInfo>\n",
            )
        );
        assert!(!String::from_utf8_lossy(&plain.bytes).contains("MediaAuthor"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_aupreset_is_the_unit_s_class_info_with_the_state() {
        use std::process::Command;

        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let file = folder.path().join("Preset.aupreset");
        let state: Vec<u8> = (0..=255).collect();
        let written = apple::aupreset(["aufx", "Gain", "Exmp"], "Soft & <Clean>", &state);
        fs::write(&file, written).expect("the test's temporary folder can be written");
        let value = |key: &str| {
            let output = Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&file)
                .output()
                .expect("plutil runs");
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        assert_eq!(value("version"), "0");
        assert_eq!(value("name"), "Soft & <Clean>");
        for (key, code) in [
            ("type", *b"aufx"),
            ("subtype", *b"Gain"),
            ("manufacturer", *b"Exmp"),
        ] {
            assert_eq!(value(key), u32::from_be_bytes(code).to_string());
        }
        assert_eq!(value("PlugframeState"), apple::base64(&state));
        for (bytes, text) in [(&b"f"[..], "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v")] {
            assert_eq!(apple::base64(bytes), text);
        }
    }

    #[test]
    fn a_name_is_one_every_system_takes() {
        for (name, file) in [
            ("Keys", "Keys"),
            ("a\\b*c?d/e:f<g>h|i\"j\nk", "a_b_c_d_e_f_g_h_i_j_k"),
            ("Loud. . ", "Loud"),
            ("..", "_"),
            ("피아노", "피아노"),
            ("CON", "_CON"),
            ("AuX.piano", "_AuX.piano"),
            ("Lpt3", "_Lpt3"),
            ("COM¹", "_COM¹"),
            ("Console", "Console"),
        ] {
            assert_eq!(file_name(name), file);
        }
    }

    #[test]
    fn presets_no_file_can_be_written_of_are_refused() {
        let listed = |presets: &[(&str, Value)]| {
            let presets = presets
                .iter()
                .map(|(name, state)| json!({ "Name": name, "State": state }));
            super::presets(&presets.collect())
        };
        assert!(matches!(listed(&[]), Err(PresetsError::NoPresets)));
        assert!(matches!(
            listed(&[("One", json!("00")), ("Two", Value::Null)]),
            Err(PresetsError::NotApplied(name)) if name == "Two"
        ));
        assert!(matches!(
            listed(&[("Loud?", json!("")), ("loud*", json!(""))]),
            Err(PresetsError::SameFile { one, other, .. }) if one == "Loud?" && other == "loud*"
        ));
    }

    #[test]
    fn a_failed_export_keeps_the_last_complete_set_of_files() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let presets = folder.path().join("Gain.presets");
        let file = |name: &str| File {
            path: ["Example", "Gain", name].map(str::to_owned),
            bytes: name.as_bytes().to_vec(),
        };
        lay_out(&presets, &[file("old.vstpreset")]).unwrap();
        let plugin = presets.join("Example/Gain");
        let original = || {
            assert_eq!(
                fs::read(plugin.join("old.vstpreset")).unwrap(),
                b"old.vstpreset"
            );
            assert_eq!(fs::read_dir(&plugin).unwrap().count(), 1);
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        };
        // The last file cannot be created, after the first has already been written.
        assert!(lay_out(&presets, &[file("new.vstpreset"), file(&"a".repeat(1024))]).is_err());
        original();
        assert!(lay_out(&presets, &[file("same.vstpreset"), file("same.vstpreset")]).is_err());
        original();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn two_spellings_of_a_name_cannot_overwrite_one_another() {
        let folder = tempfile::tempdir().unwrap();
        let presets = folder.path().join("Gain.presets");
        let mut listed = described();
        listed["Presets"][0]["Name"] = "가".into();
        listed["Presets"][1]["Name"] = "\u{1100}\u{1161}".into();
        let files = vst3_files(&listed).unwrap();
        // APFS treats the two spellings as one name. On a volume that distinguishes
        // them both files have to survive.
        if let Err(error) = lay_out(&presets, &files) {
            assert!(matches!(error, PresetsError::NotWritten { error, .. }
                if error.kind() == std::io::ErrorKind::AlreadyExists));
            assert!(!presets.exists());
        } else {
            for file in files {
                let path = file
                    .path
                    .iter()
                    .fold(presets.clone(), |path, name| path.join(name));
                assert_eq!(fs::read(path).unwrap(), file.bytes);
            }
        }
    }

    #[test]
    fn the_folder_is_made_anew() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let presets = folder.path().join("Gain.presets");
        let file = |name: &str| File {
            path: ["Example", "Gain", name].map(str::to_owned),
            bytes: name.as_bytes().to_vec(),
        };
        for name in ["old.vstpreset", "new.vstpreset"] {
            lay_out(&presets, &[file(name)]).expect("the test's temporary folder can be written");
        }
        let plugin = presets.join("Example/Gain");
        assert!(!plugin.join("old.vstpreset").exists());
        assert_eq!(
            fs::read(plugin.join("new.vstpreset")).ok().as_deref(),
            Some(&b"new.vstpreset"[..])
        );
    }
}
