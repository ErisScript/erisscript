const n = 10000000;
let total = 0;
for (let r = 0; r < 10; r++) {
  const flags = new Uint8Array(n + 1).fill(1);
  flags[0] = 0;
  flags[1] = 0;
  for (let i = 2; i * i <= n; i++) {
    if (flags[i]) {
      for (let j = i * i; j <= n; j += i) flags[j] = 0;
    }
  }
  let count = 0;
  for (let k = 2; k <= n; k++) if (flags[k]) count++;
  total += count;
}
console.log(total);
