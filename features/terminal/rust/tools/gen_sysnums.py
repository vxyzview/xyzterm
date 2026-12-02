#!/usr/bin/env python3
"""Generate `proot/src/sysnum_tables.rs` from the C syscall tables.

The port keeps PRoot's neutral syscall identifiers, so the tables and the
`PR_*` constants are generated from the upstream headers instead of being
transcribed by hand.
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]          # features/terminal
CPP = ROOT / "proot/src/main/cpp/syscall"
OUT = ROOT / "rust/proot/src/sysnum_tables.rs"
LENGTH = 468

KEYWORDS = {"as", "break", "const", "continue", "dyn", "else", "enum", "extern", "false", "fn",
            "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
            "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
            "where", "while", "async", "await", "try", "box", "do", "final", "macro", "override",
            "priv", "typeof", "unsized", "virtual", "yield", "abstract", "become", "crate"}


def rust_name(item):
    return item + "_" if item in KEYWORDS else item


items = [l.strip()[7:-1] for l in (CPP / "sysnums.list").read_text().splitlines() if l.startswith("SYSNUM(")]


def table(name):
    text = (CPP / name).read_text()
    return {int(m.group(1)): m.group(2) for m in re.finditer(r"\[\s*(\d+)\s*\]\s*=\s*PR_(\w+)", text)}


def emit(name, table_map):
    assignments = "\n".join(
        f"    table[{index}] = Sysnum::{rust_name(table_map[index])};" for index in sorted(table_map) if table_map[index] != "void"
    )
    return (
        f"pub static {name}: [Sysnum; {LENGTH}] = {{\n"
        f"    let mut table = [Sysnum::Void; {LENGTH}];\n{assignments}\n    table\n}};\n"
    )


variants = "\n".join(f"    {rust_name(item)} = {index + 1}," for index, item in enumerate(items))
names = "\n".join(f'    "{item}",' for item in items)
consts = "\n".join(f"pub const PR_{item}: Sysnum = Sysnum::{rust_name(item)};" for item in items)

out = f"""//! Generated from `syscall/sysnums.list`, `sysnums-arm64.h` and
//! `sysnums-arm.h`. Do not edit by hand: run `rust/tools/gen_sysnums.py`.

/// PRoot's neutral syscall identifiers (`Sysnum` in the C sources).
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(non_camel_case_types)]
pub enum Sysnum {{
    Void = 0,
{variants}
    NB_SYSNUM = {len(items) + 1},
}}

pub const PR_void: Sysnum = Sysnum::Void;
pub const PR_NB_SYSNUM: Sysnum = Sysnum::NB_SYSNUM;

{consts}

/// `stringify_sysnum` names, indexed by `Sysnum as usize - 1`.
pub static NAMES: [&str; {len(items)}] = [
{names}
];

{emit("SYSNUMS_ARM64", table("sysnums-arm64.h"))}
{emit("SYSNUMS_ARM", table("sysnums-arm.h"))}
"""

OUT.write_text(out)
print(f"wrote {OUT} ({len(out)} bytes, {len(items)} names)")
