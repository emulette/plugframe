#!/usr/bin/env python3
"""Writes extensions.rs beside it: the hot reload shell's CLAP extension tables, from clap-sys's plugin extensions and
from the modules of plugframe-clap that declare the ones it has not.

Each function of an extension the shell forwards becomes one that takes the shell's plugin, holds its instance for the
call and calls the instance's own. Those in HOOKED then tell mod.rs what the host asked, so that a swap can tell the new
instance the same; those in OWN are mod.rs's alone.

To add an extension, add its line to EXTENSIONS. One clap-sys has not is declared by hand, its id and its table
`clap_plugin_<name>` as clap-sys declares its own, in a module that DECLARED names.

Usage: gen_extensions.py <clap-sys src folder>, then `cargo fmt`
"""

import pathlib
import re
import sys

# (the extension's name, which is its clap-sys module's but for those in WITHIN, and the ids it is known by)
EXTENSIONS = [
    ("audio_ports", ["CLAP_EXT_AUDIO_PORTS"]),
    ("params", ["CLAP_EXT_PARAMS"]),
    ("state", ["CLAP_EXT_STATE"]),
    ("state_context", ["CLAP_EXT_STATE_CONTEXT"]),
    ("render", ["CLAP_EXT_RENDER"]),
    ("latency", ["CLAP_EXT_LATENCY"]),
    ("tail", ["CLAP_EXT_TAIL"]),
    ("gui", ["CLAP_EXT_GUI"]),
    ("preset_load", ["CLAP_EXT_PRESET_LOAD", "CLAP_EXT_PRESET_LOAD_COMPAT"]),
    ("surround", ["CLAP_EXT_SURROUND", "CLAP_EXT_SURROUND_COMPAT"]),
    ("ambisonic", ["CLAP_EXT_AMBISONIC", "CLAP_EXT_AMBISONIC_COMPAT"]),
    ("configurable_audio_ports",
     ["CLAP_EXT_CONFIGURABLE_AUDIO_PORTS", "CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT"]),
    ("audio_ports_config", ["CLAP_EXT_AUDIO_PORTS_CONFIG"]),
    ("audio_ports_config_info",
     ["CLAP_EXT_AUDIO_PORTS_CONFIG_INFO", "CLAP_EXT_AUDIO_PORTS_CONFIG_INFO_COMPAT"]),
    ("audio_ports_activation",
     ["CLAP_EXT_AUDIO_PORTS_ACTIVATION", "CLAP_EXT_AUDIO_PORTS_ACTIVATION_COMPAT"]),
    ("note_ports", ["CLAP_EXT_NOTE_PORTS"]),
    ("voice_info", ["CLAP_EXT_VOICE_INFO"]),
    ("track_info", ["CLAP_EXT_TRACK_INFO", "CLAP_EXT_TRACK_INFO_COMPAT"]),
    ("remote_controls", ["CLAP_EXT_REMOTE_CONTROLS", "CLAP_EXT_REMOTE_CONTROLS_COMPAT"]),
    ("gain_adjustment_metering", ["CLAP_EXT_GAIN_ADJUSTMENT_METERING"]),
    ("mini_curve_display", ["CLAP_EXT_MINI_CURVE_DISPLAY"]),
    ("project_location", ["CLAP_EXT_PROJECT_LOCATION"]),
    ("octave_number", ["CLAP_EXT_OCTAVE_NUMBER"]),
]

# The extensions clap-sys declares in another's module, and that module.
WITHIN = {"audio_ports_config_info": "audio_ports_config"}

# The extensions declared by hand, and the module of plugframe-clap that declares each.
DECLARED = {
    "gain_adjustment_metering": "gain_reduction",
    "mini_curve_display": "mini_curve_display",
    "project_location": "project_location",
    "octave_number": "octave_number",
}

# Functions whose result mod.rs is told, with the host's arguments, after the call.
HOOKED = {
    ("gui", "create"), ("gui", "destroy"), ("gui", "set_scale"), ("gui", "set_size"), ("gui", "set_parent"),
    ("gui", "set_transient"), ("gui", "suggest_title"), ("gui", "show"), ("gui", "hide"),
    ("render", "set"), ("audio_ports_activation", "set_active"),
    ("configurable_audio_ports", "apply_configuration"), ("audio_ports_config", "select"),
    ("mini_curve_display", "set_observed"),
    ("project_location", "set"), ("octave_number", "set_note60_octave"),
}

# Functions mod.rs implements itself.
OWN = {("params", "flush")}

DEFAULTS = {"bool": "false", "u32": "0", "f64": "0.0", "clap_id": "CLAP_INVALID_ID", "()": "()"}


