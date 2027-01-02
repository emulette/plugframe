//! What Windows shows of a binary in its properties' Details, and what installers and crash reports read of it: a
//! version resource with the bundle's name, version, vendor and copyright. It is written into the bundle's binary once
//! that is linked, as neither rustc nor the AAX SDK's build writes one.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{self, NonNull};

use crate::errors::BuildError;
use crate::package::Package;

/// `RT_VERSION` as `MAKEINTRESOURCE` gives it, and the one id Windows looks for a version resource by.
const RT_VERSION: *const u16 = ptr::without_provenance(16);
const VERSION_ID: *const u16 = ptr::without_provenance(1);
/// No language of its own, its texts in UTF-16: the language and the code page, as the texts' table is named by them.
const NEUTRAL: u16 = 0;
const UTF_16: u16 = 1200;
const TEXTS: &str = "000004b0";

/// `VS_FIXEDFILEINFO`'s values for a dynamic library, as verrsrc.h names them.
const VS_FFI_SIGNATURE: u32 = 0xFEEF_04BD;
const VS_FFI_STRUCVERSION: u32 = 0x0001_0000;
const VS_FFI_FILEFLAGSMASK: u32 = 0x3F;
const VS_FF_PRERELEASE: u32 = 0x2;
const VOS_NT_WINDOWS32: u32 = 0x0004_0004;
const VFT_DLL: u32 = 2;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn BeginUpdateResourceW(file: *const u16, delete_existing: i32) -> *mut c_void;
    fn UpdateResourceW(
        update: *mut c_void,
        kind: *const u16,
        name: *const u16,
        language: u16,
        data: *const c_void,
        length: u32,
    ) -> i32;
    fn EndUpdateResourceW(update: *mut c_void, discard: i32) -> i32;
}

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
}

/// Writes the package's version resource into `binary`, a bundle's, with `vendor` as the company where it is known, and
/// `copyright` where there is one. One the plugin's own build linked in stays as it is.
pub(crate) fn write(
    package: &Package,
    vendor: Option<&str>,
    copyright: Option<&str>,
    binary: &Path,
) -> Result<(), BuildError> {
    let failed = |error| BuildError::VersionNotWritten {
        binary: binary.to_owned(),
        error,
    };
    let path: Vec<u16> = binary.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path is nul-terminated, and the handle may be null.
    if unsafe { GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut()) } != 0 {
        return Ok(());
    }
    let file = binary.file_name().unwrap_or_default().to_string_lossy();
    let resource = resource(package, vendor, copyright, &file).map_err(failed)?;
    update(&path, &resource).map_err(failed)
}

/// Adds `resource` to the binary at `path`, which is nul-terminated, as its version resource.
fn update(path: &[u16], resource: &[u8]) -> io::Result<()> {
    let length = u32::try_from(resource.len()).map_err(io::Error::other)?;
    // SAFETY: the path is nul-terminated.
    let update = NonNull::new(unsafe { BeginUpdateResourceW(path.as_ptr(), 0) })
        .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: the update is open, the type and the name are ids, and the data is there for the call, which copies it.
    let added = unsafe {
        UpdateResourceW(
            update.as_ptr(),
            RT_VERSION,
            VERSION_ID,
            NEUTRAL,
            resource.as_ptr().cast(),
            length,
        )
    };
    let refused = (added == 0).then(io::Error::last_os_error);
    // SAFETY: the update is open, and ends here, discarded where nothing was added.
    let ended = unsafe { EndUpdateResourceW(update.as_ptr(), i32::from(refused.is_some())) };
    match refused {
        Some(error) => Err(error),
        None if ended == 0 => Err(io::Error::last_os_error()),
        None => Ok(()),
    }
}

/// The package's `VS_VERSIONINFO` for its binary named `file`.
fn resource(
    package: &Package,
    vendor: Option<&str>,
    copyright: Option<&str>,
    file: &str,
) -> io::Result<Vec<u8>> {
    let texts = [
        ("CompanyName", vendor),
        ("FileDescription", Some(package.bundle_name.as_str())),
        ("FileVersion", Some(package.version.as_str())),
        ("InternalName", Some(package.library.as_str())),
        ("LegalCopyright", copyright),
        ("OriginalFilename", Some(file)),
        ("ProductName", Some(package.bundle_name.as_str())),
        ("ProductVersion", Some(package.version.as_str())),
    ];
    let texts = texts
        .into_iter()
        .filter_map(|(key, text)| Some(Block::text(key, text?)))
        .collect::<io::Result<Vec<_>>>()?;
    let table = Block::parent(TEXTS, &texts)?;
    let translation = [NEUTRAL, UTF_16].map(u16::to_le_bytes).concat();
    let translation = Block::binary("Translation", &translation, &[])?;
    let root = Block::binary(
        "VS_VERSION_INFO",
        &fixed(&package.version),
        &[
            Block::parent("StringFileInfo", &[table])?,
            Block::parent("VarFileInfo", &[translation])?,
        ],
    )?;
    Ok(root.0)
}

/// The `VS_FIXEDFILEINFO` of `version`, a package's: its major, minor and patch, each at most what its 16 bits hold.
fn fixed(version: &str) -> Vec<u8> {
    let release = version.split(['-', '+']).next().unwrap_or_default();
    let mut numbers = release
        .split('.')
        .map(|number| number.parse::<u16>().unwrap_or(u16::MAX));
    let mut number = || u32::from(numbers.next().unwrap_or_default());
    let high = number() << 16 | number();
    let low = number() << 16;
    let prerelease = version
        .split('+')
        .next()
        .is_some_and(|version| version.contains('-'));
    [
        VS_FFI_SIGNATURE,
        VS_FFI_STRUCVERSION,
        // The file's version, then the product's.
        high,
        low,
        high,
        low,
        VS_FFI_FILEFLAGSMASK,
        if prerelease { VS_FF_PRERELEASE } else { 0 },
        VOS_NT_WINDOWS32,
        VFT_DLL,
        // No subtype, and no date.
        0,
        0,
        0,
    ]
    .map(u32::to_le_bytes)
    .concat()
}

