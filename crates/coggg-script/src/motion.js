// Animations as scripts see them (Web Animations): `element.animate`, the
// objects behind the style sheet's animations and transitions, and
// `requestAnimationFrame`. What they do to elements is worked out by
// `animate.rs` in the engine; here are their clocks, promises and events.
// prelude.js calls this once.
globalThis.__c_motion = function (nat, page) {
  "use strict";
  const { ID, wrap, Element, Event, EventTarget, DOMException, Document, document, dispatchEvent, handlersOf, reportError, microtask } = page;
  const fail = (name, why) => { throw new DOMException(why, name); };
  const clock = () => nat.env("frame");
  const put = (o, all) => { for (const k of Object.keys(all)) Object.defineProperty(o, k, { value: all[k], writable: true, configurable: true, enumerable: true }); };
  const tag = (cls, name) => Object.defineProperty(cls.prototype, Symbol.toStringTag, { value: name, configurable: true });
  // Interfaces list what they have.
  const listed = (...all) => { for (const c of all) for (const k of Reflect.ownKeys(c.prototype)) if (typeof k === "string" && k !== "constructor" && k[0] !== "_") Object.defineProperty(c.prototype, k, { ...Object.getOwnPropertyDescriptor(c.prototype, k), enumerable: true }); };
  const real = (v, what) => { v = Number(v); if (!Number.isFinite(v)) throw new TypeError(`${what} must be a finite number`); return v; };

  // ------------------------------------------------------------- timelines
  const INSIDE = {};
  class AnimationTimeline {
    constructor(key) { if (key !== INSIDE) throw new TypeError("Illegal constructor"); }
    get currentTime() { return null; }
  }
  class DocumentTimeline extends AnimationTimeline {
    #from;
    constructor(o) { super(INSIDE); this.#from = o && o.originTime !== undefined ? real(o.originTime, "originTime") : 0; }
    get currentTime() { return clock() - this.#from; }
    _from() { return this.#from; }
  }
  const docTimeline = new DocumentTimeline();

  // --------------------------------------------------------------- effects
  const FILLS = ["none", "forwards", "backwards", "both", "auto"], WAYS = ["normal", "reverse", "alternate", "alternate-reverse"];
  const oneOf = (v, all, what) => { v = String(v); if (!all.includes(v)) throw new TypeError(`'${v}' is not a valid ${what}`); return v; };
  const easing = (v) => { const e = nat.anim("easing", String(v)); if (e === null) throw new TypeError(`'${v}' is not a valid easing`); return e; };
  const PLAIN = { delay: 0, endDelay: 0, fill: "auto", iterationStart: 0, iterations: 1, duration: "auto", direction: "normal", easing: "linear" };
  // The members of an options object, read in the order of their names.
  function readTiming(o, was) {
    if (o === undefined || o === null) return { ...was };
    if (typeof o === "number") o = { duration: o };
    if (typeof o !== "object" && typeof o !== "function") throw new TypeError("Options must be an object or a number");
    const t = { ...was }, got = {};
    for (const k of ["delay", "direction", "duration", "easing", "endDelay", "fill", "iterationStart", "iterations"]) got[k] = o[k];
    if (got.delay !== undefined) t.delay = real(got.delay, "delay");
    if (got.direction !== undefined) t.direction = oneOf(got.direction, WAYS, "direction");
    if (got.duration !== undefined) {
      let d = got.duration;
      if (typeof d === "object" && d !== null && "value" in d) d = d.value;
      if (typeof d === "string") { if (d !== "auto") throw new TypeError(`'${d}' is not a valid duration`); } else {
        d = Number(d);
        if (Number.isNaN(d) || d < 0) throw new TypeError("A duration can't be negative");
      }
      t.duration = d;
    }
    if (got.endDelay !== undefined) t.endDelay = real(got.endDelay, "endDelay");
    if (got.fill !== undefined) t.fill = oneOf(got.fill, FILLS, "fill");
    if (got.iterationStart !== undefined) { t.iterationStart = real(got.iterationStart, "iterationStart"); if (t.iterationStart < 0) throw new TypeError("iterationStart can't be negative"); }
    if (got.iterations !== undefined) { t.iterations = Number(got.iterations); if (Number.isNaN(t.iterations) || t.iterations < 0) throw new TypeError("iterations can't be negative"); }
    if (got.easing !== undefined) t.easing = easing(got.easing);
    return t;
  }
  const lengthOf = (t) => (t.duration === "auto" ? 0 : t.duration);
  const activeOf = (t) => { const d = lengthOf(t); return d === 0 || t.iterations === 0 ? 0 : d * t.iterations; };
  const endOf = (t) => Math.max(0, t.delay + activeOf(t) + t.endDelay);
  const asNumbers = (t) => [t.delay, t.endDelay, lengthOf(t), t.iterations, t.iterationStart, WAYS.indexOf(t.direction), FILLS.indexOf(t.fill === "auto" ? "none" : t.fill)];

  class AnimationEffect {
    _animation = null;
    constructor(key) { if (key !== INSIDE) throw new TypeError("Illegal constructor"); }
    getTiming() { return { ...this._timing() }; }
    getComputedTiming() {
      const t = this._timing(), a = this._animation, local = a ? a.currentTime : null, active = activeOf(t);
      const p = nat.anim("place", asNumbers(t), t.easing, local, a !== null && a.playbackRate < 0);
      return {
        delay: t.delay, endDelay: t.endDelay, fill: t.fill === "auto" ? "none" : t.fill, iterationStart: t.iterationStart, iterations: t.iterations, duration: lengthOf(t), direction: t.direction, easing: t.easing,
        endTime: endOf(t), activeDuration: active, localTime: local, progress: p[0], currentIteration: p[1],
      };
    }
    updateTiming(o) { this._setTiming(readTiming(o, this._timing())); }
  }

  const camel = (n) => (n.startsWith("--") ? n : n === "float" ? "cssFloat" : n === "offset" ? "cssOffset" : n.replace(/-([a-z])/g, (_, c) => c.toUpperCase()));
  const dashed = (n) => (n.startsWith("--") ? n : n === "cssFloat" ? "float" : n === "cssOffset" ? "offset" : /[A-Z]/.test(n) || !n.includes("-") ? n.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()) : null);
  const names = (o) => Object.keys(o).filter((k) => { const d = dashed(k); return d !== null && !["offset", "easing", "composite", "computedOffset"].includes(k) && nat.anim("animates", d); }).sort((a, b) => (dashed(a) < dashed(b) ? -1 : 1));
  const MIXES = ["replace", "add", "accumulate", "auto"];
  const offsetOf = (v) => {
    if (v === null || v === undefined) return null;
    const n = Number(v);
    if (!Number.isFinite(n)) throw new TypeError("An offset must be a number from 0 to 1");
    return n;
  };
  // Keyframes as the page gives them, one way or the other.
  function readFrames(input) {
    if (input === null || input === undefined) return [];
    if (typeof input !== "object" && typeof input !== "function") throw new TypeError("Keyframes must be an object or a list of objects");
    const frames = [];
    const next = input[Symbol.iterator];
    if (next !== undefined && next !== null) {
      for (const f of { [Symbol.iterator]: () => next.call(input) }) {
        if (f !== null && f !== undefined && typeof f !== "object" && typeof f !== "function") throw new TypeError("A keyframe must be an object");
        const o = f || {}, one = { offset: offsetOf(o.offset), easing: o.easing === undefined ? "linear" : String(o.easing), composite: o.composite === undefined ? "auto" : oneOf(o.composite, MIXES, "composite"), values: [] };
        for (const k of names(o)) one.values.push([dashed(k), String(o[k])]);
        frames.push(one);
      }
    } else {
      const list = (v) => (v !== null && typeof v === "object" && typeof v[Symbol.iterator] === "function" ? [...v] : [v]);
      const easings = input.easing === undefined ? ["linear"] : list(input.easing).map(String), offsets = input.offset === undefined ? [] : list(input.offset).map(offsetOf);
      const mixes = input.composite === undefined ? [] : list(input.composite).map((c) => oneOf(c, MIXES, "composite"));
      const at = new Map();
      for (const k of names(input)) {
        const vs = list(input[k]).map(String), n = vs.length;
        vs.forEach((v, i) => {
          const where = n === 1 ? 1 : i / (n - 1);
          if (!at.has(where)) at.set(where, { offset: null, easing: "linear", composite: "auto", values: [], where });
          at.get(where).values.push([dashed(k), v]);
        });
      }
      frames.push(...[...at.values()].sort((a, b) => a.where - b.where));
      frames.forEach((f, i) => {
        if (i < offsets.length) f.offset = offsets[i];
        if (easings.length) f.easing = easings[i % easings.length];
        if (mixes.length) f.composite = mixes[i % mixes.length];
      });
      easings.forEach((e, i) => { if (i >= frames.length) easing(e); });
    }
    let last = 0;
    for (const f of frames) {
      if (f.offset === null) continue;
      if (f.offset < last) throw new TypeError("Offsets must go up");
      if (f.offset < 0 || f.offset > 1) throw new TypeError("An offset must be a number from 0 to 1");
      last = f.offset;
    }
    for (const f of frames) f.easing = easing(f.easing);
    for (const f of frames) f.values = f.values.filter(([n, v]) => n.startsWith("--") || nat.anim("valid", n, v));
    return frames;
  }
  // Offsets that aren't given lie evenly between those that are.
  function spread(frames) {
    const at = frames.map((f) => f.offset), n = at.length;
    if (n && at[n - 1] === null) at[n - 1] = 1;
    if (n > 1 && at[0] === null) at[0] = 0;
    for (let i = 1; i < n; i++) {
      if (at[i] !== null) continue;
      let j = i;
      while (at[j] === null) j++;
      for (let k = i; k < j; k++) at[k] = at[i - 1] + ((at[j] - at[i - 1]) * (k - i + 1)) / (j - i + 1);
    }
    return at;
  }
  const flat = (frames) => { const at = spread(frames); return frames.map((f, i) => [at[i], f.easing, f.composite, ...f.values.flat()].join("\u0002")).join("\u0001"); };
  const pseudo = (v) => {
    if (v === null || v === undefined) return null;
    v = String(v);
    if (/^:(before|after|first-line|first-letter)$/.test(v)) return ":" + v;
    if (!/^::(before|after|marker|first-line|first-letter|backdrop|selection|placeholder|file-selector-button|view-transition.*)$/.test(v)) fail("SyntaxError", `'${v}' is not a pseudo-element`);
    return v;
  };

  class KeyframeEffect extends AnimationEffect {
    #target = null; #pseudo = null; #frames = []; #t = PLAIN; #mix = "replace"; #more = "replace";
    constructor(target, frames, o) {
      super(INSIDE);
      if (target === INSIDE) { this.#frames = null; [this.#target, this.#pseudo, this.#t, this.#mix] = frames; return; }
      if (arguments.length < 1) throw new TypeError("KeyframeEffect: an effect or a target is needed");
      if (target instanceof KeyframeEffect && arguments.length === 1) {
        this.#target = target.#target; this.#pseudo = target.#pseudo; this.#frames = target._frames().map((f) => ({ ...f })); this.#t = { ...target.#t }; this.#mix = target.#mix; this.#more = target.#more;
        return;
      }
      if (target !== null && !(target instanceof Element)) throw new TypeError("KeyframeEffect: the target must be an element or null");
      this.#target = target;
      this.#t = readTiming(o, PLAIN);
      if (o !== null && typeof o === "object") {
        this.#pseudo = pseudo(o.pseudoElement);
        if (o.composite !== undefined) this.#mix = oneOf(o.composite, MIXES.slice(0, 3), "composite");
        if (o.iterationComposite !== undefined) this.#more = oneOf(o.iterationComposite, ["replace", "accumulate"], "iterationComposite");
      }
      this.#frames = readFrames(frames);
    }
    _timing() { return this.#t; }
    _setTiming(t) { this.#t = t; if (this._animation) this._animation._changed("timing"); }
    // The style sheet's keyframes are read when they are asked for.
    _frames() {
      if (this.#frames !== null) return this.#frames;
      const a = this._animation, own = a && nat.anim("frames", a._id);
      if (!own) return [];
      const list = own.split("\u0001").filter((l) => l).map((l) => { const p = l.split("\u0002"), values = []; for (let i = 3; i + 1 < p.length; i += 2) values.push([p[i], p[i + 1]]); return { offset: Number(p[0]), easing: p[1], composite: p[2], values }; });
      if (a._kind === "transition") return list;
      const all = new Set(list.flatMap((f) => f.values.map((v) => v[0]))), own_easing = this.#t.easing;
      for (const [at, end] of [[0, 0], [1, -1]]) {
        const here = list.filter((f) => f.offset === at), has = new Set(here.flatMap((f) => f.values.map((v) => v[0])));
        const lacks = [...all].filter((n) => !has.has(n));
        if (!lacks.length) continue;
        let f = here.find((f) => f.composite === "auto" || f.composite === "replace");
        if (!f) { f = { offset: at, easing: nat.anim("own-easing", a._id) || own_easing, composite: "replace", values: [] }; if (end) list.push(f); else list.unshift(f); }
        for (const n of lacks) f.values.push([n, nat.anim("under", this.#at(), n)]);
      }
      return list;
    }
    #at() { return this.#target ? nat.anim("node", this.#target[ID], this.#pseudo || "") : -1; }
    _node() { return this.#at(); }
    get target() { return this.#target; }
    set target(v) { if (v !== null && !(v instanceof Element)) throw new TypeError("The target must be an element or null"); this.#frames = this._frames(); this.#target = v; if (this._animation) this._animation._changed("target"); }
    get pseudoElement() { return this.#pseudo; }
    set pseudoElement(v) { const p = pseudo(v); this.#frames = this._frames(); this.#pseudo = p; if (this._animation) this._animation._changed("target"); }
    get composite() { return this.#mix; }
    set composite(v) { v = String(v); if (!MIXES.slice(0, 3).includes(v)) return; this.#mix = v; if (this._animation) this._animation._changed("timing"); }
    get iterationComposite() { return this.#more; }
    set iterationComposite(v) { v = String(v); if (v !== "replace" && v !== "accumulate") return; this.#more = v; if (this._animation) this._animation._changed("timing"); }
    getKeyframes() {
      const frames = this._frames(), at = spread(frames), sheet = this.#frames === null;
      return frames.map((f, i) => {
        const o = { offset: sheet ? at[i] : f.offset, computedOffset: at[i], easing: f.easing, composite: f.composite };
        for (const [n, v] of f.values) o[camel(n)] = v;
        return o;
      });
    }
    setKeyframes(frames) { this.#frames = readFrames(frames); if (this._animation) this._animation._changed("frames"); }
    _flat() { return this.#frames === null ? null : flat(this.#frames); }
    _own() { return this.#frames !== null; }
    _refresh(t, mix) { this.#t = t; this.#mix = mix; }
  }

  // ------------------------------------------------------------ animations
  class AnimationPlaybackEvent extends Event {
    constructor(type, i) { super(type, i); const v = (x) => (x === undefined || x === null ? null : Number(x)); this.currentTime = v(i && i.currentTime); this.timelineTime = v(i && i.timelineTime); }
  }
  const known = new Map(), live = new Set();
  let news = [];
  const later = () => { const d = Promise.withResolvers(); d.promise.catch(() => {}); d.open = true; return d; };
  const settle = (d, a) => { if (d.open) { d.open = false; d.resolve(a); } };
  const EPS = 1e-6;

  class Animation extends EventTarget {
    #effect = null; #timeline = docTimeline; #start = null; #hold = null; #rate = 1; #nextRate = null; #pending = null; #ready = null; #finished = later(); #before = null; #told = false; #replace = "active"; #auto = false; #here = false;
    constructor(effect = null, timeline = docTimeline) {
      super();
      this.id = "";
      if (effect === INSIDE) return;
      if (effect !== null && !(effect instanceof AnimationEffect)) throw new TypeError("Animation: the effect must be an effect or null");
      if (timeline !== null && !(timeline instanceof AnimationTimeline)) throw new TypeError("Animation: the timeline must be a timeline or null");
      this._id = nat.anim("new"); this._kind = "script";
      known.set(this._id, new WeakRef(this));
      this.#timeline = timeline;
      this.effect = effect;
    }
    // One that the style sheet has begun.
    _adopt(id) {
      const g = nat.anim("get", id);
      this._id = id; this._kind = g[1]; this._name = g[2]; this.#here = true;
      const [node, part] = nat.anim("owner", g[0]);
      this._owner = node < 0 ? null : wrap(node); this._part = part || null;
      this.#effect = new KeyframeEffect(INSIDE, [this._owner, this._part, PLAIN, "replace"]);
      this.#effect._animation = this;
      known.set(id, new WeakRef(this));
      this._pull();
      return this;
    }
    // The style may have paused it, changed it or taken it away.
    _pull() {
      if (this._kind === "script" || !this.#here) return;
      const g = nat.anim("get", this._id);
      if (g === null) { this.#here = false; this.#gone(); return; }
      if (!g[16]) {
        this.#start = g[3]; this.#hold = g[4]; this.#rate = g[5];
        if (g[15] && !this.#pending) { this.#pending = "play"; if (!this.#ready || !this.#ready.open) this.#ready = later(); }
        if (!g[15] && this.#pending) { this.#pending = null; settle(this.#ready, this); }
        if (this.#pending || this.#start !== null) live.add(this);
      }
      if (this.#effect && !g[17]) this.#effect._refresh({ delay: g[6], endDelay: g[7], duration: g[8], iterations: g[9], iterationStart: g[10], direction: g[11], fill: g[12], easing: g[13] }, g[14]);
      if (!g[16] && this.#start !== null && this.#hold === null) {
        const t = this.#time(true), end = this.#end;
        if (this.#rate > 0 && t >= end) this.#hold = end; else if (this.#rate < 0 && t <= 0) this.#hold = 0;
      }
    }
    #gone() {
      if (this.#start === null && this.#hold === null) return;
      const at = this.#timeline ? this.#timeline.currentTime : null;
      this.#reset();
      this.#finished.open && (this.#finished.open = false, this.#finished.reject(new DOMException("The animation was cancelled", "AbortError")));
      this.#finished = later();
      news.push([this, "cancel", null, at]);
      this.#hold = this.#start = null;
      live.delete(this);
    }
    // Hand it to the engine.
    _push(play) {
      const e = this.#effect, node = e ? e._node() : -1;
      const idle = this.#start === null && this.#hold === null;
      if (node < 0 || idle || this.#replace === "removed") {
        if (this.#here) { nat.anim("drop", this._id); this.#here = false; }
        return;
      }
      const t = e._timing();
      const start = this.#start === null || !this.#timeline ? null : this.#start + this.#timeline._from();
      const hold = this.#hold !== null ? this.#hold : start === null ? 0 : null;
      nat.anim("set", this._id, node, [start === null ? NaN : start, hold === null ? NaN : hold, this.#rate], asNumbers(t), t.easing, e.composite, e.iterationComposite === "accumulate", play ? 1 : 0);
      this.#here = true;
      const f = e._flat();
      if (f !== null && f !== this._last) { nat.anim("setFrames", this._id, f); this._last = f; }
    }
    _changed(what) {
      this._last = what === "frames" || what === "target" ? undefined : this._last;
      if (what === "target" && this.#here && this._kind !== "script") nat.anim("drop", this._id);
      this.#update(false, false);
      this._push(false);
    }
    get #end() { return this.#effect ? endOf(this.#effect._timing()) : 0; }
    get #newRate() { return this.#nextRate !== null ? this.#nextRate : this.#rate; }
    #time(plain) {
      if (this.#hold !== null && !plain) return this.#hold;
      const now = this.#timeline ? this.#timeline.currentTime : null;
      if (now === null || this.#start === null) return null;
      return (now - this.#start) * this.#rate;
    }
    get effect() { return this.#effect; }
    set effect(e) {
      if (e !== null && !(e instanceof AnimationEffect)) throw new TypeError("The effect must be an effect or null");
      this._pull();
      if (e === this.#effect) return;
      if (this.#effect) this.#effect._animation = null;
      if (e && e._animation) e._animation.effect = null;
      if (e) e._animation = this;
      this.#effect = e; this._last = undefined;
      this.#update(false, false); this._push(false);
    }
    get timeline() { return this.#timeline; }
    set timeline(t) {
      if (t === this.#timeline) return;
      const at = this.#time();
      this.#timeline = t;
      if (this.#start !== null) this.#hold = null; else if (at !== null) this.#hold = at;
      this.#update(false, false); this._push(true);
    }
    get startTime() { this._pull(); return this.#start; }
    set startTime(v) {
      this._pull(); this._touched = true;
      v = v === null || v === undefined ? null : real(v, "startTime");
      const now = this.#timeline ? this.#timeline.currentTime : null;
      if (now === null && v !== null) this.#hold = null;
      const was = this.#time();
      this.#settleRate();
      this.#start = v;
      if (v !== null) { if (this.#rate !== 0) this.#hold = null; } else this.#hold = was;
      if (this.#pending) { this.#pending = null; settle(this.#ready, this); }
      this.#update(true, false); this._push(true);
    }
    get currentTime() { this._pull(); return this.#time(); }
    set currentTime(v) {
      this._pull(); this._touched = true;
      if (v === null || v === undefined) { if (this.#time() !== null) throw new TypeError("The current time can't be taken away"); return; }
      this.#seek(real(v, "currentTime"));
      if (this.#pending === "pause") { this.#hold = Number(v); this.#settleRate(); this.#start = null; this.#pending = null; settle(this.#ready, this); }
      this.#update(true, false); this._push(true);
    }
    #seek(v) {
      const now = this.#timeline ? this.#timeline.currentTime : null;
      if (this.#hold !== null || this.#start === null || now === null || this.#rate === 0) this.#hold = v;
      else this.#start = now - v / this.#rate;
      if (now === null) this.#start = null;
      this.#before = null;
    }
    get playbackRate() { return this.#rate; }
    set playbackRate(v) {
      this._pull(); this._touched = true;
      v = real(v, "playbackRate");
      this.#nextRate = null;
      const was = this.#time();
      this.#rate = v;
      if (was !== null) this.#seek(was);
      this.#update(true, false); this._push(true);
    }
    get playState() {
      this._pull();
      const t = this.#time();
      if (t === null && this.#start === null && !this.#pending) return "idle";
      if (this.#pending === "pause" || (this.#start === null && this.#pending !== "play")) return "paused";
      const r = this.#newRate;
      if (t !== null && ((r > 0 && t >= this.#end) || (r < 0 && t <= 0))) return "finished";
      return "running";
    }
    get pending() { this._pull(); return this.#pending !== null; }
    get replaceState() { return this.#replace; }
    get ready() { this._pull(); if (!this.#ready) { this.#ready = later(); if (!this.#pending) settle(this.#ready, this); } return this.#ready.promise; }
    get finished() { this._pull(); return this.#finished.promise; }
    #settleRate() { if (this.#nextRate !== null) { this.#rate = this.#nextRate; this.#nextRate = null; } }
    // Whether it has come to its end, and what goes with that.
    #update(seeked, sync) {
      const plain = seeked ? this.#time() : this.#time(true), end = this.#end;
      if (plain !== null && this.#start !== null && !this.#pending) {
        const past = this.#before;
        if (this.#rate > 0 && plain >= end) this.#hold = seeked ? plain : past === null ? end : Math.max(past, end);
        else if (this.#rate < 0 && plain <= 0) this.#hold = seeked ? plain : past === null ? 0 : Math.min(past, 0);
        else if (this.#rate !== 0) {
          if (seeked && this.#hold !== null) this.#start = this.#timeline.currentTime - this.#hold / this.#rate;
          this.#hold = null;
        }
      }
      this.#before = this.#time();
      const t = this.#before, over = t !== null && !this.#pending && this.#start !== null && ((this.#rate > 0 && t >= end) || (this.#rate < 0 && t <= 0));
      if (over && this.#finished.open && !this.#told) {
        if (sync) this.#tellFinish(); else {
          this.#told = true;
          microtask(() => { this.#told = false; if (this.playState === "finished") this.#tellFinish(); });
        }
      }
      if (!over && !this.#finished.open) this.#finished = later();
      if (over && !this.#pending) live.delete(this); else if (this.#pending || (this.#start !== null && this.#rate !== 0)) live.add(this); else live.delete(this);
    }
    #tellFinish() {
      if (!this.#finished.open) return;
      settle(this.#finished, this);
      news.push([this, "finish", this.currentTime, this.#timeline ? this.#timeline.currentTime : null]);
    }
    play() { this._pull(); this.#play(true); this._push(true); }
    #play(rewind) {
      const stops = this.#pending === "pause";
      let ready = false, seek = null;
      const r = this.#newRate, t = this.#time(), end = this.#end;
      if (rewind) {
        if (r >= 0 && (t === null || t < 0 || t >= end)) seek = 0;
        else if (r < 0 && (t === null || t <= 0 || t > end)) { if (end === Infinity) fail("InvalidStateError", "An animation without an end can't be played backwards"); seek = end; }
        else if (r === 0 && t === null) seek = 0;
      } else if (t === null) seek = r < 0 ? end : 0;
      if (seek !== null) { this.#start = null; this.#hold = seek; }
      if (this.#hold !== null) this.#start = null;
      if (this.#pending) { this.#pending = null; ready = true; }
      if (this.#hold === null && seek === null && !stops && this.#nextRate === null) return;
      if (!ready || !this.#ready || !this.#ready.open) this.#ready = later();
      this.#pending = "play";
      live.add(this);
      this.#update(false, false);
    }
    pause() {
      this._pull();
      if (this.#pending === "pause" || this.playState === "paused") return;
      const r = this.#newRate, t = this.#time();
      if (t === null) {
        if (r >= 0) this.#hold = 0; else { if (this.#end === Infinity) fail("InvalidStateError", "An animation without an end can't be played backwards"); this.#hold = this.#end; }
      }
      if (this.#pending !== "play" || !this.#ready || !this.#ready.open) this.#ready = later();
      this.#pending = "pause";
      live.add(this);
      this.#update(false, false); this._push(true);
    }
    reverse() {
      this._pull();
      if (!this.#timeline || this.#timeline.currentTime === null) fail("InvalidStateError", "The animation has no clock");
      const was = this.#nextRate;
      this.#nextRate = -this.#newRate;
      try { this.#play(true); } catch (e) { this.#nextRate = was; throw e; }
      this._push(true);
    }
    updatePlaybackRate(v) {
      this._pull();
      v = real(v, "playbackRate");
      const state = this.playState;
      this.#nextRate = v;
      if (this.#pending) return;
      if (state === "idle" || state === "paused") this.#settleRate();
      else if (state === "finished") {
        const t = this.#time(true) === null ? this.#time() : this.#time(true);
        this.#start = v === 0 ? this.#timeline.currentTime : this.#timeline.currentTime - t / v;
        this.#settleRate();
        this.#update(false, false);
      } else this.#play(false);
      this._push(true);
    }
    finish() {
      this._pull();
      const r = this.#newRate, end = this.#end;
      if (r === 0) fail("InvalidStateError", "An animation that stands still has no end");
      if (r > 0 && end === Infinity) fail("InvalidStateError", "The animation has no end");
      this.#settleRate();
      const to = r > 0 ? end : 0;
      this.#seek(to);
      const now = this.#timeline ? this.#timeline.currentTime : null;
      if (this.#start === null && now !== null) this.#start = now - to / this.#rate;
      if (this.#pending === "pause" && this.#start !== null) { this.#hold = null; this.#pending = null; settle(this.#ready, this); }
      if (this.#pending === "play" && this.#start !== null) { this.#pending = null; settle(this.#ready, this); }
      this.#update(true, true); this._push(true);
    }
    #reset() {
      if (this.#pending) {
        this.#pending = null; this.#settleRate();
        if (this.#ready && this.#ready.open) { this.#ready.open = false; this.#ready.reject(new DOMException("The animation was cancelled", "AbortError")); }
        this.#ready = later(); settle(this.#ready, this);
      }
    }
    cancel() {
      this._pull(); this._touched = true;
      if (this.playState !== "idle") {
        this.#reset();
        if (this.#finished.open) { this.#finished.open = false; this.#finished.reject(new DOMException("The animation was cancelled", "AbortError")); }
        this.#finished = later();
        news.push([this, "cancel", null, this.#timeline ? this.#timeline.currentTime : null]);
      }
      this.#hold = this.#start = null; this.#before = null;
      live.delete(this);
      if (this._kind !== "script" && this.#here) nat.anim("cancel", this._id);
      this._push(true);
    }
    persist() { if (this.#replace === "removed") { this.#replace = "persisted"; this._push(true); } else this.#replace = "persisted"; }
    commitStyles() {
      const e = this.#effect, el = e && e.target;
      if (!el || !(el.style) || e.pseudoElement) fail("NoModificationAllowedError", "Only styles of elements can be kept");
      if (!nat.rect(el[ID])) fail("InvalidStateError", "The element isn't shown");
      const all = new Set(e._frames().flatMap((f) => f.values.map((v) => v[0])));
      const own = this.#replace === "removed";
      if (own) { this.#replace = "active"; this._push(false); }
      const values = [...all].flatMap((n) => nat.anim("longhands", n)).map((n) => [n, nat.anim("computed", el[ID], n)]);
      if (own) { this.#replace = "removed"; this._push(false); }
      for (const [n, v] of values) if (v !== null) el.style.setProperty(n, v);
    }
    // A frame is about to be drawn.
    _frame() {
      this._pull();
      const sheet = this._kind !== "script" && !this._touched;
      if (this.#pending && !sheet && this.#timeline && this.#timeline.currentTime !== null) {
        const now = this.#timeline.currentTime;
        if (this.#pending === "play") {
          if (this.#hold !== null) { this.#settleRate(); this.#start = this.#rate === 0 ? now : now - this.#hold / this.#rate; if (this.#rate !== 0) this.#hold = null; }
          else if (this.#start !== null && this.#nextRate !== null) {
            const t = (now - this.#start) * this.#rate;
            this.#settleRate();
            if (this.#rate === 0) { this.#hold = t; this.#start = now; } else this.#start = now - t / this.#rate;
          }
        } else {
          if (this.#start !== null && this.#hold === null) this.#hold = (now - this.#start) * this.#rate;
          this.#settleRate();
          this.#start = null;
        }
        this.#pending = null;
        settle(this.#ready, this);
        this.#update(false, false);
        this._push(true);
        return;
      }
      const was = this.#hold;
      this.#update(false, false);
      if (was !== this.#hold && !sheet) this._push(true);
    }
    _waits() { return this.#pending !== null || !this.#here; }
    _relevant() {
      this._pull();
      const e = this.#effect;
      if (!e || this.#replace === "removed" || e._node() < 0) return false;
      const t = this.#time();
      if (t === null) return false;
      const c = e.getComputedTiming(), end = e._timing().delay + c.activeDuration, state = this.playState;
      if (c.progress !== null) return true;
      const before = this.#rate < 0 ? t <= Math.max(0, e._timing().delay) : t < e._timing().delay;
      return (this.#newRate >= 0 && before && state !== "finished") || (this.#newRate < 0 && t >= end && state !== "finished") || (state !== "finished" && t < end && t >= e._timing().delay);
    }
    // Whether it holds its last value for ever, so that a later one can
    // take its place.
    _fills() { return this._kind === "script" && this.#replace === "active" && this.playState === "finished" && this.#effect && this.#effect.target && this.#effect.getComputedTiming().progress !== null; }
    _remove() { this.#replace = "removed"; this._push(true); news.push([this, "remove", this.#time(), this.#timeline ? this.#timeline.currentTime : null]); }
  }
  handlersOf(Animation, ["finish", "cancel", "remove"]);
  // Taking part in an animation of the style's makes it the script's.
  for (const k of ["play", "pause", "reverse", "finish"]) { const f = Animation.prototype[k]; Animation.prototype[k] = { [k]() { this._touched = true; return f.call(this); } }[k]; }
  Animation.prototype.updatePlaybackRate = ((f) => ({ updatePlaybackRate(v) { this._touched = true; return f.call(this, v); } }).updatePlaybackRate)(Object.getOwnPropertyDescriptor(Animation.prototype, "updatePlaybackRate").value);
  class CSSAnimation extends Animation { constructor(key) { if (key !== INSIDE) throw new TypeError("Illegal constructor"); super(INSIDE); } get animationName() { return this._name; } }
  class CSSTransition extends Animation { constructor(key) { if (key !== INSIDE) throw new TypeError("Illegal constructor"); super(INSIDE); } get transitionProperty() { return this._name; } }
  listed(AnimationTimeline, DocumentTimeline, AnimationEffect, KeyframeEffect, Animation, CSSAnimation, CSSTransition);
  for (const [c, n] of [[AnimationTimeline, "AnimationTimeline"], [DocumentTimeline, "DocumentTimeline"], [AnimationEffect, "AnimationEffect"], [KeyframeEffect, "KeyframeEffect"], [Animation, "Animation"], [CSSAnimation, "CSSAnimation"], [CSSTransition, "CSSTransition"], [AnimationPlaybackEvent, "AnimationPlaybackEvent"]]) tag(c, n);

  const object = (id) => {
    const old = known.get(id) && known.get(id).deref();
    if (old) return old;
    const g = nat.anim("get", id);
    if (!g || g[1] === "script") return null;
    return new (g[1] === "css" ? CSSAnimation : CSSTransition)(INSIDE)._adopt(id);
  };
  const all = (node, deep) => { nat.anim("flush"); return nat.anim("list", node, !!deep).map(object).filter((a) => a && a._relevant()); };
  put(Element.prototype, {
    animate: { animate(frames, o) {
      if (arguments.length < 1) throw new TypeError("animate: keyframes are needed");
      const e = new KeyframeEffect(this, frames, o), line = o !== null && typeof o === "object" && o.timeline !== undefined ? o.timeline : docTimeline;
      const a = new Animation(e, line);
      if (o !== null && typeof o === "object" && o.id !== undefined) a.id = String(o.id);
      a.play();
      return a;
    } }.animate,
    getAnimations: { getAnimations(o) { const part = o && o.pseudoElement ? pseudo(o.pseudoElement) : null; if (part) { nat.anim("flush"); const n = nat.anim("node", this[ID], part); return n < 0 ? [] : all(n, false); } return all(this[ID], o && o.subtree); } }.getAnimations,
  });
  put(Document.prototype, { getAnimations: { getAnimations() { return this === document ? all(-1, true) : []; } }.getAnimations });
  Object.defineProperty(Document.prototype, "timeline", { get() { return this === document ? docTimeline : new DocumentTimeline(); }, configurable: true, enumerable: true });

  // --------------------------------------------------------------- frames
  let calls = [], number = 0;
  const requestAnimationFrame = { requestAnimationFrame(f) { if (typeof f !== "function") throw new TypeError("requestAnimationFrame: a function is needed"); calls.push([++number, f]); return number; } }.requestAnimationFrame;
  const cancelAnimationFrame = { cancelAnimationFrame(n) { const c = calls.find((c) => c[0] === Number(n)); if (c) c[1] = null; if (running) for (const r of running) if (r[0] === Number(n)) r[1] = null; } }.cancelAnimationFrame;
  let running = null;
  const guarded = (f) => { try { f(); } catch (e) { reportError(e); } };
  // Animations whose end stays are taken away once others cover them.
  function replace() {
    const by = new Map();
    for (const r of known.values()) { const a = r.deref(); if (a && a._fills()) { const n = a.effect._node(); by.has(n) ? by.get(n).push(a) : by.set(n, [a]); } }
    for (const l of by.values()) {
      if (l.length < 2) continue;
      l.sort((a, b) => a._id - b._id);
      const covered = new Set();
      for (const a of l.reverse()) {
        const own = a.effect._frames().flatMap((f) => f.values.map((v) => v[0]));
        if (own.length && own.every((n) => covered.has(n))) a._remove();
        for (const n of own) covered.add(n);
      }
    }
    for (const [id, r] of known) if (!r.deref()) known.delete(id);
  }
  // `notes`: what happened to the style's animations, four values each.
  function frame(now, notes) {
    for (const a of [...live]) guarded(() => a._frame());
    replace();
    const events = [];
    for (let i = 0; i < notes.length; i += 5) {
      const [node, kind, name, elapsed, id] = notes.slice(i, i + 5), [owner, part] = nat.anim("owner", node);
      const o = known.get(id) && known.get(id).deref();
      if (o) o._pull();
      if (owner < 0) continue;
      const init = { bubbles: true, cancelable: false, elapsedTime: elapsed, pseudoElement: part || "" };
      const cls = kind.startsWith("animation") ? page.events.AnimationEvent : page.events.TransitionEvent;
      init[kind.startsWith("animation") ? "animationName" : "propertyName"] = name;
      events.push([wrap(owner), kind, init, cls]);
    }
    for (const [on, kind, init, cls] of events) { guarded(() => dispatchEvent(on, new cls(kind, init))); nat.drain(); }
    const own = news; news = [];
    own.sort((a, b) => (a[3] ?? -1) - (b[3] ?? -1));
    for (const [a, kind, at, line] of own) { guarded(() => dispatchEvent(a, new AnimationPlaybackEvent(kind, { currentTime: at, timelineTime: line }))); nat.drain(); }
    // A page that isn't shown isn't drawn.
    if (nat.env("away")) return;
    running = calls; calls = [];
    for (const c of running) { if (c[1]) guarded(() => c[1](now)); nat.drain(); }
    running = null;
  }
  // What the next frame is wanted for: 1 for `requestAnimationFrame`, 2 for
  // word about animations, 4 for those that only go on, as the engine knows.
  const wants = () => (calls.length > 0 ? 1 : 0) | (news.length > 0 || [...live].some((a) => a._waits()) ? 2 : 0) | (live.size > 0 ? 4 : 0);

  return { frame, wants, api: { Animation, CSSAnimation, CSSTransition, AnimationEffect, KeyframeEffect, AnimationTimeline, DocumentTimeline, AnimationPlaybackEvent }, requestAnimationFrame, cancelAnimationFrame };
};
