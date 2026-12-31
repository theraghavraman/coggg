// AES's tables, as sjcl builds them, step by step.
function build() {
  var c = [], d = [], e, f, g, h = [], k = [], l, n, m, p;
  for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
  var H = h.slice(), K = k.slice();
  for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1) {
    m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; m = m >> 8 ^ m & 255 ^ 99; c[f] = m; d[m] = f;
  }
  return [H, K, c, d];
}
function show(name, a) { for (let i = 0; i < 256; i += 32) print(name, i, a.slice(i, i + 32).join(" ")); }
let last;
for (let round = 0; round < 200; round++) last = build();
show("h", last[0]); show("k", last[1]); show("sbox", last[2]);
// The parts alone.
function loop1(e) { return e << 1 ^ 283 * (e >> 7); }
let s = ""; for (let r = 0; r < 300; r++) { s = ""; for (let e = 0; e < 256; e++) s += loop1(e) + ","; }
print("loop1", s);
function sb(g) { var m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; return m >> 8 ^ m & 255 ^ 99; }
s = ""; for (let r = 0; r < 300; r++) { s = ""; for (let g = 0; g < 256; g++) s += sb(g) + ","; }
print("sb", s);
