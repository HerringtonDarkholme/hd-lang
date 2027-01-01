/* TLS on macOS: Secure Transport of Security.framework (tls.h), which calls back for the
 * bytes of the socket. Apple has nothing newer that works on a socket of the caller's:
 * Network.framework makes its own connections. So this speaks TLS 1.2 and no later.
 * Prior art: curl's former `vtls/sectransp.c`, and the `security-framework` crate. */
#include <CoreFoundation/CoreFoundation.h>
#include <Security/Security.h>
#include <Security/SecureTransport.h>
#include <dlfcn.h>
#include <errno.h>
#include <sys/socket.h>

#include "pem.h"

/* All of it is deprecated, with the advice to use Network.framework. */
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

#define SYMBOLS(X) \
	X(CFArrayAppendValue) X(CFArrayCreateMutable) X(CFArrayGetCount) \
	X(CFArrayGetValueAtIndex) X(CFDataCreate) X(CFDataGetBytePtr) X(CFDataGetLength) \
	X(CFDictionaryCreate) X(CFErrorGetCode) X(CFRelease) X(CFRetain) \
	X(CFStringCreateWithBytes) X(CFStringGetCString) X(kCFTypeArrayCallBacks) \
	X(kCFTypeDictionaryKeyCallBacks) X(kCFTypeDictionaryValueCallBacks) \
	X(SSLClose) X(SSLCopyALPNProtocols) X(SSLCopyPeerTrust) X(SSLCreateContext) \
	X(SSLHandshake) X(SSLRead) X(SSLSetALPNProtocols) X(SSLSetCertificate) \
	X(SSLSetConnection) X(SSLSetIOFuncs) X(SSLSetPeerDomainName) \
	X(SSLSetProtocolVersionMin) X(SSLSetSessionOption) X(SSLWrite) \
	X(SecCertificateCopyKey) X(SecCertificateCreateWithData) \
	X(SecKeyCopyExternalRepresentation) X(SecKeyCopyPublicKey) X(SecKeyCreateWithData) \
	X(SecPolicyCreateSSL) X(SecTrustEvaluateWithError) X(SecTrustSetAnchorCertificates) \
	X(SecTrustSetAnchorCertificatesOnly) X(SecTrustSetNetworkFetchAllowed) \
	X(SecTrustSetPolicies) X(kSecAttrKeyClass) X(kSecAttrKeyClassPrivate) \
	X(kSecAttrKeyType) X(kSecAttrKeyTypeECSECPrimeRandom) X(kSecAttrKeyTypeRSA)

#define POINTER(name) __typeof__(name) *name;
#define NAME(name) #name,
/* The framework has it since macOS 10.12, and its headers only lately. */
typedef SecIdentityRef create_identity(CFAllocatorRef, SecCertificateRef, SecKeyRef);
static struct { SYMBOLS(POINTER) create_identity *SecIdentityCreate; } lib;
static int opened;

/* A `context` is a `CFMutableArrayRef`, which counts its holders itself. */
struct hd_tls {
	SSLContextRef ssl;
	context *with; /* its certificates */
	int64_t failed;
	int64_t place;  /* of the chosen protocol */
	int64_t wants;  /* what the socket last had to wait for */
	size_t taken;   /* the caller's bytes that wait in Secure Transport */
	int socket, server, done;
	int error;      /* the socket's, or 0 */
	int ended;      /* whether the socket gave its end */
	CFStringRef host;
	size_t alpn_len;
	uint8_t alpn[];
};

/* --- The library --- */

static void open_library(void)
{
	static const char *const names[] = {SYMBOLS(NAME) "SecIdentityCreate"};
	/* It brings CoreFoundation, whose names `dlsym` finds through it. */
	void *library =
		dlopen("/System/Library/Frameworks/Security.framework/Security", RTLD_NOW | RTLD_LOCAL);
	if (!library)
		return;
	for (size_t k = 0; k < sizeof names / sizeof *names; k++) {
		void *symbol = dlsym(library, names[k]);
		if (!symbol)
			return;
		memcpy((char *)&lib + k * sizeof symbol, &symbol, sizeof symbol);
	}
	opened = 1;
}

static void drop(const void *object)
{
	if (object)
		lib.CFRelease(object);
}