/// One of the nested blocks a version resource is made of, each its length, its value's, whether that is text, its name,
/// the value and the blocks in it, the value and every block at a multiple of 4 bytes.
struct Block(Vec<u8>);

impl Block {
    /// A text, whose length is counted in UTF-16 units with the nul that ends it.
    fn text(key: &str, text: &str) -> io::Result<Self> {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let value = units.iter().copied().flat_map(u16::to_le_bytes);
        Self::new(key, true, units.len(), &value.collect::<Vec<u8>>(), &[])
    }

    fn binary(key: &str, value: &[u8], blocks: &[Self]) -> io::Result<Self> {
        Self::new(key, false, value.len(), value, blocks)
    }

    fn parent(key: &str, blocks: &[Self]) -> io::Result<Self> {
        Self::new(key, true, 0, &[], blocks)
    }

    /// An error for a block longer than its length can say.
    fn new(
        key: &str,
        is_text: bool,
        value_length: usize,
        value: &[u8],
        blocks: &[Self],
    ) -> io::Result<Self> {
        let size = |length: usize| u16::try_from(length).map_err(io::Error::other);
        // The length, which is known at the end.
        let mut bytes = vec![0; 2];
        bytes.extend(size(value_length)?.to_le_bytes());
        bytes.extend(u16::from(is_text).to_le_bytes());
        bytes.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        for part in [value]
            .into_iter()
            .chain(blocks.iter().map(|block| &*block.0))
        {
            if !part.is_empty() {
                bytes.resize(bytes.len().next_multiple_of(4), 0);
                bytes.extend(part);
            }
        }
        let length = size(bytes.len())?;
        bytes[..2].copy_from_slice(&length.to_le_bytes());
        Ok(Self(bytes))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::package::tests::package;

    #[link(name = "version")]
    unsafe extern "system" {
        fn GetFileVersionInfoW(
            file: *const u16,
            handle: u32,
            length: u32,
            data: *mut c_void,
        ) -> i32;
        fn VerQueryValueW(
            data: *const c_void,
            block: *const u16,
            value: *mut *const c_void,
            length: *mut u32,
        ) -> i32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// The text `key` of `binary`, and the first 8 words of its fixed part, as Windows reads them.
    fn read(binary: &Path, key: &str) -> (Option<String>, Vec<u32>) {
        let path = wide(&binary.to_string_lossy());
        // SAFETY: each text is nul-terminated, the data is as long as said, and the values lie in it, as long as said.
        unsafe {
            let length = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
            let mut data = vec![0_u8; length as usize];
            assert_ne!(
                GetFileVersionInfoW(path.as_ptr(), 0, length, data.as_mut_ptr().cast()),
                0
            );
            let value = |block: &str| {
                let mut value = ptr::null();
                let mut length = 0;
                let block = wide(block);
                let found = VerQueryValueW(
                    data.as_ptr().cast(),
                    block.as_ptr(),
                    &raw mut value,
                    &raw mut length,
                );
                (found != 0).then_some((value, length as usize))
            };
            let text = value(&format!("\\StringFileInfo\\{TEXTS}\\{key}")).map(|(text, length)| {
                let units = std::slice::from_raw_parts(text.cast::<u16>(), length);
                String::from_utf16_lossy(units.strip_suffix(&[0]).unwrap_or(units))
            });
            let (fixed, _) = value("\\").expect("the resource has a fixed part");
            let fixed = (0..8).map(|word| fixed.cast::<u32>().add(word).read_unaligned());
            (text, fixed.collect())
        }
    }

    #[test]
    fn windows_reads_what_the_binary_says_of_the_plugin_and_one_it_has_stays() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let binary = folder.path().join("Plugin.clap");
        // Any program without a version resource stands for the library.
        let program = std::env::current_exe().expect("the test's program has a path");
        fs::copy(program, &binary).expect("the test's temporary folder can be written");
        let mut package = package(None, None);
        package.version = "1.2.3-beta.1+build".to_owned();
        write(&package, Some("Example"), Some("© 예제"), &binary).expect("the resource is written");
        for (key, text) in [
            ("CompanyName", "Example"),
            ("FileDescription", "Plugin"),
            ("FileVersion", "1.2.3-beta.1+build"),
            ("LegalCopyright", "© 예제"),
            ("OriginalFilename", "Plugin.clap"),
        ] {
            assert_eq!(read(&binary, key).0.as_deref(), Some(text), "{key}");
        }
        let (_, fixed) = read(&binary, "");
        assert_eq!(fixed[2..6], [0x1_0002, 0x3_0000, 0x1_0002, 0x3_0000]);
        assert_eq!(fixed[7], VS_FF_PRERELEASE);

        write(&package, Some("Another"), None, &binary).expect("the resource is left");
        assert_eq!(read(&binary, "CompanyName").0.as_deref(), Some("Example"));
    }

    #[test]
    fn a_text_longer_than_a_resource_holds_is_an_error() {
        let copyright = "x".repeat(usize::from(u16::MAX));
        assert!(resource(&package(None, None), None, Some(&copyright), "Plugin.clap").is_err());
    }
}
