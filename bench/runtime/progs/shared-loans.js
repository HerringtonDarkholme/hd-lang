function hold(cells, at, depth, left) {
  if (at === cells.length) {
    return 0;
  }
  const value = cells[at];
  const next = left === 0 ? depth : left - 1;
  const below = hold(cells, left === 0 ? at + 1 : at, depth, next);
  return value.length + below;
}
const cells = [];
for (let index = 0; index < 8; index++) {
  cells.push("c".repeat(index + 1));
}
let total = 0;
for (let round = 0; round < 40000; round++) {
  const depth = round % 64 === 0 ? 40 : 20;
  total += hold(cells, 0, depth, depth);
}
console.log(total);
