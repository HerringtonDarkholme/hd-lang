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

typedef struct {
	const uint8_t *at;
	size_t len;
} bytes;

static inline bytes bytes_of(const uint8_t *at, size_t len)
{
	return (bytes){at, len};
}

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

/* What a context is made of, each as PEM. */
typedef struct {
	int server;
	bytes roots;     /* that a client trusts beside the system's, or empty */
	bytes cert, key; /* this side's own; a client may have neither */
} certificates;

/* What a system makes of these, held once; or null, with the code in `failed` unless
 * memory ran out. */
typedef struct context context;
static context *new_context(const certificates *from, int64_t *failed);
static void hold_context(context *);
static void drop_context(context *);

/* Whether there is an identity to read: a server without one is an error. */
static inline int has_identity(const certificates *from)
{
	return from->server || from->cert.len || from->key.len;
}

static inline int same_bytes(bytes a, bytes b)
{
	return a.len == b.len && (!a.len || !memcmp(a.at, b.at, a.len));
}

/* Copies `from` to `to`, and gives the place after it. */
static inline uint8_t *copy_bytes(uint8_t *to, bytes *from)
{
	if (from->len)
		memcpy(to, from->at, from->len);
	from->at = to;
	return to + from->len;
}

/* The contexts of the last few distinct certificates, the last used first: to read the
 * system's roots takes milliseconds, and a server has one identity for all.
 *
 * cost: one comparison of the bytes, and only with those of the same length. */
static context *context_for(const certificates *from, int64_t *failed)
{
	enum { COUNT = 8 };
	static struct kept {
		context *of;
		certificates from; /* which lie in `copy` */
		uint8_t *copy;
		size_t len;
	} kept[COUNT];
	static LOCK lock = LOCK_INIT;
	struct kept found = {0};
	size_t at = 0;
	TAKE(&lock);
	while (at < COUNT && !(kept[at].of && kept[at].from.server == from->server
		&& same_bytes(kept[at].from.roots, from->roots)
		&& same_bytes(kept[at].from.cert, from->cert)
		&& same_bytes(kept[at].from.key, from->key)))
		at++;
	if (at < COUNT) {
		found = kept[at];
	} else {
		found.len = from->roots.len + from->cert.len + from->key.len;
		found.copy = malloc(found.len + 1);
		if (found.copy && !(found.of = new_context(from, failed)))
			free(found.copy);
		at = COUNT - 1;
		if (found.of) {
			found.from = *from;
			uint8_t *to = copy_bytes(found.copy, &found.from.roots);
			to = copy_bytes(to, &found.from.cert);
			copy_bytes(to, &found.from.key);
			if (kept[at].of) {
				/* The one used longest ago. Its connections hold it still. */
				drop_context(kept[at].of);
				wipe_and_free(kept[at].copy, kept[at].len);
			}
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
