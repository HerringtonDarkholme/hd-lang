/* TLS on Windows: Schannel (tls.h), which encrypts buffers and leaves the socket and
 * the records' edges to its caller, and the system's own check of certificates.
 * Prior art: curl's `vtls/schannel.c`, .NET's `SslStreamPal.Windows`. */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <winternl.h>
#define SECURITY_WIN32
#define SCHANNEL_USE_BLACKLISTS
#include <security.h>
#include <schannel.h>
#include <wincrypt.h>
#include <ncrypt.h>

#include "pem.h"

#ifndef CERT_CHAIN_EXCLUSIVE_ENABLE_CA_FLAG
#define CERT_CHAIN_EXCLUSIVE_ENABLE_CA_FLAG 1
#endif

/* crypt32.dll, then ncrypt.dll, then ws2_32.dll. */
#define CRYPT(X) \
	X(PCCERT_CONTEXT, CertCreateCertificateContext, (DWORD, const BYTE *, DWORD)) \
	X(BOOL, CertFreeCertificateContext, (PCCERT_CONTEXT)) \
	X(HCERTSTORE, CertOpenStore, (LPCSTR, DWORD, HCRYPTPROV_LEGACY, DWORD, const void *)) \
	X(BOOL, CertCloseStore, (HCERTSTORE, DWORD)) \
	X(BOOL, CertAddCertificateContextToStore, \
		(HCERTSTORE, PCCERT_CONTEXT, DWORD, PCCERT_CONTEXT *)) \
	X(PCCERT_CONTEXT, CertEnumCertificatesInStore, (HCERTSTORE, PCCERT_CONTEXT)) \
	X(BOOL, CertSetCertificateContextProperty, \
		(PCCERT_CONTEXT, DWORD, DWORD, const void *)) \
	X(BOOL, CertGetCertificateContextProperty, (PCCERT_CONTEXT, DWORD, void *, DWORD *)) \
	X(BOOL, CryptAcquireCertificatePrivateKey, (PCCERT_CONTEXT, DWORD, void *, \
		HCRYPTPROV_OR_NCRYPT_KEY_HANDLE *, DWORD *, BOOL *)) \
	X(BOOL, CertCreateCertificateChainEngine, \
		(PCERT_CHAIN_ENGINE_CONFIG, HCERTCHAINENGINE *)) \
	X(VOID, CertFreeCertificateChainEngine, (HCERTCHAINENGINE)) \
	X(BOOL, CertGetCertificateChain, (HCERTCHAINENGINE, PCCERT_CONTEXT, LPFILETIME, \
		HCERTSTORE, PCERT_CHAIN_PARA, DWORD, LPVOID, PCCERT_CHAIN_CONTEXT *)) \
	X(VOID, CertFreeCertificateChain, (PCCERT_CHAIN_CONTEXT)) \
	X(BOOL, CertVerifyCertificateChainPolicy, (LPCSTR, PCCERT_CHAIN_CONTEXT, \
		PCERT_CHAIN_POLICY_PARA, PCERT_CHAIN_POLICY_STATUS)) \
	X(PCERT_EXTENSION, CertFindExtension, (LPCSTR, DWORD, CERT_EXTENSION *)) \
	X(BOOL, CryptDecodeObjectEx, (DWORD, LPCSTR, const BYTE *, DWORD, DWORD, \
		PCRYPT_DECODE_PARA, void *, DWORD *))
#define NCRYPT(X) \
	X(SECURITY_STATUS, NCryptOpenStorageProvider, (NCRYPT_PROV_HANDLE *, LPCWSTR, DWORD)) \
	X(SECURITY_STATUS, NCryptImportKey, (NCRYPT_PROV_HANDLE, NCRYPT_KEY_HANDLE, LPCWSTR, \
		NCryptBufferDesc *, NCRYPT_KEY_HANDLE *, PBYTE, DWORD, DWORD)) \
	X(SECURITY_STATUS, NCryptFreeObject, (NCRYPT_HANDLE))
#define SOCKETS(X) \
	X(int, recv, (SOCKET, char *, int, int)) \
	X(int, send, (SOCKET, const char *, int, int)) \
	X(int, WSAGetLastError, (void)) \
	X(INT, InetPtonW, (INT, PCWSTR, PVOID))

#define POINTER(result, name, arguments) result (WINAPI *name) arguments;
#define NAME(result, name, arguments) #name,
static struct { CRYPT(POINTER) NCRYPT(POINTER) SOCKETS(POINTER) } lib;
static PSecurityFunctionTableW sspi;

struct context {
	LONG holders;
	CredHandle credentials;
	PCCERT_CONTEXT own;      /* this side's certificate, or null */
	HCERTSTORE chain;        /* with the rest of its chain */
	HCERTSTORE roots;        /* a client's added ones */
	HCERTCHAINENGINE engine; /* which trusts those alone, or null without them */
};

