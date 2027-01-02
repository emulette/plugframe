//! The VST3 and CLAP bundles, both the one plugin library, which carries either format's entry points.
//!
//! - VST3: on macOS the library as `Contents/MacOS/<name>`, with its `Info.plist` and `PkgInfo`, signed ad hoc; on
//!   Windows as `Contents/x86_64-win/<name>.vst3`; on Linux as `Contents/<architecture>-linux/<name>.so`, the
//!   architecture as `uname -m` names it. `module_info.rs` writes what hosts read of it without loading it.
//! - CLAP: on macOS a bundle laid out as the VST3's; on Windows and Linux the library itself, renamed `<name>.clap`.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
#[cfg(unix)]
use std::process::Command;

use serde_json::Value;

use crate::cargo::{self, Build};
#[cfg(unix)]
use crate::command;
use crate::describe::{self, What};
use crate::errors::{BuildError, DescriptionError, ManifestError};
use crate::module_info;
use crate::package::Package;

/// A plugin format the library is bundled as.
#[derive(Clone, Copy)]
pub(crate) enum Format {
    Vst3,
    Clap,
}

/// The formats the manifest's `formats` names; both when it names none.
pub(crate) fn formats(package: &Package) -> Result<Vec<Format>, ManifestError> {
    let Some(names) = &package.formats else {
        return Ok(vec![Format::Vst3, Format::Clap]);
    };
    names
        .iter()
        .map(|name| match name.as_str() {
            "vst3" => Ok(Format::Vst3),
            "clap" => Ok(Format::Clap),
            _ => Err(ManifestError::Format(name.clone())),
        })
        .collect()
}

/// The formats of the manifest's that `bundle` and `validate` have to work on: an error where `formats` names none, as
/// it may for a package that makes an AU or an AAX plugin alone.
pub(crate) fn formats_made(package: &Package) -> Result<Vec<Format>, ManifestError> {
    let formats = formats(package)?;
    if formats.is_empty() {
        return Err(ManifestError::NoFormats);
    }
    Ok(formats)
}

/// How the name of a folder an output is built in starts.
const STAGING: &str = ".plugframe-";
/// The file that says of such a folder that what it holds is of no more use. Without it, the folder may be of another
/// command running, or hold the one copy of an output a stopped command was replacing.
const DISCARDED: &str = "discarded";

/// Builds a complete output beside its destination. A failed write cannot disturb the last build, and a rename
/// within the same volume can put it back if the new output cannot take its place. Once the new output is in place, the
/// old one that cannot be removed, as Windows refuses while a host has it open, is no failure: a note names it, and the
/// next output built in the same folder removes it.
pub(crate) fn replace<E>(
    destination: &Path,
    failed: impl Fn(&Path, io::Error) -> E,
    write: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let parent = destination.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| failed(parent, error))?;
    remove_discarded(parent);
    let staging = staging(parent).map_err(|error| failed(parent, error))?;
    let next = staging.join(destination.file_name().unwrap_or_default());
    let previous = staging.join("previous");
    let mut keep_backup = false;
    let result = write(&next).and_then(|()| {
        let moved = match fs::rename(destination, &previous) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(failed(destination, error)),
        };
        if let Err(error) = fs::rename(&next, destination) {
            if moved && let Err(error) = fs::rename(&previous, destination) {
                keep_backup = true;
                return Err(failed(&previous, error));
            }
            return Err(failed(destination, error));
        }
        Ok(())
    });
    // If even the restore failed, keep the backup at the path reported to the user.
    if keep_backup {
        return result;
    }
    let removed = discard(&staging);
    if let (Ok(()), Err(error)) = (&result, removed) {
        let left = BuildError::ReplacedNotRemoved {
            folder: staging,
            error,
        };
        crate::note(&left.to_string());
    }
    result
}

/// Makes a folder of its own in `parent` to build an output in: made exclusively, so that what another command or an
/// earlier output of this one left there is never mistaken for it.
fn staging(parent: &Path) -> io::Result<PathBuf> {
    let mut number = 0_u32;
    loop {
        let staging = parent.join(format!("{STAGING}{}-{number}", std::process::id()));
        match fs::create_dir(&staging) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            made => return made.map(|()| staging),
        }
    }
}

