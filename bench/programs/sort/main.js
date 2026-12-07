function main() {
  const items = [];
  for (let i = 0; i < 100_000; i++) {
    items.push((i * 48271) % 1_000_003);
  }
  items.sort((left, right) => left - right);
  if (items[0] !== 0) {
    throw new Error(`wrong min: ${items[0]}`);
  }
  for (let i = 1; i < 100_000; i++) {
    if (items[i] < items[i - 1]) {
      throw new Error(`unsorted at ${i}`);
    }
  }
}

main();
