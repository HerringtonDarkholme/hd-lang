#include "all.h"

enum {
	MaxIns = 3,
	MaxPhis = 3,
};

static int
okbranch(Blk *b, int *fp_arith)
{
	Ins *i;
	int n;

	n = 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op != Odbgloc) {
			if (pinned(i))
				return -1;
			if (i->op != Onop) {
				if (KBASE(i->cls) != 0) {
					if (i->op == Odiv)
						return -1;
					if (i->op == Oadd || i->op == Osub || i->op == Omul)
						*fp_arith = 1;
				}
				n++;
			}
		}
	return n <= MaxIns ? n : -1;
}

static int
okjoin(Blk *b)
{
	Phi *p;
	int n;

	n = 0;
	for (p=b->phi; p; p=p->link) {
		/* no target chooses between vectors in one instruction */
		if (p->cls == Kv || (KBASE(p->cls) != 0 && !T.canfsel))
			return -1;
		n++;
	}
	return n <= MaxPhis ? n : -1;
}

static int
okgraph(Blk *ifb, Blk *thenb, Blk *elseb, Blk *joinb)
{
	int nphis, nthen, nelse, fp_arith;

	if (joinb->npred != 2)
		return 0;
	nphis = okjoin(joinb);
	if (nphis < 0)
		return 0;
	assert(thenb != elseb);
	fp_arith = 0;
	nthen = thenb != ifb ? okbranch(thenb, &fp_arith) : 0;
	if (nthen < 0)
		return 0;
	nelse = elseb != ifb ? okbranch(elseb, &fp_arith) : 0;
	if (nelse < 0)
		return 0;
	if (fp_arith && (nthen + nelse > 1 || nphis > 1))
		return 0;
	return 1;
}

/* the comparison that gives a phi's 1 and 0, or 0 and 1 */
static int
truth(Fn *fn, Phi *p, Blk *thenb, Blk *elseb)
{
	int64_t t, e;

	if (p->cls != Kw
	|| !isconbits(fn, phiarg(p, thenb), &t)
	|| !isconbits(fn, phiarg(p, elseb), &e)
	|| (t | e) != 1 || (t & e) != 0)
		return 0;
	return t ? Ocnew : Oceqw;
}

/* Takes the comparison that i0..i1 ends with and r is the result of, if nothing
 * takes r in the blocks that come after it.  A processor's flags do not outlive a
 * sum between the two. */
static int
takecmp(Ins *ins, uint *nins, Ref r, Blk *ifb, Blk *thenb, Blk *elseb, Ins *cmp)
{
	Blk *b;
	Ins *i;
	int k, c;

	if (!*nins || !req(ins[*nins-1].to, r) || !iscmp(ins[*nins-1].op, &k, &c))
		return 0;
	for (b=thenb;; b=elseb) {
		if (b != ifb)
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (req(i->arg[0], r) || req(i->arg[1], r))
					return 0;
		if (b == elseb)
			break;
	}
	*cmp = ins[--*nins];
	return 1;
}

static void
convert(Fn *fn, Blk *ifb, Blk *thenb, Blk *elseb, Blk *joinb)
{
	Ins *ins, sel, cmp;
	Phi *p;
	uint nins;
	int op, n, late;

	ins = vnew(0, sizeof ins[0], PHeap);
	nins = 0;
	addbins(&ins, &nins, ifb);
	late = takecmp(ins, &nins, ifb->jmp.arg, ifb, thenb, elseb, &cmp);
	if (thenb != ifb)
		addbins(&ins, &nins, thenb);
	if (elseb != ifb)
		addbins(&ins, &nins, elseb);
	if (late)
		addins(&ins, &nins, &cmp);
	assert(joinb->npred == 2);
	n = 0;
	for (p=joinb->phi; p; p=p->link) {
		op = truth(fn, p, thenb, elseb);
		if (op) {
			sel = (Ins){.op = op, .cls = Kw, .to = p->to,
				.arg = {ifb->jmp.arg, CON_Z}};
			addins(&ins, &nins, &sel);
		} else
			n++;
	}
	if (n) {
		sel = (Ins){
			.op = Osel0, .cls = Kw,
			.arg = {ifb->jmp.arg},
		};
		addins(&ins, &nins, &sel);
	}
	sel = (Ins){.op = Osel1};
	for (p=joinb->phi; p; p=p->link) {
		if (truth(fn, p, thenb, elseb))
			continue;
		sel.to = p->to;
		sel.cls = p->cls;
		sel.arg[0] = phiarg(p, thenb);
		sel.arg[1] = phiarg(p, elseb);
		addins(&ins, &nins, &sel);
	}
	idup(ifb, ins, nins);
	ifb->jmp.type = Jjmp;
	ifb->jmp.arg = R;
	ifb->s1 = joinb;
	ifb->s2 = 0;
	joinb->npred = 1;
	joinb->pred[0] = ifb;
	joinb->phi = 0;
	vfree(ins);
}

/* eliminate if-then[-else] graphlets
 * using sel instructions
 * needs rpo pred use; breaks cfg use
 */
int
ifconvert(Fn *fn)
{
	Blk *ifb, *thenb, *elseb, *joinb;
	int changed;

	changed = 0;
	if (debug['K'])
		fputs("\n> If-conversion:\n", stderr);

	for (ifb=fn->start; ifb; ifb=ifb->link)
		if (ifgraph(ifb, &thenb, &elseb, &joinb))
		if (okgraph(ifb, thenb, elseb, joinb)) {
			if (debug['K'])
				fprintf(stderr,
					"    @%s -> @%s, @%s -> @%s\n",
					ifb->name, thenb->name, elseb->name,
					joinb->name);
			convert(fn, ifb, thenb, elseb, joinb);
			changed = 1;
		}

	if (debug['K']) {
		fprintf(stderr, "\n> After if-conversion:\n");
		printfn(fn, stderr);
	}
	return changed;
}