/// Removes `folder`, or marks it for `remove_discarded` where it cannot be.
fn discard(folder: &Path) -> io::Result<()> {
    fs::remove_dir_all(folder).inspect_err(|_| {
        // A folder that takes no mark stays, as the error says of it already.
        let _ = fs::write(folder.join(DISCARDED), "");
    })
}

/// Removes the folders in `parent` that `discard` could not remove before.
fn remove_discarded(parent: &Path) {
    let folders = fs::read_dir(parent).into_iter().flatten().flatten();
    for folder in folders {
        if folder.file_name().to_string_lossy().starts_with(STAGING)
            && folder.path().join(DISCARDED).exists()
        {
            // One still open stays for the next time: the note as it was left told of it.
            let _ = discard(&folder.path());
        }
    }
}

/// Fail if two resources, or a resource and a generated file, would have the same name on the destination volume.
pub(crate) fn copy_resource(source: &Path, destination: &Path) -> io::Result<()> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(destination)?;
    io::copy(&mut input, &mut output)?;
    output.set_permissions(input.metadata()?.permissions())
}

/// Copies the files the manifest's `resources` names into `folder`, a bundle's resources.
pub(crate) fn copy_resources(package: &Package, folder: &Path) -> Result<(), BuildError> {
    for resource in &package.resources {
        let copied = fs::create_dir_all(folder).and_then(|()| {
            let name = resource.file_name().unwrap_or(resource.as_os_str());
            copy_resource(resource, &folder.join(name))
        });
        copied.map_err(|error| BuildError::ResourceNotCopied {
            resource: resource.clone(),
            error,
        })?;
    }
    Ok(())
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Format::Vst3 => "vst3",
            Format::Clap => "clap",
        }
    }
}

/// Where the bundle of `format` is built.
pub(crate) fn path(package: &Package, format: Format) -> PathBuf {
    package.target_directory.join("bundles").join(format!(
        "{}.{}",
        package.bundle_name,
        format.extension()
    ))
}

/// What the VST3 plugin in `library`, as cargo built it, says of itself for the bundle's module info; `None`, said in a
/// note, where it does not: hosts then load the plugin and ask it.
///
/// # Errors
///
/// An error for a library without a VST3 factory, which no host would load.
pub(crate) fn module(library: &Path) -> Result<Option<Value>, DescriptionError> {
    match describe::vst3(library, What::Module) {
        Ok(module) => Ok(Some(module)),
        Err(error @ DescriptionError::NoFactory(_)) => Err(error),
        Err(error) => {
            crate::note(&format!(
                "the VST3 bundle has no moduleinfo.json, and hosts load the plugin to know it: {error}"
            ));
            Ok(None)
        }
    }
}

/// Wraps `library`, built as `build` says, as the package's bundle of `format`, replacing the one built before; a VST3
/// bundle with the module info of `module`, what the plugin says of itself, where it is given.
pub(crate) fn write(
    package: &Package,
    build: &Build,
    format: Format,
    library: &Path,
    module: Option<&Value>,
) -> Result<(), BuildError> {
    let bundle = path(package, format);
    let failed = |path: &Path, error| BuildError::BundleNotWritten {
        bundle: path.to_owned(),
        error,
    };
    replace(&bundle, failed, |next| {
        let binary =
            lay_out(package, format, next, library).map_err(|error| failed(&bundle, error))?;
        #[cfg(target_os = "macos")]
        name_library(&binary, &package.bundle_name)?;
        #[cfg(windows)]
        crate::version_info::write(
            package,
            vendor(package, module),
            package.copyright.as_deref(),
            &binary,
        )?;
        strip_locals(&binary, build)?;
        note_folders(package, build, &binary, &bundle)?;
        if let Some(resources) = resources(format, next) {
            fill_resources(package, format, &resources, module)?;
        }
        sign(next)
    })
}

/// The plugin's vendor: as the plugin itself says it in `module`, or as the manifest's `aax` or `au` table does.
#[cfg(windows)]
fn vendor<'a>(package: &'a Package, module: Option<&'a Value>) -> Option<&'a str> {
    module
        .and_then(|module| module["Factory Info"]["Vendor"].as_str())
        .or_else(|| package.aax.as_ref().map(|aax| aax.vendor.as_str()))
        .or_else(|| package.au.as_ref().map(|au| au.vendor.as_str()))
}

