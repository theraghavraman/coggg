// Which part of sjcl's O() goes wrong: the S-box from versions of it, each once.
function show(name, a) { let h = 0, holes = 0; for (let i = 0; i < 256; i++) { if (a[i] === undefined) holes++; h = (h * 31 + (a[i] | 0)) % 1000003; } print(name, "sum", h, "holes", holes); }
const V = {
  full() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1)
      for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f, n = 0x101 * h[m] ^ 0x1010100 * m, e = 0; 4 > e; e++)
        a[e][f] = n = n << 24 ^ n >>> 8, b[e][m] = p = p << 24 ^ p >>> 8;
    return c;
  },
  emptyInner() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1)
      for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f, n = 0x101 * h[m] ^ 0x1010100 * m, e = 0; 4 > e; e++);
    return c;
  },
  innerNoMul() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1)
      for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], p = n ^ e ^ l ^ f, n = h[m] ^ m, e = 0; 4 > e; e++)
        a[e][f] = n = n << 24 ^ n >>> 8, b[e][m] = p = p << 24 ^ p >>> 8;
    return c;
  },
  noP() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1)
      for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], n = 0x101 * h[m] ^ 0x1010100 * m, e = 0; 4 > e; e++)
        a[e][f] = n = n << 24 ^ n >>> 8;
    return c;
  },
  plainLoops() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1) {
      m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; m = m >> 8 ^ m & 255 ^ 99; c[f] = m; d[m] = f; l = h[f]; e = h[l]; n = h[e];
      p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f; n = 0x101 * h[m] ^ 0x1010100 * m;
      for (e = 0; 4 > e; e++) { n = n << 24 ^ n >>> 8; a[e][f] = n; p = p << 24 ^ p >>> 8; b[e][m] = p; }
    }
    return c;
  },
  noOr() {
    var a = [[], [], [], [], []], b = [[], [], [], [], []], c = a[4], d = b[4], e, f, g, h = [], k = [], l, n, m, p;
    for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
    for (f = g = 0; !c[f]; f ^= (l ? l : 1), g = (k[g] ? k[g] : 1))
      for (m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4, m = m >> 8 ^ m & 255 ^ 99, c[f] = m, d[m] = f, n = h[e = h[l = h[f]]], p = 0x1010101 * n ^ 0x10001 * e ^ 0x101 * l ^ 0x1010100 * f, n = 0x101 * h[m] ^ 0x1010100 * m, e = 0; 4 > e; e++)
        a[e][f] = n = n << 24 ^ n >>> 8, b[e][m] = p = p << 24 ^ p >>> 8;
    return c;
  },
};
for (const k of Object.keys(V)) show(k, V[k]());
