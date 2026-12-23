//! Whole programs, run by `cjs`. What each must print is in the file beside
//! it, and was compared with what Node and Chrome print.

use std::path::Path;
use std::process::Command;

fn cjs(args: &[&str]) -> (String, String) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
    let mut c = Command::new(env!("CARGO_BIN_EXE_cjs"));
    let out = c.args(args).current_dir(here).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (text(&out.stdout), text(&out.stderr))
}

fn check(name: &str, want: &str) {
    let (out, err) = cjs(&[name]);
    assert_eq!(out, want.replace("\r\n", "\n"), "{name}: {err}");
    assert_eq!(err, "", "{name}");
}

macro_rules! programs {
    ($($test:ident $file:literal;)*) => {
        $(#[test]
        fn $test() {
            check($file, include_str!(concat!("programs/", $file, ".out")));
        })*
    };
}

programs! {
    classes "classes.js";
    deep_expressions "deep-expressions.js";
    errors "errors.js";
    generators_and_promises "generators.js";
    old_regular_expressions "old-regexps.js";
    regular_expressions "regexps.js";
    values_and_library "values.js";
    modules "main.mjs";
    typescript "typed.ts";
}

#[test]
fn webassembly() {
    let (out, err) = cjs(&["fib.wasm", "fib", "20"]);
    assert_eq!((out.trim(), err.as_str()), ("6765", ""));
}