/// Keeps the `.pdb` at `built`, the symbols of a release build's binary, in `target/symbols/<command>`, in place of the
/// one of the build before, which is of another binary: cargo's own is the last build's, whichever command ran it, and
/// matches the binary of no other. None is kept of a build that made none, as with `strip = "symbols"`.
#[cfg(windows)]
pub(crate) fn keep_symbols(
    package: &Package,
    build: &Build,
    command: &str,
    built: &Path,
) -> Result<(), BuildError> {
    if !build.release || build.hot_reload {
        return Ok(());
    }
    let folder = package.target_directory.join("symbols").join(command);
    let kept = folder.join(built.file_name().unwrap_or_default());
    let copied = if built.exists() {
        fs::create_dir_all(&folder).and_then(|()| fs::copy(built, &kept).map(drop))
    } else {
        fs::remove_file(&kept).or_else(|error| match error.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        })
    };
    copied.map_err(|error| BuildError::SymbolsNotKept { file: kept, error })
}

/// Fills `folder`, the resources of the package's bundle of `format`: the manifest's, and the module info of `module`
/// in a VST3 bundle, where it is given.
fn fill_resources(
    package: &Package,
    format: Format,
    folder: &Path,
    module: Option<&Value>,
) -> Result<(), BuildError> {
    copy_resources(package, folder)?;
    match (format, module) {
        (Format::Vst3, Some(module)) => module_info::write(package, module.clone(), folder),
        _ => Ok(()),
    }
}

/// Where the bundle of `format` keeps its resources; none for a CLAP plugin outside macOS, which is one file.
fn resources(format: Format, bundle: &Path) -> Option<PathBuf> {
    let folder = bundle.join("Contents").join("Resources");
    match format {
        Format::Clap if cfg!(not(target_os = "macos")) => None,
        Format::Vst3 | Format::Clap => Some(folder),
    }
}

/// Puts `library` in `bundle`, laid out as the package's of `format`; returns where.
#[cfg(target_os = "macos")]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> io::Result<PathBuf> {
    let contents = bundle.join("Contents");
    fs::create_dir_all(contents.join("MacOS"))?;
    let binary = binary(package, bundle);
    fs::copy(library, &binary)?;
    fs::write(contents.join("Info.plist"), info_plist(package, format))?;
    fs::write(contents.join("PkgInfo"), "BNDL????")?;
    Ok(binary)
}

#[cfg(windows)]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> io::Result<PathBuf> {
    match format {
        Format::Vst3 => {
            let binaries = bundle.join("Contents").join("x86_64-win");
            fs::create_dir_all(&binaries)?;
            let binary = binaries.join(format!("{}.vst3", package.bundle_name));
            fs::copy(library, &binary)?;
            Ok(binary)
        }
        Format::Clap => {
            if let Some(parent) = bundle.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(library, bundle)?;
            Ok(bundle.to_owned())
        }
    }
}

#[cfg(target_os = "linux")]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> io::Result<PathBuf> {
    match format {
        Format::Vst3 => {
            let binaries = bundle
                .join("Contents")
                .join(format!("{}-linux", architecture(library)?));
            fs::create_dir_all(&binaries)?;
            let binary = binaries.join(format!("{}.so", package.bundle_name));
            fs::copy(library, &binary)?;
            Ok(binary)
        }
        Format::Clap => {
            if let Some(parent) = bundle.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(library, bundle)?;
            Ok(bundle.to_owned())
        }
    }
}

/// The architecture `library` is built for, which cargo's configuration may name another of than this machine's, as
/// `uname -m` names it there; this machine's for a library that says none of those listed.
#[cfg(target_os = "linux")]
fn architecture(library: &Path) -> io::Result<&'static str> {
    // The start of an ELF file up to `e_machine`, as elf(5) lays it out.
    let mut header = [0; 20];
    let mut file = fs::File::open(library)?;
    let machine = match io::Read::read_exact(&mut file, &mut header) {
        Ok(()) if header.starts_with(b"\x7fELF") => {
            let machine = [header[18], header[19]];
            // `EI_DATA`: 2 is big-endian.
            Some(if header[5] == 2 {
                u16::from_be_bytes(machine)
            } else {
                u16::from_le_bytes(machine)
            })
        }
        Err(error) if error.kind() != io::ErrorKind::UnexpectedEof => return Err(error),
        _ => None,
    };
    Ok(match machine {
        Some(3) => "i686",
        Some(40) => "armv7l",
        Some(62) => "x86_64",
        Some(183) => "aarch64",
        // Rust's names for the architectures cargo-plugframe runs on are the ones `uname -m` gives.
        _ => std::env::consts::ARCH,
    })
}

