/* Compiles IL in words on several threads, as hd does.
 *
 *     qbe -w -o x.w x.ssa
 *     cc -O2 -o threads tools/threads.c *.o amd64/[a-z]*.o ... -lpthread
 *     threads N x.w [ROUNDS]
 *
 * (`make threads` builds it.)  Each function goes to one of the parts,
 * and a thread takes the next part until none is left.  It prints the
 * time for one thread and for N, and fails if the code of any part
 * differs between them. */
#define _POSIX_C_SOURCE 200809L /* clock_gettime */
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "../qbe.h"

enum { Part = 1 << 16 }; /* words */

typedef struct Out Out;
struct Out {
	uint32_t *il;
	size_t n;
	uint64_t hash;
	size_t text;
};

static Out *part;
static size_t npart;
static atomic_size_t next;

static uint64_t
fnv(uint64_t h, const void *p, size_t n)
{
	const unsigned char *s;

	for (s=p; n>0; n--)
		h = (h ^ *s++) * 0x100000001b3;
	return h;
}

static void *
work(void *arg)
{
	QbeObj o;
	Out *p;
	size_t n;
	uint64_t h;
	int s;

	(void)arg;
	while ((n = atomic_fetch_add(&next, 1)) < npart) {
		p = &part[n];
		if (qbe_compile_words(0, p->il, p->n, &o)) {
			fprintf(stderr, "%s\n", qbe_error());
			exit(1);
		}
		h = 0xcbf29ce484222325;
		for (s=QBE_TEXT; s<QBE_NSEC; s++)
			if (o.sec[s])
				h = fnv(h, o.sec[s], o.size[s]);
		for (n=0; n<o.nrel; n++) {
			h = fnv(h, &o.rel[n].off, 8);
			h = fnv(h, &o.rel[n].add, 8);
			h = fnv(h, &o.sym[o.rel[n].sym].id, 4);
		}
		if (p->hash && p->hash != h) {
			fprintf(stderr, "part %zu differs\n", (size_t)(p-part));
			exit(1);
		}
		p->hash = h;
		p->text = o.size[QBE_TEXT] + o.size[QBE_COLD];
	}
	qbe_done();
	return 0;
}

static double
run(int nt)
{
	struct timespec a, b;
	pthread_t t[256];
	int i;

	next = 0;
	clock_gettime(CLOCK_MONOTONIC, &a);
	for (i=0; i<nt; i++)
		pthread_create(&t[i], 0, work, 0);
	for (i=0; i<nt; i++)
		pthread_join(t[i], 0);
	clock_gettime(CLOCK_MONOTONIC, &b);
	return b.tv_sec-a.tv_sec + (b.tv_nsec-a.tv_nsec)/1e9;
}

int
main(int ac, char *av[])
{
	uint32_t *il, *w;
	Out *p;
	FILE *f;
	size_t n, i, len, text;
	double t, t1, tn;
	int nt, r;

	nt = ac > 2 ? atoi(av[1]) : 0;
	if (nt < 1 || nt > 256 || !(f = fopen(av[2], "rb"))) {
		fprintf(stderr, "usage: threads N IL [ROUNDS]\n");
		return 1;
	}
	fseek(f, 0, SEEK_END);
	n = ftell(f) / 4;
	rewind(f);
	il = malloc(n * 4);
	if (fread(il, 4, n, f) != n || n < 2)
		return 1;
	part = calloc(2*n / Part + 2, sizeof part[0]);
	p = 0;
	for (i=2; i<n; i+=len) {
		len = il[i+1];
		if (!len || len > n - i)
			return 1;
		if ((il[i] & 255) == QBE_RNAME)
			continue;
		if (!p || p->n + len > Part) {
			p = &part[npart++];
			p->il = malloc(((len > Part ? len : Part) + 2) * 4);
			memcpy(p->il, il, 8);
			p->n = 2;
		}
		w = p->il + p->n;
		memcpy(w, &il[i], len * 4);
		p->n += len;
	}
	t1 = tn = 1e9;
	for (r=ac>3?atoi(av[3]):1; r>0; r--) {
		if ((t = run(1)) < t1)
			t1 = t;
		if ((t = run(nt)) < tn)
			tn = t;
	}
	for (text=0, i=0; i<npart; i++)
		text += part[i].text;
	printf("%zu parts, %zu bytes of code; 1 thread %.2f s, %d threads %.2f s\n",
		npart, text, t1, nt, tn);
	return 0;
}
