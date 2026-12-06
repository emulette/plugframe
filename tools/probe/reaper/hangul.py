"""Typing 한글 with Windows' Korean input method into the Name field of the probe's editor, open in REAPER's floating
window, as a user types it: a click in the field, the Korean layout in Hangul mode, and the keys ㅎ ㅏ ㄴ ㄱ ㅡ ㄹ, then
a space, which commits the last syllable and follows it, so that the field changes after the commit as it does not
while composing. The probe logs the field's text as it changes; the last it logs is what the field kept. The input
language goes back to what it was.
"""

import ctypes
import os
import time
from ctypes import wintypes
from pathlib import Path

HANGUL = "한글 "
# The keys that type 한글 on the Korean two-set layout, then a space.
HANGUL_KEYS = [ord(key) for key in "GKSRMF "]
# The Korean layout, its language, and the input method's Hangul mode.
KOREAN_LAYOUT = "00000412"
KOREAN = 0x0412
IME_CMODE_HANGUL = 1
# Where to click in the Name field, in points from the editor's top left at 100%: the field starts its first row.
NAME_FIELD = (140, 17)
LOG = Path(os.environ["LOCALAPPDATA"]) / "plugframe Probe" / "Logs" / "plugframe Probe.log"
NAME_LINE = "The name field holds "
# How long to let REAPER take a click, a key, or the input method's switch.
STEP_SECONDS = 0.15
SETTLE_SECONDS = 0.5
# How long REAPER may take to answer a message to its input method window before it counts as hung.
ANSWER_MILLISECONDS = 2000

WM_INPUTLANGCHANGEREQUEST = 0x0050
WM_IME_CONTROL = 0x0283
IMC_SETCONVERSIONMODE = 0x0002
IMC_SETOPENSTATUS = 0x0006
SMTO_ABORTIFHUNG = 0x0002
INPUT_MOUSE = 0
INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002
MOUSEEVENTF_LEFTDOWN = 0x0002
MOUSEEVENTF_LEFTUP = 0x0004
# The process is aware of each monitor's DPI, so that window positions and the cursor's are in pixels.
DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wintypes.WORD),
        ("wScan", wintypes.WORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wintypes.LONG),
        ("dy", wintypes.LONG),
        ("mouseData", wintypes.DWORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class INPUTUNION(ctypes.Union):
    _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]


class INPUT(ctypes.Structure):
    _fields_ = [("type", wintypes.DWORD), ("u", INPUTUNION)]


user32 = ctypes.WinDLL("user32", use_last_error=True)
imm32 = ctypes.WinDLL("imm32")
user32.SendMessageTimeoutW.argtypes = [
    wintypes.HWND,
    wintypes.UINT,
    wintypes.WPARAM,
    wintypes.LPARAM,
    wintypes.UINT,
    wintypes.UINT,
    ctypes.POINTER(ctypes.c_size_t),
]
user32.SendMessageTimeoutW.restype = wintypes.LPARAM
user32.GetForegroundWindow.restype = wintypes.HWND
user32.GetKeyboardLayout.restype = wintypes.HKL
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.LoadKeyboardLayoutW.restype = wintypes.HKL
user32.GetDpiForWindow.argtypes = [wintypes.HWND]
user32.SetThreadDpiAwarenessContext.argtypes = [ctypes.c_void_p]
user32.SetThreadDpiAwarenessContext.restype = ctypes.c_void_p
imm32.ImmGetDefaultIMEWnd.argtypes = [wintypes.HWND]
imm32.ImmGetDefaultIMEWnd.restype = wintypes.HWND
ENUM = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)


def send(*inputs: INPUT) -> None:
    array = (INPUT * len(inputs))(*inputs)
    user32.SendInput(len(inputs), array, ctypes.sizeof(INPUT))
    time.sleep(STEP_SECONDS)


def key(code: int, up: bool) -> INPUT:
    event = INPUT(type=INPUT_KEYBOARD)
    event.u.ki = KEYBDINPUT(code, user32.MapVirtualKeyW(code, 0), KEYEVENTF_KEYUP if up else 0, 0, 0)
    return event


def button(flags: int) -> INPUT:
    event = INPUT(type=INPUT_MOUSE)
    event.u.mi = MOUSEINPUT(0, 0, 0, flags, 0, 0)
    return event


