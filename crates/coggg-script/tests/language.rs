//! The language itself, where the interpreter had it wrong (2.3): see
//! `vendor/README.md`. Expected values are what Node prints.

use coggg_engine::dom::Document;
use coggg_script::{Env, PageScript};

fn check(cases: &[(&str, &str)]) {
    let mut ps = PageScript::new();
    let mut doc = Document::new();
    let env = Env {
        url: "https://example.com/".into(),
        ..Default::default()
    };
    for (code, want) in cases {
        let code = format!("JSON.stringify((() => {{ {code} }})())");
        let (value, out) = ps.eval(&mut doc, env.clone(), &code);
        assert_eq!(&value, want, "{code}\n{:?}", out.errors);
    }
}

#[test]
fn this_reaches_through_arrow_functions() {
    check(&[
        (
            "const k = f => f(); const o = {x: 5, a() { return k(() => k(() => k(() => this.x))); }};
             return o.a()",
            "5",
        ),
        (
            "class A { x = 1; m() { return [1, 2].map(a => [3].map(b => a + b + this.x)); }
                       get g() { return (() => (() => this.x)())(); } }
             const a = new A; return [a.m(), a.g]",
            "[[[5],[6]],1]",
        ),
        (
            "class B { hi() { return 'b'; } }
             class C extends B { hi() { const f = () => () => super.hi() + 'c'; return f()(); } }
             return new C().hi()",
            "\"bc\"",
        ),
        (
            "function f(a = () => () => this.q) { return a()(); } return f.call({q: 9})",
            "9",
        ),
        (
            "function F() { return (() => () => arguments[0] + arguments.length)()(); } return F(5, 6)",
            "7",
        ),
    ]);
}

#[test]
fn rest_leaves_out_what_was_taken_apart() {
    check(&[
        (
            "const {a, b: {c = 5, ...d} = {}, ...e} = {a: 1, b: {x: 1}, z: 3}; return [a, c, d, e]",
            "[1,5,{\"x\":1},{\"z\":3}]",
        ),
        (
            "const k = 'z'; const {[k]: {q = 9}, ...r} = {z: {}, m: 3}; return [q, r]",
            "[9,{\"m\":3}]",
        ),
        (
            "const o = {}; ({a: o.x, b: [o.y], ...o.z} = {a: 1, b: [2], c: 3}); return o",
            "{\"x\":1,\"y\":2,\"z\":{\"c\":3}}",
        ),
    ]);
}

#[test]
fn shorter_arrays_lose_their_end_every_time() {
    check(&[
        (
            "function cut(a) { a.length = 0; } const r = [];
             for (let i = 0; i < 3; i++) { const a = [1, 2, 3]; cut(a); r.push(0 in a); a.push(7); r.push(a.join()); }
             return r",
            "[false,\"7\",false,\"7\",false,\"7\"]",
        ),
        (
            "function pop(a) { a.length--; return a[a.length] === undefined; }
             return [pop([1, 2]), pop([1, 2]), pop([1, 2])]",
            "[true,true,true]",
        ),
        (
            "function one(o) { o.length = 1; return o; } return [one({length: 3}), one([1, 2]), one({}), one([3, 4])]",
            "[{\"length\":1},[1],{\"length\":1},[3]]",
        ),
    ]);
}

#[test]
fn prototypes_may_change_after_use() {
    check(&[
        (
            "function P() {} P.prototype.v = 1; const o = new P; const g = () => o.v;
             const r = [g(), g()]; P.prototype.v = 7; r.push(g()); delete P.prototype.v; r.push(g() === undefined);
             return r",
            "[1,1,7,true]",
        ),
        (
            "function F() {} F.prototype.a = 1; F.prototype.b = 2; const f = new F; const g = () => f.b;
             g(); g(); delete F.prototype.a; return g()",
            "2",
        ),
        (
            "class B { get x() { return 1; } } class C extends B {} const c = new C; const g = () => c.x;
             const r = [g(), g()];
             Object.defineProperty(C.prototype, 'x', {value: 3, configurable: true}); r.push(g());
             delete C.prototype.x; r.push(g()); return r",
            "[1,1,3,1]",
        ),
        (
            "function P() {} P.prototype.v = 1; const set = (o, x) => { o.v = x; }; const r = [];
             for (let i = 0; i < 3; i++) { const o = new P; set(o, i); r.push(o.v, P.prototype.v); } return r",
            "[0,1,1,1,2,1]",
        ),
    ]);
}

