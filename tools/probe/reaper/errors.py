"""The messages run.py fails with."""

UNSUPPORTED_PLATFORM = (
    "the REAPER checks run on macOS and Windows: REAPER's settings for plug-in paths and audio differ on other systems"
)
REAPER_MISSING = "REAPER is not at {path}: pass --reaper with the path of its executable"
REAPER_TIMED_OUT = "REAPER did not finish the checks within {seconds} s: a dialog may be waiting in its window"
RESULTS_MISSING = "REAPER quit without the checks' results"
NOT_FLOAT_WAV = "{path} is not a 32-bit float or PCM WAV"
