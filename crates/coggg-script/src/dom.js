// What elements can do beyond being part of the tree: fields that check
// themselves, forms and lists with names, tables, dialogs and popovers,
// parts of the page (ranges) and the attributes that are properties too.
// prelude.js calls this once.
globalThis.__c_dom = function (nat, page) {
  "use strict";
  const { ID, document, wrap, list, live, Node, Element, HTMLElement, Document, Event, EventTarget, MouseEvent, UIEvent, KeyboardEvent, PointerEvent, DOMException, DOMTokenList, NodeList, HTMLCollection,
    dispatchEvent, addTimer, reflect, more, classes: C, URL } = page;
  const { HTMLInputElement, HTMLTextAreaElement, HTMLButtonElement, HTMLSelectElement, HTMLOptionElement, HTMLFormElement, HTMLTableElement, HTMLTableRowElement, HTMLLabelElement, HTMLAnchorElement, HTMLImageElement } = C;
  const { ToggleEvent, DOMRect } = more.api;
  const attr = (el, n) => nat.getAttr(el[ID], n);
  const put = (el, n, v) => { if (v === null) nat.removeAttr(el[ID], n); else nat.setAttr(el[ID], n, String(v)); };
  // Adds what `from` has to a class, getters and all.
  const add = (cls, from) => {
    const all = Object.getOwnPropertyDescriptors(from);
    for (const k of Reflect.ownKeys(all)) {
      const d = all[k], was = Object.getOwnPropertyDescriptor(cls.prototype, k);
      if (d.get && !d.set && was && was.set) d.set = was.set;
      d.configurable = true; d.enumerable = false;
      Object.defineProperty(cls.prototype, k, d);
    }
  };
  const constants = (cls, o) => { for (const [k, v] of Object.entries(o)) for (const on of [cls, cls.prototype]) Object.defineProperty(on, k, { value: v, enumerable: true, configurable: true }); };
  const names = (s) => s.split(" ");
  const later = (f) => addTimer(f, 0, [], false);

  // Names that aren't properties of a kind of element, such as the fields
  // of a form: asked for only when nothing else has them.
  const behind = (cls, get, set) => {
    const real = (r) => r !== null && typeof r === "object" && r[ID] !== undefined && r !== cls.prototype;
    Object.setPrototypeOf(cls.prototype, new Proxy(Object.create(Object.getPrototypeOf(cls.prototype)), {
      get(t, p, r) { return typeof p !== "string" || p in t || !real(r) ? Reflect.get(t, p, r) : get(r, p); },
      set(t, p, v, r) { return (set && typeof p === "string" && !(p in t) && real(r) && set(r, p, v)) || Reflect.set(t, p, v, r); },
    }));
  };
  const quoted = (s) => '"' + String(s).replace(/[\\"\n]/g, (c) => (c === "\n" ? "\\a " : "\\" + c)) + '"';
  const isIndex = (p) => /^(0|[1-9]\d*)$/.test(p);

  // -------------------------------------------------------------- fields
  class ValidityState {
    #el;
    constructor(el) { if (!(el instanceof Node)) throw new TypeError("Illegal constructor"); this.#el = el; }
    static at(s, i) { return nat.validity(s.#el[ID])[i]; }
  }
  const at = ValidityState.at;
  delete ValidityState.at;
  names("valueMissing typeMismatch patternMismatch rangeUnderflow rangeOverflow stepMismatch customError").forEach((k, i) => Object.defineProperty(ValidityState.prototype, k, { get() { return at(this, i + 1); }, enumerable: true, configurable: true }));
  for (const k of ["tooLong", "tooShort", "badInput"]) Object.defineProperty(ValidityState.prototype, k, { get() { return false; }, enumerable: true, configurable: true });
  Object.defineProperty(ValidityState.prototype, "valid", { get() { for (let i = 1; i < 8; i++) if (at(this, i)) return false; return true; }, enumerable: true, configurable: true });
  const states = new WeakMap();
  const wrong = (el) => { const v = nat.validity(el[ID]); return v[0] && v.slice(1, 8).some(Boolean); };
  const complain = (el) => dispatchEvent(el, new Event("invalid", { cancelable: true }));
  const checks = {
    get willValidate() { return nat.validity(this[ID])[0]; },
    get validity() { let s = states.get(this); if (!s) states.set(this, (s = new ValidityState(this))); return s; },
    get validationMessage() { const v = nat.validity(this[ID]); return v[0] ? v[8] : ""; },
    setCustomValidity(m) { nat.setError(this[ID], String(m)); },
    checkValidity() { if (!wrong(this)) return true; complain(this); return false; },
    reportValidity() { if (!wrong(this)) return true; if (complain(this) && this.focus) this.focus(); return false; },
  };
  for (const cls of [HTMLInputElement, C.HTMLFieldSetElement, C.HTMLOutputElement, C.HTMLObjectElement]) add(cls, checks);

  // Values with an order: numbers, dates and times.
  const ORDERED = /^(number|range|date|month|week|time|datetime-local)$/;
  const two = (n) => String(n).padStart(2, "0");
  const written = (kind, n) => {
    if (kind === "number" || kind === "range") return String(+n.toPrecision(12));
    if (kind === "month") return String(1970 + Math.floor(n / 12)).padStart(4, "0") + "-" + two((((n % 12) + 12) % 12) + 1);
    const d = new Date(n);
    if (isNaN(d)) return "";
    const text = d.toISOString(), time = text.slice(11, n % 1000 ? 23 : n % 60000 ? 19 : 16);
    if (kind === "date") return text.slice(0, 10);
    if (kind === "time") return time;
    if (kind === "datetime-local") return text.slice(0, 11) + time;
    const thursday = new Date(n + (3 - ((d.getUTCDay() + 6) % 7)) * 864e5), year = thursday.getUTCFullYear();
    return year + "-W" + two(Math.floor((thursday - Date.UTC(year, 0, 1)) / 6048e5) + 1);
  };
  const numberOf = (el, n) => { const v = n === undefined ? el.value : attr(el, n); return v === null ? null : nat.number(el.type, v); };
  const stepped = (el, n) => {
    const kind = el.type, by = ORDERED.test(kind) ? nat.number(kind, attr(el, "step") || "", true) : null;
    if (by === null) throw new DOMException("This field has no steps", "InvalidStateError");
    const range = kind === "range", min = numberOf(el, "min") ?? (range ? 0 : null), max = numberOf(el, "max") ?? (range ? 100 : null), from = nat.validity(el[ID])[9] ?? (numberOf(el) === null ? 0 : numberOf(el));
    let v = numberOf(el) ?? 0;
    const off = (v - from) / by, near = Math.round(off);
    // From between two steps to the next one there is.
    if (Math.abs(off - near) > 1e-7) { v = from + (n > 0 ? Math.ceil(off) : Math.floor(off)) * by; n -= Math.sign(n); }
    v += n * by;
    if (min !== null && v < min) v = min;
    if (max !== null && v > max) v = from + Math.floor((max - from) / by) * by;
    el.value = written(kind, v);
  };
  const value = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
  add(HTMLInputElement, {
    get value() {
      if (this.localName === "select") { const o = this.options[this.selectedIndex]; return o ? o.value : ""; }
      const v = value.get.call(this);
      if (this.localName !== "input") return v;
      const kind = this.type;
      if (kind === "range") {
        const min = numberOf(this, "min") ?? 0, max = Math.max(min, numberOf(this, "max") ?? 100), n = nat.number(kind, v);
        return written(kind, Math.min(max, Math.max(min, n ?? min + (max - min) / 2)));
      }
      if (kind === "email" && attr(this, "multiple") !== null) return v.split(",").map((a) => a.trim()).join(",");
      if (kind === "color") return /^#[0-9a-f]{6}$/i.test(v) ? v.toLowerCase() : "#000000";
      return v !== "" && ORDERED.test(kind) && nat.number(kind, v) === null ? "" : v;
    },
    set value(v) { value.set.call(this, v); },
    get valueAsNumber() { return numberOf(this) ?? NaN; },
    set valueAsNumber(v) { this.value = isNaN(v) ? "" : written(this.type, Number(v)); },
    get valueAsDate() { const k = this.type, n = /^(date|month|week|time)$/.test(k) ? numberOf(this) : null; return n === null ? null : new Date(k === "month" ? Date.UTC(1970, n) : n); },
    set valueAsDate(d) { this.value = d === null ? "" : this.type === "month" ? d.toISOString().slice(0, 7) : written(this.type, +d); },
    stepUp(n = 1) { stepped(this, n); }, stepDown(n = 1) { stepped(this, -n); },
    get indeterminate() { return nat.mixed(this[ID]); }, set indeterminate(v) { nat.mixed(this[ID], !!v); },
    get files() { return this.type === "file" ? filesOf(this) : null; }, set files(v) {},
    showPicker() {
      if (!this.isConnected) throw new DOMException("The field isn't in the page", "InvalidStateError");
      if (attr(this, "disabled") !== null || (attr(this, "readonly") !== null && this.type !== "file")) throw new DOMException("The field can't be changed", "InvalidStateError");
      if (!nat.env("byHand")) throw new DOMException("A page can show a picker only when somebody clicks or presses a key", "NotAllowedError");
      if (this.type === "file") nat.pick(this[ID]);
    },
  });
  // The files the user chose, as File objects: the same list until they
  // choose others.
  class FileList {
    #all;
    constructor(k, all) { if (k !== ID) throw new TypeError("Illegal constructor"); this.#all = all; all.forEach((f, i) => Object.defineProperty(this, i, { value: f, enumerable: true })); }
    get length() { return this.#all.length; }
    item(i) { return this.#all[i >>> 0] ?? null; }
    *[Symbol.iterator]() { yield* this.#all; }
    get [Symbol.toStringTag]() { return "FileList"; }
  }
  const lists = new WeakMap();
  const filesOf = (el) => {
    const raw = nat.files(el[ID]) || [], key = raw.join("\u0001"), had = lists.get(el);
    if (had && had.key === key) return had.list;
    const all = [];
    for (let i = 0; i + 5 < raw.length; i += 6) all.push(page.picked(raw.slice(i, i + 6)));
    const list = new FileList(ID, all);
    lists.set(el, { key, list });
    return list;
  };

  // The labels of a field, and the field of a label.
  const LABELLED = "button, input:not([type=hidden]), meter, output, progress, select, textarea";
  add(HTMLLabelElement, {
    get control() { const id = attr(this, "for"); if (id === null) return this.querySelector(LABELLED); const e = document.getElementById(id); return e && e.matches(LABELLED) ? e : null; },
    get form() { const c = this.control; return c ? c.form : null; },
  });
  const labels = { get labels() { return this.type === "hidden" ? null : list([...this.getRootNode().querySelectorAll?.("label") ?? []].filter((l) => l.control === this).map((l) => l[ID])); } };
  for (const cls of [HTMLInputElement, C.HTMLOutputElement, C.HTMLProgressElement, C.HTMLMeterElement]) add(cls, labels);

  // A field's form: the one its `form` attribute names, or the one it is in.
  for (const cls of [HTMLInputElement, C.HTMLFieldSetElement, C.HTMLOutputElement, C.HTMLObjectElement, C.HTMLLegendElement]) Object.defineProperty(cls.prototype, "form", { get() { const id = attr(this, "form"); if (id === null) return this.closest("form"); const f = document.getElementById(id); return f && f.localName === "form" ? f : null; }, configurable: true });
  class RadioNodeList extends NodeList {
    get value() { const r = this.find((e) => e.type === "radio" && e.checked); return r ? r.value : ""; }
    set value(v) { const r = this.find((e) => e.type === "radio" && e.value === String(v)); if (r) r.checked = true; }
    get [Symbol.toStringTag]() { return "RadioNodeList"; }
  }
  const FIELDS = "button, fieldset, input:not([type=image]), object, output, select, textarea";
  const fieldsOf = (form) => {
    const own = nat.qsa(form[ID], FIELDS), id = form.id;
    // Fields elsewhere may name the form, and those inside another one.
    const named = nat.qs(0, "[form]") >= 0;
    if (!named || !form.isConnected) return own;
    const all = new Set(own);
    return nat.qsa(0, FIELDS).filter((n) => { const f = nat.getAttr(n, "form"); return f === null ? all.has(n) : id !== "" && f === id; });
  };
  const isNamed = (e, n) => e.id === n || attr(e, "name") === n;
  class HTMLFormControlsCollection extends HTMLCollection {
    namedItem(n) {
      n = String(n);
      if (n === "") return null;
      const l = this.filter((e) => isNamed(e, n));
      if (l.length < 2) return l[0] || null;
      const r = new RadioNodeList();
      l.forEach((e, i) => { r[i] = e; });
      return r;
    }
    get [Symbol.toStringTag]() { return "HTMLFormControlsCollection"; }
  }
  const kept = (map, el, make) => { let l = map.get(el); if (!l) map.set(el, (l = make())); return l; };
  const fields = new WeakMap(), optionLists = new WeakMap(), setFields = new WeakMap();
  const wrapped = (ids) => ids.map(wrap);
  add(HTMLFormElement, {
    get elements() { return kept(fields, this, () => live(new HTMLFormControlsCollection(), () => wrapped(fieldsOf(this)))); },
    get length() { return this.elements.length; },
    requestSubmit(by = null) {
      if (by !== null && by.form !== this) throw new DOMException("The button is not of this form", "NotFoundError");
      if (!this.noValidate && !(by && by.formNoValidate) && !this.reportValidity()) return;
      if (dispatchEvent(this, new page.SubmitEvent("submit", { bubbles: true, cancelable: true, submitter: by }))) page.out("activate", this[ID]);
    },
    checkValidity() { return [...this.elements].filter(wrong).map(complain).length === 0; },
    reportValidity() { const l = [...this.elements].filter(wrong), first = l.filter(complain)[0]; if (first) first.focus(); return l.length === 0; },
    *[Symbol.iterator]() { yield* this.elements; },
  });
  behind(HTMLFormElement, (f, p) => {
    if (isIndex(p)) return f.elements[p];
    if (!nat.qs || nat.qs(0, "[name=" + quoted(p) + "], [id=" + quoted(p) + "]") < 0 && f.isConnected) return undefined;
    const e = f.elements.namedItem(p);
    return e === null ? undefined : e;
  });
  // `document.login.user`: forms and pictures by name.
  behind(Document, (d, p) => {
    if (!/^[A-Za-z][\w-]*$/.test(p)) return undefined;
    const q = quoted(p), l = nat.qsa(d[ID], ["form", "img", "embed", "iframe", "object"].map((t) => t + "[name=" + q + "]").join(", "));
    return l.length === 0 ? undefined : l.length === 1 ? wrap(l[0]) : page.elements(l);
  });
  add(C.HTMLFieldSetElement, {
    get elements() { return kept(setFields, this, () => live(new HTMLCollection(), () => wrapped(nat.qsa(this[ID], FIELDS)))); },
    get type() { return "fieldset"; },
  });
  add(C.HTMLOutputElement, { get type() { return "output"; }, get value() { return this.textContent; }, set value(v) { this.textContent = v; }, get defaultValue() { return this.textContent; }, set defaultValue(v) { this.textContent = v; } });

  // ------------------------------------------------------- lists to choose from
  class HTMLOptionsCollection extends HTMLCollection { get [Symbol.toStringTag]() { return "HTMLOptionsCollection"; } }
  const setOption = (s, p, v) => {
    const now = s.options;
    if (p === "selectedIndex") { s.selectedIndex = v; return true; }
    if (p === "length") {
      for (let i = now.length; i > v; i--) now[i - 1].remove();
      for (let i = now.length; i < Math.min(v, 100000); i++) s.appendChild(document.createElement("option"));
      return true;
    }
    if (!isIndex(p)) return false;
    if (v === null || v === undefined) { if (now[p]) now[p].remove(); } else if (now[p]) now[p].replaceWith(v); else { setOption(s, "length", +p); s.appendChild(v); }
    return true;
  };
  add(HTMLSelectElement, {
    get options() {
      return kept(optionLists, this, () => {
        const l = new HTMLOptionsCollection();
        const own = { add: (o, before) => this.add(o, before), remove: (i) => this.remove(i) };
        for (const [k, v] of Object.entries(own)) Object.defineProperty(l, k, { value: v });
        Object.defineProperty(l, "selectedIndex", { get: () => this.selectedIndex });
        return live(l, () => wrapped(nat.qsa(this[ID], "option")), (p, v) => setOption(this, p, v));
      });
    },
    get length() { return this.options.length; }, set length(v) { setOption(this, "length", v); },
    add(o, before) { const at = typeof before === "number" ? this.options[before] || null : before || null; (at ? at.parentNode : this).insertBefore(o, at); },
    // `remove()` takes the list itself away, `remove(2)` a choice.
    remove(...i) { if (!i.length) return Node.prototype.remove.call(this); const o = this.options[i[0]]; if (o) o.remove(); },
    namedItem(n) { return this.options.namedItem(n); },
    get selectedIndex() { const l = [...this.options], i = this.multiple ? l.findIndex((o) => o.selected) : l.findLastIndex((o) => o.selected); return i < 0 && !this.multiple && !(attr(this, "size") > 1) && l.length ? l.findIndex((o) => !o.matches(":disabled, optgroup[disabled] *")) : i; },
    set selectedIndex(v) { [...this.options].forEach((o, j) => { o.selected = j === v; }); },
    *[Symbol.iterator]() { yield* this.options; },
  });
  behind(HTMLSelectElement, (s, p) => (isIndex(p) ? s.options[p] : undefined), (s, p, v) => isIndex(p) && setOption(s, p, v));
  add(C.HTMLDataListElement, { get options() { return page.elements(nat.qsa(this[ID], "option")); } });
  add(HTMLOptionElement, { get label() { const l = attr(this, "label"); return l || this.text; }, set label(v) { put(this, "label", v); }, get form() { const s = this.closest("select"); return s ? s.form : null; } });

  // -------------------------------------------------------------- tables
  const kids = (el, ...tags) => [...el.children].filter((c) => tags.includes(c.localName));
  const bad = (what) => new DOMException("There is no " + what + " at that place", "IndexSizeError");
  const place = (l, i, what) => { if (i < -1 || i > l.length) throw bad(what); return i === -1 || i === l.length ? null : l[i]; };
  const drop = (l, i, what) => { if (i === -1) { if (l.length) l[l.length - 1].remove(); return; } if (!(i >= 0 && i < l.length)) throw bad(what); l[i].remove(); };
  const make = (tag) => document.createElement(tag);
  const rowsOf = (t) => [...kids(t, "thead").flatMap((s) => kids(s, "tr")), ...[...t.children].flatMap((c) => (c.localName === "tr" ? [c] : c.localName === "tbody" ? kids(c, "tr") : [])), ...kids(t, "tfoot").flatMap((s) => kids(s, "tr"))];
  const rows = new WeakMap(), bodies = new WeakMap(), cells = new WeakMap();
  const part = (tag) => ({
    get: (t) => kids(t, tag)[0] || null,
    drop: (t) => { const p = kids(t, tag)[0]; if (p) p.remove(); },
    put: (t, v) => { part(tag).drop(t); if (!v) return; t.insertBefore(v, tag === "caption" ? t.firstChild : tag === "tfoot" ? null : [...t.children].find((c) => !/^(caption|colgroup|col)$/.test(c.localName)) || null); },
    make: (t) => { const p = part(tag), was = p.get(t); if (was) return was; const n = make(tag); p.put(t, n); return n; },
  });
  const caption = part("caption"), thead = part("thead"), tfoot = part("tfoot");
  add(HTMLTableElement, {
    get caption() { return caption.get(this); }, set caption(v) { caption.put(this, v); }, createCaption() { return caption.make(this); }, deleteCaption() { caption.drop(this); },
    get tHead() { return thead.get(this); }, set tHead(v) { thead.put(this, v); }, createTHead() { return thead.make(this); }, deleteTHead() { thead.drop(this); },
    get tFoot() { return tfoot.get(this); }, set tFoot(v) { tfoot.put(this, v); }, createTFoot() { return tfoot.make(this); }, deleteTFoot() { tfoot.drop(this); },
    get tBodies() { return kept(bodies, this, () => live(new HTMLCollection(), () => kids(this, "tbody"))); },
    createTBody() { const b = make("tbody"), last = kids(this, "tbody").pop(); this.insertBefore(b, last ? last.nextSibling : null); return b; },
    get rows() { return kept(rows, this, () => live(new HTMLCollection(), () => rowsOf(this))); },
    insertRow(i = -1) {
      const all = rowsOf(this), before = place(all, i, "row"), row = make("tr");
      if (before) before.parentNode.insertBefore(row, before);
      else if (all.length) all[all.length - 1].parentNode.appendChild(row);
      else (kids(this, "tbody").pop() || this.createTBody()).appendChild(row);
      return row;
    },
    deleteRow(i) { drop(rowsOf(this), i, "row"); },
  });
  add(C.HTMLTableSectionElement, {
    get rows() { return kept(rows, this, () => live(new HTMLCollection(), () => kids(this, "tr"))); },
    insertRow(i = -1) { const row = make("tr"); this.insertBefore(row, place(kids(this, "tr"), i, "row")); return row; },
    deleteRow(i) { drop(kids(this, "tr"), i, "row"); },
  });
  add(HTMLTableRowElement, {
    get cells() { return kept(cells, this, () => live(new HTMLCollection(), () => kids(this, "td", "th"))); },
    get rowIndex() { const t = this.closest("table"); return t ? rowsOf(t).indexOf(this) : -1; },
    get sectionRowIndex() { return this.parentElement ? kids(this.parentElement, "tr").indexOf(this) : -1; },
    insertCell(i = -1) { const c = make("td"); this.insertBefore(c, place(kids(this, "td", "th"), i, "cell")); return c; },
    deleteCell(i) { drop(kids(this, "td", "th"), i, "cell"); },
  });
  add(C.HTMLTableCellElement, { get cellIndex() { const r = this.parentElement; return r && r.localName === "tr" ? kids(r, "td", "th").indexOf(this) : -1; } });

  // -------------------------------------------------- dialogs and popovers
  const results = new WeakMap(), before = new WeakMap(), due = new WeakMap();
  const states2 = (open) => ({ oldState: open ? "closed" : "open", newState: open ? "open" : "closed" });
  const inside = "button, [href], input:not([type=hidden]), select, textarea, [tabindex]:not([tabindex^='-'])";
  // What opened and closed, as triples of element, whether it is open now
  // and whether it is a dialog. `asked`: who was asked before.
  const tell = (l, asked) => {
    for (let i = 0; i < l.length; i += 3) {
      const el = wrap(l[i]), open = l[i + 1], dialog = l[i + 2];
      if (el !== asked) dispatchEvent(el, new ToggleEvent("beforetoggle", states2(open)));
      // Opened and closed at once is one event.
      const p = due.get(el) || { from: open ? "closed" : "open" };
      due.set(el, p);
      p.id = {};
      const id = p.id;
      later(() => { if (p.id === id) { due.delete(el); dispatchEvent(el, new ToggleEvent("toggle", { oldState: p.from, newState: open ? "open" : "closed" })); } });
      if (dialog && !open) later(() => dispatchEvent(el, new Event("close")));
      if (dialog && open) {
        before.set(el, document.activeElement);
        const f = [...el.querySelectorAll("[autofocus]"), ...el.querySelectorAll(inside)].find((e) => !e.disabled);
        if (f) f.focus();
      } else if (dialog) { const was = before.get(el); before.delete(el); if (was && was !== document.body && was.isConnected && was.focus) was.focus(); }
    }
    return l.length > 0;
  };
  const isOpen = (el) => nat.open(el[ID], "is") !== null;
  const ask = (el, open) => dispatchEvent(el, new ToggleEvent("beforetoggle", { ...states2(open), cancelable: open }));
  const show = (el, how, by) => {
    if (!ask(el, true)) return;
    tell(nat.open(el[ID], how, by ? by[ID] : -1), el);
  };
  const noPopover = () => new DOMException("The element is not a popover", "NotSupportedError");
  add(HTMLElement, {
    get popover() { const v = attr(this, "popover"); return v === null ? null : /^(hint|manual)$/i.test(v) ? v.toLowerCase() : /^(auto)?$/i.test(v) ? "auto" : "manual"; },
    set popover(v) { put(this, "popover", v); },
    showPopover(o) { if (this.popover === null) throw noPopover(); if (!this.isConnected) throw new DOMException("The popover is not on the page", "InvalidStateError"); if (!isOpen(this)) show(this, "popover", o && o.source); },
    hidePopover() { if (this.popover === null) throw noPopover(); tell(nat.open(this[ID], "hide", -1)); },
    togglePopover(o) { const force = o && typeof o === "object" ? o.force : o, open = isOpen(this); if (open && !force) this.hidePopover(); else if (!open && force !== false) this.showPopover(o && typeof o === "object" ? o : undefined); return isOpen(this); },
  });
  const close = (d, v) => { if (!d.open) return; if (v !== undefined) results.set(d, String(v)); tell(nat.open(d[ID], "close", -1)); };
  add(C.HTMLDialogElement, {
    get returnValue() { return results.get(this) ?? ""; }, set returnValue(v) { results.set(this, String(v)); },
    show() { if (!this.open) show(this, "dialog"); else if (this.matches(":modal")) throw new DOMException("The dialog is open already", "InvalidStateError"); },
    showModal() {
      if (this.open) { if (this.matches(":modal")) return; throw new DOMException("The dialog is open already", "InvalidStateError"); }
      if (!this.isConnected) throw new DOMException("The dialog is not on the page", "InvalidStateError");
      show(this, "modal");
    },
    close(v) { close(this, v); },
    requestClose(v) { if (this.open && dispatchEvent(this, new Event("cancel", { cancelable: true }))) close(this, v); },
  });
  // ------------------------------------------------ filling the screen
  // Only after a click or a key, and the window goes along: it leaves its
  // toolbar out while an element fills the screen.
  let full = null;
  const fullEvent = (el, type) => dispatchEvent(el.isConnected ? el : document, new Event(type, { bubbles: true, composed: true }));
  const fullOk = () => !nat.env("noFull");
  const unfull = () => {
    const el = full;
    if (!el) return false;
    full = null;
    nat.full(-1);
    later(() => fullEvent(el, "fullscreenchange"));
    return true;
  };
  function requestFullscreen() {
    const el = this;
    return new Promise((ok, no) => {
      const why = !el.isConnected ? "The element is not on the page"
        : !nat.env("byHand") ? "A page can fill the screen only when somebody clicks or presses a key"
        : !fullOk() ? "This frame may not fill the screen"
        : el.localName === "dialog" && el.matches(":modal") ? "A modal dialog can't fill the screen"
        : el.namespaceURI !== "http://www.w3.org/1999/xhtml" && el.localName !== "svg" ? "This element can't fill the screen" : "";
      if (why) { later(() => { fullEvent(el, "fullscreenerror"); no(new TypeError(why)); }); return; }
      const was = full;
      if (was === el) { later(ok); return; }
      full = el;
      nat.full(el[ID]);
      later(() => { if (was) fullEvent(was, "fullscreenchange"); fullEvent(el, "fullscreenchange"); ok(); });
    });
  }
  function exitFullscreen() {
    return new Promise((ok, no) => {
      if (!full) { no(new TypeError("Nothing fills the screen")); return; }
      unfull();
      later(ok);
    });
  }
  const fullNow = () => (full && !full.isConnected ? (unfull(), null) : full);
  add(Element, { requestFullscreen, webkitRequestFullscreen: requestFullscreen, webkitRequestFullScreen: requestFullscreen });
  add(Document, {
    get fullscreenEnabled() { return this[ID] === 0 && fullOk(); },
    get webkitFullscreenEnabled() { return this.fullscreenEnabled; },
    get fullscreenElement() { return this[ID] === 0 ? page.components().retarget(fullNow(), document) : null; },
    get webkitFullscreenElement() { return this.fullscreenElement; },
    get webkitCurrentFullScreenElement() { return this.fullscreenElement; },
    get fullscreen() { return this.fullscreenElement !== null; },
    get webkitIsFullScreen() { return this.fullscreen; },
    exitFullscreen, webkitExitFullscreen: exitFullscreen, webkitCancelFullScreen: exitFullscreen,
  });
  for (const on of [Element.prototype, Document.prototype]) for (const t of ["fullscreenchange", "fullscreenerror"]) {
    const store = new WeakMap();
    Object.defineProperty(on, "on" + t, {
      get() { return store.get(this) ?? null; },
      set(f) { const was = store.get(this); if (was) this.removeEventListener(t, was); f = typeof f === "function" ? f : null; store.set(this, f); if (f) this.addEventListener(t, f); },
      enumerable: true, configurable: true,
    });
  }

  // What a button does with a popover or dialog; true if it had to do so.
  const press = (el) => { const l = nat.open(el[ID], "press", -1); if (l === null) return false; tell(l); return true; };

  // -------------------------------------------------------- parts of a page
  const isText = (n) => { const t = n.nodeType; return t === 3 || t === 8 || t === 4 || t === 7; };
  const sizeOf = (n) => (isText(n) ? n.data.length : nat.children(n[ID]).length);
  const indexOf = (n) => nat.children(n.parentNode[ID]).indexOf(n[ID]);
  const after = (n) => { while (n && !n.nextSibling) n = n.parentNode; return n && n.nextSibling; };
  const childIn = (top, n) => { while (n.parentNode !== top) n = n.parentNode; return n; };
  // Whether the point (a, i) is before (-1), at (0) or after (1) (b, j).
  const order = (a, i, b, j) => {
    if (a === b) return Math.sign(i - j);
    const p = a.compareDocumentPosition(b);
    if (p & 8) return indexOf(childIn(b, a)) < j ? -1 : 1;
    if (p & 16) return indexOf(childIn(a, b)) < i ? 1 : -1;
    return p & 2 ? 1 : -1;
  };
  class AbstractRange {
    #a = document; #i = 0; #b = document; #j = 0;
    constructor(k) { if (k !== ID) throw new TypeError("Illegal constructor"); }
    get startContainer() { return this.#a; } get startOffset() { return Math.min(this.#i, sizeOf(this.#a)); }
    get endContainer() { return this.#b; } get endOffset() { return Math.min(this.#j, sizeOf(this.#b)); }
    get collapsed() { return this.#a === this.#b && this.startOffset === this.endOffset; }
    static set(r, a, i, b, j) { r.#a = a; r.#i = i; r.#b = b; r.#j = j; }
    // `f` gives the place a range's end has now.
    static move(r, f) { [r.#a, r.#i] = f(r.#a, r.#i); [r.#b, r.#j] = f(r.#b, r.#j); }
  }
  // The ranges there are, and what becomes of them when the tree changes.
  const alive = new Set();
  const moveRange = AbstractRange.move;
  delete AbstractRange.move;
  const everyRange = (f) => { for (const w of alive) { const r = w.deref(); if (r) moveRange(r, f); else alive.delete(w); } };
  const born = (r) => {
    if (!alive.size) page.track({
      // The child with this number is about to go,
      leaves(p, c, at) { if (alive.size) everyRange((n, i) => { let k = n[ID]; if (k === undefined) return [n, i]; if (k === p) return [n, i > at ? i - 1 : i]; while (k >= 0 && k !== c) k = nat.parent(k); return k === c ? [wrap(p), at] : [n, i]; }); },
      // and here one has come.
      came(p, at) { if (alive.size) everyRange((n, i) => (n[ID] === p && i > at ? [n, i + 1] : [n, i])); },
    });
    alive.add(new WeakRef(r));
  };
  const texts = {
    text(t, at, gone, come) { if (alive.size) everyRange((n, i) => (n === t && i > at ? [n, i <= at + gone ? at : i + come - gone] : [n, i])); },
    split(t, next, at) { if (alive.size) { const p = t.parentNode, k = p && indexOf(t); everyRange((n, i) => (n === t && i > at ? [next, i - at] : n === p && i === k + 1 ? [n, i + 1] : [n, i])); } },
    join(t, gone, at) { if (alive.size) { const p = gone.parentNode, k = p && indexOf(gone); everyRange((n, i) => (n === gone ? [t, i + at] : n === p && i === k ? [t, at] : [n, i])); } },
  };
  const setRange = AbstractRange.set;
  delete AbstractRange.set;
  class StaticRange extends AbstractRange { constructor(o) { super(ID); if (!o || typeof o !== "object") throw new TypeError("StaticRange: where it begins and ends is needed"); for (const k of ["startContainer", "endContainer"]) { if (!(o[k] instanceof Node) && !(o[k] instanceof page.Attr)) throw new TypeError(k + " is not a node"); if (o[k].nodeType === 10 || o[k].nodeType === 2) throw new DOMException("This kind of node has no inside", "InvalidNodeTypeError"); } setRange(this, o.startContainer, o.startOffset, o.endContainer, o.endOffset); } }
  const point = (n, o) => { if (!(n instanceof Node)) throw new TypeError("The first value is not a Node"); o = o >>> 0; if (n.nodeType === 10) throw new DOMException("A doctype has no inside", "InvalidNodeTypeError"); if (o > sizeOf(n)) throw new DOMException("The place " + o + " is beyond the end", "IndexSizeError"); return o; };
  const parentOf = (n) => { if (!n.parentNode) throw new DOMException("The node has no parent", "InvalidNodeTypeError"); return n.parentNode; };
  // Copy ("clone"), take out ("extract") or remove ("delete") what is in a
  // range, with copies of the elements that are only partly in it.
  const cut = (r, how) => {
    const f = document.createDocumentFragment(), a = r.startContainer, i = r.startOffset, b = r.endContainer, j = r.endOffset, moves = how !== "clone";
    if (r.collapsed) return f;
    const text = (n, from, to) => { const c = n.cloneNode(false); c.data = n.data.slice(from, to); f.appendChild(c); if (moves) n.data = n.data.slice(0, from) + n.data.slice(to); };
    const partly = (n, a, i, b, j) => { if (isText(n)) return text(n, i, j); const c = n.cloneNode(false), part = new Range(); setRange(part, a, i, b, j); c.appendChild(cut(part, how)); f.appendChild(c); };
    if (a === b && isText(a)) { text(a, i, j); if (moves) setRange(r, a, i, a, i); return f; }
    let top = a;
    while (!top.contains(b)) top = top.parentNode;
    const all = [...top.childNodes], first = a === top ? null : childIn(top, a), last = b === top ? null : childIn(top, b);
    const from = first ? all.indexOf(first) + 1 : i, whole = all.slice(from, last ? all.indexOf(last) : j);
    if (first) partly(first, a, i, first, sizeOf(first));
    for (const n of whole) f.appendChild(moves ? n : n.cloneNode(true));
    if (last) partly(last, last, 0, b, j);
    if (moves) setRange(r, top, from, top, from);
    return f;
  };
  class Range extends AbstractRange {
    constructor() { super(ID); born(this); }
    get commonAncestorContainer() { let n = this.startContainer; while (!n.contains(this.endContainer)) n = n.parentNode; return n; }
    setStart(n, o) { o = point(n, o); const b = this.endContainer, j = this.endOffset; if (n.getRootNode() !== b.getRootNode() || order(n, o, b, j) > 0) setRange(this, n, o, n, o); else setRange(this, n, o, b, j); }
    setEnd(n, o) { o = point(n, o); const a = this.startContainer, i = this.startOffset; if (n.getRootNode() !== a.getRootNode() || order(a, i, n, o) > 0) setRange(this, n, o, n, o); else setRange(this, a, i, n, o); }
    setStartBefore(n) { this.setStart(parentOf(n), indexOf(n)); }
    setStartAfter(n) { this.setStart(parentOf(n), indexOf(n) + 1); }
    setEndBefore(n) { this.setEnd(parentOf(n), indexOf(n)); }
    setEndAfter(n) { this.setEnd(parentOf(n), indexOf(n) + 1); }
    selectNode(n) { const p = parentOf(n), i = indexOf(n); setRange(this, p, i, p, i + 1); }
    selectNodeContents(n) { point(n, 0); setRange(this, n, 0, n, sizeOf(n)); }
    collapse(start) { if (start) setRange(this, this.startContainer, this.startOffset, this.startContainer, this.startOffset); else setRange(this, this.endContainer, this.endOffset, this.endContainer, this.endOffset); }
    deleteContents() { cut(this, "delete"); }
    extractContents() { return cut(this, "extract"); }
    cloneContents() { return cut(this, "clone"); }
    insertNode(n) {
      const c = this.startContainer, was = this.collapsed;
      const next = c.nodeType === 3 ? c.splitText(this.startOffset) : c.childNodes[this.startOffset] || null;
      const p = c.nodeType === 3 ? c.parentNode : c, last = n.nodeType === 11 ? n.lastChild : n;
      p.insertBefore(n, next);
      if (was && last) setRange(this, this.startContainer, this.startOffset, p, indexOf(last) + 1);
    }
    surroundContents(n) { const f = this.extractContents(); n.replaceChildren(); this.insertNode(n); n.appendChild(f); this.selectNode(n); }
    cloneRange() { const r = new Range(); setRange(r, this.startContainer, this.startOffset, this.endContainer, this.endOffset); return r; }
    compareBoundaryPoints(how, r) {
      if (arguments.length < 2 || !(r instanceof Range)) throw new TypeError("compareBoundaryPoints: a kind of comparison and a range are needed");
      how = Number(how) & 0xffff;
      const [a, i] = how === 0 || how === 3 ? [this.startContainer, this.startOffset] : [this.endContainer, this.endOffset];
      const [b, j] = how === 0 || how === 1 ? [r.startContainer, r.startOffset] : [r.endContainer, r.endOffset];
      if (!(how >= 0 && how <= 3)) throw new DOMException("There is no such comparison", "NotSupportedError");
      if (a.getRootNode() !== b.getRootNode()) throw new DOMException("The ranges are in different trees", "WrongDocumentError");
      return order(a, i, b, j);
    }
    comparePoint(n, o) { if (!(n instanceof Node)) throw new TypeError("The first value is not a Node"); if (n.getRootNode() !== this.startContainer.getRootNode()) throw new DOMException("The place is in another tree", "WrongDocumentError"); o = point(n, o); return order(n, o, this.startContainer, this.startOffset) < 0 ? -1 : order(n, o, this.endContainer, this.endOffset) > 0 ? 1 : 0; }
    isPointInRange(n, o) { if (!(n instanceof Node)) throw new TypeError("The first value is not a Node"); return n.getRootNode() === this.startContainer.getRootNode() && this.comparePoint(n, o) === 0; }
    intersectsNode(n) { const p = n.parentNode; if (n.getRootNode() !== this.startContainer.getRootNode()) return false; if (!p) return true; const i = indexOf(n); return order(p, i, this.endContainer, this.endOffset) < 0 && order(p, i + 1, this.startContainer, this.startOffset) > 0; }
    createContextualFragment(html) { let f = document.createDocumentFragment(), n = this.startContainer; if (n.nodeType !== 1) n = n.parentElement; const e = n && n.localName !== "html" ? n.cloneNode(false) : document.createElement("body"); nat.setInnerHTML(e[ID], String(html), true); while (e.firstChild) f.appendChild(e.firstChild); return f; }
    // The boxes of the elements that are in it as a whole, and of the text.
    getClientRects() {
      const a = this.startContainer, b = this.endContainer, l = [];
      if (!a.isConnected) return l;
      const host = page.scope(this.commonAncestorContainer);
      const v = this.collapsed ? (isText(a) ? nat.caretBox(a[ID], this.startOffset, false, host) : null) : nat.textBoxes(a[ID], this.startOffset, b[ID], this.endOffset, host);
      for (let i = 0; v && i < v.length; i += 4) l.push(new DOMRect(v[i], v[i + 1], this.collapsed ? 0 : v[i + 2], v[i + 3]));
      if (a === b && a.nodeType === 1 && !this.collapsed && !l.length) for (const c of [...a.childNodes].slice(this.startOffset, this.endOffset)) if (c.nodeType === 1) { const r = nat.rect(c[ID]); if (r) l.push(new DOMRect(r[0], r[1], r[2], r[3])); }
      return l;
    }
    getBoundingClientRect() {
      const l = this.getClientRects();
      if (!l.length) return new DOMRect();
      const x = Math.min(...l.map((r) => r.left)), y = Math.min(...l.map((r) => r.top));
      return new DOMRect(x, y, Math.max(...l.map((r) => r.right)) - x, Math.max(...l.map((r) => r.bottom)) - y);
    }
    toString() {
      const a = this.startContainer, i = this.startOffset, b = this.endContainer, j = this.endOffset;
      if (a === b && isText(a)) return a.nodeType === 3 ? a.data.slice(i, j) : "";
      let out = a.nodeType === 3 ? a.data.slice(i) : "";
      const stop = isText(b) ? b : b.childNodes[j] || after(b);
      for (let n = isText(a) ? after(a) : a.childNodes[i] || after(a); n && n !== stop; n = n.firstChild || after(n)) if (n.nodeType === 3) out += n.data;
      return b.nodeType === 3 ? out + b.data.slice(0, j) : out;
    }
    detach() {}
  }
  constants(Range, { START_TO_START: 0, START_TO_END: 1, END_TO_END: 2, END_TO_START: 3 });

  // What is marked in the page, by scripts or by a person.
  let marks;
  class Selection {
    #r = null; #back = false; #told = false; #up = false; #sent = "";
    static {
      // The caret stands at the end of a line that goes on below.
      marks = { up: () => selection.#up, set: (a, i, b, j, up = false) => { const s = selection, same = s.#r && s.anchorNode === a && s.anchorOffset === i && s.focusNode === b && s.focusOffset === j; if (!same) s.setBaseAndExtent(a, i, b, j); s.#up = up; },
        // What is marked now, for the window, if it doesn't know yet.
        news() { const s = selection, r = s.#r, v = r && r.startContainer.isConnected && r.endContainer.isConnected ? [s.anchorNode[ID], s.anchorOffset, 0, s.focusNode[ID], s.focusOffset, s.#up ? 1 : 0].join(" ") : ""; if (v !== s.#sent) { s.#sent = v; page.out("marked", v); } },
        known(v) { selection.#sent = v; } };
    }
    constructor(k) { if (k !== ID) throw new TypeError("Illegal constructor"); }
    #set(r, back = false) { this.#up = false; this.#r = r; this.#back = back; if (!this.#told) { this.#told = true; later(() => { this.#told = false; dispatchEvent(document, new Event("selectionchange")); }); } if (r) page.marked(); }
    get rangeCount() { return this.#r ? 1 : 0; }
    get isCollapsed() { return !this.#r || this.#r.collapsed; }
    get type() { return !this.#r ? "None" : this.#r.collapsed ? "Caret" : "Range"; }
    get direction() { return !this.#r || this.#r.collapsed ? "none" : this.#back ? "backward" : "forward"; }
    get anchorNode() { const r = this.#r; return r && (this.#back ? r.endContainer : r.startContainer); }
    get anchorOffset() { const r = this.#r; return r ? (this.#back ? r.endOffset : r.startOffset) : 0; }
    get focusNode() { const r = this.#r; return r && (this.#back ? r.startContainer : r.endContainer); }
    get focusOffset() { const r = this.#r; return r ? (this.#back ? r.startOffset : r.endOffset) : 0; }
    getRangeAt(i) { if (i !== 0 || !this.#r) throw new DOMException("There is no range " + i, "IndexSizeError"); return this.#r; }
    addRange(r) { if (!this.#r) this.#set(r); }
    removeRange(r) { if (this.#r !== r) throw new DOMException("The range is not selected", "NotFoundError"); this.#set(null); }
    removeAllRanges() { if (this.#r) this.#set(null); }
    empty() { this.removeAllRanges(); }
    collapse(n, o = 0) { if (n === null) return this.removeAllRanges(); const r = new Range(); r.setStart(n, o); r.collapse(true); this.#set(r); }
    setPosition(n, o) { this.collapse(n, o); }
    collapseToStart() { const r = this.getRangeAt(0); this.collapse(r.startContainer, r.startOffset); }
    collapseToEnd() { const r = this.getRangeAt(0); this.collapse(r.endContainer, r.endOffset); }
    selectAllChildren(n) { const r = new Range(); r.selectNodeContents(n); this.#set(r); }
    setBaseAndExtent(a, i, b, j) { const r = new Range(), back = order(a, i, b, j) > 0; r.setStart(...(back ? [b, j] : [a, i])); r.setEnd(...(back ? [a, i] : [b, j])); this.#set(r, back); }
    extend(n, o = 0) { this.getRangeAt(0); this.setBaseAndExtent(this.anchorNode, this.anchorOffset, n, o); }
    containsNode(n, partly) { const r = this.#r; if (!r || !n.parentNode) return false; if (partly) return r.intersectsNode(n); const i = indexOf(n); return r.isPointInRange(n.parentNode, i) && r.isPointInRange(n.parentNode, i + 1); }
    deleteFromDocument() { if (this.#r) this.#r.deleteContents(); }
    getComposedRanges() { return this.#r ? [new StaticRange(this.#r)] : []; }
    modify(alter, direction, by) { page.modify(alter, direction, by); }
    toString() { return this.#r ? this.#r.toString() : ""; }
    get [Symbol.toStringTag]() { return "Selection"; }
  }
  for (const [k, of] of Object.entries({ baseNode: "anchorNode", baseOffset: "anchorOffset", extentNode: "focusNode", extentOffset: "focusOffset" })) Object.defineProperty(Selection.prototype, k, { get() { return this[of]; }, configurable: true });
  const selection = new Selection(ID);

  // --------------------------------------------- attributes that are properties
  const s = (...l) => l.map((n) => (Array.isArray(n) ? n : [n, n.toLowerCase(), "s"]));
  const b = (...l) => l.map((n) => [n, n.toLowerCase(), "b"]);
  const n = (...l) => l.map((x) => [x, x.toLowerCase(), "n"]);
  for (const [cls, props] of [
    [HTMLElement, s("autocapitalize", "enterKeyHint", "inputMode")],
    [HTMLAnchorElement, s("download", "ping", "referrerPolicy", "hreflang", "rev", "charset", "coords", "shape")],
    [HTMLImageElement, [...s("crossOrigin", "useMap", "referrerPolicy", "decoding", "fetchPriority", "align", "longDesc", "border", "lowsrc"), ...b("isMap"), ...n("hspace", "vspace")]],
    [HTMLInputElement, [...s("dirName", "useMap", "align", "formEnctype", "formMethod", "formTarget"), ...b("formNoValidate", "webkitdirectory"), ["defaultValue2", "value", "s"]]],
    [HTMLFormElement, [["acceptCharset", "accept-charset", "s"], ["encoding", "enctype", "s"]]],
    [C.HTMLIFrameElement, [...s("srcdoc", "referrerPolicy", "allow", "loading", "align", "scrolling", "frameBorder", "longDesc", "marginHeight", "marginWidth")]],
    [C.HTMLLinkElement, [...s("crossOrigin", "hreflang", "referrerPolicy", "fetchPriority", "imageSrcset", "imageSizes", "charset", "rev", "integrity")]],
    [C.HTMLScriptElement, s("charset", "referrerPolicy", "fetchPriority", "event")],
    [C.HTMLOListElement, [...b("reversed", "compact")]], [C.HTMLUListElement, b("compact")], [C.HTMLDListElement, b("compact")], [C.HTMLMenuElement, b("compact")],
    [HTMLTableElement, s("align", "border", "frame", "rules", "bgColor", "cellPadding", "cellSpacing")], [C.HTMLTableSectionElement, s("align", "vAlign")], [HTMLTableRowElement, s("align", "vAlign", "bgColor")],
    [C.HTMLTableCellElement, [...s("headers", "abbr", "align", "axis", "vAlign", "bgColor"), ...b("noWrap")]], [C.HTMLTableColElement, s("align", "vAlign")], [C.HTMLTableCaptionElement, s("align")],
    [C.HTMLParagraphElement, s("align")], [C.HTMLDivElement, s("align")], [C.HTMLHeadingElement, s("align")], [C.HTMLLegendElement, s("align")], [C.HTMLHRElement, [...s("align", "color"), ...b("noShade")]], [C.HTMLBRElement, s("clear")], [C.HTMLFontElement, s("color", "face")],
    [C.HTMLBodyElement, s("text", "link", "vLink", "aLink", "bgColor", "background")], [C.HTMLObjectElement, s("data", "useMap", "align", "border", "codeType")], [C.HTMLTrackElement, [...s("kind", "srclang"), ...b("default")]], [C.HTMLMetaElement, s("scheme")],
    [C.HTMLMediaElement, [...s("crossOrigin", "preload"), ...b("autoplay", "loop", "controls", "playsInline"), ["defaultMuted", "muted", "b"]]], [C.HTMLVideoElement, s("poster")],
  ]) reflect(cls, props);
  delete HTMLInputElement.prototype.defaultValue2;
  // Numbers with a value of their own when the attribute is missing.
  const number = (cls, name, usual) => Object.defineProperty(cls.prototype, name, { get() { const v = parseInt(attr(this, name.toLowerCase()) ?? "", 10); return v >= 0 ? v : usual; }, set(v) { put(this, name.toLowerCase(), Math.trunc(v) || 0); }, configurable: true });
  number(HTMLInputElement, "minLength", -1); number(HTMLInputElement, "maxLength", -1);
  number(C.HTMLTableColElement, "span", 1); number(C.HTMLTableCellElement, "colSpan", 1); number(C.HTMLTableCellElement, "rowSpan", 1); number(C.HTMLOListElement, "start", 1);
  number(HTMLTextAreaElement, "rows", 2); number(HTMLTextAreaElement, "cols", 20); number(HTMLSelectElement, "size", 0); number(HTMLInputElement, "size", 20);
  // Those that are `null` when missing, and go away when set to it.
  const maybe = (cls, name, a) => Object.defineProperty(cls.prototype, name, { get() { return attr(this, a); }, set(v) { put(this, a, v === undefined ? null : v); }, configurable: true, enumerable: true });
  delete HTMLElement.prototype.role;
  maybe(Element, "role", "role");
  for (const a of names("Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy Checked ColCount ColIndex ColIndexText ColSpan Current Description Disabled Expanded HasPopup Hidden Invalid KeyShortcuts Label Level Live Modal MultiLine MultiSelectable Orientation Placeholder PosInSet Pressed ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText")) maybe(Element, "aria" + a, "aria-" + a.toLowerCase());
  add(HTMLElement, { get translate() { const e = this.closest("[translate]"); return !e || attr(e, "translate").toLowerCase() !== "no"; }, set translate(v) { put(this, "translate", v ? "yes" : "no"); } });
  for (const [k, a] of [["popoverTargetElement", "popovertarget"], ["commandForElement", "commandfor"]]) {
    const given = new WeakMap();
    add(HTMLInputElement, { get [k]() { const e = given.get(this); if (e && e.isConnected && attr(this, a) === "") return e; return document.getElementById(attr(this, a) || "") || null; }, set [k](e) { if (e === null) { given.delete(this); put(this, a, null); } else if (e.id) put(this, a, e.id); else { e.id = "coggg-" + e[ID]; put(this, a, e.id); given.set(this, e); } } });
  }
  add(HTMLInputElement, {
    get popoverTargetAction() { const v = (attr(this, "popovertargetaction") || "").toLowerCase(); return v === "show" || v === "hide" ? v : "toggle"; }, set popoverTargetAction(v) { put(this, "popovertargetaction", v); },
    get command() { return attr(this, "command") || ""; }, set command(v) { put(this, "command", v); },
    get formAction() { const v = attr(this, "formaction"); return v ? new URL(v, document.baseURI).href : document.URL; }, set formAction(v) { put(this, "formaction", v); },
  });
  for (const k of ["username", "password", "port"]) Object.defineProperty(HTMLAnchorElement.prototype, k, { get() { const u = this._u(); return u ? u[k] : ""; }, set(v) { this._put(k, v); }, configurable: true });
  for (const k of ["pathname", "hostname", "host", "hash", "search", "protocol"]) { const d = Object.getOwnPropertyDescriptor(HTMLAnchorElement.prototype, k); Object.defineProperty(HTMLAnchorElement.prototype, k, { ...d, set(v) { this._put(k, v); } }); }
  add(HTMLAnchorElement, { _put(k, v) { const u = this._u(); if (u) { u[k] = v; this.href = u.href; } }, get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  // Lists of words in an attribute.
  const tokens = (cls, name, a, known) => {
    const kept = new WeakMap();
    Object.defineProperty(cls.prototype, name, { get() { let l = kept.get(this); if (!l) { kept.set(this, (l = new DOMTokenList(this, a))); if (known) Object.defineProperty(l, "supports", { value: (t) => known.includes(String(t).toLowerCase()) }); } return l; }, set(v) { put(this, a, v); }, configurable: true });
  };
  const LINKS = names("stylesheet alternate icon preload modulepreload dns-prefetch preconnect prefetch");
  tokens(HTMLAnchorElement, "relList", "rel", names("noopener noreferrer nofollow external")); tokens(HTMLFormElement, "relList", "rel", names("noopener noreferrer")); tokens(C.HTMLLinkElement, "relList", "rel", LINKS);
  tokens(C.HTMLIFrameElement, "sandbox", "sandbox"); tokens(C.HTMLOutputElement, "htmlFor", "for"); tokens(Element, "part", "part");
  add(DOMTokenList, { keys() { return this._get().keys(); }, values() { return this._get().values(); }, entries() { return this._get().entries(); }, supports() { throw new TypeError("This list has no words of its own"); } });
  add(C.HTMLTitleElement, { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
  const real = (el, a, usual) => { const v = parseFloat(attr(el, a)); return isNaN(v) ? usual : v; };
  add(C.HTMLProgressElement, { get max() { const m = real(this, "max", 1); return m > 0 ? m : 1; }, set max(v) { put(this, "max", v); }, get value() { return Math.min(this.max, Math.max(0, real(this, "value", 0))); }, set value(v) { put(this, "value", v); }, get position() { return attr(this, "value") === null ? -1 : this.value / this.max; } });
  add(C.HTMLMeterElement, {
    get min() { return real(this, "min", 0); }, set min(v) { put(this, "min", v); }, get max() { return Math.max(this.min, real(this, "max", 1)); }, set max(v) { put(this, "max", v); },
    get value() { return Math.min(this.max, Math.max(this.min, real(this, "value", 0))); }, set value(v) { put(this, "value", v); }, get low() { return real(this, "low", this.min); }, set low(v) { put(this, "low", v); },
    get high() { return real(this, "high", this.max); }, set high(v) { put(this, "high", v); }, get optimum() { return real(this, "optimum", (this.min + this.max) / 2); }, set optimum(v) { put(this, "optimum", v); },
  });
  add(C.HTMLLIElement, { get value() { return parseInt(attr(this, "value"), 10) || 0; }, set value(v) { put(this, "value", Math.trunc(v) || 0); } });
  add(HTMLImageElement, { get loading() { return /^lazy$/i.test(attr(this, "loading") || "") ? "lazy" : "eager"; }, set loading(v) { put(this, "loading", v); }, get x() { return Math.round(this.getBoundingClientRect().x + page.scrollX()); }, get y() { return Math.round(this.getBoundingClientRect().y + nat.env("scrollY")); } });
  add(C.HTMLMapElement, { get areas() { return page.elements(nat.qsa(this[ID], "area")); } });
  // What a custom element knows about itself.
  const internals = new WeakMap();
  // The states it says it is in, for `:state()`.
  class CustomStateSet extends Set {
    #el;
    constructor(k, el) { if (k !== ID) throw new TypeError("Illegal constructor"); super(); this.#el = el; }
    add(v) { v = String(v); if (this.#el && !this.has(v)) nat.shadow("state", this.#el[ID], v, true); return super.add(v); }
    delete(v) { v = String(v); if (this.has(v)) nat.shadow("state", this.#el[ID], v, false); return super.delete(v); }
    clear() { for (const v of [...this]) this.delete(v); }
    get [Symbol.toStringTag]() { return "CustomStateSet"; }
  }
  const FLAGS = ["valueMissing", "typeMismatch", "patternMismatch", "tooLong", "tooShort", "rangeUnderflow", "rangeOverflow", "stepMismatch", "badInput", "customError"];
  class ElementInternals {
    #el; #error = ""; #flags = {}; #states; #anchor = null; #validity;
    constructor(k, el) {
      if (k !== ID) throw new TypeError("Illegal constructor");
      this.#el = el;
      this.#states = new CustomStateSet(ID, el);
      const flags = () => this.#flags;
      this.#validity = Object.create(ValidityState.prototype, Object.fromEntries([...FLAGS.map((f) => [f, { get: () => !!flags()[f], enumerable: true }]), ["valid", { get: () => !FLAGS.some((f) => flags()[f]), enumerable: true }]]));
    }
    #formed() { if (!page.components().stateOf(this.#el)?.def.formAssociated) throw new DOMException("The element isn't one that belongs to forms", "NotSupportedError"); return this.#el; }
    get shadowRoot() { return page.components().any() ? wrap(nat.rootIn(this.#el[ID])) : null; }
    get form() { return page.components().formOf(this.#formed()); }
    get labels() { const el = this.#formed(); return list([...el.getRootNode().querySelectorAll("label")].filter((l) => l.control === el).map((l) => l[ID])); }
    get states() { return this.#states; }
    get willValidate() { const el = this.#formed(); return !(page.components().isOff(el) || el.hasAttribute("readonly") || el.closest("datalist")); }
    get validity() { this.#formed(); return this.#validity; }
    get validationMessage() { this.#formed(); return this.#error; }
    setValidity(flags, message, anchor) {
      const el = this.#formed(), now = {};
      for (const f of FLAGS) now[f] = !!(flags && flags[f]);
      const wrong = FLAGS.some((f) => now[f]);
      if (wrong && (message === undefined || String(message) === "")) throw new TypeError("A message is needed");
      if (anchor !== undefined && (!(anchor instanceof HTMLElement) || !(function in_(n) { for (; n; n = n.parentNode || (page.components().isShadow(n) ? page.components().hostOf(n) : null)) if (n === el) return n !== anchor; return false; })(anchor))) { if (!(anchor instanceof HTMLElement)) throw new TypeError("The value is not an element"); if (anchor !== el) throw new DOMException("The place is not in the element", "NotFoundError"); }
      this.#flags = now;
      this.#anchor = anchor || null;
      this.#error = wrong ? String(message) : "";
    }
    setFormValue(v) { const el = this.#formed(); values.set(el, v === null || v === undefined ? [] : v instanceof page.FormData ? [...v] : v); }
    checkValidity() { const el = this.#formed(); return !this.willValidate || this.#validity.valid || (complain(el), false); }
    reportValidity() { return this.checkValidity(); }
  }
  {
    const aria = "Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy Checked ColCount ColIndex ColIndexText ColSpan Current Description Disabled Expanded HasPopup Hidden Invalid KeyShortcuts Label Level Live Modal MultiLine MultiSelectable Orientation Placeholder PosInSet Pressed ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText".split(" ");
    const said = new WeakMap();
    for (const k of ["role", ...aria.map((a) => "aria" + a)]) Object.defineProperty(ElementInternals.prototype, k, { get() { return said.get(this)?.[k] ?? null; }, set(v) { if (!said.has(this)) said.set(this, {}); said.get(this)[k] = v === null || v === undefined ? null : String(v); }, configurable: true, enumerable: true });
  }
  const values = new WeakMap();
  add(HTMLElement, { attachInternals() { const c = page.components().stateOf(this); if (!c || c.def.noInternals || c.def.name !== c.def.local || !/^(custom|precustomized)$/.test(c.state) || internals.has(this)) throw new DOMException("The element has none, or gave them already", "NotSupportedError"); const i = new ElementInternals(ID, this); internals.set(this, i); return i; } });
  // What custom elements add to a form's data.
  const extra = (form) => page.components().facesIn(form.getRootNode()).filter((e) => page.components().formOf(e) === form && !page.components().isOff(e) && values.has(e)).flatMap((e) => { const v = values.get(e), name = attr(e, "name"); return Array.isArray(v) ? v : name ? [[name, v]] : []; });

  // -------------------------------------------------------------- the rest
  constants(Node, { ENTITY_REFERENCE_NODE: 5, ENTITY_NODE: 6, NOTATION_NODE: 12, DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32 });
  constants(more.api.WheelEvent, { DOM_DELTA_PIXEL: 0, DOM_DELTA_LINE: 1, DOM_DELTA_PAGE: 2 });
  constants(KeyboardEvent, { DOM_KEY_LOCATION_STANDARD: 0, DOM_KEY_LOCATION_LEFT: 1, DOM_KEY_LOCATION_RIGHT: 2, DOM_KEY_LOCATION_NUMPAD: 3 });
  const codes = {};
  names("INDEX_SIZE DOMSTRING_SIZE HIERARCHY_REQUEST WRONG_DOCUMENT INVALID_CHARACTER NO_DATA_ALLOWED NO_MODIFICATION_ALLOWED NOT_FOUND NOT_SUPPORTED INUSE_ATTRIBUTE INVALID_STATE SYNTAX INVALID_MODIFICATION NAMESPACE INVALID_ACCESS VALIDATION TYPE_MISMATCH SECURITY NETWORK ABORT URL_MISMATCH QUOTA_EXCEEDED TIMEOUT INVALID_NODE_TYPE DATA_CLONE").forEach((k, i) => { codes[k + "_ERR"] = i + 1; });
  constants(DOMException, codes);
  const inBox = (e, x) => { const t = e.target instanceof Element ? nat.rect(e.target[ID]) : null; return t ? (x ? e.clientX - t[0] - (e.target.clientLeft || 0) : e.clientY - t[1] - (e.target.clientTop || 0)) : x ? e.pageX : e.pageY; };
  add(MouseEvent, {
    get x() { return this.clientX; }, get y() { return this.clientY; }, get screenX() { return this.clientX; }, get screenY() { return this.clientY; },
    get offsetX() { return inBox(this, true); }, get offsetY() { return inBox(this, false); }, get layerX() { return this.pageX; }, get layerY() { return this.pageY; }, get movementX() { return this._mx || 0; }, get movementY() { return this._my || 0; },
    get which() { return this.type.endsWith("move") && !this.buttons ? 0 : this.button + 1; }, get fromElement() { return this.relatedTarget; }, get toElement() { return this.target; },
    getModifierState: KeyboardEvent.prototype.getModifierState,
  });
  add(more.api.WheelEvent, { get wheelDelta() { return -this.deltaY; }, get wheelDeltaY() { return -this.deltaY; }, get wheelDeltaX() { return -this.deltaX; } });
  const mark = (el, w) => { const f = document.createDocumentFragment(); nat.setInnerHTML(f[ID], String(w), true); return f; };
  add(Element, { getHTML() { return this.innerHTML; }, setHTMLUnsafe(h) { this.innerHTML = h; }, scrollIntoViewIfNeeded() { this.scrollIntoView(); }, moveBefore: undefined });
  delete Element.prototype.moveBefore;
  add(Document, {
    get pictureInPictureEnabled() { return false; },
    queryCommandSupported(c) { return /^(copy|cut)$/i.test(c); }, queryCommandEnabled(c) { return /^(copy|cut)$/i.test(c) && !!nat.env("byHand"); }, queryCommandState() { return false; }, queryCommandIndeterm() { return false; }, queryCommandValue() { return ""; },
    get plugins() { return this.embeds; }, hasStorageAccess() { return Promise.resolve(true); },
  });
  add(more.api.CompositionEvent, { initCompositionEvent(t, b, c, v, d) { this.initUIEvent(t, b, c, v); this.data = d; } });

  // Matrices, as `transform` has them.
  class DOMMatrixReadOnly {
    constructor(init) {
      let l = [1, 0, 0, 1, 0, 0];
      if (typeof init === "string") {
        const p = /^\s*matrix(3d)?\(([^)]*)\)\s*$/.exec(init);
        if (p) l = p[2].split(",").map(Number); else if (!/^\s*(none)?\s*$/.test(init)) { let m = new DOMMatrix(); for (const [, f, a] of init.matchAll(/(\w+)\(([^)]*)\)/g)) { const v = a.split(",").map(parseFloat); if (/^translate/.test(f)) m = m.translate(f === "translateY" ? 0 : v[0], f === "translateY" ? v[0] : v[1] || 0); else if (/^scale/.test(f)) m = m.scale(f === "scaleY" ? 1 : v[0], f === "scaleX" ? 1 : v[1] ?? v[0]); else if (/^rotate/.test(f)) m = m.rotate(/rad\s*$/.test(a) ? (v[0] * 180) / Math.PI : /turn\s*$/.test(a) ? v[0] * 360 : v[0]); else throw new DOMException("CoGgg doesn't read " + f + " here", "SyntaxError"); } l = m._m; }
      } else if (init) l = [...init];
      if (l.length === 6) l = [l[0], l[1], 0, 0, l[2], l[3], 0, 0, 0, 0, 1, 0, l[4], l[5], 0, 1];
      if (l.length !== 16) throw new TypeError("A matrix has 6 or 16 numbers");
      Object.defineProperty(this, "_m", { value: l.map(Number), writable: true });
    }
    static fromMatrix(m) { return new this(m._m || [m.a ?? m.m11 ?? 1, m.b ?? m.m12 ?? 0, m.c ?? m.m21 ?? 0, m.d ?? m.m22 ?? 1, m.e ?? m.m41 ?? 0, m.f ?? m.m42 ?? 0]); }
    static fromFloat32Array(a) { return new this(a); } static fromFloat64Array(a) { return new this(a); }
    get is2D() { const m = this._m; return [2, 3, 6, 7, 8, 9, 11, 14].every((i) => m[i] === 0) && m[10] === 1 && m[15] === 1; }
    get isIdentity() { return this._m.every((v, i) => v === (i % 5 ? 0 : 1)); }
    // First `o`, then this.
    multiply(o) { const a = this._m, b = DOMMatrixReadOnly.fromMatrix(o || {})._m, r = []; for (let c = 0; c < 4; c++) for (let w = 0; w < 4; w++) r.push(a[w] * b[c * 4] + a[4 + w] * b[c * 4 + 1] + a[8 + w] * b[c * 4 + 2] + a[12 + w] * b[c * 4 + 3]); return new DOMMatrix(r); }
    translate(x = 0, y = 0, z = 0) { return this.multiply({ _m: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1] }); }
    scale(x = 1, y = x, z = 1, ox = 0, oy = 0, oz = 0) { return this.translate(ox, oy, oz).multiply({ _m: [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1] }).translate(-ox, -oy, -oz); }
    rotate(x = 0, y, z) { return y === undefined && z === undefined ? this.rotateAxisAngle(0, 0, 1, x) : this.rotateAxisAngle(0, 0, 1, z || 0).rotateAxisAngle(0, 1, 0, y || 0).rotateAxisAngle(1, 0, 0, x); }
    rotateAxisAngle(x = 0, y = 0, z = 0, deg = 0) { const n = Math.hypot(x, y, z) || 1, a = (deg * Math.PI) / 180, s = Math.sin(a), c = Math.cos(a), t = 1 - c; x /= n; y /= n; z /= n; return this.multiply({ _m: [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0, t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0, t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0, 0, 0, 0, 1] }); }
    skewX(d = 0) { return this.multiply({ _m: [1, 0, 0, 0, Math.tan((d * Math.PI) / 180), 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] }); }
    skewY(d = 0) { return this.multiply({ _m: [1, Math.tan((d * Math.PI) / 180), 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] }); }
    flipX() { return this.scale(-1, 1); } flipY() { return this.scale(1, -1); }
    inverse() {
      if (this.is2D) { const { a, b, c, d, e, f } = this, det = a * d - b * c; if (!det) return new DOMMatrix(Array(16).fill(NaN)); return new DOMMatrix([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det].map((v) => v + 0)); }
      // Gauss-Jordan on the rows of [this | 1].
      const a = [0, 1, 2, 3].map((r) => [...this._m.slice(r * 4, r * 4 + 4), ...[0, 1, 2, 3].map((c) => +(c === r))]);
      for (let c = 0; c < 4; c++) {
        const p = [c, ...[1, 2, 3].map((k) => c + k).filter((r) => r < 4)].reduce((x, y) => (Math.abs(a[y][c]) > Math.abs(a[x][c]) ? y : x));
        if (!a[p][c]) return new DOMMatrix(Array(16).fill(NaN));
        [a[c], a[p]] = [a[p], a[c]];
        const d = a[c][c];
        a[c] = a[c].map((v) => v / d);
        for (let r = 0; r < 4; r++) if (r !== c) { const f = a[r][c]; a[r] = a[r].map((v, k) => v - f * a[c][k]); }
      }
      return new DOMMatrix(a.flatMap((r) => r.slice(4)).map((v) => v + 0));
    }
    transformPoint(p = {}) { const m = this._m, { x = 0, y = 0, z = 0, w = 1 } = p, at = (i) => m[i] * x + m[4 + i] * y + m[8 + i] * z + m[12 + i] * w; return new more.api.DOMPoint(at(0), at(1), at(2), at(3)); }
    toFloat32Array() { return new Float32Array(this._m); } toFloat64Array() { return new Float64Array(this._m); }
    toString() { const m = this._m; return this.is2D ? `matrix(${[m[0], m[1], m[4], m[5], m[12], m[13]].join(", ")})` : `matrix3d(${m.join(", ")})`; }
    toJSON() { const o = {}; for (const k of [..."abcdef", ...cellNames, "is2D", "isIdentity"]) o[k] = this[k]; return o; }
  }
  class DOMMatrix extends DOMMatrixReadOnly {
    setMatrixValue(t) { this._m = new DOMMatrix(t)._m; return this; }
    preMultiplySelf(o) { this._m = DOMMatrixReadOnly.fromMatrix(o).multiply(this)._m; return this; }
    invertSelf() { this._m = this.inverse()._m; return this; }
  }
  for (const k of names("multiply translate scale rotate rotateAxisAngle skewX skewY")) Object.defineProperty(DOMMatrix.prototype, k + "Self", { value(...a) { this._m = this[k](...a)._m; return this; }, writable: true, configurable: true });
  const cellNames = [1, 2, 3, 4].flatMap((r) => [1, 2, 3, 4].map((c) => "m" + r + c));
  [...cellNames.map((k, i) => [k, i]), ["a", 0], ["b", 1], ["c", 4], ["d", 5], ["e", 12], ["f", 13]].forEach(([k, i]) => { Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this._m[i]; }, configurable: true }); Object.defineProperty(DOMMatrix.prototype, k, { get() { return this._m[i]; }, set(v) { this._m[i] = Number(v); }, configurable: true }); });

  return {
    api: { ValidityState, RadioNodeList, HTMLFormControlsCollection, HTMLOptionsCollection, FileList, AbstractRange, StaticRange, Range, Selection, ElementInternals, CustomStateSet, CustomStateSet: Set, DOMMatrixReadOnly, DOMMatrix, WebKitCSSMatrix: DOMMatrix },
    selection, marks, tell, press, extra, texts, full: fullNow, unfull,
  };
};