struct hd_tls {
	SOCKET socket;
	int64_t failed;
	context *of;
	CtxtHandle handle;
	SecPkgContext_StreamSizes sizes;
	int server, started, done; /* the handshake */
	int unmet; /* whether the server asked for a certificate that is not there */
	int asks;  /* whether Schannel needs more than `in` has */
	int ended; /* whether the peer said that TLS ends */
	/* What came: `plain` bytes at `plain_at` for the caller, and from `in_at` what is
	 * still encrypted. */
	uint8_t *in;
	size_t in_at, in_len, in_room, plain_at, plain;
	/* What the socket is to take, and how many of the caller's bytes that holds. */
	uint8_t *out;
	size_t out_at, out_len, out_room, taken;
	WCHAR host[254];
	size_t alpn_len;
	uint8_t alpn[1];
};

/* --- The libraries --- */

static BOOL CALLBACK open_library(PINIT_ONCE once, void *nothing, void **out)
{
	static const struct {
		const WCHAR *file;
		const char *const names[20];
	} files[] = {
		{L"crypt32.dll", {CRYPT(NAME)}},
		{L"ncrypt.dll", {NCRYPT(NAME)}},
		{L"ws2_32.dll", {SOCKETS(NAME)}},
	};
	char *to = (char *)&lib;
	HMODULE library;
	(void)once, (void)nothing, (void)out;
	for (size_t f = 0; f < 3; f++) {
		library = LoadLibraryExW(files[f].file, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
		for (size_t k = 0; library && files[f].names[k]; k++) {
			FARPROC function = GetProcAddress(library, files[f].names[k]);
			if (!function)
				return TRUE;
			memcpy(to, &function, sizeof function);
			to += sizeof function;
		}
	}
	library = LoadLibraryExW(L"secur32.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
	if (library && to == (char *)(&lib + 1)) {
		INIT_SECURITY_INTERFACE_W table = (INIT_SECURITY_INTERFACE_W)(void *)
			GetProcAddress(library, "InitSecurityInterfaceW");
		sspi = table ? table() : NULL;
	}
	return TRUE;
}

/* --- Contexts --- */

/* Adds each certificate of `pem` to `store`, and gives the first to `own`, if that is not
 * null. Gives 0 if one is malformed, or there is none. */
static int add_certificates(HCERTSTORE store, bytes pem, PCCERT_CONTEXT *own)
{
	char label[32];
	uint8_t *der;
	size_t len;
	int got, count = 0;
	while ((got = next_block(&pem, label, &der, &len)) == 1) {
		int good = 1;
		if (!strcmp(label, "CERTIFICATE")) {
			PCCERT_CONTEXT one =
				lib.CertCreateCertificateContext(X509_ASN_ENCODING, der, (DWORD)len);
			good = one && lib.CertAddCertificateContextToStore(store, one,
				CERT_STORE_ADD_ALWAYS, count == 0 ? own : NULL);
			if (one)
				lib.CertFreeCertificateContext(one);
			count++;
		}
		wipe_and_free(der, len);
		if (!good)
			return 0;
	}
	return got == 0 && count > 0;
}

/* Schannel sends the rest of an own chain only if it finds that in a store of the
 * system's. So this puts it in the user's store of authorities between, where it stays
 * and makes nobody trust it; .NET does that too. If the store takes none, the peer may
 * still know them. */
static void keep_chain(HCERTSTORE chain, PCCERT_CONTEXT own)
{
	HCERTSTORE kept = lib.CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0,
		CERT_SYSTEM_STORE_CURRENT_USER, L"CA");
	PCCERT_CONTEXT one = NULL;
	while (kept && (one = lib.CertEnumCertificatesInStore(chain, one)))
		if (one->cbCertEncoded != own->cbCertEncoded
			|| memcmp(one->pbCertEncoded, own->pbCertEncoded, own->cbCertEncoded))
			lib.CertAddCertificateContextToStore(kept, one, CERT_STORE_ADD_NEW, NULL);
	if (kept)
		lib.CertCloseStore(kept, 0);
}

/* Writes the head of a DER value of `len` bytes that end at `at`, before them. */
static uint8_t *head(uint8_t *at, uint8_t tag, size_t len)
{
	int more = len >= 0x80;
	size_t rest = len;
	do
		*--at = (uint8_t)rest;
	while (rest >>= 8);
	if (more) {
		size_t digits = len > 0xFFFFFF ? 4 : len > 0xFFFF ? 3 : len > 0xFF ? 2 : 1;
		*--at = (uint8_t)(0x80 | digits);
	}
	*--at = tag;
	return at;
}

/* Gives `own` its private key. Schannel works in a process of the system, which takes no
 * key of this one's memory: the key has to be in the user's store, where the system
 * encrypts it. Its name is the certificate's hash, so each start of a program writes the
 * same one again. */
static int add_key(PCCERT_CONTEXT own, bytes pem)
{
	WCHAR provider[] = MS_KEY_STORAGE_PROVIDER, name[48] = L"hd-tls-";
	BYTE hash[20];
	DWORD hash_len = sizeof hash;
	NCRYPT_PROV_HANDLE store = 0;
	NCRYPT_KEY_HANDLE kept = 0;
	HCRYPTPROV_OR_NCRYPT_KEY_HANDLE same = 0;
	private_key key;
	int good = 0;
	if (read_key(pem, &key)
		&& lib.CertGetCertificateContextProperty(own, CERT_SHA1_HASH_PROP_ID, hash, &hash_len)
		&& !lib.NCryptOpenStorageProvider(&store, provider, 0)) {
		for (size_t k = 0; k < 40; k++)
			name[7 + k] = L"0123456789abcdef"[hash[k / 2] >> (k % 2 ? 0 : 4) & 15];
		/* PKCS #8 about the key's own form: SEQUENCE { 0, { algorithm }, OCTETS }. */
		const uint8_t *oid = key.kind == RSA_KEY ? RSA_OID : EC_OID;
		size_t oid_len = key.kind == RSA_KEY ? sizeof RSA_OID : sizeof EC_OID;
		size_t room = key.own.len + key.curve.len + 64;
		uint8_t *der = malloc(room), *end = der + room, *at = end;
		if (der) {
			at -= key.own.len;
			memcpy(at, key.own.at, key.own.len);
			at = head(at, 4, key.own.len);
			uint8_t *algorithm = at;
			if (key.kind == RSA_KEY) {
				*--at = 0;
				*--at = 5;
			} else {
				at -= key.curve.len;
				memcpy(at, key.curve.at, key.curve.len);
			}
			at -= oid_len;
			memcpy(at, oid, oid_len);
			at = head(at, 6, oid_len);
			at = head(at, 0x30, (size_t)(algorithm - at));
			*--at = 0;
			*--at = 1;
			*--at = 2;
			at = head(at, 0x30, (size_t)(end - at));
			NCryptBuffer named = {(ULONG)((wcslen(name) + 1) * sizeof *name),
				NCRYPTBUFFER_PKCS_KEY_NAME, name};
			NCryptBufferDesc names = {NCRYPTBUFFER_VERSION, 1, &named};
			CRYPT_KEY_PROV_INFO info = {0};
			info.pwszContainerName = name;
			info.pwszProvName = provider;
			good = !lib.NCryptImportKey(store, 0, NCRYPT_PKCS8_PRIVATE_KEY_BLOB, &names, &kept,
				at, (DWORD)(end - at), NCRYPT_OVERWRITE_KEY_FLAG | NCRYPT_SILENT_FLAG)
				&& lib.CertSetCertificateContextProperty(own, CERT_KEY_PROV_INFO_PROP_ID, 0, &info)
				/* And it is the key of this certificate. */
				&& lib.CryptAcquireCertificatePrivateKey(own, CRYPT_ACQUIRE_CACHE_FLAG
					| CRYPT_ACQUIRE_COMPARE_KEY_FLAG | CRYPT_ACQUIRE_SILENT_FLAG
					| CRYPT_ACQUIRE_ONLY_NCRYPT_KEY_FLAG, NULL, &same, NULL, NULL);
			wipe_and_free(der, room);
		}
	}
	if (kept)
		lib.NCryptFreeObject(kept);
	if (store)
		lib.NCryptFreeObject(store);
	wipe_and_free(key.der, key.der_len);
	return good;
}

static int add_credentials(context *ctx, int server)
{
	DWORD versions = server ? SP_PROT_TLS1_2_SERVER | SP_PROT_TLS1_3_SERVER
		: SP_PROT_TLS1_2_CLIENT | SP_PROT_TLS1_3_CLIENT;
	/* This checks the peer itself, and lends it no identity of the user's. */
	DWORD flags = SCH_USE_STRONG_CRYPTO
		| (server ? 0 : SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS);
	TLS_PARAMETERS parameters = {0};
	SCH_CREDENTIALS now = {0};
	SCHANNEL_CRED old = {0};
	WCHAR package[] = UNISP_NAME_W;
	parameters.grbitDisabledProtocols = ~versions;
	now.dwVersion = SCH_CREDENTIALS_VERSION;
	now.dwFlags = flags;
	now.cTlsParameters = 1;
	now.pTlsParameters = &parameters;
	now.cCreds = ctx->own != NULL;
	now.paCred = &ctx->own;
	/* Before Windows 10's 1809, which has no TLS 1.3. */
	old.dwVersion = SCHANNEL_CRED_VERSION;
	old.dwFlags = flags;
	old.grbitEnabledProtocols = versions & (SP_PROT_TLS1_2_SERVER | SP_PROT_TLS1_2_CLIENT);
	old.cCreds = now.cCreds;
	old.paCred = &ctx->own;
	void *const forms[] = {&now, &old};
	for (int k = 0; k < 2; k++)
		if (!sspi->AcquireCredentialsHandleW(NULL, package,
				server ? SECPKG_CRED_INBOUND : SECPKG_CRED_OUTBOUND, NULL, forms[k], NULL, NULL,
				&ctx->credentials, NULL))
			return 1;
	return 0;
}

static void hold_context(context *ctx)
{
	InterlockedIncrement(&ctx->holders);
}

static void drop_context(context *ctx)
{
	if (InterlockedDecrement(&ctx->holders))
		return;
	if (SecIsValidHandle(&ctx->credentials))
		sspi->FreeCredentialsHandle(&ctx->credentials);
	if (ctx->engine)
		lib.CertFreeCertificateChainEngine(ctx->engine);
	if (ctx->own)
		lib.CertFreeCertificateContext(ctx->own);
	if (ctx->chain)
		lib.CertCloseStore(ctx->chain, 0);
	if (ctx->roots)
		lib.CertCloseStore(ctx->roots, 0);
	free(ctx);
}

static HCERTSTORE new_store(void)
{
	return lib.CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
}

static context *new_context(const certificates *from, int64_t *failed)
{
	context *ctx = calloc(1, sizeof *ctx);
	int good = 1;
	if (!ctx)
		return NULL;
	ctx->holders = 1;
	SecInvalidateHandle(&ctx->credentials);
	if (from->roots.len) {
		CERT_CHAIN_ENGINE_CONFIG only = {0};
		only.cbSize = sizeof only;
		only.hExclusiveRoot = ctx->roots = new_store();
		/* An added root need not sign itself. */
		only.dwExclusiveFlags = CERT_CHAIN_EXCLUSIVE_ENABLE_CA_FLAG;
		good = ctx->roots && add_certificates(ctx->roots, from->roots, NULL)
			&& lib.CertCreateCertificateChainEngine(&only, &ctx->engine);
		*failed = HD_TLS_BAD_ROOTS;
	}
	if (good && has_identity(from)) {
		ctx->chain = new_store();
		good = ctx->chain && add_certificates(ctx->chain, from->cert, &ctx->own)
			&& add_key(ctx->own, from->key);
		if (good)
			keep_chain(ctx->chain, ctx->own);
		*failed = HD_TLS_BAD_IDENTITY;
	}
	if (good && add_credentials(ctx, from->server))
		return ctx;
	if (good)
		*failed = ctx->own ? HD_TLS_BAD_IDENTITY : HD_TLS_NO_LIBRARY;
	drop_context(ctx);
	return NULL;
}

/* --- The socket --- */

/* Makes room for `more` bytes after the first `len` of `room`. */
static int grow(uint8_t **at, size_t *room, size_t len, size_t more)
{
	if (*room - len >= more)
		return 1;
	size_t want = *room * 2 > len + more ? *room * 2 : len + more;
	uint8_t *now = realloc(*at, want);
	if (!now)
		return 0;
	*at = now;
	*room = want;
	return 1;
}

static int64_t fail(hd_tls *tls, int64_t why)
{
	return tls->failed = why;
}

static int64_t socket_failed(hd_tls *tls, int64_t wait)
{
	int error = lib.WSAGetLastError();
	return error == WSAEWOULDBLOCK ? wait : fail(tls, HD_TLS_SOCKET - error);
}

/* Sends what waits for the socket: 0 when nothing does any more. */
static int64_t flush(hd_tls *tls)
{
	while (tls->out_at < tls->out_len) {
		size_t left = tls->out_len - tls->out_at;
		int got = lib.send(tls->socket, (char *)tls->out + tls->out_at,
			left < 1 << 30 ? (int)left : 1 << 30, 0);
		if (got < 0)
			return socket_failed(tls, HD_TLS_WANT_WRITE);
		tls->out_at += (size_t)got;
	}
	tls->out_at = tls->out_len = 0;
	return 0;
}

/* Puts more of what comes after `in`. Nothing of `plain` is left. */
static int64_t fill(hd_tls *tls)
{
	/* A record and its head: a larger message grows the room as it comes. */
	const size_t least = 16384 + 512;
	if (tls->in_at) {
		tls->in_len -= tls->in_at;
		memmove(tls->in, tls->in + tls->in_at, tls->in_len);
		tls->in_at = 0;
	}
	if (tls->in_room - tls->in_len < 1024
		&& !grow(&tls->in, &tls->in_room, tls->in_len, least))
		return fail(tls, HD_TLS_PROTOCOL);
	size_t room = tls->in_room - tls->in_len;
	int got = lib.recv(tls->socket, (char *)tls->in + tls->in_len,
		room < 1 << 30 ? (int)room : 1 << 30, 0);
	if (got < 0)
		return socket_failed(tls, HD_TLS_WANT_READ);
	if (got == 0)
		return fail(tls, HD_TLS_TRUNCATED);
	tls->in_len += (size_t)got;
	tls->asks = 0;
	return 0;
}

/* Whether what is at `in_at` can be a record. Of a peer that speaks no TLS, Schannel may
 * take two bytes for a length, and ask for more without end. */
static int is_record(const hd_tls *tls)
{
	const uint8_t *at = tls->in + tls->in_at;
	size_t len = tls->in_len - tls->in_at;
	return !len || (at[0] >= 20 && at[0] <= 24 && (len < 2 || at[1] == 3));
}

/* --- The handshake --- */

/* Whether the certificate names the address `host`. The system's own check knows names. */
static int names_address(PCCERT_CONTEXT peer, const uint8_t *address, DWORD len)
{
	PCERT_INFO info = peer->pCertInfo;
	PCERT_EXTENSION names =
		lib.CertFindExtension(szOID_SUBJECT_ALT_NAME2, info->cExtension, info->rgExtension);
	CERT_ALT_NAME_INFO *all = NULL;
	DWORD size = 0;
	int found = 0;
	if (!names || !lib.CryptDecodeObjectEx(X509_ASN_ENCODING, X509_ALTERNATE_NAME,
			names->Value.pbData, names->Value.cbData, CRYPT_DECODE_ALLOC_FLAG, NULL, &all, &size))
		return 0;
	for (DWORD k = 0; k < all->cAltEntry; k++) {
		CERT_ALT_NAME_ENTRY *one = &all->rgAltEntry[k];
		found |= one->dwAltNameChoice == CERT_ALT_NAME_IP_ADDRESS
			&& one->IPAddress.cbData == len && !memcmp(one->IPAddress.pbData, address, len);
	}
	LocalFree(all);
	return found;
}

/* What `engine` says of the peer's certificate, as 0 or a code. */
static int64_t chain_fault(hd_tls *tls, PCCERT_CONTEXT peer, HCERTCHAINENGINE engine,
	DWORD ignore)
{
	char usage[] = szOID_PKIX_KP_SERVER_AUTH;
	LPSTR usages[] = {usage};
	CERT_CHAIN_PARA para = {0};
	PCCERT_CHAIN_CONTEXT chain = NULL;
	HTTPSPolicyCallbackData https = {0};
	CERT_CHAIN_POLICY_PARA policy = {0};
	CERT_CHAIN_POLICY_STATUS status = {0};
	para.cbSize = sizeof para;
	para.RequestedUsage.Usage.cUsageIdentifier = 1;
	para.RequestedUsage.Usage.rgpszUsageIdentifier = usages;
	if (!lib.CertGetCertificateChain(engine, peer, NULL, peer->hCertStore, &para, 0, NULL,
			&chain))
		return HD_TLS_REJECTED;
	https.cbStruct = sizeof https;
	https.dwAuthType = AUTHTYPE_SERVER;
	https.fdwChecks = ignore;
	https.pwszServerName = tls->host;
	policy.cbSize = sizeof policy;
	policy.pvExtraPolicyPara = &https;
	status.cbSize = sizeof status;
	/* As Go does: first the chain itself, and then what HTTPS asks of it. */
	DWORD fault = chain->TrustStatus.dwErrorStatus;
	BOOL asked =
		lib.CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain, &policy, &status);
	lib.CertFreeCertificateChain(chain);
	if (fault & (CERT_TRUST_IS_UNTRUSTED_ROOT | CERT_TRUST_IS_PARTIAL_CHAIN))
		return HD_TLS_UNTRUSTED;
	if (fault & CERT_TRUST_IS_NOT_TIME_VALID)
		return HD_TLS_EXPIRED;
	if (fault || !asked)
		return HD_TLS_REJECTED;
	switch (status.dwError) {
	case 0:
		return 0;
	case (DWORD)CERT_E_UNTRUSTEDROOT:
	case (DWORD)CERT_E_CHAINING:
		return HD_TLS_UNTRUSTED;
	case (DWORD)CERT_E_EXPIRED:
		return HD_TLS_EXPIRED;
	case (DWORD)CERT_E_CN_NO_MATCH:
		return HD_TLS_WRONG_HOST;
	default:
		return HD_TLS_REJECTED;
	}
}

