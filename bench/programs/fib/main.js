function fib(count) {
  return count < 2 ? count : fib(count - 1) + fib(count - 2);
}

function main() {
  const result = fib(30);
  if (result !== 832040) {
    throw new Error(`wrong: ${result}`);
  }
}

main();