/// The binary of the package's bundle of `format`, the library a host on this machine loads of it.
pub(crate) fn binary_file(package: &Package, format: Format) -> PathBuf {
    let bundle = path(package, format);
    #[cfg(target_os = "macos")]
    return binary(package, &bundle);
    #[cfg(windows)]
    match format {
        Format::Vst3 => bundle
            .join("Contents")
            .join("x86_64-win")
            .join(format!("{}.vst3", package.bundle_name)),
        Format::Clap => bundle,
    }
    #[cfg(target_os = "linux")]
    match format {
        Format::Vst3 => bundle
            .join("Contents")
            .join(format!("{}-linux", std::env::consts::ARCH))
            .join(format!("{}.so", package.bundle_name)),
        Format::Clap => bundle,
    }
}

/// The binary of the macOS bundle `bundle` of the package.
#[cfg(target_os = "macos")]
pub(crate) fn binary(package: &Package, bundle: &Path) -> PathBuf {
    bundle
        .join("Contents")
        .join("MacOS")
        .join(&package.bundle_name)
}

/// Names the dynamic library `binary` `name`, in place of the path rustc linked it at, which a host has no use for:
/// before the bundle is signed, which renaming after undoes.
#[cfg(target_os = "macos")]
fn name_library(binary: &Path, name: &str) -> Result<(), BuildError> {
    command::run(
        Command::new("install_name_tool")
            .arg("-id")
            .arg(name)
            .arg(binary),
    )
    .map_err(BuildError::LibraryNotNamed)
}

/// Takes the local symbols out of `binary`, a bundle's, in a release build: the names of the plugin's own functions,
/// which no host needs. cargo's `strip` does so only where the profile sets it, and never in a library CMake links. The
/// library cargo built keeps them for reading a crash by, and a development build for a debugger, with the debug map.
/// Before the bundle is signed, which stripping after undoes.
#[cfg(target_os = "macos")]
pub(crate) fn strip_locals(binary: &Path, build: &Build) -> Result<(), BuildError> {
    if !build.release {
        return Ok(());
    }
    command::run(Command::new("strip").arg("-x").arg(binary)).map_err(BuildError::NotStripped)
}

/// As on macOS, and the debug information with them, which Linux keeps in the library. Said in a note where `strip`
/// does not: it may not be installed, or not read a library built for another processor.
#[cfg(target_os = "linux")]
fn strip_locals(binary: &Path, build: &Build) -> Result<(), BuildError> {
    if !build.release {
        return Ok(());
    }
    if let Err(error) = command::run(Command::new("strip").arg("--strip-unneeded").arg(binary)) {
        crate::note(&format!(
            "the bundle's library keeps its local symbols; set strip = \"symbols\" in the release profile to have the linker leave them out: {}",
            BuildError::NotStripped(error)
        ));
    }
    Ok(())
}

/// Windows keeps the symbols in a file of their own, beside the library cargo built.
#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "the other systems' fail")]
fn strip_locals(_binary: &Path, _build: &Build) -> Result<(), BuildError> {
    Ok(())
}

/// Says in a note which folders of this machine `binary`, of a release build's `bundle`, still names: rustc's remaps
/// reach neither `env!("CARGO_MANIFEST_DIR")` in the plugin's code nor the C and C++ a build script compiles.
pub(crate) fn note_folders(
    package: &Package,
    build: &Build,
    binary: &Path,
    bundle: &Path,
) -> Result<(), BuildError> {
    if !build.release || build.hot_reload {
        return Ok(());
    }
    let bytes = fs::read(binary).map_err(|error| BuildError::BundleNotWritten {
        bundle: bundle.to_owned(),
        error,
    })?;
    let folders = cargo::source_folders(package, build)?;
    let named = named_folders(&bytes, folders.iter().map(|folder| folder.path.as_path()));
    if !named.is_empty() {
        let name = bundle.file_name().unwrap_or(bundle.as_os_str());
        crate::note(&format!(
            "{} names folders of this machine, as by env!(\"CARGO_MANIFEST_DIR\") or by __FILE__ in C a build script compiles: {}",
            name.to_string_lossy(),
            named.join(", ")
        ));
    }
    Ok(())
}

