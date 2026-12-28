// Streams for pages: ReadableStream, WritableStream, TransformStream and
// what is built on them. Kept apart from prelude.js, which calls this once
// and hands the classes to the page. What pages and frameworks see of these
// follows the Streams Standard; how it works inside is CoGgg's own.
globalThis.__c_streams = function (nat, page) {
  "use strict";
  const { AbortController, AbortSignal } = page;
  const nothing = () => {};
  const later = () => Promise.withResolvers();
  // A promise whose failure is told elsewhere.
  const quiet = (p) => { p.catch(nothing); return p; };
  const attempt = (f, self, ...a) => new Promise((ok) => ok(f === undefined ? undefined : f.apply(self, a)));
  const KEY = {};
  const mine = (k) => { if (k !== KEY) throw new TypeError("Illegal constructor"); };
  const method = (o, k) => {
    const f = o === undefined || o === null ? undefined : o[k];
    if (f !== undefined && typeof f !== "function") throw new TypeError(k + " is not a function");
    return f;
  };
  const mark = (strategy, usual) => {
    const n = strategy && strategy.highWaterMark;
    if (n === undefined) return usual;
    if (!(Number(n) >= 0)) throw new RangeError("Invalid highWaterMark");
    return Number(n);
  };

  // ------------------------------------------------------------- readable
  // Everything about a stream is in one record; the classes only show it.
  let R, READER;
  const wanted = (r) => r.state === "readable" && !r.closing && r.started && ((r.reader && r.reads.length > 0) || r.mark - r.total > 0);
  function pull(r) {
    if (!wanted(r)) return;
    if (r.pulling) { r.again = true; return; }
    r.pulling = true;
    attempt(r.onPull, r.source, r.control).then(() => {
      r.pulling = false;
      if (r.again) { r.again = false; pull(r); }
    }, (e) => fail(r, e));
  }
  function put(r, chunk) {
    if (r.closing || r.state !== "readable") throw new TypeError("The stream is not in a state that permits enqueue");
    if (r.reads.length) r.reads.shift().resolve({ value: chunk, done: false });
    else {
      let size = 1;
      try {
        if (r.size) size = Number(r.size(chunk));
        if (!(size >= 0) || size === Infinity) throw new RangeError("Invalid chunk size");
      } catch (e) { fail(r, e); throw e; }
      r.queue.push({ chunk, size });
      r.total += size;
    }
    pull(r);
  }
  function finish(r) {
    if (r.state !== "readable") return;
    r.state = "closed";
    for (const d of r.reads.splice(0)) d.resolve({ value: undefined, done: true });
    if (r.reader) r.reader.end.resolve();
  }
  function shut(r) {
    if (r.closing || r.state !== "readable") throw new TypeError("The stream is already closed");
    r.closing = true;
    if (!r.queue.length) finish(r);
  }
  function fail(r, e) {
    if (r.state !== "readable") return;
    r.state = "errored"; r.error = e; r.queue = []; r.total = 0;
    for (const d of r.reads.splice(0)) d.reject(e);
    if (r.reader) r.reader.end.reject(e);
  }
  function take(r) {
    r.touched = true;
    if (r.state === "errored") return Promise.reject(r.error);
    if (r.queue.length) {
      const { chunk, size } = r.queue.shift();
      r.total = r.queue.length ? r.total - size : 0;
      if (r.closing && !r.queue.length) finish(r); else pull(r);
      return Promise.resolve({ value: chunk, done: false });
    }
    if (r.state === "closed") return Promise.resolve({ value: undefined, done: true });
    const d = later();
    r.reads.push(d);
    pull(r);
    return d.promise;
  }
  function drop(r, reason) {
    r.touched = true;
    if (r.state === "closed") return Promise.resolve();
    if (r.state === "errored") return Promise.reject(r.error);
    r.queue = []; r.total = 0;
    finish(r);
    return attempt(r.onCancel, r.source, reason).then(nothing);
  }

  class ReadableStreamDefaultController {
    #r;
    constructor(k, r) { mine(k); this.#r = r; }
    get desiredSize() { const r = this.#r; return r.state === "errored" ? null : r.state === "closed" ? 0 : r.mark - r.total; }
    enqueue(chunk) { put(this.#r, chunk); }
    close() { shut(this.#r); }
    error(e) { fail(this.#r, e); }
  }
  class ReadableByteStreamController {
    #r;
    constructor(k, r) { mine(k); this.#r = r; }
    get byobRequest() { return null; }
    get desiredSize() { const r = this.#r; return r.state === "errored" ? null : r.state === "closed" ? 0 : r.mark - r.total; }
    enqueue(chunk) {
      if (!ArrayBuffer.isView(chunk)) throw new TypeError("The chunk is not a view on bytes");
      if (!chunk.byteLength) throw new TypeError("The chunk is empty");
      put(this.#r, new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength));
    }
    close() { shut(this.#r); }
    error(e) { fail(this.#r, e); }
  }

  class ReadableStream {
    #r;
    static { R = (s) => s.#r; }
    constructor(source, strategy) {
      if (source === null) throw new TypeError("The source is not an object");
      source = source === undefined ? {} : source;
      const bytes = source.type !== undefined;
      if (bytes && String(source.type) !== "bytes") throw new TypeError("Invalid type of source");
      const size = strategy && strategy.size;
      const r = this.#r = {
        state: "readable", error: undefined, queue: [], total: 0, reads: [], reader: null, bytes,
        mark: mark(strategy, bytes ? 0 : 1), size: bytes ? (c) => c.byteLength : size, source,
        closing: false, pulling: false, again: false, started: false, touched: false,
        onPull: method(source, "pull"), onCancel: method(source, "cancel"), control: null,
      };
      r.control = new (bytes ? ReadableByteStreamController : ReadableStreamDefaultController)(KEY, r);
      const start = method(source, "start");
      const begun = start === undefined ? undefined : start.call(source, r.control);
      Promise.resolve(begun).then(() => { r.started = true; pull(r); }, (e) => fail(r, e));
    }
    get locked() { return this.#r.reader !== null; }
    cancel(reason) { return this.locked ? Promise.reject(new TypeError("The stream is locked to a reader")) : drop(this.#r, reason); }
    getReader(o) {
      const mode = o && o.mode;
      if (mode === undefined) return new ReadableStreamDefaultReader(this);
      if (String(mode) !== "byob") throw new TypeError("Invalid mode");
      return new ReadableStreamBYOBReader(this);
    }
    pipeThrough(pair, o) {
      if (this.locked || pair.writable.locked) throw new TypeError("The stream is locked");
      quiet(this.pipeTo(pair.writable, o));
      return pair.readable;
    }
    pipeTo(to, o) {
      if (!(to instanceof WritableStream)) return Promise.reject(new TypeError("The target is not a WritableStream"));
      const { preventClose, preventAbort, preventCancel, signal } = o || {};
      if (signal !== undefined && !(signal instanceof AbortSignal)) return Promise.reject(new TypeError("The signal is not an AbortSignal"));
      if (this.locked || to.locked) return Promise.reject(new TypeError("The stream is locked"));
      return pipe(this, to, preventClose, preventAbort, preventCancel, signal);
    }
    tee() {
      const reader = this.getReader(), sides = [], gone = [false, false], why = [], both = later();
      let reading = false, again = false;
      const next = () => {
        if (reading) { again = true; return; }
        reading = true;
        reader.read().then(({ value, done }) => {
          reading = false;
          sides.forEach((c, i) => { if (!gone[i]) { if (done) c.close(); else c.enqueue(value); } });
          if (done && !(gone[0] && gone[1])) both.resolve();
          if (again && !done) { again = false; next(); }
        }, () => {});
      };
      reader.closed.catch((e) => { for (const c of sides) c.error(e); both.resolve(); });
      const side = (i) => new ReadableStream({
        type: R(this).bytes ? "bytes" : undefined,
        start(c) { sides[i] = c; },
        pull() { next(); },
        cancel(reason) {
          gone[i] = true; why[i] = reason;
          if (gone[0] && gone[1]) reader.cancel(why).then(both.resolve, both.reject);
          return both.promise;
        },
      });
      return [side(0), side(1)];
    }
    values(o) {
      const reader = this.getReader(), keep = !!(o && o.preventCancel);
      let last = Promise.resolve(), over = false;
      const turn = (f) => { const p = last.then(f, f); last = p.catch(nothing); return p; };
      return Object.setPrototypeOf({
        next: () => turn(() => over ? { value: undefined, done: true } : reader.read().then((v) => { if (v.done) { over = true; reader.releaseLock(); } return v; }, (e) => { over = true; reader.releaseLock(); throw e; })),
        return: (value) => turn(async () => {
          if (!over) { over = true; const p = keep ? undefined : reader.cancel(value); reader.releaseLock(); await p; }
          return { value, done: true };
        }),
      }, ASYNC);
    }
    static from(list) {
      const make = list[Symbol.asyncIterator] || list[Symbol.iterator];
      if (typeof make !== "function") throw new TypeError("The value can't be iterated");
      const it = make.call(list);
      return new ReadableStream({
        async pull(c) { const v = await it.next(); if (v.done) c.close(); else c.enqueue(await v.value); },
        async cancel(reason) { if (it.return) await it.return(reason); },
      }, { highWaterMark: 0 });
    }
  }
  const ASYNC = Object.getPrototypeOf(Object.getPrototypeOf((async function* () {})).prototype);
  Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, { value: ReadableStream.prototype.values, writable: true, configurable: true });

  class Reader {
    #at;
    static { READER = (x) => x.#at; }
    constructor(stream) {
      const r = R(stream);
      if (r.reader) throw new TypeError("The stream is already locked to a reader");
      const end = later();
      quiet(end.promise);
      this.#at = r.reader = { r, end, closed: end.promise };
      if (r.state === "closed") end.resolve(); else if (r.state === "errored") end.reject(r.error);
    }
    get closed() { return this.#at.closed; }
    cancel(reason) { const { r } = this.#at; return r ? drop(r, reason) : Promise.reject(new TypeError("The reader was released")); }
    releaseLock() {
      const at = this.#at, r = at.r;
      if (!r) return;
      const e = new TypeError("The reader was released");
      if (r.state === "readable") at.end.reject(e); else at.closed = quiet(Promise.reject(e));
      for (const d of r.reads.splice(0)) d.reject(e);
      r.reader = null; at.r = null;
    }
  }
  class ReadableStreamDefaultReader extends Reader {
    read() { const { r } = READER(this); return r ? take(r) : Promise.reject(new TypeError("The reader was released")); }
  }
  // Reads into bytes the page brings.
  class ReadableStreamBYOBReader extends Reader {
    constructor(stream) { if (!R(stream).bytes) throw new TypeError("The stream is not one of bytes"); super(stream); }
    async read(view, o) {
      const { r } = READER(this);
      if (!r) throw new TypeError("The reader was released");
      if (!ArrayBuffer.isView(view) || !view.byteLength) throw new TypeError("The view is not valid");
      const unit = view.BYTES_PER_ELEMENT || 1, least = Math.max(1, (o && o.min) || 1) * unit;
      const at = view.byteOffset, room = view.byteLength, buffer = view.buffer.transfer(), into = new Uint8Array(buffer, at, room);
      let n = 0, ended = false;
      while (n < least) {
        const { value, done } = await take(r);
        if (done) { ended = true; break; }
        const part = value.subarray(0, into.length - n);
        into.set(part, n);
        n += part.length;
        if (part.length < value.length) { const chunk = value.subarray(part.length); r.queue.unshift({ chunk, size: chunk.length }); r.total += chunk.length; if (r.state === "closed") r.state = "readable"; }
      }
      const C = view.constructor;
      return { value: new C(buffer, at, unit === 1 && C === DataView ? n : Math.floor(n / unit)), done: ended && n === 0 };
    }
  }

  async function pipe(from, to, keepOpen, noAbort, noCancel, signal) {
    const reader = from.getReader(), writer = to.getWriter(), w = W(to), r = R(from);
    r.touched = true;
    let stop = null;
    // The target failed, or the signal said stop, while waiting to read.
    const broken = later();
    quiet(broken.promise);
    writer.closed.then(() => broken.resolve({ target: new TypeError("The target is closed") }), (e) => broken.resolve({ target: e }));
    const onAbort = () => broken.resolve({ aborted: signal.reason });
    if (signal) { if (signal.aborted) onAbort(); else signal.addEventListener("abort", onAbort); }
    let writes = Promise.resolve(), result;
    for (;;) {
      result = await Promise.race([broken.promise, writer.ready.then(() => null, (target) => ({ target }))]);
      if (result) break;
      result = await Promise.race([broken.promise, reader.read().then((v) => v.done ? { done: true } : v, (source) => ({ source }))]);
      if (!("value" in result)) break;
      writes = quiet(writer.write(result.value));
    }
    if (signal) signal.removeEventListener("abort", onAbort);
    try {
      if ("done" in result) { if (w.state === "writable") await writes; if (!keepOpen) await writer.close(); }
      else if ("source" in result) { await writes.catch(nothing); if (!noAbort) await writer.abort(result.source); throw result.source; }
      else if ("target" in result) { if (!noCancel) await reader.cancel(result.target); throw result.target; }
      else {
        const all = [];
        if (!noAbort && w.state === "writable") all.push(writer.abort(result.aborted));
        if (!noCancel && r.state === "readable") all.push(reader.cancel(result.aborted));
        await Promise.all(all);
        throw result.aborted;
      }
    } catch (e) { stop = { e }; }
    writer.releaseLock();
    reader.releaseLock();
    if (stop) throw stop.e;
  }

  // ------------------------------------------------------------- writable
  let W, WRITER;
  const full = (w) => w.mark - w.total <= 0;
  function pressure(w) {
    const t = w.writer;
    if (!t || w.state !== "writable" || w.close) return;
    if (full(w)) { if (t.free) { t.free = false; t.wait = later(); t.ready = quiet(t.wait.promise); } } else if (!t.free) { t.free = true; t.wait.resolve(); }
  }
  function advance(w) {
    if (!w.started || w.busy || w.state !== "writable") return;
    if (w.queue.length) {
      const { chunk, size, d } = w.queue[0];
      w.busy = true;
      attempt(w.onWrite, w.sink, chunk, w.control).then(() => {
        w.busy = false;
        w.queue.shift();
        w.total = w.queue.length ? w.total - size : 0;
        d.resolve();
        settle(w);
        pressure(w);
        advance(w);
      }, (e) => { w.busy = false; w.queue.shift(); d.reject(e); broke(w, e); settle(w); });
    } else if (w.close) {
      w.busy = true;
      attempt(w.onClose, w.sink).then(() => {
        w.busy = false;
        if (w.state === "writable") { w.state = "closed"; if (w.writer) w.writer.end.resolve(); }
        w.close.resolve();
        settle(w);
      }, (e) => { w.busy = false; w.close.reject(e); broke(w, e); settle(w); });
    }
  }
  // An abort waits for the write that is under way.
  function settle(w) { if (w.onceIdle && !w.busy) { const f = w.onceIdle; w.onceIdle = null; f(); } }
  function broke(w, e) {
    if (w.state !== "writable") return;
    w.state = "errored"; w.error = e;
    for (const q of w.queue.splice(w.busy ? 1 : 0)) q.d.reject(e);
    if (w.close && !w.busy) w.close.reject(e);
    const t = w.writer;
    if (t) { t.end.reject(e); if (t.free) t.ready = quiet(Promise.reject(e)); else { t.free = true; t.wait.reject(e); } }
  }
  function give(w, chunk) {
    if (w.state === "errored") return Promise.reject(w.error);
    if (w.state === "closed" || w.close) return Promise.reject(new TypeError("The stream is closed"));
    let size = 1;
    try {
      if (w.size) size = Number(w.size(chunk));
      if (!(size >= 0) || size === Infinity) throw new RangeError("Invalid chunk size");
    } catch (e) { broke(w, e); return Promise.reject(e); }
    const d = later();
    w.queue.push({ chunk, size, d });
    w.total += size;
    pressure(w);
    advance(w);
    return d.promise;
  }
  function closeIt(w) {
    if (w.state === "errored") return Promise.reject(w.error);
    if (w.state === "closed" || w.close) return Promise.reject(new TypeError("The stream is already closed"));
    if (w.writer && !w.writer.free) { w.writer.free = true; w.writer.wait.resolve(); }
    w.close = later();
    advance(w);
    return w.close.promise;
  }
  function abortIt(w, reason) {
    if (w.state !== "writable") return Promise.resolve();
    const d = later();
    w.stop.abort(reason);
    broke(w, reason);
    w.onceIdle = () => attempt(w.onAbort, w.sink, reason).then(() => d.resolve(), d.reject);
    settle(w);
    return d.promise;
  }
  class WritableStreamDefaultController {
    #w;
    constructor(k, w) { mine(k); this.#w = w; }
    get signal() { return this.#w.stop.signal; }
    error(e) { broke(this.#w, e); }
  }
  class WritableStream {
    #w;
    static { W = (s) => s.#w; }
    constructor(sink, strategy) {
      if (sink === null) throw new TypeError("The sink is not an object");
      sink = sink === undefined ? {} : sink;
      if (sink.type !== undefined) throw new RangeError("Invalid type of sink");
      const w = this.#w = {
        state: "writable", error: undefined, queue: [], total: 0, mark: mark(strategy, 1), size: strategy && strategy.size, sink,
        writer: null, started: false, busy: false, close: null, onceIdle: null, stop: new AbortController(),
        onWrite: method(sink, "write"), onClose: method(sink, "close"), onAbort: method(sink, "abort"), control: null,
      };
      w.control = new WritableStreamDefaultController(KEY, w);
      const start = method(sink, "start");
      const begun = start === undefined ? undefined : start.call(sink, w.control);
      Promise.resolve(begun).then(() => { w.started = true; advance(w); }, (e) => broke(w, e));
    }
    get locked() { return this.#w.writer !== null; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    abort(reason) { return this.locked ? Promise.reject(new TypeError("The stream is locked to a writer")) : abortIt(this.#w, reason); }
    close() { return this.locked ? Promise.reject(new TypeError("The stream is locked to a writer")) : closeIt(this.#w); }
  }
  const released = () => new TypeError("The writer was released");
  class WritableStreamDefaultWriter {
    #t;
    constructor(stream) {
      const w = W(stream);
      if (w.writer) throw new TypeError("The stream is already locked to a writer");
      const end = later();
      quiet(end.promise);
      const t = this.#t = w.writer = { w, end, closed: end.promise, free: true, wait: null, ready: Promise.resolve() };
      if (w.state === "errored") { end.reject(w.error); t.ready = quiet(Promise.reject(w.error)); }
      else if (w.state === "closed") end.resolve();
      else pressure(w);
    }
    get closed() { return this.#t.closed; }
    get ready() { return this.#t.ready; }
    get desiredSize() { const { w } = this.#t; if (!w) throw released(); return w.state === "errored" ? null : w.state === "closed" ? 0 : w.mark - w.total; }
    write(chunk) { const { w } = this.#t; return w ? give(w, chunk) : Promise.reject(released()); }
    close() { const { w } = this.#t; return w ? closeIt(w) : Promise.reject(released()); }
    abort(reason) { const { w } = this.#t; return w ? abortIt(w, reason) : Promise.reject(released()); }
    releaseLock() {
      const t = this.#t;
      if (!t.w) return;
      const e = released();
      if (t.w.state === "writable") t.end.reject(e); else t.closed = quiet(Promise.reject(e));
      if (t.free) t.ready = quiet(Promise.reject(e)); else t.wait.reject(e);
      t.w.writer = null; t.w = null;
    }
  }

  // ------------------------------------------------------------ transform
  class TransformStreamDefaultController {
    #t;
    constructor(k, t) { mine(k); this.#t = t; }
    get desiredSize() { return this.#t.out.desiredSize; }
    enqueue(chunk) {
      const t = this.#t;
      try { t.out.enqueue(chunk); } catch (e) { const r = R(t.readable); throw r.state === "errored" ? r.error : e; }
      if (!wanted(R(t.readable))) t.hold(true);
    }
    error(e) { this.#t.fail(e); }
    terminate() { const t = this.#t, r = R(t.readable); if (r.state === "readable" && !r.closing) t.out.close(); broke(W(t.writable), new TypeError("The transform was ended")); t.hold(false); }
  }
  class TransformStream {
    #t;
    constructor(how, wide, narrow) {
      how = how === undefined || how === null ? {} : how;
      const change = method(how, "transform"), flush = method(how, "flush"), cancel = method(how, "cancel"), start = method(how, "start");
      let held = true, turn = later();
      const begin = later();
      const t = this.#t = {
        out: null, readable: null, writable: null,
        hold(v) { if (v !== held) { held = v; turn.resolve(); turn = later(); } },
        fail(e) { t.out.error(e); broke(W(t.writable), e); t.hold(false); },
      };
      const control = new TransformStreamDefaultController(KEY, t);
      t.readable = new ReadableStream({
        start(c) { t.out = c; return begin.promise; },
        pull() { t.hold(false); return turn.promise; },
        async cancel(reason) { try { if (cancel) await cancel.call(how, reason); broke(W(t.writable), reason); } catch (e) { broke(W(t.writable), e); throw e; } finally { t.hold(false); } },
      }, { highWaterMark: mark(narrow, 0), size: narrow && narrow.size });
      t.writable = new WritableStream({
        start() { return begin.promise; },
        async write(chunk) {
          while (held) { await turn.promise; if (W(t.writable).state === "errored") throw W(t.writable).error; }
          try { if (change) await change.call(how, chunk, control); else control.enqueue(chunk); } catch (e) { t.fail(e); throw e; }
        },
        async close() {
          try { if (flush) await flush.call(how, control); } catch (e) { t.fail(e); throw e; }
          const r = R(t.readable);
          if (r.state === "errored") throw r.error;
          if (r.state === "readable" && !r.closing) t.out.close();
        },
        async abort(reason) { try { if (cancel) await cancel.call(how, reason); t.out.error(reason); } catch (e) { t.out.error(e); throw e; } },
      }, { highWaterMark: mark(wide, 1), size: wide && wide.size });
      begin.resolve(start === undefined ? undefined : start.call(how, control));
    }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }

  // ------------------------------------------------------------------ text
  const viewOf = (b) => {
    if (ArrayBuffer.isView(b)) return new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
    if (b instanceof ArrayBuffer || (typeof SharedArrayBuffer === "function" && b instanceof SharedArrayBuffer)) return new Uint8Array(b);
    throw new TypeError("The value is not made of bytes");
  };
  class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(t) { return nat.encode(t === undefined ? "" : String(t)); }
    encodeInto(t, into) {
      const all = nat.encode(String(t));
      let n = Math.min(all.length, into.length);
      // Never half a character.
      while (n > 0 && n < all.length && (all[n] & 0xc0) === 0x80) n--;
      into.set(all.subarray(0, n));
      let read = 0;
      for (let i = 0; i < n; i++) if ((all[i] & 0xc0) !== 0x80) read += all[i] >= 0xf0 ? 2 : 1;
      return { read, written: n };
    }
  }
  class TextDecoder {
    #name; #fatal; #keepBOM; #held = null; #begun = false;
    constructor(label, o) {
      const name = label === undefined ? "utf-8" : nat.encoding(String(label));
      if (name === null) throw new RangeError("The encoding \"" + label + "\" is unknown");
      this.#name = name; this.#fatal = !!(o && o.fatal); this.#keepBOM = !!(o && o.ignoreBOM);
    }
    get encoding() { return this.#name; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#keepBOM; }
    decode(b, o) {
      let bytes = b === undefined ? new Uint8Array(0) : viewOf(b);
      if (this.#held) { const all = new Uint8Array(this.#held.length + bytes.length); all.set(this.#held); all.set(bytes, this.#held.length); bytes = all; this.#held = null; }
      const more = !!(o && o.stream);
      const r = nat.decode(this.#name, bytes, !more, this.#fatal);
      if (r === null) { this.#begun = false; throw new TypeError("The bytes are not valid " + this.#name); }
      let [text, left] = r;
      if (left) this.#held = bytes.slice(bytes.length - left);
      if (!this.#begun && text) { if (!this.#keepBOM && text.charCodeAt(0) === 0xfeff && this.#name.startsWith("utf-")) text = text.slice(1); this.#begun = true; }
      if (!more) this.#begun = false;
      return text;
    }
  }
  // What is packed or unpacked beside the page is dropped with its stream.
  const flows = new FinalizationRegistry((id) => nat.db("pack-drop", id));
  const packing = (name, unpack) => class {
    #t;
    constructor(format) {
      if (!arguments.length) throw new TypeError(name + " needs a format");
      const got = nat.db("pack-new", String(format), unpack);
      if (typeof got === "string") throw new RangeError(got.slice(got.indexOf("\n") + 1));
      const flow = { id: got[0] };
      if (flow.id === undefined) throw new TypeError(name + " doesn't know the format " + format);
      const out = (c, r) => {
        if (typeof r === "string") throw new TypeError(r.slice(r.indexOf("\n") + 1));
        if (r[0] && r[0].length) c.enqueue(r[0]);
      };
      this.#t = new TransformStream({
        transform(b, c) {
          if (!ArrayBuffer.isView(b) && !(b instanceof ArrayBuffer)) throw new TypeError(name + " takes bytes");
          b = viewOf(b);
          for (let i = 0; i < b.length; i += 65536) out(c, nat.db("pack-give", flow.id, b.subarray(i, i + 65536)));
        },
        flush(c) { out(c, nat.db("pack-end", flow.id)); },
      });
      flows.register(flow, flow.id);
    }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
    get [Symbol.toStringTag]() { return name; }
  };
  const CompressionStream = packing("CompressionStream", false), DecompressionStream = packing("DecompressionStream", true);
  for (const [k, C] of Object.entries({ CompressionStream, DecompressionStream })) Object.defineProperty(C, "name", { value: k });
  class TextDecoderStream {
    #d; #t;
    constructor(label, o) {
      const d = this.#d = new TextDecoder(label, o);
      this.#t = new TransformStream({
        transform(b, c) { const s = d.decode(b, { stream: true }); if (s) c.enqueue(s); },
        flush(c) { const s = d.decode(); if (s) c.enqueue(s); },
      });
    }
    get encoding() { return this.#d.encoding; }
    get fatal() { return this.#d.fatal; }
    get ignoreBOM() { return this.#d.ignoreBOM; }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  class TextEncoderStream {
    #t;
    constructor() {
      let half = "";
      this.#t = new TransformStream({
        transform(s, c) {
          s = half + String(s); half = "";
          const last = s.charCodeAt(s.length - 1);
          if (last >= 0xd800 && last < 0xdc00) { half = s.slice(-1); s = s.slice(0, -1); }
          if (s) c.enqueue(nat.encode(s));
        },
        flush(c) { if (half) c.enqueue(nat.encode(half)); },
      });
    }
    get encoding() { return "utf-8"; }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  const strategy = (name, size) => ({ [name]: class {
    constructor(o) { this.highWaterMark = Number(o.highWaterMark); }
    get size() { return size; }
  } })[name];

  return {
    api: {
      ReadableStream, ReadableStreamDefaultReader, ReadableStreamBYOBReader, ReadableStreamDefaultController, ReadableByteStreamController,
      WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController, TransformStream, TransformStreamDefaultController,
      TextEncoder, TextDecoder, TextEncoderStream, TextDecoderStream, CompressionStream, DecompressionStream,
      CountQueuingStrategy: strategy("CountQueuingStrategy", (() => 1)), ByteLengthQueuingStrategy: strategy("ByteLengthQueuingStrategy", (c) => c.byteLength),
    },
    viewOf,
    touched: (s) => R(s).touched,
  };
};
