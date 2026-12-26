#!/usr/bin/env python3
"""Writes the hot reload forwarder's table and plain forwarding functions, pf_reload_generated.inc, from the glue's C
headers.

Every function of plugframe.h and plugframe_au.h gets a pointer in `PfImage`, resolved from a loaded image. Functions
whose first parameter is the instance forward to the instance the handle is bound to, held for the call; the others
forward to the current image, or return nothing where no library loaded. The functions in SPECIAL are written by hand
in pf_reload.cpp.

Usage: gen_forwarder.py <repo root>
"""

import pathlib
import re
import sys

SPECIAL = {
    "plugframe_new",
    "plugframe_free",
    "plugframe_save",
    "plugframe_bytes_free",
    "plugframe_timer_start",
    "plugframe_timer_stop",
    "plugframe_editor_open",
    "plugframe_editor_set_scale",
    "plugframe_editor_close",
    "plugframe_take_notices",
    "plugframe_take_edits",
    "plugframe_au_take_edits",
    "plugframe_call_main_thread",
    "plugframe_au_call_main_thread",
    "plugframe_au_cocoa_view",
    "plugframe_set_bypass",
    "plugframe_refuse_bypass",
    "plugframe_set_edits",
    "plugframe_host_connected",
    "plugframe_set_offline",
    "plugframe_switch_offline",
    "plugframe_set_track",
    "plugframe_set_host",
    "plugframe_set_host_language",
    "plugframe_set_project_path",
    "plugframe_set_role",
    "plugframe_set_preview",
    "plugframe_prepare",
    "plugframe_prepare_per_channel",
    "plugframe_stop",
    "plugframe_restore",
    "plugframe_update_latency",
    "plugframe_restart_for_latency",
}

# Functions that give a layout's number, PF_LAYOUT_NONE for none.
LAYOUT_RESULTS = {"plugframe_au_layout", "plugframe_aax_layout"}

# Functions only the macOS AU glue has.
APPLE_ONLY = {
    "plugframe_au_cocoa_view",
    "plugframe_au_take_edits",
    "plugframe_au_call_main_thread",
    "plugframe_au_unit_gone",
    "plugframe_au_gesture_open",
}


def prototypes(path):
    text = path.read_text()
    text = re.sub(r"//[^\n]*", "", text)
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"#[^\n]*", "", text)
    for m in re.finditer(r"([A-Za-z_][\w\s\*]*?)\b(plugframe_\w+)\s*\(((?:[^;{}()]|\([^()]*\))*)\)\s*;", text):
        yield " ".join(m.group(1).split()), m.group(2), " ".join(m.group(3).split())


def split_params(params):
    out, depth, cur = [], 0, ""
    for ch in params:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def param_name(param):
    pointer = re.search(r"\(\s*\*\s*(\w+)\s*\)", param)
    if pointer:
        return pointer.group(1)
    return re.findall(r"\w+", param)[-1]


def pointer_type(ret, params):
    """The type of a pointer to a function of this signature, with the parameters' names left in."""
    return f"{ret} (*)({params})"


def main():
    root = pathlib.Path(sys.argv[1])
    include = root / "crates/plugframe-glue/cpp/include"
    functions = []
    for header in ("plugframe.h", "plugframe_au.h"):
        for ret, name, params in prototypes(include / header):
            functions.append((ret, name, params))
    lines = [
        "// Written by gen_forwarder.py beside it, from plugframe.h and plugframe_au.h; edit that, not this.",
        "",
        "struct PfImage {",
        "\tvoid* library;",
        "\tunsigned generation;",
        "\t// plugframe's plugframe_hot_reload_notice_1, which takes the library's status.",
        "\tvoid (*notice)(uint32_t generation, const char* refusal);",
    ]
    for ret, name, params in functions:
        guard = name in APPLE_ONLY
        if guard:
            lines.append("#if defined(__APPLE__)")
        lines.append(f"\t{ret} (*{name})({params});")
        if guard:
            lines.append("#endif")
    lines += ["};", "", "static void PF_ResolveImage(PfImage& image)", "{"]
    lines.append(
        "\timage.notice = reinterpret_cast<void (*)(uint32_t, const char*)>("
        'PF_Symbol(image.library, "plugframe_hot_reload_notice_1"));'
    )
    for ret, name, params in functions:
        guard = name in APPLE_ONLY
        if guard:
            lines.append("#if defined(__APPLE__)")
        lines.append(f"\timage.{name} = reinterpret_cast<{pointer_type(ret, params)}>(PF_Symbol(image.library, \"{name}\"));")
        if guard:
            lines.append("#endif")
    lines += ["}", "", "static const char* PF_MissingSymbol(const PfImage& image)", "{"]
    lines.append('\tif (!image.notice)\n\t\treturn "plugframe_hot_reload_notice_1";')
    for ret, name, params in functions:
        if name in APPLE_ONLY:
            continue
        lines.append(f"\tif (!image.{name})\n\t\treturn \"{name}\";")
    lines += ["\treturn nullptr;", "}", "", 'extern "C" {', ""]
    for ret, name, params in functions:
        if name in SPECIAL:
            continue
        ps = split_params(params)
        names = [param_name(p) for p in ps]
        guard = name in APPLE_ONLY
        if guard:
            lines.append("#if defined(__APPLE__)")
        ret_kw = "" if ret == "void" else "return "
        if ps and re.match(r"const PfPlugin\*\s*plugin$", ps[0]):
            rest = ", ".join(["guard.inner"] + names[1:])
            lines += [
                f"{ret} {name}({params})",
                "{",
                "\tconst PF_Guard guard(plugin);",
                f"\t{ret_kw}guard.image->{name}({rest});",
                "}",
            ]
        else:
            fallback = "\t\treturn;" if ret == "void" else "\t\treturn {};"
            # A layout's number of none is not 0, which is mono's.
            if name in LAYOUT_RESULTS:
                fallback = "\t\treturn PF_LAYOUT_NONE;"
            lines += [
                f"{ret} {name}({params})",
                "{",
                "\tPfImage* const image = PF_CurrentImage();",
                "\tif (!image)",
                fallback,
                f"\t{ret_kw}image->{name}({', '.join(names)});",
                "}",
            ]
        if guard:
            lines.append("#endif")
        lines.append("")
    lines += ["} // extern \"C\"", ""]
    out = root / "crates/plugframe-glue/cpp/reload/pf_reload_generated.inc"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines))
    print(f"{len(functions)} functions, {len(functions) - len(SPECIAL)} generated -> {out}")


if __name__ == "__main__":
    main()