static int64_t peer_fault(hd_tls *tls)
{
	PCCERT_CONTEXT peer = NULL;
	uint8_t address[16];
	DWORD len = lib.InetPtonW(AF_INET, tls->host, address) == 1 ? 4
		: lib.InetPtonW(AF_INET6, tls->host, address) == 1 ? 16 : 0;
	DWORD ignore = len ? 0x1000 : 0; /* SECURITY_FLAG_IGNORE_CERT_CN_INVALID */
	if (sspi->QueryContextAttributesW(&tls->handle, SECPKG_ATTR_REMOTE_CERT_CONTEXT, &peer)
		|| !peer)
		return HD_TLS_REJECTED;
	int64_t fault = chain_fault(tls, peer, NULL, ignore);
	if (fault && tls->of->engine)
		fault = chain_fault(tls, peer, tls->of->engine, ignore);
	if (!fault && len && !names_address(peer, address, len))
		fault = HD_TLS_WRONG_HOST;
	lib.CertFreeCertificateContext(peer);
	return fault;
}

/* One call of Schannel with `in`. Gives its status, and puts what it says to the peer
 * after `out`. */
static SECURITY_STATUS step(hd_tls *tls, SecBufferDesc *given)
{
	const DWORD client = ISC_REQ_SEQUENCE_DETECT | ISC_REQ_REPLAY_DETECT
		| ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM
		| ISC_REQ_USE_SUPPLIED_CREDS | ISC_REQ_EXTENDED_ERROR;
	const DWORD server = ASC_REQ_SEQUENCE_DETECT | ASC_REQ_REPLAY_DETECT
		| ASC_REQ_CONFIDENTIALITY | ASC_REQ_ALLOCATE_MEMORY | ASC_REQ_STREAM
		| ASC_REQ_EXTENDED_ERROR;
	SecBuffer said[2] = {{0, SECBUFFER_TOKEN, NULL}, {0, SECBUFFER_ALERT, NULL}};
	SecBufferDesc saying = {SECBUFFER_VERSION, 2, said};
	DWORD got;
	CtxtHandle *at = tls->started ? &tls->handle : NULL;
	SECURITY_STATUS status = tls->server
		? sspi->AcceptSecurityContext(&tls->of->credentials, at, given, server, 0,
			&tls->handle, &saying, &got, NULL)
		: sspi->InitializeSecurityContextW(&tls->of->credentials, at, tls->host, client, 0, 0,
			given, 0, &tls->handle, &saying, &got, NULL);
	if (status >= 0)
		tls->started = 1;
	for (int k = 0; k < 2; k++) {
		if (!said[k].pvBuffer)
			continue;
		if (grow(&tls->out, &tls->out_room, tls->out_len, said[k].cbBuffer)) {
			memcpy(tls->out + tls->out_len, said[k].pvBuffer, said[k].cbBuffer);
			tls->out_len += said[k].cbBuffer;
		} else {
			status = SEC_E_INSUFFICIENT_MEMORY;
		}
		sspi->FreeContextBuffer(said[k].pvBuffer);
	}
	return status;
}

