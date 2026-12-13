//! Leaves the glue's C ABI out of the library where `cargo plugframe bundle` builds a VST3 or CLAP bundle, which takes
//! nothing of it: a dynamic library exports every unmangled function of the crates it is built of.

/// What `cargo plugframe bundle` sets as it builds a VST3 or CLAP bundle.
const BUNDLE: &str = "PLUGFRAME_BUNDLE";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(plugframe_bundle)");
    println!("cargo::rerun-if-env-changed={BUNDLE}");
    if std::env::var_os(BUNDLE).is_some() {
        println!("cargo::rustc-cfg=plugframe_bundle");
    }
}
