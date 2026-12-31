// AES's tables as sjcl builds them (its O()), and simpler versions of it, each once.
function show(name, a) { for (let i = 0; i < 256; i += 64) print(name, i, a.slice(i, i + 64).join(" ")); }
function v1() {
  var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
  for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
  for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1)
    for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f, n = 0x101 * h[m] ^ 0x1010100 * m, e = 0; 4 > e; e++)
      a[e][f] = n = n << 24 ^ n >>> 8, b[e][m] = p = p << 24 ^ p >>> 8;
  return [h, k, c, a[0], b[0]];
}
function v2() {
  var c = [], d = [], e, f, g, h = [], k = [], l, n, m;
  for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
  for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1) {
    m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; m = m >> 8 ^ m & 255 ^ 99; c[f] = m; d[m] = f; n = h[e = h[l = h[f]]];
  }
  return [h, k, c];
}
function v3() {
  var c = [], d = [], e, f, g, h = [], k = [], l, n, m, p, t = [];
  for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
  for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1) {
    m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; m = m >> 8 ^ m & 255 ^ 99; c[f] = m; d[m] = f; n = h[e = h[l = h[f]]];
    p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f; n = 0x101 * h[m] ^ 0x1010100 * m;
    t[f] = [p, n];
  }
  return [h, k, c, t.map(String)];
}
function v4() {
  const out = [];
  for (let f = 0; f < 3000; f++) { const n = f & 255, e = (f * 7) & 255, l = (f * 13) & 255; out.push(0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * (f & 255)); }
  return [out.slice(0, 256), out.slice(2744)];
}
function v5() {
  const out = [];
  for (let f = 0; f < 3000; f++) { let n = (f * 0x1010101) | 0; for (let e = 0; e < 4; e++) n = n << 24 ^ n >>> 8; out.push(n); }
  return [out.slice(0, 256), out.slice(2744)];
}
for (const [name, v] of [["v1", v1], ["v2", v2], ["v3", v3], ["v4", v4], ["v5", v5]]) {
  const r = v(); r.forEach((a, i) => show(name + "." + i, a));
}
