/* TLS on Linux: the distribution's OpenSSL (tls.h), which it patches and whose
 * default roots are the ones its administrator keeps. The names and numbers below
 * are the ABI that OpenSSL 1.1.1 to 4 share, so no header of it is needed to build. */
#include "shared.h"

#include <dlfcn.h>
#include <errno.h>
#include <sys/socket.h>

typedef struct ssl SSL;
typedef struct context SSL_CTX;
typedef struct bio BIO;
typedef struct bio_method BIO_METHOD;
typedef struct x509 X509;
typedef struct x509_store X509_STORE;
typedef struct x509_param X509_VERIFY_PARAM;
typedef struct evp_pkey EVP_PKEY;
typedef int password_fn(char *to, int size, int writing, void *data);
typedef int alpn_fn(SSL *, const uint8_t **out, uint8_t *out_len, const uint8_t *in,
	unsigned in_len, void *data);

#define FUNCTIONS(X) \
	X(int, OPENSSL_init_ssl, (uint64_t, const void *)) \
	X(const void *, TLS_client_method, (void)) \
	X(const void *, TLS_server_method, (void)) \
	X(SSL_CTX *, SSL_CTX_new, (const void *)) \
	X(void, SSL_CTX_free, (SSL_CTX *)) \
	X(int, SSL_CTX_up_ref, (SSL_CTX *)) \
	X(long, SSL_CTX_ctrl, (SSL_CTX *, int, long, void *)) \
	X(unsigned long, SSL_CTX_set_options, (SSL_CTX *, unsigned long)) \
	X(void, SSL_CTX_set_verify, (SSL_CTX *, int, void *)) \
	X(int, SSL_CTX_set_default_verify_paths, (SSL_CTX *)) \
	X(X509_STORE *, SSL_CTX_get_cert_store, (const SSL_CTX *)) \
	X(int, SSL_CTX_use_certificate, (SSL_CTX *, X509 *)) \
	X(int, SSL_CTX_use_PrivateKey, (SSL_CTX *, EVP_PKEY *)) \
	X(int, SSL_CTX_check_private_key, (const SSL_CTX *)) \
	X(void, SSL_CTX_set_alpn_select_cb, (SSL_CTX *, alpn_fn *, void *)) \
	X(SSL *, SSL_new, (SSL_CTX *)) \
	X(void, SSL_free, (SSL *)) \
	X(long, SSL_ctrl, (SSL *, int, long, void *)) \
	X(void, SSL_set_bio, (SSL *, BIO *, BIO *)) \
	X(void, SSL_set_connect_state, (SSL *)) \
	X(void, SSL_set_accept_state, (SSL *)) \
	X(int, SSL_set_alpn_protos, (SSL *, const uint8_t *, unsigned)) \
	X(void, SSL_get0_alpn_selected, (const SSL *, const uint8_t **, unsigned *)) \
	X(X509_VERIFY_PARAM *, SSL_get0_param, (SSL *)) \
	X(long, SSL_get_verify_result, (const SSL *)) \
	X(int, SSL_is_init_finished, (const SSL *)) \
	X(int, SSL_do_handshake, (SSL *)) \
	X(int, SSL_read, (SSL *, void *, int)) \
	X(int, SSL_write, (SSL *, const void *, int)) \
	X(int, SSL_shutdown, (SSL *)) \
	X(int, SSL_get_error, (const SSL *, int)) \
	X(int, X509_VERIFY_PARAM_set_flags, (X509_VERIFY_PARAM *, unsigned long)) \
	X(void, X509_VERIFY_PARAM_set_hostflags, (X509_VERIFY_PARAM *, unsigned)) \
	X(int, X509_VERIFY_PARAM_set1_host, (X509_VERIFY_PARAM *, const char *, size_t)) \
	X(int, X509_VERIFY_PARAM_set1_ip_asc, (X509_VERIFY_PARAM *, const char *)) \
	X(int, X509_STORE_add_cert, (X509_STORE *, X509 *)) \
	X(void, X509_free, (X509 *)) \
	X(void, EVP_PKEY_free, (EVP_PKEY *)) \
	X(X509 *, PEM_read_bio_X509, (BIO *, X509 **, password_fn *, void *)) \
	X(EVP_PKEY *, PEM_read_bio_PrivateKey, (BIO *, EVP_PKEY **, password_fn *, void *)) \
	X(BIO *, BIO_new_mem_buf, (const void *, int)) \
	X(int, BIO_free, (BIO *)) \
	X(BIO *, BIO_new, (const BIO_METHOD *)) \
	X(BIO_METHOD *, BIO_meth_new, (int, const char *)) \
	X(int, BIO_meth_set_read, (BIO_METHOD *, int (*)(BIO *, char *, int))) \
	X(int, BIO_meth_set_write, (BIO_METHOD *, int (*)(BIO *, const char *, int))) \
	X(int, BIO_meth_set_ctrl, (BIO_METHOD *, long (*)(BIO *, int, long, void *))) \
	X(void, BIO_set_data, (BIO *, void *)) \
	X(void *, BIO_get_data, (BIO *)) \
	X(void, BIO_set_init, (BIO *, int)) \
	X(void, BIO_set_flags, (BIO *, int)) \
	X(void, BIO_clear_flags, (BIO *, int)) \
	X(unsigned long, ERR_peek_last_error, (void)) \
	X(void, ERR_clear_error, (void))

