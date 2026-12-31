// CoGgg's web API for page scripts (2.0). Built on the __c_* natives,
// which read and change CoGgg's own document tree. Nothing here reaches
// files or the network.
(function () {
  "use strict";
  const G = globalThis;
  const nat = {};
  // What the language itself has.
  const usual = new Set(Object.getOwnPropertyNames(G).filter((k) => !k.startsWith("__c_")));
  for (const k of ["nodeType", "tag", "parent", "children", "text", "doctype", "setText", "getAttr",
    "setAttr", "removeAttr", "attrNames", "create", "createText", "insert", "detach", "clone", "content",
    "qs", "qsa", "matches", "byId", "innerHTML", "setInnerHTML", "insertHTML", "docIds", "rect", "rects",
    "env", "out", "fetch", "scrollTop", "setScrollTop", "computed", "style", "supports", "store", "scrollRange", "stuck", "holder", "hits", "scrolledIn", "scrollLeft", "setScrollLeft", "scrollAcross", "near", "runNext",
    "abort", "encode", "decode", "encoding", "latin", "fromLatin", "random", "digest", "hmac",
    "object", "isObject", "dropObject", "url", "urlSet", "form", "formText", "newDoc", "media", "innerText", "at", "open", "validity", "setError", "mixed", "switched", "number", "sheetOff", "draw", "ink", "handlers", "ask", "unique", "load", "runText", "drain", "key", "unkey", "db", "window", "gl", "glx", "film", "worlds", "anim", "shadow", "rootIn", "hostOf", "slotOf", "top", "attached", "components", "full", "files", "pick", "allowed", "space", "editing", "caretBox", "textBoxes", "caretAt", "caretStep", "wordAt"]) {
    nat[k] = G["__c_" + k];
    delete G["__c_" + k];
  }
  // Pages put things of their own in place of `Promise` and its methods.
  const { then } = Promise.prototype, { apply } = Reflect;
  const settled = Object.defineProperty(Promise.resolve(), "constructor", { value: undefined });
  const microtask = (f) => { apply(then, settled, [() => { try { f(); } catch (e) { reportError(e); } }]); };
  const { __c_streams: makeStreams, __c_net: makeNet, __c_xpath: makeXPath, __c_more: makeMore, __c_dom: makeDom, __c_standards: makeStandards, __c_motion: makeMotion, __c_canvas: makeCanvas, __c_workers: makeWorkers, __c_idb: makeIdb, __c_windows: makeWindows, __c_service: makeService, __c_webgl: makeWebGL, __c_extension: makeExtension, __c_shadowed: makeShadow, __c_films: makeMedia, __c_captions: makeCaptions, __c_pieces: makePieces, __c_edit: makeEdit, __c_measure: makeMeasure, __c_credentials: makeCredentials, __c_webaudio: makeWebAudio, __c_webrtc: makeCalls, __c_svg: makeSvg } = G;
  for (const k of ["streams", "net", "xpath", "more", "dom", "standards", "motion", "canvas", "workers", "idb", "windows", "service", "webgl", "extension", "shadowed", "films", "captions", "pieces", "edit", "measure", "credentials", "webaudio", "webrtc", "svg"]) delete G["__c_" + k];
  // Counts changes to the tree, for lists that follow it.
  let version = 0, onChange = null, stirring = false;
  // Ranges stay where they are while the tree changes around them: whoever
  // looks after them is told before anything goes and after it came.
  let track = null;
  const tracked = {
    detach: (id) => { const p = nat.parent(id); if (p >= 0) track.leaves(p, id, nat.children(p).indexOf(id)); },
    setInnerHTML: (id) => { for (const c of nat.children(id)) track.leaves(id, c, 0); },
    setText: (id) => { if (nat.nodeType(id) === 1) tracked.setInnerHTML(id); },
  };
  // Extensions have scripts beside those of the page, in worlds of their own:
  // the tree is the same, but not the objects for it. `crossing`: there are
  // such worlds; `apart`: this is one. What happens here is told to the
  // others, and the other way round.
  let crossing = false, apart = false, turn = 0;
  const fresh = () => { const t = nat.worlds("turn"); if (t !== turn) { turn = t; version++; } };
  for (const k of ["setAttr", "removeAttr", "insert", "detach", "setInnerHTML", "setText", "insertHTML"]) {
    const f = nat[k];
    nat[k] = (a, b, c) => { version++; if (stirring && (k !== "setAttr" || /^(slot|name)$/i.test(b))) stir(); if (onChange) onChange(); if ((k === "setAttr" && /^on/i.test(b)) || (/HTML/.test(k) && /\son\w+\s*=/i.test(k === "setInnerHTML" ? b : c))) unread = true; return f(a, b, c); };
    if (tracked[k]) { const g = nat[k]; nat[k] = (a, b, c) => { if (track) tracked[k](a); return g(a, b, c); }; }
  }
  // A <script> put into the page runs at once.
  {
    const insert = nat.insert;
    nat.insert = (p, c, r) => { if (loose.size) settle(c); if (track) tracked.detach(c); const ran = insert(p, c, r); if (track) track.came(p, nat.children(p).indexOf(c)); if (ran) runInserted(); };
  }
  function runInserted() {
    for (;;) {
      try { if (nat.runNext() === null) return; } catch (e) { reportError(e); }
    }
  }
  const ID = Symbol("coggg.node");
  // The element the mouse is over, the one that keeps it to itself while a
  // button is down, and whether `pointerdown` wants no mouse events.
  let under = null, held = null, silent = false;
  const MOUSE = { pointerId: 1, pointerType: "mouse", isPrimary: true };
  const release = () => { const el = held; held = null; if (el) dispatchEvent(el, new PointerEvent("lostpointercapture", { bubbles: true, ...MOUSE })); };
  const wrappers = new Map();
  // Canvases that were never put into the page: some pages make one for each
  // picture they draw. They go when nobody holds them any more.
  const loose = new Map();
  const lost = new FinalizationRegistry((id) => { if (!loose.get(id)?.deref()) loose.delete(id); });
  const settle = (id) => { const w = loose.get(id)?.deref(); if (w) wrappers.set(id, w); loose.delete(id); };
  const out = (kind, v, flag) => nat.out(kind, v === undefined ? "" : v, !!flag);
  // A node of another page (one in a frame, or the one around): what it is
  // like, for a page that it comes to.
  const ABROAD = Symbol.for("coggg.abroad");
  const isAbroad = (n) => n !== null && typeof n === "object" && n[ID] === undefined && typeof n[ABROAD] === "function";
  // Make it a node of this page and return its number. With `stay` it stays
  // where it is and this is a copy; or else the very object comes along.
  const bring = (n, stay) => {
    const d = n[ABROAD](stay);
    let id;
    if (d.type === 1 || d.type === 11) {
      id = nat.create(d.type === 11 ? "coggg-fragment" : d.tag);
      if (d.space && d.space !== HTML_NS) { namespaces.set(id, d.space); nat.space(id, spaceNumber(d.space)); }
      for (const [k, v] of d.attributes) nat.setAttr(id, k, v);
      for (const c of d.children) nat.insert(id, bring(c, stay), -1);
    } else id = nat.createText(d.text, d.type === 8);
    if (!stay) {
      Object.setPrototypeOf(n, Object.getPrototypeOf(wrap(id)));
      Object.defineProperty(n, ID, { value: id });
      wrappers.set(id, n);
      if (d.heard) { listeners.set(id, d.heard); for (const t of Object.keys(d.heard)) interest.add(t); }
    }
    return id;
  };
  const idOf = (n) => {
    if (n === null || n === undefined || n[ID] === undefined) throw new TypeError("Argument is not a Node");
    return n[ID];
  };

  let wrapping = false;
  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = wrappers.get(id);
    if (w || (w = loose.size && loose.get(id)?.deref())) return w;
    const t = nat.nodeType(id);
    if (t === 9) { if (id === 0) return document; w = new Document(id); wrappers.set(id, w); return w; }
    if (t === 1) {
      const tag = nat.tag(id);
      if (tag === "coggg-fragment") return nat.hostOf(id) < 0 ? fragmentOf(id) : shadowRootOf(id);
      const C = isSvg(id, tag) ? svgByTag.get(tag) || SVGElement : byTag.get(tag) || (tag && tag.includes("-") ? HTMLElement : HTMLUnknownElement);
      w = new C(id);
      if (C === HTMLCanvasElement && nat.parent(id) < 0) { loose.set(id, new WeakRef(w)); lost.register(w, id); return w; }
      wrappers.set(id, w);
    } else if (t === 3 || t === 8) { wrapping = true; w = t === 3 ? new Text(id) : new Comment(id); wrapping = false; }
    else w = t === 10 ? new DocumentType(id) : new Node(id);
    wrappers.set(id, w);
    return w;
  }
  const onPage = (n) => nat.attached(n[ID]);
  // Components (shadow.js), once they are there.
  let shadow = null;
  // A frame without an address has loaded as soon as it is in the page.
  function framesIn(id) {
    for (const i of nat.tag(id) === "iframe" ? [id] : nat.qsa(id, "iframe")) {
      const src = nat.getAttr(i, "src");
      if ((src && src !== "about:blank") || nat.getAttr(i, "srcdoc") !== null || !onPage(wrap(i))) continue;
      nat.db("window-told", i);
      dispatchEvent(wrap(i), new Event("load"));
    }
  }
  // Elements were put into or taken out of the tree at or below `id`.
  // `again`: from somewhere else in it.
  function moved(id, inserted, again) {
    if (inserted && nat.nodeType(id) === 1 && nat.env("framed")) framesIn(id);
    shadow.moved(id, inserted, again);
  }

  class NodeList extends Array {
    static get [Symbol.species]() { return Array; }
    item(i) { return this[i] || null; }
    get [Symbol.toStringTag]() { return "NodeList"; }
  }
  class HTMLCollection extends NodeList {
    namedItem(n) { return this.find((e) => e.id === n || e.getAttribute("name") === n) || null; }
    get [Symbol.toStringTag]() { return "HTMLCollection"; }
  }
  class NamedNodeMap extends NodeList {
    getNamedItem(n) { return this._el.getAttributeNode(n); }
    getNamedItemNS(ns, n) { return this.getNamedItem(n); }
    setNamedItem(x) { return this._el.setAttributeNode(x); }
    removeNamedItem(n) { const x = this.getNamedItem(n); this._el.removeAttribute(n); return x; }
    namedItem(n) { return /^[\w:.-]+$/.test(n) ? this.getNamedItem(n) : null; }
    get [Symbol.toStringTag]() { return "NamedNodeMap"; }
  }
  const fill = (a, ids) => { for (let i = 0; i < ids.length; i++) a[i] = wrap(ids[i]); return a; };
  const list = (ids) => fill(new NodeList(), ids);
  const elements = (ids) => fill(new HTMLCollection(), ids);
  // A list that is always as the tree is: `while (list.length) …` ends.
  const live = (target, items, put) => {
    let seen = -1;
    const now = () => {
      if (crossing) fresh();
      if (seen === version) return;
      const found = items();
      seen = version;
      for (let i = 0; i < found.length; i++) target[i] = found[i];
      target.length = found.length;
    };
    return new Proxy(target, {
      get(t, p) {
        now();
        const v = t[p];
        if (typeof v === "function") return v.bind(t);
        return v === undefined && typeof p === "string" && t.namedItem ? t.namedItem(p) || undefined : v;
      },
      has(t, p) { now(); return p in t; },
      ownKeys(t) { now(); return Reflect.ownKeys(t); },
      getOwnPropertyDescriptor(t, p) { now(); return Reflect.getOwnPropertyDescriptor(t, p); },
      set(t, p, v) { if (put && typeof p === "string") put(p, v); return true; },
    });
  };
  const liveNodes = (ids) => live(new NodeList(), () => ids().map(wrap));
  const liveElements = (ids) => live(new HTMLCollection(), () => ids().map(wrap));
  // One such list per node and kind.
  const lists = [new WeakMap(), new WeakMap(), new WeakMap(), new WeakMap()];
  const keep = (kind, node, make) => {
    let l = lists[kind].get(node);
    if (!l) lists[kind].set(node, (l = make()));
    return l;
  };
  const elementsIn = (id) => nat.children(id).filter((c) => nat.nodeType(c) === 1);

  // How many documents there are besides the page, and the names of those
  // elements that were read from XML.
  let others = 0;
  const xmlNames = new Map();
  // Elements in the SVG and MathML namespaces: those made with one are here,
  // and the tree knows the ones the parser puts there.
  const SVG_NS = "http://www.w3.org/2000/svg", MATH_NS = "http://www.w3.org/1998/Math/MathML", HTML_NS = "http://www.w3.org/1999/xhtml";
  const namespaces = new Map();
  // The parser writes all names small; SVG has some with capitals.
  const SVG_NAMES = new Map("altGlyph altGlyphDef altGlyphItem animateColor animateMotion animateTransform clipPath feBlend feColorMatrix feComponentTransfer feComposite feConvolveMatrix feDiffuseLighting feDisplacementMap feDistantLight feDropShadow feFlood feFuncA feFuncB feFuncG feFuncR feGaussianBlur feImage feMerge feMergeNode feMorphology feOffset fePointLight feSpecularLighting feSpotLight feTile feTurbulence foreignObject glyphRef linearGradient radialGradient textPath".split(" ").map((n) => [n.toLowerCase(), n]));
  const spaceNumber = (ns) => (ns === SVG_NS ? 1 : ns === MATH_NS ? 2 : 0);
  // The namespace an element read from XML says it is in.
  const spaceOf = (el) => {
    const key = el.prefix ? "xmlns:" + el.prefix : "xmlns";
    for (let e = el; e; e = e.parentElement) { const v = nat.getAttr(e[ID], key); if (v !== null) return v || null; }
    return null;
  };
  const isSvg = (id, tag) => {
    if (namespaces.has(id)) return namespaces.get(id) === SVG_NS;
    return tag !== null && nat.space(id) === 1;
  };

  // ---------------------------------------------------------------- events
  const nodeListeners = new Map(), otherListeners = new WeakMap();
  const store = (k) => (typeof k === "object" || typeof k === "function" ? otherListeners : nodeListeners);
  // node id (or "w" for window, or another object) -> {type: [{fn, capture, once}]}
  const listeners = { get: (k) => store(k).get(k), set: (k, v) => { store(k).set(k, v); } };
  let listenerCount = 0;
  // Kinds of events that something in the page waits for. Those written in
  // the page as attributes are looked for when first asked.
  const interest = new Set();
  // Those that scripts in other worlds wait for, and those of these.
  const foreign = new Set(), own = new Set();
  const wait = (type) => { interest.add(type); own.add(type); if (crossing) nat.worlds("interest", type); if (type === "storage") soon(hearStorage); };
  let unread = true;
  // Listeners of nodes are kept by number, those of other objects by object.
  const keyOf = (t) => {
    if (t === G || t === undefined || t === null) return "w";
    const id = t[ID];
    return id !== undefined ? id : t[HEARING] === hearing ? "w" : t;
  };
  // Pages of one site can use each other. A node or window says here which
  // page keeps its listeners, and events are known by the name of their kind,
  // since each page has classes of its own.
  const HEARING = Symbol.for("coggg.hearing"), KIND = Symbol.for("coggg.event");
  const hearing = { add: null, remove: null, tell: null };
  const elsewhere = (t) => {
    if (t === G || t === undefined || t === null || t[ID] !== undefined) return null;
    const h = t[HEARING];
    return h === undefined || h === hearing ? null : h;
  };
  const isEvent = (e) => e instanceof Event || (e !== null && typeof e === "object" && typeof e[KIND] === "string");

  class Event {
    constructor(type, init) {
      init = init || {};
      this.type = String(type);
      this.bubbles = !!init.bubbles;
      this.cancelable = !!init.cancelable;
      this.composed = !!init.composed;
      this.defaultPrevented = false;
      this.target = null;
      this.currentTarget = null;
      this.eventPhase = 0;
      this.timeStamp = nat.env("now");
      this.isTrusted = false;
      this._stop = false;
      this._stopNow = false;
    }
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this._stop = true; }
    stopImmediatePropagation() { this._stop = true; this._stopNow = true; }
    composedPath() { return this._way ? shadow.composedPath(this) : this.eventPhase === 0 ? [] : [...this._path]; }
    get srcElement() { return this.target; }
    get cancelBubble() { return this._stop; }
    set cancelBubble(v) { if (v) this._stop = true; }
    initEvent(t, bubbles, cancelable) { if (!arguments.length) throw new TypeError("initEvent: a type is needed"); if (this.eventPhase !== 0) return; this._begun = true; this._stop = this._stopNow = false; this.defaultPrevented = false; this.isTrusted = false; this.target = null; this.type = String(t); this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
    initUIEvent(t, b, c, view, detail) { this.initEvent(t, b, c); this.detail = detail || 0; }
    initMouseEvent(t, b, c, view, detail) { this.initUIEvent(t, b, c, view, detail); }
    initCustomEvent(t, b, c, detail) { this.initEvent(t, b, c); this.detail = detail === undefined ? null : detail; }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
  }
  for (const [k, v] of Object.entries({ NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 })) { Event[k] = v; Event.prototype[k] = v; }
  class CustomEvent extends Event { constructor(t, i) { super(t, i); this.detail = i && "detail" in i ? i.detail : null; } }
  class UIEvent extends Event { constructor(t, i) { super(t, i); this.view = (i && i.view) || null; this.detail = (i && i.detail) || 0; } }
  class MouseEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.clientX = i.clientX || 0; this.clientY = i.clientY || 0;
      this.pageX = this.clientX + (nat.env("scrollX") || 0); this.pageY = this.clientY + (nat.env("scrollY") || 0);
      this.button = i.button || 0; this.buttons = i.buttons || 0;
      this.shiftKey = !!i.shiftKey; this.ctrlKey = !!i.ctrlKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
      this.relatedTarget = i.relatedTarget || null;
      if (i.movementX || i.movementY) { Object.defineProperty(this, "_mx", { value: i.movementX }); Object.defineProperty(this, "_my", { value: i.movementY }); }
    }
  }
  class PointerEvent extends MouseEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.pointerId = i.pointerId ?? 0; this.pointerType = i.pointerType || ""; this.isPrimary = !!i.isPrimary;
      this.width = i.width ?? 1; this.height = i.height ?? 1; this.pressure = i.pressure || 0; this.tangentialPressure = i.tangentialPressure || 0; this.tiltX = i.tiltX || 0; this.tiltY = i.tiltY || 0; this.twist = i.twist || 0;
    }
    getCoalescedEvents() { return [this]; }
    getPredictedEvents() { return []; }
  }
  const KEY_CODES = { Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Pause: 19, CapsLock: 20, Escape: 27, " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Insert: 45, Delete: 46, Meta: 91,
    Semicolon: 186, Equal: 187, Comma: 188, Minus: 189, Period: 190, Slash: 191, Backquote: 192, BracketLeft: 219, Backslash: 220, BracketRight: 221, Quote: 222 };
  // Where a key usually is, when the keyboard doesn't say.
  const usualPlace = (k) => (/^[a-z]$/i.test(k) ? "Key" + k.toUpperCase() : /^\d$/.test(k) ? "Digit" + k : k === " " ? "Space" : k.length > 1 ? k : "");
  class KeyboardEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.key = i.key || ""; this.code = i.code || ""; this.repeat = !!i.repeat;
      this.shiftKey = !!i.shiftKey; this.ctrlKey = !!i.ctrlKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
      this.keyCode = KEY_CODES[this.key] || (/^F\d+$/.test(this.key) ? 111 + Number(this.key.slice(1)) : /^(Key|Digit).$/.test(this.code) ? this.code.charCodeAt(this.code.length - 1) : KEY_CODES[this.code] || (this.key.length === 1 ? this.key.toUpperCase().charCodeAt(0) : 0));
      if (t === "keypress") { this.charCode = this.key.length === 1 ? this.key.charCodeAt(0) : this.key === "Enter" ? 13 : 0; this.keyCode = this.charCode; }
      else this.charCode = 0;
      for (const k of ["keyCode", "charCode", "which"]) if (i[k] !== undefined) this[k] = i[k];
      this.location = i.location || 0; this.isComposing = !!i.isComposing;
      if (this.which === undefined) this.which = this.keyCode;
    }
    getModifierState(k) { return !!this[{ Shift: "shiftKey", Control: "ctrlKey", Alt: "altKey", Meta: "metaKey" }[k]]; }
  }
  class HashChangeEvent extends Event { constructor(t, i) { super(t, i); this.oldURL = (i && i.oldURL) || ""; this.newURL = (i && i.newURL) || ""; } }
  class PopStateEvent extends Event { constructor(t, i) { super(t, i); this.state = (i && i.state) || null; } }
  class MessageEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.data = i.data; this.origin = i.origin || ""; this.source = i.source || null; this.ports = i.ports || []; } }
  class StorageEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.key = i.key ?? null; this.newValue = i.newValue ?? null; this.oldValue = i.oldValue ?? null; this.url = i.url || ""; this.storageArea = i.storageArea || null; } }
  class InputEvent extends UIEvent {
    #i;
    constructor(t, i) { super(t, i); i = i || {}; this.#i = { data: i.data === undefined || i.data === null ? null : String(i.data), inputType: i.inputType || (t === "input" || t === "beforeinput" ? "insertText" : ""), isComposing: !!i.isComposing, dataTransfer: i.dataTransfer || null, ranges: [...(i.targetRanges || [])] }; }
    get data() { return this.#i.data; }
    get inputType() { return this.#i.inputType; }
    get isComposing() { return this.#i.isComposing; }
    get dataTransfer() { return this.#i.dataTransfer; }
    getTargetRanges() { return [...this.#i.ranges]; }
  }
  class FocusEvent extends UIEvent { constructor(t, i) { super(t, i); this.relatedTarget = (i && i.relatedTarget) || null; } }
  class SubmitEvent extends Event { constructor(t, i) { super(t, i); this.submitter = (i && i.submitter) || null; } }

  class ErrorEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.message = i.message || ""; this.filename = i.filename || ""; this.lineno = i.lineno || 0; this.colno = i.colno || 0; this.error = i.error === undefined ? null : i.error; } }
  class CloseEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.code = i.code || 0; this.reason = i.reason || ""; this.wasClean = !!i.wasClean; } }
  class PromiseRejectionEvent extends Event { constructor(t, i) { super(t, i); this.promise = i.promise; this.reason = i.reason; } }

  // A page whose policy says so makes no scripts out of texts (3.9).
  function forbidEval() {
    const no = () => { throw new EvalError("The site's security policy (CSP) doesn't allow scripts to be made of text"); };
    for (const f of [function () {}, async function () {}, function* () {}, async function* () {}]) {
      const kind = Object.getPrototypeOf(f), was = kind.constructor;
      const made = { [was.name]: function () { no(); } }[was.name];
      Object.defineProperty(made, "prototype", { value: kind, writable: false });
      Object.defineProperty(kind, "constructor", { value: made, writable: false, configurable: true });
      if (G[was.name] === was) Object.defineProperty(G, was.name, { value: made, writable: true, configurable: true });
    }
    Object.defineProperty(G, "eval", { value: { eval(text) { return typeof text === "string" ? no() : text; } }.eval, writable: true, configurable: true });
  }

  const inlineHandlers = new Map(); // "id:code" -> function
  const FunctionOf = Function;
  function inlineHandler(node, type) {
    if (apart || !(node instanceof Element)) return null;
    const code = nat.getAttr(node[ID], "on" + type);
    if (code === null) return null;
    const k = node[ID] + ":" + code;
    let f = inlineHandlers.get(k);
    if (!f) {
      // Where scripts are off only the browser's own run, for films.
      if (nat.env("mute")) return null;
      if (!nat.allowed(code)) f = () => {};
      else try { f = new FunctionOf("event", code); } catch (e) { reportError(e); f = () => {}; }
      inlineHandlers.set(k, f);
    }
    return f;
  }

  // Whether the browser itself is telling an event: then what promises wait
  // for is done after each listener, not at the end.
  let direct = false;
  function heed(fn, target, ev) {
    const outside = direct;
    direct = false;
    try { return fn.call(target, ev); } finally { direct = outside; if (outside) nat.drain(); }
  }
  function invoke(target, ev, capture) {
    const entry = listeners.get(keyOf(target));
    const arr = entry && entry[ev.type];
    ev.currentTarget = target;
    if (arr) {
      // capture === null: the target itself, where every listener runs, those
      // for the way down first.
      const run = capture === null ? arr.filter((l) => l.capture).concat(arr.filter((l) => !l.capture)) : arr.filter((l) => l.capture === capture);
      for (const l of run) {
        if (l.gone) continue;
        if (l.once) target.removeEventListener(ev.type, l.fn, l.capture);
        try {
          const fn = typeof l.fn === "function" ? l.fn : l.fn && l.fn.handleEvent && l.fn.handleEvent.bind(l.fn);
          if (fn) heed(fn, target, ev);
        } catch (e) { reportError(e); }
        if (ev._stopNow) return;
      }
    }
    if (capture !== true) {
      // `in` first: a name that isn't there would be looked for among the
      // named elements of a document or form, through the whole page.
      const on = "on" + ev.type, fn = on in target ? target[on] : undefined;
      if (typeof fn === "function") {
        // `window.onerror` is told in words.
        if (target === G && ev.type === "error" && ev.lineno !== undefined) {
          try { if (fn.call(G, ev.message, ev.filename, ev.lineno, ev.colno, ev.error) === true) ev.preventDefault(); } catch (e) { out("error", String(e)); }
          return;
        }
        try { if (heed(fn, target, ev) === false) ev.preventDefault(); } catch (e) { reportError(e); }
      }
    }
  }

  // What `window.event` is.
  let told = undefined;
  function dispatchEvent(target, ev) {
    const outer = told;
    told = ev;
    try {
      if (!crossing) return send(target, ev);
      if (apart) { send(target, ev); if (abroad(target, ev) & 1) ev.preventDefault(); return !ev.defaultPrevented; }
      const r = abroad(target, ev);
      if (r & 1) ev.preventDefault();
      if (r & 2) { ev.target = target; ev._stop = ev._stopNow = true; return !ev.defaultPrevented; }
      return send(target, ev);
    } finally { told = outer; }
  }
  // ----------------------------------------------------------------- worlds
  const CLASSES = { Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, FocusEvent, MessageEvent, SubmitEvent, HashChangeEvent, PopStateEvent };
  for (const [k, C] of Object.entries(CLASSES)) Object.defineProperty(C.prototype, KIND, { value: k });
  const PLAIN = ["detail", "clientX", "clientY", "button", "buttons", "shiftKey", "ctrlKey", "altKey", "metaKey", "movementX", "movementY", "key", "code", "repeat", "keyCode", "charCode", "which", "location", "isComposing", "inputType", "pointerId", "pointerType", "isPrimary", "pressure", "deltaX", "deltaY", "deltaMode", "origin", "oldURL", "newURL"];
  // Tell the other worlds of an event: 1 if one of them prevented what
  // follows from it, 2 if nobody else is to hear of it.
  function abroad(target, ev) {
    if (!foreign.has(ev.type)) return 0;
    const at = target === G ? -1 : target instanceof Node ? target[ID] : undefined;
    if (at === undefined) return 0;
    const kind = ev[KIND];
    const l = [at, kind, ev.type, (ev.bubbles ? 1 : 0) | (ev.cancelable ? 2 : 0) | (ev.composed ? 4 : 0) | (ev.isTrusted ? 8 : 0) | (ev.defaultPrevented ? 16 : 0) | (ev.source === G ? 32 : 0)];
    for (const k of PLAIN) { const v = ev[k]; if (v !== undefined && v !== null && typeof v !== "object" && typeof v !== "function") l.push(k, v); }
    if (ev.relatedTarget instanceof Node) l.push("relatedTarget", ev.relatedTarget[ID]);
    const more = kind === "CustomEvent" ? "detail" : kind === "MessageEvent" || kind === "InputEvent" ? "data" : kind === "PopStateEvent" ? "state" : "";
    if (more && ev[more] !== null && ev[more] !== undefined && (more !== "detail" || typeof ev.detail === "object")) try { l.push("", more, ...crew.pack(ev[more])); } catch (e) {}
    const r = nat.worlds("event", ...l);
    version++;
    return r;
  }
  function heard(at, kind, type, bits, ...rest) {
    version++;
    const target = at < 0 ? G : wrap(at);
    if (!target) return 0;
    if (bits & 8) { if (type === "focus") { focused = target; if (key !== "mouse") editor.enter(target); } else if (type === "blur" && focused === target) focused = null; }
    if (!own.has(type)) return 0;
    const init = { bubbles: !!(bits & 1), cancelable: !!(bits & 2), composed: !!(bits & 4) };
    for (let i = 0; i + 1 < rest.length; i += 2) {
      if (rest[i] === "") { try { init[rest[i + 1]] = crew.unpack(rest[i + 2], rest.slice(i + 3), []); } catch (e) {} break; }
      init[rest[i]] = rest[i] === "relatedTarget" ? wrap(rest[i + 1]) : rest[i + 1];
    }
    if (bits & 32) init.source = G;
    const ev = new (type === "wheel" ? more.api.WheelEvent : CLASSES[kind] || Event)(type, init);
    ev.isTrusted = !!(bits & 8);
    if (bits & 16) ev.defaultPrevented = true;
    const outer = told;
    told = ev;
    try { send(target, ev); } finally { told = outer; }
    return (ev.defaultPrevented ? 1 : 0) | (ev._early ? 2 : 0);
  }
  function send(target, ev, given) {
    if (ev.isTrusted && !ev.composed && (ev instanceof UIEvent || ev.type === "input")) ev.composed = true;
    if (!given && target instanceof Node && shadow.any()) { const outer = told; try { return shadow.send(target, ev, invoke, (e) => { told = e; }); } finally { told = outer; } }
    ev.target = target;
    const path = given || [];
    if (given) ; else if (target !== G) {
      let n = target;
      while (n) { path.push(n); n = n === document || !(n instanceof Node) ? null : n.parentNode; }
      if (path[path.length - 1] === document) path.push(G);
    } else path.push(G);
    if (!given && target !== G && !(target instanceof Node)) path.length = 1;
    ev._path = path;
    for (let i = path.length - 1; i > 0 && !ev._stop; i--) { ev.eventPhase = 1; invoke(path[i], ev, true); }
    // Before it came to where it goes.
    if (ev._stop) ev._early = true;
    if (!ev._stop) { ev.eventPhase = 2; invoke(path[0], ev, null); }
    if (ev.bubbles) for (let i = 1; i < path.length && !ev._stop; i++) { ev.eventPhase = 3; invoke(path[i], ev, false); }
    ev.eventPhase = 0;
    ev.currentTarget = null;
    return !ev.defaultPrevented;
  }

  class EventTarget {
    addEventListener(type, fn, opts) {
      if (!fn) return;
      const there = elsewhere(this);
      if (there) return apply(there.add, this, [type, fn, opts]);
      const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
      const once = !!(opts && typeof opts === "object" && opts.once);
      const signal = opts && typeof opts === "object" ? opts.signal : null;
      if (signal) { if (signal.aborted) return; signal.addEventListener("abort", () => EventTarget.prototype.removeEventListener.call(this, type, fn, opts)); }
      const k = keyOf(this);
      let entry = listeners.get(k);
      if (!entry) { entry = {}; listeners.set(k, entry); }
      const arr = entry[type] || (entry[type] = []);
      if (arr.some((l) => l.fn === fn && l.capture === capture)) return;
      arr.push({ fn, capture, once });
      listenerCount++;
      wait(type);
    }
    removeEventListener(type, fn, opts) {
      const there = elsewhere(this);
      if (there) return apply(there.remove, this, [type, fn, opts]);
      const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
      const entry = listeners.get(keyOf(this));
      if (!entry || !entry[type]) return;
      entry[type] = entry[type].filter((l) => !(l.fn === fn && l.capture === capture && (l.gone = true)));
    }
    dispatchEvent(ev) {
      if (!isEvent(ev)) throw new TypeError("dispatchEvent: an event is needed");
      const there = elsewhere(this);
      if (there) return apply(there.tell, this, [ev]);
      if (ev.eventPhase !== 0 || ev._begun === false) throw new DOMException("The event is being told already, or was never begun", "InvalidStateError");
      ev.isTrusted = false;
      // Often called without `window.`, or by way of a frame.
      const me = keyOf(this) === "w" ? G : this;
      if (ev.type === "click" && me instanceof Element && /^(Mouse|Pointer)Event$/.test(ev[KIND])) return clickOn(me, ev);
      return dispatchEvent(me, ev);
    }
  }
  {
    const { addEventListener: add, removeEventListener: remove, dispatchEvent: tell } = EventTarget.prototype;
    Object.freeze(Object.assign(hearing, { add, remove, tell }));
    Object.defineProperty(G, HEARING, { value: hearing });
  }

  class Window extends EventTarget {
    constructor() { throw new TypeError("Illegal constructor"); }
    static [Symbol.hasInstance](w) { return w === G || Reflect.apply(Function.prototype[Symbol.hasInstance], this, [w]); }
  }

  // A click made by a script, and what the element does when clicked.
  function clickOn(el, ev) {
    let t = el;
    while (t && !/^(a|area|button|input|label|select|summary)$/.test(t.localName)) t = shadow.around(t);
    if (t && t.localName !== "a" && t.disabled) return true;
    const box = t && t.localName === "input" && /^(checkbox|radio)$/.test(t.type) ? t : null;
    // A box changes first, and changes back if the click is cancelled.
    const was = box && box.checked;
    const other = box && box.type === "radio" && box.name && [...document.querySelectorAll("input[type=radio]")].find((r) => r.name === box.name && r.form === box.form && r.checked);
    if (box) box.checked = box.type === "radio" || !was;
    if (!dispatchEvent(el, ev)) {
      if (box) { box.checked = was; if (other) other.checked = true; }
      return false;
    }
    if (box) {
      if (box.checked !== was && box.isConnected) for (const type of ["input", "change"]) dispatchEvent(box, new Event(type, { bubbles: true }));
    } else if (t && t.localName === "label") {
      const c = t.control;
      if (c && c !== el && !c.contains(el)) clickOn(c, new MouseEvent("click", { bubbles: true, cancelable: true }));
    } else if (t && t.isConnected && /^(input|button)$/.test(t.localName) && /^(submit|image)$/.test(t.type) && t.form) {
      // The form is submitted now, with its `submit` event, as the click's
      // own default action; sending it is left to the browser.
      const f = t.form;
      if ((f.noValidate || t.formNoValidate || f.reportValidity()) && dispatchEvent(f, new SubmitEvent("submit", { bubbles: true, cancelable: true, submitter: t }))) out("sent-by", t[ID]);
    } else if (t && t.isConnected && !(t.localName !== "summary" && t.localName !== "a" && (t.type === "button" || !t.form) && dom.press(t))) out("activate", t[ID]);
    return true;
  }

  // ------------------------------------------------------------------ nodes
  // These as they are at first: pages put things of their own in their place
  // and call the old ones from there.
  const basic = {};
  const putIn = (p, nodes, ref) => {
    if (nodes.length === 1) { basic.insertBefore.call(p, nodes[0], ref); return; }
    if (!nodes.length) return;
    // The place is before the first that isn't one of these.
    while (ref && nodes.includes(ref)) ref = wrap(nat.near(ref[ID], 2));
    const f = new DocumentFragment();
    for (const n of nodes) basic.insertBefore.call(f, n, null);
    basic.insertBefore.call(p, f, ref);
  };
  class Node extends EventTarget {
    constructor(id) { super(); Object.defineProperty(this, ID, { value: id }); }
    get nodeType() { return nat.nodeType(this[ID]); }
    get nodeName() {
      const t = this.nodeType;
      return t === 1 ? this.tagName : t === 3 ? "#text" : t === 8 ? "#comment" : t === 9 ? "#document" : "#node";
    }
    get ownerDocument() {
      if (this instanceof Document) return null;
      if (!others) return document;
      let i = this[ID];
      for (let p; (p = nat.parent(i)) >= 0;) i = p;
      return i !== 0 && nat.nodeType(i) === 9 ? wrap(i) : document;
    }
    get [Symbol.toStringTag]() { return this.constructor.name; }
    get baseURI() { return baseURL(); }
    get parentNode() { return wrap(nat.parent(this[ID])); }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get childNodes() { return keep(0, this, () => liveNodes(() => nat.children(this[ID]))); }
    get firstChild() { return wrap(nat.near(this[ID], 0)); }
    get lastChild() { return wrap(nat.near(this[ID], 1)); }
    get nextSibling() { return wrap(nat.near(this[ID], 2)); }
    get previousSibling() { return wrap(nat.near(this[ID], 3)); }
    get textContent() { return nat.text(this[ID]); }
    set textContent(v) { nat.setText(this[ID], v === null || v === undefined ? "" : String(v)); }
    get nodeValue() { const t = this.nodeType; return t === 3 || t === 8 ? nat.text(this[ID]) : null; }
    set nodeValue(v) { const t = this.nodeType; if (t === 3 || t === 8) nat.setText(this[ID], String(v)); }
    hasChildNodes() { return nat.near(this[ID], 0) >= 0; }
    [ABROAD](stay) {
      const id = this[ID], type = this.nodeType;
      if (!stay && this.parentNode) this.remove();
      if (type !== 1 && type !== 11) return { type, text: this.data ?? "" };
      return { type, tag: type === 1 ? this.localName : "", space: type === 1 ? this.namespaceURI : null, attributes: type === 1 ? nat.attrNames(id).map((k) => [k, nat.getAttr(id, k)]) : [], children: [...this.childNodes], heard: listeners.get(id) };
    }
    contains(n) { if (!n || isAbroad(n)) return false; const me = this[ID]; let i = idOf(n); while (i >= 0) { if (i === me) return true; i = nat.parent(i); } return false; }
    _adopt(n) {
      if (isAbroad(n)) bring(n, false);
      if (n instanceof DocumentFragment) {
        const kids = nat.children(n[ID]);
        return kids;
      }
      return [idOf(n)];
    }
    appendChild(n) { return basic.insertBefore.call(this, n, null); }
    insertBefore(n, ref) {
      if (ref === n) ref = wrap(nat.near(n[ID], 2));
      const r = ref === null || ref === undefined ? -1 : idOf(ref);
      const kids = this._adopt(n), again = kids.length === 1 && nat.parent(kids[0]) >= 0;
      for (const k of kids) nat.insert(this[ID], k, r);
      // Components hear of it once all is there.
      for (const k of kids) moved(k, true, again);
      return n;
    }
    removeChild(n) { if (nat.parent(idOf(n)) !== this[ID]) throw new DOMException("The node to be removed is not a child of this node", "NotFoundError"); nat.detach(n[ID]); moved(n[ID], false); return n; }
    replaceChild(n, old) { basic.insertBefore.call(this, n, old); return basic.removeChild.call(this, old); }
    remove() { nat.detach(this[ID]); moved(this[ID], false); }
    cloneNode(deep) {
      const copy = nat.clone(this[ID], !!deep);
      if (namespaces.has(this[ID])) namespaces.set(copy, namespaces.get(this[ID]));
      return this.nodeType === 11 ? fragmentOf(copy) : wrap(copy);
    }
    isEqualNode(o) { return o && o.outerHTML === this.outerHTML; }
    isSameNode(o) { return o === this; }
    compareDocumentPosition(o) {
      if (o === this) return 0;
      if (isAbroad(o)) return 37;
      const path = (n) => { const p = []; for (let i = idOf(n); i >= 0; i = nat.parent(i)) p.unshift(i); return p; };
      const a = path(this), b = path(o);
      if (a[0] !== b[0]) return 37;
      let i = 0;
      while (i < a.length && i < b.length && a[i] === b[i]) i++;
      if (i === a.length) return 20;
      if (i === b.length) return 10;
      const kids = nat.children(a[i - 1]);
      return kids.indexOf(a[i]) < kids.indexOf(b[i]) ? 4 : 2;
    }
    normalize() {
      let before = null;
      for (const c of [...this.childNodes]) {
        if (c.nodeType !== 3) { before = null; c.normalize(); } else if (c.data === "") c.remove();
        else if (before) { before.data += c.data; c.remove(); } else before = c;
      }
    }
    lookupNamespaceURI() { return null; }
    isDefaultNamespace() { return true; }
    _nodes(args) {
      return args.map((a) => (a instanceof Node || isAbroad(a) ? a : document.createTextNode(String(a))));
    }
    append(...a) { putIn(this, this._nodes(a), null); }
    prepend(...a) { putIn(this, this._nodes(a), wrap(nat.near(this[ID], 0))); }
    before(...a) { const p = wrap(nat.parent(this[ID])); if (p) putIn(p, this._nodes(a), this); }
    after(...a) { const p = wrap(nat.parent(this[ID])); if (p) putIn(p, this._nodes(a), wrap(nat.near(this[ID], 2))); }
    replaceWith(...a) { const p = wrap(nat.parent(this[ID])); if (!p) return; const l = this._nodes(a); let next = wrap(nat.near(this[ID], 2)); while (next && l.includes(next)) next = wrap(nat.near(next[ID], 2)); if (!l.includes(this)) basic.remove.call(this); putIn(p, l, next); }
    replaceChildren(...a) { for (const c of nat.children(this[ID])) basic.remove.call(wrap(c)); putIn(this, this._nodes(a), null); }
  }
  Object.defineProperty(Node.prototype, HEARING, { value: hearing });
  for (const [k, v] of Object.entries({ ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, ATTRIBUTE_NODE: 2, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11,
    DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16 })) {
    Node[k] = v; Node.prototype[k] = v;
  }
  class CharacterData extends Node {
    get data() { return nat.text(this[ID]); }
    set data(v) { nat.setText(this[ID], String(v)); }
    get length() { return this.data.length; }
    get nextElementSibling() { return wrap(nat.near(this[ID], 6)); }
    get previousElementSibling() { return wrap(nat.near(this[ID], 7)); }
    appendData(s) { this.data += s; }
    substringData(i, n) { return this.data.substr(i, n); }
    insertData(i, s) { this.replaceData(i, 0, s); }
    deleteData(i, n) { this.replaceData(i, n, ""); }
    replaceData(i, n, s) { const d = this.data; this.data = d.slice(0, i) + s + d.slice(i + n); }
  }
  class Text extends CharacterData {
    constructor(v) { super(typeof v === "number" && wrapping ? v : nat.createText(v === undefined ? "" : String(v), false)); if (!wrapping) wrappers.set(this[ID], this); }
    get wholeText() { let n = this, t = ""; while (n.previousSibling && n.previousSibling.nodeType === 3) n = n.previousSibling; for (; n && n.nodeType === 3; n = n.nextSibling) t += n.data; return t; }
    splitText(i) { const d = this.data, t = document.createTextNode(d.slice(i)); this.data = d.slice(0, i); if (this.parentNode) this.parentNode.insertBefore(t, this.nextSibling); return t; }
  }
  class Comment extends CharacterData {
    constructor(v) { super(typeof v === "number" && wrapping ? v : nat.createText(v === undefined ? "" : String(v), true)); if (!wrapping) wrappers.set(this[ID], this); }
  }

  class DOMTokenList {
    constructor(el, attr) { this._el = el; this._attr = attr; }
    _get() { return (nat.getAttr(this._el[ID], this._attr) || "").split(/\s+/).filter(Boolean); }
    _set(a) { nat.setAttr(this._el[ID], this._attr, a.join(" ")); }
    get length() { return this._get().length; }
    get value() { return nat.getAttr(this._el[ID], this._attr) || ""; }
    item(i) { return this._get()[i] || null; }
    contains(c) { return this._get().includes(String(c)); }
    add(...cs) { const a = this._get(); for (const c of cs) if (!a.includes(c)) a.push(String(c)); this._set(a); }
    remove(...cs) { this._set(this._get().filter((x) => !cs.includes(x))); }
    toggle(c, force) {
      const has = this.contains(c);
      const want = force === undefined ? !has : !!force;
      if (want && !has) this.add(c); else if (!want && has) this.remove(c);
      return want;
    }
    replace(a, b) { const l = this._get(); const i = l.indexOf(a); if (i < 0) return false; l[i] = b; this._set(l); return true; }
    forEach(f, t) { this._get().forEach(f, t); }
    toString() { return this.value; }
    [Symbol.iterator]() { return this._get()[Symbol.iterator](); }
  }

  const camelToKebab = (p) => p.replace(/[A-Z]/g, (m) => "-" + m.toLowerCase()).replace(/^(webkit|moz|ms)-/, "-$1-");
  // CSS names as scripts write them: `backgroundColor`, `cssFloat`.
  const cssName = (p) => p === "cssFloat" ? "float" : p.startsWith("--") ? p : camelToKebab(p);
  const known = new Map();
  const knownName = (p) => {
    let k = known.get(p);
    if (k === undefined) { k = nat.supports(cssName(p), ""); known.set(p, k); }
    return k;
  };
  // Declarations as an object: those of an element's `style` attribute or
  // of a rule. `get` gives the text they are in, `set` takes it back.
  function declarations(get, set, rule) {
    const put = (p, v, prio) => { const now = nat.style("set", get(), p, v, !!prio); if (now !== null) set(now); };
    const value = (p) => nat.style("get", get(), p);
    const names = () => nat.style("names", get());
    const api = Object.create(CSSStyleDeclaration.prototype, Object.getOwnPropertyDescriptors({
      getPropertyValue: (p) => value(String(p)),
      getPropertyPriority: (p) => (nat.style("important", get(), String(p)) ? "important" : ""),
      setProperty: (p, v, prio) => {
        p = String(p);
        if (!p.startsWith("--")) p = p.toLowerCase();
        v = v === null || v === undefined ? "" : String(v).trim();
        prio = prio === undefined || prio === null ? "" : String(prio).toLowerCase();
        if (prio !== "" && prio !== "important") return;
        if (v === "" || !knownName(p) || nat.supports(p, v)) put(p, v, prio);
      },
      removeProperty: (p) => { p = String(p); const old = value(p); put(p, ""); return old; },
      item: (i) => names()[i] || "",
      get cssText() { return nat.style("text", get()); },
      set cssText(v) { set(nat.style("text", v === null || v === undefined ? "" : String(v))); },
      get length() { return names().length; },
      get parentRule() { return rule || null; },
    }));
    return new Proxy(api, {
      get(t, p) {
        if (typeof p === "symbol") return p === Symbol.toStringTag ? "CSSStyleDeclaration" : p === Symbol.iterator ? () => names()[Symbol.iterator]() : t[p];
        if (p in t) return t[p];
        if (/^\d+$/.test(p)) return names()[p];
        const name = cssName(p), v = value(name);
        return v !== "" || knownName(p) ? v : undefined;
      },
      has(t, p) { return typeof p === "string" && (p in t || knownName(p) || /^\d+$/.test(p) && names().length > +p); },
      set(t, p, v) {
        if (p === "cssText") { t.cssText = v; return true; }
        if (typeof p !== "string") return true;
        v = v === null || v === undefined ? "" : String(v).trim();
        const name = cssName(p);
        // A value that isn't valid changes nothing.
        // One CoGgg doesn't know is kept, for the page to read back.
        if (/!\s*important$/i.test(v)) return true;
        if (v === "" || !knownName(p) || nat.supports(name, v)) put(name, v);
        return true;
      },
      ownKeys() { return names().map((_, i) => String(i)); },
      getOwnPropertyDescriptor(t, p) { if (!/^\d+$/.test(p)) return undefined; const v = names()[p]; return v === undefined ? undefined : { value: v, enumerable: true, configurable: true }; },
    });
  }
  class CSSStyleDeclaration {}
  const styles = new WeakMap();
  function styleProxy(el) {
    let proxy = styles.get(el);
    if (!proxy) styles.set(el, (proxy = declarations(() => nat.getAttr(el[ID], "style") || "", (s) => { if (s) nat.setAttr(el[ID], "style", s); else nat.removeAttr(el[ID], "style"); })));
    return proxy;
  }

  // What the cascade made of an element, as of the last layout.
  function getComputedStyle(el, pseudo) {
    if (isAbroad(el)) return el.ownerDocument.defaultView.getComputedStyle(el, pseudo);
    const id = idOf(el);
    const value = (p) => {
      if (pseudo && !/^:?:?$/.test(pseudo)) return p === "content" ? "none" : "";
      const v = nat.computed(id, p);
      return v === null || v === undefined ? styleProxy(el).getPropertyValue(p) : v;
    };
    const api = { getPropertyValue: (p) => value(String(p)), getPropertyPriority: () => "", item: () => "", length: 0, cssText: "", parentRule: null, setProperty() {}, removeProperty() { return ""; } };
    return new Proxy(api, {
      get(t, p) { return typeof p === "symbol" || p in t ? t[p] : knownName(p) ? value(cssName(p)) : undefined; },
      has(t, p) { return typeof p === "string" && (p in t || knownName(p)); },
      set() { return true; },
    });
  }

  function datasetProxy(el) {
    const attr = (p) => "data-" + String(p).replace(/[A-Z]/g, (m) => "-" + m.toLowerCase());
    return new Proxy({}, {
      get(t, p) { if (typeof p === "symbol") return undefined; const v = nat.getAttr(el[ID], attr(p)); return v === null ? undefined : v; },
      set(t, p, v) { nat.setAttr(el[ID], attr(p), String(v)); return true; },
      deleteProperty(t, p) { nat.removeAttr(el[ID], attr(p)); return true; },
      has(t, p) { return nat.getAttr(el[ID], attr(p)) !== null; },
      ownKeys() { return nat.attrNames(el[ID]).filter((n) => n.startsWith("data-")).map((n) => n.slice(5).replace(/-([a-z])/g, (m, c) => c.toUpperCase())); },
      getOwnPropertyDescriptor(t, p) { const v = nat.getAttr(el[ID], attr(p)); return v === null ? undefined : { value: v, enumerable: true, configurable: true }; },
    });
  }

  function rectOf(el) {
    const r = nat.rect(el[ID]);
    const [x, y, w, h] = r || [0, 0, 0, 0];
    return { x, y, left: x, top: y, width: w, height: h, right: x + w, bottom: y + h, toJSON() { return this; } };
  }

  const reflect = (cls, props) => {
    for (const p of props) {
      const [name, attr, kind] = Array.isArray(p) ? p : [p, p.toLowerCase(), "s"];
      Object.defineProperty(cls.prototype, name, {
        get() {
          const v = nat.getAttr(this[ID], attr);
          if (kind === "b") return v !== null;
          if (kind === "n") return v === null ? 0 : Number(v) || 0;
          return v === null ? "" : v;
        },
        set(v) {
          if (kind === "b") { if (v) nat.setAttr(this[ID], attr, ""); else nat.removeAttr(this[ID], attr); }
          else nat.setAttr(this[ID], attr, String(v));
        },
        configurable: true,
      });
    }
  };

  // Identifiers as CSS writes them.
  const cssIdent = (s) => String(s).replace(/[^a-zA-Z0-9_\-\u0080-\uffff]/g, (c) => "\\" + c).replace(/^(-?)(\d)/, "$1\\3$2 ");
  const cssEscape = (t) => (t === "*" ? "*" : cssIdent(t));
  const classSelector = (c) => String(c).trim().split(/\s+/).map((x) => "." + cssIdent(x)).join("");
  class Attr {
    constructor(name, el) { this.name = this.nodeName = this.localName = name; this._el = el; this._key = name; this._v = ""; this.specified = true; this.namespaceURI = this.prefix = null; }
    get value() { return this._el ? this._el.getAttribute(this.name) || "" : this._v; }
    set value(v) { if (this._el) this._el.setAttribute(this.name, v); else this._v = String(v); }
    get nodeValue() { return this.value; }
    set nodeValue(v) { this.value = v; }
    get textContent() { return this.value; }
    get ownerElement() { return this._el; }
    get ownerDocument() { return document; }
    get isId() { return this.name === "id"; }
  }
  /** Text with a `<br>` for each line break. */
  const lines = (v) => v.split(/\r\n?|\n/).flatMap((t, i) => [
    ...(i ? [document.createElement("br")] : []),
    ...(t ? [document.createTextNode(t)] : []),
  ]);

  class Element extends Node {
    get tagName() { if (xmlNames.has(this[ID])) return xmlNames.get(this[ID]); const t = nat.tag(this[ID]) || ""; return namespaces.has(this[ID]) || isSvg(this[ID], t) ? SVG_NAMES.get(t) || t : t.toUpperCase(); }
    get namespaceURI() { const id = this[ID]; if (namespaces.has(id)) return namespaces.get(id); if (xmlNames.has(id)) return spaceOf(this); return isSvg(id, nat.tag(id)) ? SVG_NS : nat.space(id) === 2 ? MATH_NS : HTML_NS; }
    get prefix() { const n = xmlNames.get(this[ID]); return n && n.includes(":") ? n.replace(/:.*$/, "") : null; }
    get localName() { const n = xmlNames.get(this[ID]); return n ? n.replace(/^.*:/, "") : nat.tag(this[ID]); }
    get id() { return nat.getAttr(this[ID], "id") || ""; }
    set id(v) { nat.setAttr(this[ID], "id", String(v)); }
    get className() { return nat.getAttr(this[ID], "class") || ""; }
    set className(v) { nat.setAttr(this[ID], "class", String(v)); }
    get classList() { return new DOMTokenList(this, "class"); }
    get attributes() { return keep(2, this, () => this._attributes()); }
    _attributes() {
      const a = new NamedNodeMap();
      Object.defineProperty(a, "_el", { value: this });
      return live(a, () => nat.attrNames(this[ID]).map((n) => new Attr(n, this)));
    }
    getAttributeNode(n) { return this.hasAttribute(n) ? new Attr(String(n).toLowerCase(), this) : null; }
    setAttributeNode(a) { const old = this.getAttributeNode(a.name), v = a.value; a._el = this; this.setAttribute(a.name, v); return old; }
    removeAttributeNode(a) { this.removeAttribute(a.name); return a; }
    getAttributeNS(ns, n) { const v = this.getAttribute(n); return v === null && ns === "http://www.w3.org/1999/xlink" ? this.getAttribute("xlink:" + n) : v; }
    setAttributeNS(ns, n, v) { this.setAttribute(n, v); }
    removeAttributeNS(ns, n) { this.removeAttribute(n); if (ns === "http://www.w3.org/1999/xlink") this.removeAttribute("xlink:" + n); }
    hasAttributeNS(ns, n) { return this.getAttributeNS(ns, n) !== null; }
    getElementsByTagNameNS(ns, t) { return this.getElementsByTagName(t); }
    getAttribute(n) {
      n = String(n);
      return defaults.has(this) && n.toLowerCase() === "value" ? defaults.get(this) : nat.getAttr(this[ID], n);
    }
    setAttribute(n, v) {
      if (defaults.has(this) && String(n).toLowerCase() === "value") { defaults.set(this, String(v)); return; }
      nat.setAttr(this[ID], String(n), String(v));
      if (this instanceof HTMLCanvasElement && /^(width|height)$/i.test(n)) art.resized(this);
    }
    removeAttribute(n) {
      nat.removeAttr(this[ID], String(n));
      if (this instanceof HTMLCanvasElement && /^(width|height)$/i.test(n)) art.resized(this);
    }
    hasAttribute(n) {
      n = String(n);
      // A typed value isn't the attribute.
      if (defaults.has(this) && n.toLowerCase() === "value") return defaults.get(this) !== null;
      return nat.getAttr(this[ID], n) !== null;
    }
    hasAttributes() { return nat.attrNames(this[ID]).length > 0; }
    getAttributeNames() { return nat.attrNames(this[ID]); }
    toggleAttribute(n, force) {
      const has = this.hasAttribute(n);
      const want = force === undefined ? !has : !!force;
      if (want) this.setAttribute(n, ""); else this.removeAttribute(n);
      return want;
    }
    get children() { return keep(1, this, () => liveElements(() => elementsIn(this[ID]))); }
    get childElementCount() { return elementsIn(this[ID]).length; }
    get firstElementChild() { return wrap(nat.near(this[ID], 4)); }
    get lastElementChild() { return wrap(nat.near(this[ID], 5)); }
    get nextElementSibling() { return wrap(nat.near(this[ID], 6)); }
    get previousElementSibling() { return wrap(nat.near(this[ID], 7)); }
    get innerHTML() { return nat.innerHTML(this[ID], false); }
    set innerHTML(v) {
      nat.setInnerHTML(this[ID], v === null ? "" : String(v));
    }
    get outerHTML() { return nat.innerHTML(this[ID], true); }
    set outerHTML(v) {
      if (!this.parentNode) return;
      nat.insertHTML(this[ID], 0, v === null ? "" : String(v));
      basic.remove.call(this);
    }
    get innerText() { return nat.innerText(this[ID]); }
    set innerText(v) {
      v = v === null ? "" : String(v);
      if (/[\r\n]/.test(v)) this.replaceChildren(...lines(v)); else this.textContent = v;
    }
    get outerText() { return this.innerText; }
    set outerText(v) {
      if (!this.parentNode) throw new DOMException("It has no parent", "NoModificationAllowedError");
      this.replaceWith(...lines(v === null ? "" : String(v)));
    }
    insertAdjacentHTML(where, html) {
      const w = { beforebegin: 0, afterbegin: 1, beforeend: 2, afterend: 3 }[String(where).toLowerCase()];
      if (w === undefined) throw new SyntaxError("bad position");
      nat.insertHTML(this[ID], w, String(html));
    }
    insertAdjacentElement(where, el) {
      const w = String(where).toLowerCase();
      if (w === "beforebegin") this.before(el); else if (w === "afterbegin") this.prepend(el);
      else if (w === "beforeend") this.append(el); else if (w === "afterend") this.after(el);
      return el;
    }
    insertAdjacentText(where, t) { this.insertAdjacentElement(where, document.createTextNode(t)); }
    querySelector(s) { return wrap(nat.qs(this[ID], String(s))); }
    querySelectorAll(s) { return list(nat.qsa(this[ID], String(s))); }
    getElementsByTagName(t) { return liveElements(() => nat.qsa(this[ID], cssEscape(t))); }
    getElementsByClassName(c) { return liveElements(() => nat.qsa(this[ID], classSelector(c))); }
    matches(s) { return nat.matches(this[ID], String(s)); }
    webkitMatchesSelector(s) { return this.matches(s); }
    closest(s) { let n = this; while (n && n.nodeType === 1) { if (n.matches(s)) return n; n = n.parentNode; } return null; }
    get style() { return styleProxy(this); }
    set style(v) { styleProxy(this).cssText = v; }
    get dataset() { return datasetProxy(this); }
    focus() {
      const within = shadow.focusIn(this);
      if (within !== this) { if (within && !shadow.hostOf(this.getRootNode())?.contains(focusedNow())) within.focus(); return; }
      const was = focusedNow();
      if (was === this || !canFocus(this)) return;
      const text = this instanceof HTMLInputElement && typeof this.value === "string";
      const at = text ? [this.selectionStart, this.selectionEnd] : null;
      tellFocus(was, this);
      // The caret goes where it was, at first before the text.
      if (at && focused === this) out("caret", this[ID] + " " + at.join(" "));
    }
    blur() { if (focusedNow() === this) tellFocus(this, null); }
    click() { clickOn(this, new MouseEvent("click", { bubbles: true, cancelable: true })); }
    setPointerCapture(id) { if (id !== 1) throw new DOMException("There is no such pointer", "NotFoundError"); if (held !== this) { release(); held = this; dispatchEvent(this, new PointerEvent("gotpointercapture", { bubbles: true, ...MOUSE })); } }
    releasePointerCapture() { if (held === this) release(); }
    hasPointerCapture() { return held === this; }
  }
  // The `value` attribute of fields whose value a script has set: the
  // browser keeps the value itself where the attribute was.
  const defaults = new WeakMap();
  // What scripts have selected in fields that don't have the focus.
  const carets = new WeakMap();
  const caretToEnd = (el, v) => {
    carets.set(el, [v.length, v.length]);
    if (nat.env("focus") === el[ID]) out("caret", el[ID] + " " + v.length + " " + v.length);
  };
  let focused = null, editor = null;
  const FOCUSES = /^(input|select|textarea|button|iframe|object|embed|summary)$/;
  const canFocus = (el) => {
    if (!el.isConnected || el.disabled === true || (el.localName === "input" && el.type === "hidden")) return false;
    const able = FOCUSES.test(el.localName) || (/^(a|area)$/.test(el.localName) && el.hasAttribute("href")) || /^\s*-?\d+/.test(el.getAttribute("tabindex") ?? "") || (editor && editor.hostOf(el) === el) || (/^(audio|video)$/.test(el.localName) && el.hasAttribute("controls")) || el === document.body;
    return able && (nat.rect(el[ID]) !== null || el.localName === "area" || !nat.env("laidOut")) && nat.computed(el[ID], "visibility") !== "hidden";
  };
  // The focus goes from one element to another, at once, and both are told.
  const tellFocus = (was, now) => {
    const about = (el, type, other) => { const ev = new FocusEvent(type, { bubbles: /in|out/.test(type), relatedTarget: other }); ev.isTrusted = true; dispatchEvent(el, ev); };
    focused = now;
    out("focus", now ? now[ID] : -1);
    if (now) editor.enter(now);
    if (was) { about(was, "blur", now); about(was, "focusout", now); }
    if (now && focused === now) { about(now, "focus", was); if (focused === now) about(now, "focusin", was); }
  };
  const focusedNow = () => [focused, wrap(nat.env("focus"))].find((e) => e && e.isConnected) || null;
  class HTMLElement extends Element {
    constructor(id) {
      if (typeof id !== "number") {
        // `super()` in a custom element's class.
        return shadow.construct(new.target);
      }
      super(id);
    }
  }
  reflect(HTMLElement, ["title", "lang", "dir", ["hidden", "hidden", "b"], ["tabIndex", "tabindex", "n"],
    "href", "src", "alt", "name", "rel", "media", "as", "target", "placeholder", "action", "method", "type", "role",
    ["disabled", "disabled", "b"], ["required", "required", "b"], ["readOnly", "readonly", "b"],
    ["multiple", "multiple", "b"], ["autofocus", "autofocus", "b"], ["open", "open", "b"], "htmlFor",
    ["inert", "inert", "b"], ["draggable", "draggable", "b"], ["spellcheck", "spellcheck", "b"], ["noValidate", "novalidate", "b"], ["defaultChecked", "checked", "b"], ["defaultSelected", "selected", "b"],
    "min", "max", "step", "pattern", "autocomplete", "label", "size", "rows", "cols", "wrap", "accept", "content", "cite", "nonce", "enctype", "sizes", "srcset", "scope", "summary", ["accessKey", "accesskey"], ["httpEquiv", "http-equiv"], ["maxLength", "maxlength", "n"], ["dateTime", "datetime"], ["allowFullscreen", "allowfullscreen", "b"],
    ["width", "width", "n"], ["height", "height", "n"], ["colSpan", "colspan", "n"], ["rowSpan", "rowspan", "n"]]);
  Object.defineProperty(HTMLElement.prototype, "htmlFor", {
    get() { return nat.getAttr(this[ID], "for") || ""; }, set(v) { nat.setAttr(this[ID], "for", String(v)); },
  });
  Object.defineProperty(HTMLElement.prototype, "value", {
    get() {
      const t = nat.tag(this[ID]);
      if (t === "textarea") return nat.text(this[ID]);
      if (t === "select") { const l = [...this.querySelectorAll("option")], i = this.selectedIndex; return i >= 0 && l[i] ? l[i].value : ""; }
      if (t === "option") { const v = nat.getAttr(this[ID], "value"); return v === null ? this.textContent.trim() : v; }
      const v = nat.getAttr(this[ID], "value");
      return v === null ? (t === "input" && /^(checkbox|radio)$/i.test(this.type) ? "on" : "") : v;
    },
    set(v) {
      const t = nat.tag(this[ID]);
      v = v === null || v === undefined ? "" : String(v);
      if (t === "textarea") { if (nat.text(this[ID]) !== v) { nat.setText(this[ID], v); caretToEnd(this, v); } }
      else if (t === "select") {
        for (const o of this.querySelectorAll("option")) o.selected = o.value === v;
      } else { if (t === "input" && !defaults.has(this) && !/^(checkbox|radio|submit|button|reset|hidden)$/.test(this.type)) defaults.set(this, nat.getAttr(this[ID], "value")); if (nat.getAttr(this[ID], "value") !== v) { nat.setAttr(this[ID], "value", v); caretToEnd(this, v); } }
    },
    configurable: true,
  });
  for (const [prop, attr] of [["checked", "checked"], ["selected", "selected"]]) {
    Object.defineProperty(HTMLElement.prototype, prop, {
      get() { return nat.switched(this[ID], attr); },
      set(v) {
        if (v) {
          // One checked radio per group, one selected option per single select.
          if (prop === "checked" && /^radio$/i.test(this.type) && this.name) {
            const f = this.closest("form") || document;
            for (const r of f.querySelectorAll('input[type="radio"]')) if (r.name === this.name && r !== this) nat.switched(r[ID], "checked", false);
          }
          if (prop === "selected") { const s = this.closest("select"); if (s && !s.multiple) for (const o of s.querySelectorAll("option")) if (o !== this) nat.switched(o[ID], "selected", false); }
        }
        nat.switched(this[ID], attr, !!v);
      },
      configurable: true,
    });
  }
  Object.defineProperty(HTMLElement.prototype, "defaultValue", {
    get() { return this.localName === "textarea" ? this.textContent : this.getAttribute("value") || ""; },
    set(v) {
      if (this.localName === "textarea") { if (!this.textContent) this.textContent = v; }
      // Leave alone what is being typed.
      else if (focused !== this && nat.env("focus") !== this[ID]) this.setAttribute("value", v);
    },
    configurable: true,
  });
  Object.defineProperty(HTMLElement.prototype, "valueAsNumber", { get() { return this.value === "" ? NaN : Number(this.value); }, set(v) { this.value = String(v); }, configurable: true });
  Object.defineProperty(HTMLElement.prototype, "indeterminate", { get() { return false; }, set() {}, configurable: true });
  Object.defineProperty(HTMLElement.prototype, "labels", { get() { return this.id ? document.querySelectorAll('label[for="' + this.id.replace(/"/g, '\\"') + '"]') : list([]); }, configurable: true });
  class HTMLInputElement extends HTMLElement {
    get type() { return (nat.getAttr(this[ID], "type") || "text").toLowerCase(); }
    set type(v) { nat.setAttr(this[ID], "type", String(v)); }
    select() { this.focus(); this.setSelectionRange(0, this.value.length); }
    setSelectionRange(a, b) {
      const n = this.value.length, at = (v) => Math.max(0, Math.min(n, Math.trunc(Number(v)) || 0));
      carets.set(this, [Math.min(at(a), at(b)), at(b)]);
      if (nat.env("focus") === this[ID]) out("caret", this[ID] + " " + carets.get(this).join(" "));
    }
    _caret(end) {
      if (nat.env("focus") === this[ID]) return nat.env(end ? "caretEnd" : "caretStart");
      const c = carets.get(this);
      return c ? Math.min(c[+end], this.value.length) : 0;
    }
    get selectionStart() { return this._caret(false); }
    set selectionStart(v) { this.setSelectionRange(v, Math.max(v, this.selectionEnd)); }
    get selectionEnd() { return this._caret(true); }
    set selectionEnd(v) { this.setSelectionRange(Math.min(v, this.selectionStart), v); }
    setRangeText(t, a, b) {
      const v = this.value;
      if (a === undefined) { a = this.selectionStart; b = this.selectionEnd; }
      this.value = v.slice(0, a) + t + v.slice(b);
    }
    get selectionDirection() { return "none"; }
    get files() { return []; }
    get list() { const id = this.getAttribute("list"); return id ? document.getElementById(id) : null; }
    get willValidate() { return !this.disabled; }
    get validity() { const m = this.required && !this.value, c = !!customErrors.get(this); return { valid: !m && !c, valueMissing: m, customError: c, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false }; }
    get validationMessage() { return customErrors.get(this) || (this.required && !this.value ? "Please fill in this field." : ""); }
    setCustomValidity(m) { customErrors.set(this, String(m)); }
    checkValidity() { const ok = this.validity.valid; if (!ok) dispatchEvent(this, new Event("invalid", { cancelable: true })); return ok; }
    reportValidity() { return this.checkValidity(); }
  }
  const customErrors = new WeakMap();
  class HTMLTextAreaElement extends HTMLInputElement {
    get type() { return "textarea"; }
    set type(v) {}
    get textLength() { return this.value.length; }
  }
  class HTMLButtonElement extends HTMLInputElement {
    get type() { const t = (nat.getAttr(this[ID], "type") || "submit").toLowerCase(); return t === "button" || t === "reset" ? t : "submit"; }
    set type(v) { nat.setAttr(this[ID], "type", String(v)); }
  }
  class HTMLSelectElement extends HTMLInputElement {
    get type() { return this.multiple ? "select-multiple" : "select-one"; }
    get options() { return elements(nat.qsa(this[ID], "option")); }
    get length() { return this.options.length; }
    get selectedOptions() { return elements(this.options.filter((o) => o.selected).map(idOf)); }
    add(o, before) { this.insertBefore(o, typeof before === "number" ? this.options[before] || null : before || null); }
    item(i) { return this.options[i] || null; }
    get selectedIndex() { return this.options.findIndex((o) => o.selected); }
    set selectedIndex(i) { this.options.forEach((o, j) => { o.selected = j === i; }); }
  }
  class HTMLOptionElement extends HTMLElement {
    get text() { return this.textContent.trim().replace(/\s+/g, " "); }
    set text(v) { this.textContent = v; }
    get index() { const s = this.closest("select"); return s ? s.options.indexOf(this) : 0; }
  }
  class HTMLTableElement extends HTMLElement {
    get rows() { return elements(nat.qsa(this[ID], "tr")); }
    get tBodies() { return elements(this.children.filter((c) => c.localName === "tbody").map(idOf)); }
    get tHead() { return this.children.find((c) => c.localName === "thead") || null; }
    get tFoot() { return this.children.find((c) => c.localName === "tfoot") || null; }
    insertRow(i) { const r = document.createElement("tr"), b = this.tBodies[0] || this, rows = b.children; b.insertBefore(r, i === undefined || i < 0 ? null : rows[i] || null); return r; }
    deleteRow(i) { const r = this.rows[i < 0 ? this.rows.length - 1 : i]; if (r) r.remove(); }
  }
  class HTMLTableRowElement extends HTMLElement {
    get cells() { return this.children; }
    get rowIndex() { const t = this.closest("table"); return t ? t.rows.indexOf(this) : -1; }
    get sectionRowIndex() { return this.parentNode ? this.parentNode.children.indexOf(this) : -1; }
    insertCell(i) { const c = document.createElement("td"); this.insertBefore(c, i === undefined || i < 0 ? null : this.children[i] || null); return c; }
    deleteCell(i) { const c = this.children[i]; if (c) c.remove(); }
  }
  class HTMLLabelElement extends HTMLElement {
    get control() { return this.htmlFor ? document.getElementById(this.htmlFor) : this.querySelector("input, select, textarea, button"); }
  }
  class HTMLMediaElement extends HTMLElement {}
  class HTMLCanvasElement extends HTMLElement {}
  class HTMLAnchorElement extends HTMLElement {
    _u() { try { return new URL(this.getAttribute("href") || "", baseURL()); } catch (e) { return null; } }
    get href() { const u = this._u(); return u ? u.href : ""; }
    set href(v) { this.setAttribute("href", String(v)); }
    get pathname() { const u = this._u(); return u ? u.pathname : ""; }
    get hostname() { const u = this._u(); return u ? u.hostname : ""; }
    get host() { const u = this._u(); return u ? u.host : ""; }
    get hash() { const u = this._u(); return u ? u.hash : ""; }
    get search() { const u = this._u(); return u ? u.search : ""; }
    get protocol() { const u = this._u(); return u ? u.protocol : ""; }
    get origin() { const u = this._u(); return u ? u.origin : ""; }
  }
  class HTMLScriptElement extends HTMLElement {
    static supports(type) { return type === "classic" || type === "module" || type === "importmap"; }
    get text() { return this.textContent; }
    set text(v) { this.textContent = v; }
  }
  reflect(HTMLScriptElement, [["noModule", "nomodule", "b"], ["async", "async", "b"], ["defer", "defer", "b"], ["crossOrigin", "crossorigin"], "integrity"]);
  class HTMLImageElement extends HTMLElement {
    // As large as it is shown or, where it isn't, as it is.
    get width() { return nat.rect(this[ID]) ? this.offsetWidth : Number(this.getAttribute("width")) || this.naturalWidth; }
    set width(v) { this.setAttribute("width", String(Math.trunc(v) || 0)); }
    get height() { return nat.rect(this[ID]) ? this.offsetHeight : Number(this.getAttribute("height")) || this.naturalHeight; }
    set height(v) { this.setAttribute("height", String(Math.trunc(v) || 0)); }
    get complete() { return art.state(this)[0] !== 1; }
    get naturalWidth() { return art.state(this)[1]; }
    get naturalHeight() { return art.state(this)[2]; }
    get currentSrc() { return art.address(this) || this.src; }
    decode() {
      return new Promise((ok, no) => {
        const look = () => {
          const [state] = art.state(this);
          if (state === 2) ok(); else if (state !== 1) no(new DOMException("The picture can't be read", "EncodingError"));
          return state !== 1;
        };
        if (!look()) for (const k of ["load", "error"]) this.addEventListener(k, look, { once: true });
      });
    }
  }
  class HTMLFormElement extends HTMLElement {
    get elements() { return keep(3, this, () => liveElements(() => nat.qsa(this[ID], "input, select, textarea, button"))); }
    get length() { return this.elements.length; }
    submit() { out("activate", this[ID]); }
    requestSubmit() { if (dispatchEvent(this, new SubmitEvent("submit", { bubbles: true, cancelable: true }))) out("activate", this[ID]); }
    reset() { for (const e of this.elements) if (e.tagName === "INPUT") e.value = e.defaultValue; }
    checkValidity() { return this.elements.every((e) => !e.checkValidity || e.checkValidity()); }
    reportValidity() { return this.checkValidity(); }
  }
  // What is in a <template> lives in a fragment of its own.
  const fragmentOf = (id) => {
    let f = wrappers.get(id);
    if (!(f instanceof DocumentFragment)) { wrapping = true; f = new DocumentFragment(id); wrapping = false; wrappers.set(id, f); }
    return f;
  };
  const shadowRootOf = (id) => {
    wrapping = true;
    let r;
    try { r = new shadow.ShadowRoot(id); } finally { wrapping = false; }
    wrappers.set(id, r);
    return r;
  };
  // Whether a script has seen what is in a <template>, which belongs to a
  // document of its own.
  let stocked = false, inert = null;
  class HTMLTemplateElement extends HTMLElement {
    get content() { stocked = true; return fragmentOf(nat.content(this[ID])); }
    get innerHTML() { return nat.innerHTML(this[ID], false); }
    set innerHTML(v) { nat.setInnerHTML(nat.content(this[ID]), v === null ? "" : String(v)); }
  }
  class DocumentType extends Node {
    get name() { return "html"; }
    get nodeName() { return "html"; }
    get publicId() { return ""; }
    get systemId() { return ""; }
  }
  class DocumentFragment extends Node {
    constructor(id) { super(wrapping ? id : nat.create("coggg-fragment")); if (!wrapping) wrappers.set(this[ID], this); }
    get nodeType() { return 11; }
    get nodeName() { return "#document-fragment"; }
    get children() { return keep(1, this, () => liveElements(() => elementsIn(this[ID]))); }
    get childElementCount() { return elementsIn(this[ID]).length; }
    get firstElementChild() { return wrap(nat.near(this[ID], 4)); }
    get lastElementChild() { return wrap(nat.near(this[ID], 5)); }
    querySelector(s) { return wrap(nat.qs(this[ID], String(s))); }
    querySelectorAll(s) { return list(nat.qsa(this[ID], String(s))); }
    getElementById(i) { return this.querySelector("#" + cssIdent(i)); }
  }
  class HTMLUnknownElement extends HTMLElement {}
  class SVGElement extends Element {
    getBBox() { const r = rectOf(this); return { x: 0, y: 0, width: r.width, height: r.height }; }
    getTotalLength() { return 0; }
  }
  // A class for each kind of SVG element, as pages look for some by name.
  const svgClasses = {}, svgByTag = new Map();
  {
    const add = (name, tags, base) => { const C = class extends base {}; Object.defineProperty(C, "name", { value: "SVG" + name + "Element" }); svgClasses["SVG" + name + "Element"] = C; for (const t of tags) svgByTag.set(t.toLowerCase(), C); return C; };
    const Graphics = add("Graphics", [], SVGElement), Geometry = add("Geometry", [], Graphics), Text = add("TextContent", [], Graphics), Positioned = add("TextPositioning", [], Text), Gradient = add("Gradient", [], SVGElement), Animation = add("Animation", [], SVGElement);
    for (const [base, list] of [[Graphics, "svg:SVG a:A g:G defs:Defs use:Use switch:Switch image:Image foreignObject:ForeignObject"], [Geometry, "path:Path rect:Rect circle:Circle ellipse:Ellipse line:Line polyline:Polyline polygon:Polygon"], [Positioned, "text:Text tspan:TSpan"], [Text, "textPath:TextPath"],
      [Gradient, "linearGradient:LinearGradient radialGradient:RadialGradient"], [Animation, "animate:Animate set:Set animateMotion:AnimateMotion animateTransform:AnimateTransform"], [SVGElement, "symbol:Symbol stop:Stop clipPath:ClipPath mask:Mask pattern:Pattern filter:Filter marker:Marker desc:Desc title:Title metadata:Metadata style:Style script:Script view:View"]])
      for (const one of list.split(" ")) { const [tag, name] = one.split(":"); add(name, [tag], base); }
  }
  for (const k of ["tabIndex", "nonce"]) Object.defineProperty(SVGElement.prototype, k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k));
  // The class of each kind of element. Those without anything of their own
  // still have a class each, for `instanceof`.
  const byTag = new Map([["input", HTMLInputElement], ["textarea", HTMLTextAreaElement], ["button", HTMLButtonElement], ["form", HTMLFormElement],
    ["a", HTMLAnchorElement], ["img", HTMLImageElement], ["select", HTMLSelectElement], ["option", HTMLOptionElement],
    ["template", HTMLTemplateElement], ["script", HTMLScriptElement], ["table", HTMLTableElement], ["tr", HTMLTableRowElement], ["label", HTMLLabelElement],
    ["canvas", HTMLCanvasElement]]);
  const plainClasses = {};
  for (const [name, tags, base] of [["Div", "div"], ["Span", "span"], ["Paragraph", "p"], ["Body", "body"], ["Head", "head"], ["Html", "html"], ["Heading", "h1 h2 h3 h4 h5 h6"],
    ["UList", "ul"], ["OList", "ol"], ["LI", "li"], ["DList", "dl"], ["Pre", "pre listing xmp"], ["Quote", "blockquote q"], ["HR", "hr"], ["BR", "br"], ["Link", "link"], ["Style", "style"],
    ["Meta", "meta"], ["Title", "title"], ["Base", "base"], ["IFrame", "iframe"], ["Object", "object"], ["Embed", "embed"], ["FieldSet", "fieldset"], ["Legend", "legend"], ["OptGroup", "optgroup"],
    ["DataList", "datalist"], ["Output", "output"], ["Progress", "progress"], ["Meter", "meter"], ["Details", "details"], ["Dialog", "dialog"], ["Slot", "slot"], ["Picture", "picture"], ["Source", "source"],
    ["Track", "track"], ["Map", "map"], ["TableSection", "thead tbody tfoot"], ["TableCell", "td th"], ["TableCaption", "caption"], ["TableCol", "col colgroup"], ["Time", "time"], ["Data", "data"], ["Param", "param"],
    ["Mod", "ins del"], ["Menu", "menu"], ["Area", "area", "a"], ["Font", "font"], ["Marquee", "marquee"], ["Directory", "dir"], ["Frame", "frame"], ["FrameSet", "frameset"], ["Video", "video", HTMLMediaElement], ["Audio", "audio", HTMLMediaElement]]) {
    const C = class extends (base === "a" ? HTMLAnchorElement : base || HTMLElement) {};
    const full = "HTML" + name + "Element";
    Object.defineProperty(C, "name", { value: full });
    plainClasses[full] = C;
    for (const t of tags.split(" ")) byTag.set(t, C);
  }
  for (const t of "abbr acronym address article aside b bdi bdo big center cite code dd dfn dt em figcaption figure footer header hgroup i kbd main mark nav noscript nobr rp rt ruby s samp search section small strike strong sub summary sup tt u var wbr".split(" ")) byTag.set(t, HTMLElement);
  // What only form fields and a few others have.
  const move = (names, classes) => {
    for (const name of names) {
      const d = Object.getOwnPropertyDescriptor(HTMLElement.prototype, name);
      delete HTMLElement.prototype[name];
      for (const C of classes) Object.defineProperty(C.prototype, name, d);
    }
  };
  const P = plainClasses;
  move(["value"], [HTMLInputElement, HTMLOptionElement, P.HTMLLIElement, P.HTMLParamElement, P.HTMLProgressElement, P.HTMLMeterElement, P.HTMLDataElement, P.HTMLOutputElement]);
  move(["checked", "defaultChecked", "defaultValue", "valueAsNumber", "indeterminate", "labels"], [HTMLInputElement]);
  move(["selected", "defaultSelected"], [HTMLOptionElement]);
  move(["disabled"], [HTMLInputElement, HTMLOptionElement, P.HTMLOptGroupElement, P.HTMLFieldSetElement, P.HTMLLinkElement]);
  Object.defineProperty(P.HTMLStyleElement.prototype, "disabled", { get() { return nat.sheetOff(this[ID]); }, set(v) { if (this.isConnected) nat.sheetOff(this[ID], !!v); }, configurable: true });
  Object.assign(plainClasses, { HTMLMediaElement, HTMLUnknownElement });
  for (const C of [plainClasses.HTMLStyleElement, plainClasses.HTMLLinkElement]) Object.defineProperty(C.prototype, "sheet", { get() { return sheetOf(this); }, configurable: true });

  // Style sheets as scripts see them: enough to add rules to a <style>.
  const sheets = new WeakMap();
  // A sheet that belongs to an element is being made.
  let sheeting = false;
  const sheetsIn = (tree) => tree.querySelectorAll("style, link[rel~=stylesheet]").map(sheetOf).filter(Boolean);
  class CSSRuleList extends Array { static get [Symbol.species]() { return Array; } item(i) { return this[i] || null; } get [Symbol.toStringTag]() { return "CSSRuleList"; } }
  const rulesOf = (text, sheet, parent) => { const l = new CSSRuleList(); for (const t of splitRules(text)) l.push(ruleOf(t, sheet, parent)); return l; };
  const oneRule = (text, sheet, parent) => { const l = rulesOf(text, sheet, parent); if (l.length !== 1) throw new DOMException("Failed to parse the rule '" + text + "'", "SyntaxError"); return l[0]; };
  const placeOf = (l, i, last) => { if (i > last || i < 0) throw new DOMException("The place " + i + " is beyond the end", "IndexSizeError"); return i; };
  class StyleSheet {
    get type() { return "text/css"; }
    get parentStyleSheet() { return null; }
    get title() { return (this.ownerNode && this.ownerNode.getAttribute("title")) || null; }
  }
  class MediaList extends Array { static get [Symbol.species]() { return Array; } get mediaText() { return this.join(", "); } item(i) { return this[i] || null; } appendMedium(m) { if (!this.includes(m)) this.push(m); } deleteMedium(m) { const i = this.indexOf(m); if (i >= 0) this.splice(i, 1); } toString() { return this.mediaText; } }
  const mediaList = (t) => { const l = new MediaList(); for (const m of String(t || "").split(",")) if (m.trim()) l.push(m.trim()); return l; };
  class CSSStyleSheet extends StyleSheet {
    constructor(o) { super(); this._made = !sheeting; this._rules = new CSSRuleList(); this._off = !!(o && o.disabled); this.media = mediaList(o && o.media); this.href = null; this.ownerNode = null; this.ownerRule = null; }
    get disabled() { return this.ownerNode ? nat.sheetOff(this.ownerNode[ID]) : this._off; }
    set disabled(v) { this._off = !!v; if (this.ownerNode) nat.sheetOff(this.ownerNode[ID], this._off); else this._write(); }
    get cssRules() { return this._rules; }
    get rules() { return this._rules; }
    insertRule(text, i = 0) {
      const l = this._rules;
      l.splice(placeOf(l, i, l.length), 0, oneRule(String(text), this, null));
      this._write();
      return i;
    }
    addRule(sel, text, i) { this.insertRule(sel + "{" + text + "}", i === undefined ? this._rules.length : i); return -1; }
    deleteRule(i) { this._rules.splice(placeOf(this._rules, i, this._rules.length - 1), 1); this._write(); }
    removeRule(i = 0) { this.deleteRule(i); }
    replaceSync(text) {
      if (!this._made) throw new DOMException("Only the text of a style sheet that a script made can be replaced", "NotAllowedError");
      const l = rulesOf(String(text), this, null).filter((r) => !(r instanceof CSSImportRule));
      this._rules.splice(0, Infinity, ...l);
      this._write();
    }
    replace(text) { try { this.replaceSync(text); return Promise.resolve(this); } catch (e) { return Promise.reject(e); } }
    _write() { if (this._made) shadow.adoptedBy(this); else if (this.ownerNode && this.ownerNode.localName === "style") nat.setText(this.ownerNode[ID], this._rules.map((r) => r._text).join("\n")); }
  }
  // `_text` is the rule as it was written, or as it was changed since.
  class CSSRule {
    constructor(text, sheet, parent) { this._text = text; this.parentStyleSheet = sheet; this.parentRule = parent || null; }
    get cssText() { return this._text; }
    set cssText(v) {}
    get type() { return this.constructor._type || 0; }
    _change(text) { this._text = text; if (this.parentRule) this.parentRule._gather(); else if (this.parentStyleSheet) this.parentStyleSheet._write(); }
    get _head() { return this._text.slice(0, this._text.indexOf("{")).trim(); }
    get _body() { return this._text.slice(this._text.indexOf("{") + 1, this._text.lastIndexOf("}")).trim(); }
  }
  class CSSGroupingRule extends CSSRule {
    constructor(...a) { super(...a); this._rules = rulesOf(this._body, this.parentStyleSheet, this); }
    get cssRules() { return this._rules; }
    get cssText() { return this._head + " {\n" + this._rules.map((r) => "  " + r.cssText + "\n").join("") + "}"; }
    insertRule(text, i = 0) { const l = this._rules; l.splice(placeOf(l, i, l.length), 0, oneRule(String(text), this.parentStyleSheet, this)); this._gather(); return i; }
    deleteRule(i) { this._rules.splice(placeOf(this._rules, i, this._rules.length - 1), 1); this._gather(); }
    _gather() { this._change(this._head + " {\n" + this._rules.map((r) => r._text).join("\n") + "\n}"); }
  }
  class CSSStyleRule extends CSSGroupingRule {
    constructor(text, sheet, parent) {
      super(text, sheet, parent);
      // Rules inside it come after its own declarations.
      const body = this._body, first = body.search(/[^;{}]*\{/);
      this._own = first < 0 ? body : body.slice(0, first);
      this._rules = rulesOf(first < 0 ? "" : body.slice(first), sheet, this);
      this._style = declarations(() => this._own, (s) => { this._own = s; this._gather(); }, this);
    }
    get selectorText() { return this._head; }
    set selectorText(v) { this._change(v + " {" + this._body + "}"); }
    get style() { return this._style; }
    set style(v) { this._style.cssText = v; }
    get cssText() { const s = this._style.cssText; return this._head + " { " + (s ? s + " " : "") + (this._rules.length ? this._rules.map((r) => r.cssText).join(" ") + " " : "") + "}"; }
    _gather() { this._change(this._head + " { " + this._own + (this._own && !/;\s*$/.test(this._own) ? ";" : "") + " " + this._rules.map((r) => r._text).join("\n") + " }"); }
  }
  class CSSConditionRule extends CSSGroupingRule { get conditionText() { return this._head.replace(/^@[\w-]+\s*/, ""); } }
  class CSSMediaRule extends CSSConditionRule { get media() { return mediaList(this.conditionText); } }
  class CSSSupportsRule extends CSSConditionRule {}
  class CSSContainerRule extends CSSConditionRule { get conditionText() { const t = super.conditionText; return t.replace(/(^|[\s(])(STYLE|SCROLL-STATE|AND|OR|NOT)(?=[\s(])/gi, (m) => m.toLowerCase()); } get containerQuery() { return this.conditionText.slice(this.containerName.length).trim(); } get containerName() { const m = /^(?!not[\s(]|style\(|scroll-state\()[^\s(]+/i.exec(this.conditionText); return m ? m[0] : ""; } get conditions() { return this.conditionText ? [Object.freeze({ name: this.containerName, query: this.containerQuery })] : []; } }
  class CSSStartingStyleRule extends CSSGroupingRule {}
  class CSSLayerBlockRule extends CSSGroupingRule { get name() { return this._head.replace(/^@layer\s*/, ""); } }
  class CSSLayerStatementRule extends CSSRule { get nameList() { return this._text.replace(/^@layer\s*|;$/g, "").split(",").map((n) => n.trim()); } }
  class CSSKeyframeRule extends CSSRule { constructor(...a) { super(...a); this._own = this._body; this._style = declarations(() => this._own, (s) => { this._own = s; this._change(this.keyText + " { " + s + " }"); }, this); } get keyText() { return this._head.split(",").map((k) => { k = k.trim().toLowerCase(); return k === "from" ? "0%" : k === "to" ? "100%" : k; }).join(", "); } set keyText(v) { this._change(v + " { " + this._own + " }"); } get style() { return this._style; } get cssText() { return this.keyText + " { " + this._style.cssText + " }"; } }
  class CSSKeyframesRule extends CSSGroupingRule { get name() { return this._head.replace(/^@(-webkit-)?keyframes\s*/i, "").replace(/^["']|["']$/g, ""); } appendRule(t) { this._rules.push(oneRule(String(t), this.parentStyleSheet, this)); this._gather(); } deleteRule(k) { const i = this._rules.findIndex((r) => r.keyText === k); if (i >= 0) { this._rules.splice(i, 1); this._gather(); } } findRule(k) { return this._rules.find((r) => r.keyText === k) || null; } get length() { return this._rules.length; } }
  class CSSFontFaceRule extends CSSRule { constructor(...a) { super(...a); this._own = this._body; this._style = declarations(() => this._own, (s) => { this._own = s; this._change("@font-face { " + s + " }"); }, this); } get style() { return this._style; } get cssText() { return "@font-face { " + this._style.cssText + " }"; } }
  class CSSImportRule extends CSSRule { get href() { const m = /(?:url\(\s*)?["']?([^"')\s;]+)/.exec(this._text.replace(/^@import\s*/i, "")); return m ? m[1] : ""; } get media() { return mediaList(this._text.replace(/^@import\s*(url\([^)]*\)|"[^"]*"|'[^']*')\s*|;$/gi, "")); } get styleSheet() { return null; } }
  class CSSNamespaceRule extends CSSRule {}
  class CSSPropertyRule extends CSSRule {
    get name() { return this._head.replace(/^@property\s*/i, ""); }
    _of(n) { return nat.style("get", this._body.replace(/(^|;)\s*([\w-]+)\s*:/g, (m, a, k) => a + "--" + k.toLowerCase() + ":"), "--" + n); }
    get syntax() { return this._of("syntax").replace(/^["']|["']$/g, ""); }
    get inherits() { return this._of("inherits") === "true"; }
    get initialValue() { return this._of("initial-value") || null; }
    get cssText() { const v = this.initialValue; return "@property " + this.name + " { syntax: " + JSON.stringify(this.syntax) + "; inherits: " + this.inherits + ";" + (v === null ? "" : " initial-value: " + v + ";") + " }"; }
  }
  const KINDS = [[/^@media\b/i, CSSMediaRule, 4], [/^@supports\b/i, CSSSupportsRule, 12], [/^@container\b/i, CSSContainerRule, 0], [/^@starting-style\b/i, CSSStartingStyleRule, 0], [/^@layer\b[^{]*;?$/i, CSSLayerStatementRule, 0], [/^@layer\b/i, CSSLayerBlockRule, 0], [/^@(-webkit-)?keyframes\b/i, CSSKeyframesRule, 7], [/^@font-face\b/i, CSSFontFaceRule, 5], [/^@import\b/i, CSSImportRule, 3], [/^@namespace\b/i, CSSNamespaceRule, 10], [/^@property\b/i, CSSPropertyRule, 0]];
  for (const [, cls, type] of KINDS) cls._type = type;
  CSSStyleRule._type = 1; CSSKeyframeRule._type = 8;
  const ruleClasses = { StyleSheet, CSSStyleSheet, CSSRuleList, MediaList, CSSRule, CSSGroupingRule, CSSStyleRule, CSSConditionRule, CSSKeyframeRule };
  for (const [, cls] of KINDS) ruleClasses[cls.name] = cls;
  for (const [k, v] of Object.entries({ STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, MARGIN_RULE: 9, NAMESPACE_RULE: 10, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12, FONT_FEATURE_VALUES_RULE: 14 })) { CSSRule[k] = v; CSSRule.prototype[k] = v; }
  function ruleOf(text, sheet, parent) {
    if (parent instanceof CSSKeyframesRule) return new CSSKeyframeRule(text, sheet, parent);
    if (text[0] !== "@") return new CSSStyleRule(text, sheet, parent);
    const kind = KINDS.find(([re]) => re.test(text));
    return new (kind ? kind[1] : CSSRule)(text, sheet, parent);
  }
  function splitRules(text) {
    const out = [];
    let depth = 0, start = 0, quote = "";
    text = String(text).replace(/\/\*[^]*?\*\//g, "");
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (quote) { if (c === quote) quote = ""; continue; }
      if (c === '"' || c === "'") quote = c;
      else if (c === "{") depth++;
      else if ((c === "}" && --depth <= 0) || (c === ";" && depth === 0)) { const r = text.slice(start, i + 1).trim(); if (r && r !== ";") out.push(r); start = i + 1; depth = 0; }
    }
    return out;
  }
  function sheetOf(el) {
    if (!el.isConnected) return null;
    let s = sheets.get(el);
    const text = el.localName === "style" ? el.textContent : "";
    if (!s || (s._text !== undefined && s._text !== text && text !== s._rules.map((r) => r._text).join("\n"))) {
      sheeting = true;
      s = new CSSStyleSheet();
      sheeting = false;
      s.media = mediaList(el.getAttribute("media"));
      s._rules = rulesOf(text, s, null);
      s._text = text;
      s.ownerNode = el;
      s.href = el.localName === "link" ? el.href || null : null;
      sheets.set(el, s);
    }
    return s;
  }

  class DOMException extends Error {
    constructor(m, n) { super(m === undefined ? "" : String(m)); Object.defineProperty(this, "name", { value: n === undefined ? "Error" : String(n && typeof n === "object" ? n.name ?? "Error" : n), configurable: true }); if (n && typeof n === "object" && "cause" in n) this.cause = n.cause; }
  }

  // --------------------------------------------------------------- document
  const docIds = () => nat.docIds();
  // The page is number 0; others are made by scripts to read HTML or XML in.
  const kinds = new Map(); // id -> type, of those that aren't text/html
  const partOf = (d, re) => { for (let c = d.documentElement && d.documentElement.firstElementChild; c; c = c.nextElementSibling) if (re.test(c.localName)) return c; return null; };
  class Document extends Node {
    constructor(id) {
      const fresh = id === undefined;
      if (fresh) id = nat.newDoc("<x/>", true)[0];
      super(id);
      if (id === 0) { this.readyState = "loading"; return; }
      Object.defineProperty(this, "readyState", { value: "complete" });
      others++;
      if (fresh) { wrappers.set(id, this); kinds.set(id, "application/xml"); this.firstChild.remove(); }
    }
    get currentScript() { return this[ID] === 0 ? wrap(nat.env("script")) : null; }
    get documentElement() { return this[ID] === 0 ? wrap(docIds()[1]) : wrap(nat.near(this[ID], 4)); }
    get head() { return this[ID] === 0 ? wrap(docIds()[2]) : partOf(this, /^head$/); }
    get body() { return this[ID] === 0 ? wrap(docIds()[3]) : partOf(this, /^(body|frameset)$/); }
    set body(v) { const b = this.body; if (b) b.replaceWith(v); else this.documentElement.appendChild(v); }
    get title() { const t = this.querySelector("title"); return t ? t.textContent.replace(/[\t\n\f\r ]+/g, " ").trim() : ""; }
    set title(v) {
      let t = this.querySelector("title");
      if (!t) { t = this.createElement("title"); if (this.head) this.head.appendChild(t); }
      t.textContent = String(v);
    }
    get children() { const h = this.documentElement; return list(h ? [h[ID]] : []); }
    get firstElementChild() { return this.documentElement; }
    getElementById(i) { return this[ID] === 0 ? wrap(nat.byId(String(i))) : i === "" ? null : wrap(nat.qs(this[ID], "#" + cssIdent(i))); }
    querySelector(s) { return wrap(nat.qs(this[ID], String(s))); }
    querySelectorAll(s) { return list(nat.qsa(this[ID], String(s))); }
    getElementsByTagName(t) { return liveElements(() => nat.qsa(this[ID], cssEscape(t))); }
    getElementsByTagNameNS(ns, t) { return this.getElementsByTagName(t); }
    getElementsByClassName(c) { return liveElements(() => nat.qsa(this[ID], classSelector(c))); }
    getElementsByName(n) { return this.querySelectorAll('[name="' + String(n).replace(/"/g, '\\"') + '"]'); }
    createElement(t) { return wrap(nat.create(String(t))); }
    createElementNS(ns, t) {
      const id = nat.create(String(t).replace(/^.*:/, ""));
      if (ns && ns !== HTML_NS) { namespaces.set(id, String(ns)); nat.space(id, spaceNumber(String(ns))); }
      return wrap(id);
    }
    createAttribute(n) { return new Attr(String(n).toLowerCase(), null); }
    createAttributeNS(ns, n) { return new Attr(String(n), null); }
    createCDATASection(t) { return this.createTextNode(t); }
    createProcessingInstruction(t, d) { return this.createComment(t + " " + d); }
    importNode(n, deep) { if (!isAbroad(n)) return n.cloneNode(deep); const c = wrap(bring(n, true)); return deep ? c : c.cloneNode(false); }
    adoptNode(n) { if (isAbroad(n)) { bring(n, false); return n; } if (n.parentNode) n.remove(); return n; }
    createTextNode(t) { return wrap(nat.createText(String(t), false)); }
    createComment(t) { return wrap(nat.createText(String(t), true)); }
    createDocumentFragment() { return new DocumentFragment(); }
    createEvent(kind) {
      const C = { beforeunloadevent: G.BeforeUnloadEvent, compositionevent: G.CompositionEvent, customevent: CustomEvent, devicemotionevent: G.DeviceMotionEvent, deviceorientationevent: G.DeviceOrientationEvent, dragevent: G.DragEvent, event: Event, events: Event, focusevent: FocusEvent, hashchangeevent: HashChangeEvent, htmlevents: Event, keyboardevent: KeyboardEvent, messageevent: MessageEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, storageevent: StorageEvent, svgevents: Event, textevent: G.CompositionEvent, uievent: UIEvent, uievents: UIEvent }[String(kind).toLowerCase()];
      if (!C) throw new DOMException(`"${kind}" is not a kind of event`, "NotSupportedError");
      const e = new C("");
      e._begun = false;
      return e;
    }
    createRange() { return new dom.api.Range(); }
    createTreeWalker(root, show, filter) { return new TreeWalker(root, show, filter); }
    get implementation() { return implementation; }
    get styleSheets() { return sheetsIn(this); }
    get doctype() { return wrap(nat.children(this[ID]).find((c) => nat.nodeType(c) === 10)); }
    get fonts() { return { ready: Promise.resolve(), status: "loaded", check: () => true, load: () => Promise.resolve([]), addEventListener() {}, removeEventListener() {}, forEach() {}, add() {}, size: 0 }; }
    get lastModified() { return "01/01/1970 00:00:00"; }
    get contentType() { return kinds.get(this[ID]) || (this[ID] === 0 && nat.env("xhtml") ? "application/xhtml+xml" : "text/html"); }
    get charset() { return "UTF-8"; }
    get inputEncoding() { return "UTF-8"; }
    get dir() { return this.documentElement ? this.documentElement.dir : ""; }
    get pointerLockElement() { return null; }
    get childElementCount() { return this.children.length; }
    get lastElementChild() { return this.documentElement; }
    get anchors() { return this.querySelectorAll("a[name]"); }
    get embeds() { return this.querySelectorAll("embed"); }
    get all() { return this.querySelectorAll("*"); }
    get [Symbol.toStringTag]() { return "HTMLDocument"; }
    get activeElement() { if (this[ID] !== 0) return this.body; return shadow.retarget(focusedNow(), document) || this.body; }
    hasFocus() { return true; }
    get cookie() { return this[ID] === 0 ? nat.env("cookie") : ""; }
    set cookie(v) { if (this[ID] === 0) out("cookie", String(v)); }
    get location() { return this[ID] === 0 ? location : null; }
    set location(v) { location.href = v; }
    get URL() { return location.href; }
    get documentURI() { return location.href; }
    get referrer() { return this[ID] === 0 ? nat.env("referrer") || "" : ""; }
    get domain() { return location.hostname; }
    get defaultView() { return this[ID] === 0 ? G : null; }
    get visibilityState() { return this.hidden ? "hidden" : "visible"; }
    get hidden() { return this[ID] !== 0 || nat.env("away"); }
    get compatMode() { return "CSS1Compat"; }
    get characterSet() { return "UTF-8"; }
    get forms() { return keep(3, this, () => liveElements(() => nat.qsa(this[ID], "form"))); }
    get images() { return elements(nat.qsa(this[ID], "img")); }
    get links() { return elements(nat.qsa(this[ID], "a[href]")); }
    get scripts() { return elements(nat.qsa(this[ID], "script")); }
    write(...s) {
      // While the page loads, what a script writes goes right after it. All
      // it has written so far is read again, as tags may come in pieces.
      if (this[ID] === 0 && opened) {
        opened.text += s.join("");
        // Tags may come in pieces: all is read again, unless scripts have
        // begun to work with what is there.
        if (opened.version !== -1 && opened.version !== version && this.body) {
          const last = this.body.lastChild;
          nat.insertHTML(this.body[ID], 2, s.join(""));
          startScripts(last ? following(last) : [...this.body.childNodes]);
          return;
        }
        for (const n of [...this.childNodes]) n.remove();
        const [d] = [].concat(nat.newDoc(opened.text, false));
        for (const n of [...wrap(d).childNodes]) nat.insert(0, n[ID], -1);
        version++;
        opened.version = version;
        startScripts([...this.childNodes]);
        return;
      }
      const at = this.currentScript, b = this.body;
      if (!at || !at.parentNode || this.readyState !== "loading") {
        if (b) { const last = b.lastChild; nat.insertHTML(b[ID], 2, s.join("")); startScripts(last ? following(last) : [...b.childNodes]); }
        return;
      }
      if (!written || written.at !== at) written = { at, text: "", nodes: [], ran: 0 };
      written.text += s.join("");
      for (const n of written.nodes) n.remove();
      const end = at.nextSibling;
      nat.insertHTML(at[ID], 3, written.text);
      written.nodes = [];
      for (let n = at.nextSibling; n && n !== end; n = n.nextSibling) written.nodes.push(n);
      if (at.parentNode === this.head && b) {
        // The first thing that is not for the head begins the body.
        const i = written.nodes.findIndex((n) => n.nodeType === 1 ? !/^(base|link|meta|title|noscript|style|script|template)$/.test(n.localName) : n.nodeType === 3 && /\S/.test(n.data));
        if (i >= 0) b.prepend(...written.nodes.slice(i));
      }
      const whole = (written.text.match(/<\/script\s*>/gi) || []).length;
      if (whole > written.ran) {
        const w = written;
        w.whole = whole;
        // Its nodes are other ones after each piece.
        if (!turns.includes(w.turn)) startTurn((w.turn = { shift: () => (w.ran < w.whole ? scriptsIn(w.nodes)[w.ran++] : null) }));
      }
    }
    writeln(...s) { this.write(...s, "\n"); }
    // A page that is there already gets to be another one. Mostly done to the
    // empty page of a frame.
    open(...a) {
      if (a.length > 2) return G.open(...a);
      if (this[ID] !== 0 || opened || (this.readyState === "loading" && this.currentScript)) return this;
      for (const n of [...this.childNodes]) n.remove();
      opened = { text: "", version: -1 };
      this.readyState = "loading";
      return this;
    }
    close() {
      if (this[ID] !== 0 || !opened) return;
      if (!opened.text) this.write("");
      // Its scripts come first.
      if (keeper !== null || turns.length) { opened.closing = true; return; }
      opened = null;
      this.readyState = "complete";
      addTimer(() => {
        dispatchEvent(document, new Event("DOMContentLoaded", { bubbles: true }));
        dispatchEvent(G, new Event("load"));
        nat.ask("window-written", 0);
      }, 0, [], false);
    }
    execCommand(what, ui, value) { what = String(what).toLowerCase(); return /^(copy|cut)$/.test(what) ? clip.command(what) : this === document && editor.command(what, value); }
    getSelection() { return G.getSelection(); }
  }
  // What the script now running has written into the page.
  let written = null, opened = null;
  const following = (n) => { const l = []; while ((n = n.nextSibling)) l.push(n); return l; };
  // Markup's own scripts don't run; new copies of them do.
  const scriptsIn = (nodes) => nodes.flatMap((n) => (n.nodeType !== 1 ? [] : n.localName === "script" ? [n] : [...n.querySelectorAll("script")]));
  // They run one after the other: a script that comes from a file keeps those
  // written after it waiting. `turns` gives what is left, `awaited` are the
  // elements whose files are on their way, `keeper` is the one that keeps
  // the others.
  const turns = [], awaited = new Set();
  let keeper = null;
  function startScripts(nodes, from) { startTurn(scriptsIn(nodes).slice(from || 0)); }
  function startTurn(list) {
    // What a script writes comes before what follows the script.
    if (keeper !== null && document.currentScript === wrap(keeper)) keeper = null;
    if (keeper !== null) { turns.push(list); return; }
    turns.unshift(list);
    runTurns(turns.length - 1);
  }
  function runTurns(until) {
    while (keeper === null && turns.length > until) {
      const old = turns[0].shift();
      if (!old) { turns.shift(); continue; }
      if (!old.parentNode) continue;
      const s = document.createElement("script"), attr = (k) => nat.getAttr(s[ID], k);
      for (const a of nat.attrNames(old[ID])) nat.setAttr(s[ID], a, nat.getAttr(old[ID], a));
      s.textContent = old.textContent;
      const waits = attr("src") !== null && attr("async") === null && attr("defer") === null && attr("nomodule") === null && /^\s*((text|application)\/(x-)?(java|ecma)script|text\/jscript|)\s*$/i.test(attr("type") || "");
      if (waits && old.isConnected) { keeper = s[ID]; awaited.add(keeper); }
      old.parentNode.replaceChild(s, old);
    }
    if (keeper === null && !turns.length && opened && opened.closing) document.close();
  }
  // The file of a written script is here and has run, or won't come.
  function fileCame(id) {
    if (!awaited.delete(id)) return;
    if (keeper === id) keeper = null;
    runTurns(0);
  }
  // Walking the tree.
  const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
  class TreeWalker {
    constructor(root, show, filter) {
      this.root = this.currentNode = root;
      this.whatToShow = show === undefined || show === null ? 0xffffffff : show;
      this.filter = filter || null;
    }
    _test(n) {
      if (!((this.whatToShow >>> (n.nodeType - 1)) & 1)) return 3;
      const f = this.filter;
      return f ? (typeof f === "function" ? f(n) : f.acceptNode(n)) : 1;
    }
    _step(d) {
      // The next (or previous) node in document order that passes.
      let n = this.currentNode;
      if (d > 0) {
        let skip = false;
        for (;;) {
          let next = skip ? null : n.firstChild;
          while (!next) { if (!n || n === this.root) return null; next = n.nextSibling; if (!next) n = n.parentNode; }
          n = next;
          const r = this._test(n);
          if (r === 1) return (this.currentNode = n);
          skip = r === 2;
        }
      }
      while (n !== this.root) {
        let p = n.previousSibling;
        if (p) { while (p.lastChild && this._test(p) !== 2) p = p.lastChild; n = p; } else n = n.parentNode;
        if (!n) return null;
        if (this._test(n) === 1) return (this.currentNode = n);
      }
      return null;
    }
    nextNode() { return this._step(1); }
    previousNode() { return this._step(-1); }
    parentNode() { let n = this.currentNode; while (n && n !== this.root) { n = n.parentNode; if (n && this._test(n) === 1) return (this.currentNode = n); } return null; }
    _child(first) { for (let c = first ? this.currentNode.firstChild : this.currentNode.lastChild; c; c = first ? c.nextSibling : c.previousSibling) if (this._test(c) === 1) return (this.currentNode = c); return null; }
    firstChild() { return this._child(true); }
    lastChild() { return this._child(false); }
    _side(d) { let n = this.currentNode; if (n === this.root) return null; while ((n = d > 0 ? n.nextSibling : n.previousSibling)) if (this._test(n) === 1) return (this.currentNode = n); return null; }
    nextSibling() { return this._side(1); }
    previousSibling() { return this._side(-1); }
  }
  const document = new Document(0);
  wrappers.set(document[ID], document);

  // A document apart from the page.
  const readDocument = (text, type) => {
    const xml = type !== "text/html";
    let l = nat.newDoc(text, xml);
    if (typeof l === "string") {
      l = nat.newDoc('<html xmlns="' + HTML_NS + '"><body><parsererror></parsererror></body></html>', true);
      wrap(nat.qs(l[0], "parsererror")).textContent = "This page contains the following errors: " + (typeof l === "string" ? l : "it is not well-formed");
    }
    for (let i = 1; i < l.length; i += 2) xmlNames.set(l[i], l[i + 1]);
    if (xml) kinds.set(l[0], type);
    const d = wrap(l[0]);
    standards.at(d, document.URL);
    return d;
  };
  const implementation = {
    createHTMLDocument(t) { const d = readDocument("<!DOCTYPE html><html><head></head><body></body></html>", "text/html"); if (t !== undefined) d.title = String(t); return d; },
    createDocument(ns, name) {
      const d = readDocument("<" + (name || "x") + (ns ? ' xmlns="' + ns + '"' : "") + "/>", "application/xml");
      if (!name) d.documentElement.remove(); else if (ns) d.documentElement.removeAttribute("xmlns");
      return d;
    },
    createDocumentType: (name) => ({ nodeType: 10, name, nodeName: name, publicId: "", systemId: "" }), hasFeature: () => true,
  };
  class DOMParser {
    parseFromString(text, type) {
      type = String(type);
      if (!/^(text\/html|text\/xml|application\/xml|application\/xhtml\+xml|image\/svg\+xml)$/.test(type)) throw new TypeError("The type " + type + " is not one that can be read");
      return readDocument(String(text), type);
    }
  }
  // An empty one of the given kind.
  const newDocument = (type) => { const id = nat.newDoc("<x/>", true)[0], d = wrap(id); d.firstChild.remove(); kinds.set(id, type); return d; };
  class XMLSerializer { serializeToString(n) { if (!(n instanceof Node) && !(n instanceof Attr)) throw new TypeError("The value is not a node"); return standards.serialize(n); } }

  // Changes to the tree, for those who watch it. All go through the natives.
  const watchers = new Set();
  let flushing = false;
  // In another world somebody watches, too; and what these are to be told.
  let foreignWatch = false, outbox = [];
  const seen = () => watchers.size || foreignWatch;
  const tell = (id, record) => {
    if (foreignWatch) {
      outbox.push([id, record.type, record.attributeName ?? null, record.oldValue ?? null, record.added || [], record.removed || [], record.before ?? -1, record.after ?? -1]);
      if (outbox.length === 1) microtask(() => { const l = outbox; outbox = []; nat.worlds("mutated", JSON.stringify(l)); });
    }
    witness(id, record);
  };
  const witness = (id, { added = [], removed = [], before = -1, after = -1, ...record }) => {
    if (!watchers.size) return;
    const path = [];
    for (let i = id; i >= 0; i = nat.parent(i)) path.push(i);
    for (const w of watchers) for (const [t, o] of w._targets) {
      const at = path.indexOf(t);
      if (at < 0 || (at > 0 && !o.subtree) || !o[record.type]) continue;
      if (record.type === "attributes" && o.attributeFilter && !o.attributeFilter.includes(record.attributeName)) continue;
      w._records.push({ addedNodes: list(added), removedNodes: list(removed), previousSibling: before < 0 ? null : wrap(before), nextSibling: after < 0 ? null : wrap(after), attributeName: null, attributeNamespace: null, target: wrap(id), ...record, oldValue: o[record.type === "attributes" ? "attributeOldValue" : "characterDataOldValue"] ? record.oldValue : null });
      if (!flushing) { flushing = true; microtask(flush); }
      break;
    }
  };
  const flush = () => {
    flushing = false;
    const slots = shadow.slotsChanged();
    for (const w of [...watchers]) { const r = w.takeRecords(); if (r.length) try { w._cb.call(w, r, w); } catch (e) { reportError(e); } }
    for (const id of slots) dispatchEvent(wrap(id), new Event("slotchange", { bubbles: true }));
  };
  // What is in slots may change: that is told together with the rest.
  const stir = () => { if (!flushing) { flushing = true; microtask(flush); } };
  const watch = () => {
    const raw = { ...nat };
    nat.setAttr = (id, n, v) => {
      if (!seen()) return raw.setAttr(id, n, v);
      const oldValue = raw.getAttr(id, n);
      raw.setAttr(id, n, v);
      tell(id, { type: "attributes", attributeName: String(n).toLowerCase(), oldValue });
    };
    nat.removeAttr = (id, n) => {
      const oldValue = seen() ? raw.getAttr(id, n) : null;
      raw.removeAttr(id, n);
      if (oldValue !== null) tell(id, { type: "attributes", attributeName: String(n).toLowerCase(), oldValue });
    };
    nat.insert = (p, c, r) => {
      if (!seen()) return raw.insert(p, c, r);
      const was = raw.parent(c);
      if (was >= 0) tell(was, { type: "childList", removed: [c], before: raw.near(c, 3), after: raw.near(c, 2) });
      raw.insert(p, c, r);
      const kids = raw.children(p), i = kids.indexOf(c);
      tell(p, { type: "childList", added: [c], before: kids[i - 1], after: kids[i + 1] });
    };
    nat.detach = (c) => {
      const was = seen() ? raw.parent(c) : -1;
      const before = was >= 0 ? raw.near(c, 3) : -1, after = was >= 0 ? raw.near(c, 2) : -1;
      raw.detach(c);
      if (was >= 0) tell(was, { type: "childList", removed: [c], before, after });
    };
    for (const k of ["setInnerHTML", "setText"]) nat[k] = (id, v, w) => {
      if (!seen()) return raw[k](id, v, w);
      if (raw.nodeType(id) !== 1) { const oldValue = raw.text(id); raw[k](id, v, w); return tell(id, { type: "characterData", oldValue }); }
      const old = raw.children(id);
      raw[k](id, v, w);
      const now = raw.children(id);
      if (old.length || now.length) tell(id, { type: "childList", removed: [...old], added: [...now] });
    };
    nat.insertHTML = (id, w, h) => {
      const p = w === 0 || w === 3 ? raw.parent(id) : id;
      const old = seen() && p >= 0 ? raw.children(p) : null;
      raw.insertHTML(id, w, h);
      if (old) { const now = raw.children(p), added = now.filter((c) => !old.includes(c)), i = now.indexOf(added[0]); if (added.length) tell(p, { type: "childList", added, before: now[i - 1], after: now[i + added.length] }); }
    };
  };
  let watching = false;
  class MutationObserver {
    constructor(cb) { if (typeof cb !== "function") throw new TypeError("The callback is not a function"); this._cb = cb; this._targets = new Map(); this._records = []; }
    observe(n, o) {
      o = { ...o };
      if (o.attributes === undefined && (o.attributeFilter || o.attributeOldValue)) o.attributes = true;
      if (o.characterData === undefined && o.characterDataOldValue) o.characterData = true;
      if (!o.childList && !o.attributes && !o.characterData) throw new TypeError("Nothing to observe");
      if (!watching) { watching = true; watch(); }
      this._targets.set(idOf(n), o);
      if (crossing && !watchers.size) nat.worlds("watch");
      watchers.add(this);
    }
    disconnect() { watchers.delete(this); this._targets.clear(); this._records = []; }
    takeRecords() { const r = this._records; this._records = []; return r; }
  }

  // ----------------------------------------------------------------- window
  // URL and URLSearchParams, on the address reader the browser itself uses.
  const listOfPairs = (p) => { const l = []; for (let i = 0; i + 1 < p.length; i += 2) l.push([p[i], p[i + 1]]); return l; };
  let ownParams;
  class URLSearchParams {
    #l = []; #changed = null;
    static { ownParams = (text, changed) => { const p = new URLSearchParams(text); p.#changed = changed; return { p, set: (t) => { p.#l = listOfPairs(nat.form(t)); } }; }; }
    constructor(init) {
      if (init === undefined) return;
      if (init !== null && (typeof init === "object" || typeof init === "function")) {
        if (init instanceof URLSearchParams) this.#l = init.#l.map((e) => [...e]);
        else if (typeof init[Symbol.iterator] === "function") for (const e of init) { const p = [...e]; if (p.length !== 2) throw new TypeError("A parameter is a name and a value"); this.#l.push([String(p[0]), String(p[1])]); }
        else for (const k of Reflect.ownKeys(init)) { const d = Reflect.getOwnPropertyDescriptor(init, k); if (d && d.enumerable) this.#l.push([String(k), String(init[k])]); }
      } else this.#l = listOfPairs(nat.form(String(init).replace(/^\?/, "")));
    }
    #tell() { if (this.#changed) this.#changed(this.toString()); }
    get size() { return this.#l.length; }
    get(k) { k = String(k); const e = this.#l.find((x) => x[0] === k); return e ? e[1] : null; }
    getAll(k) { k = String(k); return this.#l.filter((x) => x[0] === k).map((x) => x[1]); }
    has(k, v) { k = String(k); return this.#l.some((x) => x[0] === k && (v === undefined || x[1] === String(v))); }
    set(k, v) { k = String(k); v = String(v); const i = this.#l.findIndex((x) => x[0] === k); if (i < 0) this.#l.push([k, v]); else { this.#l[i][1] = v; this.#l = this.#l.filter((x, j) => j <= i || x[0] !== k); } this.#tell(); }
    append(k, v) { this.#l.push([String(k), String(v)]); this.#tell(); }
    delete(k, v) { k = String(k); this.#l = this.#l.filter((x) => x[0] !== k || (v !== undefined && x[1] !== String(v))); this.#tell(); }
    sort() { this.#l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this.#tell(); }
    forEach(f, t) { for (let i = 0; i < this.#l.length; i++) f.call(t, this.#l[i][1], this.#l[i][0], this); }
    *entries() { for (let i = 0; i < this.#l.length; i++) yield [...this.#l[i]]; }
    *keys() { for (let i = 0; i < this.#l.length; i++) yield this.#l[i][0]; }
    *values() { for (let i = 0; i < this.#l.length; i++) yield this.#l[i][1]; }
    toString() { return nat.formText(this.#l.flat()); }
    get [Symbol.toStringTag]() { return "URLSearchParams"; }
  }
  Object.defineProperty(URLSearchParams.prototype, Symbol.iterator, { value: URLSearchParams.prototype.entries, writable: true, configurable: true });
  const PARTS = ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
  class URL {
    #p; #params = null;
    static { URL.part = (u, i) => u.#p[i]; URL.change = (u, k, v) => {
      const p = nat.urlSet(u.#p[0], k, String(v));
      if (p === null) { if (k === "href") throw new TypeError("Invalid URL"); return; }
      u.#p = p;
      if (u.#params && (k === "search" || k === "href")) u.#params.set(p[8].slice(1));
    }; }
    constructor(u, base) {
      this.#p = nat.url(String(u), base === undefined ? null : String(base));
      if (this.#p === null) throw new TypeError("Failed to construct 'URL': Invalid URL");
    }
    get searchParams() {
      if (!this.#params) this.#params = ownParams(this.#p[8], (t) => { this.#p = nat.urlSet(this.#p[0], "search", t); });
      return this.#params.p;
    }
    toString() { return this.#p[0]; }
    toJSON() { return this.#p[0]; }
    static canParse(u, b) { return nat.url(String(u), b === undefined ? null : String(b)) !== null; }
    static parse(u, b) { return URL.canParse(u, b) ? new URL(u, b) : null; }
    get [Symbol.toStringTag]() { return "URL"; }
  }
  {
    const { part, change } = URL;
    delete URL.part; delete URL.change;
    PARTS.forEach((k, i) => Object.defineProperty(URL.prototype, k, { get() { return part(this, i); }, set: k === "origin" ? undefined : function (v) { change(this, k, v); }, enumerable: true, configurable: true }));
  }
  // What addresses on the page are relative to.
  const baseURL = () => {
    const here = nat.env("base") ?? nat.env("url"), id = nat.qs(0, "base[href]");
    const p = id >= 0 ? nat.url(nat.getAttr(id, "href"), here) : null;
    return p === null ? here : p[0];
  };
  const resolve = (u) => { u = String(u); const p = nat.url(u, baseURL()); return p === null ? u : p[0]; };
  // A new `#…` on the same page is told, not loaded.
  function goToHash(url, replace) {
    const old = nat.env("url");
    if (url === old) return;
    out(replace ? "hash-replace" : "hash", url);
    state = null;
    addTimer(() => movedWithin(old, url), 0, [], false);
  }
  function movedWithin(oldURL, newURL) {
    const state = current();
    dispatchEvent(G, new PopStateEvent("popstate", { state }));
    if (oldURL.replace(/^[^#]*/, "") !== newURL.replace(/^[^#]*/, "")) dispatchEvent(G, new HashChangeEvent("hashchange", { oldURL, newURL }));
  }
  const go = (v, replace) => {
    const to = resolve(v), here = nat.env("url");
    if (to.includes("#") && to.replace(/#.*$/, "") === here.replace(/#.*$/, "")) goToHash(to, replace); else out("navigate", to, replace);
  };
  const location = {
    get href() { return nat.env("url"); },
    set href(v) { go(v, false); },
    assign(v) { go(v, false); },
    replace(v) { go(v, true); },
    reload() { out("reload"); },
    toString() { return this.href; },
  };
  for (const k of ["protocol", "host", "hostname", "port", "pathname", "search", "hash", "origin"]) {
    Object.defineProperty(location, k, {
      get() { return new URL(nat.env("url"))[k]; },
      set(v) {
        const u = new URL(nat.env("url"));
        if (k === "hash") { goToHash(u.href.replace(/#.*$/, "") + String(v).replace(/^#?/, "#")); return; }
        u[k] = String(v);
        out("navigate", u.href, false);
      },
    });
  }
  // `history.state`, read from the browser when a script first asks.
  let state;
  const current = () => (state === undefined ? (state = JSON.parse(nat.env("state"))) : state);
  const remember = (kind, s, u) => {
    const text = JSON.stringify(s === undefined ? null : s);
    const url = u !== undefined && u !== null ? resolve(u) : nat.env("url");
    if (new URL(url).origin !== location.origin && url !== nat.env("url")) throw new DOMException("The address is of another site", "SecurityError");
    out(kind, url + "\n" + (text === undefined ? "null" : text));
    state = s === undefined ? null : copyOf(s);
  };
  const history = {
    get length() { return nat.env("historyLength"); },
    get state() { return current(); },
    pushState(s, t, u) { remember("push", s, u); },
    replaceState(s, t, u) { remember("replace", s, u); },
    back() { out("history", -1); }, forward() { out("history", 1); }, go(n) { if (n) out("history", n); else out("reload"); },
    scrollRestoration: "auto",
  };

  // Kept for the site while CoGgg runs; never written to disk.
  class Storage {
    constructor(area) { Object.defineProperty(this, "_a", { value: area }); }
    get length() { return nat.store("keys", this._a).length; }
    key(i) { const k = nat.store("keys", this._a)[i]; return k === undefined ? null : k; }
    getItem(k) { return nat.store("get", this._a, String(k)); }
    setItem(k, v) {
      k = String(k); v = String(v);
      const old = this.getItem(k);
      if (!nat.store("set", this._a, k, v)) throw new DOMException("The storage is full", "QuotaExceededError");
      stored(this._a, k, old, v);
    }
    removeItem(k) { k = String(k); const old = this.getItem(k); nat.store("remove", this._a, k); stored(this._a, k, old, null); }
    clear() { const had = this.length; nat.store("clear", this._a); if (had) stored(this._a, null, null, undefined); }
  }
  // `localStorage.name` is the same as `getItem("name")`.
  const storage = (area) => new Proxy(new Storage(area), {
    get(t, k) { if (typeof k === "symbol" || k in t) { const v = t[k]; return typeof v === "function" ? v.bind(t) : v; } const v = t.getItem(k); return v === null ? undefined : v; },
    set(t, k, v) { t.setItem(k, v); return true; },
    has(t, k) { return k in t || (typeof k === "string" && t.getItem(k) !== null); },
    deleteProperty(t, k) { t.removeItem(k); return true; },
    ownKeys(t) { return [...nat.store("keys", t._a), "_a"]; },
    getOwnPropertyDescriptor(t, k) { if (k === "_a") return Reflect.getOwnPropertyDescriptor(t, k); const v = t.getItem(k); return v === null ? undefined : { value: v, enumerable: true, configurable: true, writable: true }; },
  });

  // Timers. Due times are page milliseconds (performance.now()).
  let timerSeq = 1;
  // In the order they run in.
  const timers = [], byNumber = new Map();
  const timerPlace = (t) => {
    let from = 0, to = timers.length;
    while (from < to) { const m = (from + to) >> 1, o = timers[m]; if (o.due < t.due || (o.due === t.due && o.id < t.id)) from = m + 1; else to = m; }
    return from;
  };
  const plan = (t) => { byNumber.set(t.id, t); timers.splice(timerPlace(t), 0, t); };
  const addTimer = (fn, ms, args, repeat) => {
    if (typeof fn !== "function") { const code = String(fn); fn = nat.allowed() ? () => (0, eval)(code) : () => {}; }
    const delay = Math.max(0, Number(ms) || 0);
    const id = timerSeq++;
    plan({ id, due: nat.env("now") + delay, fn, args, repeat: repeat ? Math.max(4, delay) : 0 });
    return id;
  };
  // Things to do as soon as may be, each on its own; and what to do once the
  // scripts that are running now are done.
  let ready = [], begunAt = 0, later = [];
  const soon = (f) => { ready.push(f); };
  const after = (f) => { later.push(f); };
  const endTurn = () => { if (later.length) { const l = later; later = []; for (const f of l) f(); } };
  const clearTimer = (id) => {
    const t = byNumber.get(id);
    if (!t) return;
    byNumber.delete(id);
    const i = timerPlace(t);
    if (timers[i] === t) timers.splice(i, 1);
  };

  // Tell the page of an error: whether it wants no more said about it.
  function tellError(e, note) {
    let msg, at = null;
    try { msg = String(e); at = /(?:\(|at )([^()\s]*):(\d+):(\d+)/.exec((e && e.stack) || ""); if (at && at[1] === "<anonymous>") at[1] = ""; } catch (x) { msg = "an error"; }
    if (note) out("error", msg + (at ? " (" + at[1] + ":" + at[2] + ":" + at[3] + ")" : ""));
    try {
      const ev = new ErrorEvent("error", { cancelable: true, message: "Uncaught " + msg, error: e, filename: at ? at[1] : "", lineno: at ? +at[2] : 0, colno: at ? +at[3] : 0 });
      dispatchEvent(G, ev);
      if (uncaught && !ev.defaultPrevented) uncaught(e, ev.message, ev.filename, ev.lineno, ev.colno);
      return ev.defaultPrevented;
    } catch (x) { return false; }
  }
  // While a database tells its events, whether a listener failed.
  let eavesdrop = null;
  function reportError(e) { if (eavesdrop) eavesdrop(e); tellError(e, true); }

  const fmt = (args) => args.map((a) => {
    if (typeof a === "string") return a;
    if (a instanceof Node) return a.nodeType === 1 ? "<" + a.localName + ">" : a.nodeName;
    try { return JSON.stringify(a); } catch (e) { return String(a); }
  }).join(" ");
  const console = {};
  // `%s`, `%d` and the like in the first text take the values after it.
  const filled = (a) => {
    if (a.length < 2 || typeof a[0] !== "string" || !a[0].includes("%")) return fmt(a);
    let i = 1;
    const t = a[0].replace(/%([sdifoOc%])/g, (m, k) => {
      if (k === "%") return "%";
      if (i >= a.length) return m;
      const v = a[i++];
      return k === "c" ? "" : k === "d" || k === "i" ? String(Math.trunc(Number(v))) : k === "f" ? String(Number(v)) : k === "s" && typeof v !== "object" ? String(v) : fmt([v]);
    });
    return fmt([t, ...a.slice(i)]);
  };
  const clocks = new Map(), counts = new Map();
  for (const k of ["log", "info", "debug", "trace", "dir", "table", "group", "groupCollapsed"]) console[k] = (...a) => out("log", filled(a));
  console.time = (k = "default") => { clocks.set(String(k), performance.now()); };
  console.timeLog = console.timeEnd = (k = "default") => { const t = clocks.get(String(k)); if (t !== undefined) out("log", `${k}: ${(performance.now() - t).toFixed(3)} ms`); };
  console.count = (k = "default") => { const n = (counts.get(String(k)) || 0) + 1; counts.set(String(k), n); out("log", `${k}: ${n}`); };
  console.countReset = (k = "default") => { counts.delete(String(k)); };
  console.dirxml = console.log; console.clear = () => {}; console.profile = console.profileEnd = console.timeStamp = () => {};
  console.warn = (...a) => out("log", "warning: " + filled(a));
  console.error = (...a) => out("log", "error: " + filled(a));
  console.assert = (c, ...a) => { if (!c) out("log", "assertion failed: " + fmt(a)); };
  console.groupEnd = () => {};

  // The clipboard (3.9). A page may put text there just after a click or a
  // key, never by itself, and it reads only what somebody pastes into it.
  const clip = (() => {
    const no = (why) => new DOMException(why, "NotAllowedError");
    const MOST = 8e6;
    const put = (text, html = "") => {
      if (!nat.env("byHand")) throw no("Nobody clicked or pressed a key just before");
      if (text.length > MOST || html.length > MOST) throw no("The text is too long for the clipboard");
      out("copy", text);
      if (html) out("copyHtml", html);
    };
    class Clipboard extends EventTarget {
      constructor(k) { if (k !== ID) throw new TypeError("Illegal constructor"); super(); }
      async writeText(text) { if (!arguments.length) throw new TypeError("A text is needed"); put(String(text)); }
      // The text of the first item that has some.
      async write(items) {
        const read = async (i, t) => (i.types.includes(t) ? (await i.getType(t)).text() : "");
        for (const i of items) if (i instanceof ClipboardItem) { const text = await read(i, "text/plain"), html = await read(i, "text/html"); if (text || html) return put(text || editor.plain(html), html); }
        throw no("CoGgg puts only text on the clipboard");
      }
      async readText() { throw no("A page reads only what is pasted into it"); }
      async read() { throw no("A page reads only what is pasted into it"); }
      get [Symbol.toStringTag]() { return "Clipboard"; }
    }
    class ClipboardItem {
      #d;
      constructor(d) { this.#d = new Map(Object.entries(Object(d)).map(([t, v]) => [t.toLowerCase(), v])); if (!this.#d.size) throw new TypeError("The item is empty"); this.presentationStyle = "unspecified"; }
      static supports(t) { return String(t).toLowerCase() === "text/plain" || String(t).toLowerCase() === "text/html"; }
      get types() { return Object.freeze([...this.#d.keys()]); }
      async getType(t) {
        t = String(t).toLowerCase();
        if (!this.#d.has(t)) throw new DOMException("The item has no " + t, "NotFoundError");
        const v = await this.#d.get(t);
        return v instanceof G.Blob ? v : new G.Blob([String(v)], { type: t });
      }
    }
    // What is marked in the field that has the keyboard (never a password),
    // or by a script in the page.
    const field = () => { const e = document.activeElement; return e && (e.localName === "textarea" || (e.localName === "input" && !/^(checkbox|radio|submit|button|reset|hidden|file|image|range|color)$/.test(e.type))) ? e : null; };
    const marked = (f) => (f ? (f.type === "password" ? "" : f.value.slice(f.selectionStart, f.selectionEnd)) : editor.text());
    const event = (type, text, html) => {
      const data = new G.DataTransfer();
      if (text) data.setData("text/plain", text);
      if (html) data.setData("text/html", html);
      const e = new G.ClipboardEvent(type, { bubbles: true, cancelable: true, composed: true, clipboardData: data });
      e.isTrusted = true;
      return e;
    };
    const command = (what) => {
      if (!/^(copy|cut)$/.test(what) || !nat.env("byHand")) return false;
      const f = field(), e = event(what);
      dispatchEvent(f || document.activeElement || document.body || document, e);
      const own = e.defaultPrevented, text = own ? e.clipboardData.getData("text/plain") : marked(f), html = own ? e.clipboardData.getData("text/html") : f ? "" : editor.copied();
      if (!text && !html) return false;
      try { put(text, html); } catch (e) { return false; }
      if (what === "cut" && !own && !f) editor.cut();
      if (what === "cut" && !e.defaultPrevented && f && !f.readOnly) {
        const a = f.selectionStart;
        f.setRangeText("", a, f.selectionEnd);
        f.setSelectionRange(a, a);
        const i = new InputEvent("input", { bubbles: true, inputType: "deleteByCut" });
        i.isTrusted = true;
        dispatchEvent(f, i);
      }
      return true;
    };
    return { board: new Clipboard(ID), command, event, put, api: { Clipboard, ClipboardItem } };
  })();
  const notSupported = (what) => () => Promise.reject(new TypeError("CoGgg doesn't run " + what + " from page scripts yet"));

  // ------------------------------------------------------------- network
  class AbortSignal extends EventTarget {
    #reason; #aborted = false;
    static { AbortSignal.stop = (s, reason) => {
      if (s.#aborted) return;
      s.#aborted = true;
      s.#reason = reason === undefined ? new DOMException("The operation was aborted", "AbortError") : reason;
      const ev = new Event("abort", { cancelable: false });
      ev.isTrusted = true;
      dispatchEvent(s, ev);
    }; }
    constructor(k) { super(); if (k !== ID) throw new TypeError("Illegal constructor"); }
    get aborted() { return this.#aborted; }
    get reason() { return this.#reason; }
    throwIfAborted() { if (this.#aborted) throw this.#reason; }
    static abort(reason) { const s = new AbortSignal(ID); stopSignal(s, reason); return s; }
    static timeout(ms) { const s = new AbortSignal(ID); addTimer(() => stopSignal(s, new DOMException("The operation timed out", "TimeoutError")), ms, [], false); return s; }
    static any(list) {
      const all = [...list], s = new AbortSignal(ID), done = all.find((x) => x.aborted);
      if (done) stopSignal(s, done.reason);
      else for (const x of all) x.addEventListener("abort", () => stopSignal(s, x.reason), { once: true });
      return s;
    }
    get [Symbol.toStringTag]() { return "AbortSignal"; }
  }
  const stopSignal = AbortSignal.stop;
  delete AbortSignal.stop;
  class AbortController {
    #signal = new AbortSignal(ID);
    get signal() { return this.#signal; }
    abort(reason) { stopSignal(this.#signal, reason); }
    get [Symbol.toStringTag]() { return "AbortController"; }
  }
  const streams = makeStreams(nat, { AbortController, AbortSignal });
  const net = makeNet(nat, streams, { EventTarget, Event, MessageEvent, DOMException, AbortController, AbortSignal, URLSearchParams, dispatchEvent, addTimer, clearTimer, resolve, out, get document() { return document; }, extra: (form, data) => { for (const [k, v] of dom.extra(form)) data.append(k, v); dispatchEvent(form, new more.api.FormDataEvent("formdata", { bubbles: true, formData: data })); } });
  const { Blob, File } = net.api;
  net.handlersOf(AbortSignal, ["abort"]);

  // ------------------------------------------------------------- watchers
  class Observer { constructor(cb) { this._cb = cb; } observe() {} unobserve() {} disconnect() {} takeRecords() { return []; } }
  Observer.supportedEntryTypes = [];

  URL.createObjectURL = (b) => { if (media.pieces.isSource(b)) return media.pieces.addressOf(b); if (!(b instanceof Blob)) throw new TypeError("The parameter is not a Blob"); return nat.object(b.type, net.bytesOf(b)); };
  URL.revokeObjectURL = (u) => { u = String(u); if (!media.objects.delete(u)) nat.dropObject(u); };

  // Things that go on in the background, by number, and who hears of them.
  const background = new Map();
  let lastAsk = 0;
  const begin = (kind, hear, ...values) => { const id = ++lastAsk; background.set(id, hear); nat.ask(kind, id, ...values); return id; };
  let uncaught = null;
  const crew = makeWorkers(nat, { ID, EventTarget, Event, MessageEvent, ErrorEvent, DOMException, Blob, File, bytesOf: net.bytesOf, handlersOf: net.handlersOf, dispatchEvent, addTimer, background, begin, resolve, out, reportError, copyOf: (v, o) => copyOf(v, o),
    art: () => art, isOfPage: (v) => v instanceof Node || v instanceof EventTarget || isEvent(v) || isAbroad(v), usual,
    handler: (types) => { for (const type of types) Object.defineProperty(G, "on" + type, handler(type)); }, onError: (f) => { uncaught = f; }, service: () => service, webgl: () => webgl,
    listens: (type) => { const entry = listeners.get(keyOf(G)); return !!(entry && entry[type] && entry[type].length) || typeof G["on" + type] === "function"; } });
  const { MessagePort } = crew;
  const windows = makeWindows(nat, { ID, MessageEvent, DOMException, dispatchEvent, background, resolve, pack: crew.pack, unpack: crew.unpack, copyOf: (v, o) => copyOf(v, o), MessagePort, addTimer, IFrame: plainClasses.HTMLIFrameElement, goTo: (url, replace) => { if (replace) location.replace(url); else location.assign(url); }, out });
  const service = makeService(nat, { ID, EventTarget, Event, MessageEvent, DOMException, dispatchEvent, background, begin, resolve, out, net, pack: crew.pack, unpack: crew.unpack, handlersOf: net.handlersOf, addTimer,
    handler: (types) => { for (const type of types) Object.defineProperty(G, "on" + type, handler(type)); } });
  // Other pages of the site hear when `localStorage` changes.
  const STORED = "\0storage";
  let hears = 0;
  const hearStorage = () => {
    hears ||= begin("channel", (kind, text) => {
      const [key, oldValue, newValue, url] = JSON.parse(text), ev = new StorageEvent("storage", { key, oldValue, newValue, url });
      ev.isTrusted = true; ev.storageArea = G.localStorage;
      dispatchEvent(G, ev);
    }, STORED);
  };
  if (interest.has("storage")) hearStorage();
  const stored = (area, key, old, now) => { if (area === "local" && old !== now) nat.ask("channel-post", hears, STORED, JSON.stringify([key, old, now, nat.env("url")])); };

  function btoa(s) {
    const b = nat.fromLatin(String(s));
    if (b === null) throw new DOMException("The text has characters outside of Latin 1", "InvalidCharacterError");
    return b.toBase64();
  }
  function atob(s) {
    s = String(s).replace(/[\t\n\f\r ]+/g, "");
    if (s.length % 4 === 0) s = s.replace(/==?$/, "");
    if (s.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(s)) throw new DOMException("The text is not Base64", "InvalidCharacterError");
    return nat.latin(Uint8Array.fromBase64(s));
  }

  const more = makeMore(nat, { ID, Element, Document, Event, UIEvent, MouseEvent, EventTarget, DOMException, AbortSignal, dispatchEvent, addTimer, clearTimer, reportError, rectOf, handlersOf: net.handlersOf,
    setStyle: (el, k, v) => { if (k.startsWith("--")) el.style.setProperty(k, v); else el.style[k] = v; }, watched: (f) => { onChange = f; } });
  const { matchMedia } = more;
  const dom = makeDom(nat, { picked: net.picked, components: () => shadow, ID, document, wrap, list, elements, live, Node, Element, HTMLElement, Document, Event, EventTarget, MouseEvent, UIEvent, KeyboardEvent, PointerEvent, SubmitEvent, DOMException, DOMTokenList, NodeList, HTMLCollection, FormData: net.api.FormData, URL,
    dispatchEvent, addTimer, reflect, more, out, modify: (...a) => editor.modify(...a), marked: () => editor.marked(), scope: (n) => { const h = editor.hostOf(n); return h ? h[ID] : -1; }, scrollX: () => nat.env("scrollX"), track: (t) => { track = t; }, Attr,
    classes: { ...plainClasses, HTMLInputElement, HTMLTextAreaElement, HTMLButtonElement, HTMLSelectElement, HTMLOptionElement, HTMLFormElement, HTMLTableElement, HTMLTableRowElement, HTMLLabelElement, HTMLAnchorElement, HTMLImageElement, HTMLScriptElement } });
  editor = makeEdit(nat, { ID, document, wrap, Node, Element, HTMLElement, Document, Range: dom.api.Range, StaticRange: dom.api.StaticRange, selection: dom.selection, setMarks: dom.marks.set, isUp: dom.marks.up, InputEvent, CompositionEvent: more.api.CompositionEvent, DataTransfer: more.api.DataTransfer, dispatchEvent, DOMException, out, focusedNow, addTimer });
  shadow = makeShadow(nat, { ID, G, wrap, wrappers, document, Node, Element, HTMLElement, HTMLUnknownElement, HTMLSlotElement: plainClasses.HTMLSlotElement, Document, DocumentFragment, Text, Event, CSSStyleSheet, DOMException, DOMTokenList, dispatchEvent, reportError, list, plainNames: byTag, cssIdent, readDocument, sheetsIn, out,
    making: () => wrapping, focused: focusedNow, full: () => dom.full(), others: () => others > 0, stir: () => { stirring = true; stir(); } });
  const { ShadowRoot } = shadow;
  wrapping = true;
  const customElements = new shadow.CustomElementRegistry();
  wrapping = false;
  const changedText = dom.texts;
  const standards = makeStandards(nat, { ID, document, wrap, live, wrappers, Node, Element, HTMLElement, Document, DocumentType, DocumentFragment, CharacterData, Text, Comment, Attr, DOMTokenList, DOMException, NodeFilter, xmlNames, namespaces, kinds, svgNames: SVG_NAMES,
    baseURL, cssIdent, URL, isAbroad, newDocument, changed: changedText, others: () => others, address: () => nat.env("url"), holds: (n, p) => shadow.holds(n, p), stocked: () => stocked, inert: () => inert || (inert = newDocument("text/html")), hostIn: (id) => (shadow.any() ? wrap(nat.hostOf(id)) : null), adopted: (...a) => adoptedBy(...a),
    plain: { importNode: Document.prototype.importNode, adoptNode: Document.prototype.adoptNode, cloneNode: Node.prototype.cloneNode, contains: Node.prototype.contains },
    classes: { ...plainClasses, HTMLInputElement, HTMLTextAreaElement, HTMLButtonElement, HTMLSelectElement, HTMLOptionElement, HTMLFormElement, HTMLTableElement, HTMLTableRowElement, HTMLLabelElement, HTMLAnchorElement, HTMLImageElement, HTMLScriptElement, HTMLTemplateElement, HTMLCanvasElement, SVGElement, NamedNodeMap, HTMLCollection, TreeWalker, ShadowRoot } });
  const adoptedBy = shadow.finish(standards);
  for (const k of ["insertBefore", "removeChild", "remove", "cloneNode", "contains"]) basic[k] = Node.prototype[k];
  const motion = makeMotion(nat, { ID, G, wrap, Element, Event, EventTarget, DOMException, Document, document, dispatchEvent, handlersOf: net.handlersOf, reportError, microtask, events: more.api });
  const measure = makeMeasure(nat, { ID, G, wrap, document, Element, HTMLElement, Document, ShadowRoot, Event, DOMRect: more.api.DOMRect, dispatchEvent, addTimer, clearTimer, out, shadow, requestAnimationFrame: motion.requestAnimationFrame });
  const drawn = makeSvg(nat, { SVGElement, classes: svgClasses, SVGUnitTypes: class SVGUnitTypes { constructor() { throw new TypeError("Illegal constructor"); } }, Element, DOMException, DOMMatrix: dom.api.DOMMatrix, DOMMatrixReadOnly: dom.api.DOMMatrixReadOnly, DOMPoint: more.api.DOMPoint, DOMPointReadOnly: more.api.DOMPointReadOnly, DOMRect: more.api.DOMRect, rectOf, cssIdent, css: (el, p) => nat.computed(el[ID], p) || "", selection: () => dom.selection });
  const art = makeCanvas(nat, { ID, HTMLCanvasElement, HTMLImageElement, DOMException, DOMMatrix: dom.api.DOMMatrix, ImageData: more.api.ImageData, Blob, bytesOf: net.bytesOf, EventTarget, addTimer,
    filmOf: (o) => media.pictureOf(o), rightToLeft: (el) => nat.computed(el[ID], "direction") === "rtl", moreContexts: (...a) => webgl.context(...a) });
  const media = makeMedia(nat, { calls: () => calls, ID, wrap, document, Event, EventTarget, DOMException, dispatchEvent, addTimer, microtask, background, URL, baseURL, classes: plainClasses, handlersOf: net.handlersOf, matchMedia, reportError, Blob, pieces: (o) => makePieces(nat, { ID, Event, EventTarget, DOMException, dispatchEvent, addTimer, handlersOf: net.handlersOf, unique: () => crypto.randomUUID(), origin: () => nat.env("origin") || "null", ...o }), captions: (o) => makeCaptions(nat, { ID, wrap, document, Event, EventTarget, DOMException, dispatchEvent, addTimer, clearTimer, microtask, URL, baseURL, classes: plainClasses, handlersOf: net.handlersOf, fetch: net.api.fetch, ...o }), get performance() { return performance; } });
  // Films hear of their addresses and of where they are.
  {
    const { attr, came, left } = media.hooks, { setAttr, removeAttr, insert, detach, setInnerHTML, insertHTML } = nat;
    const filmed = () => nat.env("filmed");
    nat.setAttr = (a, b, c) => { const r = setAttr(a, b, c); if (b === "src" || b === "autoplay" || b === "preload" || b === "muted") attr(a, b); return r; };
    nat.removeAttr = (a, b) => { const r = removeAttr(a, b); if (b === "muted") attr(a, b); return r; };
    nat.insert = (p, c, r) => { const v = insert(p, c, r); if (filmed()) came(c); return v; };
    nat.detach = (a) => { const v = detach(a); if (filmed()) left(a); return v; };
    nat.setInnerHTML = (a, b, c) => { const had = filmed() ? nat.qsa(a, "video, audio, track") : []; const v = setInnerHTML(a, b, c); had.forEach(left); if (filmed()) came(a); return v; };
    nat.insertHTML = (a, b, c) => { const v = insertHTML(a, b, c); if (filmed()) came(nat.parent(a) >= 0 ? nat.parent(a) : a); return v; };
  }
  const webgl = makeWebGL(nat, { ID, Event, DOMException, dispatchEvent, later: (f) => addTimer(f, 0, [], false),
    // Something with pixels for a texture.
    isPicture(o) {
      let p, done = () => {};
      if (o instanceof more.api.ImageData) { const b = art.ofData(o); o = b; done = () => b.close(); }
      try { p = art.pictureOf(o); } catch (e) { if (e instanceof TypeError) return null; throw e; }
      return p ? { width: p[2], height: p[3], source: [p[0], p[1]], done } : { wait: true };
    } });
  const idb = makeIdb(nat, { EventTarget, Event, DOMException, dispatchEvent, handlersOf: net.handlersOf, background, begin, pack: crew.pack, unpack: crew.unpack, addTimer, reportError, Blob, soon, after,
    settle: () => nat.drain(), watchErrors: (f, run) => { const outer = eavesdrop; eavesdrop = f; try { run(); } finally { eavesdrop = outer; } }, dispatchAlong: (path, ev) => { const outer = direct; ev.isTrusted = true; direct = true; try { send(path[0], ev, path); } finally { direct = outer; } } });

  const { addEventListener: addTo } = EventTarget.prototype;
  const calls = makeCalls(nat, { EventTarget, Event, DOMException, Blob, dispatchEvent, handlersOf: net.handlersOf, background, microtask, addTimer, reportError, uuid: () => crypto.randomUUID(), secure: () => secure(), MessageEvent, TextEncoder: streams.api.TextEncoder, now: () => performance.now(), origin: () => performance.timeOrigin });
  const tunes = makeWebAudio(nat, { calls, EventTarget, Event, DOMException, dispatchEvent, handlersOf: net.handlersOf, background, microtask, listen: (k, f) => apply(addTo, G, [k, f, true]), now: () => performance.now() });
  const passkeys = makeCredentials(nat, { DOMException, background, secure: () => secure() });

  // What `structuredClone` and messages make of a value.
  function copyOf(v, o) {
    const seen = new Map(), moved = (o && o.transfer) || [];
    const no = (what) => new DOMException(what + " could not be cloned", "DataCloneError");
    for (const t of moved) {
      if (t instanceof MessagePort) seen.set(t, t);
      else if (!(t instanceof ArrayBuffer) || t.detached) throw no("An object to transfer");
    }
    const buffer = (b) => { let c = seen.get(b); if (!c) { c = moved.includes(b) ? null : b instanceof ArrayBuffer ? (b.resizable ? new ArrayBuffer(b.byteLength, { maxByteLength: b.maxByteLength }) : b.slice(0)) : b; if (c && b.resizable) new Uint8Array(c).set(new Uint8Array(b)); if (c === null) c = { moves: b }; seen.set(b, c); } return c; };
    // Buffers that move are taken only once all else is copied.
    const late = [];
    const errors = { EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };
    const copy = (v) => {
      if (typeof v === "symbol") throw no(String(v));
      if (typeof v === "function") throw no(v.name ? "The function " + v.name : "A function");
      if (v === null || typeof v !== "object") return v;
      if (seen.has(v) && !(v instanceof ArrayBuffer)) return seen.get(v);
      const keep = (c) => { seen.set(v, c); return c; };
      const tag = Object.prototype.toString.call(v).slice(8, -1);
      if (v instanceof Date) return keep(new Date(+v));
      if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags));
      if (v instanceof Number || v instanceof String || v instanceof Boolean || v instanceof BigInt) return keep(Object(v.valueOf()));
      if (v instanceof ArrayBuffer || (typeof SharedArrayBuffer === "function" && v instanceof SharedArrayBuffer)) return buffer(v);
      if (ArrayBuffer.isView(v)) {
        const b = buffer(v.buffer), C = v instanceof DataView ? DataView : G[v[Symbol.toStringTag]];
        if (b.moves) { const spot = { view: C, from: v.byteOffset, length: v.length ?? v.byteLength, of: b }; late.push(spot); return keep(spot); }
        return keep(new C(b, v.byteOffset, v.length ?? v.byteLength));
      }
      if (v instanceof Blob) return keep(v instanceof File ? new File([v], v.name, { type: v.type, lastModified: v.lastModified }) : v.slice(0, v.size, v.type));
      if (v instanceof DOMException) return keep(new DOMException(v.message, v.name));
      if (typeof WebAssembly === "object" && v instanceof WebAssembly.Module) return keep(v);
      if (Error.isError(v)) {
        const C = errors[v.name] || Error, m = Object.getOwnPropertyDescriptor(v, "message");
        const e = keep(m && "value" in m ? new C(String(m.value)) : new C());
        for (const k of ["stack", "cause"]) if (Object.hasOwn(v, k)) Object.defineProperty(e, k, { value: k === "cause" ? copy(v[k]) : String(v[k]), writable: true, configurable: true });
        return e;
      }
      if (v instanceof Map) { const o = keep(new Map()); for (const [k, x] of [...v]) o.set(copy(k), copy(x)); return o; }
      if (v instanceof Set) { const o = keep(new Set()); for (const x of [...v]) o.add(copy(x)); return o; }
      if (v instanceof Node || v instanceof EventTarget || isEvent(v) || isAbroad(v) || v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet || v instanceof WeakRef || v === G || /^(Generator|AsyncGenerator|Response|Request|Headers|ReadableStream)$/.test(tag)) throw no("A " + tag);
      const o = keep(Array.isArray(v) ? new Array(v.length) : {});
      for (const k of Object.keys(v)) o[k] = copy(v[k]);
      return o;
    };
    const all = copy(v);
    if (!moved.length) return all;
    const arrived = new Map();
    for (const b of moved) if (b instanceof ArrayBuffer) arrived.set(b, b.transfer());
    const place = (x) => (x && x.moves ? arrived.get(x.moves) : x && late.includes(x) ? new x.view(arrived.get(x.of.moves), x.from, x.length) : x);
    const done = new Set();
    const swap = (x) => {
      if (x === null || typeof x !== "object" || done.has(x) || ArrayBuffer.isView(x) || x instanceof ArrayBuffer || x instanceof MessagePort) return;
      done.add(x);
      if (x instanceof Map) { const l = [...x]; x.clear(); for (const [k, y] of l) { x.set(place(k), place(y)); swap(k); swap(y); } } else if (x instanceof Set) { const l = [...x]; x.clear(); for (const y of l) { x.add(place(y)); swap(y); } } else for (const k of Object.keys(x)) { const y = place(x[k]); if (y !== x[k]) x[k] = y; else swap(y); }
    };
    if (place(all) !== all) return place(all);
    swap(all);
    return all;
  }

  // Random bytes from the system, and digests and signatures.
  const crypto = new (class Crypto {
    getRandomValues(a) {
      if (!ArrayBuffer.isView(a) || a instanceof DataView || a instanceof Float32Array || a instanceof Float64Array) throw new DOMException("The value is not an array of whole numbers", "TypeMismatchError");
      if (a.byteLength > 65536) throw new DOMException("More than 65,536 bytes were asked for", "QuotaExceededError");
      new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(nat.random(a.byteLength));
      return a;
    }
    randomUUID() {
      const b = nat.random(16);
      b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128;
      return b.toHex().replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
    }
    get subtle() { return subtle; }
    get [Symbol.toStringTag]() { return "Crypto"; }
  })();
  const algorithm = (a) => String(a && typeof a === "object" ? a.name : a).toUpperCase();
  const hash = (a) => { const n = algorithm(a); if (!/^SHA-(1|256|384|512)$/.test(n)) throw new DOMException("The digest " + n + " is not supported", "NotSupportedError"); return n; };
  const keys = new WeakMap();
  class CryptoKey { constructor(k) { if (k !== ID) throw new TypeError("Illegal constructor"); } get type() { return "secret"; } get extractable() { return keys.get(this).extractable; } get algorithm() { return keys.get(this).algorithm; } get usages() { return keys.get(this).usages; } }
  const unsupported = (what) => async () => { throw new DOMException("CoGgg doesn't have " + what + " for pages yet", "NotSupportedError"); };
  const subtle = {
    async digest(a, data) { return nat.digest(hash(a), streams.viewOf(data)).buffer; },
    async importKey(format, data, a, extractable, usages) {
      if (algorithm(a) !== "HMAC" || !/^(raw|raw-secret|jwk)$/.test(format)) return unsupported("this kind of key")();
      const bytes = format === "jwk" ? Uint8Array.fromBase64(data.k, { alphabet: "base64url" }) : streams.viewOf(data).slice(), k = new CryptoKey(ID);
      keys.set(k, { bytes, extractable: !!extractable, usages: [...usages], algorithm: { name: "HMAC", hash: { name: hash(a.hash) }, length: bytes.length * 8 } });
      return k;
    },
    async sign(a, key, data) { const k = keys.get(key); if (!k.usages.includes("sign")) throw new DOMException("The key is not for signing", "InvalidAccessError"); return nat.hmac(k.algorithm.hash.name, k.bytes, streams.viewOf(data)).buffer; },
    async verify(a, key, mark, data) {
      const k = keys.get(key);
      if (!k.usages.includes("verify")) throw new DOMException("The key is not for verifying", "InvalidAccessError");
      const want = nat.hmac(k.algorithm.hash.name, k.bytes, streams.viewOf(data)), got = streams.viewOf(mark);
      let diff = want.length ^ got.length;
      for (let i = 0; i < want.length; i++) diff |= want[i] ^ got[i];
      return diff === 0;
    },
  };
  for (const k of ["encrypt", "decrypt", "generateKey", "deriveKey", "deriveBits", "exportKey", "wrapKey", "unwrapKey"]) subtle[k] = unsupported(k);

  // Times a page notes for itself.
  let notes = [];
  class PerformanceEntry { constructor(entryType, name, startTime, duration, detail) { Object.assign(this, { name, entryType, startTime, duration, detail }); } toJSON() { return { ...this }; } }
  const noted = (e) => { notes.push(e); if (notes.length > 10000) notes = notes.slice(-5000); return e; };
  // When the page came to be, step by step. What isn't known apart was at the
  // beginning; 0 is what hasn't happened.
  const times = { navigationStart: Date.now() };
  for (const k of ["fetchStart", "domainLookupStart", "domainLookupEnd", "connectStart", "connectEnd", "requestStart", "responseStart", "responseEnd", "domLoading"]) times[k] = times.navigationStart;
  for (const k of ["unloadEventStart", "unloadEventEnd", "redirectStart", "redirectEnd", "secureConnectionStart", "domInteractive", "domContentLoadedEventStart", "domContentLoadedEventEnd", "domComplete", "loadEventStart", "loadEventEnd"]) times[k] = 0;
  const step = (k) => { times[k] = Math.round(times.navigationStart + nat.env("now")); };
  // Marks go by their names, and so do those steps.
  const stepAt = (k) => { if (k === "navigationStart") return 0; if (!times[k]) throw new DOMException(k + " has not happened", "InvalidAccessError"); return times[k] - times.navigationStart; };
  const at = (v, usual) => { if (v === undefined) return usual; if (typeof v === "number") return v; if (Object.hasOwn(times, v)) return stepAt(v); const m = notes.findLast((e) => e.entryType === "mark" && e.name === String(v)); if (!m) throw new DOMException("There is no mark called " + v, "SyntaxError"); return m.startTime; };
  let began;
  const performance = Object.assign(new EventTarget(), {
    now: () => nat.env("now"), timing: times, navigation: { type: 0 },
    mark: (n, o) => noted(new PerformanceEntry("mark", String(n), o && o.startTime !== undefined ? o.startTime : nat.env("now"), 0, (o && o.detail) ?? null)),
    measure(n, a, b) {
      const o = a && typeof a === "object" ? a : { start: a, end: b }, now = nat.env("now");
      const from = o.start === undefined && o.duration !== undefined && o.end !== undefined ? at(o.end) - o.duration : at(o.start, 0), to = o.end !== undefined ? at(o.end) : o.duration !== undefined ? from + o.duration : now;
      return noted(new PerformanceEntry("measure", String(n), from, to - from, (o && o.detail) ?? null));
    },
    clearMarks(n) { notes = notes.filter((e) => e.entryType !== "mark" || (n !== undefined && e.name !== n)); },
    clearMeasures(n) { notes = notes.filter((e) => e.entryType !== "measure" || (n !== undefined && e.name !== n)); },
    clearResourceTimings() {}, setResourceTimingBufferSize() {},
    getEntries: () => [...notes].sort((a, b) => a.startTime - b.startTime),
    getEntriesByName: (n, t) => notes.filter((e) => e.name === n && (t === undefined || e.entryType === t)),
    getEntriesByType: (t) => notes.filter((e) => e.entryType === t),
    toJSON() { return { timeOrigin: this.timeOrigin }; },
  });
  Object.defineProperty(performance, "timeOrigin", { get() { return began === undefined ? (began = Date.now() - nat.env("now")) : began; }, enumerable: true, configurable: true });

  // WebAssembly from a reply, as it comes from the server.
  const wasmOf = async (from) => {
    const r = await from;
    if (!(r instanceof net.api.Response)) throw new TypeError("The argument is not a Response");
    if (!r.ok) throw new TypeError("The server answered " + r.status);
    if (!/^application\/wasm$/i.test(r.headers.get("content-type") || "")) throw new TypeError("Incorrect response MIME type. Expected 'application/wasm'.");
    return r.arrayBuffer();
  };
  if (typeof WebAssembly === "object") for (const [k, f] of Object.entries({
    compileStreaming: async (from, o) => WebAssembly.compile(await wasmOf(from), o),
    instantiateStreaming: async (from, imports, o) => WebAssembly.instantiate(await wasmOf(from), imports, o),
  })) Object.defineProperty(WebAssembly, k, { value: f, writable: true, configurable: true, enumerable: true });

  // Real sockets are still to come: it fails the way an unreachable server
  // does, so that pages fall back to something else.
  class WebSocket extends EventTarget {
    #id; #url; #state = 0; #waiting = 0; #protocol = ""; #kind = "blob";
    constructor(url, protocols = []) {
      super();
      let u;
      try { u = new URL(String(url), baseURL()); } catch (e) { throw new DOMException(`"${url}" is not a valid address`, "SyntaxError"); }
      if (u.protocol === "http:") u.protocol = "ws:"; else if (u.protocol === "https:") u.protocol = "wss:";
      if (!/^wss?:$/.test(u.protocol) || u.hash || String(url).includes("#")) throw new DOMException(`"${url}" is no address for a WebSocket`, "SyntaxError");
      protocols = typeof protocols === "string" ? [protocols] : [...protocols].map(String);
      if (new Set(protocols).size !== protocols.length || !protocols.every((p) => /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(p))) throw new DOMException("The protocols are not valid", "SyntaxError");
      this.#url = u.href;
      const origin = u.origin;
      this.#id = begin("socket", (kind, a, b, clean, why) => {
        if (kind === "open") {
          if (this.#state) return;
          this.#state = 1; this.#protocol = a;
          dispatchEvent(this, new Event("open"));
        } else if (kind === "text" || kind === "bytes") {
          if (this.#state !== 1) return;
          const data = kind === "text" ? a : this.#kind === "blob" ? new Blob([a]) : a.buffer;
          dispatchEvent(this, new MessageEvent("message", { data, origin }));
        } else if (kind === "sent") this.#waiting = Math.max(0, this.#waiting - a);
        else if (kind === "closed") {
          background.delete(this.#id);
          const early = !this.#state;
          this.#state = 3;
          if (!clean) { if (why) out("log", `warning: WebSocket ${early ? "connection to" : "to"} ${this.#url} ${early ? "failed" : "broke"}: ${why}`); dispatchEvent(this, new Event("error")); }
          dispatchEvent(this, new CloseEvent("close", { code: a, reason: b, wasClean: !!clean }));
        }
      }, this.#url, protocols.join("\n"));
    }
    get url() { return this.#url; }
    get readyState() { return this.#state; }
    get bufferedAmount() { return this.#waiting; }
    get protocol() { return this.#protocol; }
    get extensions() { return ""; }
    get binaryType() { return this.#kind; }
    set binaryType(v) { if (v === "blob" || v === "arraybuffer") this.#kind = v; }
    send(v) {
      if (this.#state === 0) throw new DOMException("The socket is not open yet", "InvalidStateError");
      let b = v;
      if (v instanceof Blob) b = net.bytesOf(v); else if (!ArrayBuffer.isView(v) && !(v instanceof ArrayBuffer)) b = String(v);
      this.#waiting += typeof b === "string" ? nat.encode(b).length : b.byteLength;
      if (this.#state === 1) nat.ask("socket-send", this.#id, b);
    }
    close(code, reason = "") {
      if (code !== undefined && code !== 1000 && !(code >= 3000 && code <= 4999)) throw new DOMException("The code has to be 1000 or from 3000 to 4999", "InvalidAccessError");
      reason = String(reason);
      if (nat.encode(reason).length > 123) throw new DOMException("The reason is too long", "SyntaxError");
      if (this.#state > 1) return;
      this.#state = 2;
      nat.ask("socket-close", this.#id, code ?? (reason ? 1000 : null), reason);
    }
    get [Symbol.toStringTag]() { return "WebSocket"; }
  }
  net.handlersOf(WebSocket, ["open", "message", "error", "close"]);
  for (const [k, v] of Object.entries({ CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 })) { WebSocket[k] = v; WebSocket.prototype[k] = v; }

  const xpath = makeXPath(Node, DOMException);
  for (const k of ["evaluate", "createExpression", "createNSResolver"]) Object.defineProperty(Document.prototype, k, { value: xpath.XPathEvaluator.prototype[k], writable: true, configurable: true });

  const noPlugins = Object.assign(new HTMLCollection(), { refresh() {} });
  const api = {
    window: G, self: G, globalThis: G,
    document, location, history, navigator: {
      get userAgent() { return nat.env("agent"); }, appName: "Netscape", get appVersion() { return nat.env("agent").replace(/^Mozilla\//, ""); }, vendor: "",
      get platform() { return nat.env("platform"); }, language: "en", languages: ["en"], onLine: true, cookieEnabled: true, hardwareConcurrency: 4,
      appCodeName: "Mozilla", product: "Gecko", productSub: "20030107", vendorSub: "", plugins: noPlugins, mimeTypes: noPlugins, pdfViewerEnabled: false,
      permissions: { query: async (o) => calls.permission(o) },
      get mediaDevices() { return secure() ? calls.devices : undefined; },
      storage: { estimate: async () => ({ usage: 0, quota: 5242880 }), persisted: async () => false, persist: async () => false }, getGamepads: () => [],
      maxTouchPoints: 0, doNotTrack: "1", webdriver: false, javaEnabled: () => false, sendBeacon: () => false,
      get credentials() { return passkeys.container; },
      get clipboard() { return secure() ? clip.board : undefined; },
      locks: more.lockManager, mediaCapabilities: media.capabilities, get serviceWorker() { return service.container(); },
    },
    screen: { width: 1920, height: 1080, availWidth: 1920, availHeight: 1040, colorDepth: 24, pixelDepth: 24 },
    visualViewport: Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, pageLeft: 0, scale: 1 }),
    localStorage: storage("local"), sessionStorage: storage("session"),
    Window,
    Node, Element, HTMLElement, HTMLInputElement, HTMLTextAreaElement, HTMLButtonElement, HTMLSelectElement, HTMLOptionElement, HTMLAnchorElement, HTMLImageElement,
    HTMLFormElement, HTMLTemplateElement, HTMLScriptElement, HTMLTableElement, HTMLTableRowElement, HTMLLabelElement, HTMLCanvasElement, ...plainClasses,
    SVGElement, ...svgClasses, Attr, Text, Comment, CharacterData, Document, HTMLDocument: Document, XMLDocument: Document, DocumentType, DocumentFragment, ShadowRoot, EventTarget, NodeList, HTMLCollection, NamedNodeMap,
    Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, FocusEvent, SubmitEvent, HashChangeEvent, PopStateEvent, MessageEvent, StorageEvent,
    ErrorEvent, CloseEvent, PromiseRejectionEvent, ...more.api, ...clip.api,
    ...ruleClasses, CSSStyleDeclaration, DOMException, DOMParser, XMLSerializer, ...dom.api, ...motion.api, ...art.api, ...idb.api, ...passkeys.api, ...tunes.api, ...calls.api, ...service.api, ...media.api, ...drawn.api, caches: service.caches, TreeWalker, NodeFilter, ...standards.api,
    CSS: { escape: cssIdent, supports: (p, v) => v === undefined ? nat.supports("", String(p)) || nat.supports("", "(" + p + ")") : nat.supports(String(p), String(v)) },
    DOMTokenList, Storage, URL, URLSearchParams, AbortController, AbortSignal, ...streams.api, ...net.api, ...xpath, WebSocket,
    MutationObserver, WebKitMutationObserver: MutationObserver, PerformanceObserver: Observer,
    setTimeout: (f, ms, ...a) => addTimer(f, ms, a, false),
    setInterval: (f, ms, ...a) => addTimer(f, ms, a, true),
    clearTimeout: clearTimer, clearInterval: clearTimer,
    requestAnimationFrame: motion.requestAnimationFrame, cancelAnimationFrame: motion.cancelAnimationFrame,
    requestIdleCallback: (f) => addTimer(() => f({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false),
    cancelIdleCallback: clearTimer,
    queueMicrotask: (f) => { if (typeof f !== "function") throw new TypeError("queueMicrotask needs a function"); microtask(f); },
    console, alert: (m) => out("alert", m === undefined ? "" : String(m)), confirm: () => false, prompt: () => null,
    status: "", crossOriginIsolated: false, originAgentCluster: false, external: { AddSearchProvider() {}, IsSearchProviderInstalled() {} },
    ...Object.fromEntries(["locationbar", "menubar", "personalbar", "scrollbars", "statusbar", "toolbar"].map((k) => [k, { visible: true }])),
    moveTo() {}, moveBy() {}, resizeTo() {}, resizeBy() {}, find: () => false, captureEvents() {}, releaseEvents() {},
    // Printing is the window's, and only when somebody asked for it.
    print() { if (nat.env("byHand")) out("print", ""); else out("log", "warning: window.print() was not done: nobody clicked"); }, stop() {},
    ...windows.api,
    ...crew.api, CryptoKey, PerformanceEntry,
    getComputedStyle,
    matchMedia, getSelection: () => dom.selection,
    scrollTo: (...a) => measure.scrollWindow(a, "scrollTo"),
    scroll: (...a) => measure.scrollWindow(a, "scroll"),
    scrollBy: (...a) => measure.scrollWindow(a, "scrollBy", true),
    DOMRectList: measure.DOMRectList,
    performance,
    btoa, atob, Option: function (text, value, d, sel) { const o = document.createElement("option"); if (text !== undefined) o.textContent = text; if (value !== undefined) o.value = value; if (d) o.setAttribute("selected", ""); if (sel) o.selected = true; return o; },
    Audio: function (src) { const a = document.createElement("audio"); a.setAttribute("preload", "auto"); if (src !== undefined) a.src = src; return a; },
    Image: function (w, h) { const i = document.createElement("img"); if (w) i.width = w; if (h) i.height = h; return i; },
    customElements,
    crypto,
    structuredClone: (...a) => { if (!a.length) throw new TypeError("structuredClone needs a value"); return copyOf(...a); },
    reportError,
  };
  for (const [k, of] of Object.entries({ width: "width", height: "height", pageTop: "scrollY", pageLeft: "scrollX" })) Object.defineProperty(G.visualViewport ?? api.visualViewport, k, { get: () => nat.env(of), configurable: true });
  Object.defineProperty(G, "innerWidth", { get: () => nat.env("width"), configurable: true });
  Object.defineProperty(G, "innerHeight", { get: () => nat.env("height"), configurable: true });
  Object.defineProperty(G, "outerWidth", { get: () => nat.env("width"), configurable: true });
  Object.defineProperty(G, "outerHeight", { get: () => nat.env("height"), configurable: true });
  for (const k of ["scrollY", "pageYOffset"]) Object.defineProperty(G, k, { get: () => nat.env("scrollY"), configurable: true });
  for (const k of ["scrollX", "pageXOffset"]) Object.defineProperty(G, k, { get: () => nat.env("scrollX"), configurable: true });
  Object.defineProperty(G, "devicePixelRatio", { get: () => nat.env("ratio"), configurable: true });
  // Nobody on the way to the server can change what it says.
  const secure = () => /^(https|coggg|file):|^http:\/\/(localhost|[^/:]+\.localhost|127(\.\d+){3}|\[::1\])(:\d+)?\//i.test(nat.env("url"));
  Object.defineProperty(G, "isSecureContext", { get: secure, configurable: true });
  Object.defineProperty(G, "origin", { get: () => nat.env("origin") || location.origin, configurable: true });
  // `location = address` goes there.
  delete api.location;
  Object.defineProperty(G, "location", { get: () => location, set: v => { location.href = v; }, enumerable: true, configurable: true });
  Object.defineProperty(G, "event", { get: () => told, set(v) { Object.defineProperty(G, "event", { value: v, writable: true, configurable: true }); }, configurable: true });
  for (const k of ["screenX", "screenY", "screenLeft", "screenTop"]) Object.defineProperty(G, k, { get: () => 0, configurable: true });
  for (const [k, v] of Object.entries(api)) {
    Object.defineProperty(G, k, { value: v, writable: true, configurable: true, enumerable: false });
  }
  webgl.define(G);
  G.clientInformation = G.navigator; G.webkitURL = URL; G.webkitRequestAnimationFrame = G.requestAnimationFrame; G.webkitCancelAnimationFrame = G.cancelAnimationFrame;
  G.Option.prototype = HTMLOptionElement.prototype; G.Image.prototype = HTMLImageElement.prototype; G.Audio.prototype = plainClasses.HTMLAudioElement.prototype;
  // The kinds of the objects there is one of.
  for (const [name, o] of Object.entries({ History: history, Location: location, Navigator: api.navigator, Screen: api.screen, Performance: performance, CustomElementRegistry: customElements, DOMImplementation: implementation, Crypto: crypto, SubtleCrypto: crypto.subtle, VisualViewport: api.visualViewport, LockManager: more.lockManager, Scheduler: more.api.scheduler })) {
    const C = { [name]: class { constructor() { throw new TypeError("Illegal constructor"); } } }[name];
    if (Object.getPrototypeOf(o) === Object.prototype) Object.setPrototypeOf(o, C.prototype); else Object.defineProperty(C, Symbol.hasInstance, { value: (x) => x === o });
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
    Object.defineProperty(G, name, { value: C, writable: true, configurable: true });
  }

  // ------------------------------------------------------ shell entry points
  const hidden = (name, f) => Object.defineProperty(G, name, { value: f, writable: false, enumerable: false, configurable: false });
  const telling = (name, f) => hidden(name, (...a) => { endTurn(); direct = true; try { return f(...a); } finally { direct = false; } });
  // An element with an id is reachable by that name: `<p id=total>` as
  // `total`, unless a script or the browser uses the name.
  Object.setPrototypeOf(G, Window.prototype);
  Object.setPrototypeOf(Window.prototype, new Proxy(EventTarget.prototype, {
    has(t, k) { return Reflect.has(t, k) || (typeof k === "string" && !k.startsWith("__") && (nat.byId(k) >= 0 || windows.named(k) !== undefined)); },
    get(t, k, r) {
      if (Reflect.has(t, k) || typeof k !== "string" || k.startsWith("__")) return Reflect.get(t, k, r);
      const f = windows.named(k);
      if (f !== undefined) return f;
      const id = nat.byId(k);
      return id >= 0 ? wrap(id) : undefined;
    },
  }));

  // An import map as lines of scope, name and address.
  hidden("__coggg_importMap", (text) => {
    const map = JSON.parse(text), out = [];
    const add = (scope, names) => {
      for (const [k, v] of Object.entries(names || {})) if (typeof v === "string") out.push([scope, k, v].join("\t"));
    };
    add("", map.imports);
    for (const [scope, names] of Object.entries(map.scopes || {})) add(scope, names);
    return out.join("\n");
  });
  let fixed = false;
  hidden("__coggg_scriptDone", () => {
    // A worker has put one of its own in its place before this.
    if (!fixed) { fixed = true; Object.defineProperty(G, "location", { configurable: false }); }
    if (!written) return;
    const w = written;
    written = null;
    if (turns.includes(w.turn)) w.whole = Infinity; else startScripts(w.nodes, w.ran);
  });
  hidden("__coggg_keeps", () => keeper !== null);
  hidden("__coggg_wrap", wrap);
  // Scripts of an extension came to the page: `now` is what they are here,
  // `kinds` what others wait for.
  hidden("__coggg_crossing", (now, watched) => {
    crossing = true;
    if (now) { apart = true; unread = false; }
    if (watched) nat.worlds("watching");
    for (const t of own) nat.worlds("interest", t);
    if (watchers.size) nat.worlds("watch");
  });
  const extension = makeExtension(nat, { background, addTimer, out, reportError });
  hidden("__coggg_extension", (info) => extension.begin(JSON.parse(info)));
  let injected = "";
  hidden("__coggg_inject", (code) => {
    injected = "";
    const said = (v) => { try { injected = JSON.stringify(v) ?? ""; } catch (e) { injected = ""; } };
    const failed = (e) => { injected = "!" + (e && e.message !== undefined ? e.message : String(e)); };
    try {
      const r = (0, eval)(code);
      if (r !== null && typeof r === "object" && typeof r.then === "function") r.then(said, failed); else said(r);
    } catch (e) { failed(e); reportError(e); }
  });
  hidden("__coggg_injected", () => injected);
  hidden("__coggg_cross", (what, ...a) => {
    if (what === "event") return heard(...a);
    if (what === "interest") { foreign.add(a[0]); interest.add(a[0]); }
    else if (what === "state") document.readyState = a[0];
    else if (what === "watch") { foreignWatch = true; if (!watching) { watching = true; watch(); } }
    else if (what === "mutated") {
      version++;
      for (const [id, type, attributeName, oldValue, added, removed, before, after] of JSON.parse(a[0])) witness(id, { type, attributeName, oldValue, added, removed, before, after });
    }
    return 0;
  });
  // The page was shown before it had any scripts.
  hidden("__coggg_already", () => { document.readyState = "complete"; });
  telling("__coggg_ready", () => {
    document.readyState = "interactive";
    step("domInteractive");
    if (crossing) nat.worlds("state", "interactive");
    dispatchEvent(document, new Event("readystatechange"));
    step("domContentLoadedEventStart");
    dispatchEvent(document, new Event("DOMContentLoaded", { bubbles: true }));
    step("domContentLoadedEventEnd");
  });
  // The first pictures of films belong to the page like others do.
  telling("__coggg_loaded", () => media.once(() => {
    document.readyState = "complete";
    step("domComplete");
    if (crossing) nat.worlds("state", "complete");
    dispatchEvent(document, new Event("readystatechange"));
    step("loadEventStart");
    dispatchEvent(G, new Event("load"));
    step("loadEventEnd");
    dispatchEvent(G, new Event("pageshow"));
  }));
  telling("__coggg_dispatch", (id, type, ...a) => {
    const r = happens(id, type, ...a);
    if (awaited.size && /^(load|error)$/.test(type)) fileCame(id);
    return r;
  });
  const happens = (id, type, key, x, y, mods, button, buttons, dx, dy, code, repeat, detail) => {
    version++;
    let target = wrap(id);
    if (!target) return false;
    if (type === "focus") focused = target; else if (type === "blur" && focused === target) focused = null;
    const init = { bubbles: !/^(focus|blur|mouseenter|mouseleave|load|error|scroll|toggle)$/.test(type), cancelable: true, detail,
      key, clientX: x, clientY: y, shiftKey: !!(mods & 1), ctrlKey: !!(mods & 2), altKey: !!(mods & 4), metaKey: !!(mods & 8), button, buttons };
    const tell = (ev) => { ev.isTrusted = true; dispatchEvent(target, ev); return ev.defaultPrevented; };
    if (/^mouse(down|up)$/.test(type)) {
      if (held) target = held;
      const down = type === "mousedown";
      // The other buttons only move it.
      const first = down ? !(buttons & (buttons - 1)) : !buttons;
      const kept = tell(new PointerEvent(first ? (down ? "pointerdown" : "pointerup") : "pointermove", { ...init, ...MOUSE, detail: 0, pressure: buttons ? 0.5 : 0 }));
      if (down && first) silent = kept;
      const r = silent ? false : tell(new MouseEvent(type, init));
      if (!down && !buttons) { silent = false; release(); }
      return r;
    }
    let ev;
    if (/^(click|dblclick|contextmenu|auxclick)$/.test(type)) ev = type === "dblclick" ? new MouseEvent(type, init) : new PointerEvent(type, { ...init, ...MOUSE });
    else if (type === "wheel") ev = new more.api.WheelEvent(type, { ...init, deltaX: dx, deltaY: dy });
    else if (/^key/.test(type)) ev = new KeyboardEvent(type, { ...init, detail: 0, code: code || usualPlace(key), repeat });
    else if (type === "input" || type === "beforeinput") ev = new InputEvent(type, init);
    // `key` is the text that is pasted. What the page puts in a copy of its
    // own goes to the clipboard in place of what is marked.
    else if (/^(copy|cut|paste)$/.test(type)) {
      ev = clip.event(type, type === "paste" ? key : "", type === "paste" ? code : "");
      const own = tell(ev), { clipboardData: d } = ev, put = (...a) => { try { clip.put(...a); } catch (e) {} };
      if (own) { if (type !== "paste") { const text = d.getData("text/plain"), html = d.getData("text/html"); if (text || html) put(text, html); } return true; }
      // In what is edited, the page's own editing does it.
      if (!editor.active() || editor.hostOf(target) === null) {
        // Text of the page is copied with its looks.
        if (type === "copy" && !dom.selection.isCollapsed && !/^(input|textarea)$/.test(target.localName)) { out("copyText", editor.text()); out("copyHtml", editor.copied()); }
        return false;
      }
      if (type === "paste") return editor.paste(key, code);
      if (!dom.selection.isCollapsed) { put(editor.text(), editor.copied()); if (type === "cut") editor.cut(); }
      return true;
    }
    else if (/^(focus|blur|focusin|focusout)$/.test(type)) ev = new FocusEvent(type, init);
    else if (type === "submit") ev = new SubmitEvent(type, { ...init, submitter: key === "" ? null : wrap(Number(key)) });
    else ev = new Event(type, init);
    return tell(ev);
  };
  // The mouse is over an element now (or over none): what it left and came
  // to are told first.
  telling("__coggg_pointer", (id, x, y, mods, buttons, dx, dy) => {
    const now = held || wrap(id);
    const init = { bubbles: true, cancelable: true, clientX: x, clientY: y, shiftKey: !!(mods & 1), ctrlKey: !!(mods & 2), altKey: !!(mods & 4), metaKey: !!(mods & 8), buttons, movementX: dx, movementY: dy };
    const both = (el, type, more) => {
      const tell = (ev) => { ev.isTrusted = true; dispatchEvent(el, ev); };
      if (interest.has("pointer" + type)) tell(new PointerEvent("pointer" + type, { ...init, ...MOUSE, button: -1, pressure: buttons ? 0.5 : 0, ...more }));
      if (!silent && interest.has("mouse" + type)) tell(new MouseEvent("mouse" + type, { ...init, ...more }));
    };
    const was = under;
    if (now !== was) {
      under = now;
      const ups = (el) => { const l = []; for (let e = el; e instanceof Element; e = shadow.around(e)) l.push(e); if (el) l.push(document); return l; };
      const [left, come] = [ups(was), ups(now)];
      if (was) {
        both(was, "out", { relatedTarget: now });
        for (const e of left) if (!come.includes(e)) both(e, "leave", { bubbles: false, cancelable: false, relatedTarget: now });
      }
      if (now) {
        both(now, "over", { relatedTarget: was });
        for (const e of come.reverse()) if (!left.includes(e)) both(e, "enter", { bubbles: false, cancelable: false, relatedTarget: was });
      }
    }
    if (now) both(now, "move");
  });
  // Whether anything waits for one of these.
  hidden("__coggg_wants", (types) => {
    if (unread && !apart) { unread = false; for (const n of nat.handlers()) { interest.add(n.slice(2)); own.add(n.slice(2)); } }
    return types.split(" ").some((t) => interest.has(t));
  });
  // What a person marks, and what they do to what is edited.
  telling("__coggg_marks", (a, i, aUp, b, j, bUp) => {
    version++;
    editor.moved();
    const at = (n, i) => { n = wrap(n); return n && n.isConnected ? [n, Math.min(i, n.nodeType === 3 ? n.data.length : n.childNodes.length)] : null; };
    const from = a === undefined ? null : at(a, i), to = from && at(b, j);
    if (to) dom.marks.set(...from, ...to, bUp); else dom.selection.removeAllRanges();
    dom.marks.news();
  });
  telling("__coggg_edit", (what, a, b) => { version++; return editor.edit(what, a, b); });
  hidden("__coggg_marked", dom.marks.news);
  telling("__coggg_opened", (l) => { version++; dom.tell(l); });
  hidden("__coggg_runTimers", (now) => {
    endTurn();
    const until = nat.env("now") + 8;
    while (begunAt < ready.length && nat.env("now") < until) {
      const f = ready[begunAt++];
      try { f(); } catch (e) { reportError(e); }
      nat.drain();
      endTurn();
    }
    if (begunAt >= ready.length) { ready = []; begunAt = 0; } else if (begunAt > 1000) { ready.splice(0, begunAt); begunAt = 0; }
    let ran = 0;
    for (;;) {
      const t = timers[0];
      if (!t || t.due > now || ran >= 200) break;
      timers.shift();
      if (t.repeat) { t.due = Math.max(t.due + t.repeat, now); plan(t); } else byNumber.delete(t.id);
      ran++;
      try { t.fn.apply(G, t.args || []); } catch (e) { reportError(e); }
      nat.drain();
      endTurn();
    }
  });
  hidden("__coggg_frame", (now, notes) => { endTurn(); motion.frame(now, notes); nat.drain(); endTurn(); });
  hidden("__coggg_wantsFrame", () => motion.wants() | (interest.has("animationiteration") ? 8 : 0));
  hidden("__coggg_busy", () => ready.length > 0 || later.length > 0);
  hidden("__coggg_nextTimer", () => {
    return ready.length || later.length ? 0 : timers.length ? timers[0].due : -1;
  });
  // `onclick` and the like: there on every element, so that pages can ask
  // whether an event exists.
  const HANDLERS = "abort animationcancel animationend animationiteration animationstart auxclick beforeinput blur cancel canplay canplaythrough change click close contextmenu copy cuechange cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus formdata input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress ratechange reset resize scroll scrollend seeked seeking select selectionchange stalled submit suspend timeupdate toggle transitioncancel transitionend transitionstart volumechange waiting wheel".split(" ");
  const handlers = new WeakMap();
  const OF_WINDOW = /^(load|error|resize|scroll|blur|focus|hashchange|popstate|message|beforeunload|unload|pagehide|pageshow|online|offline|storage)$/;
  const handler = (type) => ({
    get() {
      const on = this === undefined ? G : this, h = handlers.get(on);
      // `<body onload>` and a few others are the window's.
      return h && type in h ? h[type] : inlineHandler(on === G && OF_WINDOW.test(type) ? document.body : on, type);
    },
    set(f) {
      const on = this === undefined ? G : this;
      let h = handlers.get(on);
      if (!h) handlers.set(on, (h = {}));
      h[type] = typeof f === "function" || (f && typeof f === "object") ? f : null;
      if (f) { listenerCount++; wait(type); }
    },
    enumerable: true, configurable: true,
  });
  for (const type of HANDLERS) for (const on of [HTMLElement.prototype, SVGElement.prototype, Document.prototype, G]) Object.defineProperty(on, "on" + type, handler(type));
  for (const type of ["readystatechange", "visibilitychange"]) Object.defineProperty(Document.prototype, "on" + type, handler(type));
  for (const type of ["hashchange", "popstate", "message", "messageerror", "beforeunload", "unload", "pagehide", "pageshow", "online", "offline", "storage", "beforeprint", "afterprint", "rejectionhandled", "unhandledrejection", "languagechange"]) Object.defineProperty(G, "on" + type, handler(type));
  Object.defineProperty(G, Symbol.toStringTag, { value: "Window", configurable: true });
  // Files dropped on an element (3.8): the window calls this. A page that
  // takes them says so in `dragover`; then it hears `drop`.
  Object.defineProperty(G, "__coggg_drop", {
    value(id, x, y, files) {
      const el = wrap(id);
      if (!el) return false;
      const dt = new G.DataTransfer();
      dt.files = new G.FileList(ID, files.map((f) => net.picked(f)));
      dt.dropEffect = "copy";
      const fire = (type) => {
        const e = new G.DragEvent(type, { bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, dataTransfer: dt });
        el.dispatchEvent(e);
        return e.defaultPrevented;
      };
      fire("dragenter");
      if (!fire("dragover")) return false;
      fire("drop");
      return true;
    },
  });
  // `scroll` and `resize` on the window (`scroll` comes up from the document).
  const windowTargets = (type) => type === "scroll" ? [document, G] : [G];
  const isHeard = (t, type) => { const entry = listeners.get(keyOf(t)); return !!(entry && entry[type] && entry[type].length) || ("on" + type in t && typeof t["on" + type] === "function"); };
  hidden("__coggg_windowListens", (type) => foreign.has(type) || more.listens(type) || windowTargets(type).some((t) => isHeard(t, type) || (type === "scroll" && isHeard(t, "scrollend"))));
  // Boxes in the page were scrolled.
  telling("__coggg_scrolled", (ids) => { more.moved("scroll"); measure.scrolled(ids); });
  // The address changed without a new page: a link to `#…`, Back, Forward.
  telling("__coggg_moved", (oldURL) => {
    state = undefined;
    current();
    movedWithin(oldURL, nat.env("url"));
  });
  // Its tab is shown now, or another one is.
  telling("__coggg_away", () => { dispatchEvent(document, new Event("visibilitychange", { bubbles: true })); });
  telling("__coggg_windowEvent", (type) => {
    more.moved(type);
    dispatchEvent(windowTargets(type)[0], new Event(type, { bubbles: type === "scroll" }));
    if (type === "scroll") measure.scrolled([-1]);
  });
  hidden("__coggg_listens", (id, type) => {
    if (foreign.has(type) || awaited.has(id) || nat.getAttr(id, "on" + type) !== null) return true;
    const el = wrap(id), entry = listeners.get(keyOf(el));
    return !!(entry && entry[type] && entry[type].length) || ("on" + type in el && typeof el["on" + type] === "function");
  });
  hidden("__coggg_hasListeners", () => listenerCount > 0);
  telling("__coggg_fetchPart", net.arrived);
  hidden("__coggg_uncaught", (e) => tellError(e, false));
  hidden("__coggg_unhandled", (promise, reason) => !dispatchEvent(G, new PromiseRejectionEvent("unhandledrejection", { cancelable: true, promise, reason })));
  // Only pages that can be trusted, and that have a site, have these.
  hidden("__coggg_here", (evals) => {
    if (!evals) forbidEval();
    if (secure() && /^http/.test(nat.env("origin"))) return;
    delete G.navigator.serviceWorker;
    if (!secure()) { delete G.caches; for (const k of [...Object.keys(passkeys.api), "MediaDevices", "MediaDeviceInfo", "InputDeviceInfo"]) delete G[k]; }
    for (const k of Object.keys(service.api)) if (/^Service/.test(k)) delete G[k];
  });
  hidden("__coggg_worker", (kind, name) => { crew.become(kind, name); });
  // The page is here: its films begin to load.
  hidden("__coggg_films", () => media.hooks.came(0));
  telling("__coggg_film", media.control);
  telling("__coggg_unfull", dom.unfull);
  telling("__coggg_news", (id, kind, ...values) => { const f = background.get(id); if (f) f(kind, ...values); });
})();
