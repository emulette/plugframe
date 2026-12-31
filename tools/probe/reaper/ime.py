"""Typing into the Name field of the probe's editor, open in REAPER's floating window, as a user types: a click in the
field, which Ctrl+A and Delete empty, then the keys. The probe logs the field's text as it changes; the last it logs is
what the field kept. Each check that switches the input language switches it back.

- typing: 한글 with the Korean input method, its keys ㅎ ㅏ ㄴ ㄱ ㅡ ㄹ, then a space, which commits the last syllable and
  follows it, so that the field changes after the commit as it does not while composing;
- unicode: text sent as characters of their own (`VK_PACKET`), as an on-screen keyboard or a script sends it;
- left (Japanese, Chinese): a composition, にほん with the Japanese input method or ceshi with Microsoft Pinyin, left by a
  click in the editor outside the field: the field keeps what was composed, as it showed it, and nothing changes it
  after the click.

A check whose input method Windows lacks is skipped.
"""

import ctypes
import os
import time
from collections.abc import Iterator
from contextlib import contextmanager
from ctypes import wintypes
from pathlib import Path

HANGUL = "한글 "
# The keys that type 한글 on the Korean two-set layout, then a space.
HANGUL_KEYS = [ord(key) for key in "GKSRMF "]
# Text with characters beyond a keyboard's, sent each as a character of its own: the emoji, beyond UTF-16's first
# plane, as its two halves.
UNICODE = "Zürich € ½ 👍"
# The keys that compose にほん in romaji, and ceshi in pinyin.
JAPANESE_KEYS = [ord(key) for key in "NIHONN"]
CHINESE_KEYS = [ord(key) for key in "CESHI"]
# Each input method's layout, its language, and the conversion mode it composes in: the native script, and the full
# width the Japanese input method types kana in.
KOREAN = ("00000412", 0x0412, 0x0001)
JAPANESE = ("00000411", 0x0411, 0x0009)
CHINESE = ("00000804", 0x0804, 0x0001)
# Where to click in the Name field, in points from the editor's top left at 100%: the field starts its first row. And
# where to click outside it: under the report, at the editor's foot.
NAME_FIELD = (140, 17)
OUTSIDE = (180, 510)
LOG = Path(os.environ["LOCALAPPDATA"]) / "plugframe Probe" / "Logs" / "plugframe Probe.log"
NAME_LINE = "The name field holds "
# How long to let REAPER take a click, a key, its window coming to the front, or the input method's switch.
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
KEYEVENTF_UNICODE = 0x0004
VK_CONTROL = 0x11
VK_DELETE = 0x2E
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
user32.WindowFromPoint.argtypes = [wintypes.POINT]
user32.WindowFromPoint.restype = wintypes.HWND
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


def installed(language: int) -> bool:
    count = user32.GetKeyboardLayoutList(0, None)
    layouts = (wintypes.HKL * count)()
    user32.GetKeyboardLayoutList(count, layouts)
    return any((layout or 0) & 0xFFFF == language for layout in layouts)


def character(unit: int, up: bool) -> INPUT:
    """A UTF-16 unit sent as a character of its own, which Windows gives the window as `VK_PACKET`."""
    event = INPUT(type=INPUT_KEYBOARD)
    event.u.ki = KEYBDINPUT(0, unit, KEYEVENTF_UNICODE | (KEYEVENTF_KEYUP if up else 0), 0, 0)
    return event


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


def click(editor: int, point: tuple[int, int]) -> bool:
    """Clicks `point`, in points from the editor's top left at 100%, in the editor's view: whether it did, as it does not
    where another window covers the point, which would get the click."""
    scale = user32.GetDpiForWindow(editor) / 96
    at = wintypes.POINT(round(point[0] * scale), round(point[1] * scale))
    user32.ClientToScreen(editor, ctypes.byref(at))
    if user32.WindowFromPoint(at) != editor:
        return False
    user32.SetCursorPos(at.x, at.y)
    send(button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP))
    return True


def log_size() -> int:
    """Where the probe's log ends now, for `last_name` to read what it logs from here."""
    return LOG.stat().st_size if LOG.exists() else 0


def focus_field(pid: int, fx: str) -> tuple[int, str | None]:
    """Brings the floating window of the probe `fx` (as REAPER names it) in REAPER's process `pid` to the front, clicks
    in its editor's Name field and empties it: the editor's view, and why it could not where it could not."""
    user32.SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    floating = [hwnd for hwnd in windows_of(pid) if title(hwnd).startswith(fx)]
    editor = editor_in(floating[0]) if floating else None
    if editor is None:
        return 0, f"found no editor in a window titled {fx}"
    user32.SetForegroundWindow(floating[0])
    time.sleep(STEP_SECONDS)
    if not click(editor, NAME_FIELD):
        return 0, f"another window covers the editor in the window titled {fx}, so nothing was clicked"
    time.sleep(SETTLE_SECONDS)
    if user32.GetForegroundWindow() != floating[0]:
        return 0, f"the window titled {fx} did not come to the front, so no keys were sent"
    send(key(VK_CONTROL, False), key(ord("A"), False), key(ord("A"), True), key(VK_CONTROL, True))
    send(key(VK_DELETE, False), key(VK_DELETE, True))
    time.sleep(SETTLE_SECONDS)
    return editor, None


