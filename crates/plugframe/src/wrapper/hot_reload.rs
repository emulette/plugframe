//! What the format adapters' hot reload shells share: the plugin's library as `cargo build` rewrites it, and the slot
//! that holds an instance the shell may swap for one of a newer library while the host calls it.
//!
//! A shell is a development build: the bundle the host loads forwards every call to the plugin's own dynamic library,
//! loaded from a copy, and loads it again as it changes.

use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// What the crate of a shell, which `cargo plugframe` writes, names.
#[derive(Debug)]
pub struct Shell {
    /// The plugin's library, as `cargo build` writes it.
    pub library: &'static str,
    /// The plugin's name and version, whose log the shell writes to.
    pub name: &'static str,
    /// As above.
    pub version: &'static str,
}

/// How often a shell looks at the library: often enough that a build is in the host by the time the developer looks.
pub const HOT_RELOAD_PERIOD: Duration = Duration::from_millis(300);

/// How long the library must stay as it is before a shell loads it. The linker, and on macOS the ad hoc signature it
/// adds, write the file in more than one step; a second without a change is well past the last of them.
const SETTLED_AFTER: Duration = Duration::from_secs(1);

/// What the copies of a shell's library are named by, before the process, the shell and the time.
const COPY_PREFIX: &str = "plugframe-hot-reload-";

/// How old a copy another process left in the temporary folder must be before a shell removes it: long past the
/// moment between its copying and its loading, the only time a live process needs it on disk.
const STALE_COPY_AGE: Duration = Duration::from_secs(60);

/// The name of the function by which a shell tells a library it loaded its status, [`plugframe_hot_reload_notice_1`],
/// versioned as its arguments are: a shell left loaded calls the function of a library built later.
pub const NOTICE_SYMBOL: &[u8] = b"plugframe_hot_reload_notice_1\0";

/// The type of the function [`NOTICE_SYMBOL`] names.
pub type Notice = unsafe extern "C" fn(generation: u32, refusal: *const c_char);

/// What a shell told the library it loaded, which the editor shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The library's generation: 0 for the copy a shell loads first, one more for each build after.
    pub generation: u32,
    /// When the shell told the library its generation.
    pub told: Instant,
    /// The last later generation a shell did not swap in for this one, and why.
    pub refused: Option<(u32, String)>,
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);

/// The status a shell told this library of; none where no shell loaded it, as for a release build.
pub fn status() -> Option<Status> {
    STATUS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Tells this library its status, as a shell calls it: with no refusal, that it is the library of `generation`; with
/// one, that the shell did not swap `generation` in for it, and why. A refusal before any generation is not kept.
///
/// # Safety
///
/// `refusal` is null or a nul-terminated string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub unsafe extern "C" fn plugframe_hot_reload_notice_1(generation: u32, refusal: *const c_char) {
    let refusal = (!refusal.is_null()).then(|| {
        // SAFETY: as the caller says: not null, so nul-terminated.
        unsafe { CStr::from_ptr(refusal) }
            .to_string_lossy()
            .into_owned()
    });
    let mut status = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    match refusal {
        None => {
            *status = Some(Status {
                generation,
                told: Instant::now(),
                refused: None,
            });
        }
        Some(why) => {
            if let Some(status) = status.as_mut() {
                status.refused = Some((generation, why));
            }
        }
    }
}

/// Tells a library its status by its `notice` function, as [`plugframe_hot_reload_notice_1`] has it. A refusal's text
/// is cut at a nul character.
///
/// # Safety
///
/// `notice` is the function [`NOTICE_SYMBOL`] names in a library that is loaded.
pub unsafe fn tell(notice: Notice, generation: u32, refusal: Option<&str>) {
    let refusal = refusal.map(|why| {
        let text = why.split('\0').next().unwrap_or_default();
        CString::new(text).unwrap_or_default()
    });
    // SAFETY: as the caller says; the refusal is null or nul-terminated, and outlives the call.
    unsafe {
        notice(
            generation,
            refusal
                .as_ref()
                .map_or(std::ptr::null(), |why| why.as_ptr()),
        )
    };
}

