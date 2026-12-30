// Where things are, and scrolling to them (CSSOM View).
// prelude.js calls this once its own classes are there.
globalThis.__c_measure = (nat, page) => {
  "use strict";
  const { ID, G, wrap, document, Element, HTMLElement, Document, ShadowRoot, Event, DOMRect, dispatchEvent, addTimer, clearTimer, out, shadow, requestAnimationFrame } = page;
  const P = Promise;
  const css = (el, p) => nat.computed(el[ID], p) || "";
  const put = (cls, from) => {
    const all = Object.getOwnPropertyDescriptors(from);
    for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], configurable: true, enumerable: true });
  };
  const number = (v) => { v = Number(v); return Number.isFinite(v) ? v : 0; };
  const quirks = () => !!nat.env("quirks");
  const isHtml = (el) => el === document.documentElement;
  // The element whose measures are those of the window.
  const isPage = (el) => (quirks() ? el === document.body && !scrollsItself() : isHtml(el));
  // By the old rules, the body stands for the page unless both it and the
  // root have an `overflow` of their own.
  const scrollsItself = () => { const b = document.body, h = document.documentElement; return !!b && !!h && css(b, "overflow-y") !== "visible" && css(h, "overflow-y") !== "visible"; };
  const isInline = (el) => css(el, "display") === "inline" && !/^(img|input|button|select|textarea|svg|canvas|video|audio|iframe|embed|object|meter|progress)$/.test(el.localName);
  const border = (el, side) => Math.round(parseFloat(css(el, "border-" + side + "-width")) || 0);
  // Its border box on the page before `transform`: from the left, from the
  // top, width and height.
  const laid = (el) => { const r = nat.rect(el[ID]); return r && [r[5], r[4], r[6], r[7]]; };

  class DOMRectList extends Array { static get [Symbol.species]() { return Array; } item(i) { return this[i] ?? null; } }
  Object.defineProperty(DOMRectList.prototype, Symbol.toStringTag, { value: "DOMRectList", configurable: true });
  const rectsOf = (el) => {
    const l = new DOMRectList(), r = nat.rect(el[ID]);
    if (!r) return l;
    const parts = nat.rects(el[ID]);
    for (let i = 0; i < parts.length; i += 4) l.push(new DOMRect(parts[i], parts[i + 1], parts[i + 2], parts[i + 3]));
    if (!l.length) l.push(new DOMRect(r[0], r[1], r[2], r[3]));
    return l;
  };

  // ------------------------------------------------------------- offsets
  const FREE = 0, TABLES = 1, FIXED = 2;
  function offsetParent(el) {
    if (el === document.body || isHtml(el) || !nat.rect(el[ID])) return null;
    const position = css(el, "position");
    const kind = position === "fixed" ? FIXED : position === "static" ? TABLES : FREE;
    for (let p = wrap(nat.holder(el[ID], kind)); p; p = wrap(nat.holder(p[ID], kind))) {
      // Not one inside of a component that `el` isn't in.
      if (p === document.body || !shadow.any() || shadow.sees(p, el)) return p;
    }
    return null;
  }
  // How far `el` is from the inner edge of its offset parent.
  const offset = (el, i) => {
    const r = laid(el);
    if (!r) return 0;
    let at = r[i];
    if (isInline(el)) {
      // Where its first part is.
      const parts = nat.rects(el[ID]);
      if (parts.length > 4) at += parts[i] - nat.rect(el[ID])[i];
    }
    const p = offsetParent(el);
    at += nat.scrolledIn(el[ID], p ? p[ID] : -1)[i];
    if (!p) return Math.round(at);
    if (p === document.body && css(p, "position") === "static") return Math.round(at);
    const q = laid(p);
    return Math.round(at - (q ? q[i] : 0)) - (p === document.body ? 0 : border(p, i ? "top" : "left"));
  };

  // -------------------------------------------------------------- scrolling
  const BEHAVIORS = /^(auto|instant|smooth)$/;
  // Without a layout nobody knows, so it is believed that it can.
  const canScroll = (el, axis) => /^(auto|scroll|hidden|)$/.test(css(el, "overflow-" + axis));
  const isScroller = (el) => (canScroll(el, "y") || canScroll(el, "x")) && !isInline(el) && el !== document.documentElement && (el !== document.body || (scrollsItself() && nat.rect(el[ID])));
  // `null` is the window.
  const at = (el) => (el ? [nat.scrollLeft(el[ID]), nat.scrollTop(el[ID])] : [nat.env("scrollX"), nat.env("scrollY")]);
  const reach = (el) => {
    if (el) { const r = nat.scrollRange(el[ID]); return r[0] === r[0] ? r : [-1e9, 1e9, 1e9]; }
    return [0, Math.max(0, nat.env("pageWidth") - nat.env("width")), Math.max(0, nat.env("pageHeight") - nat.env("height"))];
  };
  const jump = (el, x, y) => {
    const was = at(el);
    if (el) { if (x !== was[0]) nat.setScrollLeft(el[ID], x); if (y !== was[1]) nat.setScrollTop(el[ID], y); } else { if (x !== was[0]) out("scrollAcross", x); if (y !== was[1]) out("scroll", y); }
  };
  const clamped = (el, x, y) => { const [min, max, down] = reach(el); return [Math.min(Math.max(x, min), max), Math.min(Math.max(y, 0), down)]; };
  const near = (a, b) => Math.abs(a[0] - b[0]) < 0.6 && Math.abs(a[1] - b[1]) < 0.6;
  // Boxes on their way: where to, and who waits for them.
  const gliding = new Map();
  const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - (2 - 2 * t) ** 3 / 2);
  const stop = (el, interrupted) => { const g = gliding.get(el); if (g) { gliding.delete(el); g.done({ interrupted }); } };
  let framed = false;
  const step = (now) => {
    framed = false;
    for (const [el, g] of [...gliding]) {
      g.start ??= now;
      const here = at(el);
      // Somebody else has moved it: then it stays there.
      if (!near(here, g.last)) { stop(el, true); continue; }
      const t = Math.min(1, (now - g.start) / g.time), k = ease(t);
      const [x, y] = clamped(el, ...g.to);
      jump(el, g.from[0] + (x - g.from[0]) * k, g.from[1] + (y - g.from[1]) * k);
      g.last = at(el);
      if (t >= 1) stop(el, false);
    }
    if (gliding.size) frameLater();
  };
  const frameLater = () => { if (!framed) { framed = true; requestAnimationFrame(step); } };
  const calm = () => nat.media("(prefers-reduced-motion: reduce)");
  const isSmooth = (el, behavior) => behavior === "smooth" || (behavior === "auto" && css(el || document.documentElement, "scroll-behavior") === "smooth");
  // Scroll the window or a box. Gives a promise for when it is there.
  function go(el, x, y, behavior = "auto") {
    const was = at(el), to = clamped(el, x, y), on = gliding.get(el);
    // Asking again for where it is already gliding to changes nothing.
    if (on && near(on.to, to) && isSmooth(el, behavior) && !calm() && !document.hidden) {
      return new P((done) => { const first = on.done; on.done = (v) => { first(v); done(v); }; });
    }
    stop(el, true);
    if (near(was, to) || !isSmooth(el, behavior) || calm() || document.hidden) {
      jump(el, ...to);
      return P.resolve({ interrupted: false });
    }
    const far = Math.hypot(to[0] - was[0], to[1] - was[1]);
    return new P((done) => {
      gliding.set(el, { from: was, last: was, to, time: Math.min(700, 200 + 12 * Math.sqrt(far)), done });
      frameLater();
    });
  }
  // Where a box that is on its way is going to be.
  const goal = (el) => gliding.get(el)?.to ?? at(el);
  // What `scrollTo` and the like are told: across, down and how.
  const told = (a, what) => {
    if (a.length === 0) return {};
    if (a.length === 1) {
      const o = a[0];
      if (o === undefined || o === null) return {};
      if (typeof o !== "object" && typeof o !== "function") throw new TypeError(what + ": an object or two numbers are needed");
      const behavior = o.behavior === undefined ? "auto" : String(o.behavior);
      if (!BEHAVIORS.test(behavior)) throw new TypeError(`${what}: there is no behavior "${behavior}"`);
      return { x: o.left === undefined ? undefined : number(o.left), y: o.top === undefined ? undefined : number(o.top), behavior };
    }
    return { x: number(a[0]), y: number(a[1]) };
  };
  const scrollWindow = (a, what, by) => {
    const { x, y, behavior } = told(a, what), here = goal(null);
    return go(null, by ? here[0] + (x || 0) : x ?? here[0], by ? here[1] + (y || 0) : y ?? here[1], behavior);
  };
  const nothing = () => P.resolve({ interrupted: false });
  const scrollElement = (el, a, what, by) => {
    const { x, y, behavior } = told(a, what);
    if (!el.isConnected) return nothing();
    if (isHtml(el) && quirks()) return nothing();
    const box = isPage(el) ? null : el;
    if (box && !isScroller(box)) return nothing();
    const here = box || by ? goal(box) : goal(null);
    return go(box, by ? here[0] + (x || 0) : x ?? here[0], by ? here[1] + (y || 0) : y ?? here[1], behavior);
  };

  const around = (el) => shadow.around(el);
  const edges = (el, what) => ["top", "right", "bottom", "left"].map((s) => css(el, what + "-" + s));
  const inPx = (v, of) => (v.endsWith("%") ? (parseFloat(v) * of) / 100 : parseFloat(v) || 0);
  // How far something from `a` to `b` has to move to be where it should in
  // a view from `from` to `to`.
  const by = (how, a, b, from, to) => {
    if (how === "start") return a - from;
    if (how === "end") return b - to;
    if (how === "center") return (a + b - from - to) / 2;
    if ((a >= from && b <= to) || (a <= from && b >= to)) return 0;
    return a < from === b - a <= to - from ? a - from : b - to;
  };
  // The boxes that scroll `el`, from inside out, and whether the page does.
  function scrollersOf(el) {
    const l = [];
    let kind = css(el, "position");
    for (let e = el; ;) {
      const out = kind === "fixed" || kind === "absolute";
      const up = out ? wrap(nat.holder(e[ID], kind === "fixed" ? FIXED : FREE)) : around(e);
      if (!up) return [l, kind !== "fixed"];
      if (isHtml(up)) return [l, true];
      if (isScroller(up) && nat.rect(up[ID])) l.push(up);
      kind = css(up, "position");
      e = up;
    }
  }
  const ALIGNS = /^(start|center|end|nearest)$/;
  function reveal(el, o, what) {
    let block = "start", inline = "nearest", behavior = "auto", container = "all";
    if (o === false) block = "end";
    else if (o !== undefined && o !== true && o !== null) {
      if (typeof o === "object" || typeof o === "function") {
        if (o.block !== undefined) block = String(o.block);
        if (o.inline !== undefined) inline = String(o.inline);
        if (o.behavior !== undefined) behavior = String(o.behavior);
        if (o.container !== undefined) container = String(o.container);
        if (!ALIGNS.test(block) || !ALIGNS.test(inline) || !BEHAVIORS.test(behavior) || !/^(all|nearest)$/.test(container)) throw new TypeError(what + ": one of the options has no such value");
      } else if (!o) block = "end";
    }
    if (!nat.rect(el[ID])) return nothing();
    const r = nat.rect(el[ID]), more = edges(el, "scroll-margin").map((v) => parseFloat(v) || 0);
    let [left, top, right, bottom] = [r[0] - more[3], r[1] - more[0], r[0] + r[2] + more[1], r[1] + r[3] + more[2]];
    // The view of each box that scrolls, as it is before any of them does.
    const [chain, onPage] = scrollersOf(el), views = chain.map((s) => { const b = nat.rect(s[ID]); return [s, b[0] + s.clientLeft, b[1] + s.clientTop, s.clientWidth, s.clientHeight]; });
    if (onPage) views.push([null, 0, 0, nat.env("width"), nat.env("height")]);
    if (container === "nearest") views.length = Math.min(views.length, 1);
    // Scrolling does not move what is stuck to the edge of a box, so the room
    // that box keeps at its edges is no reason to scroll it.
    const stuckIn = (s) => { for (let e = el; e && e !== s; e = around(e)) if (css(e, "position") === "sticky" && nat.stuck(e[ID])) return true; return false; };
    const waits = views.map(([s, x, y, w, h]) => {
      const pad = stuckIn(s) ? [0, 0, 0, 0] : edges(s || document.documentElement, "scroll-padding").map((v, i) => inPx(v, i % 2 ? w : h));
      const rtl = css(s || document.documentElement, "direction") === "rtl", side = (rtl && { start: "end", end: "start" }[inline]) || inline;
      const here = at(s), dy = by(block, top, bottom, y + pad[0], y + h - pad[2]), dx = by(side, left, right, x + pad[3], x + w - pad[1]);
      const to = clamped(s, here[0] + dx, here[1] + dy), [mx, my] = [to[0] - here[0], to[1] - here[1]];
      left -= mx; right -= mx; top -= my; bottom -= my;
      return go(s, ...to, behavior);
    });
    return P.all(waits).then((l) => ({ interrupted: l.some((v) => v.interrupted) }));
  }

  // ----------------------------------------------------- what is at a place
  const place = (v, what) => { v = Number(v); if (!Number.isFinite(v)) throw new TypeError(what + ": the place is not a number"); return v; };
  function under(tree, x, y, what) {
    const l = [];
    for (const id of nat.hits(place(x, what), place(y, what))) {
      let e = wrap(id);
      if (!(e instanceof Element)) continue;
      e = shadow.retarget(e, tree);
      if (e instanceof Element && e.getRootNode() === tree && !l.includes(e)) l.push(e);
    }
    return l;
  }
  const first = (tree, x, y, what) => {
    if (!shadow.any()) { const e = wrap(nat.at(place(x, what), place(y, what))); return e instanceof Element ? e : null; }
    return under(tree, x, y, what)[0] || null;
  };
  const twoNeeded = (a, what) => { if (a.length < 2) throw new TypeError(what + " needs two numbers"); };

  put(Element, {
    getClientRects() { return rectsOf(this); },
    getBoundingClientRect() { const r = nat.rect(this[ID]); return r ? new DOMRect(r[0], r[1], r[2], r[3]) : new DOMRect(); },
    get clientTop() { return isInline(this) || !nat.rect(this[ID]) ? 0 : border(this, "top"); },
    get clientLeft() { return isInline(this) || !nat.rect(this[ID]) ? 0 : border(this, "left"); },
    get clientWidth() { return clientSize(this, 2, "left", "right", "width"); },
    get clientHeight() { return clientSize(this, 3, "top", "bottom", "height"); },
    get scrollWidth() {
      if (isPage(this)) return Math.round(Math.max(nat.env("pageWidth"), nat.env("width")));
      if (isInline(this)) return 0;
      const [min, max] = nat.scrollRange(this[ID]);
      return this.clientWidth + Math.round(max - min || 0);
    },
    get scrollHeight() {
      if (isPage(this)) return Math.round(Math.max(nat.env("pageHeight"), nat.env("height")));
      if (isInline(this)) return 0;
      return this.clientHeight + Math.round(nat.scrollRange(this[ID])[2] || 0);
    },
    get scrollTop() { return isPage(this) ? nat.env("scrollY") : isHtml(this) || !isScroller(this) ? 0 : nat.scrollTop(this[ID]); },
    set scrollTop(v) { scrollElement(this, [{ top: v }], "scrollTop"); },
    get scrollLeft() { return isPage(this) ? nat.env("scrollX") : isHtml(this) || !isScroller(this) ? 0 : nat.scrollLeft(this[ID]); },
    set scrollLeft(v) { scrollElement(this, [{ left: v }], "scrollLeft"); },
    scroll(...a) { return scrollElement(this, a, "scroll"); },
    scrollTo(...a) { return scrollElement(this, a, "scrollTo"); },
    scrollBy(...a) { return scrollElement(this, a, "scrollBy", true); },
    scrollIntoView(o) { return reveal(this, o, "scrollIntoView"); },
    // Only when some of it is out of view, and then to the middle unless asked not to.
    scrollIntoViewIfNeeded(center) {
      const r = nat.rect(this[ID]);
      if (!r) return;
      const [chain, onPage] = scrollersOf(this), views = chain.map((s) => { const b = nat.rect(s[ID]); return [b[0] + s.clientLeft, b[1] + s.clientTop, s.clientWidth, s.clientHeight]; });
      if (onPage) views.push([0, 0, nat.env("width"), nat.env("height")]);
      const seen = ([x, y, w, h]) => r[0] >= x && r[1] >= y && r[0] + r[2] <= x + w && r[1] + r[3] <= y + h;
      if (views.every(seen)) return;
      const to = center === undefined || center ? "center" : "nearest";
      reveal(this, { block: to, inline: to }, "scrollIntoViewIfNeeded");
    },
    checkVisibility(o) {
      if (!nat.rect(this[ID]) || css(this, "display") === "contents") return false;
      const asked = (...k) => o !== null && typeof o === "object" && k.some((k) => o[k]);
      if (asked("visibilityProperty", "checkVisibilityCSS") && css(this, "visibility") !== "visible") return false;
      if (asked("opacityProperty", "checkOpacity")) for (let e = this; e; e = around(e)) if (Number(css(e, "opacity")) === 0) return false;
      return true;
    },
  });
  // Without the borders. Those of a table are its cells' business.
  function clientSize(el, i, a, b, env) {
    if (isPage(el)) return nat.env(env);
    const r = nat.rect(el[ID]);
    if (!r || isInline(el)) return 0;
    const size = Math.round(r[4 + i]);
    return css(el, "display") === "table" ? size : Math.max(0, size - border(el, a) - border(el, b));
  }
  put(HTMLElement, {
    get offsetWidth() { const r = laid(this); return r ? Math.round(r[2]) : 0; },
    get offsetHeight() { const r = laid(this); return r ? Math.round(r[3]) : 0; },
    get offsetLeft() { return offset(this, 0); },
    get offsetTop() { return offset(this, 1); },
    get offsetParent() { return offsetParent(this); },
    // The box around it that scrolls it.
    scrollParent() {
      if (!nat.rect(this[ID]) || this === document.body || isHtml(this)) return null;
      const [all, onPage] = scrollersOf(this);
      return all.find((s) => !shadow.any() || shadow.sees(s, this)) || (onPage ? document.scrollingElement : null);
    },
  });
  put(Document, {
    get scrollingElement() { return quirks() && this === document ? (scrollsItself() ? null : this.body) : this.documentElement; },
    elementFromPoint(x, y) { twoNeeded(arguments, "elementFromPoint"); return this === document ? first(this, x, y, "elementFromPoint") : null; },
    elementsFromPoint(x, y) { twoNeeded(arguments, "elementsFromPoint"); return this === document ? under(this, x, y, "elementsFromPoint") : []; },
  });
  put(ShadowRoot, {
    elementFromPoint(x, y) { return under(this, x, y, "elementFromPoint")[0] || null; },
    elementsFromPoint(x, y) { return under(this, x, y, "elementsFromPoint"); },
  });

  // -------------------------------------------------------- what is told
  // Boxes that have been scrolled, by whomever. When they have come to
  // rest, `scrollend` says so.
  const resting = new Map();
  const REST = 100;
  function scrolled(ids) {
    for (const id of ids) {
      const el = id < 0 ? document : wrap(id);
      if (!el) continue;
      if (id >= 0) dispatchEvent(el, new Event("scroll"));
      clearTimer(resting.get(el));
      const rested = () => {
        if (gliding.has(id < 0 ? null : el)) { resting.set(el, addTimer(rested, REST, [], false)); return; }
        resting.delete(el);
        dispatchEvent(el, new Event("scrollend", { bubbles: id < 0 }));
      };
      resting.set(el, addTimer(rested, REST, [], false));
    }
  }
  return { scrollWindow, scrolled, DOMRectList };
};
