#ifndef X /* amd64 */
	#define X(NMemArgs, SetsZeroFlag, LeavesFlags)
#endif

#ifndef V /* riscv64 */
	#define V(Imm)
#endif

#ifndef F
#define F(a,b,c,d,e,f,g,h,i,j)
#endif

/* the classes of the two arguments, for a result in w, l, s, d (and v) */
#define T5(a,b,c,d,v,e,f,g,h,w) {                                 \
	{[Kw]=K##a, [Kl]=K##b, [Ks]=K##c, [Kd]=K##d, [Kv]=K##v}, \
	{[Kw]=K##e, [Kl]=K##f, [Ks]=K##g, [Kd]=K##h, [Kv]=K##w}  \
}
#define T(a,b,c,d,e,f,g,h) {                                      \
	{[Kw]=K##a, [Kl]=K##b, [Ks]=K##c, [Kd]=K##d, [Kv]=Ke},   \
	{[Kw]=K##e, [Kl]=K##f, [Ks]=K##g, [Kd]=K##h, [Kv]=Ke}    \
}

/*********************/
/* PUBLIC OPERATIONS */
/*********************/

/*                                can fold                        */
/*                                | has identity                  */
/*                                | | identity value for arg[1]   */
/*                                | | | commutative               */
/*                                | | | | associative             */
/*                                | | | | | idempotent            */
/*                                | | | | | | c{eq,ne}[wl]        */
/*                                | | | | | | | c[us][gl][et][wl] */
/*                                | | | | | | | | value if = args */
/*                                | | | | | | | | | pinned        */
/* Arithmetic and Bits            v v v v v v v v v v             */
O(add,     T(w,l,s,d, w,l,s,d), F(1,1,0,1,1,0,0,0,0,0)) X(2,1,0) V(1)
O(sub,     T(w,l,s,d, w,l,s,d), F(1,1,0,0,0,0,0,0,0,0)) X(2,1,0) V(0)
O(neg,     T(w,l,s,d, x,x,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(1,1,0) V(0)
O(sqrt,    T(e,e,s,d, x,x,x,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(floor,   T(e,e,s,d, x,x,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(ceil,    T(e,e,s,d, x,x,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(ftrunc,  T(e,e,s,d, x,x,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(div,     T(w,l,s,d, w,l,s,d), F(1,1,1,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(rem,     T(w,l,e,e, w,l,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(udiv,    T(w,l,e,e, w,l,e,e), F(1,1,1,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(urem,    T(w,l,e,e, w,l,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(mul,     T(w,l,s,d, w,l,s,d), F(1,1,1,1,0,0,0,0,0,0)) X(2,0,0) V(0)
O(umulh,   T(e,l,e,e, e,l,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,0,0) V(0)
O(and,     T(w,l,e,e, w,l,e,e), F(1,0,0,1,1,1,0,0,0,0)) X(2,1,0) V(1)
O(or,      T(w,l,e,e, w,l,e,e), F(1,1,0,1,1,1,0,0,0,0)) X(2,1,0) V(1)
O(xor,     T(w,l,e,e, w,l,e,e), F(1,1,0,1,1,0,0,0,0,0)) X(2,1,0) V(1)
O(sar,     T(w,l,e,e, w,w,e,e), F(1,1,0,0,0,0,0,0,0,0)) X(1,0,0) V(1)
O(shr,     T(w,l,e,e, w,w,e,e), F(1,1,0,0,0,0,0,0,0,0)) X(1,0,0) V(1)
O(shl,     T(w,l,e,e, w,w,e,e), F(1,1,0,0,0,0,0,0,0,0)) X(1,0,0) V(1)
O(rotr,    T(w,l,e,e, w,w,e,e), F(1,1,0,0,0,0,0,0,0,0)) X(1,0,0) V(1)
O(tzcnt,   T(w,l,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(lzcnt,   T(w,l,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(popcnt,  T(w,l,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(bswap,   T(w,l,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)

/* Comparisons */
O(ceqw,    T(w,w,e,e, w,w,e,e), F(1,1,1,1,0,0,1,0,1,0)) X(0,1,0) V(0)
O(cnew,    T(w,w,e,e, w,w,e,e), F(1,1,0,1,0,0,1,0,0,0)) X(0,1,0) V(0)
O(csgew,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(csgtw,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(0)
O(cslew,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(csltw,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(1)
O(cugew,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(cugtw,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(0)
O(culew,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(cultw,   T(w,w,e,e, w,w,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(1)

O(ceql,    T(l,l,e,e, l,l,e,e), F(1,0,0,1,0,0,1,0,1,0)) X(0,1,0) V(0)
O(cnel,    T(l,l,e,e, l,l,e,e), F(1,0,0,1,0,0,1,0,0,0)) X(0,1,0) V(0)
O(csgel,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(csgtl,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(0)
O(cslel,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(csltl,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(1)
O(cugel,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(cugtl,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(0)
O(culel,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,1,0)) X(0,1,0) V(0)
O(cultl,   T(l,l,e,e, l,l,e,e), F(1,0,0,0,0,0,0,1,0,0)) X(0,1,0) V(1)

O(ceqs,    T(s,s,e,e, s,s,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cges,    T(s,s,e,e, s,s,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cgts,    T(s,s,e,e, s,s,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cles,    T(s,s,e,e, s,s,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(clts,    T(s,s,e,e, s,s,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cnes,    T(s,s,e,e, s,s,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cos,     T(s,s,e,e, s,s,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cuos,    T(s,s,e,e, s,s,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)

O(ceqd,    T(d,d,e,e, d,d,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cged,    T(d,d,e,e, d,d,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cgtd,    T(d,d,e,e, d,d,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cled,    T(d,d,e,e, d,d,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cltd,    T(d,d,e,e, d,d,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cned,    T(d,d,e,e, d,d,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cod,     T(d,d,e,e, d,d,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)
O(cuod,    T(d,d,e,e, d,d,e,e), F(1,0,0,1,0,0,0,0,0,0)) X(0,1,0) V(0)

/* Memory */
O(storeb,  T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storeh,  T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storew,  T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storel,  T(l,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(stores,  T(s,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(stored,  T(d,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storev,  T(v,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)

O(loadsb,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loadub,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loadsh,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loaduh,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loadsw,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loaduw,  T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(load,    T5(m,m,m,m,m, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storevh, T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(storevw, T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loadvuh, T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)
O(loadvuw, T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)

/* Extensions and Truncations */
O(extsb,   T(w,w,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(extub,   T(w,w,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(extsh,   T(w,w,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(extuh,   T(w,w,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(extsw,   T(e,w,e,e, e,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(extuw,   T(e,w,e,e, e,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

O(exts,    T(e,e,e,s, e,e,e,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(truncd,  T(e,e,d,e, e,e,x,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(stosi,   T(s,s,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(stoui,   T(s,s,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(dtosi,   T(d,d,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(dtoui,   T(d,d,e,e, x,x,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(swtof,   T(e,e,w,w, e,e,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(uwtof,   T(e,e,w,w, e,e,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(sltof,   T(e,e,l,l, e,e,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(ultof,   T(e,e,l,l, e,e,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(cast,    T(s,d,w,l, x,x,x,x), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

/* hd additions */
O(rint,    T(e,e,s,d, e,e,x,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(rotl,    T(w,l,e,e, w,w,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(truncl,  T(w,e,e,e, x,e,e,e), F(1,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(smulh,   T(e,l,e,e, e,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(heap,    T(e,x,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

O(fabs,    T(e,e,s,d, e,e,x,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(fcopysign,T(e,e,s,d, e,e,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
/* a NaN if either is one, and -0 is less than +0 */
O(fmin,    T(e,e,s,d, e,e,s,d), F(0,0,0,1,0,0,0,0,0,0)) X(0,0,1) V(0)
O(fmax,    T(e,e,s,d, e,e,s,d), F(0,0,0,1,0,0,0,0,0,0)) X(0,0,1) V(0)
/* {s,d}to{si,ui} that clamp to the integer's range; a NaN gives 0 */
O(stosis,  T(s,s,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(stouis,  T(s,s,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(dtosis,  T(d,d,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(dtouis,  T(d,d,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)

/* Vectors (doc/vec.txt): 16 bytes, the lanes little endian. The number
 * in a name is the lanes' width in bits; s and u before it are signed
 * and unsigned. VV..VI give the arguments: two vectors, one, a vector
 * and a w; W, L, S and D stand for scalars. */
#define VOP(op, a, b, comm) \
	O(op, T5(e,e,e,e,a, e,e,e,e,b), F(0,0,0,comm,0,0,0,0,0,0)) X(0,0,1) V(0)
#define VV(op, comm) VOP(op, v, v, comm)
#define V1(op)       VOP(op, v, x, 0)
#define VSH(op)      VOP(op, v, w, 0)
#define V3(m, op, c)  m(op##8, c) m(op##16, c) m(op##32, c)
#define V4(m, op, c)  V3(m, op, c) m(op##64, c)
#define VF(m, op, c)  m(op##32, c) m(op##64, c)
#define V1_(op, _)   V1(op)
#define VSH_(op, _)  VSH(op)

VV(vand, 1) VV(vor, 1) VV(vxor, 1)
VV(vandn, 0) /* a & ~b */
V4(VV, vadd, 1) V4(VV, vsub, 0)
VV(vmul16, 1) VV(vmul32, 1) VV(vmul64, 1)
VV(vaddss8, 1) VV(vaddss16, 1) VV(vaddus8, 1) VV(vaddus16, 1)
VV(vsubss8, 0) VV(vsubss16, 0) VV(vsubus8, 0) VV(vsubus16, 0)
V3(VV, vmins, 1) V3(VV, vminu, 1) V3(VV, vmaxs, 1) V3(VV, vmaxu, 1)
VV(vavgu8, 1) VV(vavgu16, 1)
V4(V1_, vabs, 0)
V1(vpopcnt8)
V4(VSH_, vshl, 0) V4(VSH_, vsar, 0) V4(VSH_, vshr, 0) /* the count wraps */

/* all ones where it holds */
V4(VV, veq, 1) V4(VV, vgts, 0) V4(VV, vges, 0) V3(VV, vgtu, 0) V3(VV, vgeu, 0)

/* lanes of this width to twice it, from the low or the high half */
V3(V1_, vextls, 0) V3(V1_, vexths, 0) V3(V1_, vextlu, 0) V3(V1_, vexthu, 0)
V3(VV, vmulls, 1) V3(VV, vmulhs, 1) V3(VV, vmullu, 1) V3(VV, vmulhu, 1)
V1(vpairs8) V1(vpairs16) V1(vpairu8) V1(vpairu16) /* neighbours added */
VV(vdot16, 1) VV(vmulq15, 1)
/* signed lanes of this width to half it, clamped to the s or u range */
VV(vnars16, 0) VV(vnars32, 0) VV(vnaru16, 0) VV(vnaru32, 0)

VOP(vpack, l, l, 0) /* the low, then the high 64 bits */
VOP(vsplat8, w, x, 0) VOP(vsplat16, w, x, 0) VOP(vsplat32, w, x, 0)
VOP(vsplat64, l, x, 0) VOP(vsplats, s, x, 0) VOP(vsplatd, d, x, 0)
VV(vswiz, 0) /* bytes of a at the indices b, 0 past 15 */

/* these take constants after the arguments: a lane, or 16 byte indices */
VV(vshuf, 0)
VOP(vins8, v, w, 0) VOP(vins16, v, w, 0) VOP(vins32, v, w, 0)
VOP(vins64, v, l, 0) VOP(vinss, v, s, 0) VOP(vinsd, v, d, 0)
O(vget8s,  T(v,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(vget8u,  T(v,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(vget16s, T(v,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(vget16u, T(v,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(vget32,  T(v,e,v,e, x,e,x,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(vget64,  T(e,v,e,v, e,x,e,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

/* a vector to a w: the lanes' top bits, any bit set, no lane zero */
#define VW(op, _) O(op, T(v,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
V4(VW, vmask, 0) VW(vany, 0) V4(VW, vall, 0)

/* floats; fpmin is b < a ? b : a, and fpmax a < b ? b : a */
VF(VV, vfadd, 1) VF(VV, vfsub, 0) VF(VV, vfmul, 1) VF(VV, vfdiv, 0)
VF(VV, vfmin, 1) VF(VV, vfmax, 1) VF(VV, vfpmin, 0) VF(VV, vfpmax, 0)
VF(V1_, vfabs, 0) VF(V1_, vfneg, 0) VF(V1_, vfsqrt, 0)
VF(V1_, vffloor, 0) VF(V1_, vfceil, 0) VF(V1_, vftrunc, 0) VF(V1_, vfrint, 0)
VF(VV, vfeq, 1) VF(VV, vfne, 1) VF(VV, vflt, 0) VF(VV, vfle, 0)
V1(vswtofs) V1(vuwtofs) V1(vswtofd) V1(vuwtofd) /* to d, the low lanes */
V1(vstosis) V1(vstouis) V1(vdtosis) V1(vdtouis) /* clamped; from d, 0 high */
V1(vexts) V1(vtruncd) /* the low lanes, to low lanes and 0 */

/* Atomics, sequentially consistent: the number is the width in memory,
 * of the low bits of the value; what was there comes back with 0 above.
 * atcasN takes what it expects, the new value and the address. */
#define A3(m, op)     m(op##8, w, l) m(op##16, w, l) m(op##32, w, l)
#define A4(m, op)     A3(m, op) m(op##64, e, l)
#define AT(op, a, b)  O(op, T(a,b,e,e, m,m,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
#define AL(op, a, b)  O(op, T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
#define AS(op, a, b)  O(op, T(w,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
A3(AL, atload) O(atload64, T(e,m,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
A3(AS, atstore) O(atstore64, T(l,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
A4(AT, atadd) A4(AT, atsub) A4(AT, atand) A4(AT, ator) A4(AT, atxor)
A4(AT, atswap) A4(AT, atcas)

/* Further results of a function: retval gives one more before a ret, and
 * result takes one more after a call, in the same order. */
O(retval,  T5(w,l,s,d,v, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(result,  T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)

/* Stack Allocation */
O(alloc4,  T(e,l,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(alloc8,  T(e,l,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(alloc16, T(e,l,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)

/* Variadic Function Helpers */
O(vaarg,   T(m,m,m,m, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(vastart, T(m,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)

O(copy,    T5(w,l,s,d,v, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

/* Debug */
O(dbgloc,  T(w,e,e,e, w,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,1) V(0)

/* hd: what a body has on the program's stack, see slots.c */
O(frame,   T(x,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(slot,    T(e,w,e,e, e,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

/****************************************/
/* INTERNAL OPERATIONS (keep nop first) */
/****************************************/

/* Miscellaneous and Architecture-Specific Operations */
O(nop,     T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(lea,     T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(2,1,0) V(0)
O(addr,    T(m,m,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(blit0,   T(m,e,e,e, m,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,1,0) V(0)
O(blit1,   T(w,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,1,0) V(0)
O(atnew,   T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0) /* before atcas */
A4(AT, xxadd) A4(AT, xxchg) A4(AT, xcas)
O(sel0,    T(w,e,e,e, x,e,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(sel1,    T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(swap,    T5(w,l,s,d,v, w,l,s,d,v), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(sign,    T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(salloc,  T(e,l,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xidiv,   T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(xandn,   T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0) /* ~a & b */
O(xblsr,   T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0) /* a & (a-1) */
O(xadc,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0) /* a + b + the carry flag */
O(xsub,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(2,1,0) V(0) /* a - b, and a < b in the carry flag */
O(xsbb,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,1,0) V(0) /* a - b - the carry flag */
O(xdiv,    T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(ximul,   T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(xmul,    T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,0,0) V(0)
O(xcmp,    T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(1,1,0) V(0)
O(xtest,   T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(1,1,0) V(0)
O(acmp,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(acmpsx,  T(e,l,e,e, e,w,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(acmn,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(atst,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(afcmp,   T(e,e,s,d, e,e,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
/* arm64 shifted-register ALU: arg[0] op (arg[1] shift imm), imm = (stype<<6)|sh */
O(aadd,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(asub,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(aand,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(aor,     T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(axor,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(abic,    T(w,l,e,e, w,l,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(reqz,    T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(rnez,    T(w,l,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)

/* amd64 vectors: what the legal pass (amd64/vec.c) expands the above to */
VV(xpandn, 0) VV(xpmulhw, 1) VV(xpmulhuw, 1) VV(xpmuldq, 1) VV(xpmuludq, 1)
VV(xpmaddubsw, 0) VV(xpmulhrsw, 1) VV(xpshufb, 0)
VV(xpunpcklbw, 0) VV(xpunpcklwd, 0) VV(xpunpckldq, 0) VV(xpunpcklqdq, 0)
VV(xpunpckhbw, 0) VV(xpunpckhwd, 0) VV(xpunpckhdq, 0) VV(xpunpckhqdq, 0)
VV(xpalignr, 0) VV(xpblendw, 0) VV(xshufps, 0)
V1(xpshufd) V1(xpshuflw) V1(xpshufhw) V1(xpsrldq) V1(xpslldq)
V1(xcvttps2dq) V1(xcvttpd2dq)
VV(xminps, 0) VV(xminpd, 0) VV(xmaxps, 0) VV(xmaxpd, 0)
VV(xcmpunordps, 1) VV(xcmpunordpd, 1)
VOP(xmovd, w, x, 0) VOP(xmovq, l, x, 0) /* the rest of the register is 0 */

/* Arguments, Parameters, and Calls */
O(par,     T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(parsb,   T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(parub,   T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(parsh,   T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(paruh,   T5(x,x,x,x,x, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(parc,    T(e,x,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(pare,    T(e,x,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(arg,     T5(w,l,s,d,v, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(argsb,   T(w,e,e,e, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(argub,   T(w,e,e,e, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(argsh,   T(w,e,e,e, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(arguh,   T(w,e,e,e, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(argc,    T(e,x,e,e, e,l,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(arge,    T(e,l,e,e, e,x,e,e), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(argv,    T(x,x,x,x, x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)
O(call,    T5(m,m,m,m,m, x,x,x,x,x), F(0,0,0,0,0,0,0,0,0,1)) X(0,0,0) V(0)

/* Flags Setting */
O(flagieq,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagine,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagisge, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagisgt, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagisle, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagislt, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagiuge, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagiugt, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagiule, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagiult, T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfeq,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfge,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfgt,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfle,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagflt,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfne,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfo,   T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)
O(flagfuo,  T(x,x,e,e, x,x,e,e), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,1) V(0)

/* Backend Flag Select (Condition Move) */
O(xselieq,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xseline,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselisge, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselisgt, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselisle, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselislt, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xseliuge, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xseliugt, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xseliule, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xseliult, T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfeq,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfge,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfgt,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfle,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselflt,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfne,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfo,   T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)
O(xselfuo,  T(w,l,s,d, w,l,s,d), F(0,0,0,0,0,0,0,0,0,0)) X(0,0,0) V(0)

#undef T
#undef T5
#undef VOP
#undef VV
#undef V1
#undef VSH
#undef V3
#undef V4
#undef VF
#undef V1_
#undef VSH_
#undef VW
#undef X
#undef V
#undef O

/*
| column -t -o ' '
*/