/// Those of `folders` whose paths `bytes` hold. One right below the root, as a container's `/src`, is not looked for:
/// it says nothing of the machine, and the paths of sources elsewhere hold its name too.
fn named_folders<'a>(bytes: &[u8], folders: impl Iterator<Item = &'a Path>) -> Vec<String> {
    folders
        .filter(|folder| {
            folder
                .components()
                .filter(|part| matches!(part, Component::Normal(_)))
                .count()
                > 1
        })
        .map(|folder| folder.to_string_lossy().into_owned())
        .filter(|folder| {
            bytes.windows(folder.len()).any(|window| {
                window
                    .iter()
                    .zip(folder.as_bytes())
                    .all(|(&one, &other)| is_same_in_a_path(one, other))
            })
        })
        .collect()
}

/// Whether two bytes of a path are the same to the system: Windows takes either separator, and a letter in either case.
fn is_same_in_a_path(one: u8, other: u8) -> bool {
    one == other
        || cfg!(windows)
            && (one.eq_ignore_ascii_case(&other)
                || [one, other].iter().all(|byte| b"/\\".contains(byte)))
}

/// Signs the bundle ad hoc, as macOS loads only signed code on Apple Silicon.
#[cfg(target_os = "macos")]
pub(crate) fn sign(bundle: &Path) -> Result<(), BuildError> {
    decompose_names(&bundle.join("Contents").join("MacOS"))
        .map_err(|error| BuildError::NotSigned(error.into()))?;
    command::run(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(bundle),
    )
    .map_err(BuildError::NotSigned)
}

/// Names the files in `folder`, a bundle's executables, by the decomposed characters macOS gives a path: codesign looks
/// for the bundle's executable by them, and takes one whose name in the folder is of composed characters, as `é` and
/// Hangul are typed, for a file beside it, by which the signature it makes is not valid.
#[cfg(target_os = "macos")]
fn decompose_names(folder: &Path) -> io::Result<()> {
    let files: Vec<fs::DirEntry> = fs::read_dir(folder)?.collect::<Result<_, _>>()?;
    for file in files {
        let name = file.file_name();
        let decomposed = name.to_str().and_then(apple::decomposed);
        if let Some(decomposed) = decomposed.filter(|decomposed| name != decomposed.as_str()) {
            fs::rename(file.path(), folder.join(decomposed))?;
        }
    }
    Ok(())
}

/// Core Foundation's spelling of file names.
#[cfg(target_os = "macos")]
mod apple {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::{self, NonNull};

    /// `kCFStringEncodingUTF8`.
    const UTF8: u32 = 0x0800_0100;
    /// macOS' `PATH_MAX`, past the 255 bytes a file's name has at most, thrice as many decomposed.
    const LONGEST: usize = 1024;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            encoding: u32,
            is_external: u8,
        ) -> *mut c_void;
        fn CFStringGetFileSystemRepresentation(
            string: *const c_void,
            buffer: *mut c_char,
            length: isize,
        ) -> u8;
        fn CFRelease(object: *const c_void);
    }

    /// `name` as macOS spells it in a path; `None` for one too long for a file's.
    pub(super) fn decomposed(name: &str) -> Option<String> {
        let length = isize::try_from(name.len()).ok()?;
        // SAFETY: the bytes are there for the call, which copies them, and a null allocator is the default one.
        let string = NonNull::new(unsafe {
            CFStringCreateWithBytes(ptr::null(), name.as_ptr(), length, UTF8, 0)
        })?;
        let mut buffer = [0_u8; LONGEST];
        // SAFETY: the string is a live CFString, and the buffer is written up to its length alone.
        let fits = unsafe {
            CFStringGetFileSystemRepresentation(
                string.as_ptr(),
                buffer.as_mut_ptr().cast(),
                LONGEST as isize,
            )
        };
        // SAFETY: the string was created above and is not used again.
        unsafe { CFRelease(string.as_ptr()) };
        if fits == 0 {
            return None;
        }
        let spelled = CStr::from_bytes_until_nul(&buffer).ok()?;
        spelled.to_str().ok().map(str::to_owned)
    }
}

