#!/usr/bin/env python3
"""Generate the matrix of loops over number lists (#3384).

Usage: python3 scripts/generate-loop-cases.py [--check]
Output: spec/conformance/std/collections/list-parity/loops-by-type.hd, one
function for each number type, each type that keeps its values, and each thing
that a loop may do with elements: add them, combine their bits, count some, find
one, compare two lists, and store into a list. Conditions and the ways to write a
loop take turns. Each runs on lists of 0 to 40 elements that are rich in the
type's least and greatest values, and prints a hash of its 41 answers.

This script computes the answers itself, so that no build of the compiler is
its own judge. A release build runs most of the loops by vectors
(`pkg.opt.prove.vectorize`), with a scalar rest of every length.
Cost: a second.
"""
import pathlib
import struct
import sys

OUT = pathlib.Path(__file__).resolve().parent.parent / (
    "spec/conformance/std/collections/list-parity/loops-by-type.hd"
)
BITS = {"u8": 8, "i8": 8, "u16": 16, "i16": 16, "u32": 32, "i32": 32, "u64": 64, "i64": 64}
FLOATS = ["f32", "f64"]


def fit(x, t):
    """Integer `x` wrapped to type `t`; a float as `t` holds it."""
    if t in FLOATS:
        return struct.unpack("<f", struct.pack("<f", x))[0] if t == "f32" else x
    x &= (1 << BITS[t]) - 1
    return x - (1 << BITS[t]) if t[0] == "i" and x >> (BITS[t] - 1) else x


def wider(t):
    if t in FLOATS:
        return [t]
    return [t] + [u for u in BITS if BITS[u] > BITS[t] and (t[0] == "u" or u[0] == "i")]


