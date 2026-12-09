#!/usr/bin/env python3
"""Build a plugin from plugframe's crates alone, as a project outside the workspace would.

By default, from the packaged crates, before a release: packages the six published crates, unpacks them, installs
`cargo plugframe` from its package, makes an effect from the template that depends on the packages by version (each
version patched to its unpacked package), bundles it, on macOS as an Audio Unit too, and runs `plughost check` on each
bundle. On macOS it then builds the Audio Unit with the first release of cargo-plugframe of the workspace's minor
version, which says no version of its own to the glue, and sees the glue's build stop and name the cargo-plugframe to
install. Run from a checkout, after the verify script installed plughost's command in `target/plughost`.

With `--published`, from crates.io, after a release: makes the effect from the template on the current releases of the
workspace's minor version, installs `cargo plugframe` and plughost's command from crates.io, and runs the template's
own CI steps on it: the bundles in release, the format validators, `plughost check`, and on macOS the Audio Unit.
"""

import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# Outside the repository, so that cargo sees no workspace around the packages or the effect.
WORK = Path(tempfile.gettempdir()) / "plugframe-package-consumer"
CRATES = ["plugframe", "plugframe-vst3", "plugframe-clap", "plugframe-glue", "plugframe-ui", "cargo-plugframe"]
MACOS = sys.platform == "darwin"
EXE = ".exe" if os.name == "nt" else ""
# The plughost the template's CI installs.
PLUGHOST_VERSION = "0.3.1"
# A cargo-plugframe too old to say its version to the glue's build. It stays as it is when a release moves the
# workspace's version.
OLD_CARGO_PLUGFRAME = "0.2.0"
# What the glue's build says when the cargo-plugframe that runs it is too old.
OLD_CARGO_PLUGFRAME_REFUSED = "install a newer one with `cargo install cargo-plugframe"


