// Editing in the page (4.1): `contenteditable`, `designMode`, what keys and
// input methods do there, `execCommand`, undo.
//
// Every change goes through the few steps under "steps", which remember how
// to take themselves back. A change is announced with `beforeinput`; a page
// that wants to do it by itself cancels that. Afterwards comes `input`.
globalThis.__c_edit = function (nat, page) {
  "use strict";
  const { ID, document, wrap, Node, Element, HTMLElement, Document, Range, StaticRange, selection, setMarks, isUp, InputEvent, CompositionEvent, DataTransfer, dispatchEvent, DOMException, out, focusedNow, addTimer } = page;
  const add = (cls, from) => { const all = Object.getOwnPropertyDescriptors(from); for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], enumerable: false }); };
  const BLOCK = /^(address|article|aside|blockquote|body|caption|center|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|h[1-6]|header|hgroup|hr|html|li|main|menu|nav|ol|p|pre|section|summary|table|tbody|td|tfoot|th|thead|tr|ul)$/;
  // What a paragraph that is split or joined stays inside of.
  const LIMIT = /^(blockquote|body|caption|details|dialog|fieldset|figure|form|main|section|article|aside|header|footer|nav|table|tbody|td|tfoot|th|thead|tr|ol|ul|dl|dir|menu)$/;
  const CELL = "td, th, caption, table";
  // Elements that stand for themselves: nobody types into them.
  const THING = /^(img|video|audio|canvas|iframe|object|embed|hr|input|button|select|textarea|svg|math|progress|meter)$/;

  const isText = (n) => n !== null && n !== undefined && n.nodeType === 3;
  const isElement = (n) => n !== null && n !== undefined && n.nodeType === 1;
  const isBr = (n) => isElement(n) && n.localName === "br";
  const indexOf = (n) => nat.children(n.parentNode[ID]).indexOf(n[ID]);
  const css = (e, name) => nat.computed(e[ID], name) || "";
  const isBlock = (n) => isElement(n) && (BLOCK.test(n.localName) || (!/^(a|abbr|b|big|br|cite|code|del|em|font|i|img|ins|kbd|label|mark|q|s|small|span|strike|strong|sub|sup|tt|u|var)$/.test(n.localName) || n.hasAttribute("style") || n.hasAttribute("class")) && /^(block|flex|grid|list-item|table|flow-root)/.test(css(n, "display")));
  const editing = (n) => { while (n && n.nodeType !== 1 && n.nodeType !== 3) n = n.nodeType === 9 ? n.body : n.parentNode; if (!n) return [null, false]; const [h, plain] = nat.editing(n[ID]); return [h < 0 ? null : wrap(h), plain]; };
  const hostOf = (n) => editing(n)[0];
  const isIsland = (n) => { if (!isElement(n) || n.getAttribute("contenteditable") === null || !n.parentNode) return false; const h = hostOf(n.parentNode); return h !== null && hostOf(n) !== h; };
  const isThing = (n) => isElement(n) && (THING.test(n.localName) || isIsland(n));
  const keeps = (n) => { const e = isElement(n) ? n : n.parentNode; return /^(pre|break-spaces)/.test(css(e, "white-space")); };
  const inside = (top, n) => n && top.contains(n);

  // ---------------------------------------------------------------- places
  // The host that has the caret, if it has the keyboard too.
  const active = () => { const n = selection.focusNode; const h = n && hostOf(n); return h && h.contains(selection.anchorNode) ? h : null; };
  const put = (n, o, up = false) => setMarks(n, o, n, o, up);
  const here = () => [selection.focusNode, selection.focusOffset];
  const bounds = () => { const r = selection.getRangeAt(0); return [r.startContainer, r.startOffset, r.endContainer, r.endOffset]; };
  const blockOf = (n, host) => { while (n !== host && !isBlock(n)) n = n.parentNode; return n; };
  const BY = { character: 0, word: 1, line: 2, lineboundary: 3, paragraphboundary: 4, sentence: 4, sentenceboundary: 4, paragraph: 4, documentboundary: 5 };
  const step = ([n, o, up], by, on, x, host) => { const r = nat.caretStep(n[ID], o, up || false, BY[by], on, x, host ? host[ID] : -1); return r && [wrap(r[0]), r[1], r[2]]; };
  const first = (n) => { while (n.firstChild && !isThing(n)) n = n.firstChild; return n; };
  const last = (n) => { while (n.lastChild && !isThing(n)) n = n.lastChild; return n; };
  // The next node after all that is in `n`, and the one before it.
  const after = (n, top) => { while (n !== top && !n.nextSibling) n = n.parentNode; return n === top ? null : n.nextSibling; };
  const before = (n, top) => { while (n !== top && !n.previousSibling) n = n.parentNode; return n === top ? null : n.previousSibling; };
  // Whether anything of `n` can be seen.
  const shows = (n) => {
    if (isText(n)) return keeps(n) ? n.data.length > 0 : /[^ \t\n\r\f]/.test(n.data);
    if (!isElement(n)) return false;
    if (isThing(n) || isBr(n)) return true;
    for (let c = n.firstChild; c; c = c.nextSibling) if (shows(c)) return true;
    return false;
  };
  const isBlank = (b) => { const l = []; const look = (n) => { for (let c = n.firstChild; c; c = c.nextSibling) { if (isText(c) ? shows(c) : isElement(c) && (isThing(c) || isBr(c))) l.push(c); else if (isElement(c)) look(c); } }; look(b); return l.length === 0 || (l.length === 1 && isBr(l[0])); };
  // What is before or after a place in the same line of text: a letter,
  // "" for the edge of the paragraph or a line break.
  const beside = (n, o, on, host) => {
    const b = blockOf(n, host);
    if (isText(n)) { const c = on ? n.data[o] : n.data[o - 1]; if (c !== undefined) return c; }
    let at = isText(n) ? n : (on ? n.childNodes[o] : n.childNodes[o - 1]);
    if (at && at !== n) at = on ? first(at) : last(at);
    else { at = at === n ? n : on ? n.lastChild || n : n.firstChild || n; at = on ? after(at, b) : before(at, b); at = at && (on ? first(at) : last(at)); }
    while (at) {
      if (isBr(at) || isBlock(at) || blockOf(at, host) !== b) return "";
      if (isThing(at)) return "\ufffc";
      if (isText(at) && at.data) return on ? at.data[0] : at.data[at.data.length - 1];
      at = on ? after(at, b) : before(at, b);
      at = at && (on ? first(at) : last(at));
    }
    return "";
  };
  const atEnd = (n, o, b, host) => { const w = document.createRange(); w.setStart(n, o); w.setEnd(b, b.childNodes.length); return !seen(w); };
  const atStart = (n, o, b) => { const w = document.createRange(); w.setStart(b, 0); w.setEnd(n, o); return !seen(w, true); };
  // Whether a range has anything in it that shows; a line break at the very
  // end of a paragraph doesn't.
  const seen = (r, all) => { const f = r.cloneContents(); const l = []; const look = (n) => { for (let c = n.firstChild; c; c = c.nextSibling) { if (isText(c)) { if (/[^ \t\n\r\f]/.test(c.data) || (keeps(r.startContainer) && c.data)) l.push(c); } else if (isElement(c)) { if (THING.test(c.localName) || isBr(c) || c.getAttribute("contenteditable") === "false") l.push(c); else look(c); } } }; look(f); return all ? l.length > 0 : l.some((n) => !isBr(n)) || l.length > 1; };

  // ----------------------------------------------------------------- steps
  // Each change is written down with what takes it back.
  let act = null;
  const stacks = new WeakMap();
  const stackOf = (h) => { let s = stacks.get(h); if (!s) stacks.set(h, (s = { undo: [], redo: [] })); return s; };
  const note = (s) => { if (act) act.steps.push(s); };
  const drop = (n) => { const p = n.parentNode; if (!p) return; note({ how: "out", p, n, b: n.nextSibling }); p.removeChild(n); };
  const place = (p, n, b = null) => { if (n.parentNode) drop(n); note({ how: "in", p, n, b }); p.insertBefore(n, b); return n; };
  const write = (t, at, gone, come) => { const old = t.data.slice(at, at + gone); if (old === come) return; note({ how: "text", t, at, old, come }); t.replaceData(at, gone, come); };
  const attr = (e, k, v) => { const old = e.getAttribute(k); if (old === v) return; note({ how: "attr", e, k, old, v }); if (v === null) e.removeAttribute(k); else e.setAttribute(k, v); };
  const back = (s) => {
    if (s.how === "in") { if (s.n.parentNode !== s.p) return false; s.p.removeChild(s.n); return true; }
    if (s.how === "out") { if (s.n.parentNode || (s.b && s.b.parentNode !== s.p)) return false; s.p.insertBefore(s.n, s.b); return true; }
    if (s.how === "text") { if (s.t.data.slice(s.at, s.at + s.come.length) !== s.come) return false; s.t.replaceData(s.at, s.come.length, s.old); return true; }
    if (s.old === null) s.e.removeAttribute(s.k); else s.e.setAttribute(s.k, s.old);
    return true;
  };
  const again = (s) => {
    if (s.how === "in") { if (s.n.parentNode || (s.b && s.b.parentNode !== s.p)) return false; s.p.insertBefore(s.n, s.b); return true; }
    if (s.how === "out") { if (s.n.parentNode !== s.p) return false; s.p.removeChild(s.n); return true; }
    if (s.how === "text") { if (s.t.data.slice(s.at, s.at + s.old.length) !== s.old) return false; s.t.replaceData(s.at, s.old.length, s.come); return true; }
    if (s.v === null) s.e.removeAttribute(s.k); else s.e.setAttribute(s.k, s.v);
    return true;
  };
  const marks = () => (selection.rangeCount ? [selection.anchorNode, selection.anchorOffset, selection.focusNode, selection.focusOffset] : null);
  const restore = (m) => { if (m && m[0].isConnected && m[2].isConnected) { const size = (n, o) => Math.min(o, isText(n) ? n.data.length : n.childNodes.length); setMarks(m[0], size(m[0], m[1]), m[2], size(m[2], m[3])); } };
  const MOST = 500;
  // Nobody types between the items of a list or the cells of a table: places
  // there stand for the nearest inside of one.
  const FRAME = /^(ul|ol|dl|table|thead|tbody|tfoot|tr|colgroup)$/;
  const settled = (n, o, on) => {
    while (isElement(n) && FRAME.test(n.localName)) {
      const c = on ? n.childNodes[o] || n.lastChild : n.childNodes[o - 1] || n.firstChild;
      if (!c) return [n, o];
      const inner = on === (c === n.childNodes[o] || c === n.childNodes[o - 1]) || c !== n.lastChild ? on : !on;
      [n, o] = isElement(c) && FRAME.test(c.localName) ? [c, inner ? 0 : c.childNodes.length] : inner ? start(c) : end(c);
      on = inner;
    }
    return [n, o];
  };
  const settle = () => {
    if (!selection.rangeCount) return;
    const [a, i, b, j] = bounds(), flat = selection.isCollapsed;
    const x = settled(a, i, true), y = flat ? x : settled(b, j, false);
    if (x[0] === a && x[1] === i && y[0] === b && y[1] === j) return;
    const r = document.createRange();
    r.setStart(...x); r.setEnd(...y);
    if (r.startContainer !== x[0] || r.startOffset !== x[1]) return put(...y);
    setMarks(...x, ...y);
  };
  // Run `f` as one change. Typing goes on with the change before it.
  const change = (host, kind, f) => {
    if (act) return f();
    act = { steps: [], from: marks(), to: null, kind };
    const own = act;
    // What can't be done as a whole isn't done at all.
    try { settle(); f(); } catch (e) { for (const x of own.steps.reverse()) back(x); restore(own.from); throw e; } finally { act = null; }
    if (!own.steps.length) return false;
    own.to = marks();
    const s = stackOf(host), was = s.undo[s.undo.length - 1];
    s.redo = [];
    const same = (a, b) => a && b && a.every((x, i) => x === b[i]);
    if (was && kind && was.kind === kind && !was.closed && same(was.to, own.from)) { was.steps.push(...own.steps); was.to = own.to; }
    else { s.undo.push(own); if (s.undo.length > MOST) s.undo.shift(); }
    return true;
  };
  const history = (host, undo) => {
    const s = stackOf(host), from = undo ? s.undo : s.redo, to = undo ? s.redo : s.undo;
    const c = from.pop();
    if (!c) return false;
    const l = undo ? [...c.steps].reverse() : c.steps;
    // The page has changed something in between: there is no way back.
    for (const x of l) if (!(undo ? back(x) : again(x))) { out('log', 'LOST ' + undo + ' ' + x.how + ' ' + (x.n || x.t || x.e).nodeName + ':' + (x.n || x.t || x.e).textContent + ' in ' + (x.p ? x.p.nodeName + ':' + x.p.innerHTML : '') + ' now ' + ((x.n || x.t).parentNode || {}).outerHTML + ' b ' + (x.b && x.b.nodeName + ' ' + (x.b.parentNode === x.p)) + ' at ' + x.at + ' old ' + x.old + ' come ' + x.come + ' #' + l.indexOf(x) + '/' + l.length + ' ' + l.map((y) => y.how + ' ' + (y.n || y.t || y.e).nodeName).join()); s.undo = []; s.redo = []; return false; }
    c.closed = true;
    to.push(c);
    restore(undo ? c.from : c.to);
    return true;
  };

  // ------------------------------------------------- moving parts about
  const make = (tag) => document.createElement(tag);
  const copyOf = (e) => { const c = e.cloneNode(false); c.removeAttribute("id"); return c; };
  // Give a paragraph with nothing in it a line to stand on.
  const fill = (b) => { if (isElement(b) && !shows(b) && !THING.test(b.localName)) { for (const c of [...b.childNodes]) if (isText(c) && !c.data) drop(c); let at = b; while (isElement(at.firstChild) && !isBlock(at.firstChild) && at.childNodes.length === 1) at = at.firstChild; place(at, make("br")); return true; } return false; };
  const unwrap = (e) => { const p = e.parentNode, l = [...e.childNodes]; for (const c of l) place(p, c, e); drop(e); return l; };
  const rename = (e, tag, bare) => { const n = make(tag); if (!bare) for (const a of e.getAttributeNames()) n.setAttribute(a, e.getAttribute(a)); place(e.parentNode, n, e); for (const c of [...e.childNodes]) place(n, c); drop(e); return n; };
  // Cut a text in two; the second part comes back.
  const cutText = (t, at) => { const n = document.createTextNode(t.data.slice(at)); write(t, at, t.data.length - at, ""); place(t.parentNode, n, t.nextSibling); return n; };
  // Take all after a place in `top` into a copy of `top`, which isn't in the
  // page yet.
  const splitOff = (top, n, o) => {
    let e = n, at = o;
    if (isText(n)) {
      e = n.parentNode;
      if (o >= n.data.length) at = indexOf(n) + 1; else if (o === 0) at = indexOf(n); else at = indexOf(cutText(n, o));
    }
    let right = null;
    for (;;) {
      const moving = [...e.childNodes].slice(at);
      const c = moving.length || right || e === top ? copyOf(e) : null;
      if (c) { if (right) place(c, right); for (const m of moving) place(c, m); }
      if (e === top) return c;
      right = c;
      at = indexOf(e) + 1;
      const p = e.parentNode;
      if (!e.firstChild) { at--; drop(e); }
      e = p;
    }
  };
  // Put what is typed next to the caret into a text.
  const intoText = (n, o, host) => {
    if (isText(n)) return [n, o];
    const prev = n.childNodes[o - 1], next = n.childNodes[o];
    const inline = (x) => x && !isBlock(x) && !isThing(x) && !isBr(x);
    if (inline(prev)) { const t = last(prev); if (isText(t)) return [t, t.data.length]; }
    if (inline(next)) { const t = first(next); if (isText(t)) return [t, 0]; }
    const t = document.createTextNode("");
    // The line break that kept the line open isn't needed any more.
    const br = isBr(next) && atEnd(n, o + 1, blockOf(n, host), host) ? next : null;
    place(n, t, next || null);
    if (br) drop(br);
    return [t, 0];
  };
  // Two spaces side by side, or one at an end, would not show.
  const balance = (t, from, to, host) => {
    if (keeps(t)) return;
    const gap = (c) => c === " " || c === "\u00a0";
    while (from > 0 && gap(t.data[from - 1])) from--;
    while (to < t.data.length && gap(t.data[to])) to++;
    const s = t.data.slice(from, to), before = from ? t.data[from - 1] : beside(t, 0, false, host), next = to < t.data.length ? t.data[to] : beside(t, t.data.length, true, host);
    const good = s.replace(/[ \u00a0]+/g, (run, at) => {
      let lost = at === 0 && (before === "" || before === " "), r = "";
      for (let i = 0; i < run.length; i++) {
        const end = at + i + 1 === s.length && next === "";
        if (lost || end) { r += "\u00a0"; lost = false; } else { r += " "; lost = true; }
      }
      return r;
    });
    // Only the letters that differ, so that carets stay where they are.
    for (let i = 0; i < s.length; i++) if (good[i] !== s[i]) { const m = marks(); write(t, from + i, 1, good[i]); restore(m); }
  };

  // -------------------------------------------------------------- deleting
  // Styles for what is typed next, chosen with nothing marked, or of what
  // was just deleted.
  let next = null;
  const styleNext = (name, on) => { next = next || new Map(); next.set(name, on); };
  // Take out what is between two places and join what is left of the first
  // paragraph and the last. The caret goes to where it was.
  const erase = (a, i, b, j, host) => {
    if (a === b && i === j) return put(a, i);
    const from = blockOf(a, host), to = blockOf(b, host);
    if (a === b && isText(a)) write(a, i, j - i, "");
    else {
      // Whole nodes between them.
      const whole = [];
      let n = isText(a) ? after(a, host) : a.childNodes[i] || (a === host ? null : after(a, host));
      const stop = isText(b) ? b : b.childNodes[j] || null;
      while (n && n !== stop) {
        if (n === b || n.contains(b) || (stop && n.contains(stop))) { if (!stop && n === b && !n.childNodes[0]) break; if (!n.firstChild) break; n = n.firstChild; continue; }
        if (!stop && !b.contains(n) && (b.compareDocumentPosition(n) & 4)) break;
        whole.push(n);
        n = after(n, host);
      }
      if (isText(a)) write(a, i, a.data.length - i, "");
      if (isText(b)) write(b, 0, j, "");
      // Cells stay where they are, empty.
      for (const n of whole) if (isElement(n) && /^(td|th)$/.test(n.localName) && !(whole.includes(n.parentNode))) { for (const c of [...n.childNodes]) drop(c); fill(n); } else drop(n);
      // What had the end of it is gone, too, if nothing is left in there.
      for (let n = b; n !== host && n.isConnected && !isBlock(n) && !n.contains(a) && (isText(n) ? !n.data : !n.firstChild); ) { const p = n.parentNode; drop(n); n = p; }
      if (!isText(a)) i = Math.min(i, a.childNodes.length);
    }
    const cell = (n) => { const e = isElement(n) ? n : n.parentNode; const c = e.closest(CELL); return c && host.contains(c) ? c : null; };
    if (from !== to && to.isConnected && from.isConnected && cell(from) === cell(to)) join(from, to, host);
    // Elements around nothing go, but not what they say of the next letters.
    let [n, o] = [a, Math.min(i, isText(a) ? a.data.length : a.childNodes.length)];
    while (n !== host && n.isConnected && !isBlock(n) && (isText(n) ? !n.data : !n.firstChild)) {
      const p = n.parentNode, k = indexOf(n), f = isElement(n) && FORMATS.find((f) => f.is(n));
      if (f) styleNext(f.name, true);
      drop(n);
      [n, o] = [p, k];
    }
    if (isText(n) && n.isConnected) { put(n, o); balance(n, Math.min(o, n.data.length), Math.min(o, n.data.length), host); }
    const home = blockOf(n, host);
    if (fill(home)) [n, o] = [last(home).parentNode, indexOf(last(home))];
    else if (!isText(n) && isBr(n.childNodes[o - 1]) && atEnd(n, o, home, host) && !isBr(n.childNodes[o])) place(n, make("br"), n.childNodes[o] || null);
    // A line that ended with a line break and has nothing after it now.
    put(n, o);
  };
  // What is in the paragraph `to` goes to the end of `from`.
  const join = (from, to, host) => {
    if (to.contains(from)) {
      // The text after `from` in what is around it, up to the next paragraph.
      let n = from;
      while (n.parentNode !== to) n = n.parentNode;
      const l = [];
      for (n = n.nextSibling; n && !isBlock(n) && !isBr(n); n = n.nextSibling) l.push(n);
      if (isBr(n)) drop(n);
      gone(from);
      for (const c of l) place(from, c);
      return;
    }
    gone(from);
    if (!isBlank(from)) gone(to);
    const inner = from.contains(to);
    let at = null;
    if (inner) { at = to; while (at.parentNode !== from) at = at.parentNode; }
    let up = to.parentNode;
    for (const c of [...to.childNodes]) { if (isBlock(c) && !inner && !LIMIT.test(from.localName) && from.localName !== "li") { place(from.parentNode, c, from.nextSibling); continue; } place(from, c, at); }
    drop(to);
    while (up !== host && up !== from && !up.contains(from) && !shows(up) && !up.firstElementChild) { const p = up.parentNode; drop(up); up = p; }
  };
  // The line break that only kept an empty line open.
  const gone = (b) => { const l = last(b); if (isBr(l) && l !== b && (isBlank(b) || atEnd(l.parentNode, indexOf(l) + 1, b))) { const r = document.createRange(); r.setStart(b, 0); r.setEndBefore(l); if (isBlank(b) || seen(r)) drop(l); } };
  const eraseMarked = (host) => { if (selection.isCollapsed) return; const [a, i, b, j] = bounds(); erase(a, i, b, j, host); };
  // How much of a letter Backspace takes: emoji go as a whole, letters made of
  // several signs lose the last one.
  const lastSign = (s) => (/\p{Extended_Pictographic}|\p{Regional_Indicator}|\ufe0f|\u20e3/u.test(s) ? s.length : [...s].pop().length);
  // The range that a key deletes, `null` for none; or what to do instead.
  const target = (host, by, on) => {
    if (!selection.isCollapsed) return bounds();
    const [n, o] = here(), at = [n, o, false];
    let to = step(at, by, on, undefined, host);
    if (by !== "character" && (!to || (to[0] === n && to[1] === o))) to = step(at, (by = "character"), on, undefined, host);
    const b = blockOf(n, host);
    const edge = !to || (blockOf(to[0], host) !== b);
    if (edge) {
      // Something that isn't text next to this paragraph.
      let e = b === host ? null : (on ? after(b, host) : before(b, host));
      while (e && !shows(e)) e = on ? after(e, host) : before(e, host);
      const x = e && (isThing(e) ? e : on ? first(e) : last(e));
      if (x && isThing(x) && (blockOf(x, host) === x || !to)) return { thing: x };
      const li = !on && b.closest("li");
      if (li && host.contains(li) && li !== host && atStart(n, o, li) && !li.previousElementSibling) return { item: li };
      if (!to) return null;
      const cell = (n) => (isElement(n) ? n : n.parentNode).closest(CELL);
      if (cell(to[0]) !== cell(n)) return isBlank(b) && b !== host && !/^t[dh]$/.test(b.localName) ? { empty: b, to } : { go: to };
    }
    if (!on && by === "character" && isText(n) && to[0] === n) return [n, o - lastSign(n.data.slice(to[1], o)), n, o];
    return on ? [n, o, to[0], to[1]] : [to[0], to[1], n, o];
  };
  const remove = (host, t) => {
    if (Array.isArray(t)) return erase(...t, host);
    if (t.thing) { const p = t.thing.parentNode, m = here(); drop(t.thing); if (p !== host) while (p.parentNode && p !== host && !shows(p) && !p.contains(m[0])) { drop(p); break; } }
    else if (t.item) outdentItem(t.item, host);
    else if (t.empty) { drop(t.empty); put(...t.to); }
    else put(...t.go);
  };

  // ---------------------------------------------------------------- typing
  const type = (text, host) => {
    eraseMarked(host);
    let [n, o] = here();
    const styles = next;
    next = null;
    // At the ends of a link, what is typed isn't part of it.
    const e = isElement(n) ? n : n.parentNode, link = e.closest("a[href]");
    if (link && link !== host && host.contains(link) && isText(n)) {
      if (atEnd(n, o, link, host)) [n, o] = [link.parentNode, indexOf(link) + 1];
      else if (atStart(n, o, link)) [n, o] = [link.parentNode, indexOf(link)];
      if (n === link.parentNode) { const t = o && n.childNodes[o - 1]; const x = n.childNodes[o]; if (isText(t) && t !== link) [n, o] = [t, t.data.length]; else if (isText(x)) [n, o] = [x, 0]; else { const t = place(n, document.createTextNode(""), x || null); [n, o] = [t, 0]; } }
    }
    let [t, at] = intoText(n, o, host);
    if (styles && styles.size) {
      // A text of its own, so that only it gets them.
      const rest = at < t.data.length ? (at ? cutText(t, at) : t) : t.nextSibling;
      const own = place(t.parentNode, document.createTextNode(text), rest);
      if (!t.data) drop(t);
      for (const [name, v] of styles) format([own], FORMATS.find((f) => f.name === name), v, host);
      put(own, own.data.length);
      return balance(own, 0, own.data.length, host);
    }
    // The line break that only kept the last line open.
    if (keeps(t) && t.data.slice(at) === "\n" && (at ? t.data[at - 1] === "\n" : true) && beside(t, at + 1, true, host) === "") write(t, at, 1, "");
    write(t, at, 0, text);
    put(t, at + text.length);
    balance(t, at, at + text.length, host);
  };
  let separator = "div";
  const NEW = () => make(separator);
  const newLine = (host) => {
    eraseMarked(host);
    let [n, o] = here();
    if (keeps(n) && /^pre|break/.test(css(isElement(n) ? n : n.parentNode, "white-space"))) {
      const [t, at] = intoText(n, o, host);
      write(t, at, 0, beside(t, at, true, host) === "" ? "\n\n" : "\n");
      return put(t, at + 1);
    }
    const br = make("br");
    if (isText(n)) { const p = n.parentNode; if (o >= n.data.length) place(p, br, n.nextSibling); else if (o === 0) place(p, br, n); else place(p, br, cutText(n, o)); }
    else place(n, br, n.childNodes[o] || null);
    const k = indexOf(br) + 1;
    if (atEnd(br.parentNode, k, blockOf(br, host), host) && !isBr(br.nextSibling)) place(br.parentNode, make("br"), br.nextSibling);
    put(br.parentNode, k);
    if (isText(br.previousSibling)) balance(br.previousSibling, br.previousSibling.data.length, br.previousSibling.data.length, host);
  };
  // Whether paragraphs can be made in it.
  const holds = (host) => !/^(p|h[1-6]|pre)$/.test(host.localName) && isBlock(host);
  const newParagraph = (host, plain) => {
    if (plain || !holds(host)) return newLine(host);
    eraseMarked(host);
    const [n, o] = here();
    let b = blockOf(n, host);
    const li = (isElement(n) ? n : n.parentNode).closest("li");
    const item = li && li !== host && host.contains(li) ? li : null;
    if (item && isBlank(item)) return outdentItem(item, host);
    if (b === host || LIMIT.test(b.localName)) {
      // Text that is in no paragraph of its own.
      let at = isText(n) ? n : n.childNodes[o] || null, top = n;
      const right = document.createDocumentFragment();
      if (isText(n) && o > 0 && o < n.data.length) at = cutText(n, o);
      else if (isText(n) && o >= n.data.length) { at = n.nextSibling; }
      if (top !== b) while (top.parentNode !== b) top = top.parentNode;
      if (top !== b && !isText(top)) { const c = splitOff(top, n, o); at = place(b, c, top.nextSibling); }
      const line = [];
      for (let x = at; x && !isBlock(x); x = x.nextSibling) { line.push(x); if (isBr(x)) break; }
      const p = NEW(), prev = at ? at.previousSibling : b.lastChild;
      if (!prev || isBlock(prev) || isBr(prev)) {
        // At the beginning of the line: an empty one comes before it.
        if (line.some((x) => shows(x) && !isBr(x))) { place(b, p, at); fill(p); return put(...start(at)); }
      }
      place(b, p, at);
      if (isBr(line[line.length - 1]) && line.length > 1) drop(line.pop());
      for (const x of line) place(p, x);
      fill(p);
      return put(...start(p));
    }
    // A paragraph alone in an item of a list goes on with a new item.
    if (item && b !== item && b.parentNode === item && b === item.firstElementChild) b = item;
    if (atStart(n, o, b) && !isBlank(b)) {
      const e = copyOf(b);
      place(b.parentNode, e, b);
      fill(e);
      return;
    }
    const heading = /^h[1-6]$/.test(b.localName) && atEnd(n, o, b, host);
    const right = splitOff(b, n, o);
    const p = heading ? NEW() : right;
    if (heading) for (const c of [...right.childNodes]) place(p, c);
    place(b.parentNode, p, b.nextSibling);
    fill(b);
    fill(p);
    const end = last(b);
    if (isText(end)) balance(end, end.data.length, end.data.length, host);
    const s = start(p);
    put(...s);
    if (isText(s[0])) balance(s[0], 0, 0, host);
  };
  const start = (e) => { const f = isText(e) ? e : first(e); return isText(f) ? [f, 0] : f === e && !isThing(f) && !isBr(f) ? [e, 0] : [f.parentNode, indexOf(f)]; };
  const end = (e) => { const l = isText(e) ? e : last(e); return isText(l) ? [l, l.data.length] : l === e && !isThing(l) && !isBr(l) ? [e, 0] : isBr(l) ? [l.parentNode, indexOf(l)] : [l.parentNode, indexOf(l) + 1]; };

  // --------------------------------------------------------- how text looks
  const decorated = (n, what) => { for (let e = isElement(n) ? n : n.parentNode; isElement(e); e = e.parentNode) { if (css(e, "text-decoration-line").includes(what)) return true; if (isBlock(e)) return false; } return false; };
  const parentStyle = (n, k) => css(isElement(n) ? n : n.parentNode, k);
  const tagged = (tags, prop, v) => (e) => tags.test(e.localName) || (e.style && e.style.getPropertyValue(prop).includes(v));
  const FORMATS = [
    { name: "bold", tag: "b", on: (n) => Number(parentStyle(n, "font-weight")) >= 600, is: tagged(/^(b|strong)$/, "font-weight", "bold"), prop: "font-weight", yes: "bold", no: "normal" },
    { name: "italic", tag: "i", on: (n) => /italic|oblique/.test(parentStyle(n, "font-style")), is: tagged(/^(i|em|cite|dfn)$/, "font-style", "italic"), prop: "font-style", yes: "italic", no: "normal" },
    { name: "underline", tag: "u", on: (n) => decorated(n, "underline"), is: tagged(/^(u|ins)$/, "text-decoration", "underline"), prop: "text-decoration", yes: "underline" },
    { name: "strikethrough", tag: "strike", on: (n) => decorated(n, "line-through"), is: tagged(/^(s|strike|del)$/, "text-decoration", "line-through"), prop: "text-decoration", yes: "line-through" },
    { name: "subscript", tag: "sub", on: (n) => parentStyle(n, "vertical-align") === "sub", is: tagged(/^sub$/, "vertical-align", "sub"), prop: "vertical-align", yes: "sub" },
    { name: "superscript", tag: "sup", on: (n) => parentStyle(n, "vertical-align") === "super", is: tagged(/^sup$/, "vertical-align", "super"), prop: "vertical-align", yes: "super" },
  ];
  // The texts that are marked, cut at the ends.
  const textsIn = (host, cutting) => {
    if (selection.isCollapsed) return [];
    let [a, i, b, j] = bounds();
    if (cutting) {
      const m = [a, i, b, j];
      if (isText(b) && j < b.data.length && j > 0) cutText(b, j);
      if (isText(a) && i > 0 && i < a.data.length) { const t = cutText(a, i); if (a === b) { b = t; j -= i; } a = t; i = 0; }
    }
    const r = document.createRange(), l = [];
    r.setStart(a, i); r.setEnd(b, j);
    const top = r.commonAncestorContainer;
    for (let n = isText(top) ? top : first(top), end = isText(top) ? top : top; n; n = n === top ? null : (n = after(n, end), n && first(n))) {
      if (!isText(n) || !n.data || hostOf(n) !== host) continue;
      const p = n.parentNode, k = indexOf(n);
      const from = n === a ? i : 0, to = n === b ? j : n.data.length;
      if (from >= to || (n !== a && r.comparePoint(n, 0) < 0) || (n !== b && r.comparePoint(n, n.data.length) > 0)) continue;
      if (!shows(n) && isBlock(p) && (!n.previousSibling || isBlock(n.previousSibling)) && (!n.nextSibling || isBlock(n.nextSibling))) continue;
      l.push(n);
      if (n === top) break;
    }
    return l;
  };
  const mark = (l) => { if (l.length) { const a = l[0], b = l[l.length - 1]; setMarks(a, 0, b, b.data.length); } };
  // Make `e` hold only what is around `n`.
  const isolate = (e, n) => {
    if (!isolateSide(e, n, true)) return;
    isolateSide(e, n, false);
  };
  const isolateSide = (e, n, on) => {
    const s = on ? after(n, e) : before(n, e);
    if (!s) return true;
    const p = n.parentNode, k = indexOf(n);
    if (on) { const right = splitOff(e, p, k + 1); if (shows(right)) place(e.parentNode, right, e.nextSibling); return true; }
    // Those before it go to a copy that comes first.
    const left = copyOf(e);
    let from = e, to = left;
    for (;;) {
      let c = from.firstChild;
      while (c && !c.contains(n)) { const x = c.nextSibling; place(to, c); c = x; }
      if (c === n || !c) break;
      const inner = copyOf(c);
      place(to, inner);
      from = c; to = inner;
    }
    if (shows(left)) place(e.parentNode, left, e);
    return true;
  };
  const sameLook = (a, b) => isElement(a) && isElement(b) && a.localName === b.localName && !isBlock(a) && !isThing(a) && !isBr(a) && a.attributes.length === b.attributes.length && [...a.attributes].every((x) => b.getAttribute(x.name) === x.value);
  // Neighbours that say the same become one.
  const tidy = (e) => {
    while (e && isElement(e) && e.isConnected) {
      const p = e.previousSibling;
      if (sameLook(p, e)) { for (const c of [...e.childNodes]) place(p, c); drop(e); e = p; }
      const n = e.nextSibling;
      if (sameLook(e, n)) { for (const c of [...n.childNodes]) place(e, c); drop(n); }
      return;
    }
  };
  const plainSpan = (e) => { if (e.localName === "span" && (!e.getAttribute("style")) && [...e.attributes].every((a) => a.name === "style")) { unwrap(e); return true; } return false; };
  let withCss = false;
  const wrapIn = (n, e) => { place(n.parentNode, e, n); place(e, n); return e; };
  const format = (l, f, on, host) => {
    for (const n of l) {
      if (f.on(n) === on) continue;
      if (on) {
        if (f.name === "subscript" || f.name === "superscript") format([n], FORMATS.find((x) => x.name === (f.name === "subscript" ? "superscript" : "subscript")), false, host);
        const e = withCss ? make("span") : make(f.tag);
        if (withCss) e.setAttribute("style", f.prop + ": " + f.yes + ";");
        tidy(wrapIn(n, e));
        continue;
      }
      for (let e = n.parentNode; e && e !== host && !isBlock(e); ) {
        const up = e.parentNode;
        if (f.is(e)) {
          isolate(e, n);
          const own = e.style && e.style.getPropertyValue(f.prop);
          if (own) { const c = e.cloneNode(false); c.style.removeProperty(f.prop); attr(e, "style", c.getAttribute("style") || null); plainSpan(e); }
          else unwrap(e);
        }
        e = up;
      }
      if (f.on(n) && f.no) { const e = make("span"); e.setAttribute("style", f.prop + ": " + f.no + ";"); wrapIn(n, e); }
    }
  };
  const toggle = (f, host) => {
    if (selection.isCollapsed) { styleNext(f.name, !stateOf(f)); return; }
    const l = textsIn(host, true), on = !l.every((n) => f.on(n));
    format(l, f, on, host);
    mark(l);
  };
  const stateOf = (f) => { if (!selection.rangeCount) return false; if (selection.isCollapsed) { if (next && next.has(f.name)) return next.get(f.name); return f.on(selection.focusNode); } const l = textsIn(hostOf(selection.focusNode), false); return l.length > 0 && l.every((n) => f.on(n)); };
  // Colours and letters: `<font>` as ever, or a style.
  const look = (host, prop, v, old) => {
    const l = textsIn(host, true);
    for (const n of l) {
      for (let e = n.parentNode; e && e !== host && !isBlock(e); ) {
        const up = e.parentNode;
        if (e.style && e.style.getPropertyValue(prop) && e.localName === "span") { isolate(e, n); const c = e.cloneNode(false); c.style.removeProperty(prop); attr(e, "style", c.getAttribute("style") || null); plainSpan(e); }
        else if (old && e.localName === "font" && e.hasAttribute(old)) { isolate(e, n); attr(e, old, null); if (!e.attributes.length) unwrap(e); }
        e = up;
      }
      const e = make(old && !withCss ? "font" : "span");
      if (old && !withCss) e.setAttribute(old, v); else e.style.setProperty(prop, v);
      tidy(wrapIn(n, e));
    }
    mark(l);
  };

  // ------------------------------------------------------------ paragraphs
  // The paragraphs that are marked; text that is in none gets one.
  const blocksIn = (host, tag = null) => {
    const [a, i, b, j] = bounds(), m = marks(), l = [];
    const leaves = [];
    let n = isText(a) ? a : a.childNodes[i] ? first(a.childNodes[i]) : last(a), stop = isText(b) ? b : b.childNodes[j] ? (j > i || a !== b ? last(b.childNodes[j - 1] || b.childNodes[j]) : first(b.childNodes[j])) : last(b);
    for (; n; n = after(n, host), n = n && first(n)) { if (n === stop || shows(n)) leaves.push(n); if (n === stop || (stop.compareDocumentPosition(n) & 4)) break; }
    for (const n of leaves) {
      if (!host.contains(n)) continue;
      let x = blockOf(n, host);
      if (x === host || (LIMIT.test(x.localName) && x !== n) || (tag && /^(li|d[dt])$/.test(x.localName) && [...x.childNodes].some(isBlock))) {
        if (n === x) continue;
        let from = n;
        while (from.parentNode !== x) from = from.parentNode;
        let to = from;
        while (from.previousSibling && !isBlock(from.previousSibling) && !isBr(from.previousSibling)) from = from.previousSibling;
        if (!isBr(to)) while (to.nextSibling && !isBlock(to.nextSibling)) { to = to.nextSibling; if (isBr(to)) break; }
        const p = tag ? make(tag) : NEW();
        place(x, p, from);
        for (let c = from; c; ) { const e = c === to, y = c.nextSibling; if (isBr(c) && c !== from) drop(c); else place(p, c); if (e) break; c = y; }
        x = p;
      }
      if (!l.includes(x)) l.push(x);
    }
    restore(m);
    return l;
  };
  const listOf = (li) => (li && li.parentNode && /^(ul|ol)$/.test(li.parentNode.localName) ? li.parentNode : null);
  const itemOf = (b, host) => { const li = b.closest("li"); return li && li !== host && host.contains(li) ? li : null; };
  // Take an item out of its list: one level up, or out of all lists.
  const outdentItem = (li, host) => {
    const list = listOf(li), m = marks();
    if (!list || list === host) return;
    const rest = [];
    for (let x = li.nextSibling; x; x = x.nextSibling) rest.push(x);
    const outer = list.parentNode.localName === "li" && list.parentNode !== host ? list.parentNode : /^(ul|ol)$/.test(list.parentNode.localName) ? list : null;
    if (rest.some(isElement)) {
      const l = copyOf(list);
      if (outer && outer !== list) place(li, l); else place(list.parentNode, l, list.nextSibling);
      for (const x of rest) place(l, x);
    }
    if (outer) place(outer.parentNode, li, outer.nextSibling);
    else {
      const at = list.nextSibling, p = list.parentNode;
      let line = null;
      for (const c of [...li.childNodes]) { if (isBlock(c)) { line = null; place(p, c, at); } else { if (!line) line = place(p, NEW(), at); place(line, c); } }
      if (!li.firstChild && !line && isBlank(li) && m[0] === li) { line = place(p, NEW(), at); fill(line); }
      drop(li);
      if (line && m[0] === li) { fill(line); m[0] = m[2] = line; m[1] = m[3] = 0; }
    }
    if (!list.firstElementChild) { if (outer && outer !== list && isBlank(outer)) fill(outer); drop(list); }
    restore(m);
  };
  const joinLists = (l) => { for (const [a, b] of [[l.previousElementSibling, l], [l, l.nextElementSibling]]) if (a && b && a.isConnected && b.isConnected && a.localName === b.localName && !a.id && !b.id && (() => { for (let x = a.nextSibling; x !== b; x = x.nextSibling) if (shows(x)) return false; return true; })()) { for (const c of [...b.childNodes]) place(a, c); drop(b); } };
  const list = (host, tag) => {
    const blocks = blocksIn(host), m = marks(), items = blocks.map((b) => itemOf(b, host));
    if (items.length && items.every((li) => listOf(li) && listOf(li).localName === tag)) { for (const li of new Set(items)) outdentItem(li, host); return restore(m); }
    let made = null;
    const lists = new Set();
    for (const [k, b] of blocks.entries()) {
      const li = items[k];
      if (li) { const l = listOf(li); if (l && l.localName !== tag && !lists.has(l)) { const n = rename(l, tag); lists.add(n); joinLists(n); } made = null; continue; }
      if (!made || made.nextElementSibling !== b) made = place(b.parentNode, make(tag), b);
      const item = place(made, make("li"));
      if (/^(p|div|h[1-6])$/.test(b.localName)) { for (const c of [...b.childNodes]) place(item, c); if (m) for (const i of [0, 2]) if (m[i] === b) m[i] = item; drop(b); } else place(item, b);
      fill(item);
      lists.add(made);
    }
    for (const l of lists) if (l.isConnected) joinLists(l);
    restore(m);
  };
  const indent = (host) => {
    const m = marks();
    let quote = null;
    const done = new Set();
    for (const b of blocksIn(host)) {
      const li = itemOf(b, host);
      if (li) {
        if (done.has(li)) continue;
        done.add(li);
        const l = listOf(li), prev = li.previousElementSibling;
        if (!l) continue;
        if (prev) { let inner = prev.lastElementChild; if (!inner || inner.localName !== l.localName) inner = place(prev, make(l.localName)); place(inner, li); }
        else { const inner = place(l, make(l.localName), li); place(inner, li); }
        continue;
      }
      if (!quote || quote.nextElementSibling !== b) { quote = make("blockquote"); quote.setAttribute("style", "margin: 0 0 0 40px; border: none; padding: 0px;"); place(b.parentNode, quote, b); }
      place(quote, b);
    }
    restore(m);
  };
  const outdent = (host) => {
    const m = marks(), done = new Set();
    for (const b of blocksIn(host)) {
      const li = itemOf(b, host);
      if (li) { if (!done.has(li)) { done.add(li); outdentItem(li, host); } continue; }
      const q = b.closest("blockquote");
      if (!q || q === host || !host.contains(q)) continue;
      let x = b;
      if (x === q) { rename(q, separator, true); continue; }
      while (x.parentNode !== q) x = x.parentNode;
      isolate(q, x);
      unwrap(q);
    }
    restore(m);
  };
  const setBlock = (host, tag) => {
    const m = marks();
    for (const b of blocksIn(host, tag)) {
      if (b.localName === tag) continue;
      let n;
      if (/^(li|td|th|dd|dt)$/.test(b.localName)) { n = make(tag); for (const c of [...b.childNodes]) place(n, c); place(b, n, b.firstChild); }
      else n = rename(b, tag, true);
      fill(n);
      for (const i of [0, 2]) if (m && m[i] === b) m[i] = n;
    }
    restore(m);
  };
  const align = (host, v) => { for (const b of blocksIn(host)) { const c = b.cloneNode(false); c.style.setProperty("text-align", v); attr(b, "style", c.getAttribute("style")); } };
  const link = (host, url) => {
    const l = textsIn(host, true);
    unlink(l, host);
    for (const n of l) { let x = n; while (x.parentNode !== host && !isBlock(x.parentNode) && x.parentNode.childNodes.length === 1) x = x.parentNode; const a = make("a"); a.setAttribute("href", url); tidy(wrapIn(x, a)); }
    mark(l);
  };
  const unlink = (l, host) => { for (const n of l) { const a = (isElement(n) ? n : n.parentNode).closest("a[href]"); if (a && a !== host && host.contains(a)) unwrap(a); } };
  const bare = (host) => {
    const l = textsIn(host, true);
    for (const n of l) for (let e = n.parentNode; e && e !== host && !isBlock(e); ) { const up = e.parentNode; if (/^(acronym|b|bdo|big|cite|code|dfn|em|font|i|ins|kbd|mark|nobr|q|s|samp|small|span|strike|strong|sub|sup|tt|u|var|del)$/.test(e.localName)) { isolate(e, n); unwrap(e); } e = up; }
    mark(l);
  };

  // -------------------------------------------------------- putting in more
  const insert = (f, host) => {
    eraseMarked(host);
    next = null;
    let nodes = [...f.childNodes];
    if (!nodes.length) return;
    let [n, o] = here();
    if (!nodes.some(isBlock)) {
      let at;
      if (isText(n)) { at = o >= n.data.length ? n.nextSibling : o === 0 ? n : cutText(n, o); n = n.parentNode; } else at = n.childNodes[o] || null;
      const br = isBr(at) && atEnd(n, indexOf(at) + 1, blockOf(n, host), host) ? at : null;
      for (const c of nodes) place(n, c, at);
      if (br && !isBr(nodes[nodes.length - 1])) drop(br);
      return put(...end(nodes[nodes.length - 1]));
    }
    // Text between the paragraphs gets one of its own.
    const parts = [];
    let line = null;
    for (const c of nodes) { if (isBlock(c)) { line = null; parts.push(c); } else if (line) place(line, c); else if (shows(c)) { line = NEW(); place(line, c); parts.push(line); } }
    let items = null;
    const b = blockOf(n, host), simple = (e) => /^(p|div|h[1-6])$/.test(e.localName) && ![...e.childNodes].some(isBlock);
    // In a list, items join its items, and so do plain paragraphs.
    if (b.localName === "li") {
      if (parts.every((p) => /^(ul|ol)$/.test(p.localName))) items = parts.flatMap((p) => [...p.children]);
      else if (parts.every(simple)) items = parts.map((p) => { const li = make("li"); for (const c of [...p.childNodes]) place(li, c); return li; });
    }
    if (b === host || LIMIT.test(b.localName) || (b.localName === "li" && !items) || /^d[dt]$/.test(b.localName)) {
      let at = isText(n) ? n : n.childNodes[o] || null, top = n;
      while (top !== b && top.parentNode !== b) top = top.parentNode;
      if (top !== b) { if (isText(top)) at = o >= top.data.length ? top.nextSibling : o === 0 ? top : cutText(top, o); else at = place(b, splitOff(top, n, o), top.nextSibling); }
      const br = isBr(at) ? at : null;
      for (const p of parts) place(b, p, at);
      if (br) drop(br);
      return put(...end(parts[parts.length - 1]));
    }
    const more = items || parts;
    if (isBlank(b)) { for (const p of more) place(b.parentNode, p, b); drop(b); return put(...end(more[more.length - 1])); }
    const right = splitOff(b, n, o), p = b.parentNode;
    const home = b.nextSibling;
    const head = simple(more[0]) || items ? more.shift() : null;
    if (head) { gone(b); for (const c of [...head.childNodes]) place(b, c); fill(b); }
    for (const x of more) place(p, x, home);
    const tail = more.length ? more[more.length - 1] : b, spot = end(tail);
    if (simple(tail) || tail === b || items) { gone(tail); for (const c of [...right.childNodes]) place(tail, c); fill(tail); }
    else if (shows(right)) { place(p, right, home); }
    put(...spot);
  };
  const lines = (text, host, plain) => {
    const l = text.replace(/\r\n?/g, "\n").split("\n");
    const own = plain || keeps(selection.focusNode) || !holds(host);
    l.forEach((s, k) => { if (k) { if (own) newLine(host); else newParagraph(host, plain); } if (s) type(s, host); });
  };
  // What comes from elsewhere brings no scripts and no style sheets, and of
  // its looks only what text has.
  const LOOKS = /^(font-weight|font-style|text-decoration|text-decoration-line|color|background-color|text-align|vertical-align|white-space|list-style-type)$/;
  const clean = (html) => {
    const whole = /<!--StartFragment-->([\s\S]*?)<!--EndFragment-->/.exec(html);
    const doc = document.implementation.createHTMLDocument("");
    doc.body.innerHTML = whole ? whole[1] : html;
    for (const e of [...doc.body.querySelectorAll("*")]) {
      if (/^(script|style|link|meta|title|base|template|iframe|object|embed|noscript|frame|frameset|applet|animate|animatemotion|animatetransform|set|foreignobject)$/i.test(e.localName)) { e.remove(); continue; }
      if (e.localName.includes(":")) { e.replaceWith(...e.childNodes); continue; }
      const style = e.getAttribute("style");
      for (const a of e.getAttributeNames()) if (/^on|^(style|class|id|name|contenteditable|slot|is|autofocus|tabindex)$/i.test(a) || (/^(href|src|action|formaction|xlink:href)$/i.test(a) && /^(javascript|vbscript|data:(text|image\/svg))/i.test(e.getAttribute(a).replace(/[\u0000-\u0020]+/g, "")))) e.removeAttribute(a);
      if (style) {
        const s = style.split(";").map((d) => d.split(":")).filter(([k, v]) => v && LOOKS.test(k.trim().toLowerCase()) && !/url\s*\(|expression/i.test(v) && !/^\s*(inherit|initial|normal|400|none|auto|start|baseline|transparent|rgb\(0, 0, 0\)|#000000)\s*$/i.test(v));
        if (s.length) e.setAttribute("style", s.map(([k, v]) => k.trim() + ": " + v.trim()).join("; "));
      }
      if ((e.localName === "span" || (e.localName === "b" && /font-weight:\s*(normal|400)/.test(style || ""))) && !e.attributes.length) e.replaceWith(...e.childNodes);
    }
    const f = document.createDocumentFragment();
    for (const c of [...doc.body.childNodes]) if (!(isText(c) && !c.data.trim() && c.data.includes("\n"))) f.appendChild(document.adoptNode ? document.adoptNode(c) : document.importNode(c, true));
    return f;
  };
  // What is marked, as HTML, with the elements around that say how it looks.
  const copied = () => {
    if (selection.isCollapsed) return "";
    const r = selection.getRangeAt(0), box = make("div");
    let f = r.cloneContents(), e = r.commonAncestorContainer;
    if (!isElement(e)) e = e.parentNode;
    const host = hostOf(e);
    for (; isElement(e) && e !== host && e !== document.body && e !== document.documentElement; e = e.parentNode) {
      const l = e.localName;
      if (isBlock(e) && !/^(ul|ol|li|pre|h[1-6]|table|tbody|thead|tr|td|th|blockquote)$/.test(l)) { if (/^(p|div)$/.test(l)) continue; continue; }
      if (/^(li|td|th|h[1-6])$/.test(l) && !box.dataset.deep && !f.querySelector("li, td, th")) continue;
      const c = e.cloneNode(false);
      c.removeAttribute("id");
      c.appendChild(f);
      f = c;
    }
    box.removeAttribute("data-deep");
    box.appendChild(f);
    for (const x of box.querySelectorAll("script, style")) x.remove();
    return box.innerHTML;
  };

  // And as plain text: paragraphs on lines of their own.
  const text = () => {
    if (selection.isCollapsed) return "";
    const r = selection.getRangeAt(0), top = r.commonAncestorContainer, n0 = isElement(top) ? top : top.parentNode;
    if (!n0) return r.toString();
    let s = "", ends = 0;
    const word = (t, pre) => { if (!pre) { t = t.replace(/[ \t\n\r\f]+/g, " "); if (!s || ends || /[ \n\t]$/.test(s)) t = t.replace(/^ /, ""); } if (!t) return; if (ends && s) s = s.replace(/ $/, "") + "\n".repeat(ends); ends = 0; s += t; };
    const look = (n) => {
      for (let c = n.firstChild; c; c = c.nextSibling) {
        if (!r.intersectsNode(c)) continue;
        if (isText(c)) { word(c.data.slice(c === r.startContainer ? r.startOffset : 0, c === r.endContainer ? r.endOffset : undefined), keeps(c)); continue; }
        if (!isElement(c) || css(c, "display") === "none") continue;
        if (isBr(c)) { if (ends) word("", true); if (ends && s) { s += "\n".repeat(ends); ends = 0; } s = s.replace(/ $/, "") + "\n"; continue; }
        const l = c.localName, b = isBlock(c), gap = l === "p" ? 2 : b && !/^t[dh]$/.test(l) ? 1 : 0;
        if (gap && s) ends = Math.max(ends, /\n$/.test(s) ? gap - 1 : gap);
        if (/^t[dh]$/.test(l) && c.previousElementSibling && s && !ends) s += "\t";
        look(c);
        if (gap && s) ends = Math.max(ends, /\n$/.test(s) ? gap - 1 : gap);
      }
    };
    if (isText(top)) return keeps(top) ? r.toString() : r.toString().replace(/[ \t\n\r\f]+/g, " ").replace(/\u00a0/g, " ");
    look(n0);
    return s.replace(/\u00a0/g, " ");
  };

  // ----------------------------------------------------- telling the page
  const trusted = (e) => { e.isTrusted = true; return e; };
  let composing = null;
  const event = (type, inputType, data, more) => trusted(new InputEvent(type, { bubbles: true, composed: true, cancelable: type === "beforeinput" && inputType !== "insertCompositionText", inputType, data, isComposing: composing !== null, ...more }));
  const ranges = (t) => (Array.isArray(t) ? [new StaticRange({ startContainer: t[0], startOffset: t[1], endContainer: t[2], endOffset: t[3] })] : selection.rangeCount ? [new StaticRange(selection.getRangeAt(0))] : []);
  // Announce a change, make it if nobody minds, and tell of it.
  const perform = (host, inputType, data, f, { transfer = null, range = null, kind = null } = {}) => {
    const e = event("beforeinput", inputType, data, { dataTransfer: transfer, targetRanges: ranges(range) });
    dispatchEvent(host, e);
    if (e.defaultPrevented || !host.isConnected) return true;
    // The page may have moved the caret meanwhile.
    if (active() !== host) return true;
    if (change(host, kind, f) || /^history/.test(inputType)) dispatchEvent(host, event("input", inputType, data, { dataTransfer: transfer }));
    return true;
  };
  const DELETES = { character: "deleteContent", word: "deleteWord", lineboundary: "deleteSoftLine", paragraphboundary: "deleteHardLine" };
  const deletes = (host, by, on) => {
    const marked = !selection.isCollapsed, t = target(host, by, on);
    const name = (marked ? "deleteContent" : DELETES[by]) + (on ? "Forward" : "Backward");
    return perform(host, name, null, () => { const now = target(host, by, on); if (now) remove(host, now); }, { range: t, kind: marked ? null : "delete" + on });
  };
  const types = (host, text) => perform(host, "insertText", text, () => type(text, host), { kind: "type" });

  // ------------------------------------------------------------------ keys
  // Where a caret that goes up and down would like to be.
  let goal = null;
  const move = (host, by, on, extend) => {
    next = null;
    const [n, o] = here();
    if (!extend && !selection.isCollapsed && (by === "character" || by === "line")) {
      const [a, i, b, j] = bounds();
      if (by === "character") { put(on ? b : a, on ? j : i); return; }
      setMarks(on ? b : a, on ? j : i, on ? b : a, on ? j : i);
    }
    const at = [...here(), isUp()];
    let x;
    if (by === "line") { if (goal === null) { const r = nat.caretBox(at[0][ID], at[1], at[2], host ? host[ID] : -1); goal = r ? r[0] : 0; } x = goal; } else goal = null;
    let to = step(at, by, on, x, host);
    if (!to && by === "line") to = step(at, on ? "documentboundary" : "documentboundary", on, undefined, host);
    if (!to) return;
    if (extend) setMarks(selection.anchorNode, selection.anchorOffset, to[0], to[1], to[2]); else put(...to);
  };
  const ARROWS = { ArrowLeft: ["character", false], ArrowRight: ["character", true], ArrowUp: ["line", false], ArrowDown: ["line", true] };
  // What a key does where the caret is. `mods`: 1 Shift, 2 Ctrl, 4 Alt,
  // 8 Cmd; `mac`: whose keys these are. True if it did something.
  const key = (name, mods, mac) => {
    let host = active();
    const focus = focusedNow();
    if (!host || (focus && !host.contains(focus) && !focus.contains(host))) { host = focus ? hostOf(focus) : takeCaret(); if (!host) return false; if (active() !== host) put(...start(host)); }
    const [shift, ctrl, alt, meta] = [1, 2, 4, 8].map((m) => (mods & m) !== 0), main = mac ? meta : ctrl, word = mac ? alt : ctrl;
    const plain = editing(host)[1];
    if (composing) endComposing();
    if (!ARROWS[name]) goal = null;
    if (ARROWS[name]) {
      let [by, on] = ARROWS[name];
      if (mac && meta) by = by === "line" ? "documentboundary" : "lineboundary"; else if (word) by = by === "line" ? "paragraphboundary" : "word"; else if (alt || ctrl || meta) return false;
      // From right to left, the left arrow goes on.
      const [n] = here();
      if (/Left|Right/.test(name) && css(blockOf(n, host), "direction") === "rtl") on = !on;
      move(host, by, on, shift);
      return true;
    }
    if (name === "Home" || name === "End") { move(host, main && !mac ? "documentboundary" : "lineboundary", name === "End", shift); return true; }
    if (name === "Enter") { if (ctrl || meta || alt) return false; return shift || plain ? perform(host, "insertLineBreak", null, () => newLine(host)) : perform(host, "insertParagraph", null, () => newParagraph(host, plain)); }
    if (name === "Backspace" || name === "Delete") return deletes(host, word ? "word" : mac && meta ? "lineboundary" : "character", name === "Delete");
    if (name.length === 1 || (name.length > 1 && !/^[A-Z][A-Za-z0-9]+$/.test(name))) {
      if (main && !alt) {
        const k = name.toLowerCase();
        const f = { b: "bold", i: "italic", u: "underline" }[k];
        if (f && !shift) return plain || perform(host, "format" + f[0].toUpperCase() + f.slice(1), null, () => toggle(FORMATS.find((x) => x.name === f), host));
        if (k === "z") return perform(host, shift ? "historyRedo" : "historyUndo", null, () => history(host, !shift));
        if (k === "y" && !mac) return perform(host, "historyRedo", null, () => history(host, false));
        if (k === "a") { setMarks(...start(host), ...end(host)); return true; }
        return false;
      }
      if (ctrl || meta) return false;
      return types(host, name);
    }
    return false;
  };

  // --------------------------------------------------------- input methods
  // Text that is still being put together stands in the page already.
  const tellComposing = (host, type, data) => dispatchEvent(host, trusted(new CompositionEvent(type, { bubbles: true, cancelable: type !== "compositionend", composed: true, data })));
  const underline = () => { const c = composing; out("composing", c && c.len && c.t.isConnected ? [c.t[ID], c.at, 0, c.t[ID], c.at + c.len, 0].join(" ") : ""); };
  const endComposing = (data = "") => { let c = composing; if (!c) return; if (c.over) { c.over = false; compose("", false); if (composing !== c) return; } else if (!data) data = c.t && c.t.isConnected ? c.t.data.slice(c.at, c.at + c.len) : ""; composing = null; underline(); if (c.host.isConnected) tellComposing(c.host, "compositionend", data); const s = stackOf(c.host), l = s.undo[s.undo.length - 1]; if (l) l.closed = true; };
  const compose = (text, over) => {
    let host = composing ? composing.host : active();
    if (over && composing) {
      // Most often the finished text comes next. If it doesn't, there is none.
      const c = composing;
      c.over = true;
      addTimer(() => { if (composing === c && c.over) endComposing(); }, 50, [], false);
      return true;
    }
    if (!composing) {
      if (!host || !text) return false;
      tellComposing(host, "compositionstart", selection.toString());
      if (active() !== host) return true;
      composing = { host, t: null, at: 0, len: 0, over: false };
    }
    const c = composing;
    tellComposing(host, "compositionupdate", text);
    dispatchEvent(host, event("beforeinput", "insertCompositionText", text, { targetRanges: ranges(null) }));
    if (composing !== c) return true;
    if (!host.isConnected || active() !== host) { composing = null; underline(); return true; }
    change(host, "compose", () => {
      // The page may have put its own nodes in place of these.
      if (!c.t || !c.t.isConnected || c.at + c.len > c.t.data.length) {
        if (!c.t) eraseMarked(host);
        const [n, o] = here(), had = c.t ? c.len : 0;
        [c.t, c.at] = intoText(n, o, host);
        c.at = Math.max(0, c.at - had);
      }
      write(c.t, c.at, c.len, text);
      c.len = text.length;
      put(c.t, c.at + c.len);
      balance(c.t, c.at, c.at + c.len, host);
    });
    dispatchEvent(host, event("input", "insertCompositionText", text));
    if (composing !== c) return true;
    underline();
    return true;
  };
  // Text that is ready.
  const commit = (text) => {
    if (composing) { composing.over = false; compose(text, false); endComposing(text); return true; }
    const host = active();
    return host ? types(host, text) : false;
  };

  // -------------------------------------------------------------- clipboard
  const transferOf = (text, html) => { const d = new DataTransfer(); if (text) d.setData("text/plain", text); if (html) d.setData("text/html", html); return d; };
  const paste = (text, html) => {
    const host = active();
    if (!host) return false;
    const plain = editing(host)[1], d = transferOf(text, html);
    const done = perform(host, "insertFromPaste", plain ? text : null, () => { if (html && !plain) { const f = clean(html); if (f.firstChild) return insert(f, host); } lines(text, host, plain); }, { transfer: d });
    follow();
    return done;
  };
  const cut = () => { const host = active(); if (!host || selection.isCollapsed) return false; return perform(host, "deleteByCut", null, () => eraseMarked(host)); };

  // ------------------------------------------------------------ execCommand
  const colour = (v) => { const e = make("span"); e.style.color = v; return e.style.color ? v : null; };
  const markup = (v) => { const r = document.createRange(); r.selectNodeContents(active() || document.body); return r.createContextualFragment(String(v)); };
  const oneOf = (name) => FORMATS.find((f) => f.name === name);
  const at = (f) => (selection.rangeCount ? f(selection.focusNode) : "");
  const upTo = (q) => (n) => { const e = isElement(n) ? n : n.parentNode, x = e && e.closest(q); return x && x !== hostOf(n) ? x : null; };
  const aligned = (v) => () => at((n) => { const h = hostOf(n) || document.body, a = css(blockOf(n, h), "text-align"); return a === v || (v === "left" && a === "start"); }) || false;
  const COMMANDS = {
    bold: { type: "formatBold", rich: true, f: (h) => toggle(oneOf("bold"), h), state: () => stateOf(oneOf("bold")) },
    italic: { type: "formatItalic", rich: true, f: (h) => toggle(oneOf("italic"), h), state: () => stateOf(oneOf("italic")) },
    underline: { type: "formatUnderline", rich: true, f: (h) => toggle(oneOf("underline"), h), state: () => stateOf(oneOf("underline")) },
    strikethrough: { type: "formatStrikeThrough", rich: true, f: (h) => toggle(oneOf("strikethrough"), h), state: () => stateOf(oneOf("strikethrough")) },
    subscript: { type: "formatSubscript", rich: true, f: (h) => toggle(oneOf("subscript"), h), state: () => stateOf(oneOf("subscript")) },
    superscript: { type: "formatSuperscript", rich: true, f: (h) => toggle(oneOf("superscript"), h), state: () => stateOf(oneOf("superscript")) },
    forecolor: { type: "formatFontColor", rich: true, f: (h, v) => colour(v) && look(h, "color", v, "color"), value: () => at((n) => parentStyle(n, "color")) },
    backcolor: { type: "formatBackColor", rich: true, f: (h, v) => colour(v) && look(h, "background-color", v), value: () => at((n) => parentStyle(n, "background-color")) },
    fontname: { type: "formatFontName", rich: true, f: (h, v) => look(h, "font-family", v, "face"), value: () => at((n) => parentStyle(n, "font-family")) },
    fontsize: { type: "", rich: true, f: (h, v) => { const k = Math.min(7, Math.max(1, parseInt(v, 10) || 3)); if (withCss) look(h, "font-size", ["x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large"][k - 1]); else look(h, "font-size", String(k), "size"); }, value: () => at((n) => { const s = parseFloat(parentStyle(n, "font-size")); return String([10, 13, 16, 18, 24, 32, 48].reduce((b, x, i, l) => (Math.abs(x - s) < Math.abs(l[b] - s) ? i : b), 0) + 1); }) },
    removeformat: { type: "formatRemove", rich: true, f: bare },
    formatblock: { type: "formatBlock", rich: true, f: (h, v) => { const t = String(v).replace(/^<|>$/g, "").toLowerCase(); if (!/^(address|article|aside|blockquote|dd|div|dl|dt|footer|h[1-6]|header|hgroup|main|nav|p|pre|section)$/.test(t)) return false; setBlock(h, t); }, value: () => at((n) => { const h = hostOf(n) || document.body, b = upTo("address, blockquote, div, h1, h2, h3, h4, h5, h6, p, pre")(n); return b && h.contains(b) ? b.localName : ""; }) },
    insertunorderedlist: { type: "insertUnorderedList", rich: true, f: (h) => list(h, "ul"), state: () => !!at((n) => { const l = upTo("ul, ol")(n); return l && l.localName === "ul"; }) },
    insertorderedlist: { type: "insertOrderedList", rich: true, f: (h) => list(h, "ol"), state: () => !!at((n) => { const l = upTo("ul, ol")(n); return l && l.localName === "ol"; }) },
    indent: { type: "formatIndent", rich: true, f: indent }, outdent: { type: "formatOutdent", rich: true, f: outdent },
    justifyleft: { type: "formatJustifyLeft", rich: true, f: (h) => align(h, "left"), state: aligned("left") }, justifycenter: { type: "formatJustifyCenter", rich: true, f: (h) => align(h, "center"), state: aligned("center") },
    justifyright: { type: "formatJustifyRight", rich: true, f: (h) => align(h, "right"), state: aligned("right") }, justifyfull: { type: "formatJustifyFull", rich: true, f: (h) => align(h, "justify"), state: aligned("justify") },
    createlink: { type: "insertLink", rich: true, f: (h, v) => (v ? link(h, String(v)) : false) },
    unlink: { type: "", rich: true, f: (h) => { const l = selection.isCollapsed ? [selection.focusNode] : textsIn(h, false), m = marks(); unlink(l, h); restore(m); } },
    inserthtml: { type: "", rich: true, f: (h, v) => insert(markup(v), h) },
    inserttext: { type: "insertText", f: (h, v) => (/\n/.test(v) ? lines(String(v), h, editing(h)[1]) : type(String(v), h)), typed: true },
    insertimage: { type: "", rich: true, f: (h, v) => { if (!v) return false; const f = document.createDocumentFragment(), i = make("img"); i.setAttribute("src", v); f.appendChild(i); insert(f, h); } },
    inserthorizontalrule: { type: "insertHorizontalRule", rich: true, f: (h, v) => { const f = document.createDocumentFragment(), r = make("hr"); if (v) r.id = v; f.appendChild(r); insert(f, h); const p = r.nextSibling; if (p && isBlock(p)) put(...start(p)); else { const n = NEW(); place(r.parentNode, n, r.nextSibling); fill(n); put(...start(n)); } } },
    insertparagraph: { type: "insertParagraph", f: (h) => newParagraph(h, editing(h)[1]) }, insertlinebreak: { type: "insertLineBreak", f: newLine },
    delete: { type: "deleteContentBackward", f: (h) => { const t = target(h, "character", false); if (t) remove(h, t); } }, forwarddelete: { type: "deleteContentForward", f: (h) => { const t = target(h, "character", true); if (t) remove(h, t); } },
    undo: { type: "historyUndo", f: (h) => history(h, true), enabled: (h) => stackOf(h).undo.length > 0 }, redo: { type: "historyRedo", f: (h) => history(h, false), enabled: (h) => stackOf(h).redo.length > 0 },
  };
  COMMANDS.hilitecolor = COMMANDS.backcolor;
  let running = false;
  const command = (name, value) => {
    name = String(name).toLowerCase();
    value = value === undefined || value === null ? "" : value;
    if (name === "stylewithcss") { withCss = String(value).toLowerCase() !== "false"; return true; }
    if (name === "usecss") { withCss = String(value).toLowerCase() === "false"; return true; }
    if (name === "defaultparagraphseparator") { const v = String(value).toLowerCase(); if (v !== "div" && v !== "p") return false; separator = v; return true; }
    if (name === "selectall") { const h = active(), t = h || document.body; setMarks(...start(t), ...end(t)); return true; }
    const c = COMMANDS[name], host = active();
    if (!c || !host || running || (c.rich && editing(host)[1])) return false;
    running = true;
    let r;
    try {
      if (/^(undo|redo)$/.test(name)) r = c.f(host);
      else { let done; const any = change(host, c.typed ? "type" : null, () => { done = c.f(host, value); }); if (done === false) return false; r = true; if (!any) return true; }
    } finally { running = false; }
    if (r) dispatchEvent(host, event("input", c.type, name === "inserttext" ? String(value) : null));
    return r;
  };
  add(Document, {
    queryCommandEnabled(name) { name = String(name).toLowerCase(); if (/^(copy|cut)$/.test(name)) return !selection.isCollapsed; if (/^(stylewithcss|usecss|defaultparagraphseparator|selectall)$/.test(name)) return true; const c = COMMANDS[name], h = active(); return !!c && !!h && (!c.rich || !editing(h)[1]) && (!c.enabled || c.enabled(h)); },
    queryCommandSupported(name) { name = String(name).toLowerCase(); return name in COMMANDS || /^(copy|cut|stylewithcss|usecss|defaultparagraphseparator|selectall)$/.test(name); },
    queryCommandState(name) { name = String(name).toLowerCase(); if (name === "stylewithcss") return withCss; const c = COMMANDS[name]; return !!(c && c.state && selection.rangeCount && c.state()); },
    queryCommandIndeterm(name) { const c = FORMATS.find((f) => f.name === String(name).toLowerCase()); if (!c || selection.isCollapsed) return false; const l = textsIn(hostOf(selection.focusNode), false); return l.some((n) => c.on(n)) && !l.every((n) => c.on(n)); },
    queryCommandValue(name) { name = String(name).toLowerCase(); if (name === "defaultparagraphseparator") return separator; const c = COMMANDS[name]; return !c || !selection.rangeCount ? "" : c.value ? String(c.value()) : c.state ? String(c.state()) : ""; },
    // The place of a point, in two forms.
    caretRangeFromPoint(x, y) { const p = placeAt(x, y); if (!p) return null; const r = document.createRange(); r.setStart(...p); r.collapse(true); return r; },
    caretPositionFromPoint(x, y) { const p = placeAt(x, y); return p && { offsetNode: p[0], offset: p[1], getClientRect() { const r = document.createRange(); r.setStart(...p); return r.getBoundingClientRect(); } }; },
  });
  const placeAt = (x, y) => { x = Number(x); y = Number(y); const e = wrap(nat.at(x, y)); if (!e) return null; const h = hostOf(e), r = nat.caretAt(x, y, h ? h[ID] : -1); return r ? [wrap(r[0]), r[1]] : [e, 0]; };
  let design = false;
  Object.defineProperty(Document.prototype, "designMode", { get() { return design && this === document ? "on" : "off"; }, set(v) { v = String(v).toLowerCase(); if (this !== document || (v !== "on" && v !== "off")) return; design = v === "on"; out("design", v); }, configurable: true, enumerable: true });
  Object.defineProperty(HTMLElement.prototype, "isContentEditable", { get() { return hostOf(this) !== null; }, configurable: true, enumerable: true });
  Object.defineProperty(HTMLElement.prototype, "contentEditable", {
    get() { const v = this.getAttribute("contenteditable"); return v === null ? "inherit" : v === "" ? "true" : /^(true|false|plaintext-only)$/i.test(v) ? v.toLowerCase() : "inherit"; },
    set(v) { v = String(v).toLowerCase(); if (v === "inherit") this.removeAttribute("contenteditable"); else if (/^(true|false|plaintext-only)$/.test(v)) this.setAttribute("contenteditable", v); else throw new DOMException("There is no such value: " + v, "SyntaxError"); },
    configurable: true, enumerable: true,
  });

  // The keyboard is with something edited, but the caret isn't in it.
  const takeCaret = () => { const f = focusedNow() || (design ? document.body : null), h = f && hostOf(f); if (h && !active()) put(...start(h)); return h || null; };
  // A person marks something at a point of the window: in the element with
  // the number `within`, or anywhere in the page.
  const markAt = ([x, y], how, within) => {
    goal = null;
    next = null;
    if (composing) endComposing();
    const host = wrap(Number(within)), id = host ? host[ID] : -1, p = nat.caretAt(x, y, id);
    if (!p) { if (how === "put") { if (host) put(...start(host)); else selection.removeAllRanges(); } return true; }
    const n = wrap(p[0]);
    if (how === "word") { const w = nat.wordAt(p[0], p[1], id); if (w) setMarks(wrap(w[0]), w[1], wrap(w[3]), w[4]); else put(n, p[1], p[2]); }
    else if (how === "extend" && selection.rangeCount && hostOf(selection.anchorNode) === host) setMarks(selection.anchorNode, selection.anchorOffset, n, p[1], p[2]);
    else put(n, p[1], p[2]);
    // A press on a picture or the like marks it.
    if (how === "put" && host) { const e = wrap(nat.at(x, y)); if (e && e !== host && isThing(e) && host.contains(e) && !isIsland(e)) { const k = indexOf(e); setMarks(e.parentNode, k, e.parentNode, k + 1); } }
    return true;
  };
  // Bring the caret into sight: in the boxes around it that scroll, then in
  // the window.
  const follow = () => {
    if (!selection.rangeCount || !nat.env("laidOut")) return;
    const n = selection.focusNode, h = hostOf(n), c = nat.caretBox(n[ID], selection.focusOffset, isUp(), h ? h[ID] : -1);
    if (!c) return;
    let [x, y, , tall] = c;
    const by = (a, b, from, to) => (a < from ? a - from : b > to ? Math.min(b - to, a - from) : 0);
    for (let e = isElement(n) ? n : n.parentNode; isElement(e) && e !== document.documentElement; e = e.parentNode) {
      if (e !== document.body && nat.scrollRange(e[ID]).some((n) => n) && /^(auto|scroll|hidden)$/.test(css(e, "overflow-y"))) {
        const r = e.getBoundingClientRect(), top = r.top + e.clientTop, left = r.left + e.clientLeft;
        const d = by(y, y + tall, top, top + e.clientHeight), a = by(x, x + 2, left, left + e.clientWidth);
        if (d) { const was = e.scrollTop; e.scrollTop = was + d; y -= e.scrollTop - was; }
        if (a) { const was = e.scrollLeft; e.scrollLeft = was + a; x -= e.scrollLeft - was; }
      }
      if (css(e, "position") === "fixed") return;
    }
    const d = by(y, y + tall, 0, nat.env("height")), a = by(x, x + 2, 0, nat.env("width"));
    if (d) out("scroll", nat.env("scrollY") + d);
    if (a) out("scrollAcross", nat.env("scrollX") + a);
  };
  // The caret goes into what gets the keyboard, unless it is there already.
  const enter = (host) => { if (hostOf(host) === host && !(selection.rangeCount && host.contains(selection.focusNode))) put(...start(host)); };
  // What is marked in something edited takes the keyboard there.
  const marked = () => { const h = selection.focusNode.isConnected && hostOf(selection.focusNode), f = h && focusedNow(); if (h && h !== f && !(f && hostOf(f) === h)) h.focus(); };
  const modify = (alter, direction, by) => {
    if (!selection.rangeCount) return;
    by = String(by).toLowerCase();
    if (!(by in BY)) return;
    const on = /^(forward|right)$/i.test(direction), host = active();
    move(host, by, on, String(alter).toLowerCase() === "extend");
  };
  const edit = (what, a, b) => { const r = doing(what, a, b); if (r && what !== "mark") follow(); return r; };
  const doing = (what, a, b) => {
    if (what === "key" && b.endsWith("page")) { const t = document.body; if (t) setMarks(t, 0, t, t.childNodes.length); return true; }
    if (what === "key") return key(a, Number(b.split(" ")[0]), b.endsWith("mac"));
    if (what === "type") { if (composing) endComposing(); goal = null; const h = active() || takeCaret(); return h ? types(h, a) : false; }
    if (what === "mark") return markAt(a.split(" ").map(Number), ...b.split(" "));
    if (what === "commit") return commit(a);
    if (what === "compose") return compose(a, a === "");
    if (what === "stop") { if (composing) endComposing(""); return true; }
    if (what === "command") return command(a, b);
    return false;
  };
  return { edit, command, paste, cut, copied, text, plain: (html) => clean(html).textContent, enter, marked, modify, hostOf, active, moved: () => { goal = null; next = null; if (composing && composing.over) endComposing(); } };
};
