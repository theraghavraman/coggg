load("JetStream/SeaMonster/sjlc.js");
load("JetStream/SeaMonster/stanford-crypto-aes.js");
let t0 = Date.now(), b = new Benchmark();
for (let i = 0; i < 120; i++) { let t = Date.now(); b.runIteration(); if (i < 3 || i % 20 == 0) print("aes iteration", i, Date.now() - t, "ms"); }
print("aes total", Date.now() - t0, "ms");