def control(method: int, command: int, value: int) -> bool:
    """Sends the input method window `method` a command, and whether REAPER answered it in time."""
    answer = ctypes.c_size_t()
    sent = user32.SendMessageTimeoutW(
        method, WM_IME_CONTROL, command, value, SMTO_ABORTIFHUNG, ANSWER_MILLISECONDS, ctypes.byref(answer)
    )
    return sent != 0


def korean_installed() -> bool:
    count = user32.GetKeyboardLayoutList(0, None)
    layouts = (wintypes.HKL * count)()
    user32.GetKeyboardLayoutList(count, layouts)
    return any((layout or 0) & 0xFFFF == KOREAN for layout in layouts)


def windows_of(pid: int) -> list[int]:
    """The visible top-level windows of the process `pid`."""
    found = []

    def each(hwnd: int, _: int) -> bool:
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumWindows(ENUM(each), 0)
    return found


def title(hwnd: int) -> str:
    text = ctypes.create_unicode_buffer(512)
    user32.GetWindowTextW(hwnd, text, len(text))
    return text.value


def editor_in(window: int) -> int | None:
    """The editor's view in REAPER's window `window`: the window baseview made, of a class `Baseview-…`."""
    found = []

    def each(hwnd: int, _: int) -> bool:
        name = ctypes.create_unicode_buffer(256)
        user32.GetClassNameW(hwnd, name, len(name))
        if name.value.startswith("Baseview-"):
            found.append(hwnd)
            return False
        return True

    user32.EnumChildWindows(window, ENUM(each), 0)
    return found[0] if found else None


def last_name(since: int) -> str | None:
    """The Name field's text, as the probe last logged it after the log's first `since` bytes."""
    if not LOG.exists():
        return None
    with LOG.open("rb") as log:
        log.seek(since)
        lines = log.read().decode("utf-8", errors="replace").splitlines()
    names = [line.split(NAME_LINE, 1)[1] for line in lines if NAME_LINE in line]
    return names[-1] if names else None


def type_hangul(pid: int, fx: str) -> tuple[bool | None, str]:
    """Types 한글 into the Name field of the editor of the probe `fx` (as REAPER names it), open in a floating window of
    REAPER's process `pid`: whether the field kept it, or `None` without the Korean input method to type it with."""
    if not korean_installed():
        return None, "Windows has no Korean input method to type with"
    user32.SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    floating = [hwnd for hwnd in windows_of(pid) if title(hwnd).startswith(fx)]
    editor = editor_in(floating[0]) if floating else None
    if editor is None:
        return False, f"found no editor in a window titled {fx}"
    since = LOG.stat().st_size if LOG.exists() else 0
    scale = user32.GetDpiForWindow(editor) / 96
    at = wintypes.POINT(round(NAME_FIELD[0] * scale), round(NAME_FIELD[1] * scale))
    user32.ClientToScreen(editor, ctypes.byref(at))
    user32.SetForegroundWindow(floating[0])
    user32.SetCursorPos(at.x, at.y)
    send(button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP))
    time.sleep(SETTLE_SECONDS)
    if user32.GetForegroundWindow() != floating[0]:
        return False, f"the window titled {fx} did not come to the front, so no keys were sent"
    thread = user32.GetWindowThreadProcessId(editor, None)
    previous = user32.GetKeyboardLayout(thread)
    user32.PostMessageW(editor, WM_INPUTLANGCHANGEREQUEST, 0, user32.LoadKeyboardLayoutW(KOREAN_LAYOUT, 0))
    time.sleep(SETTLE_SECONDS)
    try:
        if (user32.GetKeyboardLayout(thread) or 0) & 0xFFFF != KOREAN:
            return False, "the editor's input language did not switch to Korean, so no keys were sent"
        method = imm32.ImmGetDefaultIMEWnd(editor)
        if not (control(method, IMC_SETOPENSTATUS, 1) and control(method, IMC_SETCONVERSIONMODE, IME_CMODE_HANGUL)):
            return False, "REAPER did not answer the input method's switch to Hangul"
        for code in HANGUL_KEYS:
            send(key(code, False), key(code, True))
        time.sleep(SETTLE_SECONDS)
    finally:
        user32.PostMessageW(editor, WM_INPUTLANGCHANGEREQUEST, 0, previous)
    name = last_name(since)
    expected = f'"{HANGUL}"'
    return name == expected, f"the Name field kept {name or 'nothing'}, typed as {expected}"
