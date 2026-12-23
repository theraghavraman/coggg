//! Programs that never end or eat all memory are stopped, whatever they do.

use cognet_js::vm::{Halt, Vm};
use std::time::{Duration, Instant};

fn stopped(code: &str) -> &'static str {
    let mut vm = Vm::new();
    vm.limits.until = Some(Instant::now() + Duration::from_millis(300));
    vm.limits.heap = 64 << 20;
    let begun = Instant::now();
    let r = vm.run_script(code, "test.js");
    let ended = matches!(r, Err(Halt::Stop));
    assert!(
        ended,
        "{code} went on or ended: {}",
        r.map_or(String::new(), |v| vm.inspect(&v))
    );
    assert!(
        begun.elapsed() < Duration::from_secs(20),
        "{code} took long"
    );
    vm.stopped.unwrap_or("")
}

#[test]
fn endless_programs_end() {
    for code in [
        "for (;;);",
        "try { for (;;); } finally { for (;;); }",
        "try { for (;;); } catch (e) { x = 1; }",
        "const f = () => { try { f(); } finally { f(); } }; f();",
        "function* g() { for (;;) yield; } for (const x of g());",
        "/^(a|a?)+$/.test('a'.repeat(40) + 'b');",
        "'a'.repeat(1 << 20).split('').sort(() => { for (;;); });",
        "new Proxy({}, { get: () => { for (;;); } }).x;",
        "let n = 3n; for (;;) n = n * n;",
        "Array.from({ length: 2 ** 31 }, () => 1);",
        "let s = 0; for (let i = 0; ; i = i + 1 | 0) s += i;",
        "const f = x => x & 1 ? g(x + 1) : g(x), g = x => x; for (let i = 0; ; i = f(i));",
        "const o = { get x() { return 1; } }; for (; o.x; );",
        "const a = [1, 2, 3]; for (;;) a.forEach(x => a[0] = x);",
        "const m = { valueOf() { return 1; } }; for (let i = 0; i < 2; ) i = m * 1;",
        "function A() { this.a = arguments.length; } for (;;) new A(1, 2);",
    ] {
        stopped(code);
    }
}

#[test]
fn hungry_programs_end() {
    for code in [
        "const a = []; for (;;) a.push({});",
        "const a = []; for (;;) a.push('x'.repeat(1000) + a.length);",
        "const m = new Map(); for (let i = 0; ; i++) m.set(i, [i]);",
        "let f = () => 1; for (;;) { const g = f; f = () => g; }",
        "let l = null; for (;;) l = { l, a: 1, b: [l] };",
        "let s = ['']; for (let i = 0; ; i++) s[i] = s[i >> 1] + i + '................................';",
        "class A { constructor(b) { this.b = b; } } let a; for (;;) a = new A(a);",
    ] {
        stopped(code);
    }
}

/// Each round of the loop stops in the middle and goes on later.
#[test]
fn endless_waiting_ends() {
    let mut vm = Vm::new();
    vm.limits.until = Some(Instant::now() + Duration::from_millis(300));
    let code = "(async () => { for (;;) await null; })(); 1";
    let mut r = vm.run_script(code, "test.js").map(|_| ());
    while r.is_ok() && vm.has_jobs() {
        r = vm.run_jobs();
    }
    assert!(matches!(r, Err(Halt::Stop)));
}

#[test]
fn deep_recursion_is_an_error_to_catch() {
    let mut vm = Vm::new();
    for (before, code) in [
        ("function f() { return f() + 1; }", "f()"),
        (
            "let a = []; for (let i = 0; i < 1e5; i++) a = [a];",
            "JSON.stringify(a)",
        ),
        (
            "const o = { toString() { return `${this}`; } };",
            "String(o)",
        ),
        ("", "eval('('.repeat(1e5))"),
        ("class A { static get x() { return this.x; } }", "A.x"),
    ] {
        let code = format!(
            "(() => {{ {before} try {{ {code}; }} catch (e) {{ return e.name; }} return 'none'; }})()"
        );
        let Ok(v) = vm.run_script(&code, "test.js") else {
            panic!("{code}: stopped")
        };
        let name = vm.inspect(&v);
        let right = name.contains("RangeError") || name.contains("SyntaxError");
        assert!(right, "{code}: {name}");
    }
}

#[test]
fn another_thread_can_stop_a_program() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let flag = std::sync::Arc::new(AtomicBool::new(false));
    let mut vm = Vm::new();
    vm.limits.cancel = Some(flag.clone());
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        flag.store(true, Ordering::Relaxed);
    });
    let begun = Instant::now();
    assert!(vm.run_script("for (;;);", "").is_err());
    assert!(vm.stopped.is_some());
    assert!(begun.elapsed() < Duration::from_secs(5));
    other.join().unwrap();
}