static OSStatus socket_failed(hd_tls *tls, int64_t wait)
{
	if (errno == EAGAIN) {
		tls->wants = wait;
		return errSSLWouldBlock;
	}
	tls->error = errno;
	return errSSLClosedAbort;
}

static OSStatus socket_read(SSLConnectionRef connection, void *to, size_t *len)
{
	hd_tls *tls = (hd_tls *)connection;
	size_t want = *len;
	for (*len = 0; *len < want;) {
		ssize_t got = recv(tls->socket, (char *)to + *len, want - *len, 0);
		if (got == 0) {
			tls->ended = 1;
			return errSSLClosedNoNotify;
		}
		if (got > 0)
			*len += (size_t)got;
		else if (errno != EINTR)
			return socket_failed(tls, HD_TLS_WANT_READ);
	}
	return noErr;
}

static OSStatus socket_write(SSLConnectionRef connection, const void *from, size_t *len)
{
	hd_tls *tls = (hd_tls *)connection;
	size_t want = *len;
	for (*len = 0; *len < want;) {
		ssize_t got = send(tls->socket, (const char *)from + *len, want - *len, 0);
		if (got >= 0)
			*len += (size_t)got;
		else if (errno != EINTR)
			return socket_failed(tls, HD_TLS_WANT_WRITE);
	}
	return noErr;
}

/* --- Contexts --- */

static void hold_context(context *with)
{
	lib.CFRetain(with);
}

static void drop_context(context *with)
{
	lib.CFRelease(with);
}

/* The public key that `key` has or is, as its bytes. */
static CFDataRef public_bytes(SecKeyRef key)
{
	CFDataRef got = key ? lib.SecKeyCopyExternalRepresentation(key, NULL) : NULL;
	drop(key);
	return got;
}

static int same_data(CFDataRef a, const uint8_t *b, size_t len)
{
	return a && (size_t)lib.CFDataGetLength(a) == len
		&& !memcmp(lib.CFDataGetBytePtr(a), b, len);
}

/* The private key in `pem` that belongs to `own`, in this process's memory alone. */
static SecKeyRef key_of(SecCertificateRef own, bytes pem)
{
	CFDataRef public = public_bytes(lib.SecCertificateCopyKey(own));
	private_key key;
	SecKeyRef made = NULL;
	if (read_key(pem, &key) && public) {
		size_t public_len = (size_t)lib.CFDataGetLength(public);
		const void *names[] = {*lib.kSecAttrKeyType, *lib.kSecAttrKeyClass};
		const void *values[] = {key.kind == RSA_KEY ? *lib.kSecAttrKeyTypeRSA
			: *lib.kSecAttrKeyTypeECSECPrimeRandom, *lib.kSecAttrKeyClassPrivate};
		CFDictionaryRef kind = lib.CFDictionaryCreate(NULL, names, values, 2,
			lib.kCFTypeDictionaryKeyCallBacks, lib.kCFTypeDictionaryValueCallBacks);
		bytes own_form = key.own, outer, number, secret, tagged, point;
		size_t wide = (public_len - 1) / 2, room = public_len + wide;
		uint8_t *joined = NULL;
		if (key.kind == EC_KEY) {
			/* SEC 1 has the secret and maybe the point, and Apple wants both as
			 * X9.63 has them: 4, x, y, secret. */
			int good = take(&own_form, 0x30, &outer) && take(&outer, 2, &number)
				&& take(&outer, 4, &secret) && secret.len <= wide;
			take(&outer, 0xA0, &number);
			if (good && take(&outer, 0xA1, &tagged) && take(&tagged, 3, &point))
				good = point.len > 1 && same_data(public, point.at + 1, point.len - 1);
			if (good && (joined = calloc(1, room))) {
				memcpy(joined, lib.CFDataGetBytePtr(public), public_len);
				memcpy(joined + room - secret.len, secret.at, secret.len);
			}
			own_form = bytes_of(joined, joined ? room : 0);
		}
		CFDataRef data = own_form.len
			? lib.CFDataCreate(NULL, own_form.at, (CFIndex)own_form.len) : NULL;
		if (data && kind)
			made = lib.SecKeyCreateWithData(data, kind, NULL);
		CFDataRef its = made ? public_bytes(lib.SecKeyCopyPublicKey(made)) : NULL;
		if (made && !same_data(its, lib.CFDataGetBytePtr(public), public_len)) {
			drop(made);
			made = NULL;
		}
		drop(its);
		drop(data);
		drop(kind);
		if (joined)
			wipe_and_free(joined, room);
	}
	drop(public);
	wipe_and_free(key.der, key.der_len);
	return made;
}

