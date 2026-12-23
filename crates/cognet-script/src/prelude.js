// Cognet's web API for page scripts (2.0). Built on the __c_* natives,
// which read and change Cognet's own document tree. Nothing here reaches
// files or the network.
(function () {
  "use strict";
  const G = globalThis;
  const nat = {};
  for (const k of ["nodeType", "tag", "parent", "children", "text", "setText", "getAttr",
    "setAttr", "removeAttr", "attrNames", "create", "createText", "insert", "detach", "clone",
    "qs", "qsa", "matches", "byId", "innerHTML", "setInnerHTML", "insertHTML", "docIds", "rect",
    "env", "out", "fetch", "scrollTop", "setScrollTop", "computed", "supports", "store", "scrollMax", "near", "runNext"]) {
    nat[k] = G["__c_" + k];
    delete G["__c_" + k];
  }
  // Counts changes to the tree, for lists that follow it.
  let version = 0;
  for (const k of ["setAttr", "removeAttr", "insert", "detach", "setInnerHTML", "setText", "insertHTML"]) {
    const f = nat[k];
    nat[k] = (a, b, c) => { version++; return f(a, b, c); };
  }
  // A <script> put into the page runs at once.
  {
    const insert = nat.insert;
    nat.insert = (p, c, r) => { if (insert(p, c, r)) runInserted(); };
  }
  function runInserted() {
    for (;;) {
      try { if (nat.runNext() === null) return; } catch (e) { reportError(e); }
    }
  }
  const ID = Symbol("cognet.node");
  let hiddenFetchDone = () => {};
  const wrappers = new Map();
  const out = (kind, v, flag) => nat.out(kind, v === undefined ? "" : v, !!flag);
  const idOf = (n) => {
    if (n === null || n === undefined || n[ID] === undefined) throw new TypeError("Argument is not a Node");
    return n[ID];
  };

  let wrapping = false;
  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = wrappers.get(id);
    if (w) return w;
    const t = nat.nodeType(id);
    if (t === 9) return document;
    if (t === 1) {
      const tag = nat.tag(id);
      const C = isSvg(id, tag) ? SVGElement : byTag.get(tag) || (tag && tag.includes("-") ? HTMLElement : HTMLUnknownElement);
      w = new C(id);
      wrappers.set(id, w);
      if (registry.size && registry.has(tag)) upgrade(w);
    } else if (t === 3 || t === 8) { wrapping = true; w = t === 3 ? new Text(id) : new Comment(id); wrapping = false; }
    else w = new Node(id);
    wrappers.set(id, w);
    return w;
  }
  // ------------------------------------------------------- custom elements
  // Name -> class, and back. Only elements with a name of their own
  // (`<my-menu>`), not `is=`.
  const registry = new Map();
  const names = new Map();
  const waiting = new Map(); // name -> callbacks of whenDefined()
  const upgraded = new WeakSet();
  const connectedSet = new WeakSet();
  let constructing = null;

  function upgrade(el) {
    const C = registry.get(nat.tag(el[ID]));
    if (!C || upgraded.has(el)) return;
    upgraded.add(el);
    constructing = el;
    try { new C(); } catch (e) { reportError(e); } finally { constructing = null; }
    const watched = C.observedAttributes || [];
    for (const a of watched) {
      const v = nat.getAttr(el[ID], a);
      if (v !== null && v !== undefined) call(el, "attributeChangedCallback", a, null, v);
    }
  }
  function call(el, name, ...args) {
    if (typeof el[name] === "function") try { el[name](...args); } catch (e) { reportError(e); }
  }
  // Elements were put into or taken out of the tree at or below `id`.
  function moved(id, inserted) {
    if (!registry.size || nat.nodeType(id) !== 1) return;
    const all = registry.has(nat.tag(id)) ? [id] : [];
    for (const name of registry.keys()) all.push(...nat.qsa(id, name));
    for (const i of all) {
      const el = wrap(i);
      if (inserted) {
        upgrade(el);
        if (el.isConnected && !connectedSet.has(el)) { connectedSet.add(el); call(el, "connectedCallback"); }
      } else if (connectedSet.has(el) && !el.isConnected) { connectedSet.delete(el); call(el, "disconnectedCallback"); }
    }
  }
  const customElements = {
    define(name, C) {
      name = String(name);
      if (!/^[a-z][^A-Z\s]*-[^A-Z\s]*$/.test(name)) throw new SyntaxError(`"${name}" is not a valid custom element name`);
      if (typeof C !== "function") throw new TypeError("The second argument is not a constructor");
      if (registry.has(name) || names.has(C)) throw new Error(`NotSupportedError: "${name}" or its class is already defined`);
      registry.set(name, C);
      out("define", name);
      names.set(C, name);
      const root = document.documentElement;
      if (root) for (const id of nat.qsa(root[ID], name)) moved(id, true);
      for (const f of waiting.get(name) || []) f(C);
      waiting.delete(name);
    },
    get: (name) => registry.get(name),
    getName: (C) => names.get(C) || null,
    whenDefined: (name) => registry.has(name) ? Promise.resolve(registry.get(name))
      : new Promise((f) => { waiting.set(name, (waiting.get(name) || []).concat(f)); }),
    upgrade(root) { moved(idOf(root), true); },
  };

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
  const live = (target, items) => {
    let seen = -1;
    const now = () => {
      if (seen === version) return;
      const fresh = items();
      seen = version;
      for (let i = 0; i < fresh.length; i++) target[i] = fresh[i];
      target.length = fresh.length;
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
      set() { return true; },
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

  // Elements in the SVG and MathML namespaces: those made with one, and the
  // ones the parser puts there.
  const SVG_NS = "http://www.w3.org/2000/svg", MATH_NS = "http://www.w3.org/1998/Math/MathML", HTML_NS = "http://www.w3.org/1999/xhtml";
  const namespaces = new Map();
  // The parser writes all names small; SVG has some with capitals.
  const SVG_NAMES = new Map("linearGradient radialGradient textPath clipPath foreignObject animateTransform animateMotion feGaussianBlur feOffset feBlend feColorMatrix feComposite feFlood feMerge feMergeNode".split(" ").map((n) => [n.toLowerCase(), n]));
  const SVG_TAGS = new Set("svg path g circle rect line polyline polygon ellipse tspan textpath defs use symbol lineargradient radialgradient stop clippath mask pattern filter foreignobject marker desc animate animatetransform animatemotion fegaussianblur feoffset feblend fecolormatrix fecomposite feflood femerge femergenode image text".split(" "));
  const isSvg = (id, tag) => {
    const ns = namespaces.get(id);
    return ns ? ns === SVG_NS : tag !== null && SVG_TAGS.has(tag);
  };

  // ---------------------------------------------------------------- events
  const nodeListeners = new Map(), otherListeners = new WeakMap();
  const store = (k) => (typeof k === "object" || typeof k === "function" ? otherListeners : nodeListeners);
  // node id (or "w" for window, or another object) -> {type: [{fn, capture, once}]}
  const listeners = { get: (k) => store(k).get(k), set: (k, v) => { store(k).set(k, v); } };
  let listenerCount = 0;
  // Listeners of nodes are kept by number, those of other objects by object.
  const keyOf = (t) => {
    if (t === G || t === undefined || t === null) return "w";
    const id = t[ID];
    return id === undefined ? t : id;
  };

  class Event {
    constructor(type, init) {
      init = init || {};
      this.type = String(type);
      this.bubbles = !!init.bubbles;
      this.cancelable = init.cancelable !== false;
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
    composedPath() { return this._path || []; }
    get srcElement() { return this.target; }
    get cancelBubble() { return this._stop; }
    set cancelBubble(v) { if (v) this._stop = true; }
    initEvent(t, bubbles, cancelable) { this.type = String(t); this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
    initUIEvent(t, b, c, view, detail) { this.initEvent(t, b, c); this.detail = detail || 0; }
    initMouseEvent(t, b, c, view, detail) { this.initUIEvent(t, b, c, view, detail); }
    initCustomEvent(t, b, c, detail) { this.initEvent(t, b, c); this.detail = detail === undefined ? null : detail; }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
  }
  for (const [k, v] of Object.entries({ NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 })) { Event[k] = v; Event.prototype[k] = v; }
  class CustomEvent extends Event { constructor(t, i) { super(t, i); this.detail = i && "detail" in i ? i.detail : null; } }
  class UIEvent extends Event { constructor(t, i) { super(t, i); this.view = G; this.detail = (i && i.detail) || 0; } }
  class MouseEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.clientX = i.clientX || 0; this.clientY = i.clientY || 0;
      this.pageX = this.clientX; this.pageY = this.clientY + (nat.env("scrollY") || 0);
      this.button = i.button || 0; this.buttons = i.buttons || 0;
      this.shiftKey = !!i.shiftKey; this.ctrlKey = !!i.ctrlKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
      this.relatedTarget = i.relatedTarget || null;
    }
  }
  class PointerEvent extends MouseEvent { constructor(t, i) { super(t, i); this.pointerType = "mouse"; this.pointerId = 1; } }
  class KeyboardEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.key = i.key || ""; this.code = i.code || ""; this.repeat = false;
      this.shiftKey = !!i.shiftKey; this.ctrlKey = !!i.ctrlKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
      this.keyCode = this.key.length === 1 ? this.key.toUpperCase().charCodeAt(0)
        : ({ Enter: 13, Escape: 27, Tab: 9, Backspace: 8, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, " ": 32 })[this.key] || 0;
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
  class StorageEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.key = i.key || null; this.newValue = i.newValue || null; this.oldValue = i.oldValue || null; } }
  class InputEvent extends UIEvent { constructor(t, i) { super(t, i); this.data = (i && i.data) || null; this.inputType = (i && i.inputType) || "insertText"; } }
  class FocusEvent extends UIEvent { constructor(t, i) { super(t, i); this.relatedTarget = null; } }
  class SubmitEvent extends Event { constructor(t, i) { super(t, i); this.submitter = (i && i.submitter) || null; } }

  const inlineHandlers = new Map(); // "id:code" -> function
  function inlineHandler(node, type) {
    if (!(node instanceof Element)) return null;
    const code = nat.getAttr(node[ID], "on" + type);
    if (code === null) return null;
    const k = node[ID] + ":" + code;
    let f = inlineHandlers.get(k);
    if (!f) {
      try { f = new Function("event", code); } catch (e) { reportError(e); f = () => {}; }
      inlineHandlers.set(k, f);
    }
    return f;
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
          if (fn) fn.call(target, ev);
        } catch (e) { reportError(e); }
        if (ev._stopNow) return;
      }
    }
    if (capture !== true) {
      const fn = target["on" + ev.type];
      if (typeof fn === "function") {
        // `window.onerror` is told in words.
        if (target === G && ev.type === "error" && ev.lineno !== undefined) {
          try { fn.call(G, ev.message, ev.filename, ev.lineno, ev.colno, ev.error); } catch (e) { out("error", String(e)); }
          return;
        }
        try { if (fn.call(target, ev) === false) ev.preventDefault(); } catch (e) { reportError(e); }
      }
    }
  }

  function dispatchEvent(target, ev) {
    ev.target = target;
    const path = [];
    if (target !== G) {
      let n = target;
      while (n) { path.push(n); n = n === document || !(n instanceof Node) ? null : n.parentNode; }
      if (path[path.length - 1] === document) path.push(G);
    } else path.push(G);
    if (target !== G && !(target instanceof Node)) path.length = 1;
    ev._path = path;
    for (let i = path.length - 1; i > 0 && !ev._stop; i--) { ev.eventPhase = 1; invoke(path[i], ev, true); }
    if (!ev._stop) { ev.eventPhase = 2; invoke(path[0], ev, null); }
    if (ev.bubbles) for (let i = 1; i < path.length && !ev._stop; i++) { ev.eventPhase = 3; invoke(path[i], ev, false); }
    ev.eventPhase = 0;
    ev.currentTarget = null;
    return !ev.defaultPrevented;
  }

  class EventTarget {
    addEventListener(type, fn, opts) {
      if (!fn) return;
      const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
      const once = !!(opts && typeof opts === "object" && opts.once);
      const signal = opts && typeof opts === "object" ? opts.signal : null;
      if (signal) { if (signal.aborted) return; signal.addEventListener("abort", () => this.removeEventListener(type, fn, opts)); }
      const k = keyOf(this);
      let entry = listeners.get(k);
      if (!entry) { entry = {}; listeners.set(k, entry); }
      const arr = entry[type] || (entry[type] = []);
      if (arr.some((l) => l.fn === fn && l.capture === capture)) return;
      arr.push({ fn, capture, once });
      listenerCount++;
    }
    removeEventListener(type, fn, opts) {
      const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
      const entry = listeners.get(keyOf(this));
      if (!entry || !entry[type]) return;
      entry[type] = entry[type].filter((l) => !(l.fn === fn && l.capture === capture && (l.gone = true)));
    }
    dispatchEvent(ev) {
      if (ev.type === "click" && this instanceof Element && ev instanceof MouseEvent) return clickOn(this, ev);
      return dispatchEvent(this, ev);
    }
  }

  // A click made by a script, and what the element does when clicked.
  function clickOn(el, ev) {
    let t = el;
    while (t && !/^(a|area|button|input|label|select|summary)$/.test(t.localName)) t = t.parentElement;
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
    } else if (t && t.isConnected) out("activate", t[ID]);
    return true;
  }

  // ------------------------------------------------------------------ nodes
  class Node extends EventTarget {
    constructor(id) { super(); Object.defineProperty(this, ID, { value: id }); }
    get nodeType() { return nat.nodeType(this[ID]); }
    get nodeName() {
      const t = this.nodeType;
      return t === 1 ? this.tagName : t === 3 ? "#text" : t === 8 ? "#comment" : t === 9 ? "#document" : "#node";
    }
    get ownerDocument() { return this === document ? null : document; }
    get [Symbol.toStringTag]() { return this.constructor.name; }
    get baseURI() { return nat.env("url"); }
    get parentNode() { return wrap(nat.parent(this[ID])); }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get childNodes() { return keep(0, this, () => liveNodes(() => nat.children(this[ID]))); }
    get firstChild() { return wrap(nat.near(this[ID], 0)); }
    get lastChild() { return wrap(nat.near(this[ID], 1)); }
    get nextSibling() { return wrap(nat.near(this[ID], 2)); }
    get previousSibling() { return wrap(nat.near(this[ID], 3)); }
    get isConnected() { let i = this[ID]; while (i > 0) i = nat.parent(i); return i === 0; }
    get textContent() { return nat.text(this[ID]); }
    set textContent(v) { nat.setText(this[ID], v === null || v === undefined ? "" : String(v)); }
    get nodeValue() { const t = this.nodeType; return t === 3 || t === 8 ? nat.text(this[ID]) : null; }
    set nodeValue(v) { const t = this.nodeType; if (t === 3 || t === 8) nat.setText(this[ID], String(v)); }
    hasChildNodes() { return nat.near(this[ID], 0) >= 0; }
    contains(n) { if (!n) return false; const me = this[ID]; let i = idOf(n); while (i >= 0) { if (i === me) return true; i = nat.parent(i); } return false; }
    _adopt(n) {
      if (n instanceof DocumentFragment) {
        const kids = nat.children(n[ID]);
        return kids;
      }
      return [idOf(n)];
    }
    appendChild(n) { for (const k of this._adopt(n)) { nat.insert(this[ID], k, -1); moved(k, true); } return n; }
    insertBefore(n, ref) {
      if (ref === n) ref = n.nextSibling;
      const r = ref === null || ref === undefined ? -1 : idOf(ref);
      for (const k of this._adopt(n)) { nat.insert(this[ID], k, r); moved(k, true); }
      return n;
    }
    removeChild(n) { if (nat.parent(idOf(n)) !== this[ID]) throw new Error("NotFoundError: not a child"); nat.detach(n[ID]); moved(n[ID], false); return n; }
    replaceChild(n, old) { this.insertBefore(n, old); return this.removeChild(old); }
    remove() { nat.detach(this[ID]); moved(this[ID], false); }
    cloneNode(deep) {
      const copy = nat.clone(this[ID], !!deep);
      if (namespaces.has(this[ID])) namespaces.set(copy, namespaces.get(this[ID]));
      if (deep) cloneContents(this[ID], copy);
      return this.nodeType === 11 ? fragmentOf(copy) : wrap(copy);
    }
    isEqualNode(o) { return o && o.outerHTML === this.outerHTML; }
    isSameNode(o) { return o === this; }
    compareDocumentPosition(o) {
      if (o === this) return 0;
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
    getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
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
      return args.map((a) => (a instanceof Node ? a : document.createTextNode(String(a))));
    }
    append(...a) { for (const n of this._nodes(a)) this.appendChild(n); }
    prepend(...a) { const f = this.firstChild; for (const n of this._nodes(a)) this.insertBefore(n, f); }
    before(...a) { const p = this.parentNode; if (p) for (const n of this._nodes(a)) p.insertBefore(n, this); }
    after(...a) { const p = this.parentNode; if (!p) return; const nx = this.nextSibling; for (const n of this._nodes(a)) p.insertBefore(n, nx); }
    replaceWith(...a) { const p = this.parentNode; if (!p) return; this.before(...a); this.remove(); }
    replaceChildren(...a) { for (const c of [...this.childNodes]) c.remove(); this.append(...a); }
  }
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
    get wholeText() { return this.data; }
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
  function parseStyle(text) {
    const m = new Map();
    for (const part of (text || "").split(";")) {
      const i = part.indexOf(":");
      if (i > 0) m.set(part.slice(0, i).trim().toLowerCase(), part.slice(i + 1).trim());
    }
    return m;
  }
  // CSS names as scripts write them: `backgroundColor`, `cssFloat`.
  const cssName = (p) => p === "cssFloat" ? "float" : p.startsWith("--") ? p : camelToKebab(p);
  const known = new Map();
  const knownName = (p) => {
    let k = known.get(p);
    if (k === undefined) { k = nat.supports(cssName(p), ""); known.set(p, k); }
    return k;
  };
  const styles = new WeakMap();
  function styleProxy(el) {
    let proxy = styles.get(el);
    if (proxy) return proxy;
    let text = null, map = new Map();
    const read = () => {
      const now = nat.getAttr(el[ID], "style") || "";
      if (now !== text) { text = now; map = parseStyle(now); }
      return map;
    };
    const write = (m) => {
      const s = [...m].filter(([, v]) => v !== "").map(([k, v]) => k + ": " + v + ";").join(" ");
      if (s === text) return;
      if (s) nat.setAttr(el[ID], "style", s); else nat.removeAttr(el[ID], "style");
      text = s; map = m;
    };
    const bare = (v) => v.replace(/\s*!\s*important\s*$/i, "");
    const put = (p, v) => {
      const m = new Map(read());
      if (v === "") m.delete(p); else m.set(p, v);
      write(m);
    };
    const api = {
      getPropertyValue: (p) => bare(read().get(String(p)) || ""),
      getPropertyPriority: (p) => /!\s*important\s*$/i.test(read().get(String(p)) || "") ? "important" : "",
      setProperty: (p, v, prio) => {
        v = v === null || v === undefined ? "" : String(v);
        if (v === "" || !knownName(String(p)) || nat.supports(String(p), v)) put(String(p), v && prio ? v + " !important" : v);
      },
      removeProperty: (p) => { const old = api.getPropertyValue(p); put(String(p), ""); return old; },
      item: (i) => [...read().keys()][i] || "",
      get cssText() { return nat.getAttr(el[ID], "style") || ""; },
      set cssText(v) { nat.setAttr(el[ID], "style", String(v)); },
      get length() { return read().size; },
      get parentRule() { return null; },
    };
    proxy = new Proxy(api, {
      get(t, p) {
        if (typeof p === "symbol") return p === Symbol.toStringTag ? "CSSStyleDeclaration" : t[p];
        if (p in t) return t[p];
        const v = read().get(cssName(p));
        if (v !== undefined) return bare(v);
        return knownName(p) ? "" : /^\d+$/.test(p) ? t.item(+p) || undefined : undefined;
      },
      has(t, p) { return typeof p === "string" && (p in t || knownName(p)); },
      set(t, p, v) {
        if (p === "cssText") { t.cssText = v; return true; }
        if (typeof p !== "string") return true;
        v = v === null || v === undefined ? "" : String(v);
        const name = cssName(p);
        // A value that isn't valid changes nothing.
        // One Cognet doesn't know is kept, for the page to read back.
        if (v === "" || !knownName(p) || nat.supports(name, v)) put(name, v);
        return true;
      },
      ownKeys() { return [...read().keys()]; },
      getOwnPropertyDescriptor(t, p) { return read().has(p) ? { value: bare(read().get(p)), enumerable: true, configurable: true } : undefined; },
    });
    styles.set(el, proxy);
    return proxy;
  }

  // What the cascade made of an element, as of the last layout.
  function getComputedStyle(el, pseudo) {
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

  const px = (el, p) => Math.round(parseFloat(nat.computed(el[ID], p)) || 0);
  const isRoot = (el) => el.localName === "html";
  const isInline = (el) => nat.computed(el[ID], "display") === "inline" && !/^(img|input|button|select|textarea|svg|canvas|video|iframe)$/.test(el.localName);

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
    constructor(name, el) { this.name = this.nodeName = this.localName = name; this._el = el; this._v = ""; this.specified = true; this.nodeType = 2; this.namespaceURI = this.prefix = null; }
    get value() { return this._el ? this._el.getAttribute(this.name) || "" : this._v; }
    set value(v) { if (this._el) this._el.setAttribute(this.name, v); else this._v = String(v); }
    get nodeValue() { return this.value; }
    set nodeValue(v) { this.value = v; }
    get textContent() { return this.value; }
    get ownerElement() { return this._el; }
    get ownerDocument() { return document; }
    get isId() { return this.name === "id"; }
  }
  class Element extends Node {
    get tagName() { const t = nat.tag(this[ID]) || ""; return namespaces.has(this[ID]) || SVG_TAGS.has(t) && isSvg(this[ID], t) ? SVG_NAMES.get(t) || t : t.toUpperCase(); }
    get namespaceURI() { const id = this[ID]; return namespaces.get(id) || (isSvg(id, nat.tag(id)) ? SVG_NS : HTML_NS); }
    get prefix() { return null; }
    get localName() { return nat.tag(this[ID]); }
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
      const old = upgraded.has(this) ? this.getAttribute(n) : null;
      nat.setAttr(this[ID], String(n), String(v));
      this._attributeChanged(n, old, String(v));
    }
    removeAttribute(n) {
      const old = upgraded.has(this) ? this.getAttribute(n) : null;
      nat.removeAttr(this[ID], String(n));
      if (old !== null) this._attributeChanged(n, old, null);
    }
    _attributeChanged(n, old, now) {
      if (upgraded.has(this) && (this.constructor.observedAttributes || []).includes(String(n))) call(this, "attributeChangedCallback", String(n), old, now);
    }
    hasAttribute(n) { return nat.getAttr(this[ID], String(n)) !== null; }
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
      if (registry.size) for (const c of nat.children(this[ID])) moved(c, true);
    }
    get outerHTML() { return nat.innerHTML(this[ID], true); }
    set outerHTML(v) {
      const p = this.parentNode;
      if (!p) return;
      const tmp = document.createElement("div");
      tmp.innerHTML = String(v);
      for (const c of [...tmp.childNodes]) p.insertBefore(c, this);
      this.remove();
    }
    get innerText() { return this.textContent; }
    set innerText(v) { this.textContent = v; }
    get outerText() { return this.textContent; }
    insertAdjacentHTML(where, html) {
      const w = { beforebegin: 0, afterbegin: 1, beforeend: 2, afterend: 3 }[String(where).toLowerCase()];
      if (w === undefined) throw new SyntaxError("bad position");
      nat.insertHTML(this[ID], w, String(html));
      const p = w === 0 || w === 3 ? nat.parent(this[ID]) : this[ID];
      if (registry.size && p >= 0) for (const c of nat.children(p)) moved(c, true);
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
    get dataset() { return datasetProxy(this); }
    getBoundingClientRect() { return rectOf(this); }
    getClientRects() { return [rectOf(this)]; }
    get offsetWidth() { return Math.round(rectOf(this).width); }
    get offsetHeight() { return Math.round(rectOf(this).height); }
    // Counted from the inner edge of the nearest box others are placed in.
    get offsetLeft() { const p = this.offsetParent; return Math.round(rectOf(this).left - (p && p !== document.body ? rectOf(p).left + p.clientLeft : 0)); }
    get offsetTop() {
      const r = nat.rect(this[ID]), p = this.offsetParent, q = p && p !== document.body ? nat.rect(p[ID]) : null;
      return r ? Math.round(r[4] - (q ? q[4] + p.clientTop : 0)) : 0;
    }
    get offsetParent() {
      if (this === document.body || !nat.rect(this[ID]) || nat.computed(this[ID], "position") === "fixed") return null;
      let p = this.parentElement;
      while (p && p !== document.body && nat.computed(p[ID], "position") === "static" && !/^(td|th|table)$/.test(p.localName)) p = p.parentElement;
      return p;
    }
    get clientTop() { return px(this, "border-top-width"); }
    get clientLeft() { return px(this, "border-left-width"); }
    get clientWidth() { return isRoot(this) ? nat.env("width") : isInline(this) ? 0 : Math.max(0, this.offsetWidth - px(this, "border-left-width") - px(this, "border-right-width")); }
    get clientHeight() { return isRoot(this) ? nat.env("height") : isInline(this) ? 0 : Math.max(0, this.offsetHeight - px(this, "border-top-width") - px(this, "border-bottom-width")); }
    get scrollWidth() { return this.clientWidth; }
    get scrollHeight() { return isRoot(this) ? Math.max(nat.env("pageHeight"), nat.env("height")) : this.clientHeight + Math.round(nat.scrollMax(this[ID])); }
    get scrollTop() { return isRoot(this) ? nat.env("scrollY") : nat.scrollTop(this[ID]); }
    set scrollTop(v) { if (isRoot(this)) out("scroll", Number(v) || 0); else nat.setScrollTop(this[ID], Number(v) || 0); }
    get scrollLeft() { return 0; }
    set scrollLeft(v) {}
    scrollIntoView() { const r = nat.rect(this[ID]); if (r) out("scroll", r[4]); }
    scrollTo(x, y) { this.scrollTop = typeof x === "object" ? (x.top || 0) : Number(y) || 0; }
    scroll(x, y) { this.scrollTo(x, y); }
    scrollBy(x, y) { this.scrollTop += typeof x === "object" ? (x.top || 0) : Number(y) || 0; }
    focus() {
      if (nat.env("focus") === this[ID] || focused === this) return;
      focused = this;
      const text = this instanceof HTMLInputElement && typeof this.value === "string";
      const at = text ? [this.selectionStart, this.selectionEnd] : null;
      out("focus", this[ID]);
      // The caret goes where it was, at first before the text.
      if (at) out("caret", this[ID] + " " + at.join(" "));
    }
    blur() { if (focused === this || nat.env("focus") === this[ID]) { focused = null; out("focus", -1); } }
    click() { clickOn(this, new MouseEvent("click", { bubbles: true, cancelable: true })); }
    // What a component puts in its shadow tree is shown in the page's own.
    attachShadow(o) { if (o && o.mode === "open") shadows.add(this); return this; }
    get shadowRoot() { return shadows.has(this) ? this : null; }
    get host() { return this; }
    get adoptedStyleSheets() { return []; }
    set adoptedStyleSheets(v) {}
    get assignedSlot() { return null; }
    setPointerCapture() {} releasePointerCapture() {} hasPointerCapture() { return false; }
    checkVisibility() { return nat.rect(this[ID]) !== null; }
    animate() { return { finished: Promise.resolve(), cancel() {}, play() {}, pause() {}, onfinish: null }; }
    getAnimations() { return []; }
    requestFullscreen() { return Promise.reject(new Error("not supported")); }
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
  const shadows = new WeakSet();
  let focused = null;
  class HTMLElement extends Element {
    constructor(id) {
      if (id === undefined) {
        // `super()` in a custom element's class: the element being upgraded,
        // or a new one for `new MyElement()`.
        let el = constructing;
        constructing = null;
        if (!el) {
          const name = names.get(new.target);
          if (!name) throw new TypeError("Illegal constructor");
          const fresh = nat.create(name);
          el = new HTMLElement(fresh);
          wrappers.set(fresh, el);
          upgraded.add(el);
        }
        Object.setPrototypeOf(el, new.target.prototype);
        return el;
      }
      super(id);
    }
  }
  reflect(HTMLElement, ["title", "lang", "dir", ["hidden", "hidden", "b"], ["tabIndex", "tabindex", "n"],
    "href", "src", "alt", "name", "rel", "media", "as", "target", "placeholder", "action", "method", "type", "role",
    ["disabled", "disabled", "b"], ["required", "required", "b"], ["readOnly", "readonly", "b"],
    ["multiple", "multiple", "b"], ["autofocus", "autofocus", "b"], ["open", "open", "b"], "htmlFor",
    ["inert", "inert", "b"], ["draggable", "draggable", "b"], ["spellcheck", "spellcheck", "b"], ["noValidate", "novalidate", "b"], ["defaultChecked", "checked", "b"], ["defaultSelected", "selected", "b"],
    "min", "max", "step", "pattern", "autocomplete", "label", "size", "rows", "cols", "wrap", "accept", "content", "cite", "nonce", "slot", "enctype", "sizes", "srcset", "scope", "summary", ["accessKey", "accesskey"], ["httpEquiv", "http-equiv"], ["maxLength", "maxlength", "n"], ["dateTime", "datetime"], ["allowFullscreen", "allowfullscreen", "b"],
    ["width", "width", "n"], ["height", "height", "n"], ["colSpan", "colspan", "n"], ["rowSpan", "rowspan", "n"]]);
  Object.defineProperty(HTMLElement.prototype, "contentEditable", {
    get() { return nat.getAttr(this[ID], "contenteditable") || "inherit"; }, set(v) { nat.setAttr(this[ID], "contenteditable", String(v)); }, configurable: true,
  });
  Object.defineProperty(HTMLElement.prototype, "isContentEditable", { get() { return false; }, configurable: true });
  Object.defineProperty(HTMLElement.prototype, "htmlFor", {
    get() { return nat.getAttr(this[ID], "for") || ""; }, set(v) { nat.setAttr(this[ID], "for", String(v)); },
  });
  Object.defineProperty(HTMLElement.prototype, "value", {
    get() {
      const t = nat.tag(this[ID]);
      if (t === "textarea") return nat.text(this[ID]);
      if (t === "select") { const o = this.querySelector("option[selected]") || this.querySelector("option"); return o ? o.value : ""; }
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
      get() { return nat.getAttr(this[ID], attr) !== null; },
      set(v) {
        if (v) {
          // One checked radio per group, one selected option per single select.
          if (prop === "checked" && /^radio$/i.test(this.type) && this.name) {
            const f = this.closest("form") || document;
            for (const r of f.querySelectorAll('input[type="radio"]')) if (r.name === this.name && r !== this) nat.removeAttr(r[ID], "checked");
          }
          if (prop === "selected") { const s = this.closest("select"); if (s && !s.multiple) for (const o of s.querySelectorAll("option")) if (o !== this) nat.removeAttr(o[ID], "selected"); }
          nat.setAttr(this[ID], attr, "");
        } else nat.removeAttr(this[ID], attr);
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
  Object.defineProperty(HTMLElement.prototype, "form", { get() { return this.closest("form"); } });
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
  class HTMLMediaElement extends HTMLElement {
    play() { return Promise.reject(new DOMException("Cognet doesn't play media yet", "NotSupportedError")); }
    pause() {} load() {} canPlayType() { return ""; } addTextTrack() { return { addCue() {} }; }
    get paused() { return true; }
    get duration() { return NaN; }
    get currentTime() { return 0; }
    set currentTime(v) {}
    get readyState() { return 0; }
  }
  class HTMLCanvasElement extends HTMLElement {
    getContext() { return null; }
    toDataURL() { return "data:,"; }
  }
  class HTMLAnchorElement extends HTMLElement {
    _u() { try { return new URL(this.getAttribute("href") || "", location.href); } catch (e) { return null; } }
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
    get complete() { return true; }
    get naturalWidth() { return this.offsetWidth; }
    get naturalHeight() { return this.offsetHeight; }
    decode() { return Promise.resolve(); }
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
  // What is in a <template> lives in a fragment of its own, made when a
  // script first asks for it.
  const contents = new Map();
  const fragmentOf = (id) => {
    let f = wrappers.get(id);
    if (!(f instanceof DocumentFragment)) { wrapping = true; f = new DocumentFragment(id); wrapping = false; wrappers.set(id, f); }
    return f;
  };
  function cloneContents(from, to) {
    if (!contents.size) return;
    const inside = (id) => (nat.tag(id) === "template" ? [id] : []).concat(nat.qsa(id, "template"));
    const a = inside(from), b = inside(to);
    a.forEach((t, i) => { const f = contents.get(t); if (f && b[i] !== undefined) contents.set(b[i], f.cloneNode(true)); });
  }
  class HTMLTemplateElement extends HTMLElement {
    get content() {
      let f = contents.get(this[ID]);
      if (!f) {
        f = document.createDocumentFragment();
        for (const c of nat.children(this[ID])) nat.insert(f[ID], c, -1);
        contents.set(this[ID], f);
      }
      return f;
    }
    get innerHTML() { return nat.innerHTML(this.content[ID], false); }
    set innerHTML(v) { nat.setInnerHTML(this.content[ID], v === null ? "" : String(v)); }
  }
  class DocumentFragment extends Node {
    constructor(id) { super(wrapping ? id : nat.create("cognet-fragment")); if (!wrapping) wrappers.set(this[ID], this); }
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
    get className() { const el = this; return { get baseVal() { return el.getAttribute("class") || ""; }, set baseVal(v) { el.setAttribute("class", v); }, get animVal() { return this.baseVal; }, toString() { return this.baseVal; } }; }
    get ownerSVGElement() { return this.closest("svg"); }
    getBBox() { const r = rectOf(this); return { x: 0, y: 0, width: r.width, height: r.height }; }
    getTotalLength() { return 0; }
    createSVGRect() { return { x: 0, y: 0, width: 0, height: 0 }; }
  }
  for (const k of ["tabIndex", "nonce"]) Object.defineProperty(SVGElement.prototype, k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k));
  // The class of each kind of element. Those without anything of their own
  // still have a class each, for `instanceof`.
  const byTag = new Map([["input", HTMLInputElement], ["textarea", HTMLTextAreaElement], ["button", HTMLButtonElement], ["form", HTMLFormElement],
    ["a", HTMLAnchorElement], ["area", HTMLAnchorElement], ["img", HTMLImageElement], ["select", HTMLSelectElement], ["option", HTMLOptionElement],
    ["template", HTMLTemplateElement], ["script", HTMLScriptElement], ["table", HTMLTableElement], ["tr", HTMLTableRowElement], ["label", HTMLLabelElement],
    ["canvas", HTMLCanvasElement]]);
  const plainClasses = {};
  for (const [name, tags, base] of [["Div", "div"], ["Span", "span"], ["Paragraph", "p"], ["Body", "body"], ["Head", "head"], ["Html", "html"], ["Heading", "h1 h2 h3 h4 h5 h6"],
    ["UList", "ul"], ["OList", "ol"], ["LI", "li"], ["DList", "dl"], ["Pre", "pre listing xmp"], ["Quote", "blockquote q"], ["HR", "hr"], ["BR", "br"], ["Link", "link"], ["Style", "style"],
    ["Meta", "meta"], ["Title", "title"], ["Base", "base"], ["IFrame", "iframe"], ["Object", "object"], ["Embed", "embed"], ["FieldSet", "fieldset"], ["Legend", "legend"], ["OptGroup", "optgroup"],
    ["DataList", "datalist"], ["Output", "output"], ["Progress", "progress"], ["Meter", "meter"], ["Details", "details"], ["Dialog", "dialog"], ["Slot", "slot"], ["Picture", "picture"], ["Source", "source"],
    ["Track", "track"], ["Map", "map"], ["TableSection", "thead tbody tfoot"], ["TableCell", "td th"], ["TableCaption", "caption"], ["TableCol", "col colgroup"], ["Time", "time"], ["Data", "data"], ["Param", "param"],
    ["Mod", "ins del"], ["Menu", "menu"], ["Video", "video", HTMLMediaElement], ["Audio", "audio", HTMLMediaElement]]) {
    const C = class extends (base || HTMLElement) {};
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
  move(["disabled"], [HTMLInputElement, HTMLOptionElement, P.HTMLOptGroupElement, P.HTMLFieldSetElement, P.HTMLLinkElement, P.HTMLStyleElement]);
  Object.assign(plainClasses, { HTMLMediaElement, HTMLUnknownElement });
  Object.defineProperties(plainClasses.HTMLDialogElement.prototype, {
    show: { value() { this.open = true; } }, showModal: { value() { this.open = true; } },
    close: { value(v) { if (!this.open) return; this.open = false; if (v !== undefined) this.returnValue = v; dispatchEvent(this, new Event("close")); } },
  });
  Object.defineProperties(plainClasses.HTMLIFrameElement.prototype, { contentWindow: { get() { return null; } }, contentDocument: { get() { return null; } } });
  Object.defineProperty(plainClasses.HTMLSlotElement.prototype, "assignedNodes", { value() { return []; } });
  Object.defineProperty(plainClasses.HTMLSlotElement.prototype, "assignedElements", { value() { return []; } });
  for (const C of [plainClasses.HTMLStyleElement, plainClasses.HTMLLinkElement]) Object.defineProperty(C.prototype, "sheet", { get() { return sheetOf(this); }, configurable: true });

  // Style sheets as scripts see them: enough to add rules to a <style>.
  const sheets = new WeakMap();
  class CSSStyleSheet {
    constructor() { this._rules = []; this.disabled = false; this.media = []; this.href = null; this.ownerNode = null; this.type = "text/css"; }
    get cssRules() { return this._rules; }
    get rules() { return this._rules; }
    insertRule(text, i) {
      i = i === undefined ? 0 : i;
      this._rules.splice(i, 0, new CSSRule(String(text), this));
      this._write();
      return i;
    }
    addRule(sel, text, i) { this.insertRule(sel + "{" + text + "}", i === undefined ? this._rules.length : i); return -1; }
    deleteRule(i) { this._rules.splice(i, 1); this._write(); }
    replaceSync(text) { this._rules = splitRules(text).map((t) => new CSSRule(t, this)); this._write(); }
    replace(text) { this.replaceSync(text); return Promise.resolve(this); }
    _write() { if (this.ownerNode && this.ownerNode.localName === "style") nat.setText(this.ownerNode[ID], this._rules.map((r) => r.cssText).join("\n")); }
  }
  class CSSRule {
    constructor(text, sheet) {
      this.cssText = text; this.parentStyleSheet = sheet; this.parentRule = null;
      const i = text.indexOf("{");
      this.type = text[0] === "@" ? (/^@media/i.test(text) ? 4 : /^@keyframes|^@-webkit-keyframes/i.test(text) ? 7 : /^@font-face/i.test(text) ? 5 : /^@import/i.test(text) ? 3 : 12) : 1;
      if (this.type === 1) { this.selectorText = text.slice(0, i).trim(); const m = parseStyle(text.slice(i + 1, text.lastIndexOf("}"))); this.style = { cssText: text.slice(i + 1, text.lastIndexOf("}")).trim(), getPropertyValue: (p) => m.get(p) || "", length: m.size }; }
      else if (this.type === 4) { this.media = { mediaText: text.slice(6, i).trim() }; this.cssRules = splitRules(text.slice(i + 1, text.lastIndexOf("}"))).map((t) => new CSSRule(t, sheet)); }
    }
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
    if (!s || (s._text !== undefined && s._text !== text && text !== s._rules.map((r) => r.cssText).join("\n"))) {
      s = new CSSStyleSheet();
      s._rules = splitRules(text).map((t) => new CSSRule(t, s));
      s._text = text;
      s.ownerNode = el;
      s.href = el.localName === "link" ? el.href || null : null;
      sheets.set(el, s);
    }
    return s;
  }

  class DOMException extends Error {
    constructor(m, n) { super(m || ""); Object.defineProperty(this, "name", { value: n || "Error", configurable: true }); this.code = { NotFoundError: 8, NotSupportedError: 9, SyntaxError: 12, AbortError: 20, QuotaExceededError: 22 }[this.name] || 0; }
  }

  // --------------------------------------------------------------- document
  const docIds = () => nat.docIds();
  class Document extends Node {
    constructor() { super(0); this.readyState = "loading"; }
    get currentScript() { return wrap(nat.env("script")); }
    get documentElement() { return wrap(docIds()[1]); }
    get head() { return wrap(docIds()[2]); }
    get body() { return wrap(docIds()[3]); }
    get title() { const t = this.querySelector("title"); return t ? t.textContent.trim() : ""; }
    set title(v) {
      let t = this.querySelector("title");
      if (!t) { t = this.createElement("title"); if (this.head) this.head.appendChild(t); }
      t.textContent = String(v);
    }
    get children() { const h = this.documentElement; return list(h ? [h[ID]] : []); }
    get firstElementChild() { return this.documentElement; }
    getElementById(i) { return wrap(nat.byId(String(i))); }
    querySelector(s) { return wrap(nat.qs(this[ID], String(s))); }
    querySelectorAll(s) { return list(nat.qsa(this[ID], String(s))); }
    getElementsByTagName(t) { return liveElements(() => nat.qsa(this[ID], cssEscape(t))); }
    getElementsByTagNameNS(ns, t) { return this.getElementsByTagName(t); }
    getElementsByClassName(c) { return liveElements(() => nat.qsa(this[ID], classSelector(c))); }
    getElementsByName(n) { return this.querySelectorAll('[name="' + String(n).replace(/"/g, '\\"') + '"]'); }
    createElement(t) { return wrap(nat.create(String(t))); }
    createElementNS(ns, t) {
      const id = nat.create(String(t).replace(/^.*:/, ""));
      if (ns && ns !== HTML_NS) namespaces.set(id, String(ns));
      return wrap(id);
    }
    createAttribute(n) { return new Attr(String(n).toLowerCase(), null); }
    createAttributeNS(ns, n) { return new Attr(String(n), null); }
    createCDATASection(t) { return this.createTextNode(t); }
    createProcessingInstruction(t, d) { return this.createComment(t + " " + d); }
    importNode(n, deep) { return n.cloneNode(deep); }
    adoptNode(n) { if (n.parentNode) n.remove(); return n; }
    createTextNode(t) { return wrap(nat.createText(String(t), false)); }
    createComment(t) { return wrap(nat.createText(String(t), true)); }
    createDocumentFragment() { return new DocumentFragment(); }
    createEvent(kind) {
      const C = { customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, uievent: UIEvent, uievents: UIEvent, focusevent: FocusEvent, hashchangeevent: HashChangeEvent }[String(kind).toLowerCase()] || Event;
      return new C("");
    }
    createRange() { return new Range(); }
    createTreeWalker(root, show, filter) { return new TreeWalker(root, show, filter); }
    createNodeIterator(root, show, filter) { return new NodeIterator(root, show, filter); }
    get implementation() { return implementation; }
    get styleSheets() { return this.querySelectorAll("style, link[rel~=stylesheet]").map(sheetOf).filter(Boolean); }
    get adoptedStyleSheets() { return adopted; }
    set adoptedStyleSheets(v) { adopt([...v]); }
    get doctype() { const d = nat.children(0).find((c) => nat.nodeType(c) === 10); return d === undefined ? null : { name: "html", nodeType: 10, nodeName: "html", publicId: "", systemId: "", ownerDocument: this }; }
    get fonts() { return { ready: Promise.resolve(), status: "loaded", check: () => true, load: () => Promise.resolve([]), addEventListener() {}, removeEventListener() {}, forEach() {}, add() {}, size: 0 }; }
    get lastModified() { return "01/01/1970 00:00:00"; }
    get contentType() { return "text/html"; }
    get charset() { return "UTF-8"; }
    get inputEncoding() { return "UTF-8"; }
    get dir() { return this.documentElement ? this.documentElement.dir : ""; }
    get designMode() { return "off"; }
    get fullscreenElement() { return null; }
    get pointerLockElement() { return null; }
    get childElementCount() { return this.children.length; }
    get lastElementChild() { return this.documentElement; }
    get anchors() { return this.querySelectorAll("a[name]"); }
    get embeds() { return this.querySelectorAll("embed"); }
    get all() { return this.querySelectorAll("*"); }
    get [Symbol.toStringTag]() { return "HTMLDocument"; }
    get activeElement() { return [focused, wrap(nat.env("focus"))].find((e) => e && e.isConnected) || this.body; }
    hasFocus() { return true; }
    get cookie() { return nat.env("cookie"); }
    set cookie(v) { out("cookie", String(v)); }
    get location() { return location; }
    set location(v) { location.href = v; }
    get URL() { return location.href; }
    get documentURI() { return location.href; }
    get referrer() { return ""; }
    get domain() { return location.hostname; }
    get defaultView() { return G; }
    get visibilityState() { return "visible"; }
    get hidden() { return false; }
    get compatMode() { return "CSS1Compat"; }
    get characterSet() { return "UTF-8"; }
    get forms() { return keep(3, this, () => liveElements(() => nat.qsa(0, "form"))); }
    get images() { return elements(nat.qsa(0, "img")); }
    get links() { return elements(nat.qsa(0, "a[href]")); }
    get scripts() { return elements(nat.qsa(0, "script")); }
    get scrollingElement() { return this.documentElement; }
    write(...s) {
      // While the page loads, what a script writes goes right after it. All
      // it has written so far is read again, as tags may come in pieces.
      const at = this.currentScript, b = this.body;
      if (!at || !at.parentNode || at.closest("head") || this.readyState !== "loading") {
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
      const whole = (written.text.match(/<\/script\s*>/gi) || []).length;
      if (whole > written.ran) { const from = written.ran; written.ran = whole; startScripts(written.nodes, from, whole); }
    }
    writeln(...s) { this.write(...s, "\n"); }
    open() {} close() {}
    execCommand() { return false; }
    getSelection() { return G.getSelection(); }
    elementFromPoint() { return this.body; }
  }
  // What the script now running has written into the page.
  let written = null;
  const following = (n) => { const l = []; while ((n = n.nextSibling)) l.push(n); return l; };
  // Markup's own scripts don't run; new copies of them do.
  function startScripts(nodes, from, to) {
    const found = nodes.flatMap((n) => (n.nodeType !== 1 ? [] : n.localName === "script" ? [n] : [...n.querySelectorAll("script")]));
    for (const old of found.slice(from || 0, to)) {
      const s = document.createElement("script");
      for (const a of nat.attrNames(old[ID])) nat.setAttr(s[ID], a, nat.getAttr(old[ID], a));
      s.textContent = old.textContent;
      if (old.parentNode) old.parentNode.replaceChild(s, old);
    }
  }
  // Style sheets a script gives the document: a <style> each.
  let adopted = [];
  function adopt(list) {
    for (const s of adopted) if (!list.includes(s) && s.ownerNode) { s.ownerNode.remove(); s.ownerNode = null; }
    adopted = list;
    for (const s of list) if (!s.ownerNode && document.head) { s.ownerNode = document.createElement("style"); s._write(); document.head.appendChild(s.ownerNode); }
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
  class NodeIterator extends TreeWalker {
    constructor(...a) { super(...a); this._begun = false; }
    get referenceNode() { return this.currentNode; }
    nextNode() { if (!this._begun) { this._begun = true; if (this._test(this.root) === 1) return this.root; } return this._step(1); }
    detach() {}
  }
  class Range {
    constructor() { this.startContainer = this.endContainer = this.commonAncestorContainer = document; this.startOffset = this.endOffset = 0; }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    setStart(n, o) { this.startContainer = n; this.startOffset = o; this._common(); }
    setEnd(n, o) { this.endContainer = n; this.endOffset = o; this._common(); }
    setStartBefore(n) { this.setStart(n.parentNode, n.parentNode.childNodes.indexOf(n)); }
    setStartAfter(n) { this.setStart(n.parentNode, n.parentNode.childNodes.indexOf(n) + 1); }
    setEndBefore(n) { this.setEnd(n.parentNode, n.parentNode.childNodes.indexOf(n)); }
    setEndAfter(n) { this.setEnd(n.parentNode, n.parentNode.childNodes.indexOf(n) + 1); }
    selectNode(n) { this.setStartBefore(n); this.setEndAfter(n); }
    selectNodeContents(n) { this.setStart(n, 0); this.setEnd(n, n.nodeType === 3 ? n.length : n.childNodes.length); }
    collapse(start) { if (start) this.setEnd(this.startContainer, this.startOffset); else this.setStart(this.endContainer, this.endOffset); }
    _common() { let n = this.startContainer; while (n && !n.contains(this.endContainer)) n = n.parentNode; this.commonAncestorContainer = n || document; }
    _nodes() { return this.startContainer === this.endContainer && this.startContainer.nodeType !== 3 ? this.startContainer.childNodes.slice(this.startOffset, this.endOffset) : []; }
    deleteContents() { for (const n of this._nodes()) n.remove(); this.endOffset = this.startOffset; }
    extractContents() { const f = document.createDocumentFragment(); for (const n of this._nodes()) f.appendChild(n); this.endOffset = this.startOffset; return f; }
    cloneContents() { const f = document.createDocumentFragment(); for (const n of this._nodes()) f.appendChild(n.cloneNode(true)); return f; }
    insertNode(n) { const c = this.startContainer; if (c.nodeType === 3) c.parentNode.insertBefore(n, c.splitText(this.startOffset)); else c.insertBefore(n, c.childNodes[this.startOffset] || null); }
    surroundContents(n) { n.appendChild(this.extractContents()); this.insertNode(n); }
    cloneRange() { const r = new Range(); r.setStart(this.startContainer, this.startOffset); r.setEnd(this.endContainer, this.endOffset); return r; }
    createContextualFragment(html) { const t = document.createElement("template"); t.innerHTML = html; return t.content; }
    getBoundingClientRect() { const n = this.startContainer.nodeType === 1 ? this.startContainer : this.startContainer.parentElement; return n ? rectOf(n) : { x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 }; }
    getClientRects() { return [this.getBoundingClientRect()]; }
    toString() { return this._nodes().map((n) => n.textContent).join(""); }
    detach() {}
  }
  const document = new Document();
  wrappers.set(document[ID], document);

  // A document apart from the page: only a place to parse HTML in.
  function apart(html) {
    const root = document.createElement("html"), head = document.createElement("head"), body = document.createElement("body");
    root.append(head, body);
    if (html !== undefined) body.innerHTML = String(html);
    const base = {
      nodeType: 9, nodeName: "#document", documentElement: root, head, body, firstChild: root, childNodes: list([root[ID]]), children: elements([root[ID]]), implementation: null, defaultView: null, readyState: "complete", ownerDocument: null,
      location: null, title: "", cookie: "", getElementById: (i) => root.querySelector("#" + cssIdent(i)),
      querySelector: (q) => root.matches(q) ? root : root.querySelector(q), querySelectorAll: (q) => root.querySelectorAll(q), addEventListener() {}, removeEventListener() {},
      getElementsByTagName: (t) => root.getElementsByTagName(t), getElementsByClassName: (t) => root.getElementsByClassName(t),
    };
    for (const k of ["createElement", "createElementNS", "createTextNode", "createComment", "createDocumentFragment", "importNode", "adoptNode", "createEvent", "createRange", "createTreeWalker", "createNodeIterator", "createAttribute"]) base[k] = (...a) => document[k](...a);
    base.implementation = implementation;
    return base;
  }
  const implementation = {
    createHTMLDocument: (t) => { const d = apart(); d.title = t || ""; return d; },
    createDocument: () => apart(), createDocumentType: () => ({ nodeType: 10 }), hasFeature: () => true,
  };
  class DOMParser {
    parseFromString(text, type) {
      const d = apart(text);
      // A whole page: what it says about <head> goes there.
      for (const c of [...d.body.children]) if (/^(title|meta|link|style|base)$/.test(c.localName)) d.head.appendChild(c); else break;
      if (/xml/.test(type || "")) { const top = d.body.firstElementChild || d.head.firstElementChild; if (top) { d.documentElement = d.firstChild = top; d.querySelector = (q) => top.matches(q) ? top : top.querySelector(q); d.querySelectorAll = (q) => top.querySelectorAll(q); d.getElementsByTagName = (t) => top.getElementsByTagName(t); } }
      const t = d.head.querySelector("title");
      if (t) d.title = t.textContent;
      return d;
    }
  }
  class XMLSerializer { serializeToString(n) { return n.nodeType === 3 ? n.data : n.outerHTML || (n.documentElement ? n.documentElement.outerHTML : ""); } }

  // Changes to the tree, for those who watch it. All go through the natives.
  const watchers = new Set();
  let flushing = false;
  const tell = (id, record) => {
    const path = [];
    for (let i = id; i >= 0; i = nat.parent(i)) path.push(i);
    for (const w of watchers) for (const [t, o] of w._targets) {
      const at = path.indexOf(t);
      if (at < 0 || (at > 0 && !o.subtree) || !o[record.type]) continue;
      if (record.type === "attributes" && o.attributeFilter && !o.attributeFilter.includes(record.attributeName)) continue;
      w._records.push({ addedNodes: list([]), removedNodes: list([]), previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, target: wrap(id), ...record, oldValue: o[record.type === "attributes" ? "attributeOldValue" : "characterDataOldValue"] ? record.oldValue : null });
      if (!flushing) { flushing = true; Promise.resolve().then(flush); }
      break;
    }
  };
  const flush = () => {
    flushing = false;
    for (const w of [...watchers]) { const r = w.takeRecords(); if (r.length) try { w._cb.call(w, r, w); } catch (e) { reportError(e); } }
  };
  const watch = () => {
    const raw = { ...nat };
    nat.setAttr = (id, n, v) => {
      if (!watchers.size) return raw.setAttr(id, n, v);
      const oldValue = raw.getAttr(id, n);
      raw.setAttr(id, n, v);
      tell(id, { type: "attributes", attributeName: String(n).toLowerCase(), oldValue });
    };
    nat.removeAttr = (id, n) => {
      const oldValue = watchers.size ? raw.getAttr(id, n) : null;
      raw.removeAttr(id, n);
      if (oldValue !== null) tell(id, { type: "attributes", attributeName: String(n).toLowerCase(), oldValue });
    };
    nat.insert = (p, c, r) => {
      if (!watchers.size) return raw.insert(p, c, r);
      const was = raw.parent(c);
      if (was >= 0) tell(was, { type: "childList", removedNodes: list([c]) });
      raw.insert(p, c, r);
      const kids = raw.children(p), i = kids.indexOf(c);
      tell(p, { type: "childList", addedNodes: list([c]), previousSibling: wrap(kids[i - 1]), nextSibling: wrap(kids[i + 1]) });
    };
    nat.detach = (c) => {
      const was = watchers.size ? raw.parent(c) : -1;
      raw.detach(c);
      if (was >= 0) tell(was, { type: "childList", removedNodes: list([c]) });
    };
    for (const k of ["setInnerHTML", "setText"]) nat[k] = (id, v) => {
      if (!watchers.size) return raw[k](id, v);
      if (raw.nodeType(id) !== 1) { const oldValue = raw.text(id); raw[k](id, v); return tell(id, { type: "characterData", oldValue }); }
      const old = raw.children(id);
      raw[k](id, v);
      const now = raw.children(id);
      if (old.length || now.length) tell(id, { type: "childList", removedNodes: list(old), addedNodes: list(now) });
    };
    nat.insertHTML = (id, w, h) => {
      const p = w === 0 || w === 3 ? raw.parent(id) : id;
      const old = watchers.size && p >= 0 ? raw.children(p) : null;
      raw.insertHTML(id, w, h);
      if (old) tell(p, { type: "childList", addedNodes: list(raw.children(p).filter((c) => !old.includes(c))) });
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
      watchers.add(this);
    }
    disconnect() { watchers.delete(this); this._targets.clear(); this._records = []; }
    takeRecords() { const r = this._records; this._records = []; return r; }
  }

  // ----------------------------------------------------------------- window
  // URL and URLSearchParams.
  class URLSearchParams {
    constructor(init) {
      this._l = [];
      if (typeof init === "string") {
        for (const p of init.replace(/^\?/, "").split("&")) {
          if (!p) continue;
          const i = p.indexOf("=");
          const dec = (x) => { try { return decodeURIComponent(x.replace(/\+/g, " ")); } catch (e) { return x; } };
          this._l.push(i < 0 ? [dec(p), ""] : [dec(p.slice(0, i)), dec(p.slice(i + 1))]);
        }
      } else if (init && typeof init === "object") {
        for (const [k, v] of (Array.isArray(init) ? init : Object.entries(init))) this._l.push([String(k), String(v)]);
      }
    }
    get(k) { const e = this._l.find((x) => x[0] === k); return e ? e[1] : null; }
    getAll(k) { return this._l.filter((x) => x[0] === k).map((x) => x[1]); }
    has(k) { return this._l.some((x) => x[0] === k); }
    set(k, v) { const i = this._l.findIndex((x) => x[0] === k); this._l = this._l.filter((x, j) => x[0] !== k || j === i); if (i < 0) this._l.push([k, String(v)]); else this._l[this._l.findIndex((x) => x[0] === k)][1] = String(v); }
    append(k, v) { this._l.push([String(k), String(v)]); }
    delete(k) { this._l = this._l.filter((x) => x[0] !== k); }
    forEach(f) { for (const [k, v] of this._l) f(v, k, this); }
    entries() { return this._l[Symbol.iterator](); }
    keys() { return this._l.map((x) => x[0])[Symbol.iterator](); }
    values() { return this._l.map((x) => x[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this._l.map(([k, v]) => encodeURIComponent(k) + "=" + encodeURIComponent(v)).join("&"); }
    get size() { return this._l.length; }
  }
  const URL_RE = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(?:\/\/(?:([^:@\/]*)(?::([^@\/]*))?@)?([^:\/?#]*)(?::(\d+))?)?([^?#]*)(\?[^#]*)?(#.*)?$/;
  class URL {
    constructor(u, base) {
      u = String(u);
      let m = URL_RE.exec(u);
      if (!m) {
        if (base === undefined) throw new TypeError("Invalid URL: " + u);
        const b = new URL(base);
        let path;
        if (u.startsWith("//")) return new URL(b.protocol + u);
        if (u.startsWith("/")) path = u;
        else if (u.startsWith("?")) path = b.pathname + u;
        else if (u.startsWith("#")) path = b.pathname + b.search + u;
        else path = b.pathname.replace(/[^\/]*$/, "") + u;
        m = URL_RE.exec(b.protocol + "//" + b.host + path);
      }
      this.protocol = m[1].toLowerCase();
      this.username = m[2] || ""; this.password = m[3] || "";
      this.hostname = (m[4] || "").toLowerCase();
      this.port = m[5] || "";
      let path = m[6] || (this.hostname ? "/" : "");
      const segs = [];
      for (const s of path.split("/")) { if (s === "..") segs.pop(); else if (s !== ".") segs.push(s); }
      path = segs.join("/");
      if (this.hostname && !path.startsWith("/")) path = "/" + path;
      this.pathname = path;
      this.search = m[7] && m[7] !== "?" ? m[7] : "";
      this.hash = m[8] && m[8] !== "#" ? m[8] : "";
    }
    get host() { return this.hostname + (this.port ? ":" + this.port : ""); }
    get origin() { return this.hostname ? this.protocol + "//" + this.host : "null"; }
    get href() { return this.protocol + (this.hostname || this.protocol === "file:" ? "//" : "") + this.host + this.pathname + this.search + this.hash; }
    get searchParams() { const p = new URLSearchParams(this.search); const self = this; const sync = () => { const s = p.toString(); self.search = s ? "?" + s : ""; }; for (const k of ["set", "append", "delete"]) { const f = p[k].bind(p); p[k] = (...a) => { f(...a); sync(); }; } return p; }
    toString() { return this.href; }
    toJSON() { return this.href; }
    static canParse(u, b) { try { new URL(u, b); return true; } catch (e) { return false; } }
  }

  const resolve = (u) => { try { return new URL(String(u), nat.env("url")).href; } catch (e) { return String(u); } };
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
    if (new URL(url).origin !== location.origin) throw new DOMException("The address is of another site", "SecurityError");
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

  // Kept for the site while Cognet runs; never written to disk.
  class Storage {
    constructor(area) { Object.defineProperty(this, "_a", { value: area }); }
    get length() { return nat.store("keys", this._a).length; }
    key(i) { const k = nat.store("keys", this._a)[i]; return k === undefined ? null : k; }
    getItem(k) { return nat.store("get", this._a, String(k)); }
    setItem(k, v) { if (!nat.store("set", this._a, String(k), String(v))) throw new DOMException("The storage is full", "QuotaExceededError"); }
    removeItem(k) { nat.store("remove", this._a, String(k)); }
    clear() { nat.store("clear", this._a); }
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
  let timers = [];
  const addTimer = (fn, ms, args, repeat) => {
    if (typeof fn !== "function") { const code = String(fn); fn = () => (0, eval)(code); }
    const delay = Math.max(0, Number(ms) || 0);
    const id = timerSeq++;
    timers.push({ id, due: nat.env("now") + delay, fn, args, repeat: repeat ? Math.max(4, delay) : 0 });
    return id;
  };
  const clearTimer = (id) => { timers = timers.filter((t) => t.id !== id); };

  function reportError(e) {
    let msg, at = null;
    try { msg = String(e); at = /(?:\(|at )([^()\s]*):(\d+):(\d+)/.exec((e && e.stack) || ""); if (at && at[1] === "<anonymous>") at[1] = ""; } catch (x) { msg = "an error"; }
    out("error", msg + (at ? " (" + at[1] + ":" + at[2] + ":" + at[3] + ")" : ""));
    try {
      const ev = new Event("error", { cancelable: true });
      ev.message = "Uncaught " + msg; ev.error = e; ev.filename = at ? at[1] : ""; ev.lineno = at ? +at[2] : 0; ev.colno = at ? +at[3] : 0;
      dispatchEvent(G, ev);
    } catch (x) {}
  }

  const fmt = (args) => args.map((a) => {
    if (typeof a === "string") return a;
    if (a instanceof Node) return a.nodeType === 1 ? "<" + a.localName + ">" : a.nodeName;
    try { return JSON.stringify(a); } catch (e) { return String(a); }
  }).join(" ");
  const console = {};
  for (const k of ["log", "info", "debug", "trace", "dir", "table", "group", "groupCollapsed", "time", "timeEnd", "count"]) console[k] = (...a) => out("log", fmt(a));
  console.warn = (...a) => out("log", "warning: " + fmt(a));
  console.error = (...a) => out("log", "error: " + fmt(a));
  console.assert = (c, ...a) => { if (!c) out("log", "assertion failed: " + fmt(a)); };
  console.groupEnd = () => {};

  const notSupported = (what) => () => Promise.reject(new TypeError("Cognet doesn't run " + what + " from page scripts yet"));

  // ------------------------------------------------------------- network
  class Headers {
    constructor(init) {
      Object.defineProperty(this, "_m", { value: new Map() });
      if (init instanceof Headers) init.forEach((v, k) => this.append(k, v));
      else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
      else if (init && typeof init === "object") for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(k, v) { k = String(k).toLowerCase(); const o = this._m.get(k); this._m.set(k, o === undefined ? String(v) : o + ", " + v); }
    set(k, v) { this._m.set(String(k).toLowerCase(), String(v)); }
    get(k) { const v = this._m.get(String(k).toLowerCase()); return v === undefined ? null : v; }
    has(k) { return this._m.has(String(k).toLowerCase()); }
    delete(k) { this._m.delete(String(k).toLowerCase()); }
    forEach(f, t) { for (const [k, v] of this._m) f.call(t, v, k, this); }
    entries() { return this._m.entries(); }
    keys() { return this._m.keys(); }
    values() { return this._m.values(); }
    [Symbol.iterator]() { return this._m.entries(); }
  }
  class FormData {
    constructor(form) {
      this._l = [];
      if (form && form.querySelectorAll) {
        for (const e of form.querySelectorAll("input, select, textarea")) {
          if (!e.name || e.disabled) continue;
          if (/^(checkbox|radio)$/i.test(e.type) && !e.checked) continue;
          if (/^(submit|button|reset|file|image)$/i.test(e.type)) continue;
          this._l.push([e.name, e.value]);
        }
      }
    }
    append(k, v) { this._l.push([String(k), String(v)]); }
    set(k, v) { this.delete(k); this.append(k, v); }
    get(k) { const e = this._l.find((x) => x[0] === k); return e ? e[1] : null; }
    getAll(k) { return this._l.filter((x) => x[0] === k).map((x) => x[1]); }
    has(k) { return this._l.some((x) => x[0] === k); }
    delete(k) { this._l = this._l.filter((x) => x[0] !== k); }
    forEach(f) { for (const [k, v] of this._l) f(v, k, this); }
    entries() { return this._l[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  }
  class Response {
    constructor(body, init) {
      init = init || {};
      this._body = body === undefined || body === null ? "" : String(body);
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText || "";
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = init.headers instanceof Headers ? init.headers : new Headers(init.headers);
      this.url = init.url || "";
      this.redirected = false;
      this.type = "basic";
      this.bodyUsed = false;
    }
    text() { this.bodyUsed = true; return Promise.resolve(this._body); }
    json() { this.bodyUsed = true; return Promise.resolve().then(() => JSON.parse(this._body)); }
    arrayBuffer() { const a = new Uint8Array(this._body.length); for (let i = 0; i < a.length; i++) a[i] = this._body.charCodeAt(i) & 255; return Promise.resolve(a.buffer); }
    blob() { return Promise.reject(new TypeError("Cognet doesn't support Blob yet")); }
    clone() { return new Response(this._body, { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url }); }
    static json(d, init) { const h = new Headers((init && init.headers) || {}); h.set("content-type", "application/json"); return new Response(JSON.stringify(d), Object.assign({}, init, { headers: h })); }
  }
  class Request { constructor(u, init) { init = init || {}; this.url = resolve(u && u.url ? u.url : u); this.method = (init.method || "GET").toUpperCase(); this.headers = new Headers(init.headers); this.body = init.body; this.credentials = init.credentials || "same-origin"; this.signal = init.signal || null; } }
  class AbortSignal extends EventTarget {
    constructor() { super(); this.aborted = false; this.reason = undefined; this.onabort = null; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static timeout(ms) { const c = new AbortController(); setTimeout(() => c.abort(new Error("TimeoutError")), ms); return c.signal; }
  }
  // Listeners on an AbortSignal are kept on the object (it isn't a node).
  AbortSignal.prototype.addEventListener = function (t, f) { (this._l || (this._l = [])).push(f); };
  AbortSignal.prototype.removeEventListener = function (t, f) { this._l = (this._l || []).filter((x) => x !== f); };
  class AbortController {
    constructor() { this.signal = new AbortSignal(); }
    abort(reason) {
      const s = this.signal;
      if (s.aborted) return;
      s.aborted = true;
      s.reason = reason === undefined ? new Error("AbortError: the request was aborted") : reason;
      for (const f of s._l || []) { try { f.call(s, new Event("abort")); } catch (e) { reportError(e); } }
      if (typeof s.onabort === "function") s.onabort(new Event("abort"));
    }
  }
  let fetchSeq = 1;
  const pendingFetches = new Map();
  function encodeBody(b, headers) {
    if (b === undefined || b === null) return null;
    if (typeof b === "string") return b;
    if (b instanceof URLSearchParams) { if (!headers.has("content-type")) headers.set("content-type", "application/x-www-form-urlencoded;charset=UTF-8"); return b.toString(); }
    if (b instanceof FormData) { if (!headers.has("content-type")) headers.set("content-type", "application/x-www-form-urlencoded;charset=UTF-8"); return new URLSearchParams(b._l).toString(); }
    return String(b);
  }
  function startFetch(input, init) {
    init = init || {};
    const req = input instanceof Request ? input : new Request(input, init);
    const headers = new Headers(init.headers || req.headers);
    const method = String(init.method || req.method || "GET").toUpperCase();
    const body = encodeBody(init.body !== undefined ? init.body : req.body, headers);
    if (body !== null && typeof (init.body) === "string" && !headers.has("content-type")) headers.set("content-type", "text/plain;charset=UTF-8");
    const signal = init.signal || req.signal;
    return new Promise((res, rej) => {
      if (signal && signal.aborted) { rej(signal.reason); return; }
      const id = fetchSeq++;
      pendingFetches.set(id, { res, rej });
      if (signal) signal.addEventListener("abort", () => { if (pendingFetches.delete(id)) rej(signal.reason); });
      const flat = [];
      headers.forEach((v, k) => { flat.push(k, v); });
      nat.fetch(id, req.url, method, flat, body, (init.credentials || req.credentials) === "include");
    });
  }
  class XMLHttpRequest extends EventTarget {
    constructor() {
      super();
      this.readyState = 0; this.status = 0; this.statusText = ""; this.responseText = ""; this.response = "";
      this.responseType = ""; this.responseURL = ""; this.timeout = 0; this.withCredentials = false;
      this._h = new Headers(); this._rh = new Headers(); this._l = {};
      for (const t of ["load", "error", "abort", "loadend", "readystatechange", "timeout", "progress", "loadstart"]) this["on" + t] = null;
      this.upload = { addEventListener() {}, onprogress: null };
    }
    addEventListener(t, f) { (this._l[t] || (this._l[t] = [])).push(f); }
    removeEventListener(t, f) { this._l[t] = (this._l[t] || []).filter((x) => x !== f); }
    _fire(t) {
      const ev = new Event(t); ev.target = this; ev.currentTarget = this;
      for (const f of this._l[t] || []) { try { f.call(this, ev); } catch (e) { reportError(e); } }
      const h = this["on" + t];
      if (typeof h === "function") { try { h.call(this, ev); } catch (e) { reportError(e); } }
    }
    open(m, u) { this._m = String(m).toUpperCase(); this._u = String(u); this.readyState = 1; this._fire("readystatechange"); }
    setRequestHeader(k, v) { this._h.append(k, v); }
    getAllResponseHeaders() { let s = ""; this._rh.forEach((v, k) => { s += k + ": " + v + "\r\n"; }); return s; }
    getResponseHeader(k) { return this._rh.get(k); }
    overrideMimeType() {}
    send(body) {
      this._fire("loadstart");
      startFetch(this._u, { method: this._m, headers: this._h, body, credentials: this.withCredentials ? "include" : "same-origin" }).then((r) => {
        this.status = r.status; this.statusText = r.statusText; this.responseURL = r.url; this._rh = r.headers;
        this.responseText = r._body;
        if (this.responseType === "json") { try { this.response = JSON.parse(r._body); } catch (e) { this.response = null; } }
        else this.response = r._body;
        this.readyState = 4; this._fire("readystatechange"); this._fire("load"); this._fire("loadend");
      }, (e) => {
        this.readyState = 4; this.status = 0;
        out("log", "error: XMLHttpRequest failed: " + (e && e.message));
        this._fire("readystatechange"); this._fire("error"); this._fire("loadend");
      });
    }
    abort() { this._fire("abort"); }
  }
  XMLHttpRequest.UNSENT = 0; XMLHttpRequest.OPENED = 1; XMLHttpRequest.DONE = 4;
  hiddenFetchDone = (id, status, statusText, url, ctype, body, hdrs, err) => {
    const p = pendingFetches.get(id);
    if (!p) return;
    pendingFetches.delete(id);
    if (err !== null && err !== undefined) { p.rej(new TypeError("Failed to fetch: " + err)); return; }
    const h = new Headers();
    for (let i = 0; i + 1 < (hdrs ? hdrs.length : 0); i += 2) h.append(hdrs[i], hdrs[i + 1]);
    if (ctype && !h.has("content-type")) h.set("content-type", ctype);
    p.res(new Response(body, { status, statusText, headers: h, url }));
  };
  class Observer { constructor(cb) { this._cb = cb; } observe() {} unobserve() {} disconnect() {} takeRecords() { return []; } }
  class IntersectionObserver extends Observer {
    // Cognet has no viewport tracking yet: every observed element is
    // reported as visible once, so lazy-loaded content appears.
    observe(el) { addTimer(() => this._cb([{ target: el, isIntersecting: true, intersectionRatio: 1, boundingClientRect: rectOf(el), intersectionRect: rectOf(el), rootBounds: null, time: nat.env("now") }], this), 0); }
  }

  // Tells the size of what it watches once.
  class SizeObserver extends Observer {
    observe(el) { addTimer(() => { const r = rectOf(el); this._cb([{ target: el, contentRect: r, borderBoxSize: [{ inlineSize: r.width, blockSize: r.height }], contentBoxSize: [{ inlineSize: r.width, blockSize: r.height }] }], this); }, 0); }
  }

  class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(t) { const s = unescape(encodeURIComponent(t === undefined ? "" : String(t))), a = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i); return a; }
  }
  class TextDecoder {
    constructor(e) { this.encoding = String(e || "utf-8").toLowerCase(); }
    decode(b) { if (!b) return ""; const a = b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength); let s = ""; for (let i = 0; i < a.length; i++) s += String.fromCharCode(a[i]); try { return decodeURIComponent(escape(s)); } catch (e) { return s; } }
  }
  class Blob {
    constructor(parts, o) {
      this._t = (parts || []).map((p) => p instanceof Blob ? p._t : typeof p === "string" ? unescape(encodeURIComponent(p)) : ArrayBuffer.isView(p) || p instanceof ArrayBuffer ? Array.from(new Uint8Array(p.buffer || p), (c) => String.fromCharCode(c)).join("") : unescape(encodeURIComponent(String(p)))).join("");
      this.type = (o && o.type) || "";
    }
    get size() { return this._t.length; }
    text() { return Promise.resolve(new TextDecoder().decode(this._bytes())); }
    arrayBuffer() { return Promise.resolve(this._bytes().buffer); }
    slice(a, b, type) { const r = new Blob([], { type }); r._t = this._t.slice(a, b); return r; }
    _bytes() { return Uint8Array.from(this._t, (c) => c.charCodeAt(0)); }
  }
  class File extends Blob { constructor(p, name, o) { super(p, o); this.name = name; this.lastModified = (o && o.lastModified) || 0; } }
  URL.createObjectURL = (b) => "data:" + (b.type || "application/octet-stream") + ";base64," + btoa(b._t || "");
  URL.revokeObjectURL = () => {};

  // Dates and numbers the way American English writes them: the engine knows
  // no other language.
  const group = (n, o) => {
    o = o || {};
    const percent = o.style === "percent";
    if (percent) n *= 100;
    const max = o.maximumFractionDigits ?? (o.style === "currency" ? 2 : percent ? 0 : Math.max(3, o.minimumFractionDigits || 0));
    const min = o.minimumFractionDigits ?? (o.style === "currency" ? Math.min(2, max) : 0);
    if (!isFinite(n)) return isNaN(n) ? "NaN" : n < 0 ? "-∞" : "∞";
    let [a, b] = Math.abs(n).toFixed(max).split(".");
    b = (b || "").replace(/0+$/, "").padEnd(min, "0");
    if (o.useGrouping !== false) a = a.replace(/\B(?=(\d{3})+$)/g, ",");
    a = a.padStart(o.minimumIntegerDigits || 1, "0");
    const sign = { USD: "$", EUR: "€", GBP: "£", INR: "₹", JPY: "¥" }[o.currency] || (o.currency ? o.currency + " " : "");
    return (n < 0 && +(a.replace(/,/g, "") + "." + b) !== 0 ? "-" : "") + (o.style === "currency" ? sign : "") + a + (b ? "." + b : "") + (percent ? "%" : "");
  };
  const MONTHS = "January February March April May June July August September October November December".split(" ");
  const DAYS = "Sunday Monday Tuesday Wednesday Thursday Friday Saturday".split(" ");
  const writeDate = (d, o, date, time) => {
    d = new Date(d === undefined ? Date.now() : d);
    if (isNaN(d)) return "Invalid Date";
    o = { ...o };
    if (o.dateStyle) { date = true; Object.assign(o, { full: { weekday: "long", month: "long", day: "numeric", year: "numeric" }, long: { month: "long", day: "numeric", year: "numeric" }, medium: { month: "short", day: "numeric", year: "numeric" }, short: { month: "numeric", day: "numeric", year: "2-digit" } }[o.dateStyle]); }
    if (o.timeStyle) Object.assign(o, { hour: "numeric", minute: "2-digit" }, o.timeStyle === "short" ? {} : { second: "2-digit" });
    const some = ["weekday", "year", "month", "day", "hour", "minute", "second"].some((k) => o[k]);
    if (!some && date) Object.assign(o, { year: "numeric", month: "numeric", day: "numeric" });
    if (!some && time) Object.assign(o, { hour: "numeric", minute: "2-digit", second: "2-digit" });
    const utc = o.timeZone === "UTC";
    const g = (k) => (utc ? d["getUTC" + k]() : d["get" + k]());
    const two = (n, how) => (how === "2-digit" ? String(n).padStart(2, "0").slice(-2) : String(n));
    const words = o.month === "long" || o.month === "short" || o.month === "narrow";
    const month = o.month && (words ? (o.month === "long" ? MONTHS[g("Month")] : MONTHS[g("Month")].slice(0, 3)) : two(g("Month") + 1, o.month));
    const day = o.day && two(g("Date"), o.day), year = o.year && two(g("FullYear"), o.year);
    const week = o.weekday && (o.weekday === "long" ? DAYS[g("Day")] : DAYS[g("Day")].slice(0, 3));
    let out = words ? [[month, day].filter(Boolean).join(" "), year].filter(Boolean).join(day ? ", " : " ") : [month, day, year].filter(Boolean).join("/");
    out = [week, out].filter(Boolean).join(", ");
    if (o.hour || o.minute || o.second) {
      const h24 = o.hour12 === false || o.hourCycle === "h23", h = g("Hours");
      const t = [o.hour && two(h24 ? h : h % 12 || 12, o.hour), o.minute && String(g("Minutes")).padStart(2, "0"), o.second && String(g("Seconds")).padStart(2, "0")].filter(Boolean).join(":");
      out = [out, t + (o.hour && !h24 ? (h < 12 ? " AM" : " PM") : "")].filter(Boolean).join(", ");
    }
    return out;
  };
  // Two ends that send each other messages.
  class MessagePort extends EventTarget {
    constructor() { super(); this.onmessage = null; }
    postMessage(data) { const to = this._other; addTimer(() => dispatchEvent(to, new MessageEvent("message", { data })), 0, [], false); }
    start() {} close() {}
  }
  class MessageChannel { constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); this.port1._other = this.port2; this.port2._other = this.port1; } }
  const formatter = (format, name) => class {
    constructor(l, o) { this._o = o || {}; this.format = (v) => format(v, this._o); }
    formatToParts(v) { return [{ type: "literal", value: this.format(v) }]; }
    resolvedOptions() { return { locale: "en-US", timeZone: "UTC", numberingSystem: "latn", calendar: "gregory", ...this._o }; }
    static supportedLocalesOf(l) { return [].concat(l || []); }
  };
  // Alphabetical order: signs, digits, letters; accents and then capitals
  // only count between words that are otherwise the same.
  const compareText = (a, b, o) => {
    a = String(a); b = String(b);
    if (a === b) return 0;
    const sign = (x, y) => (x < y ? -1 : x > y ? 1 : 0);
    const parts = (s) => (/^[\x20-\x7e]*$/.test(s) ? s : s.normalize("NFD"));
    const bare = (s) => s.replace(/[\u0300-\u036f]/g, "").toLowerCase();
    const p = parts(a), q = parts(b), x = bare(p), y = bare(q);
    const kind = (c) => (c >= "0" && c <= "9" ? 1 : c.toLowerCase() !== c.toUpperCase() || c > "\u024f" ? 2 : 0);
    for (let i = 0, j = 0; i < x.length || j < y.length; i++, j++) {
      if (i >= x.length) return -1;
      if (j >= y.length) return 1;
      const c = x[i], d = y[j], k = kind(c), l = kind(d);
      if (k !== l) return sign(k, l);
      if (k === 1 && o && o.numeric) {
        const m = /^\d+/.exec(x.slice(i))[0], n = /^\d+/.exec(y.slice(j))[0];
        if (+m !== +n) return sign(+m, +n);
        i += m.length - 1; j += n.length - 1;
      } else if (c !== d) return sign(c, d);
    }
    const how = (o && o.sensitivity) || "variant";
    if (how === "base") return 0;
    const r = sign(p.toLowerCase(), q.toLowerCase());
    return r || how === "accent" ? r : sign(q, p);
  };
  Object.defineProperty(String.prototype, "localeCompare", { value: { localeCompare(that, l, o) { return compareText(this, that, o); } }.localeCompare, writable: true, configurable: true });
  if (G.Intl === undefined) {
    const Collator = class { constructor(l, o) { this._o = o || {}; this.compare = (a, b) => compareText(a, b, this._o); } resolvedOptions() { return { locale: "en-US" }; } };
    const UNITS = [["year", 31536e6], ["month", 2592e6], ["day", 864e5], ["hour", 36e5], ["minute", 6e4], ["second", 1e3]];
    Object.defineProperty(G, "Intl", { configurable: true, writable: true, value: {
      NumberFormat: formatter((v, o) => group(Number(v), o)), DateTimeFormat: formatter((v, o) => writeDate(v, o, true, false)), Collator,
      PluralRules: class { constructor(l, o) { this._o = o || {}; } select(n) { if (this._o.type !== "ordinal") return n === 1 ? "one" : "other"; const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? "one" : a === 2 && b !== 12 ? "two" : a === 3 && b !== 13 ? "few" : "other"; } resolvedOptions() { return { locale: "en-US" }; } },
      RelativeTimeFormat: class { format(n, u) { u = String(u).replace(/s$/, ""); const a = Math.abs(n), t = group(a) + " " + u + (a === 1 ? "" : "s"); return n < 0 || Object.is(n, -0) ? t + " ago" : "in " + t; } },
      ListFormat: class { constructor(l, o) { this._o = o || {}; } format(l) { l = [...l]; const w = this._o.type === "disjunction" ? "or" : "and"; return l.length < 3 ? l.join(" " + w + " ") : l.slice(0, -1).join(", ") + ", " + w + " " + l[l.length - 1]; } },
      getCanonicalLocales: (l) => [].concat(l || []),
    } });
    const set = (C, k, f) => Object.defineProperty(C.prototype, k, { value: f, writable: true, configurable: true });
    set(Number, "toLocaleString", function (l, o) { return group(Number(this), o); });
    set(Date, "toLocaleString", function (l, o) { return writeDate(this, o, true, true); });
    set(Date, "toLocaleDateString", function (l, o) { return writeDate(this, o, true, false); });
    set(Date, "toLocaleTimeString", function (l, o) { return writeDate(this, o, false, true); });
  }

  const b64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  function btoa(s) {
    s = String(s); let o = "";
    for (let i = 0; i < s.length; i += 3) {
      const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2);
      if (a > 255 || b > 255 || c > 255) throw new Error("InvalidCharacterError");
      const n = (a << 16) | ((b || 0) << 8) | (c || 0);
      o += b64[n >> 18] + b64[(n >> 12) & 63] + (isNaN(b) ? "=" : b64[(n >> 6) & 63]) + (isNaN(c) ? "=" : b64[n & 63]);
    }
    return o;
  }
  function atob(s) {
    s = String(s).replace(/[\s=]/g, ""); let o = "";
    for (let i = 0; i < s.length; i += 4) {
      const n = (b64.indexOf(s[i]) << 18) | (b64.indexOf(s[i + 1]) << 12) | ((b64.indexOf(s[i + 2]) & 63) << 6) | (b64.indexOf(s[i + 3]) & 63);
      o += String.fromCharCode(n >> 16);
      if (s[i + 2] !== undefined) o += String.fromCharCode((n >> 8) & 255);
      if (s[i + 3] !== undefined) o += String.fromCharCode(n & 255);
    }
    return o;
  }

  function matchMedia(q) {
    const w = nat.env("width");
    const test = (part) => {
      part = part.trim().toLowerCase();
      if (part === "" || part === "all" || part === "screen") return true;
      if (part === "print") return false;
      let m;
      if ((m = /^\(\s*min-width\s*:\s*([\d.]+)(px|em|rem)?\s*\)$/.exec(part))) return w >= m[1] * (m[2] && m[2] !== "px" ? 16 : 1);
      if ((m = /^\(\s*max-width\s*:\s*([\d.]+)(px|em|rem)?\s*\)$/.exec(part))) return w <= m[1] * (m[2] && m[2] !== "px" ? 16 : 1);
      if (/prefers-color-scheme\s*:\s*dark/.test(part)) return false;
      if (/prefers-color-scheme\s*:\s*light/.test(part)) return true;
      if (/prefers-reduced-motion\s*:\s*reduce/.test(part)) return true;
      if (/hover\s*:\s*hover|pointer\s*:\s*fine/.test(part)) return true;
      return false;
    };
    const matches = String(q).split(",").some((alt) => alt.split(/\band\b/).every(test));
    return { matches, media: String(q), onchange: null, addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {}, dispatchEvent() { return true; } };
  }

  function copyOf(v, seen) {
    seen = seen instanceof Map ? seen : new Map();
    if (typeof v === "function" || typeof v === "symbol") throw new DOMException("It can't be cloned", "DataCloneError");
    if (v === null || typeof v !== "object") return v;
    if (seen.has(v)) return seen.get(v);
    if (v instanceof Date) return new Date(+v);
    if (v instanceof RegExp) return new RegExp(v.source, v.flags);
    if (ArrayBuffer.isView(v)) return new v.constructor(v);
    if (v instanceof ArrayBuffer) return v.slice(0);
    const o = Array.isArray(v) ? [] : v instanceof Map ? new Map() : v instanceof Set ? new Set() : {};
    seen.set(v, o);
    if (v instanceof Map) for (const [k, x] of v) o.set(copyOf(k, seen), copyOf(x, seen));
    else if (v instanceof Set) for (const x of v) o.add(copyOf(x, seen));
    else for (const k of Object.keys(v)) o[k] = copyOf(v[k], seen);
    return o;
  }

  const selection = { rangeCount: 0, toString() { return ""; }, removeAllRanges() {}, addRange() {}, getRangeAt() { return new Range(); }, collapse() {}, empty() {}, selectAllChildren() {}, setBaseAndExtent() {}, extend() {}, isCollapsed: true, type: "None", anchorNode: null, focusNode: null, anchorOffset: 0, focusOffset: 0 };

  const api = {
    window: G, self: G, globalThis: G, top: G, parent: G, frames: G, opener: null, closed: false,
    document, location, history, navigator: {
      userAgent: "Mozilla/5.0 (compatible; Cognet/2.0)", appName: "Netscape", appVersion: "5.0", vendor: "",
      platform: "", language: "en", languages: ["en"], onLine: true, cookieEnabled: true, hardwareConcurrency: 4,
      maxTouchPoints: 0, doNotTrack: "1", webdriver: false, javaEnabled: () => false, sendBeacon: () => false,
      clipboard: { writeText: notSupported("clipboard access"), readText: notSupported("clipboard access") },
      serviceWorker: undefined, userAgentData: undefined,
    },
    screen: { width: 1920, height: 1080, availWidth: 1920, availHeight: 1040, colorDepth: 24, pixelDepth: 24 },
    localStorage: storage("local"), sessionStorage: storage("session"),
    Window: class Window extends EventTarget { static [Symbol.hasInstance](w) { return w === G; } },
    Node, Element, HTMLElement, HTMLInputElement, HTMLTextAreaElement, HTMLButtonElement, HTMLSelectElement, HTMLOptionElement, HTMLAnchorElement, HTMLImageElement,
    HTMLFormElement, HTMLTemplateElement, HTMLScriptElement, HTMLTableElement, HTMLTableRowElement, HTMLLabelElement, HTMLCanvasElement, ...plainClasses,
    SVGElement, Attr, Text, Comment, CharacterData, Document, HTMLDocument: Document, XMLDocument: Document, DocumentFragment, ShadowRoot: class ShadowRoot extends DocumentFragment {}, EventTarget, NodeList, HTMLCollection, NamedNodeMap,
    Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, FocusEvent, SubmitEvent, HashChangeEvent, PopStateEvent, MessageEvent, StorageEvent,
    WheelEvent: MouseEvent, DragEvent: MouseEvent, CompositionEvent: UIEvent, ErrorEvent: Event, AnimationEvent: Event, TransitionEvent: Event,
    CSSStyleSheet, StyleSheet: CSSStyleSheet, CSSRule, CSSStyleRule: CSSRule, CSSStyleDeclaration: class CSSStyleDeclaration {}, DOMException, DOMParser, XMLSerializer, Range, TreeWalker, NodeIterator, NodeFilter,
    CSS: { escape: cssIdent, supports: (p, v) => v === undefined ? nat.supports("", String(p)) : nat.supports(String(p), String(v)) },
    DOMTokenList, Storage, URL, URLSearchParams, XMLHttpRequest, Headers, Response, Request, FormData,
    AbortController, AbortSignal, TextEncoder, TextDecoder, Blob, File,
    fetch: (input, init) => startFetch(input, init), WebSocket: function () { throw new TypeError("Cognet doesn't run WebSocket from page scripts yet"); },
    MutationObserver, WebKitMutationObserver: MutationObserver, ResizeObserver: SizeObserver,  PerformanceObserver: Observer, IntersectionObserver,
    setTimeout: (f, ms, ...a) => addTimer(f, ms, a, false),
    setInterval: (f, ms, ...a) => addTimer(f, ms, a, true),
    clearTimeout: clearTimer, clearInterval: clearTimer,
    requestAnimationFrame: (f) => addTimer(() => f(nat.env("now")), 16, [], false),
    cancelAnimationFrame: clearTimer,
    requestIdleCallback: (f) => addTimer(() => f({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false),
    cancelIdleCallback: clearTimer,
    queueMicrotask: (f) => { Promise.resolve().then(f); },
    console, alert: (m) => out("alert", m === undefined ? "" : String(m)), confirm: () => false, prompt: () => null,
    print() {}, open: () => null, close() {}, stop() {}, focus() {}, blur() {},
    postMessage: (data) => { addTimer(() => dispatchEvent(G, new MessageEvent("message", { data: copyOf(data), origin: location.origin, source: G })), 0, [], false); },
    MessageChannel, MessagePort,
    getComputedStyle,
    matchMedia, getSelection: () => selection,
    scrollTo: (x, y) => out("scroll", typeof x === "object" ? (x.top || 0) : Number(y) || 0),
    scroll: (x, y) => out("scroll", typeof x === "object" ? (x.top || 0) : Number(y) || 0),
    scrollBy: (x, y) => out("scroll", nat.env("scrollY") + (typeof x === "object" ? (x.top || 0) : Number(y) || 0)),
    performance: { now: () => nat.env("now"), timeOrigin: Date.now(), timing: { navigationStart: Date.now() }, navigation: { type: 0 }, mark() { return {}; }, measure() { return {}; }, clearMarks() {}, clearMeasures() {}, getEntries: () => [], toJSON() { return {}; }, getEntriesByName: () => [], getEntriesByType: () => [] },
    btoa, atob, Image: function (w, h) { const i = document.createElement("img"); if (w) i.width = w; if (h) i.height = h; return i; },
    customElements,
    crypto: { getRandomValues(a) { for (let i = 0; i < a.length; i++) a[i] = Math.floor(Math.random() * 256); return a; },
      randomUUID() { return "10000000-1000-4000-8000-100000000000".replace(/[018]/g, (c) => (c ^ (Math.random() * 16) >> (c / 4)).toString(16)); } },
    structuredClone: copyOf,
    reportError,
  };
  Object.defineProperty(G, "innerWidth", { get: () => nat.env("width"), configurable: true });
  Object.defineProperty(G, "innerHeight", { get: () => nat.env("height"), configurable: true });
  Object.defineProperty(G, "outerWidth", { get: () => nat.env("width"), configurable: true });
  Object.defineProperty(G, "outerHeight", { get: () => nat.env("height"), configurable: true });
  for (const k of ["scrollY", "pageYOffset"]) Object.defineProperty(G, k, { get: () => nat.env("scrollY"), configurable: true });
  for (const k of ["scrollX", "pageXOffset"]) Object.defineProperty(G, k, { get: () => 0, configurable: true });
  Object.defineProperty(G, "devicePixelRatio", { get: () => 1, configurable: true });
  Object.defineProperty(G, "isSecureContext", { get: () => /^https:|^cognet:/.test(nat.env("url")), configurable: true });
  Object.defineProperty(G, "origin", { get: () => location.origin, configurable: true });
  Object.defineProperty(G, "name", { value: "", writable: true, configurable: true });
  for (const [k, v] of Object.entries(api)) {
    Object.defineProperty(G, k, { value: v, writable: true, configurable: true, enumerable: false });
  }
  // Often called without `window.`, so `this` can't be relied on.
  G.addEventListener = (...a) => EventTarget.prototype.addEventListener.apply(G, a);
  G.removeEventListener = (...a) => EventTarget.prototype.removeEventListener.apply(G, a);
  G.dispatchEvent = (ev) => dispatchEvent(G, ev);

  // ------------------------------------------------------ shell entry points
  const hidden = (name, f) => Object.defineProperty(G, name, { value: f, writable: false, enumerable: false, configurable: false });
  // An element with an id is reachable by that name: `<p id=total>` as
  // `total`, unless a script or the browser uses the name.
  Object.setPrototypeOf(G, new Proxy(Object.getPrototypeOf(G), {
    has(t, k) { return Reflect.has(t, k) || (typeof k === "string" && !k.startsWith("__") && nat.byId(k) >= 0); },
    get(t, k, r) {
      if (Reflect.has(t, k) || typeof k !== "string" || k.startsWith("__")) return Reflect.get(t, k, r);
      const id = nat.byId(k);
      return id >= 0 ? wrap(id) : undefined;
    },
  }));

  // An import map as lines of scope, name and address.
  hidden("__cognet_importMap", (text) => {
    const map = JSON.parse(text), out = [];
    const add = (scope, names) => {
      for (const [k, v] of Object.entries(names || {})) if (typeof v === "string") out.push([scope, k, v].join("\t"));
    };
    add("", map.imports);
    for (const [scope, names] of Object.entries(map.scopes || {})) add(scope, names);
    return out.join("\n");
  });
  hidden("__cognet_scriptDone", () => {
    if (!written) return;
    const w = written;
    written = null;
    startScripts(w.nodes, w.ran);
  });
  hidden("__cognet_loaded", () => {
    document.readyState = "interactive";
    dispatchEvent(document, new Event("readystatechange"));
    dispatchEvent(document, new Event("DOMContentLoaded", { bubbles: true }));
    document.readyState = "complete";
    dispatchEvent(document, new Event("readystatechange"));
    dispatchEvent(G, new Event("load"));
    dispatchEvent(G, new Event("pageshow"));
  });
  hidden("__cognet_dispatch", (id, type, key, x, y, mods) => {
    version++;
    const target = wrap(id);
    if (!target) return false;
    if (type === "focus") focused = target; else if (type === "blur" && focused === target) focused = null;
    const init = { bubbles: !/^(focus|blur|mouseenter|mouseleave|load|error|scroll|toggle)$/.test(type), cancelable: true,
      key, clientX: x, clientY: y, shiftKey: !!(mods & 1), ctrlKey: !!(mods & 2), altKey: !!(mods & 4), metaKey: !!(mods & 8) };
    let ev;
    if (/^(click|dblclick|mousedown|mouseup|mousemove|mouseover|mouseout|mouseenter|mouseleave|contextmenu)$/.test(type)) ev = new MouseEvent(type, init);
    else if (/^pointer/.test(type)) ev = new PointerEvent(type, init);
    else if (/^key/.test(type)) ev = new KeyboardEvent(type, init);
    else if (type === "input" || type === "beforeinput") ev = new InputEvent(type, init);
    else if (/^(focus|blur|focusin|focusout)$/.test(type)) ev = new FocusEvent(type, init);
    else if (type === "submit") ev = new SubmitEvent(type, init);
    else ev = new Event(type, init);
    ev.isTrusted = true;
    dispatchEvent(target, ev);
    return ev.defaultPrevented;
  });
  hidden("__cognet_runTimers", (now) => {
    let ran = 0;
    for (;;) {
      timers.sort((a, b) => a.due - b.due || a.id - b.id);
      const t = timers[0];
      if (!t || t.due > now || ran >= 200) break;
      if (t.repeat) t.due = Math.max(t.due + t.repeat, now); else timers.shift();
      ran++;
      try { t.fn.apply(G, t.args || []); } catch (e) { reportError(e); }
    }
  });
  hidden("__cognet_nextTimer", () => {
    let m = -1;
    for (const t of timers) if (m < 0 || t.due < m) m = t.due;
    return m;
  });
  // `onclick` and the like: there on every element, so that pages can ask
  // whether an event exists.
  const HANDLERS = "abort animationcancel animationend animationiteration animationstart auxclick beforeinput blur cancel canplay change click close contextmenu copy cuechange cut dblclick drag dragend dragenter dragleave dragover dragstart drop ended error focus formdata input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress reset resize scroll scrollend seeked select selectionchange submit toggle transitioncancel transitionend transitionstart volumechange waiting wheel".split(" ");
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
      if (f) listenerCount++;
    },
    enumerable: true, configurable: true,
  });
  for (const type of HANDLERS) for (const on of [HTMLElement.prototype, SVGElement.prototype, Document.prototype, G]) Object.defineProperty(on, "on" + type, handler(type));
  for (const type of ["readystatechange", "visibilitychange"]) Object.defineProperty(Document.prototype, "on" + type, handler(type));
  for (const type of ["hashchange", "popstate", "message", "messageerror", "beforeunload", "unload", "pagehide", "pageshow", "online", "offline", "storage", "beforeprint", "afterprint", "rejectionhandled", "unhandledrejection", "languagechange"]) Object.defineProperty(G, "on" + type, handler(type));
  Object.defineProperty(G, Symbol.toStringTag, { value: "Window", configurable: true });
  // `scroll` and `resize` on the window (`scroll` comes up from the document).
  const windowTargets = (type) => type === "scroll" ? [document, G] : [G];
  hidden("__cognet_windowListens", (type) => windowTargets(type).some((t) => {
    const entry = listeners.get(keyOf(t));
    return !!(entry && entry[type] && entry[type].length) || typeof t["on" + type] === "function";
  }));
  // The address changed without a new page: a link to `#…`, Back, Forward.
  hidden("__cognet_moved", (oldURL) => {
    state = undefined;
    current();
    movedWithin(oldURL, nat.env("url"));
  });
  hidden("__cognet_windowEvent", (type) => {
    dispatchEvent(windowTargets(type)[0], new Event(type, { bubbles: type === "scroll" }));
  });
  hidden("__cognet_listens", (id, type) => {
    if (nat.getAttr(id, "on" + type) !== null) return true;
    const el = wrap(id), entry = listeners.get(keyOf(el));
    return !!(entry && entry[type] && entry[type].length) || typeof el["on" + type] === "function";
  });
  hidden("__cognet_hasListeners", () => listenerCount > 0);
  hidden("__cognet_fetchDone", (...a) => hiddenFetchDone(...a));
})();