/* The place of the chosen protocol, or 0. */
static int64_t chosen(hd_tls *tls)
{
	SecPkgContext_ApplicationProtocol protocol = {0};
	if (sspi->QueryContextAttributesW(&tls->handle, SECPKG_ATTR_APPLICATION_PROTOCOL, &protocol)
		|| protocol.ProtoNegoStatus != SecApplicationProtocolNegotiationStatus_Success)
		return 0;
	int64_t place =
		place_of(tls->alpn, tls->alpn_len, protocol.ProtocolId, protocol.ProtocolIdSize);
	return place ? place : fail(tls, HD_TLS_NO_PROTOCOL);
}

/* Goes on until the handshake is done: 0 then, and its end may wait in `out`. */
static int64_t handshake(hd_tls *tls)
{
	/* `SEC_APPLICATION_PROTOCOLS`: two sizes, a kind, and the list as ALPN has it. */
	struct {
		ULONG all, kind;
		USHORT len;
		uint8_t list[65535];
	} *offer = NULL;
	int64_t wait = 0;
	while (!tls->done) {
		if ((wait = flush(tls)))
			return wait;
		if ((tls->asks || (tls->in_at == tls->in_len && (tls->started || tls->server)))
			&& (wait = fill(tls)))
			return wait;
		if (!is_record(tls))
			return fail(tls, HD_TLS_PROTOCOL);
		ULONG in_len = (ULONG)(tls->in_len - tls->in_at);
		SecBuffer given[3] = {{in_len, SECBUFFER_TOKEN, tls->in + tls->in_at},
			{0, SECBUFFER_EMPTY, NULL}, {0, SECBUFFER_EMPTY, NULL}};
		SecBufferDesc giving = {SECBUFFER_VERSION, 2, given};
		if (!tls->started && tls->alpn_len) {
			SecBuffer *to = tls->server ? &given[2] : &given[0];
			if (!(offer = malloc(sizeof *offer)))
				return fail(tls, HD_TLS_PROTOCOL);
			offer->all = (ULONG)(6 + tls->alpn_len);
			offer->kind = SecApplicationProtocolNegotiationExt_ALPN;
			offer->len = (USHORT)tls->alpn_len;
			memcpy(offer->list, tls->alpn, tls->alpn_len);
			to->BufferType = SECBUFFER_APPLICATION_PROTOCOLS;
			to->cbBuffer = (ULONG)(10 + tls->alpn_len);
			to->pvBuffer = offer;
			giving.cBuffers = tls->server ? 3 : 1;
		} else if (!tls->started && !tls->server) {
			giving.cBuffers = 0;
		}
		int first = !tls->started && !tls->server;
		SECURITY_STATUS status = step(tls, giving.cBuffers ? &giving : NULL);
		free(offer);
		offer = NULL;
		if (status == SEC_E_INCOMPLETE_MESSAGE) {
			tls->asks = 1;
			continue;
		}
		/* The server asks for a client's certificate, and there is none, or none of an
		 * authority that it names: once more, with what there is. */
		if (status == SEC_I_INCOMPLETE_CREDENTIALS && !tls->unmet) {
			tls->unmet = 1;
			continue;
		}
		if (!first) {
			/* What it did not use is at the end of `in`. */
			ULONG extra = given[1].BufferType == SECBUFFER_EXTRA ? given[1].cbBuffer : 0;
			tls->in_at = tls->in_len - extra;
		}
		if (status == SEC_I_CONTINUE_NEEDED)
			continue;
		if (status != SEC_E_OK) {
			/* Its alert, if the socket takes that now. */
			flush(tls);
			return fail(tls, status == SEC_E_APPLICATION_PROTOCOL_MISMATCH
				? HD_TLS_NO_PROTOCOL : HD_TLS_PROTOCOL);
		}
		/* A later message of TLS 1.3 comes here too, and changes nothing of these. */
		if (!tls->sizes.cbMaximumMessage) {
			int64_t fault = tls->server ? 0 : peer_fault(tls);
			if (fault)
				return fail(tls, fault);
			if (sspi->QueryContextAttributesW(&tls->handle, SECPKG_ATTR_STREAM_SIZES, &tls->sizes)
				|| chosen(tls) < 0)
				return fail(tls, tls->failed ? tls->failed : HD_TLS_PROTOCOL);
		}
		tls->done = 1;
	}
	return 0;
}

