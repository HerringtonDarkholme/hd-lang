/* The SSE instructions of the vector operations, one row an operation
 * that is one instruction (the others are taken apart by amd64_legal()).
 *
 * ROW(op, name, form, prefix, map, opcode, opcode 2, extension, immediate)
 *
 * prefix: P0 none, P66, PF3, PF2; PS and PD stand for an operation on
 *         floats, whose prefix and the end of whose name follow the class
 *         (addps, addss; addpd, addsd)
 * map:    1 is 0F, 2 is 0F38, 3 is 0F3A
 * immediate: a byte, NI for none, II for the instruction's own
 * opcode 2 and extension: of a shift by an immediate, "0F op2 /ext ib"
 */
#define RR2(op, name, opc)  ROW(op, name, FArg2, P66, 1, opc, 0, 0, NI)
#define RR38(op, name, opc) ROW(op, name, FArg2, P66, 2, opc, 0, 0, NI)
#define R1(op, name, opc)   ROW(op, name, FArg1, P66, 2, opc, 0, 0, NI)
#define RSH(op, name, opc, opc2, ext) \
	ROW(op, name, FShift, P66, 1, opc, opc2, ext, NI)
#define RFP(op, name, opc) \
	ROW(op##32, name, FArg2, PS, 1, opc, 0, 0, NI) \
	ROW(op##64, name, FArg2, PD, 1, opc, 0, 0, NI)
#define RCMP(op, cc) \
	ROW(op##32, "cmp", FArg2, PS, 1, 0xC2, 0, 0, cc) \
	ROW(op##64, "cmp", FArg2, PD, 1, 0xC2, 0, 0, cc)
#define RRND(op, mode) \
	ROW(op##32, "round", FArg1, PS, 3, 0x08, 0, 0, mode) \
	ROW(op##64, "round", FArg1, PD, 3, 0x09, 0, 0, mode)

RR2(vand, "pand", 0xDB)
RR2(vor, "por", 0xEB)
RR2(vxor, "pxor", 0xEF)
RR2(xpandn, "pandn", 0xDF)
RR2(vadd8, "paddb", 0xFC)
RR2(vadd16, "paddw", 0xFD)
RR2(vadd32, "paddd", 0xFE)
RR2(vadd64, "paddq", 0xD4)
RR2(vsub8, "psubb", 0xF8)
RR2(vsub16, "psubw", 0xF9)
RR2(vsub32, "psubd", 0xFA)
RR2(vsub64, "psubq", 0xFB)
RR2(vaddss8, "paddsb", 0xEC)
RR2(vaddss16, "paddsw", 0xED)
RR2(vaddus8, "paddusb", 0xDC)
RR2(vaddus16, "paddusw", 0xDD)
RR2(vsubss8, "psubsb", 0xE8)
RR2(vsubss16, "psubsw", 0xE9)
RR2(vsubus8, "psubusb", 0xD8)
RR2(vsubus16, "psubusw", 0xD9)
RR38(vmins8, "pminsb", 0x38)
RR2(vmins16, "pminsw", 0xEA)
RR38(vmins32, "pminsd", 0x39)
RR2(vminu8, "pminub", 0xDA)
RR38(vminu16, "pminuw", 0x3A)
RR38(vminu32, "pminud", 0x3B)
RR38(vmaxs8, "pmaxsb", 0x3C)
RR2(vmaxs16, "pmaxsw", 0xEE)
RR38(vmaxs32, "pmaxsd", 0x3D)
RR2(vmaxu8, "pmaxub", 0xDE)
RR38(vmaxu16, "pmaxuw", 0x3E)
RR38(vmaxu32, "pmaxud", 0x3F)
RR2(vavgu8, "pavgb", 0xE0)
RR2(vavgu16, "pavgw", 0xE3)
RR2(vmul16, "pmullw", 0xD5)
RR38(vmul32, "pmulld", 0x40)
RR2(xpmulhw, "pmulhw", 0xE5)
RR2(xpmulhuw, "pmulhuw", 0xE4)
RR38(xpmuldq, "pmuldq", 0x28)
RR2(xpmuludq, "pmuludq", 0xF4)
RR38(xpmaddubsw, "pmaddubsw", 0x04)
RR38(xpmulhrsw, "pmulhrsw", 0x0B)
RR2(vdot16, "pmaddwd", 0xF5)
R1(vabs8, "pabsb", 0x1C)
R1(vabs16, "pabsw", 0x1D)
R1(vabs32, "pabsd", 0x1E)
RR2(veq8, "pcmpeqb", 0x74)
RR2(veq16, "pcmpeqw", 0x75)
RR2(veq32, "pcmpeqd", 0x76)
RR38(veq64, "pcmpeqq", 0x29)
RR2(vgts8, "pcmpgtb", 0x64)
RR2(vgts16, "pcmpgtw", 0x65)
RR2(vgts32, "pcmpgtd", 0x66)
RR38(vgts64, "pcmpgtq", 0x37)
RSH(vshl16, "psllw", 0xF1, 0x71, 6)
RSH(vshl32, "pslld", 0xF2, 0x72, 6)
RSH(vshl64, "psllq", 0xF3, 0x73, 6)
RSH(vshr16, "psrlw", 0xD1, 0x71, 2)
RSH(vshr32, "psrld", 0xD2, 0x72, 2)
RSH(vshr64, "psrlq", 0xD3, 0x73, 2)
RSH(vsar16, "psraw", 0xE1, 0x71, 4)
RSH(vsar32, "psrad", 0xE2, 0x72, 4)

RR38(xpshufb, "pshufb", 0x00)
RR2(xpunpcklbw, "punpcklbw", 0x60)
RR2(xpunpcklwd, "punpcklwd", 0x61)
RR2(xpunpckldq, "punpckldq", 0x62)
RR2(xpunpcklqdq, "punpcklqdq", 0x6C)
RR2(xpunpckhbw, "punpckhbw", 0x68)
RR2(xpunpckhwd, "punpckhwd", 0x69)
RR2(xpunpckhdq, "punpckhdq", 0x6A)
RR2(xpunpckhqdq, "punpckhqdq", 0x6D)
RR2(vnars16, "packsswb", 0x63)
RR2(vnars32, "packssdw", 0x6B)
RR2(vnaru16, "packuswb", 0x67)
RR38(vnaru32, "packusdw", 0x2B)
R1(vextls8, "pmovsxbw", 0x20)
R1(vextls16, "pmovsxwd", 0x23)
R1(vextls32, "pmovsxdq", 0x25)
R1(vextlu8, "pmovzxbw", 0x30)
R1(vextlu16, "pmovzxwd", 0x33)
R1(vextlu32, "pmovzxdq", 0x35)
ROW(xpalignr, "palignr", FArg2, P66, 3, 0x0F, 0, 0, II)
ROW(xpblendw, "pblendw", FArg2, P66, 3, 0x0E, 0, 0, II)
ROW(xshufps, "shufps", FArg2, P0, 1, 0xC6, 0, 0, II)
ROW(xpshufd, "pshufd", FArg1, P66, 1, 0x70, 0, 0, II)
ROW(xpshuflw, "pshuflw", FArg1, PF2, 1, 0x70, 0, 0, II)
ROW(xpshufhw, "pshufhw", FArg1, PF3, 1, 0x70, 0, 0, II)
ROW(xpsrldq, "psrldq", FBytes, P66, 1, 0, 0x73, 3, II)
ROW(xpslldq, "pslldq", FBytes, P66, 1, 0, 0x73, 7, II)

ROW(xmovd, "movd", FFromG, P66, 1, 0x6E, 0, 0, NI)
ROW(xmovq, "movq", FFromG, P66, 1, 0x6E, 0, 0, NI)
ROW(vins8, "pinsrb", FInsG, P66, 3, 0x20, 0, 0, II)
ROW(vins16, "pinsrw", FInsG, P66, 1, 0xC4, 0, 0, II)
ROW(vins32, "pinsrd", FInsG, P66, 3, 0x22, 0, 0, II)
ROW(vins64, "pinsrq", FInsG, P66, 3, 0x22, 0, 0, II)
ROW(vinss, "insertps", FArg2, P66, 3, 0x21, 0, 0, II) /* the lane in 5:4 */
ROW(vget8u, "pextrb", FToRm, P66, 3, 0x14, 0, 0, II)
ROW(vget16u, "pextrw", FToG, P66, 1, 0xC5, 0, 0, II)
ROW(vget32, "pextrd", FToRm, P66, 3, 0x16, 0, 0, II) /* lane 0 is movd */
ROW(vget64, "pextrq", FToRm, P66, 3, 0x16, 0, 0, II) /* lane 0 is movq */
ROW(vmask8, "pmovmskb", FToG, P66, 1, 0xD7, 0, 0, NI)
ROW(vmask32, "movmskps", FToG, P0, 1, 0x50, 0, 0, NI)
ROW(vmask64, "movmskpd", FToG, P66, 1, 0x50, 0, 0, NI)

RFP(vfadd, "add", 0x58)
RFP(vfsub, "sub", 0x5C)
RFP(vfmul, "mul", 0x59)
RFP(vfdiv, "div", 0x5E)
ROW(xminps, "min", FArg2, PS, 1, 0x5D, 0, 0, NI)
ROW(xminpd, "min", FArg2, PD, 1, 0x5D, 0, 0, NI)
ROW(xmaxps, "max", FArg2, PS, 1, 0x5F, 0, 0, NI)
ROW(xmaxpd, "max", FArg2, PD, 1, 0x5F, 0, 0, NI)
ROW(vfsqrt32, "sqrt", FArg1, PS, 1, 0x51, 0, 0, NI)
ROW(vfsqrt64, "sqrt", FArg1, PD, 1, 0x51, 0, 0, NI)
RCMP(vfeq, 0)
RCMP(vfne, 4)
RCMP(vflt, 1)
RCMP(vfle, 2)
ROW(xcmpunordps, "cmp", FArg2, PS, 1, 0xC2, 0, 0, 3)
ROW(xcmpunordpd, "cmp", FArg2, PD, 1, 0xC2, 0, 0, 3)
RRND(vfrint, 8)
RRND(vffloor, 9)
RRND(vfceil, 10)
RRND(vftrunc, 11)
ROW(vswtofs, "cvtdq2ps", FArg1, P0, 1, 0x5B, 0, 0, NI)
ROW(vswtofd, "cvtdq2pd", FArg1, PF3, 1, 0xE6, 0, 0, NI)
ROW(xcvttps2dq, "cvttps2dq", FArg1, PF3, 1, 0x5B, 0, 0, NI)
ROW(xcvttpd2dq, "cvttpd2dq", FArg1, P66, 1, 0xE6, 0, 0, NI)
ROW(vexts, "cvtps2pd", FArg1, P0, 1, 0x5A, 0, 0, NI)
ROW(vtruncd, "cvtpd2ps", FArg1, P66, 1, 0x5A, 0, 0, NI)

#undef RR2
#undef RR38
#undef R1
#undef RSH
#undef RFP
#undef RCMP
#undef RRND
#undef ROW
