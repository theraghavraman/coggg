function* walk(t) { if (t) { yield* walk(t.l); yield t.v; yield* walk(t.r); } }
const tree = { v: 4, l: { v: 2, l: { v: 1 }, r: { v: 3 } }, r: { v: 6 } }; console.log([...walk(tree)].join());
function* talk() { try { const a = yield 1; const b = yield a * 2; return a + b; } catch (e) { yield 'caught ' + e; } finally { console.log('done'); } }
let g = talk(); console.log(g.next().value, g.next(5).value, JSON.stringify(g.next(6)));
g = talk(); g.next(); console.log(g.throw('x').value, JSON.stringify(g.return(9)), JSON.stringify(g.next()));
const it = { from: 1, to: 3, *[Symbol.iterator]() { for (let i = this.from; i <= this.to; i++) yield i; } }; const [a, ...rest] = it; console.log(a, rest.join());
const closed = { [Symbol.iterator]() { return { i: 0, next() { return { value: this.i++, done: false }; }, return() { console.log('closed'); return {}; } }; } };
for (const x of closed) if (x > 2) break; const [p, q] = closed; console.log(p, q);
console.log(Iterator.from([1, 2, 3, 4]).filter((x) => x % 2).map((x) => x * 10).toArray().join(), [...it].entries().take(2).toArray().join('|'));
async function* ticks(n) { for (let i = 0; i < n; i++) { await null; yield i; } }
(async () => { let s = ''; for await (const x of ticks(4)) s += x; console.log(s); const r = await Promise.allSettled([Promise.resolve(1), Promise.reject(new Error('no')), 3]); console.log(r.map((x) => x.status[0] + (x.value ?? x.reason.message)).join());
  console.log(await Promise.any([Promise.reject(1), new Promise((ok) => setTimeout(ok, 5, 'late'))]), await Promise.race([new Promise(() => {}), 'first'])); try { await Promise.any([]); } catch (e) { console.log(e.name, e.errors.length); }
  const order = []; setTimeout(() => { order.push('timer'); console.log(order.join()); }, 0); Promise.resolve().then(() => order.push('then')); queueMicrotask(() => order.push('micro')); order.push('now'); })();
