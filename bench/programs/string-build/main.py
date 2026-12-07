def main():
    parts = []
    for i in range(100_000):
        parts.append(f"part-{i};")
    text = "".join(parts)
    assert len(text) == 1_088_890, len(text)


main()
