# Contributing to plugframe

Thank you for helping. This guide covers how to report problems, how to make and check a change, and what a pull request
needs. Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). Coding agents also follow
[AGENTS.md](AGENTS.md); where this guide is more specific, it wins.

## Issues

- **Bugs.** Use the bug report form. Give the plugframe version, the OS and architecture, the plugin format, and the
  host and its version. Say whether the probe (`tools/probe`) or an example shows the problem too, and attach the
  plugin's log (`~/Library/Logs/<NAME>` on macOS, `%LOCALAPPDATA%\<NAME>\Logs` on Windows).
- **Features.** Describe the problem before the API. For a new public API or a change in behavior, open an issue and
  agree on the design before writing the code.
- **Vulnerabilities.** Do not open a public issue. Report them as [SECURITY.md](SECURITY.md) describes.

## Setting up

- The toolchain in `rust-toolchain.toml`, with rustfmt and Clippy. The minimum supported Rust version is the workspace's
  `rust-version`.
- macOS on Apple Silicon: Xcode and CMake.
- Windows x64: the MSVC Rust toolchain, Visual Studio's C++ tools, CMake and PowerShell 7.
- `cargo-deny` 0.20.2 and Python 3.11 or later.
- For the AAX builds, the AAX SDK from Avid, named by `AAX_SDK_DIR`. Without it the verify scripts leave the AAX builds
  out.

The validators are built from their sources, and pluginval downloaded and checked against a fixed SHA-256, the first
time each is needed.

## Checking a change

The verify scripts run what CI's verify job runs: they install plughost's command, build the probe's, the examples' and
the template's bundles, run the format validators on the probe's and `plughost check` on all of them, the probe's with
the states its 0.1.0 saved, then every test, rustfmt, Clippy, rustdoc and cargo-deny, stopping at the first failure and
at a warning of `plughost check`. With `--examples` (`-Examples` on Windows) they run the format validators on the
examples' and the template's bundles instead, as the Maintenance workflow does before a release.

```sh
scripts/verify-macos.sh                              # macOS
pwsh -NoProfile -File scripts/verify-windows.ps1     # Windows
```

The bundle tests load the bundles with plughost to test what a host sees and hears, so build the bundles before running
them on their own. While you work, run the narrowest test first, for example `cargo test -p plugframe --test <name>`.

Also run, when your change touches them:

- **Packaged crates**, when you change a manifest or what a package includes:
  `python3 release-tests/package-consumer/run.py` (`python` on Windows), after the verify script. It builds a plugin
  from the packaged crates alone.
- **Fuzzing**, when you change the state or settings parsers: see `fuzz/README.md`. Keep the minimized input of a fixed
  failure among the seeds.
- **Hosts.** The scripts cannot run a DAW. For a change in what hosts see, check the probe in the hosts it concerns, as
  `tools/probe/README.md` describes, and say which in the pull request.

A failure you can reproduce on `main` without your change is not yours: say so in the pull request instead of working
around it.

## Making a change

- **Scope.** One logical change per pull request. Report unrelated problems you find instead of fixing them in the same
  change.
- **Tests.** A behavior change comes with tests, and a bug fix with a test that fails without it. Test through the
  public API in the style of the neighboring tests; a plugin's tests use `testing::TestHost`.
- **Public API.** plugframe follows [Semantic Versioning](https://semver.org/); while it is 0.x, a breaking change
  raises the minor version. Changed defaults, errors and output count as API.
- **Compatibility of saved data.** Sessions and presets saved with an older version must keep restoring: a parameter's
  `id` and the state format are part of the contract.
- **The audio thread.** Code that runs in `Processor::process`, `reset` or `gain_reduction` does not allocate, free,
  lock, block, log or do I/O. `audit` counts allocations on the audio thread in tests.
- **Documentation.** Public items have rustdoc that states the contract. Update the README, `llms.txt`, crate READMEs,
  the template and the examples that describe what you changed.
- **Changelog.** A user-visible change gets one line under `## [Unreleased]` in `CHANGELOG.md`, in the right Keep a
  Changelog section, written for users. Internal changes get none.
- **Dependencies.** Discuss a new dependency in an issue first. It must have a license that `deny.toml` allows, support
  the minimum supported Rust version, and change only the lockfile entries it needs.
- **`unsafe`.** Every `unsafe` block has a `// SAFETY:` comment, which Clippy enforces, and every `unsafe fn` a `#
  Safety` section. Safe functions stay sound for any input.

## Commit messages

Follow the history:

- A summary line in the imperative mood, capitalized, with no trailing period and no type prefix, at most 72 characters,
  for example `Fold the UI's overlapping tests and read VST3 UTF-16 strings in one place`.
- A blank line, then a body wrapped at 72 characters that explains what changed and why, when the summary is not enough.
  A `Checked:` paragraph can say how the change was verified.
- Trailers last, such as `Co-Authored-By:`.

## AI-assisted contributions

AI tools are welcome. The person who submits the contribution is its author and is responsible for it:

- Read and understand every line you submit, run the checks above yourself, and be ready to explain and change the code
  in review.
- Disclose the assistance: add a `Co-Authored-By:` trailer naming the tool or model to commits it helped write, and say
  in the pull request what it did.
- Verify before you post. Do not submit issues, vulnerability reports or review comments that you have not reproduced or
  checked yourself.
- Submit only what you have the right to license under the project's terms, and check that generated code does not
  reproduce code under an incompatible license.
- Agents work within the boundaries in [AGENTS.md](AGENTS.md): they do not commit, push, open issues or pull requests,
  or post comments without the person's review.

## Pull requests

- Branch from `main` and fill in the pull request template. Link the issue the change fixes.
- Keep the description short and factual. Flag breaking changes, and say which platforms and hosts you verified on.
- CI must pass. Update the branch when it conflicts with `main`.

## Releases

The maintainer cuts releases. The workspace version and every place that names it move together, the `Unreleased`
changelog section becomes a dated `## [X.Y.Z] - YYYY-MM-DD` heading, and CI and the Maintenance workflow pass on the
commit to be tagged. Pushing the tag `vX.Y.Z` runs the Release workflow, which requires those two runs to have passed
on the tagged commit, publishes the crates to crates.io, creates the GitHub release from the changelog section and
checks the template on the published crates.

## License

plugframe is licensed under either the Apache License, Version 2.0, or the MIT license, at your option. Unless you
explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in
the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
