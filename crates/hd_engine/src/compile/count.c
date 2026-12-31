/* What QBE does, counted, for the scale check (`HD_WORK`).
 *
 * `build.rs` compiles QBE a second time for this, with a call of
 * __sanitizer_cov_trace_pc() in each basic block, which both GCC and Clang
 * write for `-fsanitize-coverage=trace-pc`, and with the names below in place
 * of the C library's.  So every loop of every pass counts, one that is
 * written tomorrow too, and QBE's own source says nothing of it.
 *
 * cost: a call for each block that runs, and one for each block of memory:
 * the counted QBE takes about twice the time of the other. */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static _Thread_local uint64_t blocks, bytes;

/* What this thread counted since the last call. */
void
qbe_counted(uint64_t out[2])
{
	out[0] = blocks;
	out[1] = bytes;
	blocks = bytes = 0;
}

void
__sanitizer_cov_trace_pc(void)
{
	blocks++;
}

/* The calls whose cost is a length, which has no block of its own. */
void *
qbe_counted_memset(void *to, int c, size_t n)
{
	bytes += n;
	return memset(to, c, n);
}

void *
qbe_counted_memcpy(void *to, const void *from, size_t n)
{
	bytes += n;
	return memcpy(to, from, n);
}

void *
qbe_counted_memmove(void *to, const void *from, size_t n)
{
	bytes += n;
	return memmove(to, from, n);
}

int
qbe_counted_memcmp(const void *a, const void *b, size_t n)
{
	bytes += n;
	return memcmp(a, b, n);
}

void *
qbe_counted_calloc(size_t n, size_t size)
{
	bytes += n * size;
	return calloc(n, size);
}

void *
qbe_counted_realloc(void *old, size_t n)
{
	bytes += n;
	return realloc(old, n);
}

/* What a pass that is quadratic in its function would do. `build.rs` gives
 * this loop no calls, so it counts itself. It takes one word of 16, or std's
 * own functions would take it minutes. */
void
qbe_counted_plant(const uint32_t *il, size_t n)
{
	static _Thread_local volatile uint32_t sink;
	size_t i, k;

	for (i=0; i<n; i+=16)
		for (k=0; k<n; k+=16) {
			sink ^= il[i] ^ il[k];
			blocks++;
		}
}
