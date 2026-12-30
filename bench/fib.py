import sys
sys.setrecursionlimit(10000)

def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

n = int(sys.argv[1]) if len(sys.argv) > 1 else 40
print(fib(n))
