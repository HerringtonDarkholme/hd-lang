/*% c99 -O3 -Wall -o # %
 */
/* finds K and M of the keyword hash in parse.c */
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <stdint.h>

char *tok[] = {
#define O(op, k, flags) #op,
	#include "../ops.h"
	"loadw", "loadl", "loads", "loadd", "loadv", "alloc1", "alloc2",
	"blit", "call", "env", "phi", "jmp", "jnz", "jtbl", "ret", "hlt",
	"export", "thread", "context", "extern", "common", "function", "type",
	"data", "section", "align", "dbgfile", "sb", "ub", "sh", "uh",
	"b", "h", "w", "l", "s", "d", "v", "z", "...",
};
enum {
	Ntok = sizeof tok / sizeof tok[0]
};

uint32_t th[Ntok];

uint32_t
hash(char *s)
{
	uint32_t h;

	h = 0;
	for (; *s; ++s)
		h = *s + 17*h;
	return h;
}

int
main()
{
	uint32_t *seen; /* the last K that took the slot */
	uint32_t h, M, K;
	int i, j, n;

	/* the operations from nop up to the first keyword are internal */
	for (i=0; strcmp(tok[i], "nop") != 0; i++)
		;
	for (j=i; strcmp(tok[j], "loadw") != 0; j++)
		;
	memmove(&tok[i], &tok[j], (Ntok-j) * sizeof tok[0]);
	n = i + Ntok-j;

	for (i=0; i<n; ++i) {
		h = hash(tok[i]);
		for (j=0; j<i; ++j)
			if (th[j] == h) {
				printf("error: hash()\n");
				printf("\t%s\n", tok[i]);
				printf("\t%s\n", tok[j]);
				exit(1);
			}
		th[i] = h;
	}

	for (i=9; 1<<i < n; ++i);
	/* a smaller table than 16 slots a word takes long to find */
	for (M=32-i; 1u<<(32-M) < 16u*n; --M);

	for (;; --M) {
		printf("%d words, trying M=%d...\n", n, M);
		seen = calloc(1u << (32 - M), sizeof seen[0]);
		K = 1;
		do {
			for (i=0; i<n; ++i) {
				h = (th[i]*K) >> M;
				if (seen[h] == K)
					break;
				seen[h] = K;
			}
			if (i==n) {
				printf("found K=%d for M=%d\n", K, M);
				exit(0);
			}
			K += 2;
		} while (K != 1);
		free(seen);
	}
}
