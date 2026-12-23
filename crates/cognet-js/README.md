# Cognet JS

A JavaScript engine written from scratch, in Rust, with **no dependencies and
no `unsafe` code**. It is the engine inside the Cognet browser, and it works
on its own.

- **Today's JavaScript, but for `Temporal` and `Intl`.** Of the official suite
  (test262) it passes 82,129 of the 82,130 runs it tries; what is left out is
  said below.
- **WebAssembly**, including garbage-collected types, exceptions, SIMD, tail
  calls and 64-bit memories. All 66,062 official checks that it runs pass.
- **TypeScript files run as they are**, without a build step.
- **Made for hostile code.** Time, memory and depth have limits that a program
  can't get around, and the compiler (`#![forbid(unsafe_code)]`) rules out
  whole classes of memory bugs.

## Try it

    cargo build --release
    ./target/release/cjs                      # ask for lines and run each
    ./target/release/cjs program.js           # also .mjs, .ts, .mts
    ./target/release/cjs program.wasm         # WASI programs: Rust, Go, C, C++ …
    ./target/release/cjs module.wasm fib 20   # one exported function

In a program of your own (see `examples/embed.rs`):

```rust
let mut vm = cognet_js::vm::Vm::new();
vm.limits.until = Some(Instant::now() + Duration::from_secs(2));
let v = vm.run_script("[1, 2, 3].map(x => x * 2).join()", "hello.js")?;
println!("{}", vm.inspect(&v));   // '2,4,6'
```

## What runs on it

Tried with real programs, not only with test suites:

| | |
|---|---|
| Frameworks, in the browser | React 19, Vue 3.5, Svelte 5, Solid 2, Angular 22, Preact, Lit, Alpine, htmx, Stimulus, Mithril, petite-vue; sites made with Next.js 16, Nuxt, SvelteKit and Astro |
| Rust 1.97, Go 1.27, C++ | compiled to WebAssembly, run with `cjs` |
| Python 3.14 (Pyodide) | in the browser; it needs about 20 seconds to start |
| MoonBit | its own compiler, 5 MB of JavaScript, runs on the engine; so do the programs it makes |
| TypeScript | types, enums, namespaces, parameter properties; not decorators, JSX or CommonJS (`import x = require()`) |

Rattle, Anthropic's language with proofs, has not been tried: its compiler
makes programs for x86-64 Linux, and the unofficial way from there to
WebAssembly was not run here.

## How fast

An interpreter, not a machine-code compiler. Octane scores, higher is better,
all measured one after the other on the same two-core cloud machine; they vary
by some 15 % from run to run:

| | Cognet JS | Boa 0.22 | QuickJS-ng | V8 12.4 (Node 22) |
|---|--:|--:|--:|--:|
| Richards | 1156 | 253 | 932 | 49,197 |
| DeltaBlue | 1220 | 232 | 945 | 105,200 |
| Crypto | 1737 | 260 | 1322 | 51,186 |
| RayTrace | 1176 | 401 | 1937 | 81,621 |
| EarleyBoyer | 1770 | 442 | 2450 | 76,153 |
| RegExp | 549 | 60 | 431 | 10,567 |
| Splay | 1027 | 584 | 3366 | 9,699 |
| NavierStokes | 2627 | 623 | 2466 | 55,391 |
| Typescript | 10,298 | – | 12,077 | 69,184 |

So: two to nine times faster than Boa, about as fast as QuickJS (behind it
where a program makes very many objects), and far behind Chrome in long
calculations, because Chrome turns programs into machine code while they run.
Pages rarely notice; games, video editors and the like do.

## What it doesn't have

- A compiler to machine code. That can't be done without `unsafe` code.
- `Intl` and `Temporal`. The browser adds a small `Intl` for English.
- In TypeScript: decorators, JSX, CommonJS forms.
- Real threads: `SharedArrayBuffer` and `Atomics` work, workers don't exist.

## Tests

    cargo test --release
    # the official suites; clone them first
    cargo run --release --bin test262 -- PATH/TO/test262
    cargo run --release --bin wasmspec -- FILES.json      # made by wasm-tools json-from-wast

`--collect-every BYTES` makes `test262` run the garbage collector all the
time, which finds values that something forgot to keep; with
`--profile checked` all of Rust's own checks are on as well.

The one that fails, `assign-to-global-undefined.js` in strict mode, wants an
error for a variable that disappears between two halves of one assignment.
Left out are 6,075 tests: 4,638 about `Temporal`, some that need several
threads or several sets of globals, tail calls (which Chrome and Firefox don't
have either) and proposals that aren't in the language yet; the list is at the
top of `src/bin/test262.rs`. The folder about `Intl` (3,436 tests) isn't run
at all.

How it works inside is in [DESIGN.md](DESIGN.md).

## Licence

MIT or Apache-2.0, whichever you like. `src/unicode.bin` is made from the
Unicode Character Database, under the [Unicode licence](LICENSE-UNICODE).