#define POINTER(result, name, arguments) result (*name) arguments;
#define NAME(result, name, arguments) #name,

static struct { FUNCTIONS(POINTER) } lib;
static BIO_METHOD *socket_method;
static int opened;

struct hd_tls {
	SSL *ssl;
	int64_t failed;
	int socket;
	int error;  /* the socket's, or 0 */
	int ended;  /* whether the socket gave its end */
	size_t alpn_len;
	uint8_t alpn[];
};

/* --- The library --- */

/* OpenSSL's own sockets write with `write`, which ends a process that handles no
 * SIGPIPE, and say why one failed in `errno` alone. */
static int socket_result(BIO *bio, ssize_t got, int direction)
{
	hd_tls *tls = lib.BIO_get_data(bio);
	lib.BIO_clear_flags(bio, 1 | 2 | 8);
	if (got >= 0)
		return (int)got;
	if (errno == EAGAIN || errno == EWOULDBLOCK)
		lib.BIO_set_flags(bio, direction | 8); /* BIO_FLAGS_SHOULD_RETRY */
	else
		tls->error = errno;
	return -1;
}

static int socket_read(BIO *bio, char *to, int len)
{
	hd_tls *tls = lib.BIO_get_data(bio);
	ssize_t got;
	do
		got = recv(tls->socket, to, (size_t)len, 0);
	while (got < 0 && errno == EINTR);
	tls->ended |= got == 0 && len > 0;
	return socket_result(bio, got, 1);
}

static int socket_write(BIO *bio, const char *from, int len)
{
	hd_tls *tls = lib.BIO_get_data(bio);
	ssize_t got;
	do
		got = send(tls->socket, from, (size_t)len, MSG_NOSIGNAL);
	while (got < 0 && errno == EINTR);
	return socket_result(bio, got, 2);
}

static long socket_ctrl(BIO *bio, int command, long number, void *data)
{
	(void)bio, (void)number, (void)data;
	return command == 11; /* BIO_CTRL_FLUSH: nothing waits here */
}

static void open_library(void)
{
	static const char *const files[] = {"libssl.so.3", "libssl.so.4", "libssl.so.1.1"};
	static const char *const names[] = {FUNCTIONS(NAME)};
	void *library = NULL;
	for (size_t k = 0; !library && k < sizeof files / sizeof *files; k++)
		library = dlopen(files[k], RTLD_NOW | RTLD_LOCAL);
	if (!library)
		return;
	for (size_t k = 0; k < sizeof names / sizeof *names; k++) {
		void *function = dlsym(library, names[k]);
		if (!function)
			return;
		memcpy((char *)&lib + k * sizeof function, &function, sizeof function);
	}
	/* OPENSSL_INIT_NO_ATEXIT: no thread loses the library while the process ends. */
	if (!lib.OPENSSL_init_ssl(0x80000, NULL))
		return;
	socket_method = lib.BIO_meth_new(0x400 | 99, "hd socket"); /* BIO_TYPE_SOURCE_SINK */
	opened = socket_method && lib.BIO_meth_set_read(socket_method, socket_read)
		&& lib.BIO_meth_set_write(socket_method, socket_write)
		&& lib.BIO_meth_set_ctrl(socket_method, socket_ctrl);
}

