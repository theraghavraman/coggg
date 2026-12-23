# Patched dependencies

Copies of three crates from crates.io with small changes, used through
`[patch.crates-io]` in the workspace's `Cargo.toml`. Every change is marked
`Cognet patch` in the source:

    grep -rn "Cognet patch" vendor

| Crate | Version | Why it is patched |
| --- | --- | --- |
| `boa_engine` | 0.22.0 | A page script can be stopped after a time or memory limit, wherever it is (nested loops, recursion, callbacks, built-in methods), and strings can't grow until memory runs out |
| `boa_parser` | 0.22.0 | A script nested too deeply, or one endless expression, is a syntax error instead of a stack overflow |
| `regress` | 0.12.0 | The same time limit inside regular expressions, plus the `deadline` module all three use |

Tests, benches and packaging files were removed. To update: copy the new
version, apply the marked changes again and run
`cargo test -p cognet-script`.
