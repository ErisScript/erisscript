s = ""
piece = "abcdefghijklmnop"
for _ in range(50000):
    s += piece
print(len(s))
parts = s.split("e")
print(len(parts))
joined = "e".join(parts)
print("true" if joined == s else "false")