def values(t):
    if t in FLOATS:
        return [0.0, 1.5, -2.25, 3.0, -0.0, 7.0]
    top = (1 << (BITS[t] - (t[0] == "i"))) - 1
    low = [-1, -7, -top - 1, -top] if t[0] == "i" else [top // 2, top // 2 + 1, 200, 128]
    return [0, 1, 2, 3, 5, top] + low


def literal(x, t):
    if t in FLOATS:
        return f"{x!r}"
    if t == "i64" and x == -(1 << 63):
        return "-9223372036854775807 - 1"
    return str(x)


class Numbers:
    """The generator of the program below."""

    def __init__(self):
        self.r = 12345

    def list(self, t, n, few):
        v, out = values(t), []
        for _ in range(n):
            self.r = (self.r * 1664525 + 1013904223) & 0xFFFFFFFF
            out.append(v[1 if few and (self.r >> 8) & 15 else (self.r >> 24) % len(v)])
        return out


# A condition on element `x`: its text, and whether it holds.
CONDITIONS = [
    ("{x} != {y}", lambda x, y: x != y),
    ("{x} == {y}", lambda x, y: x == y),
    ("{x} < {y}", lambda x, y: x < y),
    ("{x} >= {y} && {x} != {z}", lambda x, y, z: x >= y and x != z),
    ("{x} == {y} || {x} > {z}", lambda x, y, z: x == y or x > z),
]
LOOPS = [
    ("for v in a:", "*v", None),
    ("for i in 0..a.len():", "a[i]", None),
    ("while i < a.len():", "a[i]", "i += 1"),
]


def cases():
    """Each case: its name, types, function text, and its answer in Python."""
    k = 0
    for t in [*BITS, *FLOATS]:
        for u in wider(t):
            for does in ("sum", "bits", "count", "find", "same", "store"):
                k += 1
                if does in ("sum", "bits") and t in FLOATS:
                    continue
                text, holds = CONDITIONS[k % 5]
                head, element, step = LOOPS[k % 3]
                y, z = values(t)[1 + k % 2], values(t)[k % 4]
                x = element if t == u else f"{u}({element})"
                two = "{z}" in text
                cond = text.format(x=x, y=literal(y, t), z=literal(z, t))
                on = (lambda e, h=holds, y=y, z=z: h(e, y, z)) if two else (lambda e, h=holds, y=y: h(e, y))
                every = k % 7 < 3
                name = f"{does}_{t}_{u}"
                body, answer = [], None
                if does in ("sum", "bits", "count"):
                    op = {"sum": "+", "bits": "^&|"[k % 3], "count": "+"}[does]
                    start = -1 if op == "&" and u[0] == "i" else (1 << BITS[u]) - 1 if op == "&" else 0
                    s = "u32" if does == "count" else u
                    add = "1" if does == "count" else x
                    line = f"s = s.wrapping_add({add})" if op == "+" else f"s = s {op} {add}"
                    body = [f"let s: {s} = {start}", head]
                    if every and does != "count":
                        body.append("    " + line)
                    else:
                        body += [f"    if {cond}:", "        " + line]
                    body += [f"    {step}"] if step else []
                    body.append('"$s"')

                    def answer(a, b, c, start=start, s=s, op=op, on=on, always=every and does != "count", one=does == "count"):
                        out = start
                        for e in a:
                            if always or on(e):
                                v = 1 if one else e
                                out = fit({"+": out + v, "^": out ^ v, "&": out & v, "|": out | v}[op], s)
                        return str(out)

                elif does == "find":
                    if head.startswith("for v"):
                        head, element, step = LOOPS[1 + k % 2]
                        cond = text.format(x=element if t == u else f"{u}({element})", y=literal(y, t), z=literal(z, t))
                    body = [head, f"    if {cond}:", '        return "$i"']
                    body += [f"    {step}"] if step else []
                    body.append('"none"')

                    def answer(a, b, c, on=on):
                        return next((str(i) for i, e in enumerate(a) if on(e)), "none")

                elif does == "same":
                    body = ["for i in 0..a.len():", f"    if {x if 'a[i]' in x else x.replace('*v', 'a[i]')} != {'b[i]' if t == u else f'{u}(b[i])'}:"]
                    body += ['        return "$i"', '"none"']

                    def answer(a, b, c):
                        return next((str(i) for i in range(len(a)) if a[i] != b[i]), "none")

                else:
                    into = "a[i].wrapping_mul(3) ^ b[i]" if t not in FLOATS else "a[i] + b[i]"
                    if t not in FLOATS and BITS[t] == 64:
                        into = "a[i].wrapping_sub(b[i]) >> 3"
                    body = ["for i in 0..a.len():", f"    c[i] = {into}", "shown(c)"]

                    def answer(a, b, c, t=t):
                        if t in FLOATS:
                            return "".join(f"{shown(fit(x + y, t))} " for x, y in zip(a, b))
                        if BITS[t] == 64:
                            return "".join(f"{fit(x - y, t) >> 3} " for x, y in zip(a, b))
                        return "".join(f"{fit(x * 3, t) ^ y} " for x, y in zip(a, b))

                    if u != t:
                        continue
                yield name, t, body, answer, literal(y, t), does


def shown(x):
    """A float as hd prints it: these are short sums of quarters."""
    return repr(x)


def main():
    used = list(cases())
    out = [
        "# test: Loops over lists of each number type, of every short length",
        "# Generated by scripts/generate-loop-cases.py; do not edit.",
    ]
    numbers = Numbers()
    for name, t, _, answer, _, does in used:
        h = 2166136261
        for n in range(41):
            a = numbers.list(t, n, n % 2 == 1)
            b = list(a) if does == "same" else numbers.list(t, n, n % 3 == 1)
            if does == "same" and n > 3:
                b[n - 1 - n % 3] = values(t)[n % 5]
            for c in answer(a, b, []).encode():
                h = ((h ^ c) * 16777619) & 0xFFFFFFFF
        out.append(f"# expect-stdout: {name} {h}")
    out += ["use std.meta.inline", ""]
    for t in dict.fromkeys(c[1] for c in used):
        v = ", ".join(literal(x, t) for x in values(t))
        if BITS.get(t) == 64:
            # As the formatter breaks a line of more than 100 columns.
            v = "".join(f"\n        {literal(x, t)}," for x in values(t)) + "\n    "
        out += [
            f"fn list_{t}(n: usize, r: &mut u32, few: bool) -> List[{t}]:",
            f"    let of: List[{t}] = [{v}]",
            "    picked(&of, n, r, few)",
            "",
        ]
    out += [
        "fn picked[T < Copy](of: &List[T], n: usize, r: &mut u32, few: bool) -> List[T]:",
        "    let mut out: List[T] = []",
        "    for _ in 0..n:",
        "        *r = r.wrapping_mul(1664525).wrapping_add(1013904223)",
        "        k := if few && *r >> 8 & 15 != 0: 1 else: usize(*r >> 24) % of.len()",
        "        out.push(of[k])",
        "    out",
        "",
        "fn shown[T < Display](of: &List[T]) -> string:",
        '    let mut s = ""',
        "    for x in of:",
        '        s += "$x "',
        "    s",
        "",
        "fn mixed(h: u32, s: string) -> u32:",
        "    let out = h",
        "    for c in s.bytes():",
        "        out = (out ^ u32(c)).wrapping_mul(16777619)",
        "    out",
        "",
    ]
    for name, t, body, _, _, _ in used:
        counts = any("while" in l for l in body)
        out += ["@inline(.Never)", f"fn {name}(a: &List[{t}], b: &List[{t}], c: &mut List[{t}]) -> string:"]
        out += ["    let i: usize = 0"] if counts else []
        out += ["    " + l for l in body] + [""]
    out += ["pub fn main() -> void $ Console:", "    let mut r: u32 = 12345"]
    for name, t, _, _, _, does in used:
        out += [
            "    let h: u32 = 2166136261" if name == used[0][0] else "    h = 2166136261",
            "    for n in 0usize..41:",
            f"        a := list_{t}(n, &mut r, n % 2 == 1)",
        ]
        if does == "same":
            v = ", ".join(literal(x, t) for x in values(t)[:5])
            out += [
                "        let mut b = a.clone()",
                "        if n > 3:",
                f"            b[n - 1 - n % 3] = [{v}][n % 5]",
            ]
        else:
            out.append(f"        b := list_{t}(n, &mut r, n % 3 == 1)")
        out += ["        let mut c = a.clone()", f"        h = mixed(h, {name}(&a, &b, &mut c))", f'    println("{name} $h")']
    text = "\n".join(out) + "\n"
    if "--check" in sys.argv[1:]:
        if OUT.read_text() != text:
            sys.exit(f"{OUT.name} is not what {pathlib.Path(__file__).name} writes")
    else:
        OUT.write_text(text)


main()