@contextmanager
def composing_in(editor: int, language: tuple[str, int, int]) -> Iterator[str | None]:
    """Switches the editor's input language to `language` and opens its input method in its conversion mode for the
    body, then switches back: why it could not, where it could not."""
    layout, code, mode = language
    thread = user32.GetWindowThreadProcessId(editor, None)
    previous = user32.GetKeyboardLayout(thread)
    user32.PostMessageW(editor, WM_INPUTLANGCHANGEREQUEST, 0, user32.LoadKeyboardLayoutW(layout, 0))
    time.sleep(SETTLE_SECONDS)
    try:
        method = imm32.ImmGetDefaultIMEWnd(editor)
        if (user32.GetKeyboardLayout(thread) or 0) & 0xFFFF != code:
            yield f"the editor's input language did not switch to {layout}, so no keys were sent"
        elif not (control(method, IMC_SETOPENSTATUS, 1) and control(method, IMC_SETCONVERSIONMODE, mode)):
            yield "REAPER did not answer the input method's switch to its conversion mode"
        else:
            yield None
    finally:
        user32.PostMessageW(editor, WM_INPUTLANGCHANGEREQUEST, 0, previous)
        time.sleep(SETTLE_SECONDS)


def type_hangul(pid: int, fx: str) -> tuple[bool | None, str]:
    """Types 한글 into the Name field: whether the field kept it, or `None` without the Korean input method."""
    if not installed(KOREAN[1]):
        return None, "Windows has no Korean input method to type with"
    editor, failed = focus_field(pid, fx)
    if failed:
        return False, failed
    since = log_size()
    with composing_in(editor, KOREAN) as failed:
        if failed:
            return False, failed
        for code in HANGUL_KEYS:
            send(key(code, False), key(code, True))
        time.sleep(SETTLE_SECONDS)
    name = last_name(since)
    expected = f'"{HANGUL}"'
    return name == expected, f"the Name field kept {name or 'nothing'}, typed as {expected}"


def type_unicode(pid: int, fx: str) -> tuple[bool, str]:
    """Sends `UNICODE` into the Name field as characters of their own: whether the field kept it."""
    editor, failed = focus_field(pid, fx)
    if failed:
        return False, failed
    since = log_size()
    for unit in memoryview(UNICODE.encode("utf-16-le")).cast("H"):
        send(character(unit, False), character(unit, True))
    time.sleep(SETTLE_SECONDS)
    name = last_name(since)
    expected = f'"{UNICODE}"'
    return name == expected, f"the Name field kept {name or 'nothing'}, sent as {expected}"


def leave_composing(pid: int, fx: str, language: tuple[str, int, int], keys: list[int]) -> tuple[bool | None, str]:
    """Composes `keys` with `language`'s input method in the Name field, and clicks outside the field while composing:
    whether the field showed the composition and kept it, nothing changing it after the click nor after the input
    language switched back; `None` without the input method."""
    if not installed(language[1]):
        return None, f"Windows has no input method of the language {language[0]} to type with"
    editor, failed = focus_field(pid, fx)
    if failed:
        return False, failed
    since = log_size()
    with composing_in(editor, language) as failed:
        if failed:
            return False, failed
        for code in keys:
            send(key(code, False), key(code, True))
        time.sleep(SETTLE_SECONDS)
        composed = last_name(since)
        clicked = log_size()
        if not click(editor, OUTSIDE):
            return False, "another window covers the editor, so the click outside the field was not made"
        time.sleep(SETTLE_SECONDS)
        after_click = last_name(clicked)
        switched = log_size()
    after_switch = last_name(switched)
    if composed in (None, '""'):
        return False, "the field showed nothing of the composition"
    return after_click is None and after_switch is None, (
        f"the field showed {composed} composing, {after_click or 'the same'} after the click, and "
        f"{after_switch or 'the same'} after the input language switched back"
    )


def type_all(pid: int, fx: str) -> list[tuple[str, bool | None, str]]:
    """Each check's name and verdict, typing into the editor of the probe `fx` open in REAPER's process `pid`."""
    return [
        ("typing", *type_hangul(pid, fx)),
        ("unicode", *type_unicode(pid, fx)),
        ("left ja", *leave_composing(pid, fx, JAPANESE, JAPANESE_KEYS)),
        ("left zh", *leave_composing(pid, fx, CHINESE, CHINESE_KEYS)),
    ]
