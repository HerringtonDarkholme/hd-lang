/* PEM and the DER within, as far as Windows and macOS need it: neither reads each kind
 * of private key that PEM has, and neither says that a certificate is malformed. */
#ifndef HD_TLS_PEM_H
#define HD_TLS_PEM_H

#include "shared.h"

typedef struct {
	const uint8_t *at;
	size_t len;
} bytes;

static inline bytes bytes_of(const uint8_t *at, size_t len)
{
	return (bytes){at, len};
}

/* The place in `all` of `text`, or the length of `all`. */
static inline size_t find(bytes all, const char *text)
{
	size_t len = strlen(text);
	for (size_t at = 0; at + len <= all.len; at++)
		if (!memcmp(all.at + at, text, len))
			return at;
	return all.len;
}

static inline int sextet(uint8_t c)
{
	return c >= 'A' && c <= 'Z' ? c - 'A'
		: c >= 'a' && c <= 'z' ? c - 'a' + 26
		: c >= '0' && c <= '9' ? c - '0' + 52
		: c == '+' ? 62 : c == '/' ? 63 : -1;
}

/* Takes the next block off `text`: its label to `label`, and its bytes to `out`, which
 * the caller frees. Gives 1, 0 if there is no other, or -1 if it is malformed.
 *
 * cost: one pass of the text that it takes. */
static inline int next_block(bytes *text, char label[32], uint8_t **out, size_t *out_len)
{
	size_t start = find(*text, "-----BEGIN ") + 11;
	*out = NULL;
	*out_len = 0;
	if (start > text->len)
		return 0;
	bytes rest = {text->at + start, text->len - start};
	size_t name = find(rest, "-----");
	if (name >= 32 || name == rest.len)
		return -1;
	memcpy(label, rest.at, name);
	label[name] = 0;
	rest = bytes_of(rest.at + name + 5, rest.len - name - 5);
	size_t end = find(rest, "-----END ");
	bytes last = {rest.at + end, rest.len - end};
	if (last.len < 14 + name || memcmp(last.at + 9, label, name)
		|| memcmp(last.at + 9 + name, "-----", 5))
		return -1;
	*text = bytes_of(last.at + 14 + name, last.len - 14 - name);
	if (!(*out = malloc(end / 4 * 3 + 3)))
		return -1;
	uint32_t word = 0;
	size_t digits = 0, pads = 0, bad = 0;
	for (size_t k = 0; k < end; k++) {
		uint8_t c = rest.at[k];
		int value = c == '=' ? 0 : sextet(c);
		if (c == ' ' || c == '\t' || c == '\r' || c == '\n')
			continue;
		bad |= value < 0 || (pads && c != '=');
		pads += c == '=';
		word = word << 6 | (uint32_t)(value & 63);
		if (++digits % 4 == 0) {
			(*out)[(*out_len)++] = (uint8_t)(word >> 16);
			(*out)[(*out_len)++] = (uint8_t)(word >> 8);
			(*out)[(*out_len)++] = (uint8_t)word;
		}
	}
	if (bad || !digits || digits % 4 || pads > 2) {
		wipe_and_free(*out, *out_len);
		*out = NULL;
		*out_len = 0;
		return -1;
	}
	*out_len -= pads;
	return 1;
}

/* Takes the DER value with `tag` that `from` starts with off it, to `value`. */
static inline int take(bytes *from, uint8_t tag, bytes *value)
{
	if (from->len < 2 || from->at[0] != tag)
		return 0;
	size_t len = from->at[1], at = 2;
	if (len >= 0x80) {
		size_t more = len & 0x7F;
		if (more == 0 || more > 4 || from->len < 2 + more)
			return 0;
		for (len = 0; at < 2 + more; at++)
			len = len << 8 | from->at[at];
	}
	if (from->len - at < len)
		return 0;
	*value = bytes_of(from->at + at, len);
	*from = bytes_of(from->at + at + len, from->len - at - len);
	return 1;
}

enum { NO_KEY, RSA_KEY, EC_KEY };
static const uint8_t RSA_OID[] = {0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1, 1};
static const uint8_t EC_OID[] = {0x2A, 0x86, 0x48, 0xCE, 0x3D, 2, 1};

/* A private key: its algorithm's own form, PKCS #1 or SEC 1, and for SEC 1 the DER of
 * the name of its curve, which PKCS #8 keeps outside of that. */
typedef struct {
	int kind;
	bytes own, curve;
	uint8_t *der; /* what these lie in, for `wipe_and_free` */
	size_t der_len;
} private_key;

/* Reads the first private key of `pem`, which has one without a password. */
static inline int read_key(bytes pem, private_key *key)
{
	char label[32];
	bytes outer, number, algorithm, oid;
	*key = (private_key){0};
	do { /* `openssl ecparam` writes the curve first, in a block of its own. */
		wipe_and_free(key->der, key->der_len);
		if (next_block(&pem, label, &key->der, &key->der_len) != 1)
			return 0;
	} while (!strcmp(label, "EC PARAMETERS") || !strcmp(label, "CERTIFICATE"));
	key->own = bytes_of(key->der, key->der_len);
	if (!strcmp(label, "RSA PRIVATE KEY")) {
		key->kind = RSA_KEY;
	} else if (!strcmp(label, "EC PRIVATE KEY")) {
		key->kind = EC_KEY;
	} else if (!strcmp(label, "PRIVATE KEY")) {
		bytes all = key->own;
		if (!take(&all, 0x30, &outer) || !take(&outer, 2, &number)
			|| !take(&outer, 0x30, &algorithm) || !take(&algorithm, 6, &oid)
			|| !take(&outer, 4, &key->own))
			return 0;
		if (oid.len == sizeof RSA_OID && !memcmp(oid.at, RSA_OID, oid.len))
			key->kind = RSA_KEY;
		else if (oid.len == sizeof EC_OID && !memcmp(oid.at, EC_OID, oid.len))
			key->kind = EC_KEY;
		key->curve = algorithm;
	}
	if (key->kind == EC_KEY && !key->curve.len) {
		bytes all = key->own, secret;
		if (!take(&all, 0x30, &outer) || !take(&outer, 2, &number)
			|| !take(&outer, 4, &secret) || !take(&outer, 0xA0, &key->curve))
			return 0;
	}
	return key->kind;
}

#endif
