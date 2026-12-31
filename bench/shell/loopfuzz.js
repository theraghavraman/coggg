// The same, but each function loops by itself, so that loops go over to machine code.
let seed = +(scriptArgs[0] || 1);
const rnd = () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed; };
const pick = (a) => a[rnd() % a.length];
const T = []; for (let i = 0; i < 256; i++) T.push(((i * 0x9e3779b1) ^ (i << 13)) | 0);
const ops = ["^", "&", "|", "<<", ">>", ">>>", "+", "-"];
function stmt(v) {
  const x = pick(v), y = pick(v), z = pick(v);
  switch (rnd() % 7) {
    case 0: return `${x} = ${y} ${pick(ops)} ${z};`;
    case 1: return `${x} = T[${y} >>> 24] ^ T[${z} >> 16 & 255] ^ T[${x} >> 8 & 255] ^ T[${y} & 255];`;
    case 2: return `${x} = (${y} << ${rnd() % 31}) | (${z} >>> ${rnd() % 31});`;
    case 3: return `${x} ^= ${y} >>> ${rnd() % 32};`;
    case 4: return `${x} = (${y} + ${z}) | 0;`;
    case 5: return `${x} = ${y} >>> 0;`;
    default: return `${x} = ${y} & ${rnd() & 0xffff};`;
  }
}
const n = +(scriptArgs[1] || 200);
for (let f = 0; f < n; f++) {
  const v = ["p", "q", "r", "s"];
  let body = "let p = a, q = b, r = c, s = a ^ b;\nfor (let i = 0; i < 3000; i++) {\n";
  for (let k = 0; k < 6; k++) body += "  " + stmt(v) + "\n";
  body += "  p = (p + i) | 0;\n}\nreturn [p, q, r, s];";
  const fn = new Function("a", "b", "c", "T", body);
  let out = [];
  for (let t = 0; t < 30; t++) out.push(fn(rnd() | 0, rnd() >>> 0, (rnd() << 3) | 0, T).join(","));
  let h = 0; for (const ch of out.join(";")) h = (h * 33 + ch.charCodeAt(0)) % 1e15;
  print(f, h, JSON.stringify(body));
}
