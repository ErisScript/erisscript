acc = 0
for i in range(100000000):
    acc = (acc * 31 + i * 3 + 1) % 1000000007
print(acc)
