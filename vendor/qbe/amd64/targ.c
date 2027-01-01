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
		return 1;
	case Osub: case Odiv: case Oneg: case Oxadc: case Oxsub: case Oxsbb:
	case Osar: case Oshr: case Oshl: case Orotl: case Orotr:
		return 2;
	}
	if (INRANGE(op, Oxxadd8, Oxxchg64))
		return 2;
	switch (amd64_vec[op].form) {
	case VArg2: case VShift: case VBytes: case VInsG:
		return optab[op].commutes ? 1 : 2;
	}
	return 0;
}

#define AMD64_COMMON \
	.gpr0 = RAX, \
	.ngpr = NGPR, \
	.fpr0 = XMM0, \
	.nfpr = NFPR, \
	.hreg = R15, \
	.rglob = BIT(RBP) | BIT(RSP) | BIT(R15), \
	.nrglob = 3, \
	.memargs = amd64_memargs, \
	.legal = amd64_legal, \
	.tied = amd64_tied, \
	.abi0 = elimsb, \
	.isel = amd64_isel, \
	.cansel = 1, \
	.obj = 1, \

Target T_amd64_sysv = {
	.name = "amd64_sysv",
	.emitfin = elf_emitfin,
	.asloc = ".L",
	.abi1 = amd64_sysv_abi,
	.rsave = amd64_sysv_rsave,
	.nrsave = {NGPS_SYSV, NFPS},
	.rclob = amd64_sysv_rclob,
	.nclr = NCLR_SYSV,
	.retregs = amd64_retregs,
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
	.rclob = amd64_sysv_rclob,
	.nclr = NCLR_SYSV,
	.retregs = amd64_retregs,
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
	.rclob = amd64_winabi_rclob,
	.nclr = NCLR_WIN,
	.retregs = amd64_retregs,
	.argregs = amd64_winabi_argregs,
	.emitfn = amd64_winabi_emitfn,
	AMD64_COMMON
};
