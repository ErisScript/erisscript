piece = "abcdefghijklmnop"
total_len = 0
total_parts = 0
all_ok = True
for _ in range(300):
    s = ""
    for _ in range(50000):
        s += piece
    total_len += len(s)
    parts = s.split("e")
    total_parts += len(parts)
    joined = "e".join(parts)
    if joined != s:
        all_ok = False
print(total_len)
print(total_parts)
print("true" if all_ok else "false")
