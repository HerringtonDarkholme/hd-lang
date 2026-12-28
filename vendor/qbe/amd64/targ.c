#include "all.h"

Amd64Op amd64_op[NOp] = {
#define O(op, t, x) [O##op] =
#define X(nm, zf, lf) { nm, zf, lf, },
	#include "../ops.h"
};

static int
amd64_memargs(int op)
{
	return amd64_op[op].nmem;
}

static int
amd64_tied(int op)
{
	switch (op) {
	case Omul: case Oand: case Oor: case Oxor:
	case Ovand: case Ovor: case Ovxor:
	case Oveq8: case Oveq32: case Oveq64:
	case Ovminu8: case Ovminu32:
	case Ovadd8: case Ovaddus8: case Ovadd64:
	case Ovmul16: case Ovdot:
		return 1;
	case Osub: case Odiv: case Oneg:
	case Osar: case Oshr: case Oshl: case Orotl: case Orotr:
	case Ovsub8: case Ovsubus8: case Ovpshufb: case Ovgts8:
	case Ovshr16: case Ovshl16: case Ovshr32: case Ovshr64:
		return 2;
	}
	return 0;
}

#define AMD64_COMMON \
	.gpr0 = RAX, \
	.ngpr = NGPR, \
	.fpr0 = XMM0, \
	.nfpr = NFPR, \
	.rglob = BIT(RBP) | BIT(RSP) | BIT(R15), \
	.nrglob = 3, \
	.memargs = amd64_memargs, \
	.legal = amd64_legal, \
	.tied = amd64_tied, \
	.abi0 = elimsb, \
	.isel = amd64_isel, \
	.cansel = 1, \
	.obj = 1,

Target T_amd64_sysv = {
	.name = "amd64_sysv",
	.emitfin = elf_emitfin,
	.asloc = ".L",
	.abi1 = amd64_sysv_abi,
	.rsave = amd64_sysv_rsave,
	.nrsave = {NGPS_SYSV, NFPS},
	.retregs = amd64_sysv_retregs,
	.argregs = amd64_sysv_argregs,
	.emitfn = amd64_sysv_emitfn,
	AMD64_COMMON
};

Target T_amd64_apple = {
	.name = "amd64_apple",
	.apple = 1,
	.emitfin = macho_emitfin,
	.asloc = "L",
	.assym = "_",
	.abi1 = amd64_sysv_abi,
	.rsave = amd64_sysv_rsave,
	.nrsave = {NGPS_SYSV, NFPS},
	.retregs = amd64_sysv_retregs,
	.argregs = amd64_sysv_argregs,
	.emitfn = amd64_sysv_emitfn,
	AMD64_COMMON
};

Target T_amd64_win = {
	.name = "amd64_win",
	.windows = 1,
	.emitfin = pe_emitfin,
	.asloc = "L",
	.abi1 = amd64_winabi_abi,
	.rsave = amd64_winabi_rsave,
	.nrsave = {NGPS_WIN, NFPS},
	.retregs = amd64_winabi_retregs,
	.argregs = amd64_winabi_argregs,
	.emitfn = amd64_winabi_emitfn,
	AMD64_COMMON
};