/* --- Contexts: what connections with the same certificates share --- */

/* An encrypted key has no password here, and OpenSSL would ask the terminal. */
static int no_password(char *to, int size, int writing, void *data)
{
	(void)to, (void)size, (void)writing, (void)data;
	return -1;
}

static int choose_http(SSL *ssl, const uint8_t **out, uint8_t *out_len, const uint8_t *in,
	unsigned in_len, void *data)
{
	(void)ssl, (void)data;
	*out = (const uint8_t *)HTTP_1_1 + 1;
	*out_len = sizeof HTTP_1_1 - 2;
	return place_of(in, in_len, *out, *out_len) ? 0 : 2; /* SSL_TLSEXT_ERR_OK, and _ALERT_FATAL */
}

/* Gives each certificate of `pem` to `take`, which owns it. Gives 0 if one is
 * malformed or refused, or there is none. */
static int each_certificate(bytes pem, SSL_CTX *ctx,
	int (*take)(SSL_CTX *, X509 *, int place))
{
	BIO *from = pem.len <= INT32_MAX ? lib.BIO_new_mem_buf(pem.at, (int)pem.len) : NULL;
	X509 *one;
	int place = 0, good = from != NULL;
	while (good && (one = lib.PEM_read_bio_X509(from, NULL, no_password, NULL)))
		good = take(ctx, one, place++);
	/* PEM_R_NO_START_LINE: what stopped it is the end. */
	good = good && place && (lib.ERR_peek_last_error() & 0xFFF) == 108;
	lib.BIO_free(from);
	return good;
}

static int add_root(SSL_CTX *ctx, X509 *root, int place)
{
	int good = lib.X509_STORE_add_cert(lib.SSL_CTX_get_cert_store(ctx), root);
	(void)place;
	lib.X509_free(root);
	return good;
}

static int add_own(SSL_CTX *ctx, X509 *own, int place)
{
	/* SSL_CTRL_CHAIN_CERT, which takes the certificate only if it succeeds. */
	int good = place ? (int)lib.SSL_CTX_ctrl(ctx, 89, 0, own)
		: lib.SSL_CTX_use_certificate(ctx, own);
	if (!place || !good)
		lib.X509_free(own);
	return good;
}

static int use_identity(SSL_CTX *ctx, bytes cert, bytes key)
{
	if (!each_certificate(cert, ctx, add_own) || key.len > INT32_MAX)
		return 0;
	BIO *from = lib.BIO_new_mem_buf(key.at, (int)key.len);
	EVP_PKEY *own = from ? lib.PEM_read_bio_PrivateKey(from, NULL, no_password, NULL) : NULL;
	int good = own && lib.SSL_CTX_use_PrivateKey(ctx, own) && lib.SSL_CTX_check_private_key(ctx);
	lib.EVP_PKEY_free(own);
	lib.BIO_free(from);
	return good;
}

static SSL_CTX *new_context(const certificates *from, int64_t *failed)
{
	SSL_CTX *ctx =
		lib.SSL_CTX_new(from->server ? lib.TLS_server_method() : lib.TLS_client_method());
	int good = 1;
	if (!ctx)
		return NULL;
	/* TLS 1.2 or later, and later still where the system asks for that. */
	if (lib.SSL_CTX_ctrl(ctx, 130, 0, NULL) < 0x303)
		lib.SSL_CTX_ctrl(ctx, 123, 0x303, NULL);
	/* SSL_MODE_ENABLE_PARTIAL_WRITE, _ACCEPT_MOVING_WRITE_BUFFER, _NO_AUTO_CHAIN, as
	 * the chain is sent as it is given, and _RELEASE_BUFFERS, which frees 34 KB while
	 * a connection is idle; then no cache of sessions: a server's tickets need none. */
	lib.SSL_CTX_ctrl(ctx, 33, 1 | 2 | 8 | 16, NULL);
	lib.SSL_CTX_ctrl(ctx, 44, 0, NULL);
	lib.SSL_CTX_set_options(ctx, 1ul << 30); /* SSL_OP_NO_RENEGOTIATION */
	if (from->server) {
		lib.SSL_CTX_set_alpn_select_cb(ctx, choose_http, NULL);
	} else {
		lib.SSL_CTX_set_verify(ctx, 1, NULL); /* SSL_VERIFY_PEER */
		lib.SSL_CTX_set_default_verify_paths(ctx);
		good = !from->roots.len || each_certificate(from->roots, ctx, add_root);
		*failed = HD_TLS_BAD_ROOTS;
	}
	if (good && has_identity(from)) {
		good = use_identity(ctx, from->cert, from->key);
		*failed = HD_TLS_BAD_IDENTITY;
	}
	if (good)
		return ctx;
	lib.SSL_CTX_free(ctx);
	return NULL;
}

