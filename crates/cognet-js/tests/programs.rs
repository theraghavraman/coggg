//! Whole programs, run by `cjs`. What each must print is in the file beside
//! it, and was compared with what Node and Chrome print.

use std::path::Path;
use std::process::Command;

fn cjs(args: &[&str]) -> (String, String) {
    run(args, &[])
}

fn run(args: &[&str], settings: &[(&str, &str)]) -> (String, String) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
    let mut c = Command::new(env!("CARGO_BIN_EXE_cjs"));
    c.args(args)
        .current_dir(here)
        .envs(settings.iter().copied());
    let out = c.output().unwrap();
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
    machine_code "machine-code.js";
    modules "main.mjs";
    typescript "typed.ts";
}

#[test]
fn webassembly() {
    let (out, err) = cjs(&["fib.wasm", "fib", "20"]);
    assert_eq!((out.trim(), err.as_str()), ("6765", ""));
}

/// Random programs do the same with and without machine code.
#[test]
fn random_programs() {
    let dir = std::env::temp_dir().join(format!("cognet-js-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for seed in 1..=30 {
        let (program, _) = cjs(&["random.js", &seed.to_string()]);
        let file = dir.join(format!("{seed}.js"));
        std::fs::write(&file, program).unwrap();
        let file = file.to_str().unwrap();
        let with = cjs(&[file]);
        let without = run(&[file], &[("COGNET_JS_NO_JIT", "1")]);
        assert!(with == without, "random.js {seed}");
        assert!(with.0.lines().count() >= 3, "random.js {seed}: {}", with.1);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