def run(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    print("> " + " ".join(command), flush=True)
    subprocess.run(command, cwd=cwd, env=env, check=True)


def workspace_package() -> dict[str, str]:
    """The workspace manifest's `[workspace.package]`, which the crates and the template inherit."""
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["workspace"]["package"]


def version() -> str:
    return workspace_package()["version"]


def consumer_manifest(template: str, requirement: str, unpacked: Path | None) -> str:
    """The template's manifest as a project of its own writes it: plugframe's crates at `requirement`, no workspace,
    and each crate patched to its package in `unpacked`, if given."""
    lines = []
    for line in template.splitlines():
        if line.startswith(("edition.workspace", "rust-version.workspace", "license.workspace")):
            key = line.split(".")[0]
            lines.append(f'{key} = "{workspace_package()[key]}"')
        elif line.startswith("plugframe") and ".workspace = true" in line:
            name = line.split(".")[0]
            lines.append(f'{name} = "{requirement}"')
        elif line.startswith(("[lints]", "workspace = true")):
            continue
        else:
            lines.append(line)
    lines.append("")
    lines.append("[workspace]")
    if unpacked is not None:
        lines.append("")
        lines.append("[patch.crates-io]")
        for name in CRATES:
            if name != "cargo-plugframe":
                path = (unpacked / f"{name}-{version()}").as_posix()
                lines.append(f'{name} = {{ path = "{path}" }}')
    return "\n".join(lines) + "\n"


def make_effect(requirement: str, unpacked: Path | None) -> Path:
    """The template as a project of its own in the work folder, its crates at `requirement`."""
    effect = WORK / "effect"
    shutil.copytree(ROOT / "template" / "src", effect / "src")
    manifest = consumer_manifest((ROOT / "template" / "Cargo.toml").read_text(encoding="utf-8"), requirement, unpacked)
    (effect / "Cargo.toml").write_text(manifest, encoding="utf-8")
    return effect


def tools_env(tools: Path) -> dict[str, str]:
    """The environment that finds the tools installed in `tools`."""
    env = dict(os.environ, PATH=str(tools / "bin") + os.pathsep + os.environ["PATH"])
    env.pop("CARGO_TARGET_DIR", None)
    return env


def packaged() -> None:
    plughost = ROOT / "target" / "plughost" / "bin" / f"plughost{EXE}"
    if not plughost.exists():
        sys.exit(f"plughost's command is not installed in {plughost.parent}: run the verify script first")
    release = version()
    unpacked = WORK / "crates"
    unpacked.mkdir(parents=True)
    packages = [argument for name in CRATES for argument in ("-p", name)]
    run(["cargo", "package", "--locked", "--no-verify", "--allow-dirty", *packages], ROOT)
    for name in CRATES:
        with tarfile.open(ROOT / "target" / "package" / f"{name}-{release}.crate") as archive:
            archive.extractall(unpacked, filter="data")
    tools = WORK / "tools"
    run(["cargo", "install", "--locked", "--path", str(unpacked / f"cargo-plugframe-{release}"), "--root", str(tools)], ROOT)
    effect = make_effect(f"={release}", unpacked)
    # The repository's pinned toolchain, which the effect outside it would not find on its own.
    toolchain = next(
        line.split('"')[1]
        for line in (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8").splitlines()
        if line.startswith("channel")
    )
    env = dict(tools_env(tools), RUSTUP_TOOLCHAIN=toolchain)
    run(["cargo", "plugframe", "bundle"], effect, env)
    bundles = effect / "target" / "bundles"
    run([str(plughost), "check", str(bundles / "My Effect.vst3")], effect)
    run([str(plughost), "check", str(bundles / "My Effect.clap")], effect)
    if MACOS:
        run(["cargo", "plugframe", "au"], effect, env)
        run([str(plughost), "check", str(bundles / "My Effect.component")], effect)
        old_cargo_plugframe_refused(effect, env)
    print("The packaged crates build a plugin that passes plughost check.")


def old_cargo_plugframe_refused(effect: Path, env: dict[str, str]) -> None:
    """Builds `effect`'s Audio Unit with a cargo-plugframe too old for its glue, and fails unless the glue's build stops
    and says what to install."""
    old = WORK / "old-tools"
    run(["cargo", "install", "--locked", "cargo-plugframe", "--version", f"={OLD_CARGO_PLUGFRAME}", "--root", str(old)],
        WORK, dict(tools_env(old), RUSTUP_TOOLCHAIN=env["RUSTUP_TOOLCHAIN"]))
    command = ["cargo", "plugframe", "au"]
    print("> " + " ".join(command) + f" (cargo-plugframe {OLD_CARGO_PLUGFRAME})", flush=True)
    env = dict(env, PATH=str(old / "bin") + os.pathsep + env["PATH"])
    built = subprocess.run(command, cwd=effect, env=env, capture_output=True, text=True)
    output = built.stdout + built.stderr
    # CMake wraps its messages' lines.
    if built.returncode == 0 or OLD_CARGO_PLUGFRAME_REFUSED not in " ".join(output.split()):
        print(output)
        sys.exit(f"cargo-plugframe {OLD_CARGO_PLUGFRAME} built the glue, or its build stopped without naming the "
                 "cargo-plugframe to install")
    print(f"cargo-plugframe {OLD_CARGO_PLUGFRAME} is refused, as the glue's build says.")


def published() -> None:
    minor = ".".join(version().split(".")[:2])
    tools = WORK / "tools"
    # The default toolchain outside the repository, the latest stable one in the template's CI.
    env = tools_env(tools)
    # Unlocked, as the template's CI installs it, so that a new release of one of its dependencies breaks this too.
    run(["cargo", "install", "cargo-plugframe", "--version", f"~{minor}", "--root", str(tools)], WORK, env)
    run(["cargo", "install", "--locked", "plughost-cli", "--version", PLUGHOST_VERSION, "--root", str(tools)], WORK, env)
    plughost = str(tools / "bin" / f"plughost{EXE}")
    effect = make_effect(minor, None)
    run(["cargo", "plugframe", "bundle", "--release"], effect, env)
    run(["cargo", "plugframe", "validate"], effect, env)
    bundles = effect / "target" / "bundles"
    run([plughost, "check", str(bundles / "My Effect.vst3")], effect, env)
    run([plughost, "check", str(bundles / "My Effect.clap")], effect, env)
    if MACOS:
        run(["cargo", "plugframe", "au", "--release"], effect, env)
        run([plughost, "check", str(bundles / "My Effect.component")], effect, env)
    print(f"The template on crates.io's plugframe {minor} passes its CI's checks.")


def writable_removed(function, path: str, _error) -> None:
    """Removes `path` again, made writable: Windows refuses to remove a read-only file, as git writes its packs."""
    os.chmod(path, stat.S_IWRITE)
    function(path)


def remove_work() -> None:
    """Removes the work folder of an earlier run, read-only files and all."""
    if not WORK.exists():
        return
    if sys.version_info >= (3, 12):
        shutil.rmtree(WORK, onexc=writable_removed)
    else:
        shutil.rmtree(WORK, onerror=writable_removed)


def main() -> None:
    remove_work()
    WORK.mkdir(parents=True)
    if sys.argv[1:] == ["--published"]:
        published()
    else:
        packaged()


if __name__ == "__main__":
    main()
