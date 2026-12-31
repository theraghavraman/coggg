// Differential test: the same random functions with and without machine code
// must print the same. Prints one line per function: number, checksum, source.
let seed = +(scriptArgs[0] || 1);
const rnd = () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed; };
const pick = (a) => a[rnd() % a.length];
const T = []; for (let i = 0; i < 256; i++) T.push(((i * 0x9e3779b1) ^ (i << 13)) | 0);
const U = T.map((x) => x >>> 0);
const vals = [0, 1, -1, 255, 256, 0x7fffffff, -0x80000000, 0x80000000, 0xffffffff, 0x12345678, 0xdeadbeef, -12345, 3.5, -2.25, 1e10, 0.5];
const bin = ["^", "&", "|", "<<", ">>", ">>>", "+", "-", "*"];
function expr(d) {
  if (d <= 0 || rnd() % 4 == 0) {
    const k = rnd() % 8;
    if (k < 3) return pick(["a", "b", "c"]);
    if (k == 3) return String(pick(vals));
    if (k == 4) return "T[" + expr(d - 1) + " & 255]";
    if (k == 5) return "U[" + expr(d - 1) + " >>> 24]";
    if (k == 6) return "T[(" + expr(d - 1) + " >> 8) & 255]";
    return "(" + expr(d - 1) + " >>> 0)";
  }
  const k = rnd() % 10;
  if (k == 0) return "(~" + expr(d - 1) + ")";
  if (k == 1) return "(-" + expr(d - 1) + ")";
  if (k == 2) return "((" + expr(d - 1) + ") | 0)";
  if (k == 3) return "(" + expr(d - 1) + " < " + expr(d - 1) + " ? " + expr(d - 1) + " : " + expr(d - 1) + ")";
  return "(" + expr(d - 1) + " " + pick(bin) + " " + expr(d - 1) + ")";
}
const n = +(scriptArgs[1] || 400);
for (let f = 0; f < n; f++) {
  const body = expr(4);
  let fn;
  try { fn = new Function("a", "b", "c", "T", "U", "return " + body + ";"); } catch (e) { continue; }
  let sum = 0;
  for (let i = 0; i < 400; i++) {
    const a = i < 16 ? vals[i] : (rnd() | 0), b = vals[i & 15], c = i < 200 ? (rnd() >>> 3) : (rnd() * 3.25);
    let r = fn(a, b, c, T, U);
    if (typeof r !== "number") r = 7;
    sum = (sum * 31 + (Number.isNaN(r) ? 1 : (r % 1000003))) % 1e15;
  }
  print(f, sum, body);
}
