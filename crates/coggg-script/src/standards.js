// The finer points of the DOM and HTML standards: names and namespaces, the
// errors that go with wrong input, doctypes and processing instructions, and
// what each kind of element makes of its attributes. prelude.js calls this
// once, after everything else is there.
globalThis.__c_standards = function (nat, page) {
  "use strict";
  const { ID, wrap, live, wrappers, Node, Element, HTMLElement, Document, DocumentType, DocumentFragment, CharacterData, Text, Comment, Attr, DOMTokenList, DOMException, NodeFilter, xmlNames, namespaces, kinds, classes: C, baseURL, svgNames, changed } = page;
  const HTML = "http://www.w3.org/1999/xhtml", SVG = "http://www.w3.org/2000/svg", MATH = "http://www.w3.org/1998/Math/MathML", XML = "http://www.w3.org/XML/1998/namespace", XMLNS = "http://www.w3.org/2000/xmlns/", XLINK = "http://www.w3.org/1999/xlink";
  const fail = (name, why) => { throw new DOMException(why, name); };
  const define = (cls, from) => {
    const all = Object.getOwnPropertyDescriptors(from);
    for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], configurable: true, enumerable: typeof k === "string" && k[0] !== "_" });
  };
  const least = (n, name, args) => { if (args < n) throw new TypeError(`${name}: ${n} argument${n > 1 ? "s" : ""} needed, but only ${args} given`); };
  // Numbers as interfaces take them: 32 bits, with or without a sign.
  const whole = (v) => Number(v) >>> 0;

  // ------------------------------------------------------------ exceptions
  {
    const codes = "IndexSizeError:1 HierarchyRequestError:3 WrongDocumentError:4 InvalidCharacterError:5 NoModificationAllowedError:7 NotFoundError:8 NotSupportedError:9 InUseAttributeError:10 InvalidStateError:11 SyntaxError:12 InvalidModificationError:13 NamespaceError:14 InvalidAccessError:15 TypeMismatchError:17 SecurityError:18 NetworkError:19 AbortError:20 URLMismatchError:21 QuotaExceededError:22 TimeoutError:23 InvalidNodeTypeError:24 DataCloneError:25";
    const known = new Map(codes.split(" ").map((c) => { const [n, v] = c.split(":"); return [n, +v]; }));
    Object.defineProperty(DOMException.prototype, "code", { get() { return known.get(this.name) || 0; }, enumerable: true, configurable: true });
    Object.defineProperty(DOMException.prototype, Symbol.toStringTag, { value: "DOMException", configurable: true });
  }
  // Selectors that can't be read are the page's mistake in the DOM's words.
  for (const cls of [Element, Document, DocumentFragment]) for (const k of ["querySelector", "querySelectorAll", "matches", "webkitMatchesSelector", "closest"]) {
    const f = Object.getOwnPropertyDescriptor(cls.prototype, k)?.value;
    if (!f) continue;
    const read = function (s) {
      if (arguments.length < 1) least(1, k, 0);
      try { return f.call(this, s); } catch (e) { if (e instanceof SyntaxError) fail("SyntaxError", e.message); throw e; }
    };
    Object.defineProperty(read, "name", { value: k });
    Object.defineProperty(cls.prototype, k, { value: read, writable: true, configurable: true, enumerable: true });
  }

  // ---------------------------------------------------------- text and data
  const isXmlDoc = (d) => d instanceof Document && kinds.has(d[ID]) && kinds.get(d[ID]) !== "text/html";
  define(CharacterData, {
    get data() { return nat.text(this[ID]); },
    set data(v) { this.replaceData(0, this.length, v === null ? "" : v); },
    get nodeValue() { return this.data; }, set nodeValue(v) { this.data = v; },
    get textContent() { return this.data; }, set textContent(v) { this.data = v; },
    appendData(s) { least(1, "appendData", arguments.length); this.replaceData(this.length, 0, s); },
    insertData(i, s) { least(2, "insertData", arguments.length); this.replaceData(i, 0, s); },
    deleteData(i, n) { least(2, "deleteData", arguments.length); this.replaceData(i, n, ""); },
    substringData(i, n) {
      least(2, "substringData", arguments.length);
      const d = this.data;
      i = whole(i); n = whole(n);
      if (i > d.length) fail("IndexSizeError", "The place is beyond the end of the text");
      return d.slice(i, i + n);
    },
    replaceData(i, n, s) {
      least(3, "replaceData", arguments.length);
      const d = nat.text(this[ID]);
      i = whole(i); n = Math.min(whole(n), d.length - i);
      if (i > d.length) fail("IndexSizeError", "The place is beyond the end of the text");
      s = String(s);
      nat.setText(this[ID], d.slice(0, i) + s + d.slice(i + n));
      if (changed.text) changed.text(this, i, n, s.length);
    },
  });
  define(Text, {
    splitText(i) {
      least(1, "splitText", arguments.length);
      const d = this.data;
      i = whole(i);
      if (i > d.length) fail("IndexSizeError", "The place is beyond the end of the text");
      const t = wrap(nat.createText(d.slice(i), false)), p = this.parentNode;
      if (p) { p.insertBefore(t, this.nextSibling); if (changed.split) changed.split(this, t, i); }
      this.replaceData(i, d.length - i, "");
      return t;
    },
  });
  class CDATASection extends Text {
    constructor(k, text) { if (k !== ID) throw new TypeError("Illegal constructor"); super(text); }
    get nodeType() { return 4; }
    get nodeName() { return "#cdata-section"; }
  }
  // A comment to the engine, as nobody sees either.
  const targets = new Map();
  class ProcessingInstruction extends CharacterData {
    get nodeType() { return 7; }
    get nodeName() { return this.target; }
    get target() { return targets.get(this[ID]); }
    get sheet() { return null; }
  }
  const instruction = (target, data) => {
    const id = nat.createText(data, true), n = new ProcessingInstruction(id);
    targets.set(id, target);
    wrappers.set(id, n);
    return n;
  };
  // ------------------------------------------------------------------ names
  const NAME_START = ":A-Z_a-z\\u00c0-\\u00d6\\u00d8-\\u00f6\\u00f8-\\u02ff\\u0370-\\u037d\\u037f-\\u1fff\\u200c\\u200d\\u2070-\\u218f\\u2c00-\\u2fef\\u3001-\\ud7ff\\uf900-\\ufdcf\\ufdf0-\\ufffd\\u{10000}-\\u{effff}";
  const NAME = new RegExp(`^[${NAME_START}][-.0-9\\u00b7\\u0300-\\u036f\\u203f\\u2040${NAME_START}]*$`, "u");
  // What HTML's own parser would take for a name.
  const isElementName = (n) => n !== "" && (/^[A-Za-z]/.test(n) ? !/[\t\n\f\r \0/>]/.test(n) : /^[:_\u0080-\uffff][-.:_A-Za-z0-9\u0080-\uffff]*$/.test(n));
  const isAttributeName = (n) => n !== "" && !/[\t\n\f\r \0/=>]/.test(n);
  const isPrefix = (n) => n !== "" && !/[\t\n\f\r \0/>]/.test(n);
  const isDoctypeName = (n) => !/[\t\n\f\r \0>]/.test(n);
  // A name with its namespace, taken apart and checked.
  const qualified = (ns, name, attribute) => {
    ns = ns === "" || ns === undefined ? null : ns === null ? null : String(ns);
    name = String(name);
    const i = name.indexOf(":");
    let prefix = null, local = name;
    if (i >= 0) {
      prefix = name.slice(0, i); local = name.slice(i + 1);
      if (!isPrefix(prefix)) fail("InvalidCharacterError", `"${name}" is not a name`);
    }
    if (!(attribute ? isAttributeName(local) : isElementName(local))) fail("InvalidCharacterError", `"${name}" is not a name`);
    if (prefix !== null && ns === null) fail("NamespaceError", "A prefix needs a namespace");
    if (prefix === "xml" && ns !== XML) fail("NamespaceError", "xml has a namespace of its own");
    if ((name === "xmlns" || prefix === "xmlns") !== (ns === XMLNS)) fail("NamespaceError", "xmlns has a namespace of its own");
    return { ns, prefix, local, name };
  };

  // -------------------------------------------------------------- attributes
  // Those that aren't in no namespace, by element and by the name as it is
  // in the tree; and names written with capitals.
  const special = new Map();
  const infoOf = (id, name) => special.get(id)?.get(name) || null;
  const attrs = new WeakMap();
  const attrNode = (el, name) => {
    let all = attrs.get(el);
    if (!all) attrs.set(el, (all = new Map()));
    let a = all.get(name);
    if (!a) {
      a = new Attr(name, el);
      const i = infoOf(el[ID], name);
      if (i) { a.name = a.nodeName = i.name; a.localName = i.local; a.prefix = i.prefix; a.namespaceURI = i.ns; }
      a._key = name;
      all.set(name, a);
    }
    return a;
  };
  const apart = (el, name, value) => {
    const a = attrs.get(el)?.get(name);
    if (a) { attrs.get(el).delete(name); a._el = null; a._v = value; }
    const s = special.get(el[ID]);
    if (s) s.delete(name);
  };
  const isHtml = (el) => el.namespaceURI === HTML && !isXmlDoc(el.ownerDocument);
  // How the tree calls an attribute that is asked for by its whole name.
  const keyFor = (el, n) => {
    n = String(n);
    const s = special.get(el[ID]);
    if (s) for (const [k, i] of s) if (i.name === (isHtml(el) ? n.toLowerCase() : n)) return k;
    return n.toLowerCase();
  };
  const keyNS = (el, ns, local) => {
    ns = ns === "" || ns === undefined ? null : ns;
    local = String(local);
    const s = special.get(el[ID]);
    if (s) for (const [k, i] of s) if (i.ns === ns && i.local === local) return k;
    if (ns === XLINK) return "xlink:" + local;
    if (ns !== null) return null;
    return s && s.has(local.toLowerCase()) ? null : local === local.toLowerCase() || !isHtml(el) ? local.toLowerCase() : null;
  };
  Object.defineProperty(Attr.prototype, "nodeType", { get() { return 2; }, configurable: true });
  define(Attr, {
    get value() { return this._el ? nat.getAttr(this._el[ID], this._key) ?? "" : this._v; },
    set value(v) { if (this._el) this._el._store(this._key, String(v)); else this._v = String(v); },
    get nodeValue() { return this.value; }, set nodeValue(v) { this.value = v === null ? "" : v; },
    get textContent() { return this.value; }, set textContent(v) { this.value = v === null ? "" : v; },
    get ownerDocument() { return this._el ? this._el.ownerDocument : this._doc || page.document; },
    get parentNode() { return null; }, get parentElement() { return null; }, get childNodes() { return []; }, get firstChild() { return null; }, get lastChild() { return null; }, get nextSibling() { return null; }, get previousSibling() { return null; },
    hasChildNodes() { return false; }, getRootNode() { return this; }, get isConnected() { return false; }, get baseURI() { return this.ownerDocument.baseURI; },
    cloneNode() { const a = new Attr(this.name, null); Object.assign(a, { localName: this.localName, prefix: this.prefix, namespaceURI: this.namespaceURI, _v: this.value, _doc: this.ownerDocument, nodeName: this.name }); return a; },
    isEqualNode(o) { return !!o && o.nodeType === 2 && o.namespaceURI === this.namespaceURI && o.localName === this.localName && o.value === this.value; },
    isSameNode(o) { return o === this; }, contains(o) { return o === this; },
    compareDocumentPosition(o) { return o === this ? 0 : 1 | 32 | 4; },
    lookupNamespaceURI(p) { return this._el ? this._el.lookupNamespaceURI(p) : null; }, lookupPrefix(n) { return this._el ? this._el.lookupPrefix(n) : null; }, isDefaultNamespace(n) { return this._el ? this._el.isDefaultNamespace(n) : n === null || n === ""; },
    appendChild() { fail("HierarchyRequestError", "An attribute has no children"); }, insertBefore() { fail("HierarchyRequestError", "An attribute has no children"); }, removeChild() { fail("NotFoundError", "An attribute has no children"); }, replaceChild() { fail("HierarchyRequestError", "An attribute has no children"); }, normalize() {},
  });
  const plainSet = Element.prototype.setAttribute, plainRemove = Element.prototype.removeAttribute, plainGet = Element.prototype.getAttribute;
  define(Element, {
    // Past all checks: `key` is the attribute's name in the tree.
    _store(key, v) { plainSet.call(this, key, v); },
    getAttribute(n) { return special.size ? plainGet.call(this, keyFor(this, n)) : plainGet.call(this, n); },
    hasAttribute(n) {
      const k = special.size ? keyFor(this, n) : String(n);
      // A typed value isn't the attribute: ask as getAttribute does.
      return (k.length === 5 && k.toLowerCase() === "value" ? plainGet.call(this, k) : nat.getAttr(this[ID], k)) !== null;
    },
    setAttribute(n, v) {
      least(2, "setAttribute", arguments.length);
      n = String(n);
      if (!isAttributeName(n)) fail("InvalidCharacterError", `"${n}" is not a name`);
      if (special.size || (n !== n.toLowerCase() && !isHtml(this))) {
        const key = keyFor(this, n);
        if (n !== key && !isHtml(this) && !infoOf(this[ID], key)) note(this, key, { ns: null, prefix: null, local: n, name: n });
        return this._store(key, v);
      }
      this._store(n, v);
    },
    removeAttribute(n) {
      const key = special.size ? keyFor(this, n) : String(n).toLowerCase(), old = attrs.has(this) || special.size ? nat.getAttr(this[ID], key) : null;
      plainRemove.call(this, key);
      if (old !== null) apart(this, key, old);
    },
    toggleAttribute(n, force) {
      n = String(n);
      if (!isAttributeName(n)) fail("InvalidCharacterError", `"${n}" is not a name`);
      const has = this.hasAttribute(n);
      if (has && (force === undefined || !force)) { this.removeAttribute(n); return false; }
      if (!has && (force === undefined || force)) this.setAttribute(n, "");
      return has ? true : force === undefined || !!force;
    },
    getAttributeNames() { const s = special.get(this[ID]); return nat.attrNames(this[ID]).map((k) => s?.get(k)?.name || k); },
    getAttributeNS(ns, n) { const k = keyNS(this, ns, n); return k === null ? null : nat.getAttr(this[ID], k); },
    hasAttributeNS(ns, n) { return this.getAttributeNS(ns, n) !== null; },
    setAttributeNS(ns, n, v) {
      least(3, "setAttributeNS", arguments.length);
      const q = qualified(ns, n, true), have = keyNS(this, q.ns, q.local);
      if (have !== null && nat.getAttr(this[ID], have) !== null) return this._store(have, v);
      let key = q.name.toLowerCase();
      if (q.ns !== null || q.name !== key) {
        // Two may have the same name and not be the same.
        while (nat.getAttr(this[ID], key) !== null && !(q.ns === null && !infoOf(this[ID], key))) key = "_" + key;
        note(this, key, q);
      }
      this._store(key, v);
    },
    removeAttributeNS(ns, n) { const k = keyNS(this, ns, n); if (k === null) return; const old = nat.getAttr(this[ID], k); if (old === null) return; plainRemove.call(this, k); apart(this, k, old); },
    getAttributeNode(n) { const k = keyFor(this, n); return nat.getAttr(this[ID], k) === null ? null : attrNode(this, k); },
    getAttributeNodeNS(ns, n) { const k = keyNS(this, ns, n); return k === null || nat.getAttr(this[ID], k) === null ? null : attrNode(this, k); },
    setAttributeNode(a) {
      if (!(a instanceof Attr)) throw new TypeError("The value is not an attribute");
      if (a._el && a._el !== this) fail("InUseAttributeError", "The attribute is another element's");
      const old = this.getAttributeNodeNS(a.namespaceURI, a.localName);
      if (old === a) return a;
      const v = a.value;
      let was = null;
      if (old) { was = old; const o = old.value, k = old._key; attrs.get(this).delete(k); old._el = null; old._v = o; }
      this.setAttributeNS(a.namespaceURI, a.name, v);
      const k = keyNS(this, a.namespaceURI, a.localName) ?? a.name.toLowerCase();
      a._el = this; a._key = k;
      let all = attrs.get(this);
      if (!all) attrs.set(this, (all = new Map()));
      all.set(k, a);
      return was;
    },
    setAttributeNodeNS(a) { return this.setAttributeNode(a); },
    removeAttributeNode(a) { if (!(a instanceof Attr) || a._el !== this) fail("NotFoundError", "The element has no such attribute"); const k = a._key, v = a.value; plainRemove.call(this, k); apart(this, k, v); return a; },
    _attributes() {
      const list = new C.NamedNodeMap();
      Object.defineProperty(list, "_el", { value: this });
      return live(list, () => nat.attrNames(this[ID]).map((k) => attrNode(this, k)));
    },
  });
  const note = (el, key, info) => { let s = special.get(el[ID]); if (!s) special.set(el[ID], (s = new Map())); s.set(key, info); };
  define(C.NamedNodeMap, {
    getNamedItem(n) { return this._el.getAttributeNode(n); }, getNamedItemNS(ns, n) { return this._el.getAttributeNodeNS(ns, n); },
    setNamedItem(a) { return this._el.setAttributeNode(a); }, setNamedItemNS(a) { return this._el.setAttributeNode(a); },
    removeNamedItem(n) { const a = this._el.getAttributeNode(n); return a ? this._el.removeAttributeNode(a) : fail("NotFoundError", "There is no such attribute"); },
    removeNamedItemNS(ns, n) { const a = this._el.getAttributeNodeNS(ns, n); return a ? this._el.removeAttributeNode(a) : fail("NotFoundError", "There is no such attribute"); },
  });

  // -------------------------------------------------------- lists of words
  const SPACE = /[\t\n\f\r ]+/;
  const token = (t) => {
    t = String(t);
    if (t === "") fail("SyntaxError", "An empty word");
    if (/[\t\n\f\r ]/.test(t)) fail("InvalidCharacterError", `"${t}" has a space in it`);
    return t;
  };
  define(DOMTokenList, {
    _get() { const v = nat.getAttr(this._el[ID], this._attr); return v === null || v === "" ? [] : [...new Set(v.split(SPACE))].filter(Boolean); },
    _set(l) { if (!l.length && nat.getAttr(this._el[ID], this._attr) === null) return; this._el._store(this._attr, l.join(" ")); },
    get value() { return nat.getAttr(this._el[ID], this._attr) || ""; }, set value(v) { this._el._store(this._attr, String(v)); },
    item(i) { least(1, "item", arguments.length); return this._get()[whole(i)] ?? null; },
    contains(t) { least(1, "contains", arguments.length); return this._get().includes(String(t)); },
    add(...ts) { ts = ts.map(token); const l = this._get(); for (const t of ts) if (!l.includes(t)) l.push(t); this._set(l); },
    remove(...ts) { ts = ts.map(token); this._set(this._get().filter((t) => !ts.includes(t))); },
    toggle(t, force) {
      least(1, "toggle", arguments.length);
      t = token(t);
      const l = this._get();
      if (l.includes(t)) { if (force === undefined || !force) { this._set(l.filter((x) => x !== t)); return false; } return true; }
      if (force === undefined || force) { l.push(t); this._set(l); return true; }
      return false;
    },
    replace(a, b) {
      least(2, "replace", arguments.length);
      a = String(a); b = String(b);
      if (a === "" || b === "") fail("SyntaxError", "An empty word");
      token(a); token(b);
      const l = this._get(), i = l.indexOf(a);
      if (i < 0) return false;
      l[i] = b;
      this._set([...new Set(l)]);
      return true;
    },
  });
  // Its words are its members, too: `list[0]`. As many as anybody asks for.
  for (let i = 0; i < 64; i++) Object.defineProperty(DOMTokenList.prototype, i, { get() { return this._get()[i]; }, configurable: true });
  {
    const plain = Object.getOwnPropertyDescriptor(Element.prototype, "classList").get, lists = new WeakMap();
    Object.defineProperty(Element.prototype, "classList", {
      get() { let l = lists.get(this); if (!l) lists.set(this, (l = plain.call(this))); return l; },
      set(v) { this._store("class", String(v)); }, configurable: true, enumerable: true,
    });
  }

  // ---------------------------------------------------------- making nodes
  const doctypes = new Map();
  Object.defineProperty(DocumentType.prototype, "_said", { get() {
    let d = doctypes.get(this[ID]);
    if (!d) {
      const m = /^\s*(\S*)\s*(?:(public|system)\s*("[^"]*"|'[^']*')?\s*("[^"]*"|'[^']*')?)?/i.exec(nat.doctype(this[ID]) || "html"), bare = (s) => (s ? s.slice(1, -1) : "");
      const system = /^system$/i.test(m[2] || "");
      doctypes.set(this[ID], (d = { name: m[1], publicId: system ? "" : bare(m[3]), systemId: bare(system ? m[3] : m[4]) }));
    }
    return d;
  }, configurable: true });
  define(DocumentType, {
    get name() { return this._said.name; }, get nodeName() { return this._said.name; }, get publicId() { return this._said.publicId; }, get systemId() { return this._said.systemId; },
    get nodeValue() { return null; }, set nodeValue(v) {}, get textContent() { return null; }, set textContent(v) {}, get nodeType() { return 10; },
  });
  const makeDoctype = (name, publicId, systemId, doc) => {
    const id = nat.create("!doctype " + name + (publicId ? ` public "${publicId}"` : systemId ? " system" : "") + (systemId ? ` "${systemId}"` : ""));
    doctypes.set(id, { name, publicId, systemId });
    const n = new DocumentType(id);
    wrappers.set(id, n);
    belongs(n, doc);
    return n;
  };
  // Whose a node is while it isn't in any document.
  const owners = new WeakMap();
  let strangers = 0;
  const topOf = (n) => { let i = n[ID]; for (let p; (p = nat.parent(i)) >= 0;) i = p; return i; };
  const plainOwner = Object.getOwnPropertyDescriptor(Node.prototype, "ownerDocument").get;
  Object.defineProperty(Node.prototype, "ownerDocument", { get() {
    if (this instanceof Document) return null;
    if (!strangers && !page.others() && !page.stocked()) return page.document;
    const top = nat.top(this[ID]);
    if (top === 0) return page.document;
    if (page.stocked() && nat.shadow("stock", top)) return page.inert();
    if (nat.nodeType(top) === 9) return wrap(top);
    const host = page.hostIn(top);
    if (host) return host.ownerDocument;
    for (let n = this; n; n = n.parentNode) { const d = owners.get(n); if (d) return d; }
    return plainOwner.call(this);
  }, configurable: true, enumerable: true });
  const belongs = (n, doc) => { if (doc !== page.document) { owners.set(n, doc); strangers++; } else if (strangers) owners.delete(n); return n; };
  define(Document, {
    createElement(t) {
      least(1, "createElement", arguments.length);
      t = String(t);
      if (!isElementName(t)) fail("InvalidCharacterError", `"${t}" is not a name`);
      const type = kinds.get(this[ID]), xml = type && type !== "text/html";
      const id = nat.create(xml ? t : t.toLowerCase());
      if (xml) { if (t !== t.toLowerCase()) xmlNames.set(id, t); if (type !== "application/xhtml+xml") namespaces.set(id, null); else namespaces.set(id, HTML); }
      return belongs(wrap(id), this);
    },
    createElementNS(ns, name) {
      least(2, "createElementNS", arguments.length);
      const q = qualified(ns, name, false), id = nat.create(q.local);
      if (q.ns !== HTML) { namespaces.set(id, q.ns); if (q.ns === SVG || q.ns === MATH) nat.space(id, q.ns === SVG ? 1 : 2); }
      if (q.name !== q.local.toLowerCase()) { xmlNames.set(id, q.name); namespaces.set(id, q.ns); }
      return belongs(wrap(id), this);
    },
    createTextNode(t) { least(1, "createTextNode", arguments.length); return belongs(wrap(nat.createText(String(t), false)), this); },
    createComment(t) { least(1, "createComment", arguments.length); return belongs(wrap(nat.createText(String(t), true)), this); },
    createDocumentFragment() { return belongs(new DocumentFragment(), this); },
    createCDATASection(t) {
      if (!isXmlDoc(this)) fail("NotSupportedError", "An HTML document has no such sections");
      t = String(t);
      if (t.includes("]]>")) fail("InvalidCharacterError", "The text has the end of a section in it");
      return belongs(new CDATASection(ID, t), this);
    },
    createProcessingInstruction(target, data) {
      target = String(target); data = String(data);
      if (!NAME.test(target)) fail("InvalidCharacterError", `"${target}" is not a name`);
      if (data.includes("?>")) fail("InvalidCharacterError", "The text has the end of an instruction in it");
      return belongs(instruction(target, data), this);
    },
    createAttribute(n) {
      n = String(n);
      if (!isAttributeName(n)) fail("InvalidCharacterError", `"${n}" is not a name`);
      const a = new Attr(isXmlDoc(this) ? n : n.toLowerCase(), null);
      a._doc = this;
      return a;
    },
    createAttributeNS(ns, n) { const q = qualified(ns, n, true), a = new Attr(q.name, null); Object.assign(a, { localName: q.local, prefix: q.prefix, namespaceURI: q.ns, _doc: this }); return a; },
    importNode(n, deep) {
      if (!page.isAbroad(n)) { if (!(n instanceof Node) && !(n instanceof Attr)) throw new TypeError("The value is not a node"); if (n instanceof Document) fail("NotSupportedError", "A document can't be brought into another"); const c = n instanceof Attr ? n.cloneNode() : cloneNode.call(n, !!deep); if (c instanceof Attr) c._doc = this; else belongs(c, this); return c; }
      return plainImport.call(this, n, deep);
    },
    adoptNode(n) {
      if (page.isAbroad(n)) return plainAdopt.call(this, n);
      if (n instanceof Document) fail("NotSupportedError", "A document can't be brought into another");
      if (n instanceof C.ShadowRoot) fail("HierarchyRequestError", "A shadow root stays with its element");
      if (n instanceof Attr) { if (n._el) n._el.removeAttributeNode(n); n._doc = this; return n; }
      if (n.parentNode) n.remove();
      return belongs(n, this);
    },
    getElementsByTagName(t) { return byTagName(this, t); }, getElementsByTagNameNS(ns, t) { return byTagNS(this, ns, t); }, getElementsByClassName(c) { return byClass(this, c); },
    get nodeValue() { return null; }, set nodeValue(v) {}, get textContent() { return null; }, set textContent(v) {}, get nodeName() { return "#document"; },
    get contentType() { return kinds.get(this[ID]) || (this[ID] === 0 && nat.env("xhtml") ? "application/xhtml+xml" : "text/html"); },
    get URL() { return this[ID] === 0 ? page.address() : urls.get(this) || "about:blank"; }, get documentURI() { return this.URL; },
    get compatMode() { return nat.env("quirks") && this[ID] === 0 ? "BackCompat" : "CSS1Compat"; },
  });
  const urls = new WeakMap();
  Object.defineProperty(Document.prototype, Symbol.toStringTag, { get() { return isXmlDoc(this) ? "XMLDocument" : "HTMLDocument"; }, configurable: true });
  const plainImport = page.plain.importNode, plainAdopt = page.plain.adoptNode;
  const implementation = page.document.implementation;
  Object.assign(implementation, {
    createDocumentType(name, publicId, systemId) {
      least(3, "createDocumentType", arguments.length);
      name = String(name);
      if (!isDoctypeName(name)) fail("InvalidCharacterError", `"${name}" is not a name`);
      return makeDoctype(name, String(publicId), String(systemId), page.document);
    },
    createDocument(ns, name, doctype) {
      least(2, "createDocument", arguments.length);
      if (doctype !== undefined && doctype !== null && !(doctype instanceof DocumentType)) throw new TypeError("The value is not a doctype");
      ns = ns === "" || ns === undefined ? null : ns;
      name = name === null ? "" : String(name);
      const q = name ? qualified(ns, name, false) : null;
      const d = page.newDocument(ns === HTML ? "application/xhtml+xml" : ns === SVG ? "image/svg+xml" : "application/xml");
      const el = q && d.createElementNS(q.ns, q.name);
      if (doctype) d.appendChild(doctype);
      if (el) d.appendChild(el);
      return d;
    },
  });

  // ------------------------------------------------------------ namespaces
  define(Element, {
    get prefix() { const n = xmlNames.get(this[ID]); return n && n.includes(":") ? n.slice(0, n.indexOf(":")) : null; },
    get localName() { const n = xmlNames.get(this[ID]); return n ? n.slice(n.indexOf(":") + 1) : svgLocal(this) || nat.tag(this[ID]); },
    get tagName() {
      const id = this[ID], n = xmlNames.get(id);
      const name = n || svgLocal(this) || nat.tag(id) || "";
      return isHtml(this) ? name.toUpperCase() : name;
    },
    get nodeValue() { return null; }, set nodeValue(v) {},
    getElementsByTagName(t) { return byTagName(this, t); }, getElementsByTagNameNS(ns, t) { return byTagNS(this, ns, t); }, getElementsByClassName(c) { return byClass(this, c); },
    insertAdjacentElement(where, el) {
      if (!(el instanceof Element)) throw new TypeError("The value is not an element");
      return adjacent(this, where, el);
    },
    insertAdjacentText(where, t) { adjacent(this, where, this.ownerDocument.createTextNode(String(t))); },
  });
  function adjacent(el, where, n) {
    switch (String(where).toLowerCase()) {
      case "beforebegin": if (!el.parentNode) return null; el.parentNode.insertBefore(n, el); return n;
      case "afterbegin": el.insertBefore(n, el.firstChild); return n;
      case "beforeend": el.appendChild(n); return n;
      case "afterend": if (!el.parentNode) return null; el.parentNode.insertBefore(n, el.nextSibling); return n;
    }
    fail("SyntaxError", `"${where}" is not a place`);
  }
  const svgLocal = (el) => (el.namespaceURI === SVG ? svgNames.get(nat.tag(el[ID])) : undefined);
  const elementsBelow = (root) => nat.qsa(root[ID], "*").map(wrap);
  const kept = [new WeakMap(), new WeakMap(), new WeakMap()];
  const once = (kind, node, key, make) => { let m = kept[kind].get(node); if (!m) kept[kind].set(node, (m = new Map())); let l = m.get(key); if (!l) m.set(key, (l = make())); return l; };
  const collection = (items) => live(new C.HTMLCollection(), items);
  function byTagName(root, t) {
    t = String(t);
    return once(0, root, t, () => {
      if (t === "*") return collection(() => elementsBelow(root));
      const small = t.toLowerCase();
      // Nearly always only the name counts.
      if (!t.includes(":") && t === small) return collection(() => nat.qsa(root[ID], page.cssIdent(t)).map(wrap).filter((e) => (xmlNames.size && xmlNames.has(e[ID]) ? xmlNames.get(e[ID]) === t : true)));
      return collection(() => elementsBelow(root).filter((e) => (isHtml(e) ? (xmlNames.get(e[ID]) || nat.tag(e[ID])) === small : (xmlNames.get(e[ID]) || e.localName) === t)));
    });
  }
  function byTagNS(root, ns, t) {
    ns = ns === "" ? null : ns === null ? null : String(ns);
    t = String(t);
    return once(1, root, ns + " " + t, () => collection(() => elementsBelow(root).filter((e) => (t === "*" || e.localName === t) && (ns === "*" || e.namespaceURI === ns))));
  }
  function byClass(root, c) {
    const words = [...new Set(String(c).split(SPACE).filter(Boolean))], s = words.map((w) => "." + page.cssIdent(w)).join("");
    return once(2, root, s, () => collection(() => (s ? nat.qsa(root[ID], s).map(wrap) : [])));
  }
  const around = (n) => (n instanceof Document ? n.documentElement : n instanceof Element ? n : n instanceof DocumentType || n instanceof DocumentFragment ? null : n.parentElement);
  const declared = (e, prefix) => { const v = nat.getAttr(e[ID], prefix === null ? "xmlns" : "xmlns:" + prefix.toLowerCase()); return v; };
  define(Node, {
    lookupNamespaceURI(prefix) {
      prefix = prefix === "" || prefix === undefined ? null : prefix;
      if (prefix === "xml" && around(this)) return XML;
      if (prefix === "xmlns" && around(this)) return XMLNS;
      for (let e = around(this); e; e = e.parentElement) {
        if (e.namespaceURI !== null && e.prefix === prefix) return e.namespaceURI;
        const v = isHtml(e) && !special.has(e[ID]) ? null : declared(e, prefix);
        if (v !== null) return v || null;
      }
      return null;
    },
    lookupPrefix(ns) {
      if (ns === null || ns === "") return null;
      for (let e = around(this); e; e = e.parentElement) {
        if (e.namespaceURI === ns && e.prefix !== null) return e.prefix;
        for (const k of nat.attrNames(e[ID])) if (k.startsWith("xmlns:") && nat.getAttr(e[ID], k) === ns) return infoOf(e[ID], k)?.local || k.slice(6);
      }
      return null;
    },
    isDefaultNamespace(ns) { return this.lookupNamespaceURI(null) === (ns === "" || ns === undefined ? null : ns); },
  });

  // --------------------------------------------------------- the tree's laws
  const isText = (n) => n.nodeType === 3 || n.nodeType === 4;
  const HOLDS = new Set([1, 9, 11]);
  function allowed(parent, n, child, replacing) {
    if (!HOLDS.has(parent.nodeType)) fail("HierarchyRequestError", "This kind of node has no children");
    if (!page.isAbroad(n)) {
      if (page.plain.contains.call(n, parent) || page.holds(n, parent)) fail("HierarchyRequestError", "The node would be inside itself");
    }
    if (child !== null && nat.parent(child[ID]) !== parent[ID]) fail("NotFoundError", "The place is not in this node");
    const t = n.nodeType, inDoc = parent.nodeType === 9;
    if (t === 9 || n instanceof Attr || n instanceof C.ShadowRoot) fail("HierarchyRequestError", "This kind of node can't be a child");
    if ((isText(n) && inDoc) || (t === 10 && !inDoc)) fail("HierarchyRequestError", "This kind of node can't be here");
    if (!inDoc) return;
    const kids = nat.children(parent[ID]).map(wrap), others = replacing ? kids.filter((k) => k !== child) : kids;
    const at = child === null ? kids.length : kids.indexOf(child), later = kids.slice(replacing ? at + 1 : at);
    const element = (l) => l.some((k) => k.nodeType === 1), doctype = (l) => l.some((k) => k.nodeType === 10);
    const no = () => fail("HierarchyRequestError", "A document has one element, after its doctype");
    if (t === 11) {
      const own = nat.children(n[ID]).map(wrap), count = own.filter((k) => k.nodeType === 1).length;
      if (count > 1 || own.some(isText)) no();
      if (count === 1 && (element(others) || doctype(later) || (!replacing && child?.nodeType === 10))) no();
    } else if (t === 1) { if (element(others) || doctype(later) || (!replacing && child?.nodeType === 10)) no(); } else if (t === 10) { if (doctype(others) || element(kids.slice(0, at)) || (!replacing && child === null && element(kids))) no(); }
  }
  const isNode = (n) => n instanceof Node || n instanceof Attr || page.isAbroad(n);
  const plain = { insertBefore: Node.prototype.insertBefore, removeChild: Node.prototype.removeChild, remove: Node.prototype.remove };
  // What is taken out of a document still belongs to it.
  const takeOut = (n, take) => { const d = strangers || page.others() || page.stocked() ? n.ownerDocument : page.document; take(); if (d && d !== page.document) belongs(n, d); };
  const next = (n) => wrap(nat.near(n[ID], 2));
  const settle = (n) => { if (n instanceof Node) owners.delete(n); };
  // Most insertions are of a new element into an element.
  const simple = (parent, n) => parent instanceof Element && n instanceof Element && nat.near(n[ID], 0) < 0 && n !== parent;
  define(Node, {
    insertBefore(n, child) {
      least(2, "insertBefore", arguments.length);
      if (!isNode(n) || (child !== null && child !== undefined && !(child instanceof Node))) throw new TypeError("The value is not a node");
      child = child ?? null;
      if (!(child === null && simple(this, n))) allowed(this, n, child, false);
      if (child === n) child = next(n);
      const was = strangers > 0 || page.others() || page.stocked() ? n.ownerDocument : null, now = was && this.ownerDocument;
      const foreign = was !== now;
      const r = plain.insertBefore.call(this, n, child);
      if (foreign) { settle(n); page.adopted(n, was, now); }
      return r;
    },
    appendChild(n) {
      least(1, "appendChild", arguments.length);
      return insertBefore.call(this, n, null);
    },
    replaceChild(n, child) {
      least(2, "replaceChild", arguments.length);
      if (!isNode(n) || !(child instanceof Node)) throw new TypeError("The value is not a node");
      allowed(this, n, child, true);
      let after = next(child);
      if (after === n) after = next(n);
      if (child !== n) takeOut(child, () => plain.removeChild.call(this, child));
      plain.insertBefore.call(this, n, after);
      return child;
    },
    removeChild(n) {
      least(1, "removeChild", arguments.length);
      if (!(n instanceof Node)) throw new TypeError("The value is not a node");
      if (nat.parent(n[ID]) !== this[ID]) fail("NotFoundError", "The node to be removed is not a child of this node");
      takeOut(n, () => plain.removeChild.call(this, n));
      return n;
    },
    remove() { takeOut(this, () => plain.remove.call(this)); },
    isEqualNode(o) {
      if (o === undefined) throw new TypeError("isEqualNode: a node is needed");
      if (o === null) return false;
      if (o === this) return true;
      const t = this.nodeType;
      if (t !== o.nodeType) return false;
      if (t === 10) return this.name === o.name && this.publicId === o.publicId && this.systemId === o.systemId;
      if (t === 7) return this.target === o.target && this.data === o.data;
      if (t === 3 || t === 8 || t === 4) return this.data === o.data;
      if (t === 1) {
        if (this.namespaceURI !== o.namespaceURI || this.prefix !== o.prefix || this.localName !== o.localName) return false;
        const a = [...this.attributes], b = [...o.attributes];
        if (a.length !== b.length || !a.every((x) => b.some((y) => x.isEqualNode(y)))) return false;
      }
      const a = this.childNodes, b = o.childNodes;
      if (a.length !== b.length) return false;
      for (let i = 0; i < a.length; i++) if (!a[i].isEqualNode(b[i])) return false;
      return true;
    },
    compareDocumentPosition(o) {
      if (!isNode(o)) throw new TypeError("The value is not a node");
      if (o === this) return 0;
      if (page.isAbroad(o)) return 37;
      if (o instanceof Attr) { const e = o._el; if (!e) return 35; if (e === this) return 20; const r = this.compareDocumentPosition(e); return r & 1 ? r : r & 8 ? 2 : r; }
      const path = (n) => { const p = []; for (let i = n[ID]; i >= 0; i = nat.parent(i)) p.unshift(i); return p; };
      const a = path(this), b = path(o);
      // In different trees; which comes first is all the same, but always so.
      if (a[0] !== b[0]) return a[0] < b[0] ? 37 : 35;
      let i = 0;
      while (i < a.length && i < b.length && a[i] === b[i]) i++;
      if (i === a.length) return 20;
      if (i === b.length) return 10;
      const kids = nat.children(a[i - 1]);
      return kids.indexOf(a[i]) < kids.indexOf(b[i]) ? 4 : 2;
    },
    cloneNode(deep) {
      const c = plainClone.call(this, deep);
      copyNames(this, c, !!deep);
      const d = this.ownerDocument;
      if (d && d !== page.document) belongs(c, d);
      return c;
    },
    contains(n) { if (n === undefined) throw new TypeError("contains: a node is needed"); if (n instanceof Attr) return false; return plainContains.call(this, n); },
    normalize() {
      for (let c = this.firstChild; c;) {
        const next = c.nextSibling;
        if (c.nodeType !== 3) { c.normalize?.(); c = next; continue; }
        if (c.data === "") { c.remove(); c = next; continue; }
        for (let n = next; n && n.nodeType === 3; n = c.nextSibling) { const at = c.length; c.appendData(n.data); if (changed.join) changed.join(c, n, at); n.remove(); }
        c = c.nextSibling;
      }
    },
  });
  const { insertBefore, cloneNode } = Node.prototype;
  const plainClone = page.plain.cloneNode, plainContains = page.plain.contains;
  // What isn't in the tree itself but goes with its nodes.
  function copyNames(a, b, deep) {
    const from = a[ID], to = b[ID];
    if (a.nodeType === 10) { doctypes.set(to, { ...a._said }); return; }
    if (xmlNames.has(from)) xmlNames.set(to, xmlNames.get(from));
    if (namespaces.has(from)) namespaces.set(to, namespaces.get(from));
    if (special.has(from)) special.set(to, new Map(special.get(from)));
    if (targets.has(from)) { targets.set(to, targets.get(from)); const n = new ProcessingInstruction(to); wrappers.set(to, n); }
    if (!deep || !(xmlNames.size || namespaces.size || special.size || targets.size)) return;
    const x = nat.children(from), y = nat.children(to);
    for (let i = 0; i < x.length && i < y.length; i++) if (nat.nodeType(x[i]) === 1 || targets.has(x[i])) copyNames(wrap(x[i]), wrap(y[i]), true);
  }
  // The clone of a processing instruction is one, too.
  define(ProcessingInstruction, { cloneNode() { return belongs(instruction(this.target, this.data), this.ownerDocument); } });
  define(CDATASection, { cloneNode() { return belongs(new CDATASection(ID, this.data), this.ownerDocument); } });
  define(Document, { cloneNode(deep) {
    const d = page.newDocument(kinds.get(this[ID]) || "text/html");
    for (const c of [...d.childNodes]) c.remove();
    if (deep) for (const c of this.childNodes) d.appendChild(d.importNode(c, true));
    urls.set(d, this.URL);
    return d;
  } });

  // ------------------------------------------------------------ as XML
  const escaped = (s) => s.replace(/[&<>\u00a0]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", "\u00a0": "&#xa0;" })[c]);
  const quoted = (s) => s.replace(/[&<>"\t\n\r]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "\t": "&#x9;", "\n": "&#xA;", "\r": "&#xD;" })[c]);
  const VOID = /^(area|base|basefont|bgsound|br|col|embed|frame|hr|img|input|keygen|link|menuitem|meta|param|source|track|wbr)$/;
  function serialize(n, ns = null, known = new Map([["xml", XML]]), count = { n: 1 }) {
    const kids = (m, inner, k) => { let t = ""; for (const c of m.childNodes) t += serialize(c, inner, k, count); return t; };
    switch (n.nodeType) {
      case 2: return n.value;
      case 3: return escaped(n.data);
      case 4: return `<![CDATA[${n.data}]]>`;
      case 7: return `<?${n.target} ${n.data}?>`;
      case 8: return `<!--${n.data}-->`;
      case 9: case 11: return kids(n, ns, known);
      case 10: return `<!DOCTYPE ${n.name}${n.publicId ? ` PUBLIC "${n.publicId}"` : n.systemId ? " SYSTEM" : ""}${n.systemId ? ` "${n.systemId}"` : ""}>`;
    }
    const own = n.namespaceURI, all = [...n.attributes];
    known = new Map(known);
    let given;
    for (const a of all) if (a.namespaceURI === XMLNS || /^xmlns(:|$)/.test(a.name)) { if (a.prefix === null || a.name === "xmlns") given = a.value || null; else known.set(a.localName, a.value); }
    const prefixFor = (uri, wish) => { if (wish && known.get(wish) === uri) return wish; let found = null; for (const [p, u] of known) if (u === uri) found = p; return found; };
    let name = n.localName, extra = "", inner = ns, skipDefault = false;
    if (own === ns && (given === undefined || given === own)) {
      if (given !== undefined) skipDefault = own === ns;
      name = own === XML ? "xml:" + name : name;
      if (given === undefined && n.prefix !== null && known.get(n.prefix) === own && own !== null) name = n.prefix + ":" + n.localName;
    } else {
      const p = n.prefix === "xmlns" ? "xmlns" : own === null ? null : prefixFor(own, n.prefix);
      if (p !== null && !(given !== undefined && given === own && n.prefix === null)) { name = p + ":" + name; if (given !== undefined && given !== XML) inner = given; } else if (n.prefix !== null && own !== null) { let q = n.prefix; if (known.has(q)) { q = "ns" + count.n++; } known.set(q, own); name = q + ":" + name; extra = ` xmlns:${q}="${quoted(own)}"`; if (given !== undefined) inner = given; } else if (given === undefined || given !== own) { skipDefault = given !== undefined; inner = own; extra = ` xmlns="${quoted(own ?? "")}"`; } else inner = own;
    }
    let t = "<" + name + extra;
    for (const a of all) {
      if (a.name === "xmlns" && skipDefault) continue;
      let p = null;
      if (a.namespaceURI === XMLNS) p = a.name === "xmlns" ? null : "xmlns";
      else if (a.namespaceURI !== null) { p = a.namespaceURI === XML ? "xml" : prefixFor(a.namespaceURI, a.prefix); if (p === null) { p = a.prefix !== null && !known.has(a.prefix) ? a.prefix : "ns" + count.n++; known.set(p, a.namespaceURI); t += ` xmlns:${p}="${quoted(a.namespaceURI)}"`; } }
      else if (a.name.includes(":")) { t += ` ${a.name}="${quoted(a.value)}"`; continue; }
      t += ` ${p === null ? "" : p + ":"}${a.localName}="${quoted(a.value)}"`;
    }
    const from = n instanceof C.HTMLTemplateElement ? n.content : n;
    if (!from.firstChild) return own === HTML ? (VOID.test(n.localName) ? t + " />" : `${t}></${name}>`) : t + "/>";
    return `${t}>${kids(from, inner, known)}</${name}>`;
  }

  // ------------------------------------------------------------ iterators
  const FILTERS = { SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32, SHOW_CDATA_SECTION: 8, SHOW_PROCESSING_INSTRUCTION: 64, SHOW_DOCUMENT_TYPE: 512, SHOW_NOTATION: 2048 };
  for (const [k, v] of Object.entries(FILTERS)) NodeFilter[k] = v;
  const iterators = new Set();
  const inclusiveNext = (n, root) => { if (n.firstChild) return n.firstChild; for (; n && n !== root; n = n.parentNode) if (n.nextSibling) return n.nextSibling; return null; };
  const before = (n, root) => { if (n === root) return null; let p = n.previousSibling; if (!p) return n.parentNode; while (p.lastChild) p = p.lastChild; return p; };
  const judge = (it, n) => {
    if (it._busy) fail("InvalidStateError", "The filter uses the iterator it is asked by");
    if (!((it.whatToShow >>> (n.nodeType - 1)) & 1)) return 3;
    const f = it.filter;
    if (!f) return 1;
    it._busy = true;
    try { if (typeof f === "function") return f(n); const g = f.acceptNode; if (typeof g !== "function") throw new TypeError("The filter has no acceptNode"); return g.call(f, n); } finally { it._busy = false; }
  };
  class NodeIterator {
    constructor(k, root, show, filter) {
      if (k !== ID) throw new TypeError("Illegal constructor");
      const s = { root, show, filter, node: root, before: true };
      Object.defineProperty(this, "_s", { value: s });
      Object.defineProperty(this, "_busy", { value: false, writable: true });
      iterators.add(new WeakRef(this));
    }
    get root() { return this._s.root; } get whatToShow() { return this._s.show; } get filter() { return this._s.filter; }
    get referenceNode() { return this._s.node; } get pointerBeforeReferenceNode() { return this._s.before; }
    _go(next) {
      const s = this._s;
      let { node, before: first } = s;
      for (;;) {
        if (next) { if (!first) { node = inclusiveNext(node, s.root); if (!node) return null; } else first = false; }
        else if (first) { node = before(node, s.root); if (!node) return null; } else first = true;
        if (judge(this, node) === 1) { s.node = node; s.before = first; return node; }
      }
    }
    nextNode() { return this._go(true); }
    previousNode() { return this._go(false); }
    detach() {}
    get [Symbol.toStringTag]() { return "NodeIterator"; }
  }
  // When what an iterator stands on goes, it steps aside first.
  const leaving = (n) => {
    for (const r of iterators) {
      const it = r.deref();
      if (!it) { iterators.delete(r); continue; }
      const s = it._s;
      if (n === s.root || !n.contains(s.node) || !s.root.contains(n)) continue;
      if (s.before) {
        let next = n;
        while (next && next !== s.root && !next.nextSibling) next = next.parentNode;
        next = next && next !== s.root ? next.nextSibling : null;
        if (next) { s.node = next; continue; }
        s.before = false;
      }
      s.node = before(n, s.root) || n.parentNode;
    }
  };
  const TreeWalker = C.TreeWalker;
  const needsRoot = (r) => { if (!(r instanceof Node)) throw new TypeError("The root is not a node"); return r; };
  const shows = (s) => (s === undefined ? 0xffffffff : whole(s));
  define(TreeWalker, { _test(n) { return judge(this, n); } });
  define(Document, {
    createNodeIterator(root, show, filter) { return new NodeIterator(ID, needsRoot(root), shows(show), filter ?? null); },
    createTreeWalker(root, show, filter) { const w = new TreeWalker(needsRoot(root), shows(show), filter ?? null); Object.defineProperty(w, "_busy", { value: false, writable: true }); return w; },
  });
  {
    // Nodes leave in a few ways; all of them end here.
    const { removeChild } = plain, remove = Node.prototype.remove;
    plain.removeChild = function (n) { if (iterators.size) leaving(n); return removeChild.call(this, n); };
    define(Node, { remove() { if (iterators.size && this.parentNode) leaving(this); remove.call(this); } });
  }

  // ------------------------------------------- attributes that are properties
  const get = (e, a) => nat.getAttr(e[ID], a);
  const prop = (cls, name, getter, setter) => Object.defineProperty(cls.prototype, name, { get: getter, set: setter, enumerable: true, configurable: true });
  const whole32 = (v) => { const m = /^[\t\n\f\r ]*([+-]?\d+)/.exec(v ?? ""); if (!m) return null; const n = Number(m[1]); return n < -2147483648 || n > 2147483647 ? null : n + 0; };
  const reflectors = {
    string: (a) => [function () { return get(this, a) ?? ""; }, function (v) { this._store(a, String(v)); }],
    // An address, made whole.
    url: (a) => [function () { const v = get(this, a); if (v === null) return ""; try { return new page.URL(v, baseOf(this)).href; } catch (e) { return v; } }, function (v) { this._store(a, String(v)); }],
    bool: (a) => [function () { return get(this, a) !== null; }, function (v) { if (v) this._store(a, ""); else this.removeAttribute(a); }],
    long: (a, usual = 0) => [function () { return whole32(get(this, a)) ?? usual; }, function (v) { this._store(a, String(v | 0)); }],
    // Not below zero, and nothing else can be set.
    limited: (a, usual = -1) => [function () { const n = whole32(get(this, a)); return n === null || n < 0 ? usual : n; }, function (v) { v |= 0; if (v < 0) fail("IndexSizeError", `${a} can't be negative`); this._store(a, String(v)); }],
    size: (a, usual = 0) => [function () { const n = whole32(get(this, a)); return n === null || n < 0 ? usual : n; }, function (v) { v = whole(v); this._store(a, String(v > 2147483647 ? usual : v)); }],
    // Above zero, and else what is usual.
    positive: (a, usual = 1) => [function () { const n = whole32(get(this, a)); return n === null || n < 1 ? usual : n; }, function (v) { v = whole(v); this._store(a, String(v < 1 || v > 2147483647 ? usual : v)); }],
    strict: (a, usual = 1) => [function () { const n = whole32(get(this, a)); return n === null || n < 1 ? usual : n; }, function (v) { v = whole(v); if (v === 0) fail("IndexSizeError", `${a} can't be 0`); this._store(a, String(v > 2147483647 ? usual : v)); }],
    clamped: (a, usual, low, high) => [function () { const m = /^[\t\n\f\r ]*(\+?\d+)/.exec(get(this, a) ?? ""); if (!m) return usual; return Math.min(high, Math.max(low, Number(m[1]))); }, function (v) { v = whole(v); this._store(a, String(v > 2147483647 ? usual : v)); }],
    // One of a few words: what counts when it is missing, and when it isn't one.
    word: (a, words, missing = "", wrong = missing) => { const l = words.split(" "); return [function () { const v = get(this, a); if (v === null) return missing; const w = v.toLowerCase(); return l.includes(w) ? w : v === "" && l.includes("''") ? "" : wrong; }, function (v) { this._store(a, String(v)); }]; },
    // The same, and `null` when missing.
    maybeWord: (a, words, wrong) => { const l = words.split(" "); return [function () { const v = get(this, a); if (v === null) return null; const w = v.toLowerCase(); return l.includes(w) ? w : wrong; }, function (v) { if (v === null) this.removeAttribute(a); else this._store(a, String(v)); }]; },
    // `null` is nothing: old colours.
    legacy: (a) => [function () { return get(this, a) ?? ""; }, function (v) { this._store(a, v === null ? "" : String(v)); }],
    maybe: (a) => [function () { return get(this, a); }, function (v) { if (v === null || v === undefined) this.removeAttribute(a); else this._store(a, String(v)); }],
  };
  const baseOf = (el) => { const d = el.ownerDocument; return d && d !== page.document ? d.baseURI : baseURL(); };
  define(Node, { get baseURI() {
    const d = this instanceof Document ? this : this.ownerDocument;
    if (!d || d === page.document) return baseURL();
    const b = d.querySelector("base[href]");
    try { return b ? new page.URL(get(b, "href"), d.URL === "about:blank" ? baseURL() : d.URL).href : d.URL; } catch (e) { return d.URL; }
  } });
  const REFERRER = "'' no-referrer no-referrer-when-downgrade same-origin origin strict-origin origin-when-cross-origin strict-origin-when-cross-origin unsafe-url";
  const kind = (k, ...more) => (a) => reflectors[k](a, ...more);
  const S = kind("string"), U = kind("url"), B = kind("bool"), L = kind("long"), N = kind("size"), LEG = kind("legacy");
  const CORS = kind("maybeWord", "anonymous use-credentials", "anonymous"), POLICY = kind("word", REFERRER, ""), LAZY = kind("word", "lazy eager", "eager"), FETCH = kind("word", "high low auto", "auto");
  const ENCTYPE = "application/x-www-form-urlencoded multipart/form-data text/plain", TARGET = S;
  const E = HTMLElement.prototype;
  // These belong to some elements only.
  for (const k of "href src alt name rel media as target placeholder action method type required readOnly multiple open noValidate defaultChecked defaultSelected min max step pattern autocomplete label size rows cols wrap accept content cite enctype sizes srcset scope summary httpEquiv maxLength dateTime allowFullscreen width height colSpan rowSpan htmlFor disabled value".split(" ")) if (Object.hasOwn(E, k)) delete E[k];
  const table = {
    HTMLElement: { title: S, lang: S, dir: kind("word", "ltr rtl auto"), accessKey: S, autofocus: B, inert: B,
      enterKeyHint: kind("word", "enter done go next previous search send"), inputMode: kind("word", "none text tel url email numeric decimal search"), autocapitalize: [function () { const v = (get(this, "autocapitalize") ?? "").toLowerCase(); return get(this, "autocapitalize") === null ? "" : /^(off|none)$/.test(v) ? "none" : /^(words|characters)$/.test(v) ? v : "sentences"; }, function (v) { this._store("autocapitalize", String(v)); }],
      popover: [function () { const v = get(this, "popover"); if (v === null) return null; const w = v.toLowerCase(); return w === "" || w === "auto" ? "auto" : w === "hint" ? "hint" : "manual"; }, function (v) { if (v === null || v === undefined) this.removeAttribute("popover"); else this._store("popover", String(v)); }] },
    HTMLAnchorElement: { target: TARGET, download: S, ping: S, rel: S, hreflang: S, type: S, referrerPolicy: POLICY, coords: S, charset: S, name: S, rev: S, shape: S, attributionSrc: undefined },
    HTMLAreaElement: { alt: S, coords: S, shape: S, target: TARGET, download: S, ping: S, rel: S, referrerPolicy: POLICY, noHref: B },
    HTMLBaseElement: { target: TARGET },
    HTMLBodyElement: { text: LEG, link: LEG, vLink: LEG, aLink: LEG, bgColor: LEG, background: S },
    HTMLBRElement: { clear: S },
    HTMLDataElement: { value: S }, HTMLTimeElement: { dateTime: S },
    HTMLDetailsElement: { open: B, name: S }, HTMLDialogElement: { open: B },
    HTMLDirectoryElement: { compact: B }, HTMLDivElement: { align: S }, HTMLDListElement: { compact: B },
    HTMLEmbedElement: { src: U, type: S, width: S, height: S, align: S, name: S },
    HTMLFieldSetElement: { disabled: B, name: S },
    HTMLFontElement: { color: LEG, face: S, size: S },
    HTMLFormElement: { acceptCharset: ["accept-charset", S], action: [function () { const v = get(this, "action"); if (!v) return this.ownerDocument.URL; try { return new page.URL(v, baseOf(this)).href; } catch (e) { return v; } }, function (v) { this._store("action", String(v)); }], autocomplete: kind("word", "on off", "on"), enctype: kind("word", ENCTYPE, "application/x-www-form-urlencoded"), encoding: ["enctype", kind("word", ENCTYPE, "application/x-www-form-urlencoded")], method: kind("word", "get post dialog", "get"), name: S, noValidate: B, target: TARGET, rel: S },
    HTMLFrameElement: { name: S, scrolling: S, src: U, frameBorder: S, longDesc: U, noResize: B, marginHeight: LEG, marginWidth: LEG },
    HTMLFrameSetElement: { cols: S, rows: S },
    HTMLHeadingElement: { align: S }, HTMLHRElement: { align: S, color: S, noShade: B, size: S, width: S }, HTMLHtmlElement: { version: S },
    HTMLIFrameElement: { src: U, srcdoc: S, name: S, allow: S, allowFullscreen: B, width: S, height: S, referrerPolicy: POLICY, loading: LAZY, align: S, scrolling: S, frameBorder: S, longDesc: U, marginHeight: LEG, marginWidth: LEG },
    HTMLImageElement: { alt: S, src: U, srcset: S, sizes: S, crossOrigin: CORS, useMap: S, isMap: B, referrerPolicy: POLICY, decoding: kind("word", "sync async auto", "auto"), loading: LAZY, fetchPriority: FETCH, name: S, lowsrc: U, align: S, hspace: N, vspace: N, longDesc: U, border: LEG },
    HTMLInputElement: { accept: S, alt: S, autocomplete: undefined, defaultChecked: ["checked", B], dirName: S, disabled: B, formEnctype: kind("word", ENCTYPE, "", "application/x-www-form-urlencoded"), formMethod: kind("word", "get post dialog", "", "get"), formNoValidate: B, formTarget: S, max: S, maxLength: kind("limited"), min: S, minLength: kind("limited"), multiple: B, name: S, pattern: S, placeholder: S, readOnly: B, required: B, size: kind("strict", 20), src: U, step: S, align: S, useMap: S },
    HTMLButtonElement: { disabled: B, formEnctype: kind("word", ENCTYPE, "", "application/x-www-form-urlencoded"), formMethod: kind("word", "get post dialog", "", "get"), formNoValidate: B, formTarget: S, name: S, value: S },
    HTMLTextAreaElement: { cols: kind("positive", 20), dirName: S, disabled: B, maxLength: kind("limited"), minLength: kind("limited"), name: S, placeholder: S, readOnly: B, required: B, rows: kind("positive", 2), wrap: S },
    HTMLSelectElement: { disabled: B, multiple: B, name: S, required: B, size: N },
    HTMLOptGroupElement: { disabled: B, label: S },
    HTMLOptionElement: { disabled: B, defaultSelected: ["selected", B], label: [function () { return get(this, "label") ?? this.text; }, function (v) { this._store("label", String(v)); }] },
    HTMLOutputElement: { name: S },
    HTMLLabelElement: { htmlFor: ["for", S] }, HTMLLegendElement: { align: S }, HTMLLIElement: { value: L, type: S },
    HTMLLinkElement: { href: U, crossOrigin: CORS, rel: S, as: kind("word", "fetch audio audioworklet document embed font frame iframe image json manifest object paintworklet report script serviceworker sharedworker style text track video worker xslt"), media: S, integrity: S, hreflang: S, type: S, sizes: S, imageSrcset: S, imageSizes: S, referrerPolicy: POLICY, disabled: B, charset: S, rev: S, target: S, fetchPriority: FETCH, blocking: S },
    HTMLMapElement: { name: S }, HTMLMenuElement: { compact: B },
    HTMLMarqueeElement: { behavior: kind("word", "scroll slide alternate", "scroll"), bgColor: S, direction: kind("word", "up right down left", "left"), height: S, hspace: N, scrollAmount: kind("size", 6), scrollDelay: kind("size", 85), trueSpeed: B, vspace: N, width: S },
    HTMLMediaElement: { src: U, crossOrigin: CORS, preload: kind("word", "none metadata auto", "metadata", "metadata"), autoplay: B, loop: B, controls: B, defaultMuted: ["muted", B] },
    HTMLVideoElement: { width: N, height: N, poster: U, playsInline: B },
    HTMLMetaElement: { name: S, httpEquiv: ["http-equiv", S], content: S, media: S, scheme: S },
    HTMLModElement: { cite: U, dateTime: S },
    HTMLObjectElement: { data: U, type: S, name: S, width: S, height: S, align: S, archive: S, code: S, declare: B, hspace: N, standby: S, vspace: N, codeBase: U, codeType: S, useMap: S, border: LEG },
    HTMLOListElement: { reversed: B, start: kind("long", 1), type: S, compact: B }, HTMLUListElement: { compact: B, type: S },
    HTMLParagraphElement: { align: S }, HTMLParamElement: { name: S, value: S, type: S, valueType: S }, HTMLPreElement: { width: L }, HTMLQuoteElement: { cite: U },
    HTMLScriptElement: { src: U, type: S, noModule: B, defer: B, crossOrigin: CORS, integrity: S, referrerPolicy: POLICY, charset: S, event: S, htmlFor: ["for", S], fetchPriority: FETCH, blocking: S },
    HTMLSlotElement: { name: S },
    HTMLSourceElement: { src: U, type: S, srcset: S, sizes: S, media: S, width: N, height: N },
    HTMLStyleElement: { media: S, type: S, blocking: S },
    HTMLTableElement: { align: S, border: S, frame: S, rules: S, summary: S, width: S, bgColor: LEG, cellPadding: LEG, cellSpacing: LEG },
    HTMLTableCaptionElement: { align: S }, HTMLTableColElement: { span: kind("clamped", 1, 1, 1000), align: S, ch: ["char", S], chOff: ["charoff", S], vAlign: S, width: S },
    HTMLTableSectionElement: { align: S, ch: ["char", S], chOff: ["charoff", S], vAlign: S }, HTMLTableRowElement: { align: S, ch: ["char", S], chOff: ["charoff", S], vAlign: S, bgColor: LEG },
    HTMLTableCellElement: { colSpan: kind("clamped", 1, 1, 1000), rowSpan: kind("clamped", 1, 0, 65534), headers: S, scope: kind("word", "row col rowgroup colgroup"), abbr: S, align: S, axis: S, height: S, width: S, ch: ["char", S], chOff: ["charoff", S], noWrap: B, vAlign: S, bgColor: LEG },
    HTMLTemplateElement: { shadowRootMode: kind("word", "open closed"), shadowRootDelegatesFocus: B, shadowRootClonable: B, shadowRootSerializable: B },
    HTMLTrackElement: { kind: kind("word", "subtitles captions descriptions chapters metadata", "subtitles", "metadata"), src: U, srclang: S, label: S, default: B },
    HTMLCanvasElement: undefined,
  };
  for (const [name, props] of Object.entries(table)) {
    const cls = name === "HTMLElement" ? HTMLElement : C[name];
    if (!cls || !props) continue;
    for (const [p, how] of Object.entries(props)) {
      if (!how) continue;
      const [a, make] = Array.isArray(how) && typeof how[0] === "string" ? how : [p.toLowerCase(), how];
      const [g, s] = Array.isArray(make) ? make : make(a);
      prop(cls, p, g, s);
    }
  }
  // An input's kinds.
  const TYPES = "hidden text search tel url email password date month week time datetime-local number range color checkbox radio file submit image reset button";
  { const [g, s] = reflectors.word("type", TYPES, "text"); prop(C.HTMLInputElement, "type", g, s); }
  prop(C.HTMLTextAreaElement, "type", () => "textarea", undefined);
  prop(C.HTMLSelectElement, "type", function () { return this.multiple ? "select-multiple" : "select-one"; }, undefined);
  { const [g, s] = reflectors.word("type", "submit reset button", "submit"); prop(C.HTMLButtonElement, "type", g, s); }
  for (const k of ["formAction"]) for (const cls of [C.HTMLInputElement, C.HTMLButtonElement]) prop(cls, k, function () { const v = get(this, "formaction"); if (!v) return this.ownerDocument.URL; try { return new page.URL(v, baseOf(this)).href; } catch (e) { return v; } }, function (v) { this._store("formaction", String(v)); });
  // The base's own address is counted from the page's, not from itself.
  prop(C.HTMLBaseElement, "href", function () { const v = get(this, "href"); try { return new page.URL(v ?? "", this.ownerDocument.URL).href; } catch (e) { return v ?? ""; } }, function (v) { this._store("href", String(v)); });
  prop(HTMLElement, "hidden", function () { const v = get(this, "hidden"); return v === null ? false : v.toLowerCase() === "until-found" ? "until-found" : true; }, function (v) { if (v === "until-found" || (typeof v === "string" && v.toLowerCase() === "until-found")) this._store("hidden", "until-found"); else if (v === null || v === "" || !v || (typeof v === "number" && isNaN(v))) this.removeAttribute("hidden"); else this._store("hidden", ""); });
  prop(HTMLElement, "draggable", function () { const v = (get(this, "draggable") ?? "").toLowerCase(); return v === "true" || (v !== "false" && (this instanceof C.HTMLImageElement || (this instanceof C.HTMLAnchorElement && get(this, "href") !== null))); }, function (v) { this._store("draggable", String(!!v)); });
  prop(HTMLElement, "spellcheck", function () { for (let e = this; e; e = e.parentElement) { const v = get(e, "spellcheck")?.toLowerCase(); if (v === "" || v === "true") return true; if (v === "false") return false; } return true; }, function (v) { this._store("spellcheck", String(!!v)); });
  const FOCUSES = /^(a|area|button|frame|iframe|input|object|select|textarea|summary)$/;
  for (const cls of [HTMLElement, C.SVGElement]) prop(cls, "tabIndex", function () { const n = whole32(get(this, "tabindex")); return n ?? (FOCUSES.test(this.localName) && (!/^(a|area)$/.test(this.localName) || get(this, "href") !== null) && (this.localName !== "summary" || this.parentElement?.localName === "details") ? 0 : -1); }, function (v) { this._store("tabindex", String(v | 0)); });

  return { spaceOf: (el, k) => infoOf(el[ID], k)?.ns ?? null, at: (d, url) => urls.set(d, url), api: { CDATASection, ProcessingInstruction, NodeIterator }, serialize, attributeOf: (el, k) => infoOf(el[ID], k)?.name || k, targets, owners, isXmlDoc };
};
