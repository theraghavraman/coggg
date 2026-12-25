// Components: elements that scripts define, their shadow trees, and slots.
// prelude.js calls this once its own classes are there.
globalThis.__c_shadowed = function (nat, page) {
  "use strict";
  const { ID, G, wrap, wrappers, document, Node, Element, HTMLElement, HTMLUnknownElement, Document, DocumentFragment, Text, Event, CSSStyleSheet, DOMException, DOMTokenList, dispatchEvent, reportError, list, plainNames } = page;
  const fail = (name, why) => { throw new DOMException(why, name); };
  const define = (cls, from) => {
    const all = Object.getOwnPropertyDescriptors(from);
    for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], configurable: true, enumerable: typeof k === "string" && k[0] !== "_" });
  };

  // --------------------------------------------------------- shadow trees
  const OPEN = 1, DELEGATES = 2, MANUAL = 4, CLONABLE = 8, SERIALIZABLE = 16;
  let shadowed = false;
  const any = () => { if (!shadowed && nat.shadow("any")) { shadowed = true; nat.shadow("watch"); } return shadowed; };
  const rootIn = (n) => wrap(nat.rootIn(n[ID]));
  const hostOf = (n) => wrap(nat.hostOf(n[ID]));
  const flagsOf = (r) => nat.shadow("flags", r[ID]);
  const isShadow = (n) => n instanceof ShadowRoot;
  const topOf = (n) => (n instanceof Node ? wrap(nat.top(n[ID])) : n);
  // Whether the tree under `root` is around `n`, or is the one it is in.
  const isAround = (root, n) => {
    for (let r = topOf(n); r; r = topOf(hostOf(r))) { if (r === root) return true; if (!isShadow(r)) return false; }
    return false;
  };
  // What someone at `b` may see of `a`: itself, or the component it is in.
  const retarget = (a, b) => {
    while (a instanceof Node) {
      const root = topOf(a);
      if (!isShadow(root) || (b instanceof Node && isAround(root, b))) break;
      a = hostOf(root);
    }
    return a;
  };
  const slotOf = (n) => (n instanceof Element || n instanceof Text ? wrap(nat.slotOf(n[ID])) : null);
  // The element around another one as it is shown.
  const around = (e) => { if (!any()) return e.parentElement; const s = slotOf(e); if (s) return s; const p = e.parentNode; return isShadow(p) ? hostOf(p) : p instanceof Element ? p : null; };

  class ShadowRoot extends DocumentFragment {
    constructor(id) { if (!page.making()) throw new TypeError("Illegal constructor"); super(id); }
    get mode() { return flagsOf(this) & OPEN ? "open" : "closed"; }
    get host() { return hostOf(this); }
    get delegatesFocus() { return (flagsOf(this) & DELEGATES) > 0; }
    get slotAssignment() { return flagsOf(this) & MANUAL ? "manual" : "named"; }
    get clonable() { return (flagsOf(this) & CLONABLE) > 0; }
    get serializable() { return (flagsOf(this) & SERIALIZABLE) > 0; }
    get innerHTML() { return nat.innerHTML(this[ID], false); }
    set innerHTML(v) { nat.setInnerHTML(this[ID], v === null ? "" : String(v)); }
    setHTMLUnsafe(v) { put(this, v); }
    getHTML(o) { return markup(this, o); }
    get activeElement() { const e = retarget(page.focused(), this); return e && topOf(e) === this ? e : null; }
    get fullscreenElement() { return null; }
    get pointerLockElement() { return null; }
    get pictureInPictureElement() { return null; }
    elementFromPoint(x, y) { return this.elementsFromPoint(x, y)[0] || null; }
    elementsFromPoint(x, y) { return under(this, x, y); }
    get styleSheets() { return page.sheetsIn(this); }
    get adoptedStyleSheets() { return adoptedIn(this); }
    set adoptedStyleSheets(v) { adoptAll(this, v); }
    get [Symbol.toStringTag]() { return "ShadowRoot"; }
  }
  // The elements at a point, as a tree sees them.
  const under = (tree, x, y) => {
    const l = [], first = wrap(nat.at(Number(x), Number(y)));
    for (let e = first; e; e = around(e)) { const t = retarget(e, tree); if (t && topOf(t) === tree && l[l.length - 1] !== t && !l.includes(t)) l.push(t); }
    return l;
  };
  const HOSTS = /^(article|aside|blockquote|body|div|footer|h[1-6]|header|main|nav|p|section|span)$/;
  const put = (n, html) => { nat.setInnerHTML(n[ID], String(html)); if (n.localName !== "template") { nat.shadow("declare", n[ID]); any(); } comeUnder(n[ID]); };
  // As HTML, with the shadow trees that may be, or are asked for.
  function markup(n, o) {
    const own = !!(o && o.serializableShadowRoots), asked = [...((o && o.shadowRoots) || [])];
    if (!any() || (!own && !asked.length)) return nat.innerHTML(n[ID], false);
    const VOID = /^(area|base|basefont|bgsound|br|col|embed|frame|hr|img|input|keygen|link|meta|param|source|track|wbr)$/;
    const inner = (at) => {
      let t = "";
      const root = at instanceof Element ? rootIn(at) : null;
      if (root && ((own && root.serializable) || asked.includes(root))) t += `<template shadowrootmode="${root.mode}"${root.delegatesFocus ? ' shadowrootdelegatesfocus=""' : ""}${root.serializable ? ' shadowrootserializable=""' : ""}${root.clonable ? ' shadowrootclonable=""' : ""}>${inner(root)}</template>`;
      for (const c of (at.localName === "template" ? at.content : at).childNodes) {
        if (!(c instanceof Element) || (!c.firstChild && !rootIn(c) && c.localName !== "template")) { t += nat.innerHTML(c[ID], true); continue; }
        const empty = nat.innerHTML(nat.clone(c[ID], false), true), name = nat.tag(c[ID]);
        t += VOID.test(name) ? empty : empty.replace(/<\/[^<]*>$/, "") + inner(c) + `</${name}>`;
      }
      return t;
    };
    return inner(n);
  }

  // ---------------------------------------------------------------- slots
  const children = (n) => [...n.childNodes].filter((c) => c instanceof Element || c.nodeType === 3);
  const isSlot = (n) => n instanceof page.HTMLSlotElement;
  const assigned = (slot) => nat.shadow("assigned", slot[ID]).map(wrap);
  const flattened = (slot) => {
    if (!isShadow(topOf(slot))) return [];
    let all = assigned(slot);
    if (!all.length) all = children(slot);
    return all.flatMap((n) => (isSlot(n) && isShadow(topOf(n)) ? flattened(n) : [n]));
  };
  define(page.HTMLSlotElement, {
    get name() { return this.getAttribute("name") ?? ""; }, set name(v) { this.setAttribute("name", v); },
    assignedNodes(o) { return o && o.flatten ? flattened(this) : any() ? assigned(this) : []; },
    assignedElements(o) { return this.assignedNodes(o).filter((n) => n instanceof Element); },
    assign(...nodes) {
      for (const n of nodes) if (!(n instanceof Element) && !(n instanceof Text)) throw new TypeError("Only elements and texts go into slots");
      nat.shadow("assign", this[ID], ...new Set(nodes.map((n) => n[ID])));
      page.stir();
    },
  });
  const openSlot = { get assignedSlot() { if (!any()) return null; const s = slotOf(this); return s && topOf(s).mode === "open" ? s : null; } };
  define(Element, openSlot);
  define(Text, openSlot);
  delete HTMLElement.prototype.slot;
  const parts = new WeakMap();
  define(Element, {
    get slot() { return this.getAttribute("slot") ?? ""; }, set slot(v) { this.setAttribute("slot", v); },
    get part() { let l = parts.get(this); if (!l) parts.set(this, (l = new DOMTokenList(this, "part"))); return l; }, set part(v) { this.setAttribute("part", v); },
    attachShadow(o) {
      if (o === null || typeof o !== "object") throw new TypeError("attachShadow: a mode is needed");
      const mode = String(o.mode);
      if (o.mode === undefined || !/^(open|closed)$/.test(mode)) throw new TypeError(`"${mode}" is not a mode`);
      const how = o.slotAssignment === undefined ? "named" : String(o.slotAssignment);
      if (!/^(named|manual)$/.test(how)) throw new TypeError(`"${how}" is not a way to fill slots`);
      if (this.namespaceURI !== "http://www.w3.org/1999/xhtml" || !(HOSTS.test(this.localName) || isName(this.localName))) fail("NotSupportedError", "This kind of element has no shadow tree");
      const def = defOf(this);
      if (def && def.noShadow) fail("NotSupportedError", "The element is defined to have none");
      const id = nat.shadow("attach", this[ID], (mode === "open" ? OPEN : 0) | (o.delegatesFocus ? DELEGATES : 0) | (how === "manual" ? MANUAL : 0) | (o.clonable ? CLONABLE : 0) | (o.serializable ? SERIALIZABLE : 0));
      if (id < 0) fail("NotSupportedError", "The element has a shadow tree already");
      if (!shadowed) { shadowed = true; nat.shadow("watch"); }
      page.stir();
      return wrap(id);
    },
    get shadowRoot() { if (!any()) return null; const r = rootIn(this); return r && flagsOf(r) & OPEN ? r : null; },
    getHTML(o) { return markup(this, o); },
    setHTMLUnsafe(v) { if (this.localName === "template") { nat.setInnerHTML(nat.content(this[ID]), String(v)); nat.shadow("declare", nat.content(this[ID])); any(); } else put(this, v); },
  });
  Object.defineProperty(Document, "parseHTMLUnsafe", { value: (html) => { const d = page.readDocument(String(html), "text/html"); nat.shadow("declare", d[ID]); any(); return d; }, configurable: true, writable: true });
  define(Node, {
    getRootNode(o) { let r = topOf(this); if (o && o.composed) while (isShadow(r)) r = topOf(hostOf(r)); return r; },
    get isConnected() {
      if (nat.attached(this[ID])) return true;
      return page.others() && this.getRootNode({ composed: true }) instanceof Document;
    },
  });
  define(Document, {
    elementFromPoint(x, y) { return this === document ? retarget(wrap(nat.at(Number(x), Number(y))), document) : null; },
    elementsFromPoint(x, y) { return this === document ? under(document, x, y) : []; },
    get adoptedStyleSheets() { return adoptedIn(this); }, set adoptedStyleSheets(v) { adoptAll(this, v); },
  });

  // --------------------------------------------------- adopted style sheets
  const trees = new WeakMap(); // tree -> { list, seen }
  const textOf = (s) => { if (s._off) return ""; const t = s._rules.map((r) => r._text).join("\n"), m = s.media.mediaText; return m && m !== "all" ? `@media ${m} {\n${t}\n}` : t; };
  const show = (tree) => { nat.shadow("adopt", tree[ID], ...trees.get(tree).real.map(textOf)); };
  const checked = (tree, s) => {
    if (!(s instanceof CSSStyleSheet)) throw new TypeError("The value is not a style sheet");
    if (!s._made || (s._doc ?? document) !== (tree instanceof Document ? tree : tree.ownerDocument)) fail("NotAllowedError", "Only a style sheet that a script made for this document can be adopted");
    return s;
  };
  const adoptedIn = (tree) => {
    let t = trees.get(tree);
    if (!t) {
      const real = [];
      const changed = () => { for (const s of real) if (s) (s._trees ||= new Set()).add(tree); if (real.every(Boolean)) show(tree); };
      t = { real, changed, seen: new Proxy(real, {
        set(l, p, v) {
          if (typeof p === "string" && /^\d+$/.test(p)) { if (+p > l.length) throw new RangeError("The place is beyond the end"); l[p] = checked(tree, v); changed(); return true; }
          if (p === "length") { if (v > l.length) throw new RangeError("The list can't get longer so"); if (v !== l.length) { l.length = v; changed(); } return true; }
          l[p] = v;
          return true;
        },
        defineProperty(l, p, d) { if (typeof p === "string" && /^\d+$/.test(p) && "value" in d) { l[p] = checked(tree, d.value); changed(); return true; } return Reflect.defineProperty(l, p, d); },
        deleteProperty(l, p) { if (typeof p === "string" && /^\d+$/.test(p)) { if (+p !== l.length - 1) return !(p in l); l.length--; changed(); return true; } return delete l[p]; },
      }) };
      trees.set(tree, t);
    }
    return t.seen;
  };
  const adoptAll = (tree, v) => {
    if (v === null || typeof v !== "object") throw new TypeError("The value is not a list");
    const l = [...v].map((s) => checked(tree, s));
    adoptedIn(tree);
    const t = trees.get(tree);
    t.real.length = 0;
    t.real.push(...l);
    t.changed();
  };

  // ---------------------------------------------------------------- events
  // The way of an event through all trees (DOM standard, "dispatch"), and
  // who sees what of it.
  function pathOf(target, ev) {
    const path = [], whole = ev.relatedTarget instanceof Node ? ev.relatedTarget : null;
    const first = target, firstRoot = topOf(target);
    const add = (node, to, inClosed) => {
      const root = isShadow(node) ? node : null;
      path.push({ node, to, related: whole && retarget(whole, node instanceof Node ? node : document), closed: !!root && !(flagsOf(root) & OPEN), slotClosed: inClosed });
    };
    const next = (n) => {
      if (!(n instanceof Node)) return null;
      if (isShadow(n)) return !ev.composed && n === firstRoot ? null : hostOf(n);
      if (n instanceof Document) return ev.type === "load" || n !== document ? null : G;
      return slotOf(n) || n.parentNode;
    };
    add(target, target, false);
    let slotted = slotOf(target), at = next(target);
    let shut = false;
    while (at) {
      if (slotted) { if (!(flagsOf(topOf(at)) & OPEN)) shut = true; slotted = null; }
      if (at !== G && slotOf(at)) slotted = at;
      const root = topOf(target);
      if (at === G || (at instanceof Node && isAround(root, at))) add(at, null, shut);
      else if (whole && retarget(whole, at) === at) break;
      else { target = at; add(at, at, shut); }
      at = next(at);
      shut = false;
    }
    if (whole && retarget(whole, first) === first && first !== whole) return null;
    return path;
  }
  function send(target, ev, invoke, tell) {
    const path = pathOf(target, ev);
    if (!path) return !ev.defaultPrevented;
    ev._way = path;
    let seen = null;
    for (const s of path) { if (s.to) seen = s.to; s.seen = seen; }
    const last = path.filter((s) => s.to).pop();
    const hidden = (n) => n instanceof Node && isShadow(topOf(n));
    const clear = hidden(last.to) || hidden(last.related);
    const visit = (s, down) => {
      ev.target = s.seen;
      if (s.related) ev.relatedTarget = s.related;
      ev.eventPhase = s.to ? 2 : down ? 1 : 3;
      tell(hidden(s.node) ? undefined : ev);
      invoke(s.node, ev, down);
    };
    for (let i = path.length - 1; i >= 0 && !ev._stop; i--) visit(path[i], true);
    if (ev._stop) ev._early = true;
    for (let i = 0; i < path.length && !ev._stop; i++) if (path[i].to || ev.bubbles) visit(path[i], false);
    ev.eventPhase = 0;
    ev.currentTarget = null;
    ev._way = null;
    if (clear) { ev.target = null; if (ev.relatedTarget) ev.relatedTarget = null; } else ev.target = last.to;
    return !ev.defaultPrevented;
  }
  // What a listener may see of the way.
  function composedPath(ev) {
    const way = ev._way;
    if (!way) return [];
    const out = [ev.currentTarget];
    let at = 0, level = 0;
    for (let i = way.length - 1; i >= 0; i--) {
      if (way[i].closed) level++;
      if (way[i].node === ev.currentTarget) { at = i; break; }
      if (way[i].slotClosed) level--;
    }
    let now = level, most = level;
    for (let i = at - 1; i >= 0; i--) {
      if (way[i].closed) now++;
      if (now <= most) out.unshift(way[i].node);
      if (way[i].slotClosed) { now--; if (now < most) most = now; }
    }
    now = most = level;
    for (let i = at + 1; i < way.length; i++) {
      if (way[i].slotClosed) now++;
      if (now <= most) out.push(way[i].node);
      if (way[i].closed) { now--; if (now < most) most = now; }
    }
    return out;
  }

  // ------------------------------------------------------- custom elements
  const RESERVED = /^(annotation-xml|color-profile|font-face|font-face-src|font-face-uri|font-face-format|font-face-name|missing-glyph)$/;
  const isName = (n) => /^[a-z][^\0\t\n\f\r />A-Z]*$/.test(n) && n.includes("-") && !RESERVED.test(n);
  const defs = new Map(), byClass = new Map(), promised = new Map();
  // Element -> { def, state, on, queue }: what became of it.
  const customs = new WeakMap(), kindOf = new WeakMap();
  const TAKEN = Symbol("taken");
  let defining = false, pending = [];
  const lookup = (el) => {
    const tag = nat.tag(el[ID]), own = defs.get(tag);
    if (own && own.local === tag) return el instanceof HTMLElement ? own : null;
    const is = kindOf.get(el) ?? nat.getAttr(el[ID], "is"), d = is !== null && defs.get(is);
    return d && d.local === tag && d.name !== d.local ? d : null;
  };
  const defOf = (el) => customs.get(el)?.def || (defs.size ? lookup(el) : null);
  const enqueue = (el, name, ...args) => {
    const c = customs.get(el), fn = c && c.def.calls[name];
    if (!fn || (name === "attributeChangedCallback" && !c.def.observed.has(args[0]))) return;
    c.queue.push([fn, args]);
    pending.push(el);
  };
  // Do what is to be done, an element after the other.
  const react = () => {
    while (pending.length) {
      const l = pending;
      pending = [];
      for (const el of l) {
        const c = customs.get(el), q = c.queue;
        // One that is being made hears of the rest when it is there.
        if (c.busy) continue;
        while (q.length) { const [fn, args] = q.shift(); try { if (fn === upgrade) upgrade(el); else Reflect.apply(fn, el, args); } catch (e) { reportError(e); } }
      }
    }
  };
  const tryUpgrade = (el, def = lookup(el)) => {
    if (!def || customs.has(el)) return;
    customs.set(el, { def, state: "undefined", on: false, queue: [[upgrade, []]] });
    pending.push(el);
  };
  const upgrade = (el) => {
    const c = customs.get(el), { def } = c;
    if (c.state !== "undefined") return;
    c.state = "failed";
    for (const a of [...el.attributes]) enqueue(el, "attributeChangedCallback", a.localName, null, a.value, a.namespaceURI);
    if (el.isConnected) { c.on = true; enqueue(el, "connectedCallback"); }
    def.stack.push(el);
    c.busy = true;
    try {
      if (def.noShadow && nat.rootIn(el[ID]) >= 0) fail("NotSupportedError", "The element is defined to have no shadow tree");
      c.state = "precustomized";
      if (new def.C() !== el) throw new TypeError("The constructor returned something else");
    } catch (e) { c.state = "failed"; c.queue.length = 0; throw e; } finally { def.stack.pop(); c.busy = false; }
    c.state = "custom";
    if (def.formAssociated) formsChanged(el);
  };
  // `super()` in the class of an element.
  const natives = new Set([HTMLElement, ...plainNames.values()]);
  function construct(target) {
    const def = byClass.get(target);
    if (!def) throw new TypeError("Illegal constructor");
    let base = target;
    while (base && !natives.has(base)) base = Object.getPrototypeOf(base);
    // Some classes from before there were any don't say what they extend.
    if (base && base !== (def.name === def.local ? HTMLElement : plainNames.get(def.local))) throw new TypeError("The class is not one for this kind of element");
    let proto = target.prototype;
    if (proto === null || (typeof proto !== "object" && typeof proto !== "function")) proto = (base || HTMLElement).prototype;
    const { stack } = def;
    if (!stack.length) {
      let el = def.spare;
      def.spare = null;
      if (!el) { el = wrap(nat.create(def.local)); if (def.name !== def.local) mark(el, def.name); }
      Object.setPrototypeOf(el, proto);
      customs.set(el, { def, state: "custom", on: false, queue: [] });
      return el;
    }
    const el = stack[stack.length - 1];
    if (el === TAKEN) throw new TypeError("The element was made already");
    Object.setPrototypeOf(el, proto);
    stack[stack.length - 1] = TAKEN;
    return el;
  }
  // `createElement`: the class is asked at once.
  function make(el, def) {
    def.spare = el;
    try {
      const r = new def.C();
      if (!(r instanceof HTMLElement)) throw new TypeError("The constructor returned something else");
      if (r.hasAttributes()) fail("NotSupportedError", "The constructor gave the element attributes");
      if (r.firstChild) fail("NotSupportedError", "The constructor gave the element children");
      if (r.parentNode) fail("NotSupportedError", "The constructor put the element somewhere");
      if (r.ownerDocument !== document) fail("NotSupportedError", "The constructor gave the element away");
      if (r.localName !== def.local) fail("NotSupportedError", "The constructor made another kind of element");
      return r;
    } catch (e) {
      reportError(e);
      const r = wrap(nat.create(def.local));
      Object.setPrototypeOf(r, HTMLUnknownElement.prototype);
      customs.set(r, { def, state: "failed", on: false, queue: [] });
      return r;
    } finally { def.spare = null; }
  }
  const mark = (el, name) => { kindOf.set(el, name); nat.shadow("component", el[ID]); };
  // Elements came to where `id` is, or went from there. `again`: they were
  // taken from somewhere else for it.
  function moved(id, inserted, again) {
    if (!defs.size || nat.nodeType(id) !== 1) return;
    const all = nat.components(id);
    if (!all.length) return;
    const here = nat.attached(id), on = here || (page.others() && wrap(id).isConnected);
    for (const i of all) {
      const el = wrap(i), c = customs.get(el);
      if (c && c.state === "custom") {
        if (c.on && (!on || again)) { c.on = false; enqueue(el, "disconnectedCallback"); }
        if (on && !c.on) { c.on = true; enqueue(el, "connectedCallback"); }
      } else if (!c && here) tryUpgrade(el);
      if (c && c.def.formAssociated && c.state === "custom") formsChanged(el);
    }
    react();
  }
  // Below `id` are elements that nobody has looked at.
  const comeUnder = (id) => {
    if (!defs.size || !nat.attached(id)) return;
    for (const i of nat.components(id)) { const el = wrap(i), c = customs.get(el); if (!c) tryUpgrade(el); else if (c.state === "custom" && !c.on) { c.on = true; enqueue(el, "connectedCallback"); } }
    react();
  };
  const sequence = (v) => { if (v === undefined) return []; if (v === null || typeof v !== "object") throw new TypeError("The value is not a list"); return [...v].map(String); };
  // A component that says so belongs to a form, as fields do.
  const forms = new WeakMap(); // element -> [form, whether it is disabled]
  const formOf = (el) => { const a = el.getAttribute("form"); if (a !== null) { const f = a && el.isConnected ? el.getRootNode().querySelector("#" + page.cssIdent(a)) : null; return f && f.localName === "form" ? f : null; } return el.closest("form"); };
  const isOff = (el) => el.hasAttribute("disabled") || (() => { for (let f = el.closest("fieldset[disabled]"); f; f = f.parentElement && f.parentElement.closest("fieldset[disabled]")) { const l = [...f.children].find((c) => c.localName === "legend"); if (!l || !l.contains(el)) return true; } return false; })();
  const formsChanged = (el) => {
    const now = [formOf(el), isOff(el)], was = forms.get(el) || [null, false];
    forms.set(el, now);
    if (now[0] !== was[0]) enqueue(el, "formAssociatedCallback", now[0]);
    if (now[1] !== was[1]) enqueue(el, "formDisabledCallback", now[1]);
  };
  const facesIn = (root) => (defs.size ? nat.components(root[ID]).map(wrap).filter((e) => { const c = customs.get(e); return c && c.def.formAssociated && c.state === "custom"; }) : []);

  // From the first definition on, changes are looked at.
  const attend = () => {
    const { setAttr, removeAttr } = nat;
    const about = (id, n) => {
      const el = wrappers.get(id), c = el && customs.get(el);
      if (!c || c.state !== "custom") return null;
      const k = c.def.observed.size && c.def.calls.attributeChangedCallback ? [n, String(n).toLowerCase()].find((x) => c.def.observed.has(x)) : undefined;
      return k === undefined ? (c.def.formAssociated && /^(disabled|form|readonly)$/i.test(n) ? [el, null] : null) : [el, k];
    };
    // A group of fields is turned on or off.
    const aside = (id, n) => { if (/^disabled$/i.test(n) && nat.tag(id) === "fieldset") { for (const e of facesIn(wrap(id))) formsChanged(e); react(); } };
    nat.setAttr = (id, n, v) => {
      const a = about(id, n);
      if (!a) { setAttr(id, n, v); return aside(id, n); }
      const old = nat.getAttr(id, n);
      setAttr(id, n, v);
      if (a[1] !== null) enqueue(a[0], "attributeChangedCallback", a[1], old, String(v), spaces(a[0], n));
      if (customs.get(a[0]).def.formAssociated) formsChanged(a[0]);
      react();
    };
    nat.removeAttr = (id, n) => {
      const a = about(id, n), old = a ? nat.getAttr(id, n) : null, space = a && old !== null ? spaces(a[0], n) : null;
      removeAttr(id, n);
      if (!a) return aside(id, n);
      if (old === null) return;
      if (a[1] !== null) enqueue(a[0], "attributeChangedCallback", a[1], old, null, space);
      if (customs.get(a[0]).def.formAssociated) formsChanged(a[0]);
      react();
    };
    const gone = (ids) => { for (const i of ids) { const el = wrap(i), c = customs.get(el); if (c && c.on && !el.isConnected) { c.on = false; enqueue(el, "disconnectedCallback"); } } };
    for (const k of ["setInnerHTML", "setText"]) {
      const f = nat[k];
      nat[k] = (id, v, w) => {
        const before = nat.nodeType(id) === 1 ? nat.components(id) : [];
        const r = f(id, v, w);
        if (nat.nodeType(id) === 1) { gone(before); if (k === "setInnerHTML") comeUnder(id); react(); }
        return r;
      };
    }
    const { insertHTML } = nat;
    nat.insertHTML = (id, w, h) => { const p = w === 0 || w === 3 ? nat.parent(id) : id, r = insertHTML(id, w, h); if (p >= 0) comeUnder(p); return r; };
  };
  let spaces = () => null;
  class CustomElementRegistry {
    constructor() { if (!page.making()) throw new TypeError("Illegal constructor"); }
    define(name, C, o) {
      if (arguments.length < 2) throw new TypeError("define: a name and a class are needed");
      name = String(name);
      const isClass = typeof C === "function" && (() => { try { new (new Proxy(C, { construct: () => ({}) }))(); return true; } catch (e) { return false; } })();
      if (!isClass) throw new TypeError("The second value is not a constructor");
      if (!isName(name)) fail("SyntaxError", `"${name}" is not a name for a custom element`);
      if (defs.has(name)) fail("NotSupportedError", `"${name}" is defined already`);
      if (byClass.has(C)) fail("NotSupportedError", "The class is used already");
      let local = name;
      if (o !== undefined && o !== null && o.extends !== undefined) {
        local = String(o.extends);
        if (isName(local)) fail("NotSupportedError", "A custom element can't be extended");
        if (!plainNames.has(local)) fail("NotSupportedError", `"${local}" is not the name of an element`);
      }
      if (defining) fail("NotSupportedError", "Another element is being defined");
      defining = true;
      const def = { name, local, C, calls: {}, observed: new Set(), stack: [], spare: null, noInternals: false, noShadow: false, formAssociated: false };
      try {
        const proto = C.prototype;
        if (proto === null || (typeof proto !== "object" && typeof proto !== "function")) throw new TypeError("The class has no prototype");
        const take = (k) => { const f = proto[k]; if (f !== undefined) { if (typeof f !== "function") throw new TypeError(`${k} is not a function`); def.calls[k] = f; } };
        for (const k of ["connectedCallback", "disconnectedCallback", "adoptedCallback", "attributeChangedCallback"]) take(k);
        if (def.calls.attributeChangedCallback) def.observed = new Set(sequence(C.observedAttributes));
        const off = sequence(C.disabledFeatures);
        def.noInternals = off.includes("internals");
        def.noShadow = off.includes("shadow");
        def.formAssociated = !!C.formAssociated;
        if (def.formAssociated) for (const k of ["formAssociatedCallback", "formResetCallback", "formDisabledCallback", "formStateRestoreCallback"]) take(k);
      } finally { defining = false; }
      if (!defs.size) attend();
      defs.set(name, def);
      byClass.set(C, def);
      page.out("define", name);
      comeUnder(0);
      const p = promised.get(name);
      if (p) { promised.delete(name); p.done(C); }
    }
    get(name) { return defs.get(String(name))?.C; }
    getName(C) { if (typeof C !== "function") throw new TypeError("The value is not a class"); return byClass.get(C)?.name ?? null; }
    whenDefined(name) {
      name = String(name);
      if (!isName(name)) return Promise.reject(new DOMException(`"${name}" is not a name for a custom element`, "SyntaxError"));
      if (defs.has(name)) return Promise.resolve(defs.get(name).C);
      let p = promised.get(name);
      if (!p) { p = {}; p.promise = new Promise((done) => { p.done = done; }); promised.set(name, p); }
      return p.promise;
    }
    upgrade(root) { if (!(root instanceof Node)) throw new TypeError("The value is not a node"); for (const i of nat.components(root[ID])) tryUpgrade(wrap(i)); react(); }
    get [Symbol.toStringTag]() { return "CustomElementRegistry"; }
  }

  // The last word, once standards.js has said how nodes are made and copied.
  function finish(standards) {
    spaces = standards.spaceOf;
    const { createElement, createElementNS, importNode, adoptNode } = Document.prototype, { cloneNode } = Node.prototype;
    const made = (doc, el, o) => {
      const is = o !== null && typeof o === "object" && o.is !== undefined && o.is !== null ? String(o.is) : null;
      if (is !== null) mark(el, is);
      if (doc !== document || !defs.size) return el;
      const def = lookup(el);
      if (!def) return el;
      if (def.name === def.local) return make(el, def);
      tryUpgrade(el, def);
      react();
      return el;
    };
    const fresh = (c) => { if (!defs.size || !c || c[ID] === undefined || nat.nodeType(c[ID]) !== 1) return c; for (const i of nat.components(c[ID])) tryUpgrade(wrap(i)); react(); return c; };
    const adopted = (n, was, now) => { if (defs.size && was !== now) { for (const i of nat.components(n[ID])) { const el = wrap(i); if (customs.get(el)?.state === "custom") enqueue(el, "adoptedCallback", was, now); } react(); } };
    define(Document, {
      createElement(t, o) { return made(this, Reflect.apply(createElement, this, arguments), o ?? null); },
      createElementNS(ns, t, o) { return made(this, Reflect.apply(createElementNS, this, arguments), o ?? null); },
      importNode(n, deep) { const c = Reflect.apply(importNode, this, arguments); return this === document ? fresh(c) : c; },
      adoptNode(n) { const was = n instanceof Node ? n.ownerDocument : null, r = Reflect.apply(adoptNode, this, arguments); if (was) adopted(r, was, this); return r; },
    });
    define(Node, { cloneNode(deep) {
      const c = Reflect.apply(cloneNode, this, [!!deep]);
      if (kindOf.has(this)) mark(c, kindOf.get(this));
      return defs.size && c.ownerDocument === document && !nat.shadow("stock", this[ID]) ? fresh(c) : c;
    } });
    return adopted;
  }

  // Where the focus goes in a component that has none itself.
  const FOCUSES = "a[href], area[href], button, input, select, textarea, iframe, summary, [tabindex], [contenteditable]";
  const focusIn = (host) => {
    const root = any() ? rootIn(host) : null;
    if (!root || !(flagsOf(root) & DELEGATES)) return host;
    const find = (at) => {
      for (const e of at.querySelectorAll("*")) {
        const inner = rootIn(e);
        if (inner && !e.matches("[tabindex]")) { const f = find(inner); if (f) return f; } else if (e.matches(FOCUSES) && !e.disabled && nat.rect(e[ID])) return e;
      }
      return null;
    };
    const wanted = root.querySelector("[autofocus]");
    return (wanted && !wanted.disabled && wanted) || find(root);
  };

  return {
    ShadowRoot, CustomElementRegistry, moved, construct, send, composedPath, around, retarget, finish, any, isShadow, hostOf, focusIn,
    stateOf: (el) => customs.get(el), adoptedBy: (sheet) => { for (const t of sheet._trees || []) if (trees.get(t)?.real.includes(sheet)) show(t); else sheet._trees.delete(t); },
    enqueue, react, facesIn, formOf, isOff,
    // Whether `parent` is inside of `n`, over the borders of trees.
    holds(n, parent) { if (!any()) return false; for (let r = topOf(parent); isShadow(r); r = topOf(hostOf(r))) if (n.contains(hostOf(r))) return true; return false; },
    // The slots whose content has changed are told so.
    slotsChanged() { return any() ? nat.shadow("changes") : []; },
  };
};
