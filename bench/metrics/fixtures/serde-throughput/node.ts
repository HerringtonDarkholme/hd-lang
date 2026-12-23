// The hd runner supplies the shared measurement function before this body.
declare function measure(body: () => void): number[];
export {};

// The collector compares one operation per pair. Timing its siblings here
// would discard those samples and warm unrelated operations.
const selected = process.argv[2];
function sample(operation: string, body: () => void) {
  return selected === operation ? measure(body) : [];
}

type Order = {
  id: number;
  customer: string;
  paid: boolean;
  note: string | null;
  tags: string[];
  lines: { sku: string; quantity: number; price: number }[];
};
const orders: Order[] = [];
for (let i = 0; i < 200; i++) {
  const lines = [];
  for (let j = 0; j < 3; j++) {
    lines.push({ sku: `SKU-${i}-${j}`, quantity: j + 1, price: 9.5 });
  }
  orders.push({
    id: i,
    customer: `customer ${i}`,
    paid: i % 2 === 0,
    note: i % 3 === 0 ? "leave at door" : null,
    tags: ["web", "eu"],
    lines,
  });
}
const text = JSON.stringify(orders);
const REPS = 50;
let sink = 0;
const encode = sample("encode", () => {
  for (let repeat = 0; repeat < REPS; repeat++) {
    sink += JSON.stringify(orders).length;
  }
}).map((ms) => ms / REPS);
const decode = sample("decode", () => {
  for (let repeat = 0; repeat < REPS; repeat++) {
    sink += JSON.parse(text).length;
  }
}).map((ms) => ms / REPS);
if (sink === 0) {
  throw new Error("no work");
}
console.log(JSON.stringify({ bytes: Buffer.byteLength(text), encode, decode }));
