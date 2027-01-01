// cjs --shell one.js NAME FILES... : runs the Octane benchmarks in FILES with base.js (NAME is unused).
load("base.js"); for (const f of scriptArgs.slice(1)) load(f);
BenchmarkSuite.RunSuites({ NotifyResult(n, r) { print(n + ": " + r); }, NotifyScore(s) { print("Score: " + s); } });
