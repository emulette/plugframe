"""Build plugins from plugframe's packaged crates alone, as a project outside the workspace would, before a release.

Packages the six published crates, unpacks them, installs `cargo plugframe` from its package and plughost's command in
`target/plughost`, makes an effect from the effect template and an instrument from the instrument template that depend
on the packages by version (each version patched to its unpacked package), bundles each, on macOS as an Audio Unit too,
and runs `plughost check` on each bundle. Run from a checkout.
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


def templates() -> list[tuple[str, str]]:
    """The templates, as `scripts/packages.txt` lists them: each its folder, the package's name after `plugframe-`, and
    its bundles' name."""
    listed = []
    for line in (ROOT / "scripts" / "packages.txt").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        package, name, words = line.split(":", 2)
        if "template" in words.split():
            listed.append((package.removeprefix("plugframe-"), name))
    return listed


def run(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    print("> " + " ".join(command), flush=True)
    subprocess.run(command, cwd=cwd, env=env, check=True)


def workspace_package() -> dict[str, str]:
    """The workspace manifest's `[workspace.package]`, which the crates and the template inherit."""
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["workspace"]["package"]


def version() -> str:
    return workspace_package()["version"]


def plughost_version() -> str:
    """The version of the plughost library the lockfile pins, whose command the verify scripts install too."""
    with (ROOT / "Cargo.lock").open("rb") as lock:
        packages = tomllib.load(lock)["package"]
    return next(package["version"] for package in packages if package["name"] == "plughost")


def consumer_manifest(template: str, requirement: str, unpacked: Path) -> str:
    """The template's manifest as a project of its own writes it: plugframe's crates at `requirement`, no workspace,
    and each crate patched to its package in `unpacked`."""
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
    lines.append("")
    lines.append("[patch.crates-io]")
    for name in CRATES:
        if name != "cargo-plugframe":
            path = (unpacked / f"{name}-{version()}").as_posix()
            lines.append(f'{name} = {{ path = "{path}" }}')
    return "\n".join(lines) + "\n"


def make_project(template: str, requirement: str, unpacked: Path) -> Path:
    """The template in the folder `template` as a project of its own in the work folder, its crates at
    `requirement`."""
    project = WORK / template
    shutil.copytree(ROOT / template / "src", project / "src")
    # The effect template's, which the instrument template's guide has copied too.
    shutil.copytree(ROOT / "template" / ".cargo", project / ".cargo")
    manifest = consumer_manifest((ROOT / template / "Cargo.toml").read_text(encoding="utf-8"), requirement, unpacked)
    (project / "Cargo.toml").write_text(manifest, encoding="utf-8")
    return project


def target_env(folder: Path) -> dict[str, str]:
    """The environment that has cargo build into `folder`'s `target`, whatever target folder is configured."""
    return dict(os.environ, CARGO_TARGET_DIR=str(folder / "target"))


def packaged() -> None:
    # Where the verify scripts install it, which cargo leaves as it is when that version is there already.
    plughost_root = ROOT / "target" / "plughost"
    run(["cargo", "install", "--locked", "--quiet", "plughost-cli", "--version", plughost_version(), "--root",
         str(plughost_root)], ROOT)
    plughost = plughost_root / "bin" / f"plughost{EXE}"
    release = version()
    unpacked = WORK / "crates"
    unpacked.mkdir(parents=True)
    packages = [argument for name in CRATES for argument in ("-p", name)]
    run(["cargo", "package", "--locked", "--no-verify", "--allow-dirty", *packages], ROOT, target_env(ROOT))
    for name in CRATES:
        with tarfile.open(ROOT / "target" / "package" / f"{name}-{release}.crate") as archive:
            archive.extractall(unpacked, filter="data")
    tools = WORK / "tools"
    run(["cargo", "install", "--locked", "--path", str(unpacked / f"cargo-plugframe-{release}"), "--root", str(tools)], ROOT)
    # The repository's pinned toolchain, which the projects outside it would not find on their own.
    toolchain = next(
        line.split('"')[1]
        for line in (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8").splitlines()
        if line.startswith("channel")
    )
    path = str(tools / "bin") + os.pathsep + os.environ["PATH"]
    for template, name in templates():
        project = make_project(template, f"={release}", unpacked)
        env = dict(target_env(project), PATH=path, RUSTUP_TOOLCHAIN=toolchain)
        run(["cargo", "plugframe", "bundle"], project, env)
        bundles = project / "target" / "bundles"
        run([str(plughost), "check", str(bundles / f"{name}.vst3")], project)
        run([str(plughost), "check", str(bundles / f"{name}.clap")], project)
        if MACOS:
            run(["cargo", "plugframe", "au"], project, env)
            run([str(plughost), "check", str(bundles / f"{name}.component")], project)
    print("The packaged crates build an effect and an instrument that pass plughost check.")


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
    packaged()


if __name__ == "__main__":
    main()