/* The certificates of `pem`; with a `key`, the identity of the first and that in place of
 * the first, as `SSLSetCertificate` wants it. Null if one is malformed, or there is none. */
static CFMutableArrayRef read_certificates(bytes pem, const bytes *key)
{
	CFMutableArrayRef all = lib.CFArrayCreateMutable(NULL, 0, lib.kCFTypeArrayCallBacks);
	char label[32];
	uint8_t *der;
	size_t len;
	int got = 0, good = all != NULL;
	while (good && (got = next_block(&pem, label, &der, &len)) == 1) {
		if (!strcmp(label, "CERTIFICATE")) {
			CFDataRef data = lib.CFDataCreate(NULL, der, (CFIndex)len);
			SecCertificateRef one = data ? lib.SecCertificateCreateWithData(NULL, data) : NULL;
			const void *put = one;
			drop(data);
			if (one && key && !lib.CFArrayGetCount(all)) {
				SecKeyRef its = key_of(one, *key);
				put = its ? lib.SecIdentityCreate(NULL, one, its) : NULL;
				drop(its);
				drop(one);
			}
			if ((good = put != NULL))
				lib.CFArrayAppendValue(all, put);
			drop(put);
		}
		wipe_and_free(der, len);
	}
	if (good && got == 0 && lib.CFArrayGetCount(all))
		return all;
	drop(all);
	return NULL;
}

/* Two arrays, either of which may be empty: the added roots, and the own chain. */
static context *new_context(const certificates *from, int64_t *failed)
{
	CFMutableArrayRef both = lib.CFArrayCreateMutable(NULL, 0, lib.kCFTypeArrayCallBacks);
	for (int own = 0; both && own < 2; own++) {
		int given = own ? has_identity(from) : from->roots.len > 0;
		CFMutableArrayRef one = !given
			? lib.CFArrayCreateMutable(NULL, 0, lib.kCFTypeArrayCallBacks)
			: own ? read_certificates(from->cert, &from->key)
			: read_certificates(from->roots, NULL);
		if (!one) {
			*failed = own ? HD_TLS_BAD_IDENTITY : HD_TLS_BAD_ROOTS;
			drop(both);
			return NULL;
		}
		lib.CFArrayAppendValue(both, one);
		drop(one);
	}
	return (context *)both;
}

static CFArrayRef roots_of(const context *with)
{
	return lib.CFArrayGetValueAtIndex((CFArrayRef)with, 0);
}

static CFArrayRef own_of(const context *with)
{
	return lib.CFArrayGetValueAtIndex((CFArrayRef)with, 1);
}

/* --- Connections --- */

/* Lets `tls` offer, or choose, the protocols of `alpn`. */
static int set_protocols(hd_tls *tls)
{
	CFMutableArrayRef names = lib.CFArrayCreateMutable(NULL, 0, lib.kCFTypeArrayCallBacks);
	int good = names != NULL;
	for (size_t at = 0; good && at < tls->alpn_len; at += 1 + (size_t)tls->alpn[at]) {
		CFStringRef one = tls->alpn_len - at - 1 < tls->alpn[at] ? NULL
			: lib.CFStringCreateWithBytes(NULL, tls->alpn + at + 1, tls->alpn[at],
				kCFStringEncodingASCII, 0);
		if ((good = one != NULL))
			lib.CFArrayAppendValue(names, one);
		drop(one);
	}
	good = good && lib.SSLSetALPNProtocols(tls->ssl, names) == noErr;
	drop(names);
	return good;
}

/* The first place in `alpn` of a protocol that the peer named, 0 if it named none, or
 * -1 if it named others alone. */
static int64_t common_protocol(hd_tls *tls)
{
	CFArrayRef names = NULL;
	char name[256];
	int64_t best = 0;
	if (lib.SSLCopyALPNProtocols(tls->ssl, &names) != noErr || !names)
		return 0;
	CFIndex count = lib.CFArrayGetCount(names);
	for (CFIndex k = 0; k < count; k++) {
		CFStringRef one = lib.CFArrayGetValueAtIndex(names, k);
		int64_t place = lib.CFStringGetCString(one, name, sizeof name, kCFStringEncodingASCII)
			? place_of(tls->alpn, tls->alpn_len, (uint8_t *)name, strlen(name)) : 0;
		if (place && (best <= 0 || place < best))
			best = place;
		else if (!best)
			best = -1;
	}
	drop(names);
	return best;
}

