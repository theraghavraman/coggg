# Patched dependencies

Copies of four crates from crates.io with small changes, used through
`[patch.crates-io]` in the workspace's `Cargo.toml`. Every change is marked
`Cognet patch` in the source:

    grep -rn "Cognet patch" vendor

| Crate | Version | Why it is patched |
| --- | --- | --- |
| `boa_ast` | 0.22.0 | `this` in an arrow function inside another arrow function is the outer function's |
| `boa_engine` | 0.22.0 | A page script can be stopped after a time or memory limit, wherever it is (nested loops, recursion, callbacks, built-in methods), and strings can't grow until memory runs out. `import()` can wait for a file that is still being fetched, and a module says what it imports. Corrected: `array.length = n` removes elements when the assignment runs again; a property found on a prototype is looked up again once the prototype has changed (it could end in a panic); `{a: {b}, ...rest}` leaves `a` out of `rest`; a class shows as `class …` in its text. `Date` reads the other ways to write a date that browsers read |
| `boa_parser` | 0.22.0 | A script nested too deeply, or one endless expression, is a syntax error instead of a stack overflow. A module may end right after `export {…}`, and `export default async () => …` is an expression |
| `regress` | 0.12.0 | The same time limit inside regular expressions, plus the `deadline` module they use |

Tests, benches and packaging files were removed. To update: copy the new
version, apply the marked changes again and run
`cargo test -p cognet-script`. The corrections are worth sending to Boa's
authors: `crates/cognet-script/tests/language.rs` has a small case for each.