/// The plugin's library as a shell last loaded it: its modification time and its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> Option<Self> {
        Some(Self {
            modified: metadata.modified().ok()?,
            len: metadata.len(),
        })
    }
}

/// The plugin's dynamic library, which a shell loads from copies of its own as it changes.
///
/// A loaded library is never unloaded: its thread locals and the host's pointers into it may outlive any instance. A
/// copy is loaded, not the file `cargo build` writes, as Windows keeps a loaded file from being replaced and macOS
/// hands out the image it already has for a path it loaded before.
#[derive(Debug)]
pub struct Library {
    path: PathBuf,
    /// What tells this shell's copies from another's in the same process.
    shell: String,
    generations: u32,
    loaded: Option<Stamp>,
}

impl Library {
    /// The library at `path`, of the shell that `shell` names, unique in the process, as the address of one of its
    /// statics. Removes what copies other processes left in the temporary folder.
    pub fn new(path: PathBuf, shell: usize) -> Self {
        remove_stale_copies(&std::env::temp_dir(), SystemTime::now());
        Self {
            path,
            shell: format!("{shell:x}"),
            generations: 0,
            loaded: None,
        }
    }

    /// The library's path, as the shell was built with it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How many copies the shell loaded or tried to: the generation of the next.
    pub fn generations(&self) -> u32 {
        self.generations
    }

    /// Whether the library changed since the last `copy` and stayed as it is since, at `now`: a new build to load.
    pub fn changed(&self, now: SystemTime) -> bool {
        let Some(stamp) = fs::metadata(&self.path).ok().as_ref().and_then(Stamp::of) else {
            return false;
        };
        Some(stamp) != self.loaded
            && now
                .duration_since(stamp.modified)
                .is_ok_and(|age| age >= SETTLED_AFTER)
    }

    /// Copies the library to a file of its own in the temporary folder, for the shell to load and then remove, and
    /// notes it as loaded, so that `changed` waits for the next build whether or not the copy loads. It writes over no
    /// file already there.
    ///
    /// # Errors
    ///
    /// Where the library cannot be read, or the copy written.
    pub fn copy(&mut self) -> io::Result<PathBuf> {
        let metadata = fs::metadata(&self.path)?;
        self.loaded = Stamp::of(&metadata);
        self.generations = self.generations.saturating_add(1);
        let mut library = fs::File::open(&self.path)?;
        let (copy, mut file) = self.create_copy()?;
        // Written, not copied with `fs::copy`, which keeps the build's time: another process's sweep takes a copy by
        // its age as one no process is about to load.
        io::copy(&mut library, &mut file)?;
        Ok(copy)
    }