static hd_tls *new_tls(intptr_t socket, int server, const uint8_t *alpn, size_t alpn_len)
{
	static pthread_once_t once = PTHREAD_ONCE_INIT;
	hd_tls *tls = calloc(1, sizeof *tls + alpn_len);
	if (!tls)
		return NULL;
	tls->socket = (int)socket;
	tls->server = server;
	tls->alpn_len = alpn_len;
	if (alpn_len)
		memcpy(tls->alpn, alpn, alpn_len);
	pthread_once(&once, open_library);
	tls->failed = opened ? 0 : HD_TLS_NO_LIBRARY;
	return tls;
}

/* Gives `tls` its certificates and its connection. Gives 0 if it can't. */
static int with_connection(hd_tls *tls, certificates from)
{
	int64_t failed = HD_TLS_PROTOCOL;
	int yes = 1;
	tls->with = context_for(&from, &failed);
	if (tls->with)
		tls->ssl = lib.SSLCreateContext(NULL, tls->server ? kSSLServerSide : kSSLClientSide,
			kSSLStreamType);
	int good = tls->ssl && lib.SSLSetIOFuncs(tls->ssl, socket_read, socket_write) == noErr
		&& lib.SSLSetConnection(tls->ssl, tls) == noErr
		&& lib.SSLSetProtocolVersionMin(tls->ssl, kTLSProtocol12) == noErr;
	tls->failed = good ? 0 : failed;
	/* A client sends these to a server that asks for them. */
	if (good && lib.CFArrayGetCount(own_of(tls->with))
		&& lib.SSLSetCertificate(tls->ssl, own_of(tls->with)) != noErr) {
		tls->failed = HD_TLS_BAD_IDENTITY;
		good = 0;
	}
	/* A write to a connection that is gone would end a process that handles no
	 * SIGPIPE. A socket that is none says so at the first read. */
	setsockopt(tls->socket, SOL_SOCKET, SO_NOSIGPIPE, &yes, sizeof yes);
	return good;
}

hd_tls *hd_tls_connect(intptr_t socket, const uint8_t *host, size_t host_len,
	const uint8_t *alpn, size_t alpn_len, const uint8_t *ca, size_t ca_len,
	const uint8_t *cert, size_t cert_len, const uint8_t *key, size_t key_len)
{
	hd_tls *tls = new_tls(socket, 0, alpn, alpn_len);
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
	size_t len = strlen(name);
	tls->host = lib.CFStringCreateWithBytes(NULL, (uint8_t *)name, (CFIndex)len,
		kCFStringEncodingASCII, 0);
	if (!tls->host || lib.SSLSetPeerDomainName(tls->ssl, name, len) != noErr)
		tls->failed = HD_TLS_BAD_HOST;
	/* The certificate is checked here, and not by Secure Transport, which knows no
	 * added roots. */
	else if (lib.SSLSetSessionOption(tls->ssl, kSSLSessionOptionBreakOnServerAuth, 1) != noErr)
		tls->failed = HD_TLS_PROTOCOL;
	else if (alpn_len && !set_protocols(tls))
		tls->failed = HD_TLS_NO_PROTOCOL;
	return tls;
}

hd_tls *hd_tls_accept(intptr_t socket, const uint8_t *cert, size_t cert_len,
	const uint8_t *key, size_t key_len)
{
	hd_tls *tls = new_tls(socket, 1, (const uint8_t *)HTTP_1_1, sizeof HTTP_1_1 - 1);
	if (!tls || tls->failed || !with_connection(tls, (certificates){1, {NULL, 0},
			bytes_of(cert, cert_len), bytes_of(key, key_len)}))
		return tls;
	if (lib.SSLSetSessionOption(tls->ssl, kSSLSessionOptionBreakOnClientHello, 1) != noErr)
		tls->failed = HD_TLS_PROTOCOL;
	return tls;
}

/* What the system says of the server's certificate, as 0 or a code. It fetches nothing,
 * which would wait. */
