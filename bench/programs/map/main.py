def main():
    table = {}
    for i in range(100_000):
        table[i] = i * 2
    total = 0
    for i in range(100_000):
        total += table.get(i, 0)
    assert total == 9999900000, total


main()
