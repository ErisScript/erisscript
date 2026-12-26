let s = "";
const piece = "abcdefghijklmnop";
for (let i = 0; i < 50000; i++) { s += piece; }
console.log(s.length);
const parts = s.split("e");
console.log(parts.length);
const joined = parts.join("e");
console.log(joined === s);
