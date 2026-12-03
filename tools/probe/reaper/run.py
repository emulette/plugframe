#!/usr/bin/env python3
"""Make the probe's DAW checks that REAPER can script, in its VST3 and CLAP formats, on macOS and Windows.

Builds the probe's bundles, and runs REAPER with a configuration of its own in a new folder, whose only plug-ins are
those bundles, so that the REAPER the user runs keeps its settings and plug-in caches. REAPER runs checks.lua, which
renders and chooses presets, and quits; this reads the renders and checks:

- automation: the gain stepping between 0 and -12 dB, over a constant input, starts each step at its frame, not at the
  start of the block it is in;
- null: the probe at 0 dB summed with its input inverted is silent at every lookahead;
- presets: REAPER's preset menu lists the VST3 plugin's Quiet and Look ahead, and choosing each, a new instance's first
  choice among them, sets the parameters (REAPER has no CLAP preset discovery);
- reopen: a project saved after choosing a preset (setting the lookahead, for CLAP) and editing the gain opens again
  with the edit;
- touch: playing in Touch while the open editor moves the gain itself, an edit a second, writes points to the gain's
  envelope, as the user's drag of the knob does. The probe's log has each edit's begin and end, and for VST3 how many
  values REAPER sent the gain back meanwhile.

The configuration takes REAPER's licence and audio devices (CoreAudio's on macOS, the audioconfig section on Windows)
from the user's REAPER folder, if there are any, so that REAPER asks nothing as it starts. The folder is kept, its path
printed, with the renders and REAPER's projects.
"""

import argparse
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from array import array
from pathlib import Path

import errors

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
BUNDLES = ["plugframe Probe.vst3", "plugframe Probe.clap"]
if sys.platform == "win32":
    REAPER = Path(os.environ["ProgramFiles"]) / "REAPER (x64)" / "reaper.exe"
    USER_RESOURCES = Path(os.environ["APPDATA"]) / "REAPER"
    # The configuration's keys for the folders REAPER finds VST3 and CLAP plug-ins in.
    PLUGIN_PATHS = ["vstpath64", "clap_path_win64"]
    # REAPER for Windows adds the system's VST3 folders to the path, and 0x4000 to this, unless 0x4000 is set.
    VST_FULL_STATE = 49989
else:
    REAPER = Path("/Applications/REAPER.app/Contents/MacOS/REAPER")
    USER_RESOURCES = Path.home() / "Library" / "Application Support" / "REAPER"
    PLUGIN_PATHS = ["vstpath_arm64", "clap_path_macos-aarch64"]
    VST_FULL_STATE = 33605
RATE = 48000
CHANNELS = 2
INPUT_SECONDS = 1
DC_LEVEL = 0.25
TIMEOUT_SECONDS = 300
# How far, in frames, a gain step may start from its frame: REAPER rounds a point's time to a frame.
STEP_SLACK = 2
# The change in the output that marks a step's start: well above float rounding, far below a step's.
STEP_THRESHOLD = 1e-5
# The loudest a null may be: -120 dBFS.
NULL_PEAK = 1e-6
VALUE_SLACK = 1e-4
# The probe's gain and lookahead, normalized, as each preset sets them; and the gain the reopened project was edited to.
PRESETS = {"Quiet": (12 / 36, 0.0), "Look ahead": (24 / 36, 1.0)}
REOPENED = (0.5, 1.0)


def run(command: list[str], cwd: Path) -> None:
    print("> " + " ".join(command), flush=True)
    subprocess.run(command, cwd=cwd, check=True)


def write_wav(path: Path, frames: list[float]) -> None:
    """Writes `frames` to every channel of a 32-bit float WAV at RATE."""
    samples = array("f", (sample for sample in frames for _ in range(CHANNELS)))
    data = samples.tobytes()
    block = CHANNELS * 4
    header = struct.pack("<4sI4s", b"RIFF", 36 + len(data), b"WAVE")
    header += struct.pack("<4sIHHIIHH", b"fmt ", 16, 3, CHANNELS, RATE, RATE * block, block, 32)
    path.write_bytes(header + struct.pack("<4sI", b"data", len(data)) + data)