def fields(source, struct):
    block = re.search(r"pub(?:\(crate\))? struct " + struct + r" \{(.*?)\n\}", source, re.S)
    if not block:
        raise SystemExit(f"no {struct}")
    body = " ".join(block.group(1).split())
    for m in re.finditer(r"pub(?:\(crate\))? (\w+): Option<\s*unsafe extern \"C\" fn\((.*?)\)(?:\s*->\s*([\w:]+))?\s*,?\s*>", body):
        name, params, ret = m.group(1), m.group(2), m.group(3) or "()"
        params = [p.strip() for p in params.split(",") if p.strip()]
        yield name, params[1:], ret


def main():
    src = pathlib.Path(sys.argv[1])
    here = pathlib.Path(__file__).parent
    lines = [
        "// Written by gen_extensions.py beside it, from clap-sys and the extensions plugframe-clap",
        "// declares; edit that, not this.",
        "",
        "// Every extension has its index named, which mod.rs uses where it needs one.",
        "#![allow(unused_imports, dead_code, clippy::all, reason = \"written for every extension alike, used or not\")]",
        "",
        "use std::ffi::{c_char, c_void};",
        "",
        "use clap_sys::events::{clap_input_events, clap_output_events};",
        "use clap_sys::ext::{" + ", ".join(m + "::*" for m, _ in EXTENSIONS if m not in DECLARED and m not in WITHIN) + "};",
        "use clap_sys::factory::preset_discovery::clap_preset_discovery_location_kind;",
        "use clap_sys::id::{CLAP_INVALID_ID, clap_id};",
        "use clap_sys::plugin::clap_plugin;",
        "use clap_sys::stream::{clap_istream, clap_ostream};",
        "",
        "use super::Proxy;",
        *(f"use crate::{module}::*;" for module in dict.fromkeys(DECLARED.values())),
        "",
        f"pub(super) const EXTENSION_COUNT: usize = {len(EXTENSIONS)};",
        "",
    ]
    for index, (module, _) in enumerate(EXTENSIONS):
        lines.append(f"pub(super) const {module.upper()}: usize = {index};")
    lines += [
        "",
        "/// The ids of each extension, by its index in an instance's extensions.",
        "pub(super) const IDS: [&[&std::ffi::CStr]; EXTENSION_COUNT] = [",
    ]
    for _, ids in EXTENSIONS:
        lines.append("    &[" + ", ".join(ids) + "],")
    lines += ["];", ""]
    tables = []
    for index, (module, _) in enumerate(EXTENSIONS):
        struct = f"clap_plugin_{module}"
        declared = DECLARED.get(module)
        path = here.parent / f"{declared}.rs" if declared else src / "ext" / f"{WITHIN.get(module, module)}.rs"
        source = path.read_text()
        entries = []
        for name, params, ret in fields(source, struct):
            fn = f"{module}_{name}"
            if (module, name) in OWN:
                entries.append(f"    {name}: Some(super::{fn}),")
                continue
            names = [p.split(":")[0].strip() for p in params]
            sig = ", ".join(["plugin: *const clap_plugin"] + params)
            args = ", ".join(["instance.plugin"] + names)
            ret_sig = "" if ret == "()" else f" -> {ret}"
            hook = ""
            if (module, name) in HOOKED:
                hook_args = ", ".join(["proxy"] + names + (["result"] if ret != "()" else []))
                hook = f"\n    super::{fn}({hook_args});"
            lines += [
                "/// # Safety",
                "///",
                "/// `plugin` must be a live shell instance. The caller must follow the thread and argument",
                f"/// requirements of CLAP's `{struct}.{name}` for the duration of the call.",
                f"unsafe extern \"C\" fn {fn}({sig}){ret_sig} {{",
                "    // SAFETY: the host passes the shell's plugin, alive for the call.",
                "    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {",
                f"        return {DEFAULTS[ret]};",
                "    };",
                "    let instance = proxy.hold();",
                f"    let extension = instance.extension({index}).cast::<{struct}>();",
                "    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.",
                f"    let Some(call) = (unsafe {{ extension.as_ref() }}).and_then(|extension| extension.{name}) else {{",
                f"        return {DEFAULTS[ret]};",
                "    };",
                "    // SAFETY: the instance's own function, with its plugin and the host's arguments.",
                f"    let result = unsafe {{ call({args}) }};",
                "    drop(instance);" + hook,
                "    result",
                "}",
                "",
            ]
            entries.append(f"    {name}: Some({fn}),")
        tables.append((index, struct, entries))
    lines.append("/// The shell's table of each extension, by its index.")
    lines.append("pub(super) fn table(index: usize) -> *const c_void {")
    lines.append("    match index {")
    for index, struct, entries in tables:
        lines.append(f"        {index} => {{")
        lines.append(f"            static TABLE: {struct} = {struct} {{")
        lines += ["        " + e for e in entries]
        lines.append("            };")
        lines.append("            (&raw const TABLE).cast()")
        lines.append("        }")
    lines += ["        _ => std::ptr::null(),", "    }", "}", ""]
    out = here / "extensions.rs"
    out.write_text("\n".join(lines))
    print(f"{len(EXTENSIONS)} extensions -> {out}")


if __name__ == "__main__":
    main()
