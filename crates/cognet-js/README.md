# Cognet JS

A JavaScript engine written from scratch, in Rust, with **no dependencies**,
and with **its own compiler to machine code** for Intel, AMD and ARM
processors, Apple's among them. It is the engine inside the Cognet browser,
and it works on its own.

- **Today's JavaScript, but for `Temporal` and `Intl`.** Of the official suite
  (test262) it passes 82,499 of the 82,500 runs it tries; what is left out is
  said below.
- **WebAssembly**, including garbage-collected types, exceptions, SIMD, tail
  calls and 64-bit memories. All 66,062 official checks that it runs pass.
- **TypeScript files run as they are**, without a build step.
- **What runs often becomes machine code** while it runs, on Linux, macOS and
  Windows: up to eight times the speed of version 0.1.
- **Several worlds in one memory.** Pages in frames each have their own
  `Array`, `Object` and so on, and still use each other's objects directly,
  as the language says (`Vm::new_realm`).
- **Made for hostile code.** Time, memory and depth have limits that a program
  can't get around, in machine code too. All `unsafe` code is in two places,
  the machine code compiler and the allocator; built without them
  (`--no-default-features`), there is none, and Rust's compiler sees to it.

## Try it

    cargo build --release
    ./target/release/cjs                      # ask for lines and run each
    ./target/release/cjs program.js           # also .mjs, .ts, .mts
    ./target/release/cjs program.wasm         # WASI programs: Rust, Go, C, C++ …
    ./target/release/cjs module.wasm fib 20   # one exported function
    ./target/release/cjs --no-jit program.js  # without machine code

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

Octane scores, higher is better, all measured on the same two-core cloud
machine; runs vary by some 15 %:

| | Cognet JS 0.3 | only interpreted | version 0.1 | QuickJS-ng | Boa 0.22 | V8 12.4 (Node 22) |
|---|--:|--:|--:|--:|--:|--:|
| Richards | 8600 | 1085 | 1156 | 932 | 253 | 49,197 |
| DeltaBlue | 5851 | 1262 | 1220 | 945 | 232 | 105,200 |
| Crypto | 11,266 | 1721 | 1737 | 1322 | 260 | 51,186 |
| RayTrace | 4241 | 1679 | 1176 | 1937 | 401 | 81,621 |
| EarleyBoyer | 5417 | 3783 | 1770 | 2450 | 442 | 76,153 |
| RegExp | 893 | 933 | 549 | 431 | 60 | 10,567 |
| Splay | 1864 | 2035 | 1027 | 3366 | 584 | 9,699 |
| NavierStokes | 22,319 | 2330 | 2627 | 2466 | 623 | 55,391 |
| Typescript | 14,299 | 11,598 | 10,298 | 12,077 | – | 69,184 |

So: programs that mostly calculate run at a fifth to two fifths of Chrome's
speed, those made of many small functions and objects at a twentieth to a
sixth. Chrome's engine has had many more years of work, puts small functions
inside others, and has a quicker way to make objects. Those are the next
steps.

What a single step takes, in billionths of a second:

| | machine code | interpreted | Node 22 |
|---|--:|--:|--:|
| `a[i]` | 1.2 | 15 | 0.9 |
| `const {a, b} = q` | 3.0 | 54 | 0.6 |
| calling a function | 4.9 | 23 | 0.7 |
| a getter | 38 | 100 | 0.6 |
| `new Point(x, y)` | 40 | 54 | 3.0 |
| one element in `forEach` | 70 | 101 | 2.0 |

WebAssembly is still interpreted, and regular expressions are too.

## What it doesn't have

- Machine code for WebAssembly and regular expressions.
- `Intl` and `Temporal`. The browser adds a small `Intl` for English.
- In TypeScript: decorators, JSX, CommonJS forms.
- Real threads that share memory: `SharedArrayBuffer` and `Atomics` work, but
  only within one engine. The browser's workers each have an engine of their
  own and send each other messages.

## Tests

    cargo test --release
    # the official suites; clone them first
    cargo run --release --bin test262 -- PATH/TO/test262
    cargo run --release --bin wasmspec -- FILES.json      # made by wasm-tools json-from-wast

`--collect-every BYTES` makes `test262` run the garbage collector all the
time, which finds values that something forgot to keep; with
`--profile checked` all of Rust's own checks are on as well.

Machine code is tested by making it at once instead of after a while
(`--features eager`): the whole suite passes that way too, on x86-64 and, in
an emulator, on ARM. `tests/programs/random.js` writes random programs that
are mean to a compiler that guesses; what they print is compared with and
without machine code, and with Node.

The one that fails, `assign-to-global-undefined.js` in strict mode, wants an
error for a variable that disappears between two halves of one assignment.
Left out are 5,886 tests: 4,638 about `Temporal`, some that need several
threads, tail calls (which Chrome and Firefox don't
have either) and proposals that aren't in the language yet; the list is at the
top of `src/bin/test262.rs`. The folder about `Intl` (3,436 tests) isn't run
at all.

How it works inside is in [DESIGN.md](DESIGN.md).

## Licence

MIT or Apache-2.0, whichever you like. `src/unicode.bin` is made from the
Unicode Character Database, under the [Unicode licence](LICENSE-UNICODE).
