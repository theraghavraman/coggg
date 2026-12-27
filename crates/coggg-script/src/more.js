// More of what pages find in a browser: observers of sizes and places,
// media queries, rectangles, and the names of
// interfaces that libraries look for. prelude.js calls this once.
globalThis.__c_more = function (nat, page) {
  "use strict";
  const { Element, Event, EventTarget, DOMException, dispatchEvent, addTimer, clearTimer, reportError, rectOf, setStyle, watched, handlersOf } = page;
  const now = () => nat.env("now");

  // -------------------------------------------------------------- shapes
  class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { this.x = +x; this.y = +y; this.z = +z; this.w = +w; }
    static fromPoint(p = {}) { return new this(p.x, p.y, p.z, p.w); }
    toJSON() { return { x: this.x, y: this.y, z: this.z, w: this.w }; }
  }
  class DOMPoint extends DOMPointReadOnly {}
  class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) { this.x = +x; this.y = +y; this.width = +width; this.height = +height; }
    get left() { return Math.min(this.x, this.x + this.width); }
    get right() { return Math.max(this.x, this.x + this.width); }
    get top() { return Math.min(this.y, this.y + this.height); }
    get bottom() { return Math.max(this.y, this.y + this.height); }
    static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
    toJSON() { const { x, y, width, height, top, right, bottom, left } = this; return { x, y, width, height, top, right, bottom, left }; }
  }
  class DOMRect extends DOMRectReadOnly {}
  const rect = (el) => { const r = rectOf(el); return new DOMRect(r.x, r.y, r.width, r.height); };

  // ----------------------------------------------------------- observers
  // All are looked at together a moment after something may have moved: the
  // page changed, was scrolled or got another size.
  const watching = new Set();
  let due = 0;
  const look = () => {
    due = 0;
    for (const o of [...watching]) { try { o._look(); } catch (e) { reportError(e); } }
  };
  const soon = (ms) => { if (!due && watching.size) due = addTimer(look, ms, [], false); };
  class Watcher {
    constructor(cb) { if (typeof cb !== "function") throw new TypeError("The callback is not a function"); this._cb = cb; this._of = new Map(); this._out = []; }
    observe(el, o) { if (!(el instanceof Element)) throw new TypeError("The target is not an Element"); this._of.set(el, { o, last: null }); watching.add(this); watched(() => soon(16)); soon(0); if (due) { clearTimer(due); due = addTimer(look, 0, [], false); } }
    unobserve(el) { this._of.delete(el); if (!this._of.size) watching.delete(this); }
    disconnect() { this._of.clear(); this._out = []; watching.delete(this); }
    takeRecords() { return this._out.splice(0); }
    _tell() { const l = this._out.splice(0); if (l.length) this._cb.call(this, l, this); }
  }
  class ResizeObserverSize { constructor(w, h) { this.inlineSize = w; this.blockSize = h; } }
  class ResizeObserverEntry { constructor(o) { Object.assign(this, o); } }
  const edge = (el, p) => parseFloat(nat.computed(el[page.ID], p)) || 0;
  class ResizeObserver extends Watcher {
    _look() {
      for (const [el, w] of this._of) {
        const r = el.isConnected ? rectOf(el) : { width: 0, height: 0 };
        const x = r.width || r.height ? [edge(el, "padding-left"), edge(el, "padding-top"), edge(el, "padding-right") + edge(el, "border-left-width") + edge(el, "border-right-width"), edge(el, "padding-bottom") + edge(el, "border-top-width") + edge(el, "border-bottom-width")] : [0, 0, 0, 0];
        const width = Math.max(0, r.width - x[0] - x[2]), height = Math.max(0, r.height - x[1] - x[3]);
        const [a, b] = w.o && w.o.box === "border-box" ? [r.width, r.height] : [width, height];
        if (w.last && Math.abs(w.last[0] - a) < 0.01 && Math.abs(w.last[1] - b) < 0.01) continue;
        if (!w.last && !a && !b) { w.last = [0, 0]; if (!el.isConnected) continue; }
        w.last = [a, b];
        const inner = [new ResizeObserverSize(width, height)];
        this._out.push(new ResizeObserverEntry({ target: el, contentRect: new DOMRectReadOnly(x[0], x[1], width, height), borderBoxSize: [new ResizeObserverSize(r.width, r.height)], contentBoxSize: inner, devicePixelContentBoxSize: inner }));
      }
      this._tell();
    }
  }
  class IntersectionObserverEntry { constructor(o) { Object.assign(this, o); } }
  class IntersectionObserver extends Watcher {
    constructor(cb, o) {
      super(cb);
      o = o || {};
      this.root = o.root || null;
      const m = String(o.rootMargin === undefined || o.rootMargin === "" ? "0px" : o.rootMargin).trim().split(/\s+/).map((v) => { const p = /^(-?[\d.]+)(px|%)?$/.exec(v); if (!p || (!p[2] && +p[1])) throw new DOMException("rootMargin must be in pixels or percent", "SyntaxError"); return [+p[1], p[2] === "%"]; });
      this._m = [m[0], m[1] || m[0], m[2] || m[0], m[3] || m[1] || m[0]];
      this.rootMargin = this._m.map(([v, p]) => v + (p ? "%" : "px")).join(" ");
      const t = [].concat(o.threshold === undefined ? 0 : o.threshold).map(Number);
      if (t.some((v) => !(v >= 0 && v <= 1))) throw new RangeError("A threshold is from 0 to 1");
      this.thresholds = (t.length ? t : [0]).sort((a, b) => a - b);
    }
    _look() {
      const whole = !this.root || this.root.nodeType === 9;
      const r = whole ? { left: 0, top: 0, right: nat.env("width"), bottom: nat.env("height") } : rectOf(this.root);
      const w = r.right - r.left, h = r.bottom - r.top, m = this._m.map(([v, p], i) => (p ? (v / 100) * (i % 2 ? w : h) : v));
      const box = { left: r.left - m[3], top: r.top - m[0], right: r.right + m[1], bottom: r.bottom + m[2] };
      const bounds = new DOMRectReadOnly(box.left, box.top, box.right - box.left, box.bottom - box.top);
      for (const [el, w] of this._of) {
        const at = el.isConnected && (whole || this.root.contains(el)) ? rect(el) : new DOMRect();
        const shown = el.isConnected && nat.rect(el[page.ID]) !== null;
        const left = Math.max(at.left, box.left), top = Math.max(at.top, box.top), right = Math.min(at.right, box.right), bottom = Math.min(at.bottom, box.bottom);
        const is = shown && right >= left && bottom >= top;
        const area = at.width * at.height, ratio = !is ? 0 : area ? ((right - left) * (bottom - top)) / area : 1;
        const step = is ? this.thresholds.filter((t) => ratio >= t).length : 0;
        if (w.last === step) continue;
        w.last = step;
        this._out.push(new IntersectionObserverEntry({ target: el, isIntersecting: step > 0, intersectionRatio: ratio, boundingClientRect: at, intersectionRect: is ? new DOMRect(left, top, right - left, bottom - top) : new DOMRect(), rootBounds: bounds, time: now() }));
      }
      this._tell();
    }
  }

  // -------------------------------------------------------- media queries
  const queries = new Set();
  class MediaQueryListEvent extends Event { constructor(t, i) { super(t, i); this.media = (i && i.media) || ""; this.matches = !!(i && i.matches); } }
  class MediaQueryList extends EventTarget {
    #q; #was;
    constructor(q) { super(); this.#q = String(q).trim(); this.#was = this.matches; }
    get media() { return this.#q; }
    get matches() { return this.#q === "" || nat.media(this.#q); }
    addEventListener(...a) { queries.add(this); super.addEventListener(...a); }
    addListener(f) { this.addEventListener("change", f); }
    removeListener(f) { this.removeEventListener("change", f); }
    static check(l) { const is = l.matches; if (is !== l.#was) { l.#was = is; dispatchEvent(l, new MediaQueryListEvent("change", { matches: is, media: l.#q })); } }
  }
  const check = MediaQueryList.check;
  delete MediaQueryList.check;
  handlersOf(MediaQueryList, ["change"], (l) => queries.add(l));
  // The window got another size, or was scrolled.
  const moved = (type) => { soon(0); if (type === "resize") for (const l of queries) check(l); };
  const listens = (type) => watching.size > 0 || (type === "resize" && queries.size > 0);

  // ------------------------------------------------------------- events
  const kind = (name, base, fields) => ({ [name]: class extends base { constructor(t, i) { super(t, i); i = i || {}; for (const [k, v] of Object.entries(fields)) this[k] = i[k] === undefined ? v : i[k]; } } })[name];
  const { UIEvent, MouseEvent } = page;
  const WheelEvent = kind("WheelEvent", MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
  Object.assign(WheelEvent, { DOM_DELTA_PIXEL: 0, DOM_DELTA_LINE: 1, DOM_DELTA_PAGE: 2 });
  const events = {
    WheelEvent, DragEvent: kind("DragEvent", MouseEvent, { dataTransfer: null }), CompositionEvent: kind("CompositionEvent", UIEvent, { data: "" }), TouchEvent: kind("TouchEvent", UIEvent, { touches: [], targetTouches: [], changedTouches: [] }),
    ClipboardEvent: kind("ClipboardEvent", Event, { clipboardData: null }), AnimationEvent: kind("AnimationEvent", Event, { animationName: "", elapsedTime: 0, pseudoElement: "" }), TransitionEvent: kind("TransitionEvent", Event, { propertyName: "", elapsedTime: 0, pseudoElement: "" }),
    ToggleEvent: kind("ToggleEvent", Event, { oldState: "", newState: "", source: null }), FormDataEvent: kind("FormDataEvent", Event, { formData: null }), BeforeUnloadEvent: kind("BeforeUnloadEvent", Event, {}), PageTransitionEvent: kind("PageTransitionEvent", Event, { persisted: false }), SecurityPolicyViolationEvent: kind("SecurityPolicyViolationEvent", Event, { blockedURI: "", violatedDirective: "" }),
  };
  class DataTransfer {
    #d = new Map(); files = []; dropEffect = "none"; effectAllowed = "all";
    get types() { return [...this.#d.keys(), ...(this.files.length ? ["Files"] : [])]; }
    get items() {
      const text = [...this.#d.keys()].map((type) => ({ kind: "string", type, getAsString: (f) => f(this.#d.get(type)), getAsFile: () => null }));
      const files = Array.from(this.files, (file) => ({ kind: "file", type: file.type, getAsString() {}, getAsFile: () => file, webkitGetAsEntry: () => null }));
      return [...text, ...files];
    }
    getData(t) { t = String(t).toLowerCase(); return this.#d.get(t === "text" ? "text/plain" : t) || ""; }
    setData(t, v) { t = String(t).toLowerCase(); this.#d.set(t === "text" ? "text/plain" : t, String(v)); }
    clearData(t) { if (t === undefined) this.#d.clear(); else this.#d.delete(String(t).toLowerCase()); }
    setDragImage() {}
  }
  class ImageData {
    constructor(a, b, c) {
      const given = typeof a === "object";
      this.width = Number(given ? b : a); this.height = given ? (c === undefined ? a.length / 4 / this.width : Number(c)) : Number(b);
      if (!(this.width > 0 && this.height > 0) || this.height % 1) throw new DOMException("The size is not valid", "IndexSizeError");
      this.data = given ? a : new Uint8ClampedArray(this.width * this.height * 4); this.colorSpace = "srgb";
    }
  }
  class MutationRecord {}

  // Jobs in order of importance.
  class TaskSignal extends page.AbortSignal {}
  const scheduler = {
    postTask(f, o) {
      const signal = o && o.signal;
      return new Promise((ok, no) => {
        if (signal && signal.aborted) return no(signal.reason);
        const t = addTimer(() => { try { ok(f()); } catch (e) { no(e); } }, (o && o.delay) || 0, [], false);
        if (signal) signal.addEventListener("abort", () => { clearTimer(t); no(signal.reason); }, { once: true });
      });
    },
    yield: () => new Promise((ok) => addTimer(ok, 0, [], false)),
  };
  // Those that wait for the same name take turns.
  const locks = new Map();
  const lockManager = {
    async request(name, o, f) {
      if (typeof o === "function") { f = o; o = {}; }
      name = String(name);
      const shared = o.mode === "shared", list = locks.get(name) || [];
      const free = () => list.length === 0 || (shared && list.every((l) => l.shared));
      if (o.ifAvailable && !free()) return f(null);
      while (!free()) await Promise.race(list.map((l) => l.over));
      const me = { shared }, d = Promise.withResolvers();
      me.over = d.promise; list.push(me); locks.set(name, list);
      try { return await f({ name, mode: shared ? "shared" : "exclusive" }); } finally { list.splice(list.indexOf(me), 1); if (!list.length) locks.delete(name); d.resolve(); }
    },
    async query() { return { held: [...locks].flatMap(([name, l]) => l.map((x) => ({ name, mode: x.shared ? "shared" : "exclusive" }))), pending: [] }; },
  };

  const none = (name) => ({ [name]: class { constructor() { throw new TypeError("Illegal constructor"); } } })[name];
  const names = {};
  for (const n of "CDATASection DOMStringMap CSSRuleList CSSGroupingRule CSSMediaRule CSSKeyframesRule CSSKeyframeRule CSSFontFaceRule CSSImportRule CSSSupportsRule CSSLayerBlockRule CSSContainerRule StyleSheetList MediaList FileList ValidityState RadioNodeList HTMLOptionsCollection HTMLFormControlsCollection HTMLAllCollection StaticRange AbstractRange TimeRanges TextMetrics".split(" ")) names[n] = none(n);

  return {
    api: {
      DOMPointReadOnly, DOMPoint, DOMRectReadOnly, DOMRect, ResizeObserver, ResizeObserverEntry, ResizeObserverSize, IntersectionObserver, IntersectionObserverEntry, MediaQueryList, MediaQueryListEvent,
      ...events, DataTransfer, ImageData, MutationRecord, TaskSignal, scheduler, ...names,
    },
    matchMedia: (q) => new MediaQueryList(q), rect, moved, listens, lockManager,
  };
};