def read_wav(path: Path) -> list[list[float]]:
    """The channels of a 32-bit float or 16-, 24- or 32-bit PCM WAV."""
    raw = path.read_bytes()
    at, form, channels, bits, data = 12, None, 0, 0, b""
    while at + 8 <= len(raw):
        chunk, size = struct.unpack_from("<4sI", raw, at)
        body = raw[at + 8 : at + 8 + size]
        if chunk == b"fmt ":
            form, channels, _, _, _, bits = struct.unpack_from("<HHIIHH", body)
            if form == 0xFFFE:
                form = struct.unpack_from("<H", body, 24)[0]
        elif chunk == b"data":
            data = body
        at += 8 + size + (size & 1)
    if form == 3 and bits == 32:
        samples = array("f", data[: len(data) // 4 * 4]).tolist()
    elif form == 1 and bits in (16, 24, 32):
        width = bits // 8
        scale = float(1 << (bits - 1))
        samples = [
            int.from_bytes(data[index : index + width], "little", signed=True) / scale
            for index in range(0, len(data) - width + 1, width)
        ]
    else:
        sys.exit(errors.NOT_FLOAT_WAV.format(path=path))
    return [samples[channel::channels] for channel in range(channels)]


def inputs(work: Path) -> None:
    """A constant input, for the gain's steps, and a noise, for the null."""
    frames = RATE * INPUT_SECONDS
    write_wav(work / "dc.wav", [DC_LEVEL] * frames)
    state, noise = 1, []
    for _ in range(frames):
        state = (state * 1103515245 + 12345) % (1 << 31)
        noise.append(state / (1 << 30) - 1.0)
    write_wav(work / "noise.wav", [sample * 0.5 for sample in noise])


def user_devices() -> tuple[list[str], list[str]]:
    """The user's audio devices: the lines for the configuration's REAPER section (CoreAudio's, on macOS), and the
    sections after it (the audioconfig section, on Windows)."""
    user_ini = USER_RESOURCES / "reaper.ini"
    if not user_ini.exists():
        return [], []
    lines = user_ini.read_text(encoding="utf-8", errors="replace").splitlines()
    if sys.platform != "win32":
        return [line for line in lines if line.startswith("coreaudio")], []
    section: list[str] = []
    for line in lines:
        if line.startswith("["):
            if section:
                break
            if line.lower() == "[audioconfig]":
                section.append(line)
        elif section:
            section.append(line)
    return [], section


def configure(work: Path) -> Path:
    """REAPER's configuration in `work`, whose plug-ins are the probe's bundles in `work/plugins`."""
    plugins = work / "plugins"
    plugins.mkdir()
    for bundle in BUNDLES:
        source = ROOT / "target" / "bundles" / bundle
        # A Windows CLAP is a file, not a bundle.
        if source.is_dir():
            shutil.copytree(source, plugins / bundle, symlinks=True)
        else:
            shutil.copy(source, plugins / bundle)
    licence = USER_RESOURCES / "reaper-reginfo2.ini"
    if licence.exists():
        shutil.copy(licence, work / licence.name)
    devices, device_sections = user_devices()
    lines = [
        "[REAPER]",
        *(f"{key}={plugins}" for key in PLUGIN_PATHS),
        # Without these, REAPER takes the configuration for a first run's, and adds the system's plug-in folders.
        f"vstfullstate={VST_FULL_STATE}",
        "renderclosewhendone=4",
        "splashimage=",
        *devices,
        # No update checks, which ask as REAPER starts.
        "[SWS]",
        "BR - StartupVersionCheck=0 0 0",
        "[verchk]",
        "lastt=4102444800",
        *device_sections,
    ]
    ini = work / "reaper.ini"
    ini.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return ini


def onset(samples: list[float], frame: int) -> int | None:
    """Where the output starts to change near `frame`, from where it was a little before it."""
    start = max(frame - 64, 0)
    base = samples[start]
    for index in range(start, min(frame + 1000, len(samples))):
        if abs(samples[index] - base) > STEP_THRESHOLD:
            return index
    return None


def check_automation(work: Path, fields: list[str]) -> tuple[bool, str]:
    wav, frames = fields[0], [int(frame) for frame in fields[1].split(",")]
    left = read_wav(work / wav)[0]
    misses = []
    for frame in frames:
        found = onset(left, frame)
        if found is None or abs(found - frame) > STEP_SLACK:
            misses.append(f"{frame}->{found}")
    if misses:
        return False, f"{len(misses)} of {len(frames)} steps off their frame: " + ", ".join(misses[:6])
    return True, f"{len(frames)} steps each within {STEP_SLACK} frames of its frame"


def check_null(work: Path, fields: list[str]) -> tuple[bool, str]:
    wav, choice = fields
    peak = max(abs(sample) for channel in read_wav(work / wav) for sample in channel)
    db = 20 * math.log10(peak) if peak > 0 else -math.inf
    return peak <= NULL_PEAK, f"lookahead {choice}: peak {db:.1f} dBFS"


def check_presets(rows: list[list[str]]) -> tuple[bool, str]:
    chosen = {row[1]: (float(row[2]), float(row[3])) for row in rows}
    wrong = []
    for name, expected in PRESETS.items():
        got = chosen.get(name)
        if got is None or any(abs(a - b) > VALUE_SLACK for a, b in zip(got, expected)):
            wrong.append(f"{name}: {got}, not {expected}")
    listed = ", ".join(row[1] for row in rows) or "no presets"
    if wrong:
        return False, f"listed {listed}; " + "; ".join(wrong)
    return True, f"listed {listed}, each setting its values"


def check_reopen(fields: list[str]) -> tuple[bool, str]:
    got = (float(fields[0]), float(fields[1]))
    ok = all(abs(a - b) <= VALUE_SLACK for a, b in zip(got, REOPENED))
    return ok, f"gain and lookahead {got}, edited to {REOPENED}"


def check_touch(fields: list[str]) -> tuple[bool, str]:
    before, after = int(fields[0]), int(fields[1])
    return after > before, f"the gain's envelope had {before} points, and {after} after the editor's edits"


def report(work: Path) -> bool:
    results = work / "results.txt"
    if not results.exists():
        sys.exit(errors.RESULTS_MISSING)
    rows = [line.split("\t") for line in results.read_text(encoding="utf-8").splitlines()]
    if ["done"] not in rows:
        sys.exit(errors.RESULTS_MISSING)
    checks: list[tuple[str, str, bool, str]] = []
    presets: dict[str, list[list[str]]] = {}
    for row in rows:
        kind, fields = row[0], row[1:]
        if kind == "automation":
            checks.append(("automation", fields[0], *check_automation(work, fields[1:])))
        elif kind == "null":
            checks.append(("null", fields[0], *check_null(work, fields[1:])))
        elif kind == "preset_count":
            presets.setdefault(fields[0], [])
        elif kind == "preset":
            presets.setdefault(fields[0], []).append(fields[1:])
        elif kind == "reopen":
            checks.append(("reopen", fields[0], *check_reopen(fields[1:])))
        elif kind == "touch":
            checks.append(("touch", fields[0], *check_touch(fields[1:])))
        elif kind == "error":
            checks.append(("error", fields[0], False, fields[1]))
    for format_name, chosen in presets.items():
        checks.append(("presets", format_name, *check_presets(chosen)))
    for name, format_name, ok, detail in checks:
        print(f"{'pass' if ok else 'FAIL'}  {format_name:<4}  {name:<10}  {detail}")
    return all(ok for _, _, ok, _ in checks)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--reaper", type=Path, default=REAPER, help="REAPER's executable")
    parser.add_argument("--no-build", action="store_true", help="check the bundles already in target/bundles")
    arguments = parser.parse_args()
    if sys.platform not in ("darwin", "win32"):
        sys.exit(errors.UNSUPPORTED_PLATFORM)
    if not arguments.reaper.exists():
        sys.exit(errors.REAPER_MISSING.format(path=arguments.reaper))
    if not arguments.no_build:
        bundle = ["bundle", "--package", "plugframe-probe"]
        run(["cargo", "run", "--locked", "--package", "cargo-plugframe", "--", *bundle], ROOT)
    work = Path(tempfile.mkdtemp(prefix="plugframe-reaper-"))
    print(f"REAPER's folder: {work}", flush=True)
    inputs(work)
    ini = configure(work)
    command = [str(arguments.reaper), "-newinst", "-nosplash", "-cfgfile", str(ini), str(HERE / "checks.lua")]
    try:
        subprocess.run(command, env={**os.environ, "PF_WORK": str(work)}, timeout=TIMEOUT_SECONDS, check=False)
    except subprocess.TimeoutExpired:
        sys.exit(errors.REAPER_TIMED_OUT.format(seconds=TIMEOUT_SECONDS))
    sys.exit(0 if report(work) else 1)


if __name__ == "__main__":
    main()
