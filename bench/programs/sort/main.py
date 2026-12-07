def main():
    items = [(i * 48271) % 1_000_003 for i in range(100_000)]
    ordered = sorted(items)
    assert ordered[0] == 0, ordered[0]
    for i in range(1, 100_000):
        assert ordered[i] >= ordered[i - 1], i


main()