    /// Makes the file of the next copy, empty, named by the time: a path the process loaded before is not to come again,
    /// though its file is gone, as macOS gives the image loaded from it. A count would start again in a shell the host
    /// let go and loaded again in one process, whose statics are new and may be at the same address.
    fn create_copy(&self) -> io::Result<(PathBuf, fs::File)> {
        loop {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            let copy = std::env::temp_dir().join(format!(
                "{COPY_PREFIX}{}-{}-{}{}",
                std::process::id(),
                self.shell,
                now.as_nanos(),
                std::env::consts::DLL_SUFFIX
            ));
            match fs::File::create_new(&copy) {
                Ok(file) => return Ok((copy, file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// Removes the copies in `folder` older than `STALE_COPY_AGE` at `now`. One still loaded stays where the system keeps
/// it, as Windows does.
fn remove_stale_copies(folder: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let named = entry.file_name().to_string_lossy().starts_with(COPY_PREFIX);
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                now.duration_since(modified)
                    .is_ok_and(|age| age >= STALE_COPY_AGE)
            });
        if named && stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A value of a slot, with the calls that hold it.
///
/// It is never freed: a call may count itself in just as the slot moves on, and must find it there to count itself out
/// again. Only its value goes, once retired and held by none; what stays is a few bytes a swap.
struct Bound<T> {
    holders: AtomicUsize,
    value: UnsafeCell<Option<T>>,
}

/// Holds an instance for the host's calls, which a shell swaps for another on the main thread while they go on.
///
/// A call holds the instance current as it began until it ends; a swap retires the one it replaces, whose value the
/// shell takes back once no call holds it.
pub struct Slot<T> {
    current: AtomicPtr<Bound<T>>,
}

// SAFETY: a value is shared by the threads that hold it and moved out by the one that takes it back, once none does.
unsafe impl<T: Send + Sync> Sync for Slot<T> {}
// SAFETY: as above.
unsafe impl<T: Send + Sync> Send for Slot<T> {}

impl<T> std::fmt::Debug for Slot<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Slot").finish_non_exhaustive()
    }
}

fn bound<T>(value: T) -> *mut Bound<T> {
    Box::into_raw(Box::new(Bound {
        holders: AtomicUsize::new(0),
        value: UnsafeCell::new(Some(value)),
    }))
}

impl<T> Slot<T> {
    /// A slot holding `value`.
    pub fn new(value: T) -> Self {
        Self {
            current: AtomicPtr::new(bound(value)),
        }
    }

    /// The value current now, held until the guard drops: a swap does not take it back before.
    pub fn hold(&self) -> Held<'_, T> {
        loop {
            let pointer = self.current.load(Ordering::SeqCst);
            // SAFETY: a slot's bounds are never freed.
            let candidate = unsafe { &*pointer };
            candidate.holders.fetch_add(1, Ordering::SeqCst);
            // Counted in before this load, which a swap's store comes after where it finds the value current: the swap
            // then finds the count too, as the three are sequentially consistent.
            if self.current.load(Ordering::SeqCst) == pointer {
                return Held { bound: candidate };
            }
            candidate.holders.fetch_sub(1, Ordering::Release);
        }
    }

    /// Makes `value` current, retiring the one it replaces, which the calls that hold it go on using.
    pub fn replace(&self, value: T) -> Retired<T> {
        let old = self.current.swap(bound(value), Ordering::SeqCst);
        Retired { bound: old }
    }

    /// The current value, which the host ends with no call under way, as it frees the instance.
    pub fn into_inner(mut self) -> Option<T> {
        self.take_current()
    }

    /// The current value, taken out where no call can hold it.
    fn take_current(&mut self) -> Option<T> {
        let current = *self.current.get_mut();
        // SAFETY: a slot's bounds are never freed; with the slot borrowed mutably, no call holds the current one.
        unsafe { current.as_ref() }.and_then(|bound| unsafe { (*bound.value.get()).take() })
    }
}

/// A value of a slot held for a call.
pub struct Held<'a, T> {
    bound: &'a Bound<T>,
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: a value goes only once retired and held by none, and this holds it.
        unsafe { (*self.bound.value.get()).as_ref() }.expect("a held value is there")
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        self.bound.holders.fetch_sub(1, Ordering::Release);
    }
}

/// A value a swap replaced, which calls under way may still hold.
pub struct Retired<T> {
    bound: *const Bound<T>,
}

// SAFETY: as `Slot`'s.
unsafe impl<T: Send + Sync> Send for Retired<T> {}
// SAFETY: as above.
unsafe impl<T: Send + Sync> Sync for Retired<T> {}

impl<T> std::fmt::Debug for Retired<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Retired").finish_non_exhaustive()
    }
}

impl<T> Retired<T> {
    fn bound(&self) -> &Bound<T> {
        // SAFETY: a slot's bounds are never freed.
        unsafe { &*self.bound }
    }

