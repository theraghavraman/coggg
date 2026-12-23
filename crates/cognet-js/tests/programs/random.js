// random.js SEED [exact]: writes a random program that is mean to a compiler
// that guesses. `exact`: without functions whose last digit depends on the
// library, to compare with other engines.
const given = typeof scriptArgs === 'undefined' ? process.argv.slice(2) : scriptArgs;
let seed = +given[0] || 1; const exact = given[1] === 'exact'; let s = (seed * 2654435761) >>> 0;
const rnd = n => { s ^= s << 13; s >>>= 0; s ^= s >>> 17; s ^= s << 5; s >>>= 0; return s % n; };
const pick = a => a[rnd(a.length)];
const nums = ['0','1','2','3','5','7','10','31','32','63','255','256','1000','65535','65536','0x7fffffff','-0x80000000','0x80000000','4294967295','4294967296','1e9','1e10','1e21','-1','-2','-7','-0','0.5','1.5','-0.5','0.1','NaN','Infinity','-Infinity','9007199254740991','1e300','5e-324'];
const odd = ['undefined','null','true','false','"5"','"abc"','""','"0x10"','" 12 "','[]','[3]','{}','{valueOf(){return 7}}','"1e3"'];
let depth = 0, vars = [], ints = [], fnames = [], out = [], inLoop = 0, inFn = false, uid = 0;
const v = () => pick(vars);
const FNS = exact ? ['Math.floor','Math.ceil','Math.sqrt','Math.abs','Math.trunc','Math.round'] : ['Math.floor','Math.ceil','Math.sqrt','Math.abs','Math.trunc','Math.round','Math.sin','Math.exp','Math.log','Math.atan'];
const FN2 = exact ? ['Math.min','Math.max','Math.imul'] : ['Math.min','Math.max','Math.pow','Math.atan2','Math.imul'];
function num(d = 0) {
  if (d > 3) return rnd(3) ? v() : pick(nums);
  switch (rnd(31)) {
    case 0: case 1: case 2: return v();
    case 24: return `P[${rnd(5)}].w`;
    case 25: return `sum(${num(d+1)}, ${num(d+1)}${rnd(2)?', '+num(d+1):''})`;
    case 26: return pick(['cap()', 'rest('+num(d+1)+', '+num(d+1)+')', 'cnt', 'P[4].sup('+num(d+1)+')']);
    case 27: return `B[${idx(d+1)}]`;
    case 28: return `tx(${num(d+1)})`;
    case 29: return `(${num(d+1)} ?? ${num(d+1)})`;
    case 3: return pick(nums);
    case 4: case 5: return `(${num(d+1)} ${pick(['+','-','*'])} ${num(d+1)})`;
    case 6: return `(${num(d+1)} ${pick(['/','%'])} ${num(d+1)})`;
    case 7: case 8: return `(${num(d+1)} ${pick(['&','|','^','<<','>>','>>>'])} ${num(d+1)})`;
    case 9: return `(${num(d+1)} ${pick(['&','|','>>','<<','>>>'])} ${pick(['0','1','3','7','31','32','255'])})`;
    case 10: return `(${pick(['-','+','~','!'])}${num(d+1)})`;
    case 11: return `${pick(FNS)}(${num(d+1)})`;
    case 12: return `${pick(FN2)}(${num(d+1)}, ${num(d+1)})`;
    case 13: return `(${cond(d+1)} ? ${num(d+1)} : ${num(d+1)})`;
    case 14: return `A[${idx(d+1)}]`;
    case 15: return `${pick(['T8','T32','TF','TU','TC','T16','TFF','TU32'])}[${idx(d+1)}]`;
    case 16: return `O.${pick('abcd')}`;
    case 17: return `P[${rnd(4)}].${pick('xyz')}`;
    case 18: return fnames.length ? `${pick(fnames)}(${num(d+1)}, ${num(d+1)})` : v();
    case 19: return `S.charCodeAt(${idx(d+1)})`;
    case 20: return pick(['A.length','S.length','O.m('+num(d+1)+')','P['+rnd(4)+'].get()','G','H']);
    case 21: return pick(ints.length ? ints : ['1']);
    case 22: return `(${v()}${pick(['++','--'])})`;
    default: return rnd(5) ? v() : pick(odd);
  }
}
function idx(d) { return rnd(4) ? (ints.length && rnd(5) ? `(${pick(ints)} & ${pick(['7','15','31'])})` : `${rnd(12)}`) : num(d + 1); }
function cond(d) {
  switch (rnd(7)) {
    case 0: return `${num(d+1)} ${pick(['===','!==','==','!='])} ${rnd(3) ? num(d+1) : pick(odd)}`;
    case 1: return `(${cond(d+1 > 3 ? 9 : d+1)} ${pick(['&&','||'])} ${num(d+1)} < ${num(d+1)})`.replace(/undefined\)/, 'undefined)');
    case 2: return `!(${num(d+1)} ${pick(['<','<=','>','>='])} ${num(d+1)})`;
    case 3: return num(d+1);
    default: return `${num(d+1)} ${pick(['<','<=','>','>='])} ${num(d+1)}`;
  }
}
const condSafe = d => { depth = d; return d > 2 ? `${num(d)} < ${num(d)}` : cond(d); };
function stmt(d) {
  const p = '  '.repeat(d);
  switch (rnd(28)) {
    case 22: return `${p}P[${rnd(5)}].w = ${num(1)};`;
    case 23: return `${p}B[${idx(1)}] = ${num(1)};`;
    case 24: return `${p}cnt = ${num(1)}; cap = () => cnt + 1;`;
    case 25: return `${p}switch (${num(1)} & 3) { case 0: ${v()} = ${num(1)}; break; case 1: ${v()} = ${num(1)}; default: ${v()} = ${num(1)}; }`;
    case 26: return `${p}[${vars[0]}, ${vars[1]}] = [${num(1)}, ${num(1)}];`;
    case 27: return `${p}P[4] = new E(${num(1)}, ${num(1)});`;
    case 0: case 1: case 2: case 3: return `${p}${v()} = ${num()};`;
    case 4: return `${p}${v()} ${pick(['+=','-=','*=','|=','&=','^=','>>=','<<=','>>>='])} ${num(1)};`;
    case 5: return `${p}A[${idx(1)}] = ${num(1)};`;
    case 6: return `${p}${pick(['T8','T32','TF','TU','TC','T16','TFF','TU32'])}[${idx(1)}] = ${num(1)};`;
    case 7: return `${p}O.${pick('abcd')} ${pick(['=','+=','='])} ${num(1)};`;
    case 8: return `${p}P[${rnd(4)}].${pick('xyz')} = ${num(1)};`;
    case 9: case 10: if (d < 4) return `${p}if (${condSafe(1)}) {\n${block(d+1)}\n${p}}${rnd(2) ? ` else {\n${block(d+1)}\n${p}}` : ''}`; return `${p}${v()} = ${num()};`;
    case 11: case 12: if (d < 4) return loop(d); return `${p}${v()} = ${num()};`;
    case 13: return inLoop ? `${p}if (${condSafe(1)}) ${pick(['break','continue'])};` : `${p}${v()} = ${num()};`;
    case 14: return `${p}A.push(${num(1)});`;
    case 15: return `${p}if (A.length > 40) A.length = 8; else ${v()} = A.pop();`;
    case 16: return `${p}${v()} = ${pick(odd)};`;
    case 17: if (d < 3) return `${p}try { ${rnd(2) ? `if (${condSafe(1)}) throw ${num(1)};` : `${v()} = ${num()};`} ${v()} = ${num()}; } catch (e) { ${v()} = typeof e === 'number' ? e : 1; }`; return `${p}G = ${num(1)};`;
    case 18: return `${p}${pick(['G','H'])} = ${num(1)};`;
    case 19: return `${p}P[${rnd(4)}] = new ${pick(['Q','R'])}(${num(1)}, ${num(1)});`;
    case 20: return `${p}O = {a: ${num(1)}, b: ${num(1)}, c: ${num(1)}, d: 1, m(q) { return this.a + q; }};`;
    default: return inFn && rnd(3) == 0 && d > 1 ? `${p}if (${condSafe(1)}) return ${num(1)};` : `${p}${v()} = ${num()};`;
  }
}
function block(d) { const n = 1 + rnd(4); const r = []; for (let i = 0; i < n; i++) r.push(stmt(d)); return r.join('\n'); }
function loop(d) {
  const p = '  '.repeat(d), i = 'i' + uid++; const n = d > 2 ? 4 : pick([5, 12, 30]);
  inLoop++; ints.push(i);
  const kind = rnd(5);
  let r;
  if (kind < 3) r = `${p}for (let ${i} = 0; ${i} < ${n}; ${i}++) {\n${p}  if (--FUEL < 0) break;\n${block(d+1)}\n${p}}`;
  else if (kind == 3) r = `${p}for (let ${i} = ${n}; ${i} > 0; ${i}${pick(['--','-=2'])}) {\n${p}  if (--FUEL < 0) break;\n${block(d+1)}\n${p}}`;
  else r = `${p}for (const ${i} of ${pick(['A.slice(0, 9)', '[1, 2.5, 3, "4", 5]', '[1,2,3,4,5,6]'])}) {\n${p}  if (--FUEL < 0) break;\n${block(d+1)}\n${p}}`;
  ints.pop(); inLoop--;
  return r;
}
out.push(`'use strict'; let FUEL = 20000, G = 1, H = 2.5;
const show = x => typeof x === 'number' ? (Object.is(x, -0) ? '-0' : String(x)) : typeof x === 'object' && x ? (Array.isArray(x) ? '[' + x.map(show) + ']' : 'obj') : typeof x + ':' + String(x);
class Q { constructor(x, y) { this.x = x; this.y = y; this.z = 0; } get() { return this.x; } }
class R { constructor(x, y) { this.z = x; this.x = y; this.y = 1.5; } get() { return this.z; } }
class E extends Q { constructor(x, y) { super(y, x); this.q = x; } get w() { return this.q; } set w(v) { this.q = v; this.x = v; } get() { return super.get() + this.q; } sup(a) { return super.get() + a; } }
for (const C of [Q, R]) Object.defineProperty(C.prototype, 'w', {get() { return this.y; }, set(v) { this.y = v; }, configurable: true});
function sum() { let s = 0; for (let i = 0; i < arguments.length; i++) s += arguments[i]; return s; }
function rest(...r) { return r.length > 1 ? r[1] : r; }
let cnt = 0, cap = () => cnt++; const tx = x => \`<\${typeof x === 'number' ? x | 0 : 7}>\`.length;
let B = [,1,,3,,,6]; B[12] = 5;
let A = [1, 2, 3, 4.5, 5, 6, 7, 8], S = 'hello wörld, 12345', O = {a: 1, b: 2, c: 3.5, d: 'q', m(q) { return this.a + q; }};
let P = [new Q(1, 2), new R(3, 4), new Q(5.5, 6), new R(7, 8), new E(9, 10)];
const T8 = new Int8Array(16), T32 = new Int32Array(16), TF = new Float64Array(16), TU = new Uint8Array(16), TC = new Uint8ClampedArray(16), T16 = new Uint16Array(16), TFF = new Float32Array(16), TU32 = new Uint32Array(16);
let CALLS = 0;`);
const nf = 1 + rnd(4);
for (let k = 0; k < nf; k++) {
  vars = ['a', 'b', 'c', 'd']; ints = []; inFn = true;
  out.push(`function f${k}(a, b) {\n  if (++CALLS > 3000 || --FUEL < 0) return a;\n  let c = ${pick(nums)}, d = ${pick(nums)};\n${block(1)}\n${block(1)}\n  return ${num()};\n}`);
  fnames.push('f' + k);
}
vars = ['u', 'w']; inFn = false; ints = ['k'];
out.push(`let u = 1, w = 2; let L = [];
for (let k = 0; k < 60; k++) {
  CALLS = 0; FUEL = 3000;
  try {
    ${fnames.map(f => `u = ${f}(${pick(['k','k*0.5','k|0','u','w'])}, ${pick(['w','u','k','3','"7"','k%5'])}); w = ${f}(u, k);`).join('\n    ')}
  } catch (e) { u = e.name || 'thrown'; }
  L.push(show(u) + '/' + show(w));
}
console.log(L.join(' '));
console.log(show(A), show(B), show(cnt), show(P[4].q), show(O.a), show(O.b), show(O.c), show(G), show(H), P.map(p => show(p.x) + show(p.y) + show(p.z)).join());
console.log([T8, T32, TF, TU, TC, T16, TFF, TU32].map(t => Array.from(t).map(show).join()).join(' | '));`);
console.log(out.join('\n'));
