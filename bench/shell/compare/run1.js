load(scriptArgs[0]);
const b = new Benchmark(); const n = +(scriptArgs[1] || 10); const t0 = Date.now();
for (let i = 0; i < n; i++) { const t = Date.now(); b.runIteration(); if (i < 2 || i == n - 1) print("iteration", i, Date.now() - t, "ms"); }
print("total", Date.now() - t0, "ms");
