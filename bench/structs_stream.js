const n = 100000;
const a = [];
for (let i = 0; i < n; i++) a.push({ x: i % 13, y: i % 7, z: i % 5 });
for (let p = 0; p < 100; p++) {
  for (let i = 0; i < n; i++) {
    a[i].x += 0.5;
    a[i].y += 0.25;
    a[i].z += 0.125;
  }
}
let total = 0;
for (let i = 0; i < n; i++) total += a[i].x + a[i].y + a[i].z;
console.log(total);
