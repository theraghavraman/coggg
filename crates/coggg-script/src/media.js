// `<video>`, `<audio>` and `new Audio()` (3.6): the state of a film as
// scripts see it, and its events in the order of the standard. The file is
// loaded and played beside the page (media/reel.rs), which tells how far it
// is. prelude.js calls this once.
globalThis.__c_films = (nat, page) => {
  "use strict";
  const { ID, wrap, document, Event, EventTarget, DOMException, dispatchEvent, addTimer, microtask, background, URL, baseURL, classes: C, handlersOf, handler, matchMedia, reportError, Blob, calls } = page;
  const EMPTY = 0, IDLE = 1, LOADING = 2, NO_SOURCE = 3;
  const NOTHING = 0, METADATA = 1, CURRENT = 2, FUTURE = 3, ENOUGH = 4;
  const attr = (el, n) => nat.getAttr(el[ID], n);
  const put = (el, n, v) => { if (v === null) nat.removeAttr(el[ID], n); else nat.setAttr(el[ID], n, String(v)); };
  const clock = () => nat.env("now");
  const closed = (k) => { if (k !== ID) throw new TypeError("Illegal constructor"); };
  const tag = (c, name) => Object.defineProperty(c.prototype, Symbol.toStringTag, { value: name, configurable: true });
  // Takes the place of what a class has, getters and all.
  const add = (cls, from) => {
    const all = Object.getOwnPropertyDescriptors(from);
    for (const k of Reflect.ownKeys(all)) Object.defineProperty(cls.prototype, k, { ...all[k], enumerable: true, configurable: true });
  };
  const constants = (cls, o) => { for (const [k, v] of Object.entries(o)) for (const on of [cls, cls.prototype]) Object.defineProperty(on, k, { value: v, enumerable: true, configurable: true }); };

  class TimeRanges {
    #r;
    constructor(k, r) { closed(k); this.#r = r; }
    get length() { return this.#r.length; }
    #at(i, side) { if (!((i = i >>> 0) < this.#r.length)) throw new DOMException(`There is no part ${i}`, "IndexSizeError"); return this.#r[i][side]; }
    start(i) { if (!arguments.length) throw new TypeError("start needs a number"); return this.#at(i, 0); }
    end(i) { if (!arguments.length) throw new TypeError("end needs a number"); return this.#at(i, 1); }
  }
  tag(TimeRanges, "TimeRanges");
  const ranges = (r) => new TimeRanges(ID, r);
  class MediaError {
    #code; #message;
    constructor(k, code, message) { closed(k); this.#code = code; this.#message = message; }
    get code() { return this.#code; }
    get message() { return this.#message; }
  }
  tag(MediaError, "MediaError");
  constants(MediaError, { MEDIA_ERR_ABORTED: 1, MEDIA_ERR_NETWORK: 2, MEDIA_ERR_DECODE: 3, MEDIA_ERR_SRC_NOT_SUPPORTED: 4 });

  // ---------------------------------------------------- what can be played
  const NAMES = ["h264", "h265", "vp8", "vp9", "av1", "aac", "mp3", "opus", "vorbis", "flac"];
  let able = null;
  const can = (codec) => codec === "pcm" || (able ||= nat.db("film-can"))[NAMES.indexOf(codec)] === true;
  const CODECS = [[/^avc[1-4](\.[0-9a-f]{6}|\.\d+\.\d+)?$/i, "h264"], [/^(hvc1|hev1)(\..+)?$/i, "h265"], [/^(vp8|vp08)(\..+)?$/i, "vp8"], [/^(vp9(\.0)?|vp09(\.\d+){3,8})$/i, "vp9"], [/^av01(\.\w+){3,9}$/i, "av1"],
    [/^mp4a\.(40(\.0?[25]|\.29|\.42)|67|66|68)$/i, "aac"], [/^(mp3|mp4a\.(69|6b|40\.34))$/i, "mp3"], [/^opus$/i, "opus"], [/^vorbis$/i, "vorbis"], [/^flac$/i, "flac"], [/^1$/, "pcm"]];
  const IN = {
    mp4: "h264 h265 vp9 av1 aac mp3 opus flac", webm: "vp8 vp9 av1 opus vorbis", ogg: "opus vorbis flac", mpeg: "mp3", aac: "aac", flac: "flac", wav: "pcm",
  };
  const KINDS = { mp4: "mp4", "x-m4v": "mp4", "x-m4a": "mp4", m4a: "mp4", quicktime: "mp4", webm: "webm", ogg: "ogg", mpeg: "mpeg", mp3: "mpeg", aac: "aac", aacp: "aac", "x-aac": "aac", flac: "flac", "x-flac": "flac", wav: "wav", "x-wav": "wav", wave: "wav", "vnd.wave": "wav" };
  // What a type says: its format, its codecs (`null` if it names none).
  const typeOf = (type) => {
    const m = /^\s*(video|audio|application)\/([\w.+-]+)\s*(;.*)?$/is.exec(String(type));
    if (!m) return null;
    const format = m[1].toLowerCase() === "application" && !/^(ogg|mp4)$/i.test(m[2]) ? undefined : KINDS[m[2].toLowerCase()];
    if (!format) return null;
    const c = /;\s*codecs\s*=\s*("([^"]*)"|[^;\s]*)/i.exec(m[3] || "");
    return { format, video: m[1].toLowerCase() === "video", codecs: c ? (c[2] ?? c[1]).split(",").map((s) => s.trim()).filter(Boolean) : null };
  };
  const codecOf = (name) => { const c = CODECS.find(([r]) => r.test(name)); return c && c[1]; };
  const canPlay = (type) => {
    const t = typeOf(type);
    if (!t) return "";
    const known = IN[t.format].split(" ");
    if (!t.codecs || !t.codecs.length) return known.some(can) ? "maybe" : "";
    return t.codecs.every((c) => { const k = codecOf(c); return known.includes(k) && can(k); }) ? "probably" : "";
  };

  // ------------------------------------------------------------- one film
  const all = new WeakMap();
  // Films that aren't on the page and have been played: only a few of them
  // stay loaded.
  const idle = [], MOST_IDLE = 32;
  // Objects with an address of their own (MediaSource), by that address.
  const objects = new Map(), bare = (url) => url.replace(/#.*$/, "");
  const of = (el) => {
    let f = all.get(el);
    if (f) return f;
    if (!(el instanceof C.HTMLMediaElement) || el[ID] === undefined) throw new TypeError("Illegal invocation");
    f = new Film(el);
    all.set(el, f);
    return f;
  };

  class Film {
    constructor(el) {
      this.el = el;
      this.isVideo = el.localName === "video";
      this.net = EMPTY; this.ready = NOTHING; this.error = null; this.src = ""; this.object = null;
      // Counts loads: what was planned before the last one is off.
      this.load_ = 0;
      this.paused = true; this.autoplaying = true; this.poster = true; this.pending = [];
      // Without a word from a script, it is silent if the page says so.
      this.volume = 1; this.silent = null; this.usualRate = 1; this.rate = 1; this.pitch = true;
      this.id = 0; this.held = null; this.begun = null;
      this.frames = new Map(); this.shown = 0; this.lastFrame = null;
      this.clear();
    }
    // Nothing is known of the file.
    clear() {
      this.duration = NaN; this.width = 0; this.height = 0; this.hasVideo = false; this.hasSound = true; this.first = 0;
      this.at = { t: 0, since: 0, moves: false }; this.seeking = false; this.turn = 0; this.atEnd = false; this.met = false;
      this.buffered = []; this.played = []; this.bytes = 0; this.told = 0; this.updated = 0; this.going = false; this.tail = null;
    }

    get muted() { return this.silent ?? attr(this.el, "muted") !== null; }

    // ---- events
    // A task of its own, unless another film is loaded before it runs.
    later(f) { const n = this.load_; addTimer(() => { if (n === this.load_) f(); }, 0, [], false); }
    fire(name) { const e = new Event(name); e.isTrusted = true; dispatchEvent(this.el, e); }
    tell(name) { this.later(() => this.fire(name)); }
    take() { return this.pending.splice(0); }
    // The page's `load` waits for the first picture.
    holds(on) { if (on) holding.add(this); else if (holding.delete(this) && !holding.size) free(); }

    // ---- loading
    load() {
      this.settle();
      this.load_++;
      this.held = null;
      if (this.net === LOADING || this.net === IDLE) this.tell("abort");
      if (this.net !== EMPTY) {
        this.tell("emptied");
        this.close();
        this.net = EMPTY;
        const was = this.time();
        this.ready = NOTHING;
        if (!this.paused) {
          this.paused = true;
          const p = this.take();
          for (const r of p) r.no(new DOMException("Another film was loaded", "AbortError"));
        }
        this.clear();
        if (was > 0) this.tell("timeupdate");
      }
      this.rate = this.usualRate;
      this.error = null; this.autoplaying = true;
      captions.clear(this.el);
      // An address of an object may be taken back at once.
      this.entry = objects.get(bare(this.resolve(attr(this.el, "src") || "") || "")) || null;
      this.select();
    }
    // Promises whose time had come are kept when another film is loaded.
    settle() { const l = this.begun; this.begun = null; if (l) for (const r of l) r.ok(); }
    close() {
      if (this.attached) { this.attached.detach(); this.attached = null; }
      if (!this.id) return;
      background.delete(this.id);
      nat.ask("film-close", this.id);
      nat.film("close", this.el[ID]);
      this.id = 0;
    }
    // The standard's resource selection.
    select() {
      this.net = NO_SOURCE; this.showPoster(true); this.last = null; this.waiting = false;
      this.holds(true);
      const n = this.load_;
      microtask(() => {
        if (n !== this.load_) return;
        const el = this.el, src = attr(el, "src");
        const child = this.object === null && src === null ? this.nextSource(null) : null;
        if (this.object === null && src === null && !child) { this.net = EMPTY; this.holds(false); return; }
        this.net = LOADING;
        this.tell("loadstart");
        const failed = (why) => this.unsupported(why);
        if (this.object !== null) { this.src = ""; this.fetch(null, failed, this.object); return; }
        if (child) { this.tryNext(null); return; }
        const url = this.resolve(src);
        if (!url) { failed(`"${src}" is no address`); return; }
        this.src = url;
        this.fetch(url, failed);
      });
    }
    resolve(src) { try { return src !== "" ? new URL(src, baseURL()).href : null; } catch (e) { return null; } }
    nextSource(after) {
      let c = after ? nat.children(this.el[ID]).indexOf(after[ID]) + 1 : 0;
      if (after && !c) c = Infinity;
      for (const list = nat.children(this.el[ID]); c < list.length; c++) if (nat.nodeType(list[c]) === 1 && nat.tag(list[c]) === "source") return wrap(list[c]);
      return null;
    }
    // Try one `<source>` after the other.
    tryNext(after) {
      const c = this.nextSource(after), n = this.load_;
      if (!c) { this.net = NO_SOURCE; this.last = after; this.waiting = true; this.later(() => this.holds(false)); return; }
      const failed = () => {
        this.close();
        this.later(() => { const e = new Event("error"); e.isTrusted = true; dispatchEvent(c, e); });
        microtask(() => { if (n === this.load_) this.tryNext(c); });
      };
      const url = this.resolve(attr(c, "src") || ""), type = attr(c, "type"), media = attr(c, "media");
      if (!url || (type && canPlay(type) === "") || (media && !matchMedia(media).matches)) { failed(); return; }
      this.net = LOADING; this.src = url;
      this.fetch(url, failed);
    }
    fetch(url, failed, object = null) {
      this.failed = failed;
      if (url !== null && !object) {
        object = objects.get(bare(url)) || this.entry;
        if (!object && /^blob:/i.test(url) && !nat.isObject(url)) { failed("there is no such object"); return; }
      }
      let hash = "";
      try { hash = decodeURIComponent((url || "").split("#")[1] || ""); } catch (e) {}
      const part = /(?:^|&)t=(?:npt:)?([\d.:]*)(?:,([\d.:]+))?(?:&|$)/.exec(hash);
      const seconds = (s) => (s ? s.split(":").reduce((a, v) => a * 60 + (+v || 0), 0) : 0);
      if (part) { this.first = this.first || seconds(part[1]); this.stopAt = part[2] ? seconds(part[2]) : null; } else this.stopAt = null;
      const begin = () => {
        this.held = null; this.net = LOADING;
        if (object instanceof Blob) url = URL.createObjectURL(object);
        else if (calls().isStream(object)) { this.attached = calls().attach(object, this); this.sound(); return; }
        else if (object) { pieces.attach(object, this, failed); return; }
        const cors = attr(this.el, "crossorigin");
        this.open(url, cors === null ? "no-cors" : "cors", cors === null || /^use-credentials$/i.test(cors));
      };
      if (!object && this.level() === "none") {
        this.held = begin; this.net = IDLE;
        this.tell("suspend");
        this.later(() => this.holds(false));
      } else begin();
    }
    level() {
      if (!this.paused || attr(this.el, "autoplay") !== null) return "auto";
      const p = attr(this.el, "preload");
      return p === null || /^metadata$/i.test(p) || !/^(none|auto|)$/i.test(p) ? "metadata" : p.toLowerCase() || "auto";
    }
    // Begin what was put off.
    wake() {
      if (this.held) this.held();
      else if (this.id) nat.ask("film-level", this.id, this.level());
    }
    open(url, mode, credentials, from = 0) {
      const id = (this.id = nat.film("open", this.el[ID]));
      background.set(id, (kind, ...v) => { if (id === this.id) { this.news(kind, v); this.show(); } });
      nat.ask("film", id, url, mode, credentials, attr(this.el, "referrerpolicy") || "", this.level(), this.isVideo);
      this.back = url === null || this.attached ? null : { url, mode, credentials };
      this.going = false; this.turn = 0;
      if (!this.poster) this.showPoster(false);
      if (this.frames.size) nat.ask("film-frames", id, true);
      this.sound();
      if (from) this.send(from);
      this.sync();
    }
    // The file can't be had, or is nothing that can be played.
    unsupported(why) {
      this.close();
      this.error = new MediaError(ID, 4, String(why || ""));
      this.net = NO_SOURCE; this.showPoster(true); this.show();
      const p = this.take();
      this.later(() => {
        this.fire("error");
        for (const r of p) r.no(new DOMException("The film can't be played: " + why, "NotSupportedError"));
        this.holds(false);
      });
    }

    // A stream of tracks (a call) begins or is over.
    streams(on) {
      if (on && this.ready === NOTHING) this.meta(Infinity, 0, 0, false, true, true);
      if (on) { this.atEnd = false; this.duration = Infinity; this.readyIs(ENOUGH); this.at = { t: this.time(), since: clock(), moves: this.going }; }
      else this.ended(this.time());
      this.sync(); this.show();
    }

    // ---- what is told of it
    news(kind, v) {
      switch (kind) {
        case "meta": return this.meta(...v);
        case "done": return this.attached && this.attached.done(...v);
        case "ready": return v[1] === this.turn ? this.readyIs(v[0]) : undefined;
        case "loaded": return this.loaded(...v);
        case "time": this.shown = v[3]; return v[2] === this.turn ? this.timeIs(v[0], v[1]) : undefined;
        case "seeked": return this.seeked(v[0]);
        case "ended": return v[1] === this.turn ? this.ended(v[0]) : undefined;
        case "duration": return this.lasts(v[0]);
        case "size": return this.sized(v[0], v[1], true);
        case "stalled": return this.tell("stalled");
        case "frame": return this.framed(v[0]);
        case "failed": return this.fails(v[0], v[1]);
      }
    }
    meta(duration, width, height, video, sound, clean) {
      this.duration = this.attached ? this.attached.duration() : duration;
      this.hasVideo = video; this.hasSound = sound;
      this.later(() => this.fire("durationchange"));
      if (video && this.isVideo) this.sized(width, height, clean);
      this.readyIs(METADATA);
      if (this.first > 0) { this.seek(this.first); this.first = 0; }
      // Now it is known that it would be heard.
      if (!this.paused && !this.allowed()) this.stop("Nobody has clicked or typed anything in the page yet, so it may not make a sound", "NotAllowedError");
    }
    sized(width, height, clean) {
      this.width = width; this.height = height;
      nat.film("size", this.el[ID], width, height, !!clean);
      this.tell("resize");
    }
    readyIs(n) {
      const was = this.ready;
      if (n === was) return;
      this.ready = n;
      if (was === NOTHING) this.tell("loadedmetadata");
      if (n >= CURRENT && !this.met) { this.met = true; this.tell("loadeddata"); this.later(() => this.holds(false)); }
      if (was >= FUTURE && n <= CURRENT && this.wants()) { this.tell("timeupdate"); this.tell("waiting"); }
      if (was < FUTURE && n >= FUTURE) {
        this.tell("canplay");
        if (!this.paused) this.playing();
      }
      if (n === ENOUGH) { this.tell("canplaythrough"); this.autoplay(); }
    }
    autoplay() {
      if (this.ready !== ENOUGH || !this.autoplaying || !this.paused || attr(this.el, "autoplay") === null || !this.allowed()) return;
      this.paused = false; this.showPoster(false);
      this.tell("play");
      this.playing();
      this.sync();
    }
    // It plays, or would if there were more of it.
    wants() { return !this.paused && !this.over() && !this.error; }
    playing() {
      const p = (this.begun = [...(this.begun || []), ...this.take()]);
      this.later(() => { this.fire("playing"); if (this.begun === p) this.begun = null; for (const r of p) r.ok(); });
    }
    loaded(loading, bytes, ...r) {
      this.buffered = [];
      for (let i = 0; i + 1 < r.length; i += 2) this.buffered.push([r[i], r[i + 1]]);
      const t = clock(), more = bytes !== this.bytes;
      this.more = loading;
      this.bytes = bytes;
      if (loading) {
        this.net = LOADING;
        if (more && t - this.told >= 350) { this.told = t; this.tell("progress"); }
      } else if (this.net === LOADING) {
        this.told = t;
        // Another part may be on its way by then.
        this.later(() => { this.fire("progress"); });
        this.later(() => { if (!this.more) { this.net = IDLE; this.fire("suspend"); } });
      }
    }
    lasts(d) {
      if (Object.is(d, this.duration)) return;
      const t = this.time();
      this.duration = d;
      if (t > d) this.seek(d);
      this.tell("durationchange");
    }
    timeIs(t, moves) {
      if (this.seeking || this.over()) return;
      if (t > this.duration) t = this.duration;
      const was = this.time(), now = clock();
      if (!moves && this.paused && Math.abs(t - was) < 0.3) return;
      // It doesn't go back by a little because the clocks differ.
      if (moves && was > t && was - t < 0.25) t = was;
      if (this.at.moves && t > this.at.t) this.wasPlayed(this.at.t, t);
      this.at = { t, since: now, moves: moves && !this.paused };
      if (this.stopAt !== null && this.stopAt !== undefined && t >= this.stopAt) { this.stopAt = null; this.pause(); return; }
      if (moves && !this.paused && now - this.updated >= 190) { this.updated = now; this.tell("timeupdate"); }
      captions.marches(this.el);
    }
    wasPlayed(a, b) {
      const l = [...this.played, [a, b]].sort((x, y) => x[0] - y[0]), out = [];
      for (const r of l) { const o = out[out.length - 1]; if (o && r[0] <= o[1] + 0.05) o[1] = Math.max(o[1], r[1]); else out.push([...r]); }
      this.played = out;
    }
    ended(t) {
      const end = isFinite(this.duration) ? Math.max(this.duration, 0) : t;
      if (this.at.moves || end - this.at.t < 0.3) this.wasPlayed(this.at.t, end);
      this.at = { t: end, since: clock(), moves: false };
      if (attr(this.el, "loop") !== null) { this.seek(0); return; }
      this.atEnd = true;
      captions.marches(this.el);
      this.later(() => {
        this.fire("timeupdate");
        if (!this.over()) return;
        if (!this.paused) {
          this.paused = true;
          const p = this.take();
          this.fire("pause");
          for (const r of p) r.no(new DOMException("The film is over", "AbortError"));
        }
        this.fire("ended");
        this.sync(); this.show(); this.rests();
      });
    }
    fails(code, why) {
      if (this.ready === NOTHING) { this.failed(why); return; }
      if (!this.attached) this.close();
      this.error = new MediaError(ID, code, String(why || ""));
      this.net = IDLE; this.at = { t: this.time(), since: 0, moves: false }; this.going = false;
      this.tell("error");
      this.show();
    }

    ranges() { return this.attached ? this.attached.ranges() : this.buffered; }

    // ---- playing
    // A page is heard only after its user has done something in it.
    allowed() { return this.muted || (this.isCall() && calls().hears()) || this.volume === 0 || nat.env("touched") || (this.ready >= METADATA && !this.hasSound); }
    isCall() { return this.object !== null && calls().isStream(this.object); }
    start() {
      if (this.net === EMPTY) this.select();
      if (this.over() || this.atEnd) this.seek(0);
      if (this.paused) {
        this.paused = false;
        this.showPoster(false);
        this.tell("play");
        if (this.ready <= CURRENT) this.tell("waiting"); else this.playing();
      } else if (this.ready >= FUTURE) { const p = this.take(); this.later(() => { for (const r of p) r.ok(); }); }
      this.autoplaying = false;
      const i = idle.indexOf(this);
      if (i >= 0) idle.splice(i, 1);
      if (!this.id && this.back && this.ready > NOTHING && !this.error) this.open(this.back.url, this.back.mode, this.back.credentials, this.time());
      this.wake();
      this.sync(); this.show();
      captions.marches(this.el);
    }
    pause() {
      if (this.net === EMPTY) this.select();
      this.stop("The film was stopped before it began", "AbortError");
    }
    stop(why, name) {
      this.autoplaying = false;
      if (this.paused) return;
      this.at = { t: this.time(), since: 0, moves: false };
      this.paused = true;
      const p = this.take();
      this.later(() => { this.fire("timeupdate"); this.fire("pause"); for (const r of p) r.no(new DOMException(why, name)); });
      this.sync(); this.show(); this.rests();
    }
    // Whether it has come to its end.
    over() { return this.ready >= METADATA && attr(this.el, "loop") === null && (this.atEnd || (this.at.t >= this.duration && !this.at.moves)); }
    sync() {
      const go = !this.paused && !this.over() && this.rate > 0;
      if (this.id && go !== this.going) { this.going = go; nat.ask("film-play", this.id, go); }
      if (this.attached && this.attached.play && go !== this.going) { this.going = go; this.attached.play(go); if (go) this.at = { t: this.time(), since: clock(), moves: true }; }
      if (!go && this.at.moves) this.at = { t: this.time(), since: 0, moves: false };
    }
    sound() { if (this.attached && this.attached.volume) this.attached.volume(this.muted ? 0 : this.volume); if (this.id) nat.ask("film-sound", this.id, this.muted ? 0 : this.volume, Math.max(this.rate, 0.0625), this.pitch); }
    time() {
      if (this.ready === NOTHING) return this.first;
      const a = this.at, t = a.moves ? a.t + ((clock() - a.since) / 1000) * this.rate : a.t;
      return t > this.duration ? this.duration : t;
    }
    seek(t) {
      if (this.isCall()) return;
      if (this.ready === NOTHING) { this.first = t; return; }
      this.showPoster(false);
      this.at.moves = false;
      this.seeking = true; this.atEnd = false; this.stopAt = null;
      t = Math.max(0, Math.min(t, isFinite(this.duration) ? this.duration : t));
      this.at = { t, since: 0, moves: false };
      this.tell("seeking");
      if (!this.id && this.back) this.open(this.back.url, this.back.mode, this.back.credentials);
      this.missing = !this.ranges().some((r) => r[0] <= t + 0.1 && r[1] >= t);
      if (this.missing && this.ready > METADATA) this.readyIs(METADATA);
      captions.marches(this.el, true);
      this.send(t);
      this.sync(); this.show();
    }
    send(t) { this.turn++; if (this.id) nat.ask("film-seek", this.id, t); }
    seeked(turn) {
      if (turn !== this.turn || !this.seeking) return;
      this.seeking = false;
      this.at = { t: this.at.t, since: clock(), moves: false };
      this.tell("timeupdate"); this.tell("seeked");
      if (!this.paused && this.over()) this.ended(this.at.t);
      this.sync();
      captions.marches(this.el, true);
    }
    rests() {
      if (nat.attached(this.el[ID]) || !this.id || !this.back) return;
      idle.push(this);
      if (idle.length > MOST_IDLE) { const f = idle.shift(); if (f.paused && !f.seeking) f.close(); }
    }

    // ---- pictures
    showPoster(on) { this.poster = on; if (this.isVideo) nat.film("begun", this.el[ID], !on); }
    framed(t) {
      if (!this.frames.size) return;
      this.shown++;
      const l = [...this.frames.values()], now = page.performance.now();
      this.frames.clear();
      const about = { presentationTime: now, expectedDisplayTime: now, width: this.width, height: this.height, mediaTime: t, presentedFrames: this.shown, processingDuration: 0 };
      for (const f of l) try { f(now, about); } catch (e) { reportError(e); }
      if (!this.frames.size && this.id) nat.ask("film-frames", this.id, false);
    }
    // For the controls, which are drawn without scripts.
    show() {
      const f = (b, i) => (b ? 1 << i : 0);
      const waits = (this.wants() && this.ready < FUTURE && this.net === LOADING) || (this.seeking && this.missing);
      nat.film("state", this.el[ID], this.time(), this.duration, this.volume, f(this.paused, 0) | f(this.over(), 1) | f(waits, 2) | f(this.error, 3) | f(this.muted, 4) | f(this.hasSound, 5), this.buffered.flat(), this.error ? this.error.message : "");
    }
  }

  const pieces = page.pieces({ typeOf, codecOf, can, objects, ranges });
  const captions = page.captions({ of, filmOf: (el) => all.get(el) });
  // Films that the page's `load` waits for.
  const holding = new Set();
  let waits = null;
  const free = () => { if (waits) { const f = waits; waits = null; addTimer(() => { if (holding.size) waits = f; else f(); }, 0, [], false); } };
  // Do something once there are none.
  const once = (f) => { if (holding.size) waits = f; else f(); };

  // --------------------------------------------------------- the elements
  const number = (v) => { v = +v; if (!isFinite(v)) throw new TypeError("The value is not a number that ends"); return v; };
  const M = C.HTMLMediaElement;
  add(M, {
    play() {
      let f;
      try { f = of(this); } catch (e) { return Promise.reject(e); }
      if (f.error && f.error.code === 4) return Promise.reject(new DOMException("The film can't be played", "NotSupportedError"));
      // Of a film it isn't known yet whether it has sound.
      if ((!f.isVideo || f.ready >= METADATA) && !f.allowed()) return Promise.reject(new DOMException("Nobody has clicked or typed anything in the page yet, so it may not make a sound", "NotAllowedError"));
      return new Promise((ok, no) => { f.pending.push({ ok, no }); f.start(); });
    },
    pause() { of(this).pause(); },
    load() { of(this).load(); },
    canPlayType(type) { if (!arguments.length) throw new TypeError("canPlayType needs a type"); return canPlay(type); },
    fastSeek(t) { const f = of(this); f.seek(number(t)); },
    get paused() { return of(this).paused; },
    get ended() { return of(this).over(); },
    get seeking() { return of(this).seeking; },
    get duration() { return of(this).duration; },
    get currentTime() { return of(this).time(); },
    set currentTime(t) { const f = of(this); f.seek(number(t)); },
    get readyState() { return of(this).ready; },
    get networkState() { return of(this).net; },
    get error() { return of(this).error; },
    get currentSrc() { return of(this).src; },
    get buffered() { return ranges(of(this).ranges()); },
    get played() { const f = of(this), t = f.time(); if (f.at.moves && t > f.at.t) f.wasPlayed(f.at.t, t); return ranges(f.played); },
    get seekable() {
      const f = of(this), d = f.duration;
      if (f.attached) return ranges(f.attached.seekable());
      if (f.ready === NOTHING) return ranges([]);
      return ranges(isFinite(d) ? [[0, d]] : f.buffered.length ? [[f.buffered[0][0], f.buffered[f.buffered.length - 1][1]]] : []);
    },
    get volume() { return of(this).volume; },
    set volume(v) {
      const f = of(this);
      v = number(v);
      if (v < 0 || v > 1) throw new DOMException("The volume is from 0 to 1", "IndexSizeError");
      if (v !== f.volume) { f.volume = v; heard(f); }
    },
    get muted() { return of(this).muted; },
    set muted(v) { const f = of(this), was = f.muted; f.silent = !!v; if (f.silent !== was) heard(f); },
    get playbackRate() { return of(this).rate; },
    set playbackRate(v) {
      const f = of(this);
      v = number(v);
      if (v < 0 || (v > 0 && (v < 0.0625 || v > 16))) throw new DOMException("CoGgg plays films from 0.0625 to 16 times as fast", "NotSupportedError");
      if (v === f.rate) return;
      f.at = { t: f.time(), since: clock(), moves: f.at.moves };
      f.rate = v; f.sound(); f.sync(); f.tell("ratechange");
    },
    get defaultPlaybackRate() { return of(this).usualRate; },
    set defaultPlaybackRate(v) { const f = of(this); v = number(v); if (v !== f.usualRate) { f.usualRate = v; f.tell("ratechange"); } },
    get preservesPitch() { return of(this).pitch; },
    set preservesPitch(v) { const f = of(this); f.pitch = !!v; f.sound(); },
    get srcObject() { return of(this).object; },
    set srcObject(o) {
      const f = of(this);
      if (o === undefined) o = null;
      if (o !== null && !(o instanceof Blob) && !pieces.isSource(o) && !calls().isStream(o)) throw new TypeError("The value is no film");
      f.object = o;
      f.load();
    },
    get textTracks() { of(this); return captions.listOf(this); },
    addTextTrack(kind, label = "", language = "") {
      of(this);
      kind = String(kind);
      if (!captions.KINDS.includes(kind)) throw new TypeError(`"${kind}" is no kind of track`);
      return captions.add(this, kind, String(label), String(language));
    },
    removeTextTrack(t) {
      of(this);
      if (!captions.isTrack(t)) throw new TypeError("removeTextTrack needs a track");
      captions.remove(this, t);
    },
  });
  const heard = (f) => { f.sound(); f.tell("volumechange"); f.show(); if (!f.paused && !f.allowed()) f.pause(); };
  constants(M, { NETWORK_EMPTY: EMPTY, NETWORK_IDLE: IDLE, NETWORK_LOADING: LOADING, NETWORK_NO_SOURCE: NO_SOURCE, HAVE_NOTHING: NOTHING, HAVE_METADATA: METADATA, HAVE_CURRENT_DATA: CURRENT, HAVE_FUTURE_DATA: FUTURE, HAVE_ENOUGH_DATA: ENOUGH });
  let asked = 0;
  add(C.HTMLVideoElement, {
    get videoWidth() { return of(this).width; },
    get videoHeight() { return of(this).height; },
    getVideoPlaybackQuality() { return Object.assign(Object.create(VideoPlaybackQuality.prototype), { creationTime: page.performance.now(), totalVideoFrames: of(this).shown, droppedVideoFrames: 0, corruptedVideoFrames: 0 }); },
    requestVideoFrameCallback(f) {
      if (typeof f !== "function") throw new TypeError("requestVideoFrameCallback needs a function");
      const s = of(this);
      if (!s.frames.size && s.id) nat.ask("film-frames", s.id, true);
      s.frames.set(++asked, f);
      return asked;
    },
    cancelVideoFrameCallback(n) { of(this).frames.delete(n); },
    requestPictureInPicture() { return Promise.reject(new DOMException("CoGgg has no small window for films", "NotSupportedError")); },
    get disablePictureInPicture() { return attr(this, "disablepictureinpicture") !== null; },
    set disablePictureInPicture(v) { put(this, "disablepictureinpicture", v ? "" : null); },
  });
  class VideoPlaybackQuality { constructor() { throw new TypeError("Illegal constructor"); } }

  tag(VideoPlaybackQuality, "VideoPlaybackQuality");

  // `navigator.mediaCapabilities`
  class MediaCapabilities {
    constructor(k) { closed(k); }
    async decodingInfo(o) {
      if (!o || !/^(file|media-source|webrtc)$/.test(o.type) || (!o.video && !o.audio)) throw new TypeError("decodingInfo needs a type, and a film or a sound");
      const good = [o.video, o.audio].filter(Boolean).every((c) => { const t = typeOf(c.contentType); if (!t) throw new TypeError(`"${c.contentType}" is no type`); return canPlay(c.contentType) === "probably" || (!t.codecs && canPlay(c.contentType) !== ""); });
      return { supported: good, smooth: good, powerEfficient: good, configuration: o };
    }
    async encodingInfo() { return { supported: false, smooth: false, powerEfficient: false }; }
  }
  tag(MediaCapabilities, "MediaCapabilities");

  // ---------------------------------------- elements that come and change
  const isTrack = (id) => nat.nodeType(id) === 1 && nat.tag(id) === "track";
  const isFilm = (id) => { const t = nat.nodeType(id) === 1 && nat.tag(id); return t === "video" || t === "audio"; };
  const inPage = (el) => el.ownerDocument === document;
  const begin = (el) => { const f = of(el); if (f.net === EMPTY && (attr(el, "src") !== null || f.nextSource(null))) f.select(); };
  const hooks = {
    attr(id, name) {
      if (name === "src" && isTrack(id)) { captions.changed(wrap(id)); return; }
      if (!isFilm(id)) return;
      const el = wrap(id);
      if (!inPage(el)) return;
      if (name === "src") of(el).load();
      else if (name === "muted") of(el).sound();
      else if (name === "autoplay" || name === "preload") { const f = of(el); if (f.level() !== "none") f.wake(); f.autoplay(); }
    },
    // The tree at `id` is new in the page, or part of it is.
    came(id) {
      const kind = nat.nodeType(id);
      if (kind !== 1 && kind !== 9 && kind !== 11) return;
      const t = nat.tag(id);
      if (t === "source") {
        const p = nat.parent(id);
        if (p < 0 || !isFilm(p)) return;
        const el = wrap(p), f = of(el);
        if (!inPage(el)) return;
        if (f.net === EMPTY) begin(el);
        else if (f.waiting) { f.waiting = false; f.net = LOADING; const last = f.last; f.later(() => f.tryNext(last)); }
        return;
      }
      for (const i of isTrack(id) ? [id] : nat.qsa(id, "track")) captions.came(wrap(i));
      for (const i of isFilm(id) ? [id] : nat.qsa(id, "video, audio")) { const el = wrap(i); if (inPage(el)) begin(el); }
    },
    left(id) {
      if (nat.nodeType(id) !== 1) return;
      if (isTrack(id)) { captions.left(wrap(id)); return; }
      for (const i of isFilm(id) ? [id] : nat.qsa(id, "video, audio")) {
        const f = all.get(wrap(i));
        if (f && !f.paused) microtask(() => { if (!nat.attached(i)) f.pause(); });
      }
    },
  };

  // What somebody does with the controls.
  const control = (id, what, v) => {
    const el = wrap(id), f = of(el);
    if (what === "toggle") { if (f.paused || f.over()) el.play().catch(() => {}); else f.pause(); }
    else if (what === "seek") f.seek(v);
    else if (what === "volume") { el.volume = Math.max(0, Math.min(1, v)); if (v > 0 && f.muted) el.muted = false; }
    else if (what === "mute") el.muted = !f.muted;
    else if (what === "full") { if (document.fullscreenElement === el) document.exitFullscreen().catch(() => {}); else el.requestFullscreen().catch(() => {}); }
  };

  // For canvases: the picture shown now. `null` while there is none, and
  // nothing if this is no film.
  const pictureOf = (o) => {
    if (!(o instanceof C.HTMLVideoElement)) return undefined;
    const f = of(o);
    return f.ready >= CURRENT && f.width ? [0, o[ID], f.width, f.height] : null;
  };

  return {
    of, pictureOf, hooks, control, once, pieces, objects, typeOf, codecOf, can, canPlay,
    api: { TimeRanges, MediaError, VideoPlaybackQuality, MediaCapabilities, ...captions.api, ...pieces.api },
    capabilities: new MediaCapabilities(ID),
  };
};