static void hold_context(SSL_CTX *ctx)
{
	lib.SSL_CTX_up_ref(ctx);
}

static void drop_context(SSL_CTX *ctx)
{
	lib.SSL_CTX_free(ctx);
}

/* --- Connections --- */

static hd_tls *new_tls(intptr_t socket, const uint8_t *alpn, size_t alpn_len)
{
	static pthread_once_t once = PTHREAD_ONCE_INIT;
	hd_tls *tls = calloc(1, sizeof *tls + alpn_len);
	if (!tls)
		return NULL;
	tls->socket = (int)socket;
	tls->alpn_len = alpn_len;
	if (alpn_len)
		memcpy(tls->alpn, alpn, alpn_len);
	pthread_once(&once, open_library);
	tls->failed = opened ? 0 : HD_TLS_NO_LIBRARY;
	if (opened)
		lib.ERR_clear_error();
	return tls;
}

/* Gives `tls` a connection of the context for these certificates. Gives 0 if it can't. */
static int with_connection(hd_tls *tls, certificates from)
{
	int64_t failed = HD_TLS_PROTOCOL;
	SSL_CTX *ctx = context_for(&from, &failed);
	BIO *bio = NULL;
	if (ctx) {
		tls->ssl = lib.SSL_new(ctx);
		drop_context(ctx);
	}
	if (tls->ssl && (bio = lib.BIO_new(socket_method))) {
		lib.BIO_set_data(bio, tls);
		lib.BIO_set_init(bio, 1);
		lib.SSL_set_bio(tls->ssl, bio, bio);
	}
	tls->failed = bio ? 0 : failed;
	return bio != NULL;
}

hd_tls *hd_tls_connect(intptr_t socket, const uint8_t *host, size_t host_len,
	const uint8_t *alpn, size_t alpn_len, const uint8_t *ca, size_t ca_len,
	const uint8_t *cert, size_t cert_len, const uint8_t *key, size_t key_len)
{
	hd_tls *tls = new_tls(socket, alpn, alpn_len);
	char name[254];
	if (!tls || tls->failed)
		return tls;
	if (!host_name(name, host, host_len)) {
		tls->failed = HD_TLS_BAD_HOST;
		return tls;
	}
	if (!with_connection(tls, (certificates){0, bytes_of(ca, ca_len),
			bytes_of(cert, cert_len), bytes_of(key, key_len)}))
		return tls;
	lib.SSL_set_connect_state(tls->ssl);
	X509_VERIFY_PARAM *check = lib.SSL_get0_param(tls->ssl);
	/* X509_V_FLAG_PARTIAL_CHAIN: a root that the caller adds need not sign itself. */
	lib.X509_VERIFY_PARAM_set_flags(check, 0x80000);
	/* X509_CHECK_FLAG_NO_PARTIAL_WILDCARDS, _NEVER_CHECK_SUBJECT (RFC 9525). */
	lib.X509_VERIFY_PARAM_set_hostflags(check, 4 | 32);
	/* An address is in the certificate as one, and is no name to send (RFC 6066). */
	if (!lib.X509_VERIFY_PARAM_set1_ip_asc(check, name)
		&& !(lib.X509_VERIFY_PARAM_set1_host(check, name, 0)
			&& lib.SSL_ctrl(tls->ssl, 55, 0, name)))
		tls->failed = HD_TLS_BAD_HOST;
	/* This one alone gives 0 when it succeeds. */
	if (alpn_len && lib.SSL_set_alpn_protos(tls->ssl, tls->alpn, (unsigned)alpn_len))
		tls->failed = HD_TLS_NO_PROTOCOL;
	return tls;
}

