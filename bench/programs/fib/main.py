def fib(n):
    return n if n < 2 else fib(n - 1) + fib(n - 2)


def main():
    result = fib(30)
    assert result == 832040, result


main()
