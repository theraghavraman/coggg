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
    "env", "out", "fetch", "scrollTop", "setScrollTop"]) {
    nat[k] = G["__c_" + k];
    delete G["__c_" + k];
  }
  const ID = Symbol("cognet.node");
  let hiddenFetchDone = () => {};
  const wrappers = new Map();
  const out = (kind, v, flag) => nat.out(kind, v === undefined ? "" : v, !!flag);
  const idOf = (n) => {
    if (n === null || n === undefined || n[ID] === undefined) throw new TypeError("Argument is not a Node");
    return n[ID];
  };

  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = wrappers.get(id);
    if (w) return w;
    const t = nat.nodeType(id);
    if (t === 9) return document;
    if (t === 1) {
      const tag = nat.tag(id);
      const C = tag === "input" ? HTMLInputElement : tag === "form" ? HTMLFormElement
        : tag === "a" ? HTMLAnchorElement : tag === "img" ? HTMLImageElement
        : tag === "script" ? HTMLScriptElement : tag === "select" ? HTMLSelectElement : tag === "template" ? HTMLTemplateElement
        : HTMLElement;
      w = new C(id);
      wrappers.set(id, w);
      if (registry.size && registry.has(tag)) upgrade(w);
    } else if (t === 3) w = new Text(id);
    else if (t === 8) w = new Comment(id);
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

  const list = (ids) => { const a = ids.map(wrap); a.item = (i) => a[i] || null; return a; };

  // ---------------------------------------------------------------- events
  const listeners = new Map(); // node id (or "w" for window) -> {type: [{fn, capture, once}]}
  let listenerCount = 0;
  const keyOf = (t) => (t === G ? "w" : idOf(t));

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
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
  }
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
      this.which = this.keyCode;
    }
  }
  class InputEvent extends UIEvent { constructor(t, i) { super(t, i); this.data = (i && i.data) || null; this.inputType = (i && i.inputType) || "insertText"; } }
  class FocusEvent extends UIEvent { constructor(t, i) { super(t, i); this.relatedTarget = null; } }
  class SubmitEvent extends Event { constructor(t, i) { super(t, i); this.submitter = (i && i.submitter) || null; } }

  const inlineHandlers = new Map(); // "id:code" -> function
  function inlineHandler(node, type) {
    if (node === G || !(node instanceof Element)) return null;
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
      for (const l of arr.slice()) {
        // capture === null: the target itself, where every listener runs.
        if (capture !== null && l.capture !== capture) continue;
        if (l.once) target.removeEventListener(ev.type, l.fn, l.capture);
        try {
          const fn = typeof l.fn === "function" ? l.fn : l.fn && l.fn.handleEvent && l.fn.handleEvent.bind(l.fn);
          if (fn && fn.call(target, ev) === false) ev.preventDefault();
        } catch (e) { reportError(e); }
        if (ev._stopNow) return;
      }
    }
    if (capture !== true) {
      const h = inlineHandler(target, ev.type) || (target === G ? null : target["_on" + ev.type]);
      const prop = target["on" + ev.type];
      const fn = h || (typeof prop === "function" ? prop : null);
      if (fn) {
        try { if (fn.call(target, ev) === false) ev.preventDefault(); } catch (e) { reportError(e); }
      }
    }
  }

  function dispatchEvent(target, ev) {
    ev.target = target;
    const path = [];
    if (target !== G) {
      let n = target;
      while (n) { path.push(n); n = n === document ? null : n.parentNode; }
      if (path[path.length - 1] === document) path.push(G);
    } else path.push(G);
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
      entry[type] = entry[type].filter((l) => !(l.fn === fn && l.capture === capture));
    }
    dispatchEvent(ev) { return dispatchEvent(this, ev); }
  }

  // ------------------------------------------------------------------ nodes
  class Node extends EventTarget {
    constructor(id) { super(); Object.defineProperty(this, ID, { value: id }); }
    get nodeType() { return nat.nodeType(this[ID]); }
    get nodeName() {
      const t = this.nodeType;
      return t === 1 ? this.tagName : t === 3 ? "#text" : t === 8 ? "#comment" : t === 9 ? "#document" : "#node";
    }
    get ownerDocument() { return document; }
    get parentNode() { return wrap(nat.parent(this[ID])); }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get childNodes() { return list(nat.children(this[ID])); }
    get firstChild() { const c = nat.children(this[ID]); return wrap(c[0]); }
    get lastChild() { const c = nat.children(this[ID]); return wrap(c[c.length - 1]); }
    _sibling(d, el) {
      const p = nat.parent(this[ID]);
      if (p < 0) return null;
      const c = nat.children(p);
      for (let i = c.indexOf(this[ID]) + d; i >= 0 && i < c.length; i += d) {
        if (!el || nat.nodeType(c[i]) === 1) return wrap(c[i]);
      }
      return null;
    }
    get nextSibling() { return this._sibling(1, false); }
    get previousSibling() { return this._sibling(-1, false); }
    get isConnected() { let n = this; while (n) { if (n === document) return true; n = n.parentNode; } return false; }
    get textContent() { return nat.text(this[ID]); }
    set textContent(v) { nat.setText(this[ID], v === null || v === undefined ? "" : String(v)); }
    get nodeValue() { const t = this.nodeType; return t === 3 || t === 8 ? nat.text(this[ID]) : null; }
    set nodeValue(v) { const t = this.nodeType; if (t === 3 || t === 8) nat.setText(this[ID], String(v)); }
    hasChildNodes() { return nat.children(this[ID]).length > 0; }
    contains(n) { while (n) { if (n === this) return true; n = n.parentNode; } return false; }
    _adopt(n) {
      if (n instanceof DocumentFragment) {
        const kids = nat.children(n[ID]);
        return kids;
      }
      return [idOf(n)];
    }
    appendChild(n) { for (const k of this._adopt(n)) { nat.insert(this[ID], k, -1); moved(k, true); } return n; }
    insertBefore(n, ref) {
      const r = ref === null || ref === undefined ? -1 : idOf(ref);
      for (const k of this._adopt(n)) { nat.insert(this[ID], k, r); moved(k, true); }
      return n;
    }
    removeChild(n) { if (nat.parent(idOf(n)) !== this[ID]) throw new Error("NotFoundError: not a child"); nat.detach(n[ID]); moved(n[ID], false); return n; }
    replaceChild(n, old) { this.insertBefore(n, old); return this.removeChild(old); }
    remove() { nat.detach(this[ID]); moved(this[ID], false); }
    cloneNode(deep) { return wrap(nat.clone(this[ID], !!deep)); }
    isEqualNode(o) { return o && o.outerHTML === this.outerHTML; }
    isSameNode(o) { return o === this; }
    compareDocumentPosition(o) { return this.contains(o) ? 20 : o.contains(this) ? 10 : 4; }
    getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
    normalize() {}
    _nodes(args) {
      return args.map((a) => (a instanceof Node ? a : document.createTextNode(String(a))));
    }
    append(...a) { for (const n of this._nodes(a)) this.appendChild(n); }
    prepend(...a) { const f = this.firstChild; for (const n of this._nodes(a)) this.insertBefore(n, f); }
    before(...a) { const p = this.parentNode; if (p) for (const n of this._nodes(a)) p.insertBefore(n, this); }
    after(...a) { const p = this.parentNode; if (!p) return; const nx = this.nextSibling; for (const n of this._nodes(a)) p.insertBefore(n, nx); }
    replaceWith(...a) { const p = this.parentNode; if (!p) return; this.before(...a); this.remove(); }
    replaceChildren(...a) { for (const c of this.childNodes) c.remove(); this.append(...a); }
  }
  for (const [k, v] of Object.entries({ ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_FRAGMENT_NODE: 11 })) {
    Node[k] = v; Node.prototype[k] = v;
  }
  class CharacterData extends Node {
    get data() { return nat.text(this[ID]); }
    set data(v) { nat.setText(this[ID], String(v)); }
    get length() { return this.data.length; }
    get nextElementSibling() { return this._sibling(1, true); }
    get previousElementSibling() { return this._sibling(-1, true); }
    appendData(s) { this.data += s; }
  }
  class Text extends CharacterData { get wholeText() { return this.data; } }
  class Comment extends CharacterData {}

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
  function styleProxy(el) {
    const read = () => parseStyle(nat.getAttr(el[ID], "style"));
    const write = (m) => {
      const s = [...m].filter(([, v]) => v !== "").map(([k, v]) => k + ": " + v).join("; ");
      if (s) nat.setAttr(el[ID], "style", s); else nat.removeAttr(el[ID], "style");
    };
    const api = {
      getPropertyValue: (p) => read().get(String(p).toLowerCase()) || "",
      setProperty: (p, v, prio) => { const m = read(); m.set(String(p).toLowerCase(), v === null ? "" : String(v) + (prio ? " !important" : "")); write(m); },
      removeProperty: (p) => { const m = read(); const old = m.get(p) || ""; m.delete(String(p).toLowerCase()); write(m); return old; },
      item: (i) => [...read().keys()][i] || "",
    };
    return new Proxy(api, {
      get(t, p) {
        if (typeof p === "symbol") return undefined;
        if (p in t) return t[p];
        if (p === "cssText") return nat.getAttr(el[ID], "style") || "";
        if (p === "length") return read().size;
        return read().get(camelToKebab(p)) || "";
      },
      set(t, p, v) {
        if (p === "cssText") { nat.setAttr(el[ID], "style", String(v)); return true; }
        const m = read();
        m.set(camelToKebab(p), v === null || v === undefined ? "" : String(v));
        write(m);
        return true;
      },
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

  class Element extends Node {
    get tagName() { return (nat.tag(this[ID]) || "").toUpperCase(); }
    get localName() { return nat.tag(this[ID]); }
    get id() { return nat.getAttr(this[ID], "id") || ""; }
    set id(v) { nat.setAttr(this[ID], "id", String(v)); }
    get className() { return nat.getAttr(this[ID], "class") || ""; }
    set className(v) { nat.setAttr(this[ID], "class", String(v)); }
    get classList() { return new DOMTokenList(this, "class"); }
    get attributes() {
      const a = nat.attrNames(this[ID]).map((n) => ({ name: n, value: nat.getAttr(this[ID], n), nodeName: n, localName: n }));
      a.getNamedItem = (n) => a.find((x) => x.name === String(n).toLowerCase()) || null;
      a.item = (i) => a[i] || null;
      return a;
    }
    getAttribute(n) { return nat.getAttr(this[ID], String(n)); }
    setAttribute(n, v) {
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
    get children() { return list(nat.children(this[ID]).filter((c) => nat.nodeType(c) === 1)); }
    get childElementCount() { return this.children.length; }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { const c = this.children; return c[c.length - 1] || null; }
    get nextElementSibling() { return this._sibling(1, true); }
    get previousElementSibling() { return this._sibling(-1, true); }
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
      for (const c of tmp.childNodes) p.insertBefore(c, this);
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
    getElementsByTagName(t) { return this.querySelectorAll(t === "*" ? "*" : String(t)); }
    getElementsByClassName(c) { return this.querySelectorAll(String(c).trim().split(/\s+/).map((x) => "." + x).join("")); }
    matches(s) { return nat.matches(this[ID], String(s)); }
    webkitMatchesSelector(s) { return this.matches(s); }
    closest(s) { let n = this; while (n && n.nodeType === 1) { if (n.matches(s)) return n; n = n.parentNode; } return null; }
    get style() { return styleProxy(this); }
    get dataset() { return datasetProxy(this); }
    getBoundingClientRect() { return rectOf(this); }
    getClientRects() { return [rectOf(this)]; }
    get offsetWidth() { return Math.round(rectOf(this).width); }
    get offsetHeight() { return Math.round(rectOf(this).height); }
    get offsetLeft() { return Math.round(rectOf(this).left); }
    get offsetTop() { const r = nat.rect(this[ID]); return r ? Math.round(r[4]) : 0; }
    get offsetParent() { return this.parentElement; }
    get clientWidth() { return this.offsetWidth; }
    get clientHeight() { return this.offsetHeight; }
    get scrollWidth() { return this.offsetWidth; }
    get scrollHeight() { return this.offsetHeight; }
    get scrollTop() { return nat.scrollTop(this[ID]); }
    set scrollTop(v) { nat.setScrollTop(this[ID], Number(v) || 0); }
    get scrollLeft() { return 0; }
    set scrollLeft(v) {}
    scrollIntoView() { const r = nat.rect(this[ID]); if (r) out("scroll", r[4]); }
    scrollTo(x, y) { this.scrollTop = typeof x === "object" ? (x.top || 0) : Number(y) || 0; }
    scroll(x, y) { this.scrollTo(x, y); }
    scrollBy(x, y) { this.scrollTop += typeof x === "object" ? (x.top || 0) : Number(y) || 0; }
    focus() { out("focus", this[ID]); }
    blur() {}
    click() {
      const ok = dispatchEvent(this, new MouseEvent("click", { bubbles: true, cancelable: true }));
      if (ok) out("activate", this[ID]);
    }
    attachShadow() { return this; }
    animate() { return { finished: Promise.resolve(), cancel() {}, play() {}, pause() {}, onfinish: null }; }
    getAnimations() { return []; }
    requestFullscreen() { return Promise.reject(new Error("not supported")); }
  }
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
    ["width", "width", "n"], ["height", "height", "n"], ["colSpan", "colspan", "n"], ["rowSpan", "rowspan", "n"]]);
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
      if (t === "textarea") nat.setText(this[ID], v);
      else if (t === "select") {
        for (const o of this.querySelectorAll("option")) o.selected = o.value === v;
      } else nat.setAttr(this[ID], "value", v);
    },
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
    });
  }
  Object.defineProperty(HTMLElement.prototype, "defaultValue", { get() { return nat.getAttr(this[ID], "value") || ""; } });
  Object.defineProperty(HTMLElement.prototype, "form", { get() { return this.closest("form"); } });
  class HTMLInputElement extends HTMLElement {
    select() {} setSelectionRange() {}
    checkValidity() { return !(this.required && !this.value); }
    reportValidity() { return this.checkValidity(); }
  }
  class HTMLSelectElement extends HTMLElement {
    get options() { return this.querySelectorAll("option"); }
    get selectedIndex() { return this.options.findIndex((o) => o.selected); }
    set selectedIndex(i) { this.options.forEach((o, j) => { o.selected = j === i; }); }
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
    get elements() { return this.querySelectorAll("input, select, textarea, button"); }
    submit() { out("activate", this[ID]); }
    requestSubmit() { if (dispatchEvent(this, new SubmitEvent("submit", { bubbles: true, cancelable: true }))) out("activate", this[ID]); }
    reset() { for (const e of this.elements) if (e.tagName === "INPUT") e.value = e.defaultValue; }
    checkValidity() { return this.elements.every((e) => !e.checkValidity || e.checkValidity()); }
    reportValidity() { return this.checkValidity(); }
  }
  class HTMLTemplateElement extends HTMLElement {
    get content() {
      const f = document.createDocumentFragment();
      for (const c of this.childNodes) f.appendChild(c.cloneNode(true));
      return f;
    }
  }
  class DocumentFragment extends Node {
    get nodeType() { return 11; }
    get nodeName() { return "#document-fragment"; }
    get children() { return list(nat.children(this[ID]).filter((c) => nat.nodeType(c) === 1)); }
    get firstElementChild() { return this.children[0] || null; }
    querySelector(s) { return wrap(nat.qs(this[ID], String(s))); }
    querySelectorAll(s) { return list(nat.qsa(this[ID], String(s))); }
    getElementById(i) { return this.querySelector("#" + i); }
  }

  // --------------------------------------------------------------- document
  const docIds = () => nat.docIds();
  class Document extends Node {
    constructor() { super(0); this.readyState = "loading"; this.currentScript = null; }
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
    getElementsByTagName(t) { return this.querySelectorAll(String(t)); }
    getElementsByClassName(c) { return this.querySelectorAll(String(c).trim().split(/\s+/).map((x) => "." + x).join("")); }
    getElementsByName(n) { return this.querySelectorAll('[name="' + String(n).replace(/"/g, '\\"') + '"]'); }
    createElement(t) { return wrap(nat.create(String(t))); }
    createElementNS(ns, t) { return this.createElement(String(t).replace(/^.*:/, "")); }
    createTextNode(t) { return wrap(nat.createText(String(t), false)); }
    createComment(t) { return wrap(nat.createText(String(t), true)); }
    createDocumentFragment() {
      const id = nat.create("cognet-fragment");
      const f = new DocumentFragment(id);
      wrappers.set(id, f);
      return f;
    }
    createEvent() { return new Event(""); }
    createRange() {
      return { selectNodeContents() {}, setStart() {}, setEnd() {}, collapse() {},
        createContextualFragment(html) { const t = document.createElement("template"); t.innerHTML = html; return t.content; },
        getBoundingClientRect() { return { x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 }; } };
    }
    createTreeWalker(root) { return { currentNode: root, nextNode() { return null; } }; }
    get activeElement() { return wrap(nat.env("focus")) || this.body; }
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
    get forms() { return this.querySelectorAll("form"); }
    get images() { return this.querySelectorAll("img"); }
    get links() { return this.querySelectorAll("a[href]"); }
    get scripts() { return this.querySelectorAll("script"); }
    get scrollingElement() { return this.documentElement; }
    write(...s) {
      // Written markup is added at the end of the body (Cognet runs scripts
      // after the page is parsed).
      const b = this.body;
      if (b) nat.insertHTML(b[ID], 2, s.join(""));
    }
    writeln(...s) { this.write(...s, "\n"); }
    open() {} close() {}
    execCommand() { return false; }
    getSelection() { return G.getSelection(); }
    elementFromPoint() { return this.body; }
  }
  const document = new Document();
  wrappers.set(document[ID], document);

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
  const location = {
    get href() { return nat.env("url"); },
    set href(v) { out("navigate", resolve(v), false); },
    assign(v) { out("navigate", resolve(v), false); },
    replace(v) { out("navigate", resolve(v), true); },
    reload() { out("reload"); },
    toString() { return this.href; },
  };
  for (const k of ["protocol", "host", "hostname", "port", "pathname", "search", "hash", "origin"]) {
    Object.defineProperty(location, k, {
      get() { return new URL(nat.env("url"))[k]; },
      set(v) {
        const u = new URL(nat.env("url"));
        if (k === "hash") { const h = String(v).replace(/^#?/, "#"); out("url", u.href.replace(/#.*$/, "") + h); return; }
        u[k] = String(v);
        out("navigate", u.href, false);
      },
    });
  }
  const historyState = { state: null };
  const history = {
    get length() { return 1; },
    get state() { return historyState.state; },
    pushState(s, t, u) { historyState.state = s; if (u !== undefined && u !== null) out("url", resolve(u)); },
    replaceState(s, t, u) { historyState.state = s; if (u !== undefined && u !== null) out("url", resolve(u)); },
    back() { out("history", -1); }, forward() { out("history", 1); }, go(n) { if (n) out("history", n); else out("reload"); },
    scrollRestoration: "auto",
  };

  class Storage {
    constructor() { Object.defineProperty(this, "_m", { value: new Map() }); }
    get length() { return this._m.size; }
    key(i) { return [...this._m.keys()][i] ?? null; }
    getItem(k) { k = String(k); return this._m.has(k) ? this._m.get(k) : null; }
    setItem(k, v) { this._m.set(String(k), String(v)); }
    removeItem(k) { this._m.delete(String(k)); }
    clear() { this._m.clear(); }
  }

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
    const msg = e && e.stack ? String(e.stack).split("\n")[0] : e && e.message ? e.name + ": " + e.message : String(e);
    out("error", msg);
    try { const ev = new Event("error"); ev.message = msg; ev.error = e; dispatchEvent(G, ev); } catch (x) {}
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

  const selection = { rangeCount: 0, toString() { return ""; }, removeAllRanges() {}, addRange() {}, getRangeAt() { return null; }, collapse() {} };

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
    localStorage: new Storage(), sessionStorage: new Storage(),
    Node, Element, HTMLElement, HTMLInputElement, HTMLSelectElement, HTMLAnchorElement, HTMLImageElement,
    HTMLFormElement, HTMLTemplateElement, HTMLDivElement: HTMLElement, HTMLButtonElement: HTMLElement,
    HTMLTextAreaElement: HTMLElement, HTMLBodyElement: HTMLElement, HTMLScriptElement,
    HTMLCanvasElement: HTMLElement, HTMLIFrameElement: HTMLElement, HTMLVideoElement: HTMLElement,
    SVGElement: HTMLElement, Text, Comment, CharacterData, Document, DocumentFragment, EventTarget,
    Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, KeyboardEvent, InputEvent, FocusEvent, SubmitEvent,
    DOMTokenList, Storage, URL, URLSearchParams, XMLHttpRequest, Headers, Response, Request, FormData,
    AbortController, AbortSignal,
    fetch: (input, init) => startFetch(input, init), WebSocket: function () { throw new TypeError("Cognet doesn't run WebSocket from page scripts yet"); },
    MutationObserver: Observer, ResizeObserver: Observer, PerformanceObserver: Observer, IntersectionObserver,
    setTimeout: (f, ms, ...a) => addTimer(f, ms, a, false),
    setInterval: (f, ms, ...a) => addTimer(f, ms, a, true),
    clearTimeout: clearTimer, clearInterval: clearTimer,
    requestAnimationFrame: (f) => addTimer(() => f(nat.env("now")), 16, [], false),
    cancelAnimationFrame: clearTimer,
    requestIdleCallback: (f) => addTimer(() => f({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false),
    cancelIdleCallback: clearTimer,
    queueMicrotask: (f) => { Promise.resolve().then(f); },
    console, alert: (m) => out("alert", m === undefined ? "" : String(m)), confirm: () => false, prompt: () => null,
    print() {}, open: () => null, close() {}, stop() {}, focus() {}, blur() {}, postMessage() {},
    getComputedStyle: (el) => (el && el.style) || styleProxy(document.body),
    matchMedia, getSelection: () => selection,
    scrollTo: (x, y) => out("scroll", typeof x === "object" ? (x.top || 0) : Number(y) || 0),
    scroll: (x, y) => out("scroll", typeof x === "object" ? (x.top || 0) : Number(y) || 0),
    scrollBy: (x, y) => out("scroll", nat.env("scrollY") + (typeof x === "object" ? (x.top || 0) : Number(y) || 0)),
    performance: { now: () => nat.env("now"), timeOrigin: 0, mark() {}, measure() {}, getEntriesByName: () => [], getEntriesByType: () => [] },
    btoa, atob, Image: function (w, h) { const i = document.createElement("img"); if (w) i.width = w; if (h) i.height = h; return i; },
    customElements,
    crypto: { getRandomValues(a) { for (let i = 0; i < a.length; i++) a[i] = Math.floor(Math.random() * 256); return a; },
      randomUUID() { return "10000000-1000-4000-8000-100000000000".replace(/[018]/g, (c) => (c ^ (Math.random() * 16) >> (c / 4)).toString(16)); } },
    structuredClone: (v) => JSON.parse(JSON.stringify(v)),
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
  for (const t of ["load", "error", "resize", "scroll", "hashchange", "popstate", "message", "beforeunload", "unload", "click", "keydown"]) G["on" + t] = null;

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
    const target = wrap(id);
    if (!target) return false;
    const init = { bubbles: !/^(focus|blur|mouseenter|mouseleave|load|scroll)$/.test(type), cancelable: true,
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
  // `scroll` and `resize` on the window (`scroll` comes up from the document).
  const windowTargets = (type) => type === "scroll" ? [document, G] : [G];
  hidden("__cognet_windowListens", (type) => windowTargets(type).some((t) => {
    const entry = listeners.get(keyOf(t));
    return !!(entry && entry[type] && entry[type].length) || typeof t["on" + type] === "function";
  }));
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
