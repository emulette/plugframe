#!/usr/bin/env python3
"""Build a plugin from the packaged crates alone, as a project outside the workspace would after a release.

Packages the six published crates, unpacks them, installs `cargo plugframe` from its package, makes an effect from the
template that depends on the packages by version (each version patched to its unpacked package), bundles it, on macOS
as an Audio Unit too, and runs `plughost check` on each bundle. Run from a checkout, after the verify script installed
plughost's command in `target/plughost`.
"""

import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# Outside the repository, so that cargo sees no workspace around the packages or the effect.
WORK = Path(tempfile.gettempdir()) / "plugframe-package-consumer"
CRATES = ["plugframe", "plugframe-vst3", "plugframe-clap", "plugframe-glue", "plugframe-ui", "cargo-plugframe"]
MACOS = sys.platform == "darwin"
EXE = ".exe" if os.name == "nt" else ""


def run(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    print("> " + " ".join(command), flush=True)
    subprocess.run(command, cwd=cwd, env=env, check=True)


def version() -> str:
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    line = next(line for line in manifest.splitlines() if line.startswith("version = "))
    return line.split('"')[1]


def consumer_manifest(template: str, version: str, unpacked: Path) -> str:
    """The template's manifest as a project of its own writes it: release versions, no workspace."""
    lines = []
    for line in template.splitlines():
        if line.startswith(("edition.workspace", "rust-version.workspace", "license.workspace")):
            key = line.split(".")[0]
            value = {"edition": "2024", "rust-version": "1.99", "license": "MIT OR Apache-2.0"}[key]
            lines.append(f'{key} = "{value}"')
        elif line.startswith("plugframe") and ".workspace = true" in line:
            name = line.split(".")[0]
            lines.append(f'{name} = "={version}"')
        elif line.startswith(("[lints]", "workspace = true")):
            continue
        else:
            lines.append(line)
    lines.append("")
    lines.append("[workspace]")
    lines.append("")
    lines.append("[patch.crates-io]")
    for name in CRATES:
        if name != "cargo-plugframe":
            path = (unpacked / f"{name}-{version}").as_posix()
            lines.append(f'{name} = {{ path = "{path}" }}')
    return "\n".join(lines) + "\n"


def main() -> None:
    plughost = ROOT / "target" / "plughost" / "bin" / f"plughost{EXE}"
    if not plughost.exists():
        sys.exit(f"plughost's command is not installed in {plughost.parent}: run the verify script first")
    release = version()
    shutil.rmtree(WORK, ignore_errors=True)
    unpacked = WORK / "crates"
    unpacked.mkdir(parents=True)
    packages = [argument for name in CRATES for argument in ("-p", name)]
    run(["cargo", "package", "--locked", "--no-verify", "--allow-dirty", *packages], ROOT)
    for name in CRATES:
        with tarfile.open(ROOT / "target" / "package" / f"{name}-{release}.crate") as archive:
            archive.extractall(unpacked, filter="data")
    tools = WORK / "tools"
    run(["cargo", "install", "--locked", "--path", str(unpacked / f"cargo-plugframe-{release}"), "--root", str(tools)], ROOT)

    effect = WORK / "effect"
    shutil.copytree(ROOT / "template" / "src", effect / "src")
    manifest = consumer_manifest((ROOT / "template" / "Cargo.toml").read_text(encoding="utf-8"), release, unpacked)
    (effect / "Cargo.toml").write_text(manifest, encoding="utf-8")
    # The repository's pinned toolchain, which the effect outside it would not find on its own.
    toolchain = next(
        line.split('"')[1]
        for line in (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8").splitlines()
        if line.startswith("channel")
    )
    env = dict(os.environ, PATH=str(tools / "bin") + os.pathsep + os.environ["PATH"], RUSTUP_TOOLCHAIN=toolchain)
    env.pop("CARGO_TARGET_DIR", None)
    run(["cargo", "plugframe", "bundle"], effect, env)
    bundles = effect / "target" / "bundles"
    run([str(plughost), "check", str(bundles / "My Effect.vst3")], effect)
    run([str(plughost), "check", str(bundles / "My Effect.clap")], effect)
    if MACOS:
        run(["cargo", "plugframe", "au"], effect, env)
        run([str(plughost), "check", str(bundles / "My Effect.component")], effect)
    print("The packaged crates build a plugin that passes plughost check.")


if __name__ == "__main__":
    main()
