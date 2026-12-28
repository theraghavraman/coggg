// What scripts see of the numbers in a drawing: lengths, points, transforms
// and lists of them, always as the attribute has them (SVG 2, chapters 4 to
// 9). prelude.js calls this once its own classes are there.
globalThis.__c_svg = (nat, page) => {
  "use strict";
  const { SVGElement, classes: C, DOMException, DOMMatrix, DOMMatrixReadOnly, DOMPoint, DOMPointReadOnly, DOMRect, Element, rectOf, css } = page;
  const { getAttribute, setAttribute, hasAttribute } = Element.prototype;
  const { apply } = Reflect;
  const read = (el, name) => apply(getAttribute, el, [name]), write = (el, name, v) => apply(setAttribute, el, [name, v]);
  const OLD_HREF = "xlink:href";
  // What only this file sees of an object.
  const S = Symbol("svg");
  let making = false;
  const make = (cls, state) => {
    making = true;
    try { const o = new cls(); Object.defineProperty(o, S, { value: state }); return o; } finally { making = false; }
  };
  const illegal = () => { if (!making) throw new TypeError("Illegal constructor"); };
  const fixed = () => new DOMException("This value can't be changed", "NoModificationAllowedError");
  const wrong = (what) => new DOMException(what, "SyntaxError");
  const finite = (v) => { v = Number(v); if (!Number.isFinite(v)) throw new TypeError("The value is not a finite number"); return v; };
  const float = (v) => Math.fround(finite(v));
  // A number as short as it can be with the precision that it has.
  const text = (v) => String(+Number(v).toPrecision(6));
  const NUMBER = /[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?/gi;
  const ONE_NUMBER = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%?)\s*$/i;
  const constants = (cls, all) => { for (const o of [cls, cls.prototype]) for (const [k, value] of Object.entries(all)) Object.defineProperty(o, k, { value, enumerable: true }); };
  const kind = (cls, name) => Object.defineProperty(cls.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // A value has a state: `v` what it is, `in` the list or the attribute that
  // it is a part of, `still` when it can't be changed.
  const changing = (o) => { if (o[S].still) throw fixed(); };
  const changed = (o) => { const s = o[S]; if (s.in) s.in.wrote(); };

  // ------------------------------------------------------------- numbers
  class SVGNumber {
    constructor() { illegal(); }
    get value() { return this[S].v; }
    set value(v) { v = float(v); changing(this); this[S].v = v; changed(this); }
  }

  // ------------------------------------------------------------- lengths
  const UNITS = ["", "", "%", "em", "ex", "px", "cm", "mm", "in", "pt", "pc"];
  const PIXELS = [0, 1, 0, 0, 0, 1, 96 / 2.54, 96 / 25.4, 96, 96 / 72, 16];
  const LENGTH = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|em|ex|px|cm|mm|in|pt|pc)?\s*$/i;
  // The drawing around `el`, and the one around everything.
  const viewport = (el) => { let p = el.parentNode; while (p instanceof SVGElement) { if (p.localName === "svg") return p; p = p.parentNode; } return null; };
  const numbers = (t) => (t === null || t === undefined ? [] : (String(t).match(NUMBER) || []).map(Number));
  const boxOf = (svg) => { const v = numbers(read(svg, "viewBox")); return v.length === 4 && v[2] >= 0 && v[3] >= 0 ? v : null; };
  // How large the place is that a percentage of something in `el` is of.
  const roomOf = (el) => {
    const svg = el && viewport(el);
    if (!svg) { const r = el && el.parentElement ? rectOf(el.parentElement) : null; return r ? [r.width, r.height] : [0, 0]; }
    const box = boxOf(svg);
    return box ? [box[2], box[3]] : sizeOf(svg);
  };
  // The size of an <svg> in its own units outside of its view box.
  const sizeOf = (svg) => {
    if (!viewport(svg)) { const r = rectOf(svg); return [r.width, r.height]; }
    return [svg.width.baseVal.value, svg.height.baseVal.value];
  };
  const unitSize = (o, unit) => {
    if (PIXELS[unit]) return PIXELS[unit];
    const { el, way } = o[S];
    if (unit === 2) { const [w, h] = roomOf(el); return (way === "x" ? w : way === "y" ? h : Math.sqrt((w * w + h * h) / 2)) / 100; }
    const size = (el && parseFloat(css(el, "font-size"))) || 16;
    return unit === 3 ? size : size / 2;
  };
  const readLength = (t) => { const m = LENGTH.exec(t); return m && { n: Math.fround(Number(m[1])), unit: m[2] ? UNITS.indexOf(m[2].toLowerCase(), 2) : 1 }; };
  class SVGLength {
    constructor() { illegal(); }
    get unitType() { return now(this).unit; }
    get value() { const v = now(this); return Math.fround(v.n * unitSize(this, v.unit)); }
    set value(v) { v = float(v); changing(this); const { unit } = now(this), size = unitSize(this, unit); this[S].v = size ? { n: Math.fround(v / size), unit } : { n: v, unit: 1 }; changed(this); }
    get valueInSpecifiedUnits() { return now(this).n; }
    set valueInSpecifiedUnits(v) { v = float(v); changing(this); this[S].v = { n: v, unit: now(this).unit }; changed(this); }
    get valueAsString() { const v = now(this); return text(v.n) + UNITS[v.unit]; }
    set valueAsString(t) { const v = readLength(String(t)); if (!v) throw wrong("Not a length: " + t); changing(this); this[S].v = v; changed(this); }
    newValueSpecifiedUnits(unit, n) { unit = unitOf(unit); n = float(n); changing(this); this[S].v = { n, unit }; changed(this); }
    convertToSpecifiedUnits(unit) {
      unit = unitOf(unit); changing(this);
      const v = now(this), size = unitSize(this, unit);
      this[S].v = { n: size ? Math.fround((v.n * unitSize(this, v.unit)) / size) : 0, unit }; changed(this);
    }
  }
  const unitOf = (u) => { u = Number(u) & 0xffff; if (u < 1 || u > 10) throw new DOMException("There is no such unit", "NotSupportedError"); return u; };
  constants(SVGLength, Object.fromEntries("UNKNOWN NUMBER PERCENTAGE EMS EXS PX CM MM IN PT PC".split(" ").map((k, i) => ["SVG_LENGTHTYPE_" + k, i])));
  // A length that is an attribute's value is read from there each time.
  const now = (o) => { const s = o[S]; return s.from ? readLength(read(s.el, s.from)) || readLength(s.unset) : s.v; };

  const TURNS = ["", "", "deg", "rad", "grad"], DEGREES = [0, 1, 1, 180 / Math.PI, 0.9];
  class SVGAngle {
    constructor() { illegal(); }
    get unitType() { return this[S].v.unit; }
    get value() { const { n, unit } = this[S].v; return Math.fround(n * DEGREES[unit]); }
    set value(v) { v = float(v); changing(this); this[S].v = { n: Math.fround(v / DEGREES[this[S].v.unit]), unit: this[S].v.unit }; changed(this); }
    get valueInSpecifiedUnits() { return this[S].v.n; }
    set valueInSpecifiedUnits(v) { v = float(v); changing(this); this[S].v = { n: v, unit: this[S].v.unit }; changed(this); }
    get valueAsString() { const { n, unit } = this[S].v; return text(n) + TURNS[unit]; }
    set valueAsString(t) { const m = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad)?\s*$/i.exec(t); if (!m) throw wrong("Not an angle: " + t); changing(this); this[S].v = { n: float(m[1]), unit: m[2] ? TURNS.indexOf(m[2].toLowerCase()) : 1 }; changed(this); }
    newValueSpecifiedUnits(unit, n) { unit = turnOf(unit); n = float(n); changing(this); this[S].v = { n, unit }; changed(this); }
    convertToSpecifiedUnits(unit) { unit = turnOf(unit); changing(this); this[S].v = { n: Math.fround(this.value / DEGREES[unit]), unit }; changed(this); }
  }
  const turnOf = (u) => { u = Number(u) & 0xffff; if (u < 1 || u > 4) throw new DOMException("There is no such unit", "NotSupportedError"); return u; };
  constants(SVGAngle, Object.fromEntries("UNKNOWN UNSPECIFIED DEG RAD GRAD".split(" ").map((k, i) => ["SVG_ANGLETYPE_" + k, i])));

  // -------------------------------------------- points, boxes, matrices
  // A point, box or matrix whose numbers say when they change.
  const telling = (proto, names, values, tell) => {
    const o = Object.create(proto);
    names.forEach((k, i) => Object.defineProperty(o, k, { get: () => values[i], set(v) { v = Number(v); tell(false); values[i] = v; tell(true); }, enumerable: true, configurable: true }));
    return o;
  };
  const tellsFor = (o) => (after) => (after ? changed : changing)(o());
  const pointOf = (x, y, state = {}) => { const o = telling(DOMPoint.prototype, ["x", "y", "z", "w"], [x, y, 0, 1], tellsFor(() => o)); Object.defineProperty(o, S, { value: state }); return o; };
  const CELLS = [..."abcdef"].map((k, i) => [k, [0, 1, 4, 5, 12, 13][i]]).concat([1, 2, 3, 4].flatMap((r) => [1, 2, 3, 4].map((c, i) => ["m" + r + c, (r - 1) * 4 + i])));
  const matrixOf = (o) => {
    let cells = whole(o[S].v.m);
    const m = Object.create(DOMMatrix.prototype), set = (l) => { changing(o); cells = l; o[S].v = { type: 1, angle: 0, m: flat(l) }; changed(o); };
    Object.defineProperty(m, "_m", { get: () => cells, set });
    for (const [k, i] of CELLS) Object.defineProperty(m, k, { get: () => cells[i], set(v) { const l = [...cells]; l[i] = Number(v); set(l); }, configurable: true });
    return { m, renew: () => { cells = whole(o[S].v.m); } };
  };
  const whole = (m) => [m[0], m[1], 0, 0, m[2], m[3], 0, 0, 0, 0, 1, 0, m[4], m[5], 0, 1], flat = (l) => [l[0], l[1], l[4], l[5], l[12], l[13]];
  if (!DOMPointReadOnly.prototype.matrixTransform) Object.defineProperty(DOMPointReadOnly.prototype, "matrixTransform", { value: function matrixTransform(m = {}) { return DOMMatrixReadOnly.fromMatrix(m).transformPoint(this); }, writable: true, configurable: true });

  // ---------------------------------------------------------- transforms
  const TYPES = ["", "matrix", "translate", "scale", "rotate", "skewX", "skewY"];
  const RAD = Math.PI / 180;
  // First what `n` does, then `m`.
  const times = (m, n) => [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
  const moved = (type, a) => {
    switch (type) {
      case 1: return { type, angle: 0, m: a };
      case 2: return { type, angle: 0, m: [1, 0, 0, 1, a[0], a[1] ?? 0] };
      case 3: return { type, angle: 0, m: [a[0], 0, 0, a[1] ?? a[0], 0, 0] };
      case 4: {
        const [angle, x = 0, y = 0] = a, s = Math.sin(angle * RAD), c = Math.cos(angle * RAD);
        return { type, angle, at: [x, y], m: [c, s, -s, c, x - c * x + s * y, y - s * x - c * y] };
      }
      case 5: return { type, angle: a[0], m: [1, 0, Math.tan(a[0] * RAD), 1, 0, 0] };
      default: return { type, angle: a[0], m: [1, Math.tan(a[0] * RAD), 0, 1, 0, 0] };
    }
  };
  const writeMove = ({ type, angle, at, m }) => TYPES[type] + "(" + (type === 1 ? m : type === 2 ? m.slice(4) : type === 3 ? [m[0], m[3]] : type === 4 && (at[0] || at[1]) ? [angle, ...at] : [angle]).map(text).join(" ") + ")";
  // `transform`'s value, or nothing where it isn't one.
  const COUNTS = [[], [6], [1, 2], [1, 2], [1, 3], [1], [1]];
  const readMoves = (t) => {
    const out = [], ONE = /[\s,]*(matrix|translate|scale|rotate|skewX|skewY)\s*\(([^()]*)\)/gy;
    let at = 0;
    for (let m; (m = ONE.exec(t)); at = ONE.lastIndex) {
      const type = TYPES.indexOf(m[1]), a = numbers(m[2]);
      if (!COUNTS[type].includes(a.length) || !/^[\s,]*$/.test(m[2].replace(NUMBER, " "))) return [];
      out.push(moved(type, a));
    }
    return /^\s*$/.test(t.slice(at)) ? out : [];
  };
  class SVGTransform {
    constructor() { illegal(); }
    get type() { return this[S].v.type; }
    get angle() { return this[S].v.angle; }
    get matrix() { const s = this[S]; return (s.matrix || (s.matrix = matrixOf(this))).m; }
    setMatrix(m = {}) { const n = DOMMatrixReadOnly.fromMatrix(m); if (!n.is2D) throw new TypeError("The matrix is not a flat one"); become(this, 1, flat(n._m)); }
    setTranslate(x, y) { become(this, 2, [float(x), float(y)]); }
    setScale(x, y) { become(this, 3, [float(x), float(y)]); }
    setRotate(angle, x, y) { become(this, 4, [float(angle), float(x), float(y)]); }
    setSkewX(angle) { become(this, 5, [float(angle)]); }
    setSkewY(angle) { become(this, 6, [float(angle)]); }
  }
  const become = (o, type, a) => { changing(o); const s = o[S]; s.v = moved(type, a); if (s.matrix) s.matrix.renew(); changed(o); };
  constants(SVGTransform, Object.fromEntries("UNKNOWN MATRIX TRANSLATE SCALE ROTATE SKEWX SKEWY".split(" ").map((k, i) => ["SVG_TRANSFORM_" + k, i])));
  const newMove = (v = moved(1, [1, 0, 0, 1, 0, 0]), more) => make(SVGTransform, { v, ...more });

  // --------------------------------------------------------------- lists
  // The things in an attribute, one object each for as long as the attribute
  // stays as it was when they were read.
  class List {
    constructor() { illegal(); }
    get length() { return items(this).length; }
    get numberOfItems() { return items(this).length; }
    clear() { settle(this); drop(this); this[S].wrote(); }
    initialize(item) { const s = settle(this); item = s.kind.take(this, item); drop(this); s.items = [item]; s.wrote(); return item; }
    getItem(i) { const l = items(this); return l[within(l, i)]; }
    insertItemBefore(item, i) { const s = settle(this); item = s.kind.take(this, item); s.items.splice(Math.min(i >>> 0, s.items.length), 0, item); s.wrote(); return item; }
    replaceItem(item, i) { const s = settle(this), n = within(s.items, i); item = s.kind.take(this, item); s.items[n][S].in = null; s.items[n] = item; s.wrote(); return item; }
    removeItem(i) { const s = settle(this), [item] = s.items.splice(within(s.items, i), 1); item[S].in = null; s.wrote(); return item; }
    appendItem(item) { const s = settle(this); item = s.kind.take(this, item); s.items.push(item); s.wrote(); return item; }
  }
  Object.defineProperty(List.prototype, Symbol.iterator, { value: Array.prototype[Symbol.iterator], writable: true, configurable: true });
  const within = (l, i) => { i >>>= 0; if (i >= l.length) throw new DOMException("The list has no item " + i, "IndexSizeError"); return i; };
  const drop = (o) => { for (const i of o[S].items) i[S].in = null; o[S].items = []; };
  const items = (o) => {
    const s = o[S], t = read(s.el, s.attr) || "";
    if (t !== s.text) { drop(o); s.text = t; s.items = s.kind.read(t, s.el, s.way).map((v) => s.kind.make(v, { in: s, still: s.still, el: s.el, way: s.way })); }
    return s.items;
  };
  const settle = (o) => { if (o[S].still) throw fixed(); items(o); return o[S]; };
  const INDEX = /^(0|[1-9]\d*)$/;
  const ways = {
    get: (t, k, r) => (typeof k === "string" && INDEX.test(k) ? items(t)[k] : Reflect.get(t, k, r)),
    set(t, k, v, r) { if (typeof k !== "string" || !INDEX.test(k)) return Reflect.set(t, k, v, r); t.replaceItem(v, k); return true; },
    has: (t, k) => (typeof k === "string" && INDEX.test(k) ? k < items(t).length : k in t),
    ownKeys: (t) => [...items(t).keys()].map(String).concat(Reflect.ownKeys(t)),
    getOwnPropertyDescriptor: (t, k) => (typeof k === "string" && INDEX.test(k) ? (k < items(t).length ? { value: items(t)[k], writable: true, enumerable: true, configurable: true } : undefined) : Reflect.getOwnPropertyDescriptor(t, k)),
  };
  const listKinds = {};
  const listKind = (name, { of, read: readAll, make: makeOne, copy, write: writeOne, between }) => {
    const cls = { [name]: class extends List {} }[name];
    kind(cls, name);
    const k = { cls, read: readAll, make: makeOne,
      // An item that is part of something else already is copied.
      take(list, item) {
        if (!of(item)) throw new TypeError("This is not something for a " + name);
        const s = list[S];
        if (item[S].in || item[S].from || item[S].still) item = makeOne(copy(item), { el: s.el, way: s.way });
        item[S].in = s; item[S].el = s.el; item[S].way = s.way;
        return item;
      },
      of(el, attr, still, way) {
        const s = { el, attr, still, way, kind: k, items: [], text: "" };
        s.wrote = () => { s.text = s.items.map(writeOne).join(between); write(el, attr, s.text); };
        return new Proxy(make(cls, s), ways);
      } };
    listKinds[name] = k;
    return k;
  };
  const Moves = listKind("SVGTransformList", { of: (o) => o instanceof SVGTransform, read: readMoves, make: (v, s) => newMove(v, s), copy: (o) => ({ ...o[S].v }), write: (o) => writeMove(o[S].v), between: " " });
  Object.defineProperties(Moves.cls.prototype, {
    createSVGTransformFromMatrix: { value: fromMatrix, writable: true, configurable: true },
    // All of them as one.
    consolidate: { value() { const s = settle(this); return s.items.length ? this.initialize(newMove(moved(1, s.items.map((i) => i[S].v.m).reduce(times)))) : null; }, writable: true, configurable: true },
  });
  function fromMatrix(m = {}) { const t = newMove(); t.setMatrix(m); return t; }
  const readNumbers = (t) => (/^[\s,]*$/.test(t.replace(NUMBER, " ")) ? numbers(t) : []);
  const Numbers = listKind("SVGNumberList", { of: (o) => o instanceof SVGNumber, read: readNumbers, make: (v, s) => make(SVGNumber, { ...s, v }), copy: (o) => o[S].v, write: (o) => text(o[S].v), between: " " });
  const Lengths = listKind("SVGLengthList", { of: (o) => o instanceof SVGLength, read: (t) => { const l = t.split(/[\s,]+/).filter(Boolean).map(readLength); return l.every(Boolean) ? l : []; }, make: (v, s) => make(SVGLength, { ...s, v }), copy: (o) => ({ ...now(o) }), write: (o) => o.valueAsString, between: " " });
  const Points = listKind("SVGPointList", { of: (o) => o instanceof DOMPointReadOnly,
    read: (t) => { const n = readNumbers(t), l = []; for (let i = 0; i + 1 < n.length; i += 2) l.push([n[i], n[i + 1]]); return l; },
    make: ([x, y], s) => pointOf(x, y, s), copy: (o) => [o.x, o.y], write: (o) => text(o.x) + "," + text(o.y), between: " " });
  // Points that a script made itself can be put into a list as well.
  { const take = Points.take; Points.take = (list, item) => take(list, item instanceof DOMPointReadOnly && !item[S] ? pointOf(item.x, item.y) : item); }

  // ------------------------------------------------ values of attributes
  // `baseVal` and `animVal` of one attribute: the same objects each time.
  const pair = (name, base, anim) => {
    const cls = { [name]: class { constructor() { illegal(); } } }[name];
    kind(cls, name);
    Object.defineProperty(cls.prototype, "baseVal", { get() { return base.get(this[S]); }, ...(base.set && { set(v) { base.set(this[S], v); } }), enumerable: true, configurable: true });
    Object.defineProperty(cls.prototype, "animVal", { get() { return (anim || base).get(this[S], true); }, enumerable: true, configurable: true });
    return cls;
  };
  const once = (f) => ({ get: (s, still = false) => { const k = still ? "anim" : "base"; return s[k] || (s[k] = f(s, still)); } });
  const listed = (k) => once((s, still) => k.of(s.el, s.attr, still, s.way));
  const plain = (get, set) => ({ get, set: (s, v) => write(s.el, s.attr, set(v, s)) });
  const lengthOf = (s, still) => { const { el, attr, way, unset } = s, o = make(SVGLength, { el, from: attr, way, unset, still, in: { wrote() { const v = o[S].v; write(el, attr, text(v.n) + UNITS[v.unit]); } } }); return o; };
  const boxNow = (s) => { const v = numbers(read(s.el, s.attr)); return v.length === 4 ? v : [0, 0, 0, 0]; };
  const rectFor = (s, still) => {
    const o = Object.create(DOMRect.prototype);
    ["x", "y", "width", "height"].forEach((k, i) => Object.defineProperty(o, k, { get: () => boxNow(s)[i], set(v) { v = Number(v); if (still) throw fixed(); const b = boxNow(s); b[i] = v; write(s.el, s.attr, b.map(text).join(" ")); }, enumerable: true, configurable: true }));
    return o;
  };
  const ALIGN = ["", "none", ...["Min", "Mid", "Max"].flatMap((y) => ["Min", "Mid", "Max"].map((x) => "x" + x + "Y" + y))];
  class SVGPreserveAspectRatio {
    constructor() { illegal(); }
    get align() { return fitOf(this[S].el)[0]; }
    set align(v) { v = Number(v) & 0xffff; if (v < 1 || v > 11) throw new TypeError("There is no such place"); refit(this, v, this.meetOrSlice); }
    get meetOrSlice() { return fitOf(this[S].el)[1]; }
    set meetOrSlice(v) { v = Number(v) & 0xffff; if (v < 1 || v > 2) throw new TypeError("There is no such way"); refit(this, this.align, v); }
  }
  const fitOf = (el) => { const m = /^\s*(none|x(?:Min|Mid|Max)Y(?:Min|Mid|Max))(?:\s+(meet|slice))?\s*$/.exec(read(el, "preserveAspectRatio") || ""); return m ? [ALIGN.indexOf(m[1]), m[2] === "slice" ? 2 : 1] : [6, 1]; };
  const refit = (o, align, how) => { changing(o); write(o[S].el, "preserveAspectRatio", ALIGN[align] + (how === 2 ? " slice" : " meet")); };
  constants(SVGPreserveAspectRatio, { SVG_PRESERVEASPECTRATIO_UNKNOWN: 0, ...Object.fromEntries(ALIGN.slice(1).map((k, i) => ["SVG_PRESERVEASPECTRATIO_" + k.toUpperCase(), i + 1])), SVG_MEETORSLICE_UNKNOWN: 0, SVG_MEETORSLICE_MEET: 1, SVG_MEETORSLICE_SLICE: 2 });

  const oneNumber = (t) => { const m = ONE_NUMBER.exec(t ?? ""); return m ? (m[2] ? m[1] / 100 : Number(m[1])) : null; };
  const animated = {
    SVGAnimatedTransformList: pair("SVGAnimatedTransformList", listed(Moves)),
    SVGAnimatedLengthList: pair("SVGAnimatedLengthList", listed(Lengths)),
    SVGAnimatedNumberList: pair("SVGAnimatedNumberList", listed(Numbers)),
    SVGAnimatedLength: pair("SVGAnimatedLength", once(lengthOf)),
    SVGAnimatedRect: pair("SVGAnimatedRect", once(rectFor)),
    SVGAnimatedPreserveAspectRatio: pair("SVGAnimatedPreserveAspectRatio", once((s, still) => make(SVGPreserveAspectRatio, { el: s.el, still }))),
    SVGAnimatedNumber: pair("SVGAnimatedNumber", plain((s) => Math.fround(oneNumber(read(s.el, s.attr)) ?? s.unset), (v) => text(float(v)))),
    SVGAnimatedInteger: pair("SVGAnimatedInteger", plain((s) => Math.trunc(oneNumber(read(s.el, s.attr)) ?? s.unset), (v) => String(Number(v) | 0))),
    SVGAnimatedBoolean: pair("SVGAnimatedBoolean", plain((s) => read(s.el, s.attr) === "true", (v) => String(!!v))),
    SVGAnimatedEnumeration: pair("SVGAnimatedEnumeration", plain((s) => { const i = s.names.indexOf(read(s.el, s.attr)); return i < 0 ? s.unset : i + 1; }, (v, s) => { v = Number(v) & 0xffff; if (v < 1 || v > s.names.length) throw new TypeError("There is no such value"); return s.names[v - 1]; })),
    // `href` is read under its old name too, and written where it stands.
    SVGAnimatedString: pair("SVGAnimatedString", { get: (s) => read(s.el, s.attr) ?? (s.old && read(s.el, s.old)) ?? "", set(s, v) { write(s.el, s.old && !apply(hasAttribute, s.el, [s.attr]) && apply(hasAttribute, s.el, [s.old]) ? s.old : s.attr, String(v)); } }),
  };

  const known = new WeakMap();
  const attribute = (cls, name, type, more = {}) => Object.defineProperty(cls.prototype, name, {
    get() {
      let l = known.get(this);
      if (!l) known.set(this, (l = new Map()));
      if (!l.has(name)) l.set(name, make(animated["SVGAnimated" + type], { el: this, attr: more.attr || name, ...more }));
      return l.get(name);
    }, enumerable: true, configurable: true });
  const E = (n) => C["SVG" + n + "Element"];
  attribute(SVGElement, "className", "String", { attr: "class" });
  attribute(E("Graphics"), "transform", "TransformList");
  attribute(E("ClipPath"), "transform", "TransformList");
  attribute(E("Gradient"), "gradientTransform", "TransformList");
  attribute(E("Pattern"), "patternTransform", "TransformList");
  for (const n of "A Use Image Gradient Pattern TextPath Script".split(" ")) attribute(E(n), "href", "String", { old: OLD_HREF });
  const lengths = (elements, names, unset = "0") => { for (const n of elements.split(" ")) for (const k of names.split(" ")) attribute(E(n), k, "Length", { unset, way: /^(c|r|f)?x\d?$|^width$|^refX$/.test(k) ? "x" : /^(c|r|f)?y\d?$|^height$|^refY$/.test(k) ? "y" : "" }); };
  lengths("Rect Image Use ForeignObject", "x y width height"); lengths("Rect", "rx ry");
  lengths("SVG", "x y"); lengths("SVG", "width height", "100%");
  lengths("Circle", "cx cy r"); lengths("Ellipse", "cx cy rx ry"); lengths("Line", "x1 y1 x2 y2");
  lengths("LinearGradient", "x1 y1 y2", "0%"); lengths("LinearGradient", "x2", "100%"); lengths("RadialGradient", "cx cy r fx fy", "50%"); lengths("RadialGradient", "fr", "0%");
  lengths("Pattern", "x y width height"); lengths("Mask Filter", "x y", "-10%"); lengths("Mask Filter", "width height", "120%");
  lengths("Marker", "refX refY"); lengths("Marker", "markerWidth markerHeight", "3"); lengths("TextPath", "startOffset"); lengths("TextContent", "textLength");
  const UNIT = ["userSpaceOnUse", "objectBoundingBox"];
  const choice = (n, names, all, unset) => { for (const k of names.split(" ")) attribute(E(n), k, "Enumeration", { names: all, unset }); };
  choice("Gradient", "gradientUnits", UNIT, 2); choice("ClipPath", "clipPathUnits", UNIT, 1); choice("Mask", "maskUnits", UNIT, 2); choice("Mask", "maskContentUnits", UNIT, 1);
  choice("Pattern", "patternUnits", UNIT, 2); choice("Pattern", "patternContentUnits", UNIT, 1); choice("Filter", "filterUnits", UNIT, 2); choice("Filter", "primitiveUnits", UNIT, 1);
  choice("Gradient", "spreadMethod", ["pad", "reflect", "repeat"], 1); choice("Marker", "markerUnits", ["userSpaceOnUse", "strokeWidth"], 2); choice("TextContent", "lengthAdjust", ["spacing", "spacingAndGlyphs"], 1);
  constants(page.SVGUnitTypes, { SVG_UNIT_TYPE_UNKNOWN: 0, SVG_UNIT_TYPE_USERSPACEONUSE: 1, SVG_UNIT_TYPE_OBJECTBOUNDINGBOX: 2 });
  constants(E("Gradient"), { SVG_SPREADMETHOD_UNKNOWN: 0, SVG_SPREADMETHOD_PAD: 1, SVG_SPREADMETHOD_REFLECT: 2, SVG_SPREADMETHOD_REPEAT: 3 });
  for (const n of "SVG Symbol Pattern Marker View".split(" ")) attribute(E(n), "viewBox", "Rect");
  for (const n of "SVG Symbol Pattern Marker View Image".split(" ")) attribute(E(n), "preserveAspectRatio", "PreserveAspectRatio");
  attribute(E("Stop"), "offset", "Number", { unset: 0 }); attribute(E("Geometry"), "pathLength", "Number", { unset: 0 });
  for (const [k, way] of [["x", "x"], ["y", "y"], ["dx", "x"], ["dy", "y"]]) attribute(E("TextPositioning"), k, "LengthList", { way });
  attribute(E("TextPositioning"), "rotate", "NumberList");

  // ----------------------------------------------------------- elements
  const put = (cls, from) => { const all = Object.getOwnPropertyDescriptors(from); for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], enumerable: true }); };
  const keptList = (el, k, attr, still) => { let l = known.get(el); if (!l) known.set(el, (l = new Map())); const name = attr + still; if (!l.has(name)) l.set(name, k.of(el, attr, still)); return l.get(name); };
  for (const n of ["Polyline", "Polygon"]) put(E(n), { get points() { return keptList(this, Points, "points", false); }, get animatedPoints() { return keptList(this, Points, "points", true); } });
  put(SVGElement, { get ownerSVGElement() { return viewport(this); }, get viewportElement() { return viewport(this); } });

  // Where an <svg> puts what is in it: its view box in its size.
  const inside = (svg) => {
    const [w, h] = sizeOf(svg), box = boxOf(svg);
    if (!box || !box[2] || !box[3]) return [1, 0, 0, 1, 0, 0];
    let sx = w / box[2], sy = h / box[3];
    const [align, how] = fitOf(svg);
    if (align === 1) return [sx, 0, 0, sy, -box[0] * sx, -box[1] * sy];
    sx = sy = how === 2 ? Math.max(sx, sy) : Math.min(sx, sy);
    return [sx, 0, 0, sy, ((w - box[2] * sx) * ((align - 2) % 3)) / 2 - box[0] * sx, ((h - box[3] * sy) * Math.floor((align - 2) / 3)) / 2 - box[1] * sy];
  };
  const ownMove = (el) => readMoves(read(el, "transform") || "").map((v) => v.m).reduce(times, [1, 0, 0, 1, 0, 0]);
  // From the units of what is in `el` to those of the next drawing around
  // it, or of the window.
  const placed = (el, toScreen) => {
    let m = [1, 0, 0, 1, 0, 0];
    for (let e = el; e instanceof SVGElement; e = e.parentNode) {
      const outer = e.localName === "svg" && !viewport(e);
      if (e.localName === "svg") {
        m = times(inside(e), m);
        if (outer) {
          if (toScreen) { const r = rectOf(e); m = times([1, 0, 0, 1, r.x, r.y], m); }
          break;
        }
        m = times([1, 0, 0, 1, e.x.baseVal.value, e.y.baseVal.value], m);
        if (!toScreen) break;
      }
      else m = times(ownMove(e), m);
      if (!toScreen && e.parentNode === viewport(el)) { m = times(inside(e.parentNode), m); break; }
    }
    return new DOMMatrix(m);
  };
  const shown = (el) => el.isConnected && css(el, "display") !== "none";
  put(E("Graphics"), {
    getCTM() { return shown(this) ? placed(this, false) : null; }, getScreenCTM() { return shown(this) ? placed(this, true) : null; },
    get nearestViewportElement() { return viewport(this); }, get farthestViewportElement() { let s = null; for (let e = viewport(this); e; e = viewport(e)) s = e; return s; },
  });
  const zero = () => moved(1, [1, 0, 0, 1, 0, 0]);
  put(E("SVG"), {
    createSVGNumber() { return make(SVGNumber, { v: 0 }); }, createSVGLength() { return make(SVGLength, { v: { n: 0, unit: 1 }, way: "" }); }, createSVGAngle() { return make(SVGAngle, { v: { n: 0, unit: 1 } }); },
    createSVGPoint() { return new DOMPoint(); }, createSVGMatrix() { return new DOMMatrix(); }, createSVGRect() { return new DOMRect(); },
    createSVGTransform() { return newMove(zero()); }, createSVGTransformFromMatrix: fromMatrix,
    getElementById(id) { id = String(id); return id ? this.querySelector("#" + page.cssIdent(id)) : null; },
    suspendRedraw() { return 0; }, unsuspendRedraw() {}, unsuspendRedrawAll() {}, forceRedraw() {}, deselectAll() { page.selection().removeAllRanges(); },
    get currentScale() { return this[S]?.scale ?? 1; }, set currentScale(v) { v = float(v); if (!this[S]) Object.defineProperty(this, S, { value: {} }); this[S].scale = v; },
    get currentTranslate() { if (!this[S]) Object.defineProperty(this, S, { value: {} }); return this[S].translate || (this[S].translate = new DOMPoint()); },
  });

  const kinds = { SVGNumber, SVGLength, SVGAngle, SVGTransform, SVGPreserveAspectRatio };
  for (const [n, c] of Object.entries(kinds)) kind(c, n);
  return { api: { ...kinds, ...animated, ...Object.fromEntries(Object.entries(listKinds).map(([n, k]) => [n, k.cls])), SVGUnitTypes: page.SVGUnitTypes, SVGMatrix: DOMMatrix, SVGPoint: DOMPoint, SVGRect: DOMRect } };
};
