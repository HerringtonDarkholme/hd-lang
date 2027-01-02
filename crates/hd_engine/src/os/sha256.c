/* SHA-256 (FIPS 180-4) with the processor's own instructions for it, which std's
 * hd code (lib/std/crypto/sha256.hd) has no way to name. hd's own compiler calls it for the
 * keys of the code that it keeps (selfhost/src/native/sha256.hd).
 *
 * Prior art: Go's crypto/internal/fips140/sha256 and OpenSSL's sha256-x86_64.pl, which
 * ask the processor once and then take the same rounds.
 *
 * Cost: about 0.65 ns a byte, 64 bytes at a time, and no memory of its own. */
#include <stdint.h>

#if defined(_MSC_VER) && !defined(__clang__)
#define ALIGNED __declspec(align(16))
#else
#define ALIGNED __attribute__((aligned(16)))
#endif

static const ALIGNED uint32_t round_keys[64] = {
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
	0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
	0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
	0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
	0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
	0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
	0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
};

#if defined(__x86_64__) || defined(_M_X64)

#include <immintrin.h>
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#define WITH_SHA
#else
#include <cpuid.h>
#define WITH_SHA __attribute__((target("sha,sse4.1,ssse3")))
#endif

static int
supported(void)
{
#if defined(_MSC_VER) && !defined(__clang__)
	int r[4];
	__cpuid(r, 0);
	if (r[0] < 7)
		return 0;
	__cpuid(r, 1);
	if (!(r[2] >> 9 & 1) || !(r[2] >> 19 & 1))
		return 0;
	__cpuidex(r, 7, 0);
	return r[1] >> 29 & 1;
#else
	unsigned a, b, c, d;
	if (!__get_cpuid(1, &a, &b, &c, &d) || !(c >> 9 & 1) || !(c >> 19 & 1))
		return 0;
	return __get_cpuid_count(7, 0, &a, &b, &c, &d) && (b >> 29 & 1);
#endif
}

WITH_SHA static void
compress(uint32_t *state, const uint8_t *data, uint64_t blocks)
{
	const __m128i order = _mm_set_epi64x(0x0c0d0e0f08090a0bll, 0x0405060700010203ll);
	__m128i w[4], abef, cdgh, t, before_abef, before_cdgh;
	int k;

	/* The instructions take the eight words as (f, e, b, a) and (h, g, d, c). */
	t = _mm_shuffle_epi32(_mm_loadu_si128((const __m128i *)state), 0xB1);
	cdgh = _mm_shuffle_epi32(_mm_loadu_si128((const __m128i *)(state + 4)), 0x1B);
	abef = _mm_alignr_epi8(t, cdgh, 8);
	cdgh = _mm_blend_epi16(cdgh, t, 0xF0);
	for (; blocks; blocks--, data += 64) {
		before_abef = abef;
		before_cdgh = cdgh;
		for (k = 0; k < 16; k++) {
			if (k < 4) {
				w[k] = _mm_shuffle_epi8(
					_mm_loadu_si128((const __m128i *)(data + 16 * k)), order);
			} else {
				/* The next four words of the schedule take the place of the
				 * oldest four. */
				t = _mm_alignr_epi8(w[(k + 3) & 3], w[(k + 2) & 3], 4);
				t = _mm_add_epi32(_mm_sha256msg1_epu32(w[k & 3], w[(k + 1) & 3]), t);
				w[k & 3] = _mm_sha256msg2_epu32(t, w[(k + 3) & 3]);
			}
			t = _mm_add_epi32(w[k & 3], _mm_load_si128((const __m128i *)(round_keys + 4 * k)));
			cdgh = _mm_sha256rnds2_epu32(cdgh, abef, t);
			abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32(t, 0x0E));
		}
		abef = _mm_add_epi32(abef, before_abef);
		cdgh = _mm_add_epi32(cdgh, before_cdgh);
	}
	t = _mm_shuffle_epi32(abef, 0x1B);
	cdgh = _mm_shuffle_epi32(cdgh, 0xB1);
	_mm_storeu_si128((__m128i *)state, _mm_blend_epi16(t, cdgh, 0xF0));
	_mm_storeu_si128((__m128i *)(state + 4), _mm_alignr_epi8(cdgh, t, 8));
}

#elif defined(__aarch64__) && defined(__ARM_FEATURE_CRYPTO)

#include <arm_neon.h>
#ifdef __linux__
#include <sys/auxv.h>
#endif

static int
supported(void)
{
#ifdef __linux__
	/* HWCAP_SHA2 */
	return getauxval(AT_HWCAP) >> 6 & 1;
#elif defined(__APPLE__)
	/* Each Mac with this processor has them. */
	return 1;
#else
	return 0;
#endif
}

static void
compress(uint32_t *state, const uint8_t *data, uint64_t blocks)
{
	uint32x4_t w[4], abcd, efgh, t, before_abcd, before_efgh;
	int k;

	abcd = vld1q_u32(state);
	efgh = vld1q_u32(state + 4);
	for (; blocks; blocks--, data += 64) {
		before_abcd = abcd;
		before_efgh = efgh;
		for (k = 0; k < 16; k++) {
			if (k < 4)
				w[k] = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(data + 16 * k)));
			else
				w[k & 3] = vsha256su1q_u32(vsha256su0q_u32(w[k & 3], w[(k + 1) & 3]),
					w[(k + 2) & 3], w[(k + 3) & 3]);
			t = vaddq_u32(w[k & 3], vld1q_u32(round_keys + 4 * k));
			{
				uint32x4_t old = abcd;
				abcd = vsha256hq_u32(abcd, efgh, t);
				efgh = vsha256h2q_u32(efgh, old, t);
			}
		}
		abcd = vaddq_u32(abcd, before_abcd);
		efgh = vaddq_u32(efgh, before_efgh);
	}
	vst1q_u32(state, abcd);
	vst1q_u32(state + 4, efgh);
}

#else

static int
supported(void)
{
	return 0;
}

static void
compress(uint32_t *state, const uint8_t *data, uint64_t blocks)
{
	(void)state, (void)data, (void)blocks;
	(void)round_keys;
}

#endif

/* Folds `blocks` blocks of 64 bytes from `data` into the eight words of `state`, and
 * gives 1; or 0 and leaves `state` as it is on a processor without the instructions. */
uint32_t
hd_sha256(uint32_t *state, const uint8_t *data, uint64_t blocks)
{
	/* 1 for no and 2 for yes. Each thread that finds 0 writes the same. */
	static volatile int known;
	int has = known;

	if (!has)
		known = has = 1 + supported();
	if (has == 1)
		return 0;
	compress(state, data, blocks);
	return 1;
}
