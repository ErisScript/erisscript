n = 10000000
total = 0
for _ in range(10):
    flags = bytearray(b"\x01") * (n + 1)
    flags[0] = 0
    flags[1] = 0
    i = 2
    while i * i <= n:
        if flags[i]:
            for j in range(i * i, n + 1, i):
                flags[j] = 0
        i += 1
    count = 0
    for k in range(2, n + 1):
        if flags[k]:
            count += 1
    total += count
print(total)
