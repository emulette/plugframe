# Contributing to plugframe

Thank you for helping. Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). Coding agents also follow
[AGENTS.md](AGENTS.md); where this guide is more specific, it wins. Report bugs with the bug report form, discuss a new
public API or a change in behavior in an issue before writing the code, and report vulnerabilities as
[SECURITY.md](SECURITY.md) describes, not in a public issue.

## Setting up

- The toolchain in `rust-toolchain.toml`, with rustfmt and Clippy, `cargo-deny` 0.20.2 and Python 3.11.4 or later.
- macOS on Apple Silicon: Xcode and CMake. Windows x64: the MSVC Rust toolchain, Visual Studio's C++ tools, CMake and
  PowerShell 7. Linux x86_64: a C++ compiler, CMake, Make, unzip, pkg-config, the ALSA headers (`libasound2-dev` on
  Debian and Ubuntu), OpenGL and EGL, and `xvfb-run`.
- For the AAX builds, the AAX SDK from Avid, named by `AAX_SDK_DIR`. Without it the verify scripts leave them out.

## Checking a change

The verify scripts run what CI runs on each OS and stop at the first failure. They install plughost's command, whose
helper the bundle tests load the bundles with, build the bundles the tests load, given the AAX SDK some AAX plugins too,
run the format validators on the probes' bundles, check that a probe's binaries export the formats' entry points alone,
then run every test and Clippy. The macOS script also builds and validates Audio Units, runs `plughost check` on the
examples' bundles that no test of their own loads and on Gain's release build, checks that the binaries hold no path of
this machine, and runs rustfmt, rustdoc and cargo-deny's license, ban and source checks. The Linux script does the same but for the Audio
Units and the AAX, which are not built there. Its tests open the editor on an X11 display and work its pointer and keys, so give it a
display of its own, as below; run alone, they also need `DBUS_SESSION_BUS_ADDRESS=disabled:`, away from your input method. CI also checks the workspace
with the minimum supported Rust version, the `rust-version` of `Cargo.toml`:
`cargo +<rust-version> check --workspace --all-targets --all-features --locked`.

```sh
scripts/verify-macos.sh                              # macOS
pwsh -NoProfile -File scripts/verify-windows.ps1     # Windows
xvfb-run --auto-servernum scripts/verify-linux.sh    # Linux
```

While you work, run the narrowest test first, for example `cargo test -p plugframe --test <name>`, or one bundle test
by name, `cargo test -p plugframe-probe --test it -- <name>`, after building the bundles it loads, if any. Checks
that do not run on every push:

- **Packaged crates**, when you change a manifest or what a package includes:
  `python3 release-tests/package-consumer/run.py` (`python` on Windows) builds the templates from the packaged crates
  alone and checks their bundles. The Release workflow runs it before publishing.
- **AAX switches**, when changing parameter conversion. After building the Probe and Probe Wide AAX bundles on
  macOS, compare the SDK controls with the processor between switch positions.

  ```sh
  for package in plugframe-probe plugframe-probe-wide; do
      build="target/aax-build/$package"
      cmake --build "$build" --target PF_AAX_TestToggles && "$build/PF_AAX_TestToggles" || exit 1
  done
  ```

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
  describes, and say which in the pull request. A change to instruments, MIDI, or input and output layouts also takes
  the probe variants' checks (the READMEs of `tools/probe-instrument`, `tools/probe-midi`, `tools/probe-mono`,
  `tools/probe-tone` and `tools/probe-wide`), and a change to an adapter's audio path the probe's and the examples'
  again. Install release builds in hosts: a debug build's egui takes tens of milliseconds for a frame that changes the
  zoom, too slow to judge dragging and sizing by. The REAPER script rebuilds the probe's VST3 and CLAP in debug, so
  give it `--no-build` after building release bundles.
- **System dialogs**, when you change `plugframe-ui`'s `dialogs`: no example or probe opens one, so add a temporary
  example to `plugframe-ui` that calls `dialogs::save_path(Some(<folder>), <suggested name>, "csv", ..)` and prints the
  path it returns (on macOS, start `NSApplication` first), run it on both systems, and remove it:
  - suggested `x` in a folder that holds `x.csv`: a replace warning, and replacing returns `x.csv`;
  - suggested `Vocal 1.2`: returns `Vocal 1.2.csv`;
  - suggested `x.txt`, an extension the system knows: returns `x.csv` on macOS and `x.txt.csv` on Windows, with a
    replace warning when that file exists;
  - on Windows, extension `tar.gz` and suggested `c.tar.gz`: returns `c.tar.gz`;
  - on Windows, `dialogs::trash` on a file on a network path (`\\wsl.localhost\...` or a share): it asks to delete for
    good, and cancelling leaves the file and returns `TrashError::Cancelled`, agreeing deletes it and returns `Ok`; a
    file on the C drive goes to the Recycle Bin by a relative path too.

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

The maintainer releases in this order, each step after the one before has finished. A check that passed is not run
again unless the code changes after it.

1. On the last code commit, the verify scripts on every system and the other checks above that the release's changes
   touch. A patch release breaks no public API; a change to the glue's C ABI raised the number in
   `plugframe_glue_abi_N`. A fix after this is checked by what it touches. When the tests grew more than the code since
   the last tag, read the tests the release adds again by the Tests rules in `AGENTS.md`:

   ```sh
   PREV=$(git describe --tags --abbrev=0)
   git diff --shortstat "$PREV" -- ':(glob)**/tests/**' ':(glob)**/*tests.rs'
   git diff --shortstat "$PREV" -- ':(glob)crates/*/src/**' ':(exclude,glob)**/*tests.rs'
   ```

2. On `main`, `scripts/bump-version.sh X.Y.Z`, which moves the workspace version and every place that names it and dates
   the `Unreleased` changelog section as `## [X.Y.Z] - YYYY-MM-DD`. A minor release says in that section how to move to
   it. A release that moves to another plughost moves the version the bundle tests and the templates name
   (`tools/test-host/Cargo.toml`, `template/.github/workflows/ci.yml`, `template/README.md`) in step 1, as code. The
   bump changes no code, so the checks are not run again.
3. Push `main` alone, without the tag and without pushing the same commit to another branch, and wait for that commit's
   CI. If it fails, there is no tag: fix it and push again.

   ```sh
   git push origin main
   SHA=$(git rev-parse HEAD)
   until RUN=$(gh run list --workflow ci.yml --commit "$SHA" --limit 1 --json databaseId --jq '.[0].databaseId // empty') && [ -n "$RUN" ]; do sleep 5; done
   gh run watch "$RUN" --exit-status
   ```

4. Tag the commit CI passed:

   ```sh
   git tag -a "vX.Y.Z" -m "plugframe X.Y.Z" "$SHA"
   git push origin "vX.Y.Z"
   ```

The Release workflow checks that the tag matches the workspace version, builds the templates from the packaged crates,
publishes the crates to crates.io and creates the GitHub release from the changelog section. If it fails before anything
is published, the tag is deleted and the fixed commit goes through steps 3 and 4. A published version is never reused: a
fix ships as the next patch.

## License

plugframe is licensed under either the Apache License, Version 2.0, or the MIT license, at your option. Unless you
explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in
the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
