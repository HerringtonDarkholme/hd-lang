function hold(cells, k, depth, n) {
  if (k === cells.length) return 0;
  const r = cells[k];
  const below = n === 0 ? hold(cells, k + 1, depth, depth) : hold(cells, k, depth, n - 1);
  return r.length + below;
}
const cells = [];
for (let i = 0; i < 8; i++) cells.push("c".repeat(i + 1));
let total = 0;
for (let round = 0; round < 40000; round++) {
  const depth = round % 64 === 0 ? 40 : 20;
  total += hold(cells, 0, depth, depth);
}
console.log(total);
