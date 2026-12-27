// Captions and other words that go with a film (3.6): `<track>`, the text
// tracks of `<video>` and `<audio>`, and the files they come in (WebVTT).
// media.js calls this once and says how far a film is.
globalThis.__c_captions = (nat, page) => {
  "use strict";
  const { ID, wrap, document, Event, EventTarget, DOMException, dispatchEvent, addTimer, clearTimer, microtask, URL, baseURL, classes: C, handlersOf, fetch, of, filmOf, now } = page;
  const attr = (el, n) => nat.getAttr(el[ID], n);
  const closed = (k) => { if (k !== ID) throw new TypeError("Illegal constructor"); };
  const tell = (o, name, more) => { const e = more ? new TrackEvent(name, more) : new Event(name); e.isTrusted = true; dispatchEvent(o, e); };
  const later = (f) => addTimer(f, 0, [], false);
  const KINDS = ["subtitles", "captions", "descriptions", "chapters", "metadata"];

  // ------------------------------------------------------------- one cue
  const secret = new WeakMap(), S = (o) => { const s = secret.get(o); if (!s) throw new TypeError("Illegal invocation"); return s; };
  const real = (v, endless) => { v = +v; if (isNaN(v) || (!endless && !isFinite(v)) || v === -Infinity) throw new TypeError("The time is not a number"); return v; };
  // A property that is kept beside the object, and what may be put there.
  const field = (cls, name, take) => Object.defineProperty(cls.prototype, name, { get() { return S(this)[name]; }, set(v) { const s = S(this), n = take(v, s[name]); if (n !== s[name]) { s[name] = n; if (s.track) S(s.track).changed(); } }, enumerable: true, configurable: true });
  class TextTrackCue extends EventTarget {
    constructor() {
      super();
      if (new.target === TextTrackCue) throw new TypeError("Illegal constructor");
      secret.set(this, { id: "", startTime: 0, endTime: 0, pauseOnExit: false, track: null, active: false, order: 0 });
    }
    get track() { return S(this).track; }
  }
  field(TextTrackCue, "id", String); field(TextTrackCue, "startTime", (v) => real(v)); field(TextTrackCue, "endTime", (v) => real(v, true)); field(TextTrackCue, "pauseOnExit", Boolean);
  class VTTCue extends TextTrackCue {
    constructor(a, b, text) {
      if (arguments.length < 3) throw new TypeError("VTTCue needs a beginning, an end and a text");
      super();
      Object.assign(S(this), { startTime: real(a), endTime: real(b, true), text: String(text), region: null, vertical: "", snapToLines: true, line: "auto", lineAlign: "start", position: "auto", positionAlign: "auto", size: 100, align: "center" });
    }
    getCueAsHTML() { return toNodes(S(this).text); }
  }
  const word = (...l) => (v, was) => (l.includes(String(v)) ? String(v) : was);
  const share = (v) => { v = real(v); if (v < 0 || v > 100) throw new DOMException("The value is from 0 to 100", "IndexSizeError"); return v; };
  const V = { text: String, region: (v) => { if (v !== null && !(v instanceof VTTRegion)) throw new TypeError("The value is no region"); return v; }, vertical: word("", "rl", "lr"), snapToLines: Boolean, line: (v) => (v === "auto" ? v : real(v)), lineAlign: word("start", "center", "end"),
    position: (v) => (v === "auto" ? v : share(v)), positionAlign: word("line-left", "center", "line-right", "auto"), size: share, align: word("start", "center", "end", "left", "right") };
  for (const [k, f] of Object.entries(V)) field(VTTCue, k, f);
  class VTTRegion {
    constructor() { secret.set(this, { id: "", width: 100, lines: 3, regionAnchorX: 0, regionAnchorY: 100, viewportAnchorX: 0, viewportAnchorY: 100, scroll: "" }); }
  }
  for (const [k, f] of Object.entries({ id: String, width: share, lines: (v) => v >>> 0, regionAnchorX: share, regionAnchorY: share, viewportAnchorX: share, viewportAnchorY: share, scroll: word("", "up") })) field(VTTRegion, k, f);

  // -------------------------------------------------------------- WebVTT
  const ENTITIES = { amp: "&", lt: "<", gt: ">", lrm: "\u200e", rlm: "\u200f", nbsp: "\u00a0", quot: '"', apos: "'" };
  const plain = (s) => s.replace(/&(?:#(\d+)|#x([\da-f]+)|(\w+));?/gi, (all, d, x, n) => (n ? (ENTITIES[n] ?? all) : String.fromCodePoint(Math.min(parseInt(d || x, d ? 10 : 16), 0x10ffff) || 0xfffd)));
  const TAGS = { i: "i", b: "b", u: "u", ruby: "ruby", rt: "rt", c: "span", v: "span", lang: "span" };
  function toNodes(text) {
    const root = document.createDocumentFragment(), open = [[root, ""]];
    const re = /<([^>]*)(?:>|$)|[^<]+/g;
    for (let m; (m = re.exec(text)); ) {
      const at = open[open.length - 1][0];
      if (m[1] === undefined) { at.appendChild(document.createTextNode(plain(m[0]))); continue; }
      const t = m[1];
      if (t[0] === "/") {
        const name = t.slice(1), top = open[open.length - 1][1];
        if (name === top) open.pop(); else if (name === "ruby" && top === "rt") open.splice(-2);
        continue;
      }
      const time = stamp(t);
      if (time !== null) { at.appendChild(document.createProcessingInstruction ? document.createProcessingInstruction("timestamp", t) : document.createComment(t)); continue; }
      const p = /^([a-z]+)((?:\.[^\s.]*)*)(?:\s+([^]*))?$/i.exec(t);
      if (!p || !TAGS[p[1]] || (p[1] === "rt" && open[open.length - 1][1] !== "ruby")) continue;
      const el = document.createElement(TAGS[p[1]]), names = p[2].split(".").filter(Boolean);
      if (names.length) el.className = names.join(" ");
      if (p[1] === "v") el.title = plain((p[3] || "").trim().replace(/\s+/g, " "));
      if (p[1] === "lang") el.lang = plain((p[3] || "").trim());
      at.appendChild(el);
      open.push([el, p[1]]);
    }
    if (!root.firstChild) root.appendChild(document.createTextNode(""));
    return root;
  }
  // `01:02:03.456`, or `02:03.456`
  function stamp(s) {
    const m = /^(?:(\d{2,}):)?([0-5]\d):([0-5]\d)\.(\d{3})$/.exec(s);
    return m ? (+(m[1] || 0) * 3600000 + +m[2] * 60000 + +m[3] * 1000 + +m[4]) / 1000 : null;
  }
  const percent = (s) => { const m = /^(\d+(?:\.\d+)?)%$/.exec(s); return m && +m[1] <= 100 ? +m[1] : null; };
  function settings(cue, text, regions) {
    const s = S(cue);
    for (const one of text.split(/[ \t\f]+/)) {
      const i = one.indexOf(":"), name = one.slice(0, i), v = one.slice(i + 1);
      if (i < 1 || !v) continue;
      const [a, side, rest] = v.split(",");
      if (rest !== undefined) continue;
      if (name === "region") s.region = regions.get(v) || null;
      else if (name === "vertical") { if (v === "rl" || v === "lr") s.vertical = v; }
      else if (name === "line") {
        const p = percent(a), n = /^-?\d+$/.test(a) ? +a : null;
        if ((p === null && n === null) || (side !== undefined && !/^(start|center|end)$/.test(side))) continue;
        s.line = p ?? n; s.snapToLines = p === null;
        if (side) s.lineAlign = side;
      } else if (name === "position") {
        const p = percent(a);
        if (p === null || (side !== undefined && !/^(line-left|center|line-right)$/.test(side))) continue;
        s.position = p;
        if (side) s.positionAlign = side;
      } else if (name === "size") { const p = percent(v); if (p !== null) s.size = p; }
      else if (name === "align") { if (/^(start|center|end|left|right)$/.test(v)) s.align = v; }
    }
    if (s.line !== "auto" || s.size !== 100 || s.vertical) s.region = null;
  }
  // The cues of a file; nothing if it isn't one.
  function parse(text) {
    const lines = text.replace(/\0/g, "\ufffd").replace(/^\ufeff/, "").split(/\r\n|\n|\r/), cues = [], regions = new Map();
    if (!/^WEBVTT(?:[ \t]|$)/.test(lines[0])) return null;
    let i = 1;
    if (lines[1] && lines[1].includes("-->")) i = 1; else while (i < lines.length && lines[i] !== "" && !lines[i].includes("-->")) i++;
    while (i < lines.length) {
      while (i < lines.length && lines[i] === "") i++;
      if (i >= lines.length) break;
      let id = "", head = lines[i];
      if (!head.includes("-->")) {
        if (/^(STYLE|REGION)[ \t]*$/.test(head) && !cues.length) {
          const r = /^REGION/.test(head) && new VTTRegion();
          for (i++; i < lines.length && lines[i] !== "" && !lines[i].includes("-->"); i++) if (r) region(S(r), lines[i]);
          if (r && S(r).id) regions.set(S(r).id, r);
          continue;
        }
        id = head;
        head = lines[++i];
        if (head === undefined || !head.includes("-->")) { while (i < lines.length && lines[i] !== "" && !lines[i].includes("-->")) i++; continue; }
      }
      i++;
      const m = /^[ \t\f]*([\d:.]+)[ \t\f]*-->[ \t\f]*([\d:.]+)(.*)$/.exec(head), a = m && stamp(m[1]), b = m && stamp(m[2]);
      const words = [];
      while (i < lines.length && lines[i] !== "" && !lines[i].includes("-->")) words.push(lines[i++]);
      if (!m || a === null || b === null) continue;
      const cue = new VTTCue(a, b, words.join("\n"));
      S(cue).id = id;
      settings(cue, m[3], regions);
      cues.push(cue);
    }
    return cues;
  }
  function region(r, line) {
    for (const one of line.split(/[ \t\f]+/)) {
      const i = one.indexOf(":"), name = one.slice(0, i), v = one.slice(i + 1), two = () => { const p = v.split(",").map(percent); return p.length === 2 && p[0] !== null && p[1] !== null ? p : null; };
      if (name === "id" && v && !v.includes("-->")) r.id = v;
      else if (name === "width") r.width = percent(v) ?? r.width;
      else if (name === "lines") { if (/^\d+$/.test(v)) r.lines = +v; }
      else if (name === "regionanchor") { const p = two(); if (p) [r.regionAnchorX, r.regionAnchorY] = p; }
      else if (name === "viewportanchor") { const p = two(); if (p) [r.viewportAnchorX, r.viewportAnchorY] = p; }
      else if (name === "scroll" && v === "up") r.scroll = v;
    }
  }

  // ------------------------------------------------------- tracks, lists
  // A list that shows what is in an array.
  const listed = (o, get) => new Proxy(o, {
    get: (t, k) => (typeof k === "string" && /^(0|[1-9]\d*)$/.test(k) ? get()[k] : Reflect.get(t, k, t)),
    has: (t, k) => (typeof k === "string" && /^(0|[1-9]\d*)$/.test(k) ? +k < get().length : k in t),
    set: (t, k, v) => (typeof k === "string" && /^(0|[1-9]\d*)$/.test(k) ? false : Reflect.set(t, k, v, t)),
    defineProperty: (t, k, d) => (typeof k === "string" && /^(0|[1-9]\d*)$/.test(k) ? false : Reflect.defineProperty(t, k, d)),
    ownKeys: (t) => [...get().keys()].map(String).concat(Reflect.ownKeys(t)),
    getOwnPropertyDescriptor: (t, k) => (typeof k === "string" && /^(0|[1-9]\d*)$/.test(k) ? (+k < get().length ? { value: get()[k], enumerable: true, configurable: true, writable: false } : undefined) : Reflect.getOwnPropertyDescriptor(t, k)),
  });
  const gets = new WeakMap();
  class TextTrackCueList {
    constructor(k, get) { closed(k); const p = listed(this, get); gets.set(this, get); gets.set(p, get); return p; }
    get length() { return gets.get(this)().length; }
    getCueById(id) { id = String(id); return (id !== "" && gets.get(this)().find((c) => S(c).id === id)) || null; }
    [Symbol.iterator]() { return gets.get(this)()[Symbol.iterator](); }
  }
  let order = 0;
  class TextTrack extends EventTarget {
    constructor(k, kind, label, language, mode, el = null) {
      closed(k);
      super();
      const s = { kind, label, language, mode, el, cues: [], list: null, active: null, media: null, changed: () => { sort(s.cues); marches(s.media); } };
      s.all = new TextTrackCueList(ID, () => s.cues); s.now = new TextTrackCueList(ID, () => s.cues.filter((c) => S(c).active));
      secret.set(this, s);
    }
    get kind() { const s = S(this); return s.el ? kindOf(s.el) : s.kind; }
    get label() { const s = S(this); return s.el ? attr(s.el, "label") ?? "" : s.label; }
    get language() { const s = S(this); return s.el ? attr(s.el, "srclang") ?? "" : s.language; }
    get id() { const s = S(this); return s.el ? attr(s.el, "id") ?? "" : ""; }
    get inBandMetadataTrackDispatchType() { return ""; }
    get mode() { return S(this).mode; }
    set mode(v) {
      const s = S(this);
      v = String(v);
      if (!/^(disabled|hidden|showing)$/.test(v) || v === s.mode) return;
      s.mode = v;
      if (v === "disabled") for (const c of s.cues) S(c).active = false;
      if (s.el && v !== "disabled") load(s.el);
      if (s.media) { const l = listOf(s.media); later(() => tell(l, "change")); marches(s.media); }
    }
    get cues() { const s = S(this); return s.mode === "disabled" ? null : s.all; }
    get activeCues() { const s = S(this); return s.mode === "disabled" ? null : s.now; }
    addCue(c) {
      if (!(c instanceof TextTrackCue)) throw new TypeError("addCue needs a cue");
      const s = S(this), k = S(c);
      if (k.track) k.track.removeCue(c);
      k.track = this; k.order = ++order;
      s.cues.push(c);
      s.changed();
    }
    removeCue(c) {
      if (!(c instanceof TextTrackCue)) throw new TypeError("removeCue needs a cue");
      const s = S(this), i = s.cues.indexOf(c);
      if (i < 0) throw new DOMException("The cue is not one of this track", "NotFoundError");
      s.cues.splice(i, 1);
      Object.assign(S(c), { track: null, active: false });
      marches(s.media);
    }
  }
  const sort = (l) => l.sort((a, b) => { const x = S(a), y = S(b); return x.startTime - y.startTime || y.endTime - x.endTime || x.order - y.order; });
  class TextTrackList extends EventTarget {
    constructor(k, get) { closed(k); super(); gets.set(this, get); const p = listed(this, get); gets.set(p, get); return p; }
    get length() { return gets.get(this)().length; }
    getTrackById(id) { id = String(id); return gets.get(this)().find((t) => t.id === id) || null; }
    [Symbol.iterator]() { return gets.get(this)()[Symbol.iterator](); }
  }
  class TrackEvent extends Event { constructor(type, o) { super(type, o); Object.defineProperty(this, "track", { value: (o && o.track) ?? null, enumerable: true, configurable: true }); } }
  handlersOf(TextTrackCue, ["enter", "exit"]); handlersOf(TextTrack, ["cuechange"]); handlersOf(TextTrackList, ["change", "addtrack", "removetrack"]);

  // The tracks of a film: those of its elements, then those of scripts.
  const lists = new WeakMap();
  const own = (m) => { let l = lists.get(m); if (!l) { const get = () => l.elements.concat(l.added); lists.set(m, (l = { elements: [], added: [], chosen: false, list: null, timer: 0, at: 0, words: "" })); l.list = new TextTrackList(ID, get); } return l; };
  const listOf = (m) => own(m).list;
  const add = (m, kind, label, language) => {
    const l = own(m), t = new TextTrack(ID, kind, label, language, "hidden");
    S(t).media = m;
    l.added.push(t);
    later(() => tell(l.list, "addtrack", { track: t }));
    return t;
  };
  const remove = (m, t) => {
    const l = own(m), i = l.added.indexOf(t);
    if (i < 0) throw new DOMException("The track is not one that a script added here", "NotFoundError");
    l.added.splice(i, 1);
    S(t).media = null;
    later(() => tell(l.list, "removetrack", { track: t }));
    marches(m);
  };

  // --------------------------------------------------------- `<track>`
  const loads = new WeakMap(), stateOf = (el) => { let s = loads.get(el); if (!s) { loads.set(el, (s = { ready: 0, src: attr(el, "src"), number: 0, planned: false, track: null })); s.track = new TextTrack(ID, "", "", "", "disabled", el); } return s; };
  const kindOf = (el) => { const k = attr(el, "kind"); return k === null ? "subtitles" : KINDS.includes(k.toLowerCase()) ? k.toLowerCase() : "metadata"; };
  const parentOf = (el) => { const p = nat.parent(el[ID]), t = p >= 0 && nat.nodeType(p) === 1 && nat.tag(p); return t === "video" || t === "audio" ? wrap(p) : null; };
  function load(el, again) {
    const s = stateOf(el);
    if (((s.ready !== 0 || s.planned) && !again) || S(s.track).mode === "disabled" || !parentOf(el)) return;
    const n = ++s.number;
    s.ready = 0; s.planned = true;
    microtask(() => {
      if (n !== s.number) return;
      s.ready = 1; s.planned = false;
      const m = parentOf(el), src = attr(el, "src"), cors = m && attr(m, "crossorigin");
      const failed = () => later(() => { if (n === s.number) { s.ready = 3; tell(el, "error"); } });
      let url = null;
      try { url = src ? new URL(src, baseURL()).href : null; } catch (e) {}
      if (!url) { failed(); return; }
      fetch(url, cors === null || cors === undefined ? { mode: "same-origin" } : { mode: "cors", credentials: /^use-credentials$/i.test(cors) ? "include" : "same-origin" })
        .then((r) => { if (!r.ok) throw new TypeError(String(r.status)); return r.text(); })
        .then((text) => {
          if (n !== s.number) return;
          const cues = parse(text);
          if (!cues) { failed(); return; }
          later(() => {
            if (n !== s.number) return;
            const t = S(s.track);
            for (const c of cues) { Object.assign(S(c), { track: s.track, order: ++order }); t.cues.push(c); }
            t.changed();
            s.ready = 2;
            tell(el, "load");
          });
        }, failed);
    });
  }
  // Another file: what was there is gone.
  function changed(el) {
    const s = stateOf(el), t = S(s.track), src = attr(el, "src");
    if (src === s.src && src !== null && src !== "") return;
    // Whoever waited for the one before hears that it won't come.
    if (s.ready === 1) later(() => tell(el, "error"));
    s.src = src;
    for (const c of t.cues.splice(0)) Object.assign(S(c), { track: null, active: false });
    s.number++;
    const was = s.ready;
    s.ready = 0;
    if (t.media) marches(t.media);
    if (attr(el, "src") !== null || was) load(el, true);
  }
  function came(el) {
    const m = parentOf(el);
    if (!m) return;
    const s = stateOf(el), t = S(s.track), l = own(m);
    if (t.media === m) return;
    t.media = m;
    // In the order of the page.
    const place = (x) => nat.children(m[ID]).indexOf(S(x).el[ID]), at = place(s.track);
    const i = l.elements.findIndex((x) => place(x) > at);
    l.elements.splice(i < 0 ? l.elements.length : i, 0, s.track);
    later(() => { if (t.media === m) tell(l.list, "addtrack", { track: s.track }); });
    // The one that the page wants shown at first.
    later(() => { if (t.media === m) choose(el, s, t, l); });
    load(el);
    marches(m);
  }
  function choose(el, s, t, l) {
    if (attr(el, "default") !== null && t.mode === "disabled") {
      const kind = s.track.kind, words = /^(subtitles|captions)$/.test(kind);
      const taken = words && l.elements.some((x) => x !== s.track && S(x).mode === "showing" && /^(subtitles|captions)$/.test(x.kind));
      if (words ? !taken : kind === "metadata") s.track.mode = words ? "showing" : "hidden";
      else if (kind === "chapters" || kind === "descriptions") s.track.mode = kind === "chapters" ? "hidden" : "showing";
    }
  }
  function left(el, m) {
    const s = loads.get(el), t = s && S(s.track);
    if (!t || !t.media || parentOf(el) === t.media) return;
    const l = own(t.media), i = l.elements.indexOf(s.track);
    m = t.media;
    if (i >= 0) l.elements.splice(i, 1);
    t.media = null;
    for (const c of t.cues) S(c).active = false;
    later(() => tell(l.list, "removetrack", { track: s.track }));
    marches(m);
  }

  // ------------------------------------------------------ as time goes by
  // The film is at another place, or its words are others: tell the cues
  // that begin and end, and show what is to be shown. `jumped`: it didn't
  // get there by playing.
  function marches(m, jumped) {
    const l = m && lists.get(m), f = m && filmOf(m);
    if (!l || !f) return;
    const tracks = l.elements.concat(l.added).filter((t) => S(t).mode !== "disabled");
    if (!tracks.length && !l.words) return;
    const t = f.time(), from = l.at, goes = !f.paused && !f.seeking;
    l.at = t;
    // Nothing is said before the film has begun.
    if (f.ready > 0 && !f.poster && !f.seeking) {
      const events = [], touched = new Set();
      let stop = false;
      for (const track of tracks) for (const c of S(track).cues) {
        const s = S(c), on = s.startTime <= t && s.endTime > t;
        const missed = !jumped && !on && !s.active && s.startTime > from && s.endTime <= t && from < t;
        if (on === s.active && !missed) continue;
        touched.add(track);
        if (missed || on) events.push([s.startTime, 0, c, "enter", s.order]);
        if (missed || !on) { events.push([Math.max(s.startTime, s.endTime), 1, c, "exit", s.order]); if (s.pauseOnExit && !jumped) stop = true; }
        s.active = on;
      }
      events.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[4] - b[4]);
      if (events.length) later(() => {
        for (const [, , c, name] of events) tell(c, name);
        for (const track of touched) { tell(track, "cuechange"); if (S(track).el) tell(S(track).el, "cuechange"); }
      });
      if (stop && goes) f.pause();
    }
    // Come again when the next one begins or ends.
    clearTimer(l.timer);
    if (goes && f.at.moves) {
      let next = Infinity;
      for (const track of tracks) for (const c of S(track).cues) { const s = S(c); for (const x of [s.startTime, s.endTime]) if (x > t && x < next) next = x; }
      if (next < Infinity) l.timer = addTimer(() => marches(m), Math.max(1, ((next - t) * 1000) / f.rate), [], false);
    }
    const shown = tracks.filter((x) => S(x).mode === "showing" && /^(subtitles|captions)$/.test(x.kind));
    const words = f.poster ? "" : shown.flatMap((x) => S(x).cues.filter((c) => S(c).active && S(c).text).map((c) => toNodes(S(c).text).textContent)).join("\n");
    if (words !== l.words) { l.words = words; nat.film("words", m[ID], words); }
  }
  // Another film: nothing is said any more.
  function clear(m) {
    const l = lists.get(m);
    if (!l) return;
    clearTimer(l.timer);
    l.at = 0;
    for (const t of l.elements.concat(l.added)) for (const c of S(t).cues) S(c).active = false;
    if (l.words) { l.words = ""; nat.film("words", m[ID], ""); }
  }

  const T = C.HTMLTrackElement;
  const define = (o) => { for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(o))) Object.defineProperty(T.prototype, k, { ...d, enumerable: true, configurable: true }); };
  define({ get track() { return stateOf(this).track; }, get readyState() { return stateOf(this).ready; } });
  for (const [k, v] of Object.entries({ NONE: 0, LOADING: 1, LOADED: 2, ERROR: 3 })) for (const on of [T, T.prototype]) Object.defineProperty(on, k, { value: v, enumerable: true, configurable: true });
  const api = { TextTrack, TextTrackCue, VTTCue, VTTRegion, TextTrackList, TextTrackCueList, TrackEvent };
  for (const [k, c] of Object.entries(api)) Object.defineProperty(c.prototype, Symbol.toStringTag, { value: k, configurable: true });

  return { api, listOf, add, remove, KINDS, marches, clear, came, left, changed, isTrack: (t) => t instanceof TextTrack };
};
