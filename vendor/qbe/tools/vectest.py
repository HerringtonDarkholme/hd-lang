#!/usr/bin/env python3
"""Tests the vector operations of ops.h, and the float ones beside them,
against plain C, lane by lane.

    tools/vectest.py [TARGET]    TARGET is qbe's -t name; arm64 runs in qemu
    OBJ=1 tools/vectest.py       the same on the object output

Each operation gets a function for every way its arguments can be placed
(two values, swapped, twice the same, a constant on either side), called on
all pairs of a list of vectors that has each type's corner cases.
"""
import os, random, shutil, subprocess, sys, tempfile

here = os.path.dirname(os.path.abspath(__file__))
target = sys.argv[1] if len(sys.argv) > 1 else ""
random.seed(1)

S = {8: "int8_t", 16: "int16_t", 32: "int32_t", 64: "int64_t"}
U = {8: "uint8_t", 16: "uint16_t", 32: "uint32_t", 64: "uint64_t"}
F = {32: "float", 64: "double"}
FF = 0xFFFFFFFFFFFFFFFF

# (op, argument letters, result letter, constants after them, C body)
# In a body A and B are the arguments, Z the result, each a V (see PRE).
ops = []

def lanes(op, w, ct, expr, args="vv", rt=None, rw=None):
    """One lane of the result from the same lanes, x and y."""
    n = 128 // w
    rt = rt or ct
    body = f"for (int i=0; i<{n}; i++) {{ {ct} x=L(A,{ct},i); "
    if args == "vv":
        body += f"{ct} y=L(B,{ct},i); "
    if args == "vw":
        body += f"unsigned y=B%{w}; "
    body += f"L(Z,{rt},i) = {expr}; }}"
    ops.append((op, args, "v", (), body))

for n, e in dict(vand="x&y", vor="x|y", vxor="x^y", vandn="x&~y").items():
    lanes(n, 64, U[64], e)
