n = 100000
a = [[float(i % 13), float(i % 7), float(i % 5)] for i in range(n)]
for _ in range(100):
    for v in a:
        v[0] += 0.5
        v[1] += 0.25
        v[2] += 0.125
total = 0.0
for v in a:
    total += v[0] + v[1] + v[2]
print(int(total))