hd_tls *hd_tls_accept(intptr_t socket, const uint8_t *cert, size_t cert_len,
	const uint8_t *key, size_t key_len)
{
	hd_tls *tls = new_tls(socket, (const uint8_t *)HTTP_1_1, sizeof HTTP_1_1 - 1);
	if (!tls || tls->failed)
		return tls;
	if (with_connection(tls, (certificates){1, {NULL, 0}, bytes_of(cert, cert_len),
			bytes_of(key, key_len)}))
		lib.SSL_set_accept_state(tls->ssl);
	return tls;
}

/* What a call that gave `got`, 0 or less, means. */
static int64_t stopped(hd_tls *tls, int got)
{
	int why = lib.SSL_get_error(tls->ssl, got);
	if (why == 2) /* SSL_ERROR_WANT_READ */
		return HD_TLS_WANT_READ;
	if (why == 3) /* SSL_ERROR_WANT_WRITE */
		return HD_TLS_WANT_WRITE;
	if (why == 6 && lib.SSL_is_init_finished(tls->ssl)) /* SSL_ERROR_ZERO_RETURN */
		return 0;
	unsigned long reason = lib.ERR_peek_last_error() & 0xFFF;
	if (tls->error)
		tls->failed = HD_TLS_SOCKET - tls->error;
	else if (tls->ended)
		tls->failed = HD_TLS_TRUNCATED;
	else if (reason == 235 || reason == 1120) /* this side's, and the peer's alert */
		tls->failed = HD_TLS_NO_PROTOCOL;
	else
		switch (lib.SSL_get_verify_result(tls->ssl)) {
		case 0:
			tls->failed = HD_TLS_PROTOCOL;
			break;
		case 2: case 18: case 19: case 20: case 21: case 27:
			tls->failed = HD_TLS_UNTRUSTED;
			break;
		case 9: case 10:
			tls->failed = HD_TLS_EXPIRED;
			break;
		case 62: case 64:
			tls->failed = HD_TLS_WRONG_HOST;
			break;
		default:
			tls->failed = HD_TLS_REJECTED;
		}
	return tls->failed;
}

static int at_most(size_t len)
{
	return len < 1 << 30 ? (int)len : 1 << 30;
}

int64_t hd_tls_read(hd_tls *tls, uint8_t *to, size_t len)
{
	if (tls->failed)
		return tls->failed;
	lib.ERR_clear_error();
	int got = lib.SSL_read(tls->ssl, to, at_most(len));
	return got > 0 ? got : stopped(tls, got);
}

int64_t hd_tls_write(hd_tls *tls, const uint8_t *from, size_t len)
{
	const uint8_t *chosen;
	unsigned chosen_len;
	int got;
	if (tls->failed)
		return tls->failed;
	lib.ERR_clear_error();
	if (len) {
		got = lib.SSL_write(tls->ssl, from, at_most(len));
		if (got > 0)
			return got;
		/* 0 would be for ever: the peer's end is one for a writer too. */
		int64_t why = stopped(tls, got);
		return why ? why : (tls->failed = HD_TLS_TRUNCATED);
	}
	got = lib.SSL_do_handshake(tls->ssl);
	if (got <= 0)
		return stopped(tls, got);
	lib.SSL_get0_alpn_selected(tls->ssl, &chosen, &chosen_len);
	if (!chosen_len)
		return 0;
	int64_t place = place_of(tls->alpn, tls->alpn_len, chosen, chosen_len);
	/* A server that chose what nobody offered. */
	if (!place)
		tls->failed = HD_TLS_NO_PROTOCOL;
	return place ? place : tls->failed;
}

void hd_tls_close(hd_tls *tls)
{
	if (!tls)
		return;
	if (tls->ssl) {
		lib.ERR_clear_error();
		if (!tls->failed && lib.SSL_is_init_finished(tls->ssl))
			lib.SSL_shutdown(tls->ssl);
		lib.SSL_free(tls->ssl);
	}
	free(tls);
}
