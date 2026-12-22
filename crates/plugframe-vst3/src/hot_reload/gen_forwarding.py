#!/usr/bin/env python3
"""Writes forwarding.rs beside it: the hot reload shell's VST3 interfaces, from the vst3 crate's bindings.

Every method of each interface the shell's classes have forwards to the instance's interface, held for the call; a
method named in SPECIAL calls mod.rs's own `special_<method>` instead, which notes what the host told the instance.

Usage: gen_forwarding.py <the vst3 crate's bindings.rs>, then `cargo fmt`
"""

import pathlib
import re
import sys

# The component's interfaces and the field of `Instance` that holds each.
COMPONENT = [
    ("IComponent", "component"),
    ("IAudioProcessor", "processor"),
    ("IProcessContextRequirements", "context_requirements"),
    ("IEditController", "controller"),
    ("IUnitInfo", "unit_info"),
    ("IParameterFunctionName", "function_name"),
    ("IInfoListener", "info_listener"),
    ("IRemapParamID", "remap"),
    ("IMidiMapping", "midi_mapping"),
    ("INoteExpressionController", "note_expression"),
    ("INoteExpressionPhysicalUIMapping", "note_expression_mapping"),
]
VIEW = [("IPlugView", "view")]

SPECIAL = {
    "IComponent": {"setIoMode", "activateBus", "setActive"},
    "IAudioProcessor": {"setBusArrangements", "setupProcessing", "setProcessing"},
    "IEditController": {"setComponentHandler", "createView"},
    "IInfoListener": {"setChannelContextInfos"},
    "IPlugView": {"attached", "removed", "onSize", "setFrame"},
}


def trait_methods(source, name):
    lines = source.splitlines()
    for i, line in enumerate(lines):
        if re.match(r"\s*pub trait " + name + r"Trait\b", line):
            indent = line[: len(line) - len(line.lstrip())]
            body = []
            for rest in lines[i + 1:]:
                if rest == indent + "}":
                    break
                body.append(rest)
            text = " ".join(" ".join(body).split())
            for m in re.finditer(r"unsafe fn (\w+)\( &self,?(.*?)\)\s*(?:->\s*([^;]+?))?\s*;", text):
                params = [p.strip() for p in m.group(2).split(",") if p.strip()]
                yield m.group(1), params, (m.group(3) or "()").strip()
            return
    raise SystemExit(f"no trait {name}Trait")


def default(ret):
    if ret == "()":
        return "()"
    if ret == "tresult":
        return "kNotImplemented"
    # Every other return type is a number.
    return "Default::default()"


def emit(source, interfaces, class_name, target):
    out = []
    for interface, field in interfaces:
        out.append(f"impl {interface}Trait for {class_name} {{")
        for name, params, ret in trait_methods(source, interface):
            names = [p.split(":")[0].strip() for p in params]
            sig = ", ".join(["&self"] + params)
            ret_sig = "" if ret == "()" else f" -> {ret}"
            out.append(f"    unsafe fn {name}({sig}){ret_sig} {{")
            if name in SPECIAL.get(interface, ()):
                out.append("        // SAFETY: the shell's own function, with the host's arguments.")
                out.append(f"        unsafe {{ self.special_{name}({', '.join(names)}) }}")
            else:
                out.append(target.format(field=field))
                out.append("        let Some(target) = target else {")
                out.append(f"            return {default(ret)};")
                out.append("        };")
                out.append("        // SAFETY: the instance's own interface, with the host's arguments.")
                out.append(f"        unsafe {{ target.{name}({', '.join(names)}) }}")
            out.append("    }")
            out.append("")
        out.append("}")
        out.append("")
    return out


def main():
    source = pathlib.Path(sys.argv[1]).read_text()
    out = [
        "// Written by gen_forwarding.py beside it, from the vst3 crate's bindings; edit that, not this.",
        "",
        "#![allow(non_snake_case, clippy::all, unused_unsafe, reason = \"written for every method alike, by its C++ name\")]",
        "",
        "use vst3::Steinberg::Vst::ChannelContext::*;",
        "use vst3::Steinberg::Vst::CString;",
        "use vst3::Steinberg::Vst::*;",
        "use vst3::Steinberg::*;",
        "",
        "use super::{Proxy, ViewProxy};",
        "",
    ]
    out += emit(
        source,
        COMPONENT,
        "Proxy",
        "        let instance = self.hold();\n        let target = instance.{field}.as_ref();",
    )
    out += emit(source, VIEW, "ViewProxy", "        let inner = self.inner();\n        let target = inner.as_ref();")
    path = pathlib.Path(__file__).with_name("forwarding.rs")
    path.write_text("\n".join(out))
    print(f"-> {path}")


if __name__ == "__main__":
    main()