/* --- Connections --- */

static hd_tls *new_tls(intptr_t socket, int server, const uint8_t *alpn, size_t alpn_len)
{
	static INIT_ONCE once = INIT_ONCE_STATIC_INIT;
	hd_tls *tls = calloc(1, sizeof *tls + alpn_len);
	if (!tls)
		return NULL;
	tls->socket = (SOCKET)socket;
	tls->server = server;
	tls->alpn_len = alpn_len;
	if (alpn_len)
		memcpy(tls->alpn, alpn, alpn_len);
	InitOnceExecuteOnce(&once, open_library, NULL, NULL);
	tls->failed = !sspi ? HD_TLS_NO_LIBRARY : alpn_len > 65535 ? HD_TLS_NO_PROTOCOL : 0;
	return tls;
}

static void with_context(hd_tls *tls, certificates from)
{
	int64_t failed = HD_TLS_PROTOCOL;
	tls->of = context_for(&from, &failed);
	tls->failed = tls->of ? 0 : failed;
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
	for (size_t k = 0; name[k]; k++)
		tls->host[k] = (WCHAR)name[k];
	with_context(tls, (certificates){0, bytes_of(ca, ca_len), bytes_of(cert, cert_len),
		bytes_of(key, key_len)});
	return tls;
}

hd_tls *hd_tls_accept(intptr_t socket, const uint8_t *cert, size_t cert_len,
	const uint8_t *key, size_t key_len)
{
	hd_tls *tls = new_tls(socket, 1, (const uint8_t *)HTTP_1_1, sizeof HTTP_1_1 - 1);
	if (tls && !tls->failed)
		with_context(tls, (certificates){1, {NULL, 0}, bytes_of(cert, cert_len),
			bytes_of(key, key_len)});
	return tls;
}