#[test]
fn dates_the_way_people_write_them() {
    let utc = |s: &str| format!("return new Date('{s}').toISOString()");
    let cases = [
        ("5 January 2021 10:00 UTC", "2021-01-05T10:00:00.000Z"),
        ("Jan 5, 2021 10:00 GMT", "2021-01-05T10:00:00.000Z"),
        ("12/25/2020 3:30 PM UTC", "2020-12-25T15:30:00.000Z"),
        ("12/25/20 12:00 AM Z", "2020-12-25T00:00:00.000Z"),
        ("2021/02/03 04:05:06.7 UTC", "2021-02-03T04:05:06.700Z"),
        (
            "Tue Mar 01 2022 00:00:00 GMT+0100 (CET)",
            "2022-02-28T23:00:00.000Z",
        ),
        (
            "Tue, 01 Mar 2022 10:20:30 -0530",
            "2022-03-01T15:50:30.000Z",
        ),
        ("Dec 17 1995 EST", "1995-12-17T05:00:00.000Z"),
        ("2021-06-01T00:00:00Z", "2021-06-01T00:00:00.000Z"),
    ];
    for (text, want) in cases {
        check(&[(&utc(text), &format!("\"{want}\""))]);
    }
    check(&[(
        "return ['nonsense', '', '13/40/2020', 'Foo 5 2020', '1:99 Jan 5 2020', '5']
                 .map(d => isNaN(new Date(d)))",
        "[true,true,true,true,true,true]",
    )]);
}

#[test]
fn text_is_in_alphabetical_order() {
    check(&[
        (
            "return ['résumé', 'resume', 'Resume', 'zebra', 'Äpfel', 'apple', '_x', '9a', '10', 'É', 'e', 'n', 'ñ', 'o']
                     .sort((a, b) => a.localeCompare(b))",
            "[\"_x\",\"10\",\"9a\",\"Äpfel\",\"apple\",\"e\",\"É\",\"n\",\"ñ\",\"o\",\"resume\",\"Resume\",\"résumé\",\"zebra\"]",
        ),
        (
            "return ['a10', 'a9', 'A1'].sort((a, b) => a.localeCompare(b, undefined, {numeric: true, sensitivity: 'base'}))",
            "[\"A1\",\"a9\",\"a10\"]",
        ),
    ]);
}

#[test]
fn older_and_smaller_things() {
    check(&[
        ("return 'abc'.substr(-2, 1) + escape('ä b')", "\"b%E4%20b\""),
        ("return /^class\\b/.test(class A {})", "true"),
        (
            "return (1234567.891).toLocaleString() + ' ' + (0.256).toLocaleString('en-US', {style: 'percent'})",
            "\"1,234,567.891 26%\"",
        ),
        (
            "return new Date(Date.UTC(2020, 11, 5)).toLocaleDateString('en-US',
                {weekday: 'long', year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC'})",
            "\"Saturday, December 5, 2020\"",
        ),
        (
            "const m = new Map([[1, {a: new Date(5)}]]); const c = structuredClone(m); c.get(1).a.setTime(6);
             return [m.get(1).a.getTime(), c.get(1).a.getTime()]",
            "[5,6]",
        ),
    ]);
}

#[test]
fn numbers_stored_in_a_hot_loop_stay_right() {
    // JetStream's stanford-crypto-aes never finished on arm64: machine code
    // that stored a number into a growing array left a stale copy of it,
    // and sjcl's AES tables came out wrong (coggg-js 0.6.1).
    check(&[(
        "function counting() {
           var k = [];
           for (var i = 0; i < 256; i++) k[i] = (i * 167 + 13) & 255;
           k[5] = 0;
           var g = 0, s = 0, m, e, n, d = [];
           for (var i = 0; i < 3000; i++) {
             m = g ^ g << 1; s = (s + m) & 0xffffff; d[m & 255] = i;
             n = 16843008 * m; e = 0; while (4 > e) e++; g = k[g & 255] || 1;
           }
           return s;
         }
         function sbox() {
           var c = [], h = [], k = [], e, f, g, l, m;
           for (e = 0; 0x100 > e; e++) k[(h[e] = e << 1 ^ 283 * (e >> 7)) ^ e] = e;
           for (f = g = 0; !c[f]; f ^= l || 1, g = k[g] || 1) {
             m = g ^ g << 1 ^ g << 2 ^ g << 3 ^ g << 4; m = m >> 8 ^ m & 255 ^ 99;
             c[f] = m; l = h[f];
             for (e = 0; 4 > e; e++);
           }
           return c.slice(0, 16).join(' ');
         }
         return [counting(), sbox()]",
        "[766740,\"99 124 119 123 242 107 111 197 48 1 103 43 254 215 171 118\"]",
    )]);
}
