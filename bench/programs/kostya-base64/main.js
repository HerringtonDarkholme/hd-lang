// I/O adapter of base64/test.js at 83852b246c4f6342ba676d3f2eabc21c3089ef18 (MIT).
// See SOURCE.md. The published codec calls and two summation loops are unchanged.
'use strict';

import assert from "node:assert/strict";

const STR_SIZE = Number(process.argv[2] ?? 131072);
const TRIES = Number(process.argv[3] ?? 8192);

async function main() {
    const b = Buffer.from("a".repeat(STR_SIZE));
    const str2 = b.toString('base64');
    const str3 = Buffer.from(str2, 'base64');


    var s_encoded = 0;
    for (var i = 0; i < TRIES; i++) {
        s_encoded += b.toString('base64').length;
    }

    var s_decoded = 0;
    for (var i = 0; i < TRIES; i++) {
        s_decoded += Buffer.from(str2, 'base64').length;
    }


    console.log(s_encoded);
    console.log(s_decoded);
}

(async function() {
    for (const [src, dst] of [["hello", "aGVsbG8="], ["world", "d29ybGQ="]]) {
        const encoded = Buffer.from(src, 'utf8').toString('base64');
        assert.deepStrictEqual(encoded, dst);
        const decoded = Buffer.from(dst, 'base64').toString();
        assert.deepStrictEqual(decoded, src);
    }

    await main();
})();