int64_t hd_tls_read(hd_tls *tls, uint8_t *to, size_t len)
{
	int64_t wait;
	while (!tls->plain) {
		if (tls->failed)
			return tls->failed;
		if (tls->ended)
			return 0;
		if (!tls->done && (wait = handshake(tls)))
			return wait;
		/* The end of a handshake, which the peer waits for; not what a write left. */
		if (!tls->taken && (wait = flush(tls)))
			return wait;
		if ((tls->asks || tls->in_at == tls->in_len) && (wait = fill(tls)))
			return wait;
		SecBuffer parts[4] = {{(ULONG)(tls->in_len - tls->in_at), SECBUFFER_DATA,
			tls->in + tls->in_at}, {0, SECBUFFER_EMPTY, NULL}, {0, SECBUFFER_EMPTY, NULL},
			{0, SECBUFFER_EMPTY, NULL}};
		SecBufferDesc record = {SECBUFFER_VERSION, 4, parts};
		SECURITY_STATUS status = sspi->DecryptMessage(&tls->handle, &record, 0, NULL);
		if (status == SEC_E_INCOMPLETE_MESSAGE) {
			tls->asks = 1;
			continue;
		}
		if (status != SEC_E_OK && status != SEC_I_CONTEXT_EXPIRED && status != SEC_I_RENEGOTIATE)
			return fail(tls, HD_TLS_PROTOCOL);
		tls->in_at = tls->in_len;
		for (int k = 1; k < 4; k++) {
			if (parts[k].BufferType == SECBUFFER_DATA) {
				tls->plain_at = (size_t)((uint8_t *)parts[k].pvBuffer - tls->in);
				tls->plain = parts[k].cbBuffer;
			} else if (parts[k].BufferType == SECBUFFER_EXTRA) {
				tls->in_at = tls->in_len - parts[k].cbBuffer;
			}
		}
		if (status == SEC_I_CONTEXT_EXPIRED) {
			tls->ended = 1;
		} else if (status == SEC_I_RENEGOTIATE) {
			/* TLS 1.3 brings tickets and new keys so. Of TLS 1.2 it is a new handshake,
			 * which no side of HTTP needs. */
			SecPkgContext_ConnectionInfo info = {0};
			if (sspi->QueryContextAttributesW(&tls->handle, SECPKG_ATTR_CONNECTION_INFO, &info)
				|| !(info.dwProtocol & SP_PROT_TLS1_3))
				return fail(tls, HD_TLS_PROTOCOL);
			tls->done = 0;
		}
	}
	size_t got = tls->plain < len ? tls->plain : len;
	memcpy(to, tls->in + tls->plain_at, got);
	tls->plain_at += got;
	tls->plain -= got;
	return (int64_t)got;
}

