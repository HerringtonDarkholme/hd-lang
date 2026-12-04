// The hd runner supplies the shared measurement function before this body.
declare function measure(body: () => void): number[];
export {};

const WORDS = 100000;
function build(count: number) {
  const parts = [];
  for (let i = 0; i < count; i++) {
    parts.push(`word-${i} `);
  }
  return parts.join("");
}
const text = build(WORDS);
const bytes = Buffer.byteLength(text);
let sink = 0;
const buildMs = measure(() => {
  sink += build(WORDS).length;
});
const splitMs = measure(() => {
  sink += text.split(" ").length;
});
const pattern = /[a-z]+-[0-9]+/g;
const regexMs = measure(() => {
  sink += [...text.matchAll(pattern)].length;
});
if (sink === 0) {
  throw new Error("no work");
}
console.log(JSON.stringify({ bytes, build: buildMs, split: splitMs, regex: regexMs }));
