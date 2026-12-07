def main():
    total = 0
    for i in range(1, 10_000_001):
        total += i
    assert total == 50000005000000, total


main()
