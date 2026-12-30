const piece = "abcdefghijklmnop";
let totalLen = 0;
let totalParts = 0;
let allOk = true;
for (let r = 0; r < 300; r++) {
  let s = "";
  for (let i = 0; i < 50000; i++) { s += piece; }
  totalLen += s.length;
  const parts = s.split("e");
  totalParts += parts.length;
  const joined = parts.join("e");
  if (joined !== s) { allOk = false; }
}
console.log(totalLen);
console.log(totalParts);
console.log(allOk);