    /// The value, which the calls that hold it share.
    pub fn get(&self) -> &T {
        // SAFETY: the value goes only as `take` consumes this.
        unsafe { (*self.bound().value.get()).as_ref() }
            .expect("a retired value is there until taken")
    }

    /// Whether a call holds the value now.
    pub fn held(&self) -> bool {
        self.bound().holders.load(Ordering::SeqCst) != 0
    }

    /// The value, once no call holds it; this again while one does.
    ///
    /// # Errors
    ///
    /// Gives `self` back while a call holds the value.
    pub fn take(self) -> Result<T, Self> {
        if self.held() {
            return Err(self);
        }
        // SAFETY: retired, so no call holds it from here on, and none does now.
        let value = unsafe { (*self.bound().value.get()).take() };
        Ok(value.expect("a retired value is there until taken"))
    }
}

impl<T> Drop for Slot<T> {
    fn drop(&mut self) {
        // Only its value goes, as for a retired one: see `Bound`.
        drop(self.take_current());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::*;

    #[test]
    fn a_library_keeps_the_generation_it_was_told_and_the_last_refusal_after_it() {
        assert_eq!(status(), None, "no shell told it");
        // SAFETY: the function's own, with no refusal or a nul-terminated one.
        unsafe {
            tell(plugframe_hot_reload_notice_1, 3, Some("not kept"));
            assert_eq!(status(), None, "a refusal before any generation");
            tell(plugframe_hot_reload_notice_1, 3, None);
            assert_eq!(status().map(|status| status.generation), Some(3));
            tell(plugframe_hot_reload_notice_1, 4, Some("ports changed\0cut"));
            let refused = status().and_then(|status| status.refused);
            assert_eq!(
                refused,
                Some((4, "ports changed".to_owned())),
                "cut at the nul"
            );
            tell(plugframe_hot_reload_notice_1, 5, Some("parameters changed"));
        }
        let refused = status().and_then(|status| status.refused);
        assert_eq!(refused, Some((5, "parameters changed".to_owned())));
        // SAFETY: as above.
        unsafe { tell(plugframe_hot_reload_notice_1, 6, None) };
        let status = status();
        assert_eq!(status.as_ref().map(|status| status.generation), Some(6));
        assert_eq!(
            status.and_then(|status| status.refused),
            None,
            "a new generation has none"
        );
    }

    #[test]
    fn a_held_value_outlives_its_swap_until_the_call_ends() {
        let slot = Slot::new(1);
        let held = slot.hold();
        let retired = slot.replace(2);
        assert_eq!(*held, 1);
        assert_eq!(*slot.hold(), 2);
        let retired = retired.take().expect_err("a call holds it");
        drop(held);
        assert_eq!(retired.take().ok(), Some(1));
    }

    #[test]
    fn calls_that_begin_after_a_swap_leave_the_retired_value_free() {
        let slot = Slot::new(1);
        let retired = slot.replace(2);
        let held = slot.hold();
        assert!(!retired.held());
        drop(held);
        assert_eq!(slot.into_inner(), Some(2));
    }

    /// A value that knows it was dropped, which no holder may see.
    struct Alive(Arc<AtomicBool>);

    impl Drop for Alive {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }

    #[test]
    fn no_call_sees_a_value_taken_back_however_the_threads_interleave() {
        let slot = Arc::new(Slot::new(Alive(Arc::new(AtomicBool::new(true)))));
        let stop = Arc::new(AtomicBool::new(false));
        let callers: Vec<_> = (0..4)
            .map(|_| {
                let (slot, stop) = (Arc::clone(&slot), Arc::clone(&stop));
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        assert!(slot.hold().0.load(Ordering::SeqCst));
                    }
                })
            })
            .collect();
        for _ in 0..2000 {
            let mut retired = slot.replace(Alive(Arc::new(AtomicBool::new(true))));
            loop {
                match retired.take() {
                    Ok(value) => break drop(value),
                    Err(again) => retired = again,
                }
                std::hint::spin_loop();
            }
        }
        stop.store(true, Ordering::Relaxed);
        for caller in callers {
            caller.join().expect("no caller saw a dropped value");
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "plugframe-hot-reload-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a temporary folder");
        folder
    }

    fn set_modified(path: &Path, modified: SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(modified))
            .expect("the file's time set");
    }

    #[test]
    fn a_build_is_loaded_once_it_settles_and_again_only_as_it_changes() {
        let folder = folder("changed");
        let path = folder.join("library");
        fs::write(&path, b"one").expect("written");
        let written = SystemTime::now();
        set_modified(&path, written);
        let mut library = Library::new(path.clone(), 1);
        assert!(!library.changed(written), "the linker may still write it");
        let later = written + SETTLED_AFTER;
        assert!(library.changed(later));
        let copy = library.copy().expect("copied");
        assert_eq!(fs::read(&copy).expect("the copy"), b"one");
        assert!(!library.changed(later), "loaded already");
        fs::write(&path, b"two").expect("written");
        set_modified(&path, later);
        assert!(library.changed(later + SETTLED_AFTER));
        let second = library.copy().expect("copied");
        assert_ne!(copy, second, "each generation loads from a file of its own");
        assert_eq!(library.generations(), 2);
        let _ = fs::remove_dir_all(folder);
        let _ = fs::remove_file(copy);
        let _ = fs::remove_file(second);
    }

    #[test]
    fn a_shell_loaded_again_in_the_process_leaves_the_copies_of_the_one_before() {
        let folder = folder("again");
        let path = folder.join("library");
        fs::write(&path, b"before").expect("written");
        let kept = Library::new(path.clone(), 3).copy().expect("copied");
        fs::write(&path, b"again").expect("written");
        // At the same address, its statics as new.
        let mut library = Library::new(path, 3);
        let copy = library.copy().expect("copied");
        assert_eq!(fs::read(&kept).expect("the copy before"), b"before");
        assert_eq!(fs::read(&copy).expect("the copy"), b"again");
        assert_eq!(library.generations(), 1, "a name taken is no generation");
        // Loaded, a copy is removed, but macOS goes on giving its image for the path.
        fs::remove_file(&copy).expect("removed");
        let next = Library::new(folder.join("library"), 3)
            .copy()
            .expect("copied");
        assert_ne!(next, copy);
        let _ = fs::remove_dir_all(folder);
        let _ = fs::remove_file(kept);
        let _ = fs::remove_file(next);
    }

    #[test]
    fn a_copy_of_an_old_build_is_not_taken_for_a_stale_one() {
        let folder = folder("fresh copy");
        let path = folder.join("library");
        fs::write(&path, b"old").expect("written");
        set_modified(&path, SystemTime::now() - 2 * STALE_COPY_AGE);
        let mut library = Library::new(path, 2);
        let copy = library.copy().expect("copied");
        remove_stale_copies(&std::env::temp_dir(), SystemTime::now());
        assert!(copy.exists());
        let _ = fs::remove_dir_all(folder);
        let _ = fs::remove_file(copy);
    }

    #[test]
    fn only_copies_old_enough_that_no_process_is_about_to_load_them_are_removed() {
        let folder = folder("stale");
        let now = SystemTime::now();
        let old = folder.join(format!("{COPY_PREFIX}1-a-0.dylib"));
        let fresh = folder.join(format!("{COPY_PREFIX}1-a-1.dylib"));
        let other = folder.join("other.dylib");
        for path in [&old, &fresh, &other] {
            fs::write(path, b"").expect("written");
            set_modified(path, now - STALE_COPY_AGE);
        }
        set_modified(&fresh, now);
        remove_stale_copies(&folder, now);
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(other.exists());
        let _ = fs::remove_dir_all(folder);
    }
}