for w in S:
    s, u = S[w], U[w]
    lo, hi = f"(-1LL<<{w-1})", f"((1LL<<{w-1})-1)"
    um = f"((1LL<<{w})-1)"
    lanes(f"vadd{w}", w, u, "x+y")
    lanes(f"vsub{w}", w, u, "x-y")
    if w > 8:
        lanes(f"vmul{w}", w, u, f"({u})((uint64_t)x*y)")
    if w <= 16:
        lanes(f"vaddss{w}", w, s, f"CLAMP(x+y,{lo},{hi})")
        lanes(f"vsubss{w}", w, s, f"CLAMP(x-y,{lo},{hi})")
        lanes(f"vaddus{w}", w, u, f"CLAMP(x+y,0,{um})")
        lanes(f"vsubus{w}", w, u, f"CLAMP(x-y,0,{um})")
        lanes(f"vavgu{w}", w, u, "(x+y+1)>>1")
    if w <= 32:
        lanes(f"vmins{w}", w, s, "x<y?x:y")
        lanes(f"vmaxs{w}", w, s, "x>y?x:y")
        lanes(f"vminu{w}", w, u, "x<y?x:y")
        lanes(f"vmaxu{w}", w, u, "x>y?x:y")
        lanes(f"vgtu{w}", w, u, "-(x>y)")
        lanes(f"vgeu{w}", w, u, "-(x>=y)")
        n = 64 // w
        W = 2*w
        for h, off in (("l", 0), ("h", n)):
            for g, t, T in (("s", s, S[W]), ("u", u, U[W])):
                ops.append((f"vext{h}{g}{w}", "v", "v", (),
                    f"for (int i=0; i<{n}; i++) L(Z,{T},i) = L(A,{t},i+{off});"))
                ops.append((f"vmul{h}{g}{w}", "vv", "v", (),
                    f"for (int i=0; i<{n}; i++) L(Z,{T},i) = "
                    f"({T})L(A,{t},i+{off})*({T})L(B,{t},i+{off});"))
        if w <= 16:
            for g, t, T in (("s", s, S[W]), ("u", u, U[W])):
                ops.append((f"vpair{g}{w}", "v", "v", (),
                    f"for (int i=0; i<{n}; i++) L(Z,{T},i) = "
                    f"L(A,{t},2*i)+L(A,{t},2*i+1);"))
    if w in (16, 32):
        h = w // 2
        n = 128 // w
        for g, t, a, b in (("s", S[h], f"(-1<<{h-1})", f"((1<<{h-1})-1)"),
                           ("u", U[h], "0", f"((1<<{h})-1)")):
            ops.append((f"vnar{g}{w}", "vv", "v", (),
                f"for (int i=0; i<{n}; i++) {{ L(Z,{t},i) = CLAMP(L(A,{s},i),{a},{b});"
                f" L(Z,{t},i+{n}) = CLAMP(L(B,{s},i),{a},{b}); }}"))
    lanes(f"vabs{w}", w, u, f"({s})x<0?-x:x", "v")
    lanes(f"vshl{w}", w, u, "x<<y", "vw")
    lanes(f"vshr{w}", w, u, "x>>y", "vw")
    lanes(f"vsar{w}", w, s, "x>>y", "vw")
    lanes(f"veq{w}", w, s, "-(x==y)")
    lanes(f"vgts{w}", w, s, "-(x>y)")
    lanes(f"vges{w}", w, s, "-(x>=y)")
    k = "l" if w == 64 else "w"
    ops.append((f"vsplat{w}", k, "v", (), f"for (int i=0; i<{128//w}; i++) L(Z,{u},i) = A;"))
    ops.append((f"vmask{w}", "v", "w", (), f"Z = 0; for (int i=0; i<{128//w}; i++) Z |= (L(A,{s},i)<0)<<i;"))
    ops.append((f"vall{w}", "v", "w", (), f"Z = 1; for (int i=0; i<{128//w}; i++) Z &= L(A,{s},i)!=0;"))
    for i in range(128 // w):
        ops.append((f"vins{w}", "v" + k, "v", (i,), f"Z = A; L(Z,{u},{i}) = B;"))
        if w <= 16:
            ops.append((f"vget{w}s", "v", "w", (i,), f"Z = L(A,{s},{i});"))
            ops.append((f"vget{w}u", "v", "w", (i,), f"Z = L(A,{u},{i});"))
        else:
            ops.append((f"vget{w}", "v", k, (i,), f"Z = L(A,{u},{i});"))
lanes("vpopcnt8", 8, U[8], "__builtin_popcount(x)", "v")
lanes("vmulq15", 16, S[16], "CLAMP((x*y+0x4000)>>15,-32768,32767)")
ops.append(("vdot16", "vv", "v", (), "for (int i=0; i<4; i++) L(Z,uint32_t,i) = "
    "(uint32_t)(L(A,int16_t,2*i)*L(B,int16_t,2*i))+(uint32_t)(L(A,int16_t,2*i+1)*L(B,int16_t,2*i+1));"))
ops.append(("vany", "v", "w", (), "Z = (L(A,uint64_t,0)|L(A,uint64_t,1))!=0;"))
ops.append(("vpack", "ll", "v", (), "L(Z,uint64_t,0) = A; L(Z,uint64_t,1) = B;"))
ops.append(("vswiz", "vv", "v", (), "for (int i=0; i<16; i++) L(Z,uint8_t,i) = "
    "L(B,uint8_t,i)<16 ? L(A,uint8_t,L(B,uint8_t,i)) : 0;"))
for w, k in ((32, "s"), (64, "d")):
    t = F[w]
    n = 128 // w
    for o, c in dict(add="x+y", sub="x-y", mul="x*y", div="x/y", min=f"minm{k}(x,y)",
                     max=f"maxm{k}(x,y)", pmin="y<x?y:x", pmax="x<y?y:x").items():
        lanes(f"vf{o}{w}", w, t, c)
    for o, c in dict(eq="==", ne="!=", lt="<", le="<=").items():
        lanes(f"vf{o}{w}", w, t, f"-(x{c}y)", rt=S[w])
    for o, c in dict(sqrt="sqrt", floor="floor", ceil="ceil", trunc="trunc", rint="rint").items():
        lanes(f"vf{o}{w}", w, t, f"{c}(x)", "v")
        name = dict(sqrt="sqrt", floor="floor", ceil="ceil", trunc="ftrunc", rint="rint")[o]
        ops.append((name, k, k, (), f"Z = {c}(A);"))
    lanes(f"vfabs{w}", w, U[w], f"x<<1>>1", "v")
    lanes(f"vfneg{w}", w, U[w], f"x^((uint64_t)1<<{w-1})", "v")
    ops.append((f"vsplat{k}", k, "v", (), f"for (int i=0; i<{n}; i++) L(Z,{t},i) = A;"))
    for i in range(n):
        ops.append((f"vins{k}", "v" + k, "v", (i,), f"Z = A; L(Z,{t},{i}) = B;"))
        ops.append((f"vget{w}", "v", k, (i,), f"Z = L(A,{t},{i});"))
    ops.append(("fmin", k + k, k, (), f"Z = minm{k}(A,B);"))
    ops.append(("fmax", k + k, k, (), f"Z = maxm{k}(A,B);"))
    ops.append(("fabs", k, k, (), "Z = fabs(A);"))
    ops.append(("fcopysign", k + k, k, (), "Z = copysign(A,B);"))
    for g, i, T, lo, hi in (("s", "w", "int32_t", "-0x1p31", "0x1p31"), ("s", "l", "int64_t", "-0x1p63", "0x1p63"),
                            ("u", "w", "uint32_t", "0", "0x1p32"), ("u", "l", "uint64_t", "0", "0x1p64")):
        m = f"({T})({'-1' if g == 'u' else '~((uint64_t)1<<%d)' % (31 if i == 'w' else 63)})"
        ops.append((f"{k}to{g}is", k, i, (), f"Z = A!=A ? 0 : A>={hi} ? {m} : A<={lo} ? ({T}){lo} : ({T})A;"))
lanes("vswtofs", 32, S[32], "x", "v", rt="float")
lanes("vuwtofs", 32, U[32], "x", "v", rt="float")
for g, T in (("s", S[32]), ("u", U[32])):
    lo, hi, m = ("-0x1p31", "0x1p31", "0x7fffffff") if g == "s" else ("0", "0x1p32", "-1")
    sat = f"x!=x ? 0 : x>={hi} ? ({T}){m} : x<={lo} ? ({T}){lo} : ({T})x"
    ops.append((f"v{g}wtofd", "v", "v", (), f"for (int i=0; i<2; i++) L(Z,double,i) = L(A,{T},i);"))
    lanes(f"vsto{g}is", 32, "float", sat, "v", rt=T)
    ops.append((f"vdto{g}is", "v", "v", (), "memset(&Z,0,16); for (int i=0; i<2; i++) { "
        f"double x=L(A,double,i); L(Z,{T},i) = {sat}; }}"))
ops.append(("vexts", "v", "v", (), "for (int i=0; i<2; i++) L(Z,double,i) = L(A,float,i);"))
ops.append(("vtruncd", "v", "v", (), "memset(&Z,0,16); for (int i=0; i<2; i++) L(Z,float,i) = L(A,double,i);"))

# shuffles: every pattern the back end knows, and some it does not
def rep(w, l):
    n = w // 8
    return [x*n+j for x in l for j in range(n)]
masks = [list(range(16)), list(range(16, 32))]
for w in (8, 16, 32, 64):
    n = 128 // w
    for a, b in ((0, n), (n, 0), (0, 0)):
        for h in (0, n//2):
            masks.append(rep(w, [x for i in range(n//2) for x in (a+h+i, b+h+i)]))
    masks.append(rep(w, [n-1-i for i in range(n)]))
    masks += [rep(w, [i]*n) for i in (0, 1, n-1, n+1)]
    masks += [rep(w, [random.randrange(2*n) for _ in range(n)]) for _ in range(12)]
    masks += [rep(w, [random.randrange(n) for _ in range(n)]) for _ in range(6)]
    masks += [rep(w, [i + n*random.randrange(2) for i in range(n)]) for _ in range(4)]
masks += [[(d+i) % 32 for i in range(16)] for d in range(32)]
masks += [[(d+i) % 16 for i in range(16)] for d in range(16)]
masks += [rep(16, [3, 1, 0, 2, 4, 5, 6, 7]), rep(16, [0, 1, 2, 3, 6, 6, 4, 5])]
masks += [rep(32, [random.randrange(4), random.randrange(4), 4+random.randrange(4), 4+random.randrange(4)]) for _ in range(4)]
for m in masks:
    lo, hi = (int.from_bytes(bytes(m[i:i+8]), "little") for i in (0, 8))
    ops.append(("vshuf", "vv", "v", (lo, hi), "static const uint8_t m[16] = {%s}; for (int i=0; i<16; i++) "
        "L(Z,uint8_t,i) = m[i]<16 ? L(A,uint8_t,m[i]) : L(B,uint8_t,m[i]-16);" % ",".join(map(str, m))))

def spl(w, v):
    v &= (1 << w) - 1
    r = 0
    for i in range(0, 64, w):
        r |= v << i
    return (r, r)
vals = [(0, 0), (FF, FF), (0, FF), (0x0706050403020100, 0x0f0e0d0c0b0a0908),
        (0xffffffff, 0xffffffff), (0x8000000000000000, 0), (0xdf5f4f3f801007ff, 0x8081017f00ff10e0)]
for w in (8, 16, 32, 64):
    vals += [spl(w, 1), spl(w, 1 << (w-1)), spl(w, (1 << (w-1)) - 1), spl(w, (1 << (w-1)) + 1)]
import struct
fv = [0.0, -0.0, 1.5, -2.5, 0.5, float("inf"), float("-inf"), float("nan"), 2.0**31, -2.0**31, 2.0**32, 2.0**63,
      -2.0**63, 2.0**64, 4294967295.0, 2147483647.0, 16777217.0, 1e-40, 1e300, -3.7, 4294967040.0, 1e10]
def bitsf(x):
    try:
        return struct.unpack("<I", struct.pack("<f", x))[0]
    except OverflowError:
        return 0x7f800000
def bitsd(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]
for i in range(len(fv)):
    a, b, c, d = (fv[(i+j) % len(fv)] for j in (0, 1, 5, 9))
    vals += [(bitsf(a) | bitsf(b) << 32, bitsf(c) | bitsf(d) << 32), (bitsd(a), bitsd(c))]
vals += [(random.getrandbits(64), random.getrandbits(64)) for _ in range(6)]
for _ in range(4):
    v = random.getrandbits(128)
    vals.append((v & FF, v >> 64))

sint = lambda v: v - (1 << 64) if v >> 63 else v
CT = dict(v="V", w="uint32_t", l="uint64_t", s="float", d="double")
consts = [vals[i] for i in (0, 1, 3, 6, 9, 12, 16, 21, 23, 29, 40, 41, 52, 63, -1)]
def con(k, v):
    if k == "v":
        return f"v_{sint(v[0])}_{sint(v[1])}"
    return str(v[0] & 0xffffffff if k in "ws" else sint(v[0]))

ssa, c, main = [], [], []
for n, (op, args, res, imm, body) in enumerate(ops):
    ty = [CT[a] for a in args]
    c.append(f"static {CT[res]} r{n}({', '.join(f'{t} {x}' for t, x in zip(ty, 'AB'))}) {{ {CT[res]} Z; {body} return Z; }}")
    tail = "".join(f", {sint(v)}" for v in imm)
    forms = [("", "%a, %b" if len(args) == 2 else "%a", "A, B" if len(args) == 2 else "A", 0)]
    if len(args) == 2:
        if args[0] == args[1]:
            forms.append(("s", "%b, %a", "B, A", 0))
            forms.append(("t", "%a, %a", "A, A", 0))
        if not imm or op == "vshuf":
            few = consts if op != "vshuf" else consts[:1]
            for j, v in enumerate(few):
                forms.append((f"k{j}", f"%a, {con(args[1], v)}", "A, K", (args[1], v)))
                forms.append((f"q{j}", f"{con(args[0], v)}, %b", "K, B", (args[0], v)))
    else:
        for j, v in enumerate(consts[:4]):
            forms.append((f"k{j}", con(args[0], v), "K", (args[0], v)))
    for tag, a, ca, k in forms:
        f = f"f{n}{tag}"
        ps = ", ".join(f"{t} %{x}" for t, x in zip(args, "ab"))
        ssa.append(f"export function {res} ${f}({ps}) {{\n@s\n\t%r ={res} {op} {a}{tail}\n\tret %r\n}}")
        proto = f"{CT[res]} {f}({', '.join(ty)});"
        c.append(proto)
        kd = ""
        if k:
            kd = f"V K0 = {{{k[1][0]}u, {k[1][1]}u}}; {CT[k[0]]} K; memcpy(&K, &K0, sizeof K); "
        call = "A, B" if len(args) == 2 else "A"
        same = "same" + (res if res in "sd" else "f" if ("float" in body and "rt" not in body) else "x")
        same = "samebits" if res in "wl" else "sames" if res == "s" else "samed" if res == "d" else \
            "samevs" if op.startswith("vf") and op.endswith("32") or op == "vtruncd" else \
            "samevd" if op.startswith("vf") and op.endswith("64") or op == "vexts" else "samebits"
        cmpop = op[2:4]
        if op.startswith("vf") and cmpop in ("eq", "ne", "lt", "le", "ab"):
            same = "samebits"
        loop = "for (int j=0; j<NV; j++) " if len(args) == 2 else ""
        dec = f"{ty[0]} A; memcpy(&A, &in[i], sizeof A); "
        if len(args) == 2:
            dec += f"{ty[1]} B; memcpy(&B, &in[j], sizeof B); "
        main.append(f"static void t{f}(void) {{ {kd}for (int i=0; i<NV; i++) {loop}{{ {dec}"
            f"{CT[res]} x={f}({call}), y=r{n}({ca}); if (!{same}(&x,&y,sizeof x)) "
            f"{{ bad(\"{op} {a}{tail}\", &in[i], {'&in[j]' if len(args) == 2 else '0'}, &x, &y, sizeof x); return; }} }} }}")
PRE = """#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <math.h>
typedef uint64_t V __attribute__((vector_size(16)));
#define L(v, t, i) (((t __attribute__((may_alias)) *)&(v))[i])
#define CLAMP(x, l, h) ({ int64_t z=(x); z<(l) ? (l) : z>(h) ? (h) : z; })
#define MINMAX(k, t) \\
 static t minm##k(t x, t y) { return x!=x||y!=y ? NAN : x==y ? (signbit(x)?x:y) : x<y?x:y; } \\
 static t maxm##k(t x, t y) { return x!=x||y!=y ? NAN : x==y ? (signbit(x)?y:x) : x>y?x:y; }
MINMAX(s, float) MINMAX(d, double)
static int samebits(void *a, void *b, int n) { return memcmp(a,b,n)==0; }
#define SAME(name, t) static int name(void *a, void *b, int n) { t *x=a, *y=b; \\
 for (unsigned i=0; i<n/sizeof(t); i++) if (memcmp(&x[i],&y[i],sizeof(t)) && !(x[i]!=x[i] && y[i]!=y[i])) return 0; return 1; }
SAME(sames, float) SAME(samed, double) SAME(samevs, float) SAME(samevd, double)
static int nbad;
static void hex(char *s, void *p, int n) { printf("  %s ", s); while (n--) printf("%02x", ((uint8_t*)p)[n]); puts(""); }
static void bad(char *s, void *a, void *b, void *x, void *y, int n) {
 if (nbad++ < 25) { puts(s); hex("a   ", a, 16); if (b) hex("b   ", b, 16); hex("got ", x, n); hex("want", y, n); } }
"""
nv = "static const V in[] = {%s};\nenum { NV = sizeof in/sizeof in[0] };\n" % ",".join(f"{{{a}u,{b}u}}" for a, b in vals)
with tempfile.TemporaryDirectory() as d:
    p = lambda x: os.path.join(d, x)
    open(p("t.ssa"), "w").write("\n".join(ssa) + "\n")
    calls = "\n".join(f"t{m.split('static void t')[1].split('(')[0]}();" for m in main)
    open(p("t.c"), "w").write(PRE + nv + "\n".join(c) + "\n" + "\n".join(main) +
        "\nint main(void) {\n" + calls + "\nif (nbad) printf(\"%d failed\\n\", nbad); return nbad!=0; }\n")
    qbe = [os.environ.get("QBE", os.path.join(here, "..", "qbe"))]
    cc, run = ["cc", "-w"], []
    if target == "arm64":
        qbe += ["-t", "arm64"]
        cc, run = ["aarch64-linux-gnu-gcc", "-static", "-w"], ["qemu-aarch64"]
    keep = os.environ.get("KEEP")
    asm = "t.s"
    if os.environ.get("OBJ"):
        qbe, asm = qbe + ["-c"], "t.o"
    if keep: shutil.copy(p("t.ssa"), keep)
    subprocess.check_call(qbe + ["-o", p(asm), p("t.ssa")], timeout=60)
    if keep:
        for x in (asm, "t.ssa", "t.c"):
            shutil.copy(p(x), keep)
    subprocess.check_call(cc + ["-O0", "-o", p("t"), p("t.c"), p(asm), "-lm"], timeout=300)
    r = subprocess.run(run + [p("t")], timeout=300).returncode
print(f"{len(ops)} operations, {len(main)} functions, {len(vals)} vectors: " + ("ok" if r == 0 else "FAILED"))
sys.exit(r)
