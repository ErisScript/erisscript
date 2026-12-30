a = [[1.0, 2.0, 3.0] for _ in range(10)]
for _ in range(50000000):
    for v in a:
        v[0] += 0.5
        v[1] += 0.25
        v[2] += 0.125
total = 0.0
for v in a:
    total += v[0] + v[1] + v[2]
print(int(total))
