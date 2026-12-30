const a = [];
for (let i = 0; i < 10; i++) a.push({ x: 1.0, y: 2.0, z: 3.0 });
for (let p = 0; p < 50000000; p++) {
  for (let i = 0; i < 10; i++) {
    a[i].x += 0.5;
    a[i].y += 0.25;
    a[i].z += 0.125;
  }
}
let total = 0;
for (let i = 0; i < 10; i++) total += a[i].x + a[i].y + a[i].z;
console.log(total);
