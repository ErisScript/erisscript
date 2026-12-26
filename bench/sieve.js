const n = 10000000;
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
console.log(count);