static int64_t peer_fault(hd_tls *tls)
{
	SecTrustRef trust = NULL;
	CFErrorRef error = NULL;
	SecPolicyRef policy = lib.SecPolicyCreateSSL(1, tls->host);
	int64_t fault = HD_TLS_REJECTED;
	if (policy && lib.SSLCopyPeerTrust(tls->ssl, &trust) == noErr && trust
		&& lib.SecTrustSetPolicies(trust, policy) == noErr
		&& lib.SecTrustSetAnchorCertificates(trust, roots_of(tls->with)) == noErr
		&& lib.SecTrustSetAnchorCertificatesOnly(trust, 0) == noErr
		&& lib.SecTrustSetNetworkFetchAllowed(trust, 0) == noErr) {
		if (lib.SecTrustEvaluateWithError(trust, &error))
			fault = 0;
		else
			switch (error ? lib.CFErrorGetCode(error) : 0) {
			case errSecCreateChainFailed:
			case errSecNotTrusted:
			case errSecInvalidRoot:
				fault = HD_TLS_UNTRUSTED;
				break;
			case errSecCertificateExpired:
			case errSecCertificateNotValidYet:
				fault = HD_TLS_EXPIRED;
				break;
			case errSecHostNameMismatch:
				fault = HD_TLS_WRONG_HOST;
				break;
			default:
				break;
			}
	}
	drop(error);
	drop(trust);
	drop(policy);
	return fault;
}

/* What `status`, which is no success, means. */
static int64_t stopped(hd_tls *tls, OSStatus status)
{
	if (status == errSSLWouldBlock)
		return tls->wants;
	tls->failed = tls->error ? HD_TLS_SOCKET - tls->error
		: tls->ended ? HD_TLS_TRUNCATED
		: HD_TLS_PROTOCOL;
	return tls->failed;
}

static int64_t handshake(hd_tls *tls)
{
	while (!tls->done) {
		OSStatus status = lib.SSLHandshake(tls->ssl);
		if (status == errSSLPeerAuthCompleted && !tls->server) {
			if ((tls->failed = peer_fault(tls)))
				return tls->failed;
		} else if (status == errSSLClientHelloReceived) {
			tls->place = common_protocol(tls);
			if (tls->place < 0 || (tls->place && !set_protocols(tls)))
				return tls->failed = HD_TLS_NO_PROTOCOL;
		} else if (status != noErr) {
			return stopped(tls, status);
		} else {
			if (!tls->server && (tls->place = common_protocol(tls)) < 0)
				return tls->failed = HD_TLS_NO_PROTOCOL;
			tls->done = 1;
		}
	}
	return 0;
}

int64_t hd_tls_read(hd_tls *tls, uint8_t *to, size_t len)
{
	int64_t wait;
	size_t got = 0;
	if (tls->failed)
		return tls->failed;
	if ((wait = handshake(tls)))
		return wait;
	OSStatus status = lib.SSLRead(tls->ssl, to, len, &got);
	if (got)
		return (int64_t)got;
	if (status == errSSLClosedGraceful && !tls->ended)
		return 0;
	return status == noErr ? HD_TLS_WANT_READ : stopped(tls, status);
}

int64_t hd_tls_write(hd_tls *tls, const uint8_t *from, size_t len)
{
	int64_t wait;
	size_t got = 0;
	if (tls->failed)
		return tls->failed;
	if ((wait = handshake(tls)))
		return wait;
	if (!len)
		return tls->place;
	/* Once it took bytes it has them all, sent or not, and a write of none sends on. */
	OSStatus status = lib.SSLWrite(tls->ssl, from,
		tls->taken ? 0 : len < 16384 ? len : 16384, &got);
	if (!tls->taken)
		tls->taken = got;
	if (status != noErr)
		return stopped(tls, status);
	got = tls->taken;
	tls->taken = 0;
	return got ? (int64_t)got : (tls->failed = HD_TLS_PROTOCOL);
}

void hd_tls_close(hd_tls *tls)
{
	if (!tls)
		return;
	if (tls->ssl) {
		if (tls->done && !tls->failed)
			lib.SSLClose(tls->ssl);
		lib.CFRelease(tls->ssl);
	}
	if (tls->with)
		drop_context(tls->with);
	if (tls->host)
		lib.CFRelease(tls->host);
	free(tls);
}
