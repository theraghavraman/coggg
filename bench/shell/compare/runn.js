// cjs runn.js N FILE... : loads the files (a JetStream test), runs N iterations.
const n = +scriptArgs[0]; for (const f of scriptArgs.slice(1)) load(f);
const b = new Benchmark(); const t0 = Date.now(); let first = 0;
for (let i = 0; i < n; i++) { const t = Date.now(); b.runIteration(); if (i == 0) first = Date.now() - t; }
if (typeof b.validate == "function") b.validate();
print("first", first, "ms"); print("total", Date.now() - t0, "ms");
