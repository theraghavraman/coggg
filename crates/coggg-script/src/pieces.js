// Media Source Extensions (3.6): a script hands over a film piece by piece,
// as streaming sites do. The pieces are taken apart beside the page
// (coggg-media/shelves.rs); here is what scripts see of them. media.js calls
// this once.
globalThis.__c_pieces = (nat, page) => {
  "use strict";
  const { ID, Event, EventTarget, DOMException, dispatchEvent, addTimer, handlersOf, typeOf, codecOf, can, objects, ranges, unique, origin } = page;
  const later = (f) => addTimer(f, 0, [], false);
  const tell = (o, name) => later(() => { const e = new Event(name); e.isTrusted = true; dispatchEvent(o, e); });
  const wrong = (text, name = "InvalidStateError") => new DOMException(text, name);
  const secret = new WeakMap(), S = (o) => { const s = secret.get(o); if (!s) throw new TypeError("Illegal invocation"); return s; };
  // Most bytes that a source keeps, as in other browsers.
  const MOST = { video: 150e6, audio: 24e6 };

  const IN = { mp4: "h264 h265 vp9 av1 aac mp3 opus flac", webm: "vp8 vp9 av1 opus vorbis", mpeg: "mp3", aac: "aac" };
  const SOUNDS = "aac mp3 opus flac vorbis";
  // `loosely`: without a word on what is in the file, which shows then.
  function supported(type, loosely) {
    const t = typeOf(type);
    if (!t || !IN[t.format]) return false;
    // Plain sounds have no parameter; all else says what is in it.
    if (t.format === "mpeg" || t.format === "aac") return t.codecs === null && !t.video && can(IN[t.format]);
    const known = IN[t.format].split(" ").filter((k) => t.video || SOUNDS.split(" ").includes(k));
    if (loosely && t.codecs === null) return known.some(can);
    return !!t.codecs && t.codecs.length > 0 && t.codecs.every((c) => { const k = codecOf(c); return known.includes(k) && can(k); });
  }

  const lists = new WeakMap();
  class SourceBufferList extends EventTarget {
    constructor(k, get) {
      if (k !== ID) throw new TypeError("Illegal constructor");
      super();
      lists.set(this, get);
      const index = (i) => typeof i === "string" && /^(0|[1-9]\d*)$/.test(i);
      const p = new Proxy(this, {
        get: (t, i) => (index(i) ? get()[i] : Reflect.get(t, i, t)), has: (t, i) => (index(i) ? +i < get().length : i in t),
        set: (t, i, v) => (index(i) ? false : Reflect.set(t, i, v, t)), ownKeys: (t) => [...get().keys()].map(String).concat(Reflect.ownKeys(t)),
        getOwnPropertyDescriptor: (t, i) => (index(i) ? (+i < get().length ? { value: get()[i], enumerable: true, configurable: true, writable: false } : undefined) : Reflect.getOwnPropertyDescriptor(t, i)),
      });
      lists.set(p, get);
      return p;
    }
    get length() { return lists.get(this)().length; }
    [Symbol.iterator]() { return lists.get(this)()[Symbol.iterator](); }
  }

  class SourceBuffer extends EventTarget {
    constructor(k, source, type) {
      if (k !== ID) throw new TypeError("Illegal constructor");
      super();
      const t = typeOf(type), makes = t.format === "mpeg" || t.format === "aac";
      secret.set(this, { source, type: t, n: ++numbers, updating: false, mode: makes ? "sequence" : "segments", makes, offset: 0, from: 0, to: Infinity, ranges: [], turn: 0, held: 0, begun: false, start: makes ? 0 : null, gone: false, end: 0, partial: false, shown: null });
    }
    get updating() { return S(this).updating; }
    get mode() { return S(this).mode; }
    set mode(v) {
      const s = S(this);
      v = String(v);
      if (v !== "segments" && v !== "sequence") return;
      ready(this);
      if (s.partial) throw wrong("A piece isn't complete yet");
      if (s.makes && v === "segments") throw new TypeError("This kind of file has no times of its own");
      reopen(s.source);
      if (v === "sequence") s.start = ends(s.ranges);
      s.mode = v;
    }
    get buffered() { const s = S(this); if (s.gone) throw wrong("The buffer was removed"); return (s.shown ||= ranges(rangesOf(s))); }
    get timestampOffset() { return S(this).offset; }
    set timestampOffset(v) {
      const s = S(this);
      v = number(v);
      ready(this); reopen(s.source);
      if (s.partial) throw wrong("A piece isn't complete yet");
      s.offset = v;
      if (s.mode === "sequence") s.start = v;
    }
    get appendWindowStart() { return S(this).from; }
    set appendWindowStart(v) { const s = S(this); v = number(v); ready(this); if (v < 0 || v >= s.to) throw new TypeError("The window has no beginning there"); s.from = v; }
    get appendWindowEnd() { return S(this).to; }
    set appendWindowEnd(v) { const s = S(this); v = +v; ready(this); if (isNaN(v) || v <= s.from) throw new TypeError("The window has no end there"); s.to = v; }
    appendBuffer(data) {
      const s = S(this);
      const buffer = ArrayBuffer.isView(data) ? data.buffer : data;
      if (!(buffer instanceof ArrayBuffer)) throw new TypeError("appendBuffer needs an ArrayBuffer or a view of one");
      ready(this);
      const m = S(s.source);
      if (m.film.error) throw wrong("The film is broken");
      reopen(s.source);
      const bytes = buffer.detached ? new Uint8Array(0) : ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
      if (s.held + bytes.length > MOST[s.type.video ? "video" : "audio"]) {
        nat.ask("film-tidy", m.film.id, m.film.time());
        throw wrong("There is no room for more: something has to be removed first", "QuotaExceededError");
      }
      s.updating = true;
      const n = ++s.turn;
      tell(this, "updatestart");
      // The film may be another one by then.
      later(() => { if (n === s.turn && m.film) { nat.ask("film-add", m.film.id, s.n, n, bytes.slice(), s.offset, s.from, s.to === Infinity ? 1e12 : s.to, s.mode === "sequence", s.start ?? NaN); s.start = null; } });
    }
    abort() {
      const s = S(this);
      if (s.gone) throw wrong("The buffer was removed");
      const m = S(s.source);
      if (m.state !== "open") throw wrong("The source isn't open");
      if (s.removing) throw wrong("Something is being removed");
      if (s.updating) { s.updating = false; s.turn++; tell(this, "abort"); tell(this, "updateend"); }
      nat.ask("film-reset", m.film.id, s.n);
      s.from = 0; s.to = Infinity; s.partial = false;
    }
    changeType(type) {
      const s = S(this);
      if (!arguments.length || type === "") throw new TypeError("changeType needs a type");
      ready(this);
      if (!supported(type, true)) throw wrong(`"${type}" can't be played`, "NotSupportedError");
      reopen(s.source);
      s.type = typeOf(type); s.partial = false;
      nat.ask("film-reset", S(s.source).film.id, s.n, s.type.format);
      s.makes = s.type.format === "mpeg" || s.type.format === "aac";
      if (s.makes && s.mode !== "sequence") { s.mode = "sequence"; s.start = ends(s.ranges); }
    }
    remove(from, to) {
      const s = S(this);
      if (arguments.length < 2) throw new TypeError("remove needs a beginning and an end");
      from = number(from); to = +to;
      ready(this);
      const m = S(s.source);
      if (isNaN(m.duration) || from < 0 || from > m.duration || isNaN(to) || to <= from) throw new TypeError("There is nothing between these times");
      reopen(s.source);
      cut(this, from, to);
    }
    get audioTracks() { return none; }
    get videoTracks() { return none; }
    get textTracks() { return none; }
  }
  const none = Object.freeze(Object.assign(new EventTarget(), { length: 0, getTrackById: () => null, onchange: null, onaddtrack: null, onremovetrack: null }));
  let numbers = 0;
  const number = (v) => { v = +v; if (!isFinite(v)) throw new TypeError("The value is not a number that ends"); return v; };
  const ends = (l) => (l.length ? l[l.length - 1][1] : 0);
  // What a buffer has. When all is there, its last part is as long as the
  // longest of its tracks.
  const rangesOf = (s) => { const l = s.ranges.map((r) => [...r]); if (l.length && S(s.source).state === "ended") l[l.length - 1][1] = Math.max(s.end, ends(l)); return l; };
  function cut(b, from, to) {
    const s = S(b);
    s.updating = s.removing = true;
    const n = ++s.turn, m = S(s.source);
    tell(b, "updatestart");
    later(() => { if (n === s.turn && m.film) nat.ask("film-cut", m.film.id, s.n, n, from, to === Infinity ? 1e12 : to); });
  }
  // Whether something may be done with a buffer now.
  function ready(b) {
    const s = S(b);
    if (s.gone) throw wrong("The buffer was removed");
    if (s.updating) throw wrong("The buffer is still being changed");
  }
  function reopen(ms) {
    const m = S(ms);
    if (m.state !== "ended") return;
    m.state = "open";
    for (const b of m.all) S(b).shown = null;
    nat.ask("film-all", m.film.id, false);
    tell(ms, "sourceopen");
  }
  class MediaSource extends EventTarget {
    static isTypeSupported(type) { if (!arguments.length) throw new TypeError("isTypeSupported needs a type"); return supported(type); }
    static get canConstructInDedicatedWorker() { return false; }
    constructor() {
      super();
      const m = { state: "closed", all: [], duration: NaN, film: null, live: null };
      m.list = new SourceBufferList(ID, () => m.all);
      m.playing = new SourceBufferList(ID, () => m.all.filter((b) => S(b).begun));
      secret.set(this, m);
    }
    get readyState() { return S(this).state; }
    get sourceBuffers() { return S(this).list; }
    get activeSourceBuffers() { return S(this).playing; }
    get duration() { const m = S(this); return m.state === "closed" ? NaN : m.duration; }
    set duration(v) {
      const m = S(this);
      v = +v;
      if (isNaN(v) || v < 0) throw new TypeError("The duration is not a length of time");
      if (m.state !== "open") throw wrong("The source isn't open");
      if (m.all.some((b) => S(b).updating)) throw wrong("A buffer is still being changed");
      if (v === m.duration) return;
      if (v < Math.max(0, ...m.all.map((b) => last(b)))) throw wrong("There are pictures or sounds after that: remove them first");
      m.duration = Math.max(v, ...m.all.map((b) => S(b).end));
      lasts(m);
    }
    addSourceBuffer(type) {
      if (!arguments.length || String(type) === "") throw new TypeError("addSourceBuffer needs a type");
      const m = S(this);
      if (!supported(type, true)) throw wrong(`"${type}" can't be played`, "NotSupportedError");
      if (m.all.length >= 16) throw wrong("The source has too many buffers", "QuotaExceededError");
      if (m.state !== "open") throw wrong("The source isn't open");
      // Tracks can't be added to a film that has begun.
      if (m.film.ready > 0) throw wrong("The film has begun: it takes no more buffers", "QuotaExceededError");
      const b = new SourceBuffer(ID, this, type);
      m.all.push(b);
      nat.ask("film-shelf", m.film.id, S(b).n, S(b).type.format);
      tell(m.list, "addsourcebuffer");
      return b;
    }
    removeSourceBuffer(b) {
      const m = S(this);
      if (!(b instanceof SourceBuffer)) throw new TypeError("removeSourceBuffer needs a buffer");
      const i = m.all.indexOf(b), s = S(b);
      if (i < 0) throw wrong("The buffer is not one of this source", "NotFoundError");
      if (s.updating) { s.updating = false; s.turn++; tell(b, "abort"); tell(b, "updateend"); }
      if (s.begun) tell(m.playing, "removesourcebuffer");
      s.gone = true;
      m.all.splice(i, 1);
      if (m.film) nat.ask("film-shelf", m.film.id, s.n);
      tell(m.list, "removesourcebuffer");
    }
    endOfStream(error) {
      const m = S(this);
      if (error !== undefined && error !== "network" && error !== "decode") throw new TypeError(`"${error}" is no kind of error`);
      if (m.state !== "open") throw wrong("The source isn't open");
      if (m.all.some((b) => S(b).updating)) throw wrong("A buffer is still being changed");
      over(this, error);
    }
    setLiveSeekableRange(a, b) {
      const m = S(this);
      a = number(a); b = +b;
      if (m.state !== "open") throw wrong("The source isn't open");
      if (a < 0 || !(b >= a)) throw new TypeError("The range has no such ends");
      m.live = [a, b];
    }
    clearLiveSeekableRange() { const m = S(this); if (m.state !== "open") throw wrong("The source isn't open"); m.live = null; }
  }
  const last = (b) => { const s = S(b); return s.last ?? 0; };
  function lasts(m) {
    if (!m.film) return;
    nat.ask("film-lasts", m.film.id, m.duration === Infinity ? 1e12 : m.duration);
    if (m.film.ready > 0) m.film.lasts(m.duration);
  }
  // This was all of it, or it is broken.
  function over(ms, error) {
    const m = S(ms);
    m.state = "ended";
    for (const b of m.all) S(b).shown = null;
    tell(ms, "sourceended");
    if (error === undefined) {
      const end = Math.max(0, ...m.all.map((b) => S(b).end));
      if (end !== m.duration) { m.duration = end; lasts(m); }
      nat.ask("film-all", m.film.id, true);
    } else m.film.fails(error === "network" ? 2 : 3, "the page says that it is broken");
  }
  handlersOf(MediaSource, ["sourceopen", "sourceended", "sourceclose"]); handlersOf(SourceBuffer, ["updatestart", "update", "updateend", "error", "abort"]); handlersOf(SourceBufferList, ["addsourcebuffer", "removesourcebuffer"]);
  const api = { MediaSource, SourceBuffer, SourceBufferList };
  for (const [k, c] of Object.entries(api)) {
    Object.defineProperty(c.prototype, Symbol.toStringTag, { value: k, configurable: true });
    Object.defineProperty(c, "length", { value: 0, configurable: true });
    for (const p of [c, c.prototype]) for (const n of Object.getOwnPropertyNames(p)) {
      const d = Object.getOwnPropertyDescriptor(p, n);
      if (!/^(constructor|prototype|length|name)$/.test(n) && d.configurable) Object.defineProperty(p, n, { ...d, enumerable: true });
    }
  }

  // A film takes its pieces from a source.
  function attach(ms, film, failed) {
    const m = S(ms);
    if (m.state !== "closed" || m.film) { failed("the source is in use"); return; }
    m.film = film;
    film.attached = {
      detach() {
        m.state = "closed"; m.film = null; m.duration = NaN; m.live = null;
        const had = m.all.splice(0);
        for (const b of had) { const s = S(b); if (s.updating) { s.updating = false; s.turn++; } s.gone = true; }
        if (had.some((b) => S(b).begun)) tell(m.playing, "removesourcebuffer");
        if (had.length) tell(m.list, "removesourcebuffer");
        tell(ms, "sourceclose");
      },
      duration: () => m.duration,
      // What all that play have.
      ranges() {
        const l = m.all.filter((b) => S(b).begun).map((b) => rangesOf(S(b)));
        if (!l.length) return [];
        const end = Math.max(...l.map(ends));
        if (m.state === "ended") for (const r of l) if (r.length) r[r.length - 1][1] = end;
        return l.reduce((a, b) => { const out = []; for (const x of a) for (const y of b) { const from = Math.max(x[0], y[0]), to = Math.min(x[1], y[1]); if (from < to) out.push([from, to]); } return out; });
      },
      seekable() {
        if (isNaN(m.duration)) return [];
        if (m.duration !== Infinity) return [[0, m.duration]];
        const have = film.ranges();
        if (m.live) return [[have.length ? Math.min(m.live[0], have[0][0]) : m.live[0], have.length ? Math.max(m.live[1], ends(have)) : m.live[1]]];
        return have.length ? [[0, ends(have)]] : [];
      },
      // The answer to what was added or removed.
      done(n, turn, good, held, begun, duration, offset, latest, end, partial, ...r) {
        const b = m.all.find((b) => S(b).n === n), s = b && S(b);
        if (!s) return;
        s.held = held; s.end = end; s.partial = partial;
        const was = s.ranges.flat().join();
        s.ranges = [];
        for (let i = 0; i + 1 < r.length; i += 2) s.ranges.push([r[i], r[i + 1]]);
        if (s.ranges.flat().join() !== was) s.shown = null;
        s.last = latest;
        if (s.turn !== turn) return;
        const cutting = s.removing;
        s.updating = s.removing = false;
        if (!good) { tell(b, "error"); tell(b, "updateend"); if (m.state === "open") over(ms, "decode"); return; }
        if (s.mode === "sequence" && !cutting) s.offset = offset;
        if (begun && !s.begun) {
          s.begun = true;
          if (isNaN(m.duration)) { m.duration = isNaN(duration) || duration <= 0 ? Infinity : duration; lasts(m); }
          tell(m.playing, "addsourcebuffer");
        }
        if (!cutting && end > m.duration) { m.duration = end; lasts(m); }
        tell(b, "update"); tell(b, "updateend");
      },
    };
    film.open(null, "pieces", false);
    film.holds(false);
    later(() => { if (m.film === film) { m.state = "open"; const e = new Event("sourceopen"); e.isTrusted = true; dispatchEvent(ms, e); } });
  }
  const isSource = (o) => o instanceof MediaSource;
  // An address for a source, for as long as the page is there or until it is
  // taken back.
  const addressOf = (ms) => { const u = `blob:${origin()}/${unique()}`; objects.set(u, ms); return u; };
  return { api, attach, isSource, addressOf };
};
