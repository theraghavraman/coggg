//! Realms: programs with built-in objects of their own that use each other's.

use cognet_js::value::Value;
use cognet_js::vm::Vm;

fn text(vm: &mut Vm, v: Value) -> String {
    vm.to_str(&v).map(|s| s.to_rust()).unwrap_or_default()
}

fn run(vm: &mut Vm, code: &str) -> String {
    match vm.run_script(code, "") {
        Ok(v) => text(vm, v),
        Err(e) => cognet_js::cli::describe(vm, &e),
    }
}

/// Two realms, each with the other's `globalThis` as `other`.
fn two() -> (Vm, u32) {
    let mut vm = Vm::new();
    let r = vm.new_realm();
    let a = vm.global;
    let b = vm.in_realm(r, |vm| vm.global);
    let k = vm.atom("other");
    vm.def(a, k, b, 7);
    vm.in_realm(r, |vm| vm.def(b, k, a, 7));
    (vm, r)
}

#[test]
fn functions_run_where_they_are_from() {
    let (mut vm, r) = two();
    vm.in_realm(r, |vm| {
        run(vm, "var name = 'b', log = []; let hidden = 5; function who() { return name + hidden + [].constructor.name + ([] instanceof Array); } class Point { constructor(x) { this.x = x; } get twice() { return this.x * 2; } } function* count() { yield name; yield [1]; } async function later(f) { log.push(name); await null; log.push(name); return f(); }")
    });
    for (code, want) in [
        ("var name = 'a'; other.who()", "b5Arraytrue"),
        ("typeof hidden", "undefined"),
        ("other.Array === Array", "false"),
        ("var l = other.eval('[1, 2, 3]'); (l instanceof Array) + ' ' + Array.isArray(l) + ' ' + l.map((x) => x + 1).join()", "false true 2,3,4"),
        ("(l.map((x) => x) instanceof other.Array) + ' ' + (Array.prototype.map.call(l, (x) => x) instanceof Array)", "true true"),
        ("var P = other.eval('Point'), p = new P(4); p.twice + ' ' + (p instanceof P) + ' ' + (p instanceof Object) + ' ' + (p instanceof other.Object)", "8 true false true"),
        ("class Q extends P { constructor() { super(9); this.mine = [] instanceof Array; } } var q = new Q(); q.twice + ' ' + q.mine + ' ' + (q instanceof other.Object)", "18 true true"),
        ("var c = [...other.count()]; c[0] + (c[1] instanceof other.Array)", "btrue"),
        ("try { other.eval('null.x') } catch (e) { (e instanceof TypeError) + ' ' + (e instanceof other.TypeError) + ' ' + e.name }", "false true TypeError"),
        ("other.Object.prototype.shared = 1; ({}).shared + ' ' + other.eval('({}).shared')", "undefined 1"),
        ("other.setBack = () => name; other.eval('setBack()')", "a"),
        ("[3, 1, 2].sort(other.eval('(a, b) => { log.push(name); return a - b; }')).join() + new Set(other.log).size", "1,2,31"),
        ("var got; other.later(() => name).then((x) => { got = x + ([] instanceof Array); }); 1", "1"),
    ] {
        assert_eq!(run(&mut vm, code), want, "{code}");
    }
    vm.run_jobs().unwrap_or(());
    assert_eq!(run(&mut vm, "got + other.log.slice(-2)"), "atrueb,b");
}

/// The same thousands of times, so that it is machine code.
#[test]
fn calls_across_get_no_shortcut() {
    let (mut vm, r) = two();
    vm.in_realm(r, |vm| {
        run(vm, "var n = 0, box = { get v() { return n; } }; function add(x) { n += x; return [n] instanceof Array; } function Made(x) { this.x = x; } function deep(k, f) { return k ? f(k - 1, deep) : n; }")
    });
    let code = "
        var n = 'mine', add = other.add, Made = other.eval('Made'), ok = 0, sum = 0;
        function own(x) { return typeof n === 'string' && [x] instanceof Array; }
        function deep(k, f) { return k ? f(k - 1, deep) : n; }
        for (let i = 0; i < 60000; i++) {
          const f = i % 3 ? add : own;
          if (f(1)) ok++;
          if (add(0) && own(0)) ok++;
          const m = new Made(i);
          if (m instanceof Made && m.x === i && !(m instanceof Object)) sum++;
          if (other.box.v === i - Math.floor(i / 3)) sum++;
          if (Math.floor.call(null, i + 0.5) === i && other.Math.floor(i + 0.5) === i) sum++;
        }
        [ok, sum, other.eval('n'), n, deep(6, other.deep), deep(7, other.deep)].join()";
    assert_eq!(run(&mut vm, code), "120000,180000,40000,mine,mine,40000");
}

#[test]
fn one_that_is_let_go_stays_while_it_is_used() {
    let (mut vm, r) = two();
    vm.in_realm(r, |vm| run(vm, "var secret = [1, 2]; let more = 3; function tell() { return secret.concat(more).join() + ([] instanceof Array); }"));
    run(&mut vm, "var tell = other.tell; delete globalThis.other; 1");
    vm.let_go(r);
    for _ in 0..3 {
        vm.temps.clear();
        vm.collect();
        assert!(vm.has_realm(r));
        assert_eq!(run(&mut vm, "tell()"), "1,2,3true");
    }
    let before = vm.heap.live;
    run(&mut vm, "tell = null; 1");
    vm.temps.clear();
    vm.collect();
    assert!(!vm.has_realm(r));
    assert!(vm.heap.live + 500 < before, "{} {before}", vm.heap.live);
    // Its number is free for the next.
    assert_eq!(vm.new_realm(), r);
    assert_eq!(
        vm.in_realm(r, |vm| run(vm, "typeof secret + [1].map(String)")),
        "undefined1"
    );
}