#[cfg(not(target_os = "macos"))]
fn sign(_bundle: &Path) -> Result<(), BuildError> {
    Ok(())
}

/// `text` as XML, in an element or a quoted attribute, whose line breaks and tabs a reader keeps; the other control
/// characters, which XML has no way to write, are left out.
pub(crate) fn xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\n' | '\r' | '\t' => escaped.push_str(&format!("&#{};", u32::from(character))),
            character if character.is_control() => {}
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(target_os = "macos")]
fn info_plist(package: &Package, format: Format) -> String {
    let name = xml(&package.bundle_name);
    let bundle_id = xml(&format!("{}.{}", package.bundle_id, format.extension()));
    let version = xml(&package.version);
    let copyright = package
        .copyright
        .as_deref()
        .map_or_else(String::new, |copyright| {
            format!(
                "\t<key>NSHumanReadableCopyright</key>\n\t<string>{}</string>\n",
                xml(copyright)
            )
        });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>English</string>
	<key>CFBundleExecutable</key>
	<string>{name}</string>
	<key>CFBundleIdentifier</key>
	<string>{bundle_id}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{name}</string>
	<key>CFBundlePackageType</key>
	<string>BNDL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleSignature</key>
	<string>????</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
{copyright}</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_that_names_no_format_leaves_nothing_to_bundle_or_validate() {
        let mut package = crate::package::tests::package(None, None);
        assert_eq!(formats_made(&package).map(|formats| formats.len()), Ok(2));
        package.formats = Some(Vec::new());
        assert!(formats(&package).is_ok_and(|formats| formats.is_empty()));
        assert!(matches!(
            formats_made(&package),
            Err(ManifestError::NoFormats)
        ));
    }

    #[test]
    fn a_folder_of_this_machine_a_binary_names_is_found() {
        let folders = ["/Users/me/plugin", "/Users/me/.cargo", "/src"];
        let named = |bytes: &[u8]| named_folders(bytes, folders.iter().map(Path::new));
        assert_eq!(
            named(b"\0text/Users/me/plugin/assets\xff"),
            ["/Users/me/plugin"]
        );
        assert!(named(b"cargo/registry/src/log/src/lib.rs").is_empty());
        // As CMake and a drive's letter spell it.
        let folders = [r"C:\Users\me\plugin"];
        let named = named_folders(
            b"\0c:/users/me/plugin\\assets\xff",
            folders.iter().map(Path::new),
        );
        assert_eq!(!named.is_empty(), cfg!(windows));
    }

    #[test]
    fn a_failed_bundle_build_keeps_the_previous_bundle() {
        let folder = tempfile::tempdir().unwrap();
        let mut package = crate::package::tests::package(None, None);
        package.target_directory = folder.path().to_owned();
        let bundle = path(&package, Format::Vst3);
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("old"), "complete").unwrap();
        assert!(matches!(
            write(
                &package,
                &Build::default(),
                Format::Vst3,
                &folder.path().join("missing"),
                None
            ),
            Err(BuildError::BundleNotWritten { .. })
        ));
        assert_eq!(fs::read(bundle.join("old")).unwrap(), b"complete");
        // A missing staging output forces the second rename to fail after the first succeeded.
        let error = replace(&bundle, |_, error| error, |_| Ok(())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read(bundle.join("old")).unwrap(), b"complete");
    }

    /// A folder that lets nothing in it be removed stands for one Windows keeps while a host has a file in it open.
    #[cfg(unix)]
    #[test]
    fn an_old_bundle_that_cannot_be_removed_is_left_for_the_next_build() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let bundle = folder.path().join("Plugin.vst3");
        let build = |text: &str| {
            replace(
                &bundle,
                |_, error| error,
                |next| {
                    fs::create_dir_all(next.join("Contents"))?;
                    fs::write(next.join("Contents/binary"), text)
                },
            )
        };
        let let_remove = |contents: &Path, mode| {
            fs::set_permissions(contents, fs::Permissions::from_mode(mode)).unwrap();
        };
        let left = || -> Vec<PathBuf> {
            fs::read_dir(folder.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| *path != bundle)
                .collect()
        };
        build("old").unwrap();
        assert!(left().is_empty());
        let_remove(&bundle.join("Contents"), 0o555);
        let built = build("new");
        let after = left();
        // As a stopped command leaves it, with the one copy of what it was replacing.
        let stopped = folder.path().join(".plugframe-0-0");
        fs::create_dir_all(stopped.join("previous")).unwrap();
        // The command builds its next bundle beside the folder left.
        let next = build("newer");
        for folder in &after {
            let_remove(&folder.join("previous/Contents"), 0o755);
        }
        assert!(built.is_ok() && next.is_ok(), "{built:?} {next:?}");
        assert_eq!(after.len(), 1);
        assert_eq!(fs::read(bundle.join("Contents/binary")).unwrap(), b"newer");
        build("newest").unwrap();
        assert_eq!(left(), [stopped]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_signature_of_a_bundle_named_beyond_ascii_is_valid() {
        let folder = tempfile::tempdir().unwrap();
        let mut package = crate::package::tests::package(None, None);
        // Composed, as they are typed.
        package.bundle_name = "G\u{e9}n \u{d55c}\u{ae00}".to_owned();
        let bundle = folder.path().join("bundle.vst3");
        // Any program of this machine's stands for the library.
        let program = std::env::current_exe().unwrap();
        lay_out(&package, Format::Vst3, &bundle, &program).unwrap();
        sign(&bundle).unwrap();
        let verified = Command::new("codesign").arg("-v").arg(&bundle).output();
        let verified = verified.unwrap();
        assert!(
            verified.status.success(),
            "{}",
            String::from_utf8_lossy(&verified.stderr)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_vst3_library_lies_in_the_folder_of_the_architecture_it_is_built_for() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let package = crate::package::tests::package(None, None);
        let library = folder.path().join("library.so");
        for (machine, name) in [(183_u16, "aarch64-linux"), (62, "x86_64-linux")] {
            // A little-endian ELF library's header up to its machine.
            let mut header = b"\x7fELF\x02\x01\x01".to_vec();
            header.resize(16, 0);
            header.extend([3, 0]);
            header.extend(machine.to_le_bytes());
            fs::write(&library, header).expect("the test's temporary folder can be written");
            let bundle = folder.path().join(name);
            lay_out(&package, Format::Vst3, &bundle, &library)
                .expect("the test's temporary folder can be written");
            let binary = format!("Contents/{name}/{}.so", package.bundle_name);
            assert!(bundle.join(binary).exists(), "{name}");
        }
    }

    #[test]
    fn generated_files_and_resources_cannot_replace_one_another() {
        let folder = tempfile::tempdir().unwrap();
        let mut package = crate::package::tests::package(None, None);
        let first = folder.path().join("moduleinfo.json");
        fs::write(&first, "original").unwrap();
        package.resources = vec![first];
        let resources = folder.path().join("Resources");
        assert!(matches!(
            fill_resources(
                &package,
                Format::Vst3,
                &resources,
                Some(&module_info::tests::module())
            ),
            Err(BuildError::ModuleInfoNotWritten { error, .. })
                if error.kind() == io::ErrorKind::AlreadyExists
        ));
        assert_eq!(
            fs::read(resources.join("moduleinfo.json")).unwrap(),
            b"original"
        );

        let other = folder.path().join("Other");
        package.resources.push(resources.join("moduleinfo.json"));
        let error = copy_resources(&package, &other).unwrap_err();
        assert!(matches!(error, BuildError::ResourceNotCopied { .. }));
        // The system says only that the file exists, which names no cause.
        assert!(error.to_string().contains("same name"), "{error}");
    }

    #[test]
    fn only_a_vst3_bundle_of_a_plugin_that_describes_itself_has_a_module_info() {
        let module = module_info::tests::module();
        for (format, module, written) in [
            (Format::Vst3, Some(&module), true),
            (Format::Vst3, None, false),
            (Format::Clap, Some(&module), false),
        ] {
            let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
            let notices = folder.path().join("NOTICES");
            fs::write(&notices, "").expect("the test's temporary folder can be written");
            let mut package = crate::package::tests::package(None, None);
            package.resources = vec![notices];
            let resources = folder.path().join("Resources");
            fill_resources(&package, format, &resources, module)
                .expect("the test's temporary folder can be written");
            assert!(resources.join("NOTICES").exists());
            assert_eq!(resources.join("moduleinfo.json").exists(), written);
        }
    }
}