int64_t hd_tls_write(hd_tls *tls, const uint8_t *from, size_t len)
{
	int64_t wait;
	if (tls->failed)
		return tls->failed;
	/* `plain` lies in the room that a handshake reads to. */
	if (!tls->done && !tls->plain && (wait = handshake(tls)))
		return wait;
	if (!len)
		return (wait = flush(tls)) ? wait : chosen(tls);
	if (!tls->taken) {
		SecPkgContext_StreamSizes *sizes = &tls->sizes;
		size_t some = len < sizes->cbMaximumMessage ? len : sizes->cbMaximumMessage;
		if (!grow(&tls->out, &tls->out_room, tls->out_len,
				sizes->cbHeader + some + sizes->cbTrailer))
			return fail(tls, HD_TLS_PROTOCOL);
		uint8_t *at = tls->out + tls->out_len;
		SecBuffer parts[4] = {{sizes->cbHeader, SECBUFFER_STREAM_HEADER, at},
			{(ULONG)some, SECBUFFER_DATA, at + sizes->cbHeader},
			{sizes->cbTrailer, SECBUFFER_STREAM_TRAILER, at + sizes->cbHeader + some},
			{0, SECBUFFER_EMPTY, NULL}};
		SecBufferDesc record = {SECBUFFER_VERSION, 4, parts};
		memcpy(parts[1].pvBuffer, from, some);
		if (sspi->EncryptMessage(&tls->handle, 0, &record, 0))
			return fail(tls, HD_TLS_PROTOCOL);
		tls->out_len += parts[0].cbBuffer + parts[1].cbBuffer + parts[2].cbBuffer;
		tls->taken = some;
	}
	if ((wait = flush(tls)))
		return wait;
	size_t took = tls->taken;
	tls->taken = 0;
	return (int64_t)took;
}

void hd_tls_close(hd_tls *tls)
{
	if (!tls)
		return;
	if (tls->started) {
		DWORD end = SCHANNEL_SHUTDOWN;
		SecBuffer command = {sizeof end, SECBUFFER_TOKEN, &end};
		SecBufferDesc commands = {SECBUFFER_VERSION, 1, &command};
		if (tls->done && !tls->failed && !flush(tls)
			&& !sspi->ApplyControlToken(&tls->handle, &commands)) {
			step(tls, NULL);
			flush(tls);
		}
		sspi->DeleteSecurityContext(&tls->handle);
	}
	if (tls->of)
		drop_context(tls->of);
	if (tls->in)
		wipe_and_free(tls->in, tls->in_len);
	free(tls->out);
	free(tls);
}
