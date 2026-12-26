//! Files are not dragged out of the editor on Linux: no press starts a drag.

use std::path::PathBuf;

pub(crate) fn is_held() -> bool {
    false
}

pub(crate) fn run(_files: &[PathBuf]) {}
