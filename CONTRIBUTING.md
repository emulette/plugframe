# Contributing to plugframe

Thank you for helping. Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). Coding agents also follow
[AGENTS.md](AGENTS.md); where this guide is more specific, it wins. Report bugs with the bug report form, discuss a new
public API or a change in behavior in an issue before writing the code, and report vulnerabilities as
[SECURITY.md](SECURITY.md) describes, not in a public issue.

## Setting up

- The toolchain in `rust-toolchain.toml`, with rustfmt and Clippy, `cargo-deny` 0.20.2 and Python 3.11.4 or later.
- macOS on Apple Silicon: Xcode and CMake. Windows x64: the MSVC Rust toolchain, Visual Studio's C++ tools, CMake and
  PowerShell 7.
- For the AAX builds, the AAX SDK from Avid, named by `AAX_SDK_DIR`. Without it the verify scripts leave them out.

## Checking a change

The verify scripts run what CI runs on each OS and stop at the first failure. Both install plughost's command, which the
bundle tests load the bundles with, build the bundles the tests load and the editor without egui's fonts, then run
every test and Clippy. The macOS script also builds the Audio Units it checks, runs the format validators on the probes'
bundles, `plughost check` on the probes' bundles and the examples' that no test of their own loads, rustfmt, rustdoc and
cargo-deny's license, ban and source checks. CI also runs cargo-deny's advisories check, which does not fail the run,
as a new advisory can come at any time.

```sh
scripts/verify-macos.sh                              # macOS
pwsh -NoProfile -File scripts/verify-windows.ps1     # Windows
```

While you work, run the narrowest test first, for example `cargo test -p plugframe --test <name>`, or one bundle test
by name, `cargo test -p plugframe-probe --test it -- <name>`, after building the bundles it loads, if any. Checks
that do not run on every push:

- **Before a release**, and when you change what the formats see: the CI workflow started by hand with `examples`, or
  `scripts/verify-macos.sh --examples` and `pwsh -NoProfile -File scripts/verify-windows.ps1 -Examples`, runs the format
  validators on the examples' and the templates' bundles, on Windows the probes' too.
- **Packaged crates**, when you change a manifest or what a package includes:
  `python3 release-tests/package-consumer/run.py` (`python` on Windows) builds the templates from the packaged crates
  alone and checks their bundles. The Release workflow runs it before publishing.
- **Sanitizers**, when you change `unsafe` code or what threads share: the crates' tests under AddressSanitizer and
  ThreadSanitizer, on macOS with nightly (`rustup toolchain install nightly --component rust-src`). `--target` keeps the
  sanitizer off build scripts and procedural macros.

  ```sh
  RUSTFLAGS=-Zsanitizer=address cargo +nightly test --locked --lib --tests --bins \
    --target aarch64-apple-darwin
  RUSTFLAGS=-Zsanitizer=thread cargo +nightly test -Zbuild-std --locked --lib --tests --bins \
    --target aarch64-apple-darwin
  ```

- **Hosts.** For a change in what hosts see, check the probe in the hosts it concerns, as `tools/probe/README.md`
  describes, and say which in the pull request.

## Making a change

- One logical change per pull request. A behavior change comes with tests, and a bug fix with a test that fails without
  it; a plugin's tests use `testing::TestHost`.
- plugframe follows [Semantic Versioning](https://semver.org/); while it is 0.x, a breaking change raises the minor
  version. Sessions and presets saved with an older version must keep restoring: a parameter's `id` and the state format
  are part of the contract.
- Code that runs in `Processor::process`, `reset`, `gain_reduction` or `meters` does not allocate, free, lock, block,
  log or do I/O.
- Public items have rustdoc that states the contract. Update the docs and examples that describe what you changed, and
  add a line under `## [Unreleased]` in `CHANGELOG.md` for a user-visible change.
- Discuss a new dependency in an issue first. Every `unsafe` block has a `// SAFETY:` comment.
- A plugin's library is the binary in its host's process, so the format adapters start plugframe's log and its panic
  hook as the plugin loads (`logging::init`), as an app does with `logging::start`. Other code logs through the `log`
  facade and prints nothing.

Commit messages follow the history: an imperative, capitalized summary of at most 72 characters with no trailing period
and no type prefix, then, when needed, a body wrapped at 72 characters that says what changed and why. Trailers go last.

AI tools are welcome. You are the author of what you submit: understand every line and run the checks yourself, disclose
the assistance with a `Co-Authored-By:` trailer and in the pull request, and post nothing you have not checked.

## Releases

The maintainer runs `scripts/bump-version.sh X.Y.Z`, which moves the workspace version and every place that names it
and dates the `Unreleased` changelog section as `## [X.Y.Z] - YYYY-MM-DD`, then tags `vX.Y.Z` on a `main` commit CI
passed. The Release workflow checks that the tag matches the workspace version, builds the templates from the
packaged crates, publishes the crates to crates.io and creates the GitHub release from the changelog section. A
published version is never reused: a fix ships as the next patch.

## License

plugframe is licensed under either the Apache License, Version 2.0, or the MIT license, at your option. Unless you
explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in
the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
