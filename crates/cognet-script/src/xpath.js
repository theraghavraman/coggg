// XPath 1.0 for `document.evaluate` and `XPathEvaluator`. Kept apart from
// prelude.js, which calls this once and hands the classes to the page.
globalThis.__c_xpath = function (Node, DOMException) {
  "use strict";
  const wrong = (m) => new DOMException("The XPath expression is not valid: " + m, "SyntaxError");
  const TOKENS = /\s*(?:(\d+(?:\.\d*)?|\.\d+)|("[^"]*"|'[^']*')|(\/\/|::|\.\.|!=|<=|>=|[()[\]@,|+\-=<>\/.$*])|([\p{L}_][\p{L}\p{N}_.\-]*(?::(?!:)(?:[\p{L}_][\p{L}\p{N}_.\-]*|\*))?))/uy;
  const AXES = new Set(["ancestor", "ancestor-or-self", "attribute", "child", "descendant", "descendant-or-self", "following", "following-sibling", "namespace", "parent", "preceding", "preceding-sibling", "self"]);

  function read(source) {
    const t = [];
    TOKENS.lastIndex = 0;
    for (let at = 0; at < source.length;) {
      const m = TOKENS.exec(source);
      if (!m) { if (/^\s*$/.test(source.slice(at))) break; throw wrong(source); }
      at = TOKENS.lastIndex;
      if (m[1] !== undefined) t.push({ k: "num", v: Number(m[1]) });
      else if (m[2] !== undefined) t.push({ k: "str", v: m[2].slice(1, -1) });
      else if (m[3] !== undefined) t.push({ k: m[3] });
      else {
        // After an operand, these names and `*` are operators.
        const last = t[t.length - 1], operand = last && !/^(@|::|\(|\[|,|and|or|div|mod|\/|\/\/|\||\+|-|=|!=|<|<=|>|>=|\*op)$/.test(last.k);
        t.push(operand && /^(and|or|div|mod)$/.test(m[4]) ? { k: m[4] } : { k: "name", v: m[4] });
      }
      const now = t[t.length - 1], was = t[t.length - 2];
      if (now.k === "*" && was && !/^(@|::|\(|\[|,|and|or|div|mod|\/|\/\/|\||\+|-|=|!=|<|<=|>|>=|\*op)$/.test(was.k)) now.k = "*op";
    }
    return t;
  }

  function parse(source) {
    const t = read(source);
    let i = 0;
    const is = (k) => i < t.length && t[i].k === k;
    const eat = (k) => is(k) && !!++i;
    const need = (k) => { if (!eat(k)) throw wrong("expected " + k); };
    const binary = (next, ops) => () => {
      let a = next();
      while (i < t.length && ops.includes(t[i].k)) { const op = t[i++].k; a = { op, a, b: next() }; }
      return a;
    };
    const steps = (path) => { do path.steps.push(step()); while (eat("//") ? path.steps.push({ axis: "descendant-or-self", test: { type: "node" }, where: [] }) : eat("/")); return path; };
    const where = () => { const l = []; while (eat("[")) { l.push(expr()); need("]"); } return l; };
    function step() {
      if (eat(".")) return { axis: "self", test: { type: "node" }, where: [] };
      if (eat("..")) return { axis: "parent", test: { type: "node" }, where: [] };
      let axis = "child";
      if (eat("@")) axis = "attribute";
      else if (is("name") && t[i + 1] && t[i + 1].k === "::") { axis = t[i].v; if (!AXES.has(axis)) throw wrong("unknown axis " + axis); i += 2; }
      if (eat("*")) return { axis, test: { name: "*" }, where: where() };
      if (!is("name")) throw wrong(source);
      const name = t[i++].v;
      if (eat("(")) {
        if (!/^(node|text|comment|processing-instruction)$/.test(name)) throw wrong("unknown node test " + name);
        if (is("str")) i++;
        need(")");
        return { axis, test: { type: name }, where: where() };
      }
      return { axis, test: { name }, where: where() };
    }
    const startsStep = () => i < t.length && (["name", "*", "@", ".", ".."].includes(t[i].k));
    function path() {
      if (eat("//")) return steps({ op: "path", root: true, steps: [{ axis: "descendant-or-self", test: { type: "node" }, where: [] }] });
      if (eat("/")) return startsStep() ? steps({ op: "path", root: true, steps: [] }) : { op: "path", root: true, steps: [] };
      const call = is("name") && t[i + 1] && t[i + 1].k === "(" && !/^(node|text|comment|processing-instruction)$/.test(t[i].v);
      if (!is("num") && !is("str") && !is("(") && !is("$") && !call) return steps({ op: "path", steps: [] });
      let e;
      if (is("num") || is("str")) e = { op: "value", v: t[i++].v };
      else if (eat("(")) { e = expr(); need(")"); }
      else if (eat("$")) throw wrong("there are no variables");
      else {
        const f = t[i].v, args = [];
        i += 2;
        if (!(f in FUNCTIONS)) throw wrong("unknown function " + f);
        if (!eat(")")) { do args.push(expr()); while (eat(",")); need(")"); }
        e = { op: "call", f, args };
      }
      const w = where();
      if (w.length) e = { op: "filter", e, where: w };
      if (eat("//")) return steps({ op: "path", from: e, steps: [{ axis: "descendant-or-self", test: { type: "node" }, where: [] }] });
      if (eat("/")) return steps({ op: "path", from: e, steps: [] });
      return e;
    }
    const union = binary(path, ["|"]);
    const unary = () => (eat("-") ? { op: "neg", a: unary() } : union());
    const product = binary(unary, ["*op", "div", "mod"]), sum = binary(product, ["+", "-"]), compare = binary(sum, ["<", "<=", ">", ">="]);
    const equal = binary(compare, ["=", "!="]), and = binary(equal, ["and"]), or = binary(and, ["or"]);
    function expr() { return or(); }
    const e = expr();
    if (i < t.length) throw wrong(source);
    return e;
  }

  const textOf = (n) => (n.nodeType === 2 ? n.value : n.nodeType === 3 || n.nodeType === 8 ? n.data : n.nodeType === 9 ? (n.documentElement ? n.documentElement.textContent : "") : n.textContent);
  const string = (v) => (Array.isArray(v) ? (v.length ? textOf(sort(v)[0]) : "") : typeof v === "number" ? (Object.is(v, -0) ? "0" : String(v)) : String(v));
  const number = (v) => { if (typeof v === "number") return v; if (typeof v === "boolean") return +v; const s = string(v).trim(); return /^-?(\d+(\.\d*)?|\.\d+)$/.test(s) ? Number(s) : NaN; };
  const truth = (v) => (Array.isArray(v) ? v.length > 0 : typeof v === "number" ? v !== 0 && !isNaN(v) : !!v);
  const up = (n) => (n.nodeType === 2 ? n.ownerElement : n.parentNode);
  const before = (a, b) => {
    if (a === b) return 0;
    const x = a.nodeType === 2 ? a.ownerElement : a, y = b.nodeType === 2 ? b.ownerElement : b;
    if (x === y) return a.nodeType !== 2 ? -1 : b.nodeType !== 2 ? 1 : [...x.attributes].findIndex((q) => q.name === a.name) - [...x.attributes].findIndex((q) => q.name === b.name);
    return x.compareDocumentPosition(y) & 4 ? -1 : 1;
  };
  const sort = (l) => (l.length > 1 ? [...l].sort(before) : l);
  const kids = (n) => (n.nodeType === 2 ? [] : [...(n.childNodes || [])]);
  const below = (n, out) => { for (const c of kids(n)) { out.push(c); below(c, out); } return out; };
  const beside = (n, k) => { const l = []; if (n.nodeType !== 2) for (let x = n[k]; x; x = x[k]) l.push(x); return l; };
  const above = (n) => { const l = []; for (let x = up(n); x; x = up(x)) l.push(x); return l; };
  const AXIS = {
    self: (n) => [n], child: kids, parent: (n) => { const p = up(n); return p ? [p] : []; }, attribute: (n) => (n.nodeType === 1 ? [...n.attributes] : []), namespace: () => [],
    descendant: (n) => below(n, []), "descendant-or-self": (n) => below(n, [n]), ancestor: above, "ancestor-or-self": (n) => [n, ...above(n)],
    "following-sibling": (n) => beside(n, "nextSibling"), "preceding-sibling": (n) => beside(n, "previousSibling"),
    following: (n) => [n, ...above(n)].flatMap((x) => beside(x, "nextSibling")).flatMap((x) => below(x, [x])).sort(before),
    preceding: (n) => [n, ...above(n)].flatMap((x) => beside(x, "previousSibling")).flatMap((x) => below(x, [x])).sort((a, b) => before(b, a)),
  };
  const nameOf = (n) => (n.nodeType === 2 ? n.name : n.nodeType === 1 ? (n.namespaceURI === "http://www.w3.org/1999/xhtml" ? n.localName : n.nodeName) : "");
  const fits = (n, test, axis) => {
    if (test.type) return test.type === "node" || (test.type === "text" && n.nodeType === 3) || (test.type === "comment" && n.nodeType === 8);
    if (n.nodeType !== (axis === "attribute" ? 2 : 1)) return false;
    if (test.name === "*") return true;
    const name = nameOf(n), want = test.name;
    return name === want || name.toLowerCase() === want.toLowerCase() || (want.includes(":") && name.toLowerCase() === want.replace(/^.*:/, "").toLowerCase());
  };
  const keepIf = (list, where) => {
    for (const w of where) list = list.filter((n, i) => { const v = run(w, { node: n, at: i + 1, size: list.length }); return typeof v === "number" ? v === i + 1 : truth(v); });
    return list;
  };
  const FUNCTIONS = {
    last: (c) => c.size, position: (c) => c.at, count: (c, l) => l.length,
    id: (c, v) => (Array.isArray(v) ? v.map(textOf) : [string(v)]).flatMap((s) => s.split(/\s+/)).map((i) => (c.node.ownerDocument || c.node).getElementById(i)).filter(Boolean),
    "local-name": (c, l = [c.node]) => (l.length ? nameOf(sort(l)[0]).replace(/^.*:/, "") : ""), name: (c, l = [c.node]) => (l.length ? nameOf(sort(l)[0]) : ""),
    "namespace-uri": (c, l = [c.node]) => (l.length && l[0].namespaceURI) || "",
    string: (c, v = [c.node]) => string(v), concat: (c, ...a) => a.map(string).join(""), "starts-with": (c, a, b) => string(a).startsWith(string(b)), contains: (c, a, b) => string(a).includes(string(b)),
    "substring-before": (c, a, b) => { a = string(a); const i = a.indexOf(string(b)); return i < 0 ? "" : a.slice(0, i); },
    "substring-after": (c, a, b) => { a = string(a); b = string(b); const i = a.indexOf(b); return i < 0 ? "" : a.slice(i + b.length); },
    substring: (c, s, from, n) => { const a = Math.round(number(from)), z = n === undefined ? Infinity : a + Math.round(number(n)); return [...string(s)].filter((x, i) => i + 1 >= a && i + 1 < z).join(""); },
    "string-length": (c, v = [c.node]) => [...string(v)].length, "normalize-space": (c, v = [c.node]) => string(v).trim().replace(/[ \t\r\n]+/g, " "),
    translate: (c, s, a, b) => { a = [...string(a)]; b = [...string(b)]; return [...string(s)].map((x) => { const i = a.indexOf(x); return i < 0 ? x : b[i] ?? ""; }).join(""); },
    boolean: (c, v) => truth(v), not: (c, v) => !truth(v), true: () => true, false: () => false,
    lang: (c, v) => { for (let n = c.node; n; n = up(n)) { const l = n.getAttribute && n.getAttribute("xml:lang"); if (l) return l.toLowerCase() === string(v).toLowerCase() || l.toLowerCase().startsWith(string(v).toLowerCase() + "-"); } return false; },
    number: (c, v = [c.node]) => number(v), sum: (c, l) => l.reduce((s, n) => s + number(textOf(n)), 0), floor: (c, v) => Math.floor(number(v)), ceiling: (c, v) => Math.ceil(number(v)), round: (c, v) => Math.round(number(v)),
  };
  Object.setPrototypeOf(FUNCTIONS, null);
  const COMPARE = { "=": (a, b) => a === b, "!=": (a, b) => a !== b, "<": (a, b) => a < b, "<=": (a, b) => a <= b, ">": (a, b) => a > b, ">=": (a, b) => a >= b };
  const compare = (op, a, b) => {
    const f = COMPARE[op], eq = op === "=" || op === "!=";
    if (Array.isArray(a) && Array.isArray(b)) return a.some((x) => b.some((y) => (eq ? f(textOf(x), textOf(y)) : f(number(textOf(x)), number(textOf(y))))));
    if (Array.isArray(a) || Array.isArray(b)) {
      const list = Array.isArray(a) ? a : b, v = list === a ? b : a, put = (x, y) => (list === a ? f(x, y) : f(y, x));
      if (typeof v === "boolean") return eq ? f(truth(list), v) : put(+truth(list), +v);
      return list.some((n) => (typeof v === "number" || !eq ? put(number(textOf(n)), number(v)) : put(textOf(n), v)));
    }
    if (!eq) return f(number(a), number(b));
    return typeof a === "boolean" || typeof b === "boolean" ? f(truth(a), truth(b)) : typeof a === "number" || typeof b === "number" ? f(number(a), number(b)) : f(a, b);
  };
  function run(e, c) {
    switch (e.op) {
      case "value": return e.v;
      case "or": return truth(run(e.a, c)) || truth(run(e.b, c));
      case "and": return truth(run(e.a, c)) && truth(run(e.b, c));
      case "+": return number(run(e.a, c)) + number(run(e.b, c));
      case "-": return number(run(e.a, c)) - number(run(e.b, c));
      case "*op": return number(run(e.a, c)) * number(run(e.b, c));
      case "div": return number(run(e.a, c)) / number(run(e.b, c));
      case "mod": return number(run(e.a, c)) % number(run(e.b, c));
      case "neg": return -number(run(e.a, c));
      case "|": return [...new Set([...run(e.a, c), ...run(e.b, c)])];
      case "call": return FUNCTIONS[e.f](c, ...e.args.map((a) => run(a, c)));
      case "filter": return keepIf(sort(run(e.e, c)), e.where);
      case "path": {
        let nodes = e.root ? [c.node.nodeType === 9 ? c.node : c.node.ownerDocument || c.node] : e.from ? run(e.from, c) : [c.node];
        if (!Array.isArray(nodes)) throw wrong("a step from something other than nodes");
        for (const s of e.steps) {
          const next = new Set();
          for (const n of nodes) for (const x of keepIf(AXIS[s.axis](n).filter((x) => fits(x, s.test, s.axis)), s.where)) next.add(x);
          nodes = [...next];
        }
        return nodes;
      }
      default: return compare(e.op, run(e.a, c), run(e.b, c));
    }
  }

  const KINDS = { ANY_TYPE: 0, NUMBER_TYPE: 1, STRING_TYPE: 2, BOOLEAN_TYPE: 3, UNORDERED_NODE_ITERATOR_TYPE: 4, ORDERED_NODE_ITERATOR_TYPE: 5, UNORDERED_NODE_SNAPSHOT_TYPE: 6, ORDERED_NODE_SNAPSHOT_TYPE: 7, ANY_UNORDERED_NODE_TYPE: 8, FIRST_ORDERED_NODE_TYPE: 9 };
  const asked = (ok, v) => { if (!ok) throw new TypeError("The result is of another type"); return v(); };
  class XPathResult {
    #v; #i = 0;
    constructor(v, type) {
      if (!type) type = Array.isArray(v) ? 4 : typeof v === "number" ? 1 : typeof v === "string" ? 2 : 3;
      if (type > 3 && !Array.isArray(v)) throw new TypeError("The result is not a list of nodes");
      this.#v = type === 1 ? number(v) : type === 2 ? string(v) : type === 3 ? truth(v) : sort(v);
      Object.defineProperty(this, "resultType", { value: type, enumerable: true });
    }
    get numberValue() { return asked(this.resultType === 1, () => this.#v); }
    get stringValue() { return asked(this.resultType === 2, () => this.#v); }
    get booleanValue() { return asked(this.resultType === 3, () => this.#v); }
    get singleNodeValue() { return asked(this.resultType > 7, () => this.#v[0] || null); }
    get snapshotLength() { return asked(this.resultType === 6 || this.resultType === 7, () => this.#v.length); }
    get invalidIteratorState() { return false; }
    snapshotItem(i) { return asked(this.resultType === 6 || this.resultType === 7, () => this.#v[i] || null); }
    iterateNext() { return asked(this.resultType === 4 || this.resultType === 5, () => this.#v[this.#i++] || null); }
  }
  for (const [k, v] of Object.entries(KINDS)) { XPathResult[k] = v; XPathResult.prototype[k] = v; }
  class XPathExpression {
    #e;
    constructor(source) { this.#e = parse(String(source)); }
    evaluate(node, type) {
      if (!(node && node.nodeType)) throw new TypeError("The context is not a node");
      return new XPathResult(run(this.#e, { node, at: 1, size: 1 }), Number(type) || 0);
    }
  }
  class XPathEvaluator {
    createExpression(source) { return new XPathExpression(source); }
    createNSResolver(n) { return n; }
    evaluate(source, node, resolver, type) { return new XPathExpression(source).evaluate(node, type); }
  }
  return { XPathResult, XPathExpression, XPathEvaluator };
};
