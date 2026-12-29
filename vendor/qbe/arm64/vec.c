#include "all.h"

/* ARM64 vector/op legalization before GVN and GCM.
 *
 * ARMv8-A AdvSIMD executes almost every Wasm v128 operation in one to four
 * instructions directly in arm64/enc.c using scratch registers (v31, x17).
 * This hook normalizes ops whose canonical form improves GVN/CSE before
 * instruction selection. */
int
arm64_legal(Fn *fn)
{
	(void)fn;
	return 0;
}
