/* TLS over a connected socket, by the system's own library: what std calls as
 * `@extern("c")` (lib/std/rt/sys.hd). One file here implements it for each system:
 * OpenSSL on Linux, Schannel on Windows, and rustls.rs on macOS, whose own library
 * for this, Secure Transport, has no TLS 1.3. Everything
 * above it (sockets, waiting, HTTP) is hd.
 *
 * - The socket stays the caller's: it is non-blocking, no function here waits for
 *   it or closes it, and it outlives the `hd_tls`.
 * - One thread at a time uses an `hd_tls`. Two of them need no lock between them.
 * - Nothing is sent before the first read or write, which goes on with the
 *   handshake until it is done. What `hd_tls_connect` or `hd_tls_accept` could not
 *   use is the result of that call too, so an `hd_tls` is null only without memory.
 * - A failure is final: each later call gives it again.
 * - A peer's certificate is always checked, and no argument turns that off.
 *
 * The library is opened at the first connection, so a program that makes none pays
 * nothing for it. Prior art: .NET's `opensslshim.c`, which opens the system's
 * OpenSSL the same way, and curl's `vtls`, one file a library behind few calls. */
#ifndef HD_TLS_H
#define HD_TLS_H

#include <stddef.h>
#include <stdint.h>

typedef struct hd_tls hd_tls;

/* What a read or write gives below 0. lib/std/rt/sys.hd has the same numbers. */
enum {
	HD_TLS_WANT_READ = -1,   /* ask again when the socket has bytes */
	HD_TLS_WANT_WRITE = -2,  /* ask again when the socket takes bytes */
	HD_TLS_TRUNCATED = -3,   /* the connection ended, and TLS had not */
	HD_TLS_NO_LIBRARY = -4,  /* the system has no TLS library that this knows */
	HD_TLS_BAD_HOST = -5,    /* no host name and no address */
	HD_TLS_BAD_ROOTS = -6,   /* the added roots are no PEM certificates */
	HD_TLS_BAD_IDENTITY = -7, /* no PEM chain and key that belong together */
	HD_TLS_UNTRUSTED = -8,   /* the certificate leads to no trusted root */
	HD_TLS_EXPIRED = -9,     /* it is not valid now */
	HD_TLS_WRONG_HOST = -10, /* it is another host's */
	HD_TLS_REJECTED = -11,   /* another fault of the certificate */
	HD_TLS_NO_PROTOCOL = -12, /* ALPN: the two sides have no protocol in common */
	HD_TLS_PROTOCOL = -13,   /* the peer broke the protocol, or refused this side */
	HD_TLS_SOCKET = -4096    /* and less: the socket failed, with the error
	                          * `HD_TLS_SOCKET - result` of the system */
};

/* A client's connection to `host`, a name or an address, over `socket`. `alpn` is the
 * protocols to offer, best first, each after a byte with its length (RFC 7301), or
 * empty. `ca` is PEM certificates that are trusted beside the system's, or empty.
 * `cert` and `key` are what `hd_tls_accept` takes, for a server that asks who the client
 * is, or both empty: to one that asks, it then says that it has none.
 *
 * cost: the library once a process. The roots once for each distinct `ca`, `cert` and
 * `key` of the last few, then one comparison of them. */
hd_tls *hd_tls_connect(intptr_t socket, const uint8_t *host, size_t host_len,
	const uint8_t *alpn, size_t alpn_len, const uint8_t *ca, size_t ca_len,
	const uint8_t *cert, size_t cert_len, const uint8_t *key, size_t key_len);

/* A server's connection over the accepted `socket`, with the PEM chain `cert`, its own
 * certificate first, and the PEM key of that one. To a client that offers protocols
 * by ALPN it says `http/1.1`, or ends the handshake if that is not one of them.
 *
 * cost: as above, for `cert` and `key`. */
hd_tls *hd_tls_accept(intptr_t socket, const uint8_t *cert, size_t cert_len,
	const uint8_t *key, size_t key_len);

/* Reads at most `len` bytes, 1 or more: how many, 0 when the peer ended TLS, or a
 * code above. Bytes may wait here while the socket has none, so read until
 * `HD_TLS_WANT_READ` before waiting for the socket. */
int64_t hd_tls_read(hd_tls *tls, uint8_t *to, size_t len);

/* Writes some of the `len` bytes: how many, or a code above. After
 * `HD_TLS_WANT_READ` or `HD_TLS_WANT_WRITE`, ask again with the same bytes, which may
 * have moved, and maybe more after them: some are on their way.
 *
 * With `len` 0 it does the handshake alone: 0 when that is done and no protocol was
 * chosen, or else the place of the chosen one in `alpn`, from 1. */
int64_t hd_tls_write(hd_tls *tls, const uint8_t *from, size_t len);

/* Tells the peer that TLS ends, if the socket takes that now, and frees `tls`. */
void hd_tls_close(hd_tls *tls);

#endif
