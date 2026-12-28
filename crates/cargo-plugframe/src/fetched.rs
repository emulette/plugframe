//! The folders of the target folder whose files a command fetches once and uses again, as the validators' sources. A
//! file says that all of one's files came, as a fetch stopped part-way leaves some of them.

use std::fs;
use std::io;
use std::path::Path;

/// The file `once` puts in a folder last.
const MARK: &str = ".plugframe-fetched";

/// Has `fetch` fill `folder`, which it finds gone, unless an earlier one finished and `file`, a path in the folder, is
/// there still. `failed` makes the error of a folder that could not be removed or marked.
pub(crate) fn once<E>(
    folder: &Path,
    file: &str,
    failed: impl Fn(io::Error) -> E,
    fetch: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let mark = folder.join(MARK);
    if mark.exists() && folder.join(file).exists() {
        return Ok(());
    }
    if folder.exists() {
        fs::remove_dir_all(folder).map_err(&failed)?;
    }
    fetch()?;
    fs::write(mark, "").map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_stopped_part_way_starts_over_and_a_finished_one_is_kept() {
        let parent = tempfile::tempdir().expect("the test's temporary folder can be written");
        let folder = parent.path().join("sdk");
        let put = |file: &str| {
            let file = folder.join(file);
            fs::create_dir_all(file.parent().expect("the file is in the folder"))
                .and_then(|()| fs::write(file, ""))
        };
        let stopped = once(
            &folder,
            "CMakeLists.txt",
            |error| error,
            || {
                put("CMakeLists.txt")?;
                put("base/.git")?;
                Err(io::Error::other("the network is gone"))
            },
        );
        assert!(stopped.is_err());
        let mut fetches = 0;
        let mut fetch = || {
            once(
                &folder,
                "CMakeLists.txt",
                |error| error,
                || {
                    fetches += 1;
                    assert!(!folder.exists(), "what the stopped fetch left is removed");
                    put("CMakeLists.txt")?;
                    put("base/source.cpp")
                },
            )
        };
        fetch().expect("the test's temporary folder can be written");
        fetch().expect("the test's temporary folder can be written");
        fs::remove_file(folder.join("CMakeLists.txt"))
            .expect("the test's temporary folder can be written");
        fetch().expect("the test's temporary folder can be written");
        assert_eq!(fetches, 2, "once, and again where the file is gone");
    }
}
