// Canvases (3.2): `<canvas>`, OffscreenCanvas, paths, gradients, patterns and
// bitmaps. The natives __c_draw (numbers only) and __c_ink do the drawing.
// prelude.js calls this once.
globalThis.__c_canvas = function (nat, page) {
  "use strict";
  const { ID, DOMException, DOMMatrix, ImageData, Blob, bytesOf, EventTarget, addTimer } = page;
  const { draw, ink } = nat;
  // The number a native knows a canvas, path or picture by.
  const N = Symbol("coggg.number"), S = Symbol("coggg.state"), OF = Symbol("coggg.of");
  const gone = new FinalizationRegistry((n) => draw(28, n));
  const own = (o, n) => { Object.defineProperty(o, N, { value: n, writable: true }); gone.register(o, n); return o; };
  const error = (text, name) => { throw new DOMException(text, name); };

  // Colours, remembered by how they were written.
  let colors = new Map();
  function colorOf(v, node) {
    let c = colors.get(v);
    if (c === undefined) {
      c = ink("color", node, v);
      if (colors.size > 2000) colors = new Map();
      if (!/current/i.test(v)) colors.set(v, c);
    }
    return c;
  }

  // ------------------------------------------------------- what fills shapes
  class CanvasGradient {
    #way; #at; #stops = []; #used = new Set();
    constructor(key, way, at) { if (key !== N) throw new TypeError("Illegal constructor"); this.#way = way; this.#at = at; }
    addColorStop(offset, color) {
      offset = +offset;
      if (!(offset >= 0 && offset <= 1)) { if (!isFinite(offset)) throw new TypeError("The offset is not a number"); error("The offset is not between 0 and 1", "IndexSizeError"); }
      const c = colorOf(String(color), -1);
      if (!c) error(`"${color}" is not a colour`, "SyntaxError");
      this.#stops.push(offset, c[0]);
      for (const [n, which] of this.#used) ink("gradient", n, which, this.#way, this.#at, this.#stops);
    }
    static {
      CanvasGradient.use = (g, n, which, from) => {
        const last = from && from.of;
        if (last instanceof CanvasGradient) for (const u of last.#used) if (u[0] === n && u[1] === which) last.#used.delete(u);
        if (!(g instanceof CanvasGradient)) return;
        g.#used.add([n, which]);
        ink("gradient", n, which, g.#way, g.#at, g.#stops);
      };
    }
    get [Symbol.toStringTag]() { return "CanvasGradient"; }
  }
  const useGradient = CanvasGradient.use;
  delete CanvasGradient.use;

  const numbersOf = (m) => { const o = DOMMatrix.fromMatrix(m || {}); return [o.a, o.b, o.c, o.d, o.e, o.f]; };
  class CanvasPattern {
    constructor(key) { if (key !== N) throw new TypeError("Illegal constructor"); }
    setTransform(m) { const v = numbersOf(m); if (v.every(isFinite)) this[S].matrix = v; }
    get [Symbol.toStringTag]() { return "CanvasPattern"; }
  }

  // ------------------------------------------------------------------ paths
  const corner = (r) => {
    let x, y;
    if (r !== null && typeof r === "object") { x = +(r.x ?? 0); y = +(r.y ?? 0); } else x = y = +r;
    if (x < 0 || y < 0) throw new RangeError("A radius is less than nothing");
    return [x, y];
  };
  // What a canvas and a Path2D have in common.
  const steps = {
    moveTo(x, y) { draw(5, this[N], +x, +y); },
    lineTo(x, y) { draw(6, this[N], +x, +y); },
    quadraticCurveTo(a, b, x, y) { draw(7, this[N], +a, +b, +x, +y); },
    bezierCurveTo(a, b, c, d, x, y) { draw(8, this[N], +a, +b, +c, +d, +x, +y); },
    closePath() { draw(9, this[N]); },
    rect(x, y, w, h) { draw(10, this[N], +x, +y, +w, +h); },
    roundRect(x, y, w, h, r = 0) {
      const l = r !== null && typeof r === "object" && Symbol.iterator in r ? [...r] : [r];
      if (!l.length || l.length > 4) throw new RangeError("A rectangle has one to four radii");
      const c = l.map(corner), all = c.length === 1 ? [c[0], c[0], c[0], c[0]] : c.length === 2 ? [c[0], c[1], c[0], c[1]] : c.length === 3 ? [c[0], c[1], c[2], c[1]] : c;
      ink("roundRect", this[N], [+x, +y, +w, +h, ...all.flat()]);
    },
    arc(x, y, r, from, to, back = false) {
      if (+r < 0) error("The radius is less than nothing", "IndexSizeError");
      draw(12, this[N], +x, +y, +r, +r, 0, +from, +to, back ? 1 : 0);
    },
    ellipse(x, y, rx, ry, turn, from, to, back = false) {
      if (+rx < 0 || +ry < 0) error("The radius is less than nothing", "IndexSizeError");
      draw(12, this[N], +x, +y, +rx, +ry, +turn, +from, +to, back ? 1 : 0);
    },
    arcTo(a, b, x, y, r) {
      if (+r < 0) error("The radius is less than nothing", "IndexSizeError");
      draw(13, this[N], +a, +b, +x, +y, +r);
    },
  };
  const share = (C, from) => { for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(from))) Object.defineProperty(C.prototype, k, { ...d, enumerable: true }); };
  class Path2D {
    constructor(p) { own(this, p instanceof Path2D ? ink("path", p[N], "") : p === undefined ? ink("path", 0, "") : ink("path", 0, String(p))); }
    addPath(p, m) {
      if (!(p instanceof Path2D)) throw new TypeError("The parameter is not a Path2D");
      ink("addPath", this[N], p[N], ...numbersOf(m));
    }
    get [Symbol.toStringTag]() { return "Path2D"; }
  }
  share(Path2D, steps);
  const evenOdd = (rule) => (rule === undefined || rule === "nonzero" ? 0 : rule === "evenodd" ? 1 : (() => { throw new TypeError(`"${rule}" is not a fill rule`); })());

  // --------------------------------------------------------------- pictures
  class ImageBitmap {
    constructor(key, made) {
      if (key !== N) throw new TypeError("Illegal constructor");
      own(this, made[0]); this[S] = [made[1], made[2]];
    }
    get width() { return this[S][0]; }
    get height() { return this[S][1]; }
    close() { if (this[S][0]) { draw(28, this[N]); this[S] = [0, 0]; this[N] = 0; } }
    get [Symbol.toStringTag]() { return "ImageBitmap"; }
  }
  // Kind and number of something that can be drawn, and its size; null while
  // it isn't here yet.
  function pictureOf(o) {
    if (o instanceof ImageBitmap) {
      if (!o[N]) error("The bitmap is closed", "InvalidStateError");
      return [2, o[N], o.width, o.height];
    }
    if (o instanceof page.HTMLCanvasElement || o instanceof OffscreenCanvas) {
      const n = surface(o), size = draw(30, n), w = Math.floor(size / 65536), h = size % 65536;
      if (!w || !h) error("The canvas has no size", "InvalidStateError");
      return [1, n, w, h];
    }
    if (o instanceof page.HTMLImageElement) {
      const [state, w, h] = ink("state", o[ID]);
      if (state === 3) error("The picture could not be loaded", "InvalidStateError");
      return state === 2 && w && h ? [0, o[ID], w, h] : null;
    }
const film = page.filmOf(o);
    if (film !== undefined) return film;
    throw new TypeError("This can't be drawn: it is no picture, canvas or bitmap");
  }
  async function createImageBitmap(o, ...a) {
    const opts = (typeof a[a.length - 1] === "object" && a.pop()) || {};
    let made;
    if (o instanceof Blob) {
      made = ink("decode", 0, bytesOf(o));
      if (!made) error("The picture can't be read", "InvalidStateError");
    } else if (o instanceof ImageData) made = ink("pixels", 0, o.width, o.height, o.data);
    else {
      const p = pictureOf(o);
      if (!p) error("The picture isn't loaded", "InvalidStateError");
      made = ink("picture", p[1], p[0]);
    }
    if (!made) error("The picture can't be read", "InvalidStateError");
    let b = new ImageBitmap(N, made);
    const [x, y, w, h] = a.length >= 4 ? a.map((v) => Math.trunc(v)) : [0, 0, b.width, b.height];
    if (!w || !h) throw new RangeError("The part has no size");
    const flip = opts.imageOrientation === "flipY";
    const [rw, rh] = [opts.resizeWidth, opts.resizeHeight];
    if (a.length >= 4 || rw || rh || flip) {
      const [aw, ah] = [Math.abs(w), Math.abs(h)];
      const c = new OffscreenCanvas(rw || (rh ? Math.ceil((aw * rh) / ah) : aw), rh || (rw ? Math.ceil((ah * rw) / aw) : ah)), t = c.getContext("2d");
      if (opts.resizeQuality === "pixelated") t.imageSmoothingEnabled = false;
      if (flip) { t.translate(0, c.height); t.scale(1, -1); }
      t.scale(c.width / aw, c.height / ah);
      t.drawImage(b, -Math.min(x, x + w), -Math.min(y, y + h));
      b.close();
      b = new ImageBitmap(N, ink("picture", surface(c), 1));
    }
    return b;
  }

  // ---------------------------------------------------------------- drawing
  const ALIGNS = ["start", "end", "left", "right", "center"], LINES = ["top", "hanging", "middle", "alphabetic", "ideographic", "bottom"];
  const first = () => ({
    fill: "#000000", fillAs: "#000000", stroke: "#000000", strokeAs: "#000000", alpha: 1, blend: "source-over", smooth: true, quality: "low",
    width: 1, miter: 10, from: 0, cap: "butt", join: "miter", dash: [],
    shadow: "rgba(0, 0, 0, 0)", tint: 0, blur: 0, dx: 0, dy: 0,
    font: "10px sans-serif", align: "start", line: "alphabetic", way: "inherit", letter: "0px", word: "0px", fonts: 0,
  });
  class TextMetrics {
    constructor(key, m) {
      if (key !== N) throw new TypeError("Illegal constructor");
      const names = ["width", "actualBoundingBoxLeft", "actualBoundingBoxRight", "actualBoundingBoxAscent", "actualBoundingBoxDescent", "fontBoundingBoxAscent", "fontBoundingBoxDescent", "hangingBaseline", "alphabeticBaseline", "ideographicBaseline"];
      names.forEach((k, i) => { this[k] = m[i] + 0; });
      this.emHeightAscent = m[5]; this.emHeightDescent = m[6];
    }
  }
  const pixels = (v) => { const m = /^\s*(-?[\d.]+(?:e-?\d+)?)(px|em|rem|pt)?\s*$/i.exec(v); return m && (m[2] || +m[1] === 0) ? +m[1] * ({ em: 10, rem: 16, pt: 4 / 3 }[(m[2] || "px").toLowerCase()] || 1) : NaN; };

  class Drawing {
    get canvas() { return this[OF]; }
    getContextAttributes() { return { alpha: true, colorSpace: "srgb", desynchronized: false, willReadFrequently: false }; }
    isContextLost() { return false; }
    // The state
    save() { draw(0, this[N]); const s = this[S]; this[OF][S].saved.push({ ...s }); }
    restore() {
      const { saved } = this[OF][S];
      if (!saved.length) return;
      draw(1, this[N]);
      const s = this[S], old = saved.pop();
      for (const [which, k] of [[0, "fillAs"], [1, "strokeAs"]]) if (s[k] !== old[k]) {
        useGradient(old[k], this[N], which, { of: s[k] });
      }
      this[S] = old;
    }
    reset() { draw(29, this[N], this[OF].width, this[OF].height); this[OF][S].saved = []; this[S] = first(); }
    scale(x, y) { draw(2, this[N], +x, 0, 0, +y, 0, 0); }
    rotate(a) { a = +a; const s = Math.sin(a), c = Math.cos(a); draw(2, this[N], c, s, -s, c, 0, 0); }
    translate(x, y) { draw(2, this[N], 1, 0, 0, 1, +x, +y); }
    transform(a, b, c, d, e, f) { draw(2, this[N], +a, +b, +c, +d, +e, +f); }
    setTransform(a, b, c, d, e, f) {
      if (arguments.length < 2) { const m = numbersOf(a); draw(3, this[N], ...m); } else draw(3, this[N], +a, +b, +c, +d, +e, +f);
    }
    resetTransform() { draw(3, this[N], 1, 0, 0, 1, 0, 0); }
    getTransform() { return new DOMMatrix(ink("matrix", this[N])); }
    get globalAlpha() { return this[S].alpha; }
    set globalAlpha(v) { v = +v; if (v >= 0 && v <= 1) { this[S].alpha = v; draw(20, this[N], v); } }
    get globalCompositeOperation() { return this[S].blend; }
    set globalCompositeOperation(v) { v = String(v); if (v !== this[S].blend && ink("blend", this[N], v)) this[S].blend = v; }
    get imageSmoothingEnabled() { return this[S].smooth; }
    set imageSmoothingEnabled(v) { this[S].smooth = !!v; draw(22, this[N], v ? 1 : 0); }
    get imageSmoothingQuality() { return this[S].quality; }
    set imageSmoothingQuality(v) { if (["low", "medium", "high"].includes(v)) this[S].quality = v; }
    get fillStyle() { return this[S].fill; }
    set fillStyle(v) { const s = this[S]; if (v !== s.fillAs) style(this, s, v, 0); }
    get strokeStyle() { return this[S].stroke; }
    set strokeStyle(v) { const s = this[S]; if (v !== s.strokeAs) style(this, s, v, 1); }
    createLinearGradient(...a) { return gradient(0, a, 4); }
    createRadialGradient(...a) {
      const g = gradient(1, a, 6);
      if (+a[2] < 0 || +a[5] < 0) error("The radius is less than nothing", "IndexSizeError");
      return g;
    }
    createConicGradient(...a) { return gradient(2, a, 3); }
    createPattern(o, repeat) {
      repeat = repeat === null || repeat === "" || repeat === undefined ? "repeat" : String(repeat);
      if (!["repeat", "repeat-x", "repeat-y", "no-repeat"].includes(repeat)) error(`"${repeat}" is no way to repeat`, "SyntaxError");
      const p = pictureOf(o), made = p && ink("picture", p[1], p[0]);
      if (!made) return null;
      const r = own(new CanvasPattern(N), made[0]);
      r[S] = { across: repeat === "repeat" || repeat === "repeat-x", down: repeat === "repeat" || repeat === "repeat-y", matrix: [1, 0, 0, 1, 0, 0] };
      return r;
    }
    get lineWidth() { return this[S].width; }
    set lineWidth(v) { v = +v; if (v > 0 && isFinite(v)) { this[S].width = v; line(this); } }
    get miterLimit() { return this[S].miter; }
    set miterLimit(v) { v = +v; if (v > 0 && isFinite(v)) { this[S].miter = v; line(this); } }
    get lineDashOffset() { return this[S].from; }
    set lineDashOffset(v) { v = +v; if (isFinite(v)) { this[S].from = v; line(this); } }
    get lineCap() { return this[S].cap; }
    set lineCap(v) { if (v !== this[S].cap && ink("cap", this[N], v)) this[S].cap = v; }
    get lineJoin() { return this[S].join; }
    set lineJoin(v) { if (v !== this[S].join && ink("join", this[N], v)) this[S].join = v; }
    setLineDash(l) {
      l = [...l].map(Number);
      if (!l.every((v) => v >= 0 && isFinite(v))) return;
      this[S].dash = l.length % 2 ? [...l, ...l] : l;
      ink("dash", this[N], l);
    }
    getLineDash() { return [...this[S].dash]; }
    get shadowColor() { return this[S].shadow; }
    set shadowColor(v) { const c = colorOf(String(v), this[OF][ID] ?? -1); if (c) { this[S].tint = c[0]; this[S].shadow = c[1]; shade(this); } }
    get shadowBlur() { return this[S].blur; }
    set shadowBlur(v) { v = +v; if (v >= 0 && isFinite(v)) { this[S].blur = v; shade(this); } }
    get shadowOffsetX() { return this[S].dx; }
    set shadowOffsetX(v) { v = +v; if (isFinite(v)) { this[S].dx = v; shade(this); } }
    get shadowOffsetY() { return this[S].dy; }
    set shadowOffsetY(v) { v = +v; if (isFinite(v)) { this[S].dy = v; shade(this); } }
    // Shapes
    beginPath() { draw(4, this[N]); }
    fillRect(x, y, w, h) { fresh(this, 0); draw(14, this[N], +x, +y, +w, +h); }
    strokeRect(x, y, w, h) { fresh(this, 1); draw(15, this[N], +x, +y, +w, +h); }
    clearRect(x, y, w, h) { draw(16, this[N], +x, +y, +w, +h); }
    fill(p, rule) { if (!(p instanceof Path2D)) { rule = p; p = null; } fresh(this, 0); draw(17, this[N], evenOdd(rule), p ? p[N] : 0); }
    stroke(p) { fresh(this, 1); draw(18, this[N], 0, p instanceof Path2D ? p[N] : 0); }
    clip(p, rule) { if (!(p instanceof Path2D)) { rule = p; p = null; } draw(19, this[N], evenOdd(rule), p ? p[N] : 0); }
    isPointInPath(p, x, y, rule) {
      if (!(p instanceof Path2D)) { rule = y; y = x; x = p; p = null; }
      return !!draw(26, this[N], +x, +y, evenOdd(rule), p ? p[N] : 0);
    }
    isPointInStroke(p, x, y) {
      if (!(p instanceof Path2D)) { y = x; x = p; p = null; }
      return !!draw(27, this[N], +x, +y, 0, p ? p[N] : 0);
    }
    drawFocusIfNeeded() {} scrollPathIntoView() {}
    // Letters
    get font() { return this[S].font; }
    set font(v) { if (v !== this[S].font) font(this, String(v)); }
    get textAlign() { return this[S].align; }
    set textAlign(v) { if (ALIGNS.includes(v)) { this[S].align = v; align(this); } }
    get textBaseline() { return this[S].line; }
    set textBaseline(v) { if (LINES.includes(v)) { this[S].line = v; align(this); } }
    get direction() { return this[S].way; }
    set direction(v) { if (["ltr", "rtl", "inherit"].includes(v)) { this[S].way = v; align(this); } }
    get letterSpacing() { return this[S].letter; }
    set letterSpacing(v) { if (isFinite(pixels(String(v)))) { this[S].letter = String(v); font(this, this[S].font); } }
    get wordSpacing() { return this[S].word; }
    set wordSpacing(v) { if (isFinite(pixels(String(v)))) { this[S].word = String(v); font(this, this[S].font); } }
    get fontKerning() { return "auto"; } set fontKerning(v) {}
    get fontStretch() { return "normal"; } set fontStretch(v) {}
    get fontVariantCaps() { return "normal"; } set fontVariantCaps(v) {}
    get textRendering() { return "auto"; } set textRendering(v) {}
    fillText(t, x, y, most) { fresh(this, 0); write(this, 0, t, x, y, most); }
    strokeText(t, x, y, most) { fresh(this, 1); write(this, 1, t, x, y, most); }
    measureText(t) { sure(this); return new TextMetrics(N, ink("measure", this[N], plain(t))); }
    // Pictures
    drawImage(o, ...a) {
      const p = pictureOf(o);
      if (a.length !== 2 && a.length !== 4 && a.length !== 8) throw new TypeError("drawImage takes 3, 5 or 9 parameters");
      if (!p) return;
      const kind = p[0], n = p[1], w = p[2], h = p[3];
      for (let i = 0; i < a.length; i++) a[i] = +a[i];
      if (a.length === 2) ink("image", this[N], kind, n, 0, 0, w, h, a[0], a[1], w, h);
      else if (a.length === 4) ink("image", this[N], kind, n, 0, 0, w, h, a[0], a[1], a[2], a[3]);
      else ink("image", this[N], kind, n, ...a);
    }
    createImageData(w, h) {
      if (typeof w === "object") return new ImageData(w.width, w.height);
      w = Math.abs(Math.trunc(w)); h = Math.abs(Math.trunc(h));
      if (!w || !h) error("The size is nothing", "IndexSizeError");
      return new ImageData(w, h);
    }
    getImageData(x, y, w, h) {
      [x, y, w, h] = [x, y, w, h].map((v) => { v = +v; if (!isFinite(v)) throw new TypeError("The part is not made of numbers"); return Math.trunc(v); });
      if (!w || !h) error("The size is nothing", "IndexSizeError");
      if (w < 0) { x += w; w = -w; }
      if (h < 0) { y += h; h = -h; }
      const b = ink("read", this[N], x, y, w, h);
      if (!b) error("The canvas has pictures from another site on it", "SecurityError");
      return new ImageData(new Uint8ClampedArray(b.buffer), w, h);
    }
    putImageData(d, x, y, px = 0, py = 0, pw = d.width, ph = d.height) {
      if (!(d instanceof ImageData)) throw new TypeError("The parameter is not an ImageData");
      if (pw < 0) { px += pw; pw = -pw; }
      if (ph < 0) { py += ph; ph = -ph; }
      ink("write", this[N], d.data, d.width, d.height, Math.trunc(x), Math.trunc(y), +px, +py, +pw, +ph);
    }
  }
  share(Drawing, steps);

  const gradient = (way, a, n) => {
    a = a.slice(0, n).map(Number);
    if (a.length < n || !a.every(isFinite)) throw new TypeError("A gradient's places are numbers");
    return new CanvasGradient(N, way, a);
  };
  function style(t, s, v, which) {
    const as = which ? "strokeAs" : "fillAs", read = which ? "stroke" : "fill";
    if (typeof v === "object" && v !== null && (v instanceof CanvasGradient || v instanceof CanvasPattern)) {
      useGradient(v, t[N], which, { of: s[as] });
      s[as] = s[read] = v;
      if (v instanceof CanvasPattern) usePattern(t, v, which);
      return;
    }
    v = String(v);
    const c = colorOf(v, t[OF][ID] ?? -1);
    if (!c) return;
    if (typeof s[as] === "object") useGradient(null, t[N], which, { of: s[as] });
    s[as] = v; s[read] = c[1];
    draw(24 + which, t[N], c[0]);
  }
  const usePattern = (t, p, which) => ink("pattern", t[N], which, p[N], p[S].across ? 1 : 0, p[S].down ? 1 : 0, ...p[S].matrix);
  // A pattern may have been turned since it was set.
  const fresh = (t, which) => { const v = which ? t[S].strokeAs : t[S].fillAs; if (typeof v === "object" && v instanceof CanvasPattern) usePattern(t, v, which); };
  const line = (t) => { const s = t[S]; draw(21, t[N], s.width, s.miter, s.from); };
  const shade = (t) => { const s = t[S]; draw(23, t[N], s.tint, s.blur, s.dx, s.dy); };
  function font(t, v) {
    const s = t[S], read = ink("font", t[N], v, t[OF][ID] ?? -1, pixels(s.letter), pixels(s.word));
    if (read !== null) { s.font = read; s.fonts = ink("fonts", 0); }
  }
  // Fonts of the page may have arrived since the font was set.
  const sure = (t) => { const s = t[S]; if (s.fonts !== ink("fonts", 0)) font(t, s.font); };
  function align(t) {
    const s = t[S], back = s.align === "end" || s.align === "right" || s.align === "start";
    let rtl = s.way === "rtl";
    if (s.way === "inherit" && back && t[OF][ID] !== undefined) rtl = page.rightToLeft(t[OF]);
    const side = s.align === "center" ? 1 : s.align === "right" || s.align === (rtl ? "start" : "end") ? 2 : 0;
    ink("align", t[N], side, LINES.indexOf(s.line));
  }
  const plain = (t) => String(t).replace(/[\t\n\f\r\v]/g, " ");
  function write(t, which, text, x, y, most) {
    sure(t);
    if (most === undefined) ink("text", t[N], plain(text), which, +x, +y); else if (isFinite(+most)) ink("text", t[N], plain(text), which, +x, +y, +most);
  }

  class CanvasRenderingContext2D extends Drawing {
    constructor(key) { super(); if (key !== N) throw new TypeError("Illegal constructor"); }
    get [Symbol.toStringTag]() { return "CanvasRenderingContext2D"; }
  }
  class OffscreenCanvasRenderingContext2D extends Drawing {
    constructor(key) { super(); if (key !== N) throw new TypeError("Illegal constructor"); }
    get [Symbol.toStringTag]() { return "OffscreenCanvasRenderingContext2D"; }
  }
  // To pages, each kind has all of it itself.
  for (const C of [CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D]) {
    for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(Drawing.prototype))) if (k !== "constructor") Object.defineProperty(C.prototype, k, { ...d, enumerable: true });
    Object.setPrototypeOf(C.prototype, Object.prototype);
    Object.setPrototypeOf(C, Function.prototype);
  }
  const making = (C, c) => {
    const t = Object.create(C.prototype);
    Object.defineProperties(t, { [OF]: { value: c }, [N]: { value: c[N] }, [S]: { value: first(), writable: true } });
    return t;
  };

  // The canvas behind an element or an OffscreenCanvas, begun if need be.
  function surface(c) {
    if (c[N] === undefined) {
      own(c, ink("new", 0, c.width, c.height, c[ID] ?? -1));
      Object.defineProperty(c, S, { value: { saved: [], context: null, kind: "" }, writable: true });
    }
    return c[N];
  }
  function context(c, kind, C, o) {
    kind = String(kind);
    if (kind !== "2d" && kind !== "bitmaprenderer") return page.moreContexts ? page.moreContexts(c, kind, o, { surface, S, N }) : null;
    surface(c);
    const s = c[S];
    if (!s.context) { s.kind = kind; s.context = kind === "2d" ? making(C, c) : new ImageBitmapRenderingContext(N, c); }
    return s.kind === kind ? s.context : null;
  }
  class ImageBitmapRenderingContext {
    constructor(key, c) { if (key !== N) throw new TypeError("Illegal constructor"); Object.defineProperty(this, OF, { value: c }); }
    get canvas() { return this[OF]; }
    transferFromImageBitmap(b) {
      const c = this[OF];
      draw(29, c[N], b ? b.width : c.width, b ? b.height : c.height);
      if (b) { ink("image", c[N], 2, b[N], 0, 0, b.width, b.height, 0, 0, b.width, b.height); b.close(); }
    }
  }
  // Another size, or the same again: the canvas is empty and as new.
  function resized(c) {
    if (c[N] === undefined || c[S] === undefined) return;
    draw(29, c[N], c.width, c.height);
    c[S].saved = [];
    if (c[S].kind === "2d") c[S].context[S] = first();
  }
  function png(c) {
    if (!c.width || !c.height) return null;
    const b = ink("png", surface(c));
    if (!b) error("The canvas has pictures from another site on it", "SecurityError");
    return b;
  }
  const whole = (v, usual) => { v = Number(v); return Number.isInteger(v) && v >= 0 ? v : usual; };

  const size = (k, usual) => ({
    get() { const v = this.getAttribute(k), m = v === null ? null : /^[ \t\n\f\r]*\+?(\d+)/.exec(v); return m ? Math.min(Number(m[1]), 2147483647) : usual; },
    set(v) { v = Number(v); this.setAttribute(k, String(Number.isFinite(v) && v >= 0 ? Math.trunc(v) : usual)); },
    enumerable: true, configurable: true,
  });
  const element = {
    getContext(kind, o) { return context(this, kind, CanvasRenderingContext2D, o); },
    toDataURL() { const b = png(this); return b ? "data:image/png;base64," + b.toBase64() : "data:,"; },
    toBlob(f) {
      if (typeof f !== "function") throw new TypeError("toBlob needs a function to give the picture to");
      const b = png(this);
      addTimer(() => f(b && new Blob([b], { type: "image/png" })), 0, [], false);
    },
    transferControlToOffscreen() {
      if (this[N] !== undefined) error("The canvas is in use", "InvalidStateError");
      const o = new OffscreenCanvas(this.width, this.height);
      surface(this);
      this[S].kind = "elsewhere"; this[S].context = {};
      Object.defineProperty(o, N, { value: this[N], writable: true });
      Object.defineProperty(o, S, { value: { saved: [], context: null, kind: "" }, writable: true });
      o[OF] = this;
      return o;
    },
  };
  share(page.HTMLCanvasElement, element);
  Object.defineProperties(page.HTMLCanvasElement.prototype, { width: size("width", 300), height: size("height", 150) });

  class OffscreenCanvas extends EventTarget {
    #w; #h;
    constructor(w, h) { super(); this.#w = whole(w, 0); this.#h = whole(h, 0); }
    get width() { return this.#w; }
    set width(v) { this.#w = whole(v, 0); resized(this); }
    get height() { return this.#h; }
    set height(v) { this.#h = whole(v, 0); resized(this); }
    getContext(kind, o) { return context(this, kind, OffscreenCanvasRenderingContext2D, o); }
    async convertToBlob() { const b = png(this); if (!b) error("The canvas has no size", "IndexSizeError"); return new Blob([b], { type: "image/png" }); }
    transferToImageBitmap() {
      if (this[N] === undefined || !this.width || !this.height) error("The canvas has nothing to give", "InvalidStateError");
      const b = new ImageBitmap(N, ink("picture", this[N], 1));
      draw(3, this[N], 1, 0, 0, 1, 0, 0);
      resized(this);
      return b;
    }
    get [Symbol.toStringTag]() { return "OffscreenCanvas"; }
  }

  return {
    api: { CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D, ImageBitmapRenderingContext, OffscreenCanvas, CanvasGradient, CanvasPattern, Path2D, ImageBitmap, ImageData, TextMetrics, createImageBitmap },
    // For other threads: the canvas itself, or a picture's pixels.
    lend: (c) => { if (c[S] && c[S].context) error("The canvas is in use", "InvalidStateError"); const n = ink("lend", surface(c)); c[S].kind = "elsewhere"; c[S].context = {}; return n; },
    borrow: (n, w, h) => { const c = new OffscreenCanvas(w, h); own(c, ink("borrow", n)); Object.defineProperty(c, S, { value: { saved: [], context: null, kind: "" }, writable: true }); return c; },
    bitmap: (b, w, h) => new ImageBitmap(N, ink("pixels", 0, w, h, b)),
    resized, state: (el) => ink("state", el[ID]), address: (el) => ink("address", el[ID]), numberOf: (o) => o[N], surface, pictureOf, ofData: (d) => new ImageBitmap(N, ink("pixels", 0, d.width, d.height, d.data)),
  };
};
