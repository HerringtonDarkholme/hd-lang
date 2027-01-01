/* What the files of the systems have in common: names, protocols, and the contexts
 * that connections with the same certificates share. */
#ifndef HD_TLS_SHARED_H
#define HD_TLS_SHARED_H

#include <stdlib.h>
#include <string.h>

#include "tls.h"

#ifdef _WIN32
#include <windows.h>
#define LOCK SRWLOCK
#define LOCK_INIT SRWLOCK_INIT
#define TAKE(lock) AcquireSRWLockExclusive(lock)
#define GIVE(lock) ReleaseSRWLockExclusive(lock)
#else
#include <pthread.h>
#define LOCK pthread_mutex_t
#define LOCK_INIT PTHREAD_MUTEX_INITIALIZER
#define TAKE(lock) pthread_mutex_lock(lock)
#define GIVE(lock) pthread_mutex_unlock(lock)
#endif

/* The one protocol of a server, as ALPN writes a list of it. */
#define HTTP_1_1 "\x08http/1.1"

/* The place in `offered`, from 1, of the protocol `name`, or 0. */
static inline int64_t place_of(const uint8_t *offered, size_t offered_len,
	const uint8_t *name, size_t len)
{
	int64_t place = 1;
	for (size_t at = 0; at < offered_len; at += 1 + (size_t)offered[at], place++)
		if (offered[at] == len && offered_len - at - 1 >= len
			&& !memcmp(offered + at + 1, name, len))
			return place;
	return 0;
}

/* Copies `host` to `to` as C's string, with no dot at its end, as a certificate has
 * it. Gives 0 if it can be no host. */
static inline int host_name(char to[254], const uint8_t *host, size_t len)
{
	if (len > 0 && host[len - 1] == '.')
		len--;
	if (len == 0 || len > 253)
		return 0;
	for (size_t k = 0; k < len; k++) {
		if (host[k] <= ' ' || host[k] >= 127)
			return 0;
		to[k] = (char)host[k];
	}
	to[len] = 0;
	return 1;
}

/* Frees `bytes` with no copy of a key left in them, which `memset` may leave. */
static inline void wipe_and_free(uint8_t *bytes, size_t len)
{
	for (volatile uint8_t *at = bytes; at < bytes + len; at++)
		*at = 0;
	free(bytes);
}

/* --- Contexts --- */

/* What a system makes of a client's added roots `a`, or of a server's chain `a` and its
 * key `b`, held once; or null, with the code in `failed` unless memory ran out. */
typedef struct context context;
static context *new_context(int server, const uint8_t *a, size_t a_len, const uint8_t *b,
	size_t b_len, int64_t *failed);
static void hold_context(context *);
static void drop_context(context *);

/* The contexts of the last few distinct certificates, the last used first: to read the
 * system's roots takes milliseconds, and a server has one identity for all.
 *
 * cost: one comparison of the bytes, and only with those of the same length. */
static context *context_for(int server, const uint8_t *a, size_t a_len, const uint8_t *b,
	size_t b_len, int64_t *failed)
{
	enum { COUNT = 8 };
	static struct kept {
		context *of;
		int server;
		size_t a_len, b_len;
		uint8_t *bytes; /* `a`, then `b` */
	} kept[COUNT];
	static LOCK lock = LOCK_INIT;
	struct kept found = {0};
	size_t at = 0;
	TAKE(&lock);
	while (at < COUNT && !(kept[at].of && kept[at].server == server
		&& kept[at].a_len == a_len && kept[at].b_len == b_len
		&& (!a_len || !memcmp(kept[at].bytes, a, a_len))
		&& (!b_len || !memcmp(kept[at].bytes + a_len, b, b_len))))
		at++;
	if (at < COUNT) {
		found = kept[at];
	} else if ((found.bytes = malloc(a_len + b_len + 1))) {
		if (a_len)
			memcpy(found.bytes, a, a_len);
		if (b_len)
			memcpy(found.bytes + a_len, b, b_len);
		found.server = server;
		found.a_len = a_len;
		found.b_len = b_len;
		found.of = new_context(server, a, a_len, b, b_len, failed);
		if (!found.of)
			wipe_and_free(found.bytes, a_len + b_len);
		at = COUNT - 1;
		if (found.of && kept[at].of) {
			/* The one used longest ago. Its connections hold it still. */
			drop_context(kept[at].of);
			wipe_and_free(kept[at].bytes, kept[at].a_len + kept[at].b_len);
		}
	}
	if (found.of) {
		memmove(kept + 1, kept, at * sizeof *kept);
		kept[0] = found;
		hold_context(found.of);
	}
	GIVE(&lock);
	return found.of;
}

#endif
