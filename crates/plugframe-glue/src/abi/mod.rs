//! The C functions the formats' C++ glue calls; `cpp/include/plugframe.h` declares them. Each hands one host call
//! over; the instance is an opaque pointer, made by `plugframe_new` and freed by `plugframe_free`. Nothing here knows a
//! format SDK's types: the glue turns what its host says into the plain values these take.

mod aax;
mod analysis;
mod editor;
mod layout;
mod parameters;
mod plugin;
mod render;

// The C functions are exported by their names; only the types are Rust's to name.
pub use editor::{PfEditor, PfResizer, PfSize};
pub(crate) use layout::write_numbers;
pub use parameters::{PF_LABEL_ID, PF_LABEL_NAME, PF_LABEL_UNIT, PfParameterInfo};
pub use plugin::{PfBytes, PfEdits, PfPlugin, PfTransport, new};
pub use render::PfClipReader;
