// What pages use to talk to servers and to hold bytes: fetch, Request,
// Response, XMLHttpRequest, EventSource, Blob, FormData and their kin. Kept
// apart from prelude.js, which calls this once and hands the classes to the
// page. The requests themselves are made, and judged, by the browser.
globalThis.__c_net = function (nat, streams, page) {
  "use strict";
  const { EventTarget, Event, MessageEvent, DOMException, AbortController, AbortSignal, URLSearchParams, dispatchEvent, addTimer, clearTimer, resolve, out } = page;
  const { ReadableStream, TextDecoder } = streams.api;
  const { viewOf } = streams;
  const text = (b) => new TextDecoder().decode(b);
  const isBytes = (b) => ArrayBuffer.isView(b) || b instanceof ArrayBuffer;
  const join = (parts) => {
    if (parts.length === 1) return parts[0];
    let n = 0;
    for (const p of parts) n += p.length;
    const all = new Uint8Array(n);
    n = 0;
    for (const p of parts) { all.set(p, n); n += p.length; }
    return all;
  };
  const pairs = (C, name, get) => {
    // The iterators every name-and-value list has.
    for (const [k, f] of Object.entries({
      entries: function* () { for (const e of get(this)) yield [e[0], e[1]]; },
      keys: function* () { for (const e of get(this)) yield e[0]; },
      values: function* () { for (const e of get(this)) yield e[1]; },
      forEach(f, t) { for (const e of [...get(this)]) f.call(t, e[1], e[0], this); },
    })) Object.defineProperty(C.prototype, k, { value: f, writable: true, configurable: true, enumerable: true });
    Object.defineProperty(C.prototype, Symbol.iterator, { value: C.prototype.entries, writable: true, configurable: true });
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  };

  // -------------------------------------------------------------- headers
  const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
  const headerName = (k) => { k = String(k); if (!TOKEN.test(k)) throw new TypeError("Invalid header name: " + k); return k.toLowerCase(); };
  const headerValue = (v) => { v = String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, ""); if (/[\0\n\r]/.test(v)) throw new TypeError("Invalid header value"); return v; };
  class Headers {
    #m = new Map();
    static { Headers.sorted = (h) => [...h.#m].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); }
    constructor(init) {
      if (init === undefined || init === null) return;
      if (typeof init !== "object" && typeof init !== "function") throw new TypeError("Headers takes an object or a list");
      if (typeof init[Symbol.iterator] === "function") for (const e of init) { const p = [...e]; if (p.length !== 2) throw new TypeError("A header is a name and a value"); this.append(p[0], p[1]); }
      else for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(k, v) { k = headerName(k); v = headerValue(v); const o = this.#m.get(k); this.#m.set(k, o === undefined ? v : o + (k === "cookie" ? "; " : ", ") + v); }
    set(k, v) { this.#m.set(headerName(k), headerValue(v)); }
    get(k) { const v = this.#m.get(headerName(k)); return v === undefined ? null : v; }
    has(k) { return this.#m.has(headerName(k)); }
    delete(k) { this.#m.delete(headerName(k)); }
    getSetCookie() { const v = this.#m.get("set-cookie"); return v === undefined ? [] : [v]; }
  }
  const sorted = Headers.sorted;
  delete Headers.sorted;
  pairs(Headers, "Headers", sorted);

  // ---------------------------------------------------------------- files
  class Blob {
    #b; #type;
    // A file the user chose is read through the window when it is used:
    // its number and size until then.
    #pick = null;
    static { Blob.bytes = (x) => x.#data(); Blob.picked = (x, token, size) => { x.#pick = { token, size }; x.#b = null; }; }
    #data() {
      if (this.#b === null) {
        const p = this.#pick, got = nat.db("pick-read", p.token, 0, p.size);
        this.#b = got && got[0] instanceof Uint8Array ? got[0] : new Uint8Array(0);
      }
      return this.#b;
    }
    constructor(parts, o) {
      const all = [];
      if (parts !== undefined) {
        if (parts === null || typeof parts !== "object" || typeof parts[Symbol.iterator] !== "function") throw new TypeError("A Blob is made from a list of parts");
        for (const p of parts) all.push(p instanceof Blob ? p.#data() : isBytes(p) ? viewOf(p) : nat.encode(o && o.endings === "native" ? String(p).replace(/\r\n?/g, "\n") : String(p)));
      }
      // Copied, so that the page can go on using its own.
      this.#b = all.length === 1 ? all[0].slice() : join(all.length ? all : [new Uint8Array(0)]);
      const t = String((o && o.type) || "");
      this.#type = /^[\x20-\x7e]*$/.test(t) ? t.toLowerCase() : "";
    }
    get size() { return this.#b === null ? this.#pick.size : this.#b.length; }
    get type() { return this.#type; }
    async text() { return text(this.#data()); }
    async arrayBuffer() { return this.#data().slice().buffer; }
    async bytes() { return this.#data().slice(); }
    stream() { return streamOf(this.#data()); }
    slice(from, to, type) { const r = new Blob([], { type }); r.#b = this.#data().subarray(...[from, to].map((n) => (n === undefined ? undefined : Number(n)))); return r; }
    get [Symbol.toStringTag]() { return "Blob"; }
  }
  const bytesOf = Blob.bytes, pickedBlob = Blob.picked;
  delete Blob.bytes;
  delete Blob.picked;
  class File extends Blob {
    #name; #at; #path = "";
    static { File.picked = (f, rel) => { f.#path = rel; }; }
    constructor(parts, name, o) {
      if (arguments.length < 2) throw new TypeError("A File needs its parts and a name");
      super(parts, o);
      this.#name = String(name); this.#at = o && o.lastModified !== undefined ? Number(o.lastModified) : Date.now();
    }
    get name() { return this.#name; }
    get lastModified() { return this.#at; }
    get webkitRelativePath() { return this.#path; }
    get [Symbol.toStringTag]() { return "File"; }
  }
  // A file the user chose for a file input: [token, name, size, type, ms, path].
  const setPath = File.picked;
  delete File.picked;
  const picked = ([token, name, size, type, at, path]) => {
    const f = new File([], name, { type, lastModified: at });
    pickedBlob(f, token, size);
    setPath(f, path);
    return f;
  };
  const dataURL = (b) => "data:" + (b.type || "application/octet-stream") + ";base64," + bytesOf(b).toBase64();
  const handlersOf = (C, names) => {
    const held = new WeakMap();
    for (const n of names) Object.defineProperty(C.prototype, "on" + n, {
      get() { return (held.get(this) || {})[n] || null; },
      set(f) { let h = held.get(this); if (!h) held.set(this, (h = {})); h[n] = typeof f === "function" ? f : null; },
      enumerable: true, configurable: true,
    });
  };
  class ProgressEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.lengthComputable = !!i.lengthComputable; this.loaded = i.loaded || 0; this.total = i.total || 0; } }
  class FileReader extends EventTarget {
    #run = 0;
    constructor() { super(); this.readyState = 0; this.result = null; this.error = null; }
    #read(b, f) {
      if (!(b instanceof Blob)) throw new TypeError("The parameter is not a Blob");
      if (this.readyState === 1) throw new DOMException("It is reading already", "InvalidStateError");
      this.readyState = 1; this.result = null;
      const run = ++this.#run, all = { lengthComputable: true, loaded: b.size, total: b.size };
      const tell = (t) => dispatchEvent(this, new ProgressEvent(t, all));
      addTimer(() => {
        if (run !== this.#run) return;
        tell("loadstart");
        this.result = f(bytesOf(b)); this.readyState = 2;
        tell("progress"); tell("load"); tell("loadend");
      }, 0, [], false);
    }
    readAsText(b, label) { this.#read(b, (x) => new TextDecoder(label).decode(x)); }
    readAsArrayBuffer(b) { this.#read(b, (x) => x.slice().buffer); }
    readAsDataURL(b) { this.#read(b, () => dataURL(b)); }
    readAsBinaryString(b) { this.#read(b, (x) => nat.latin(x)); }
    abort() { if (this.readyState !== 1) return; this.#run++; this.readyState = 2; this.result = null; for (const t of ["abort", "loadend"]) dispatchEvent(this, new ProgressEvent(t)); }
  }
  for (const [k, v] of Object.entries({ EMPTY: 0, LOADING: 1, DONE: 2 })) { FileReader[k] = v; FileReader.prototype[k] = v; }
  handlersOf(FileReader, ["loadstart", "progress", "load", "abort", "error", "loadend"]);

  // ---------------------------------------------------------------- forms
  const entry = (k, v, name) => {
    if (v instanceof Blob) { if (!(v instanceof File) || name !== undefined) v = new File([v], name === undefined ? "blob" : name, { type: v.type }); } else v = String(v);
    return [String(k), v];
  };
  class FormData {
    #l = [];
    static { FormData.list = (f) => f.#l; }
    constructor(form, button) {
      if (form === undefined) return;
      if (!form || typeof form.querySelectorAll !== "function") throw new TypeError("The parameter is not a form");
      const fields = form.elements && form.elements.length !== undefined ? [...form.elements] : form.querySelectorAll("input, select, textarea");
      for (const e of fields) {
        const type = String(e.type || "").toLowerCase();
        if (!e.name || e.disabled || (e.closest && e.closest("datalist"))) continue;
        if (/^(submit|button|reset|image)$/.test(type) || e.localName === "button") { if (e === button) this.append(e.name, e.value); continue; }
        if (/^(checkbox|radio)$/.test(type)) { if (e.checked) this.append(e.name, e.getAttribute("value") === null ? "on" : e.value); continue; }
        if (type === "file") { const files = e.files ? [...e.files] : []; for (const f of files.length ? files : [new File([], "", { type: "application/octet-stream" })]) this.append(e.name, f); continue; }
        if (e.localName === "select") { for (const o of e.querySelectorAll("option")) if (o.selected && !o.disabled) this.append(e.name, o.value); continue; }
        if (e.localName !== "fieldset" && e.localName !== "output" && e.localName !== "object") this.append(e.name, e.value);
      }
      if (form.localName === "form") page.extra(form, this);
    }
    append(k, v, name) { this.#l.push(entry(k, v, name)); }
    set(k, v, name) { const e = entry(k, v, name), i = this.#l.findIndex((x) => x[0] === e[0]); if (i < 0) this.#l.push(e); else { this.#l[i] = e; this.#l = this.#l.filter((x, j) => j <= i || x[0] !== e[0]); } }
    get(k) { const e = this.#l.find((x) => x[0] === String(k)); return e ? e[1] : null; }
    getAll(k) { return this.#l.filter((x) => x[0] === String(k)).map((x) => x[1]); }
    has(k) { return this.#l.some((x) => x[0] === String(k)); }
    delete(k) { this.#l = this.#l.filter((x) => x[0] !== String(k)); }
  }
  const listOf = FormData.list;
  delete FormData.list;
  pairs(FormData, "FormData", listOf);
  const quoted = (s) => s.replace(/\r\n?|\n/g, "%0D%0A").replace(/"/g, "%22");
  const multipart = (form) => {
    const edge = "----CoGggFormBoundary" + Array.from({ length: 16 }, () => "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"[Math.random() * 62 | 0]).join("");
    const parts = [];
    for (const [k, v] of listOf(form)) {
      const head = "--" + edge + "\r\nContent-Disposition: form-data; name=\"" + quoted(k) + "\"";
      if (typeof v === "string") parts.push(nat.encode(head + "\r\n\r\n" + v.replace(/\r\n?|\n/g, "\r\n") + "\r\n"));
      else parts.push(nat.encode(head + "; filename=\"" + quoted(v.name) + "\"\r\nContent-Type: " + (v.type || "application/octet-stream") + "\r\n\r\n"), bytesOf(v), nat.encode("\r\n"));
    }
    parts.push(nat.encode("--" + edge + "--\r\n"));
    return { bytes: join(parts), type: "multipart/form-data; boundary=" + edge };
  };
  const readForm = (bytes, type) => {
    const form = new FormData();
    if (/^application\/x-www-form-urlencoded/i.test(type)) { for (const [k, v] of new URLSearchParams(text(bytes))) form.append(k, v); return form; }
    const m = /^multipart\/form-data.*;\s*boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(type);
    if (!m) throw new TypeError("The body is not a form");
    // One character for a byte, so that places in the two are the same.
    const all = nat.latin(bytes), edge = "--" + (m[1] || m[2]);
    let at = all.indexOf(edge);
    while (at >= 0) {
      at += edge.length;
      if (all.startsWith("--", at)) return form;
      const body = all.indexOf("\r\n\r\n", at), end = all.indexOf("\r\n" + edge, at);
      if (body < 0 || end < 0) break;
      const head = text(bytes.subarray(at, body)), part = bytes.subarray(body + 4, end);
      const name = /;\s*name="([^"]*)"/i.exec(head), file = /;\s*filename="([^"]*)"/i.exec(head), kind = /^content-type:\s*(.*)$/im.exec(head);
      const plain = (s) => s.replace(/%22/g, "\"").replace(/%0D%0A/gi, "\r\n");
      if (!name) break;
      if (file) form.append(plain(name[1]), new File([part], plain(file[1]), { type: kind ? kind[1].trim() : "text/plain" })); else form.append(plain(name[1]), text(part));
      at = end + 2;
    }
    throw new TypeError("The form in the body is broken");
  };

  // --------------------------------------------------------------- bodies
  // What comes from a server is kept as it arrives (`parts`); those who read
  // it each have their own place in it.
  const arriving = () => ({ id: 0, parts: [], ended: false, error: null, waiting: [], users: 1 });
  const wake = (a) => { for (const f of a.waiting.splice(0)) f(); };
  const more = (a) => new Promise((f) => a.waiting.push(f));
  const stopNet = (a) => { if (--a.users <= 0 && !a.ended && a.id) { pending.delete(a.id); nat.abort(a.id); } };
  const streamOf = (b) => new ReadableStream({ type: "bytes", pull(c) { if (b.length) c.enqueue(b.slice()); c.close(); } });
  const streamNet = (a) => {
    let i = 0;
    return new ReadableStream({
      type: "bytes",
      async pull(c) {
        while (i >= a.parts.length) {
          if (a.error) throw a.error.e;
          if (a.ended) { c.close(); return; }
          await more(a);
        }
        c.enqueue(a.parts[i++].slice());
      },
      cancel() { stopNet(a); },
    });
  };
  // A page's own body: its bytes or stream, and its type if it has one.
  const bodyFrom = (b) => {
    if (b === undefined || b === null) return { body: null, type: null };
    if (b instanceof ReadableStream) { if (b.locked || streams.touched(b)) throw new TypeError("The stream was read already"); return { body: { stream: b }, type: null }; }
    if (b instanceof Blob) return { body: { bytes: bytesOf(b) }, type: b.type || null };
    if (isBytes(b)) return { body: { bytes: viewOf(b).slice() }, type: null };
    if (b instanceof FormData) { const m = multipart(b); return { body: { bytes: m.bytes }, type: m.type }; }
    if (b instanceof URLSearchParams) return { body: { bytes: nat.encode(b.toString()) }, type: "application/x-www-form-urlencoded;charset=UTF-8" };
    return { body: { bytes: nat.encode(String(b)) }, type: "text/plain;charset=UTF-8" };
  };
  let holder;
  class Body {
    // `b` is null or has `bytes`, `net` or `stream`.
    #b; #used = false; #stream = null;
    static { holder = { get: (x) => x.#b, set: (x, b) => { x.#b = b; } }; }
    constructor(b) { this.#b = b; }
    get body() {
      const b = this.#b;
      if (!b) return null;
      if (!this.#stream) this.#stream = b.stream || (b.net ? streamNet(b.net) : streamOf(b.bytes));
      return this.#stream;
    }
    get bodyUsed() { return this.#used || (!!this.#stream && streams.touched(this.#stream)); }
    async #all() {
      const b = this.#b;
      if (this.bodyUsed || (this.#stream && this.#stream.locked)) throw new TypeError("The body was read already");
      if (!b) return new Uint8Array(0);
      this.#used = true;
      if (this.#stream || b.stream) {
        const r = this.body.getReader(), parts = [];
        for (;;) {
          const { value, done } = await r.read();
          if (done) return join(parts.length ? parts : [new Uint8Array(0)]);
          if (!(value instanceof Uint8Array)) throw new TypeError("The stream gave something other than bytes");
          parts.push(value);
        }
      }
      if (b.bytes) return b.bytes;
      const a = b.net;
      while (!a.ended && !a.error) await more(a);
      if (a.error) throw a.error.e;
      return join(a.parts.length ? a.parts : [new Uint8Array(0)]);
    }
    async text() { return text(await this.#all()); }
    async json() { return JSON.parse(text(await this.#all())); }
    async arrayBuffer() { return (await this.#all()).slice().buffer; }
    async bytes() { return (await this.#all()).slice(); }
    async blob() { return new Blob([await this.#all()], { type: this.headers.get("content-type") || "" }); }
    async formData() { return readForm(await this.#all(), this.headers.get("content-type") || ""); }
    // The same body for a second reader.
    static twin(x) {
      const b = x.#b;
      if (x.bodyUsed || (x.#stream && x.#stream.locked)) throw new TypeError("The body was read already");
      if (!b || b.bytes) return b;
      if (b.net && !x.#stream) { b.net.users++; return { net: b.net }; }
      const [one, two] = x.body.tee();
      x.#b = { stream: one }; x.#stream = one;
      return { stream: two };
    }
  }
  const twin = Body.twin;
  delete Body.twin;

  let replyOf, shown, seen;
  // Those that scripts may only hand on show nothing of what is in them.
  const HIDDEN = /^opaque(redirect)?$/;
  const madeOf = (s, body) => (HIDDEN.test(s.type) ? replyOf({ status: 0, statusText: "", headers: new Headers(), url: s.type === "opaqueredirect" ? s.url : "", type: s.type, redirected: false, inside: { s, r: replyOf(s, body) } }, null) : replyOf(s, body));
  class Response extends Body {
    #s;
    constructor(body, init) {
      init = init || {};
      const status = init.status === undefined ? 200 : Number(init.status) | 0;
      if (status < 200 || status > 599) throw new RangeError("The status is outside 200 to 599");
      const from = bodyFrom(body);
      if (from.body && [204, 205, 304].includes(status)) throw new TypeError("A reply with this status has no body");
      super(from.body);
      this.#s = { status, statusText: init.statusText === undefined ? "" : String(init.statusText), headers: new Headers(init.headers), url: "", type: "default", redirected: false };
      if (from.type && !this.#s.headers.has("content-type")) this.#s.headers.set("content-type", from.type);
    }
    static { replyOf = (s, body) => { const r = new Response(); r.#s = s; holder.set(r, body); return r; }; seen = (r) => r.#s; }
    get status() { return this.#s.status; }
    get statusText() { return this.#s.statusText; }
    get ok() { return this.#s.status >= 200 && this.#s.status < 300; }
    get headers() { return this.#s.headers; }
    get url() { return this.#s.url; }
    get type() { return this.#s.type; }
    get redirected() { return this.#s.redirected; }
    clone() {
      const s = this.#s;
      if (s.inside) return replyOf({ ...s, headers: new Headers(), inside: { s: s.inside.s, r: s.inside.r.clone() } }, null);
      return replyOf({ ...s, headers: new Headers(s.headers) }, twin(this));
    }
    static json(d, init) {
      const s = JSON.stringify(d);
      if (s === undefined) throw new TypeError("The value can't be written as JSON");
      const r = new Response(s, init);
      if (!(init && init.headers && new Headers(init.headers).has("content-type"))) r.headers.set("content-type", "application/json");
      return r;
    }
    static error() { return replyOf({ status: 0, statusText: "", headers: new Headers(), url: "", type: "error", redirected: false }, null); }
    static redirect(url, status = 302) {
      if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError("Not the status of a redirect");
      const r = new Response(null, { status });
      r.headers.set("location", resolve(url));
      return r;
    }
    get [Symbol.toStringTag]() { return "Response"; }
  }
  let askedFor;
  class Request extends Body {
    #s;
    static { shown = (r) => r.#s; askedFor = (s, body) => { const r = new Request("about:blank"); r.#s = s; holder.set(r, body); return r; }; }
    constructor(input, init) {
      init = init || {};
      const from = input instanceof Request ? input : null;
      let method = String(init.method !== undefined ? init.method : from ? from.method : "GET");
      if (!TOKEN.test(method)) throw new TypeError("Invalid method: " + method);
      if (/^(get|head|post|put|delete|options)$/i.test(method)) method = method.toUpperCase();
      if (/^(connect|trace|track)$/i.test(method)) throw new TypeError("This method is not allowed: " + method);
      const has = init.body !== undefined && init.body !== null;
      if ((has || (from && from.body)) && /^(GET|HEAD)$/.test(method)) throw new TypeError("A GET or HEAD request has no body");
      const made = has ? bodyFrom(init.body) : { body: from ? twin(from) : null, type: null };
      super(made.body);
      const signal = init.signal !== undefined ? init.signal : from ? from.signal : null;
      if (signal !== null && !(signal instanceof AbortSignal)) throw new TypeError("The signal is not an AbortSignal");
      const url = from ? from.url : resolve(input);
      if (!/^[a-z][a-z0-9+.-]*:/i.test(url)) throw new TypeError("Invalid URL: " + input);
      const pick = (k, usual) => (init[k] !== undefined ? String(init[k]) : from ? from[k] : usual);
      let mode = pick("mode", "cors");
      if (init.mode !== undefined && mode === "navigate") throw new TypeError("Only the browser makes requests for pages");
      if (from && mode === "navigate" && Object.keys(init).length) mode = "same-origin";
      let referrer = from ? from.referrer : "about:client";
      if (init.referrer !== undefined) {
        const named = String(init.referrer);
        referrer = named === "" ? "" : resolve(named);
        if (referrer && !/^[a-z][a-z0-9+.-]*:/i.test(referrer)) throw new TypeError("The referrer is not an address: " + named);
        // Only a page of one's own can be named.
        if (referrer && (/^about:client$/i.test(referrer) || new URL(referrer).origin !== location.origin)) referrer = "about:client";
      }
      const referrerPolicy = pick("referrerPolicy", "");
      if (!/^(|no-referrer|no-referrer-when-downgrade|origin|origin-when-cross-origin|same-origin|strict-origin|strict-origin-when-cross-origin|unsafe-url)$/.test(referrerPolicy)) throw new TypeError("There is no such referrer policy: " + referrerPolicy);
      this.#s = {
        method, url, headers: new Headers(init.headers !== undefined ? init.headers : from ? from.headers : undefined),
        signal: signal || new AbortController().signal, credentials: pick("credentials", "same-origin"), mode, destination: from ? from.destination : "", cache: pick("cache", "default"),
        redirect: pick("redirect", "follow"), referrer, referrerPolicy, integrity: pick("integrity", ""), keepalive: !!init.keepalive,
        // What a page made itself counts from now on, also once its address is taken back.
        there: from ? shown(from).there : !/^blob:/i.test(url) || nat.isObject(url),
      };
      if (made.type && !this.#s.headers.has("content-type")) this.#s.headers.set("content-type", made.type);
    }
    clone() { return new Request(this); }
    get duplex() { return "half"; }
    get [Symbol.toStringTag]() { return "Request"; }
  }
  for (const k of ["method", "url", "headers", "signal", "destination", "credentials", "mode", "cache", "redirect", "referrer", "referrerPolicy", "integrity", "keepalive"]) {
    // Read through one accessor each; the record itself stays private.
    Object.defineProperty(Request.prototype, k, { get() { return shown(this)[k]; }, enumerable: true, configurable: true });
  }

  // -------------------------------------------------------------- network
  let seq = 1;
  const pending = new Map(); // id -> what to do with its parts
  // Send a request. `on.head(info, net)` comes first, then `on.part(bytes)`
  // for each piece, and `on.end()` or `on.failed(error)` last.
  function send(url, method, headers, bytes, include, on, how = []) {
    const id = seq++, flat = [];
    for (const [k, v] of sorted(headers)) flat.push(k, v);
    pending.set(id, on);
    nat.fetch(id, url, method, flat, bytes, include, ...how);
    return id;
  }
  const arrived = (id, what, ...a) => {
    const on = pending.get(id);
    if (!on) return;
    if (what === "end" || what === "failed") pending.delete(id);
    if (what === "head") {
      const [status, statusText, url, type, flat, kind, redirected] = a, headers = new Headers();
      for (let i = 0; i + 1 < flat.length; i += 2) { try { headers.append(flat[i], flat[i + 1]); } catch (e) {} }
      if (type && !headers.has("content-type")) headers.set("content-type", type);
      on.head({ status, statusText, url, headers, type: kind || "basic", redirected });
    } else if (what === "body") on.part(a[0]);
    else if (what === "end") on.end();
    else on.failed(new TypeError("Failed to fetch: " + a[0]));
  };
  const bare = (u) => u.replace(/#.*$/, "");
  async function fetch(input, init) {
    const req = new Request(input, init), signal = req.signal;
    if (signal.aborted) throw signal.reason;
    let bytes = null;
    const body = holder.get(req);
    if (body) bytes = body.bytes || (await req.bytes());
    if (signal.aborted) throw signal.reason;
    if (shown(req).there === false) throw new TypeError("Failed to fetch");
    const net = arriving(), asked = req.url;
    const how = [req.mode, req.redirect, req.credentials, req.cache, req.referrer || "no-referrer", req.referrerPolicy];
    return new Promise((ok, no) => {
      const onAbort = () => {
        if (net.ended || net.error) return;
        net.error = { e: signal.reason };
        pending.delete(net.id); nat.abort(net.id);
        wake(net); no(signal.reason);
      };
      const over = () => signal.removeEventListener("abort", onAbort);
      net.id = send(asked, req.method, req.headers, bytes, req.credentials === "include", {
        head(h) {
          if (h.redirected && req.redirect === "error") { nat.abort(net.id); pending.delete(net.id); over(); no(new TypeError("Failed to fetch: the server redirected")); return; }
          ok(madeOf(h, [204, 205, 304].includes(h.status) || req.method === "HEAD" ? null : { net }));
        },
        part(b) { net.parts.push(b); wake(net); },
        end() { net.ended = true; over(); wake(net); },
        failed(e) { net.error = { e }; over(); wake(net); no(e); },
      }, how);
      signal.addEventListener("abort", onAbort);
    });
  }

  // For service workers and caches: a reply as it really is, its body, and
  // replies and requests made from such records.
  const real = (r) => (seen(r).inside ? seen(r).inside.r : r);
  const forService = {
    recordOf: (r) => seen(real(r)),
    // Its bytes, or null if it has no body.
    bodyBytes: async (r) => (holder.get(real(r)) ? await real(r).bytes() : (r.bodyUsed, null)),
    async pour(r, each) {
      const x = real(r), b = holder.get(x);
      if (!b) return;
      const reader = x.body.getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) return;
        if (!(value instanceof Uint8Array)) throw new TypeError("The stream gave something other than bytes");
        each(value);
      }
    },
    replyFrom: (s, bytes) => madeOf(s, bytes ? { bytes } : null),
    requestFrom: (s, bytes) => askedFor({ signal: new AbortController().signal, credentials: "same-origin", mode: "cors", cache: "default", redirect: "follow", referrer: "about:client", referrerPolicy: "", integrity: "", keepalive: false, destination: "", ...s }, bytes ? { bytes } : null),
  };

  const EVENTS = ["loadstart", "progress", "abort", "error", "load", "timeout", "loadend"];
  class XMLHttpRequestEventTarget extends EventTarget {}
  handlersOf(XMLHttpRequestEventTarget, EVENTS);
  class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
  class XMLHttpRequest extends XMLHttpRequestEventTarget {
    #id = 0; #m = "GET"; #u = ""; #h = null; #head = null; #parts = []; #got = 0; #made; #mime = null; #timer = 0; #type = ""; #sent = false;
    readyState = 0; timeout = 0; withCredentials = false; upload = new XMLHttpRequestUpload();
    get status() { return this.#head ? this.#head.status : 0; }
    get statusText() { return this.#head ? this.#head.statusText : ""; }
    get responseURL() { return this.#head ? bare(this.#head.url) : ""; }
    get responseType() { return this.#type; }
    set responseType(v) { if (this.readyState >= 3) throw new DOMException("The reply is arriving already", "InvalidStateError"); if (["", "arraybuffer", "blob", "document", "json", "text"].includes(String(v))) this.#type = String(v); }
    #bytes() { const b = join(this.#parts.length ? this.#parts : [new Uint8Array(0)]); this.#parts = [b]; return b; }
    #kind() { return this.#mime || (this.#head && this.#head.headers.get("content-type")) || ""; }
    #words() {
      const m = /charset\s*=\s*"?([^\s;"]+)/i.exec(this.#kind());
      let d;
      try { d = new TextDecoder(m ? m[1] : undefined); } catch (e) { d = new TextDecoder(); }
      return d.decode(this.#bytes());
    }
    get responseText() {
      if (this.#type !== "" && this.#type !== "text") throw new DOMException("The reply is not text", "InvalidStateError");
      return this.readyState < 3 ? "" : this.#words();
    }
    get response() {
      const t = this.#type;
      if (t === "" || t === "text") return this.responseText;
      if (this.readyState !== 4 || !this.#head) return null;
      if (this.#made === undefined) {
        if (t === "arraybuffer") this.#made = this.#bytes().slice().buffer;
        else if (t === "blob") this.#made = new Blob([this.#bytes()], { type: this.#kind() });
        else if (t === "json") { try { this.#made = JSON.parse(text(this.#bytes())); } catch (e) { this.#made = null; } } else this.#made = this.#document();
      }
      return this.#made;
    }
    get responseXML() { return this.readyState === 4 && this.#head && (this.#type === "" || this.#type === "document") && /xml|html/.test(this.#kind()) && (this.#type || !/html/.test(this.#kind())) ? this.#document() : null; }
    #document() { return new globalThis.DOMParser().parseFromString(this.#words(), /xml/.test(this.#kind()) && !/html/.test(this.#kind()) ? "text/xml" : "text/html"); }
    #state(n) { this.readyState = n; dispatchEvent(this, new Event("readystatechange")); }
    #tell(t, on = this) {
      const total = Number(this.#head && !this.#head.headers.has("content-encoding") && this.#head.headers.get("content-length")) || 0;
      dispatchEvent(on, new ProgressEvent(t, { loaded: this.#got, total, lengthComputable: total > 0 }));
    }
    open(method, url, async = true) {
      if (!TOKEN.test(method)) throw new DOMException("Invalid method", "SyntaxError");
      if (!async) out("log", "warning: XMLHttpRequest without waiting is not supported: the reply comes later");
      this.#drop();
      this.#m = /^(get|head|post|put|delete|options)$/i.test(method) ? String(method).toUpperCase() : String(method); this.#u = resolve(url);
      this.#h = new Headers(); this.#head = null; this.#parts = []; this.#got = 0; this.#made = undefined; this.#sent = false;
      if (this.readyState !== 1) this.#state(1);
    }
    #drop() { if (this.#id) { if (pending.delete(this.#id)) nat.abort(this.#id); this.#id = 0; } if (this.#timer) { clearTimer(this.#timer); this.#timer = 0; } }
    #ready() { if (this.readyState !== 1 || this.#sent) throw new DOMException("The request is not open, or was sent", "InvalidStateError"); }
    setRequestHeader(k, v) { this.#ready(); this.#h.append(k, v); }
    getAllResponseHeaders() { return this.#head ? sorted(this.#head.headers).map(([k, v]) => k + ": " + v + "\r\n").join("") : ""; }
    getResponseHeader(k) { return this.#head ? this.#head.headers.get(k) : null; }
    overrideMimeType(m) { this.#mime = String(m); }
    send(body) {
      this.#ready();
      this.#sent = true;
      let from = { body: null, type: null };
      if (!/^(GET|HEAD)$/.test(this.#m) && body !== undefined && body !== null) from = bodyFrom(body === page.document ? page.document.documentElement.outerHTML : body);
      if (from.type && !this.#h.has("content-type")) this.#h.set("content-type", from.type);
      if (!this.#h.has("accept")) this.#h.set("accept", "*/*");
      const lost = (t) => { this.#drop(); this.#head = null; this.#parts = []; this.#got = 0; this.#state(4); this.#tell(t); this.#tell("loadend"); };
      this.#tell("loadstart");
      if (from.body) for (const t of ["loadstart", "progress", "load", "loadend"]) this.#tell(t, this.upload);
      if (this.timeout > 0) this.#timer = addTimer(() => lost("timeout"), this.timeout, [], false);
      this.#id = send(this.#u, this.#m, this.#h, from.body && from.body.bytes, this.withCredentials, {
        head: (h) => { this.#head = h; this.#state(2); },
        part: (b) => { this.#parts.push(b); this.#got += b.length; this.#state(3); this.#tell("progress"); },
        end: () => { this.#id = 0; this.#drop(); this.#state(4); this.#tell("load"); this.#tell("loadend"); },
        failed: (e) => { out("log", "error: XMLHttpRequest failed: " + e.message); lost("error"); },
      });
    }
    abort() {
      const going = this.#sent && this.readyState > 0 && this.readyState < 4;
      this.#drop();
      this.#head = null; this.#parts = []; this.#got = 0;
      if (going) { this.#sent = false; this.#state(4); this.#tell("abort"); this.#tell("loadend"); }
      this.readyState = 0;
    }
  }
  handlersOf(XMLHttpRequest, ["readystatechange"]);
  for (const [k, v] of Object.entries({ UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 })) { XMLHttpRequest[k] = v; XMLHttpRequest.prototype[k] = v; }

  // A server that goes on talking, a line at a time.
  class EventSource extends EventTarget {
    #id = 0; #url; #last = ""; #again = 3000; #timer = 0;
    constructor(url, o) {
      super();
      this.#url = resolve(url); this.readyState = 0; this.withCredentials = !!(o && o.withCredentials);
      this.#open();
    }
    get url() { return this.#url; }
    #open() {
      const headers = new Headers({ accept: "text/event-stream", "cache-control": "no-cache" }), d = new TextDecoder();
      if (this.#last) headers.set("last-event-id", this.#last);
      let rest = "", data = [], type = "", id = this.#last, origin = "";
      const line = (l) => {
        if (l === "") {
          this.#last = id;
          if (data.length) dispatchEvent(this, Object.assign(new MessageEvent(type || "message", { data: data.join("\n"), origin }), { lastEventId: id }));
          data = []; type = "";
          return;
        }
        const i = l.indexOf(":"), k = i < 0 ? l : l.slice(0, i), v = i < 0 ? "" : l.slice(i + 1).replace(/^ /, "");
        if (k === "data") data.push(v); else if (k === "event") type = v; else if (k === "id") { if (!v.includes("\0")) id = v; } else if (k === "retry" && /^\d+$/.test(v)) this.#again = +v;
      };
      const lost = (forGood) => {
        if (this.readyState === 2) return;
        this.#id = 0; this.readyState = forGood ? 2 : 0;
        if (!forGood) this.#timer = addTimer(() => this.#open(), this.#again, [], false);
        dispatchEvent(this, new Event("error"));
      };
      this.#id = send(this.#url, "GET", headers, null, this.withCredentials, {
        head: (h) => {
          if (h.status !== 200 || !/^text\/event-stream/i.test(h.headers.get("content-type") || "")) { nat.abort(this.#id); pending.delete(this.#id); lost(true); return; }
          origin = new URL(h.url).origin; this.readyState = 1;
          dispatchEvent(this, new Event("open"));
        },
        part: (b) => {
          rest += d.decode(b, { stream: true });
          for (;;) {
            const m = /\r\n|\n|\r(?!$)/.exec(rest);
            if (!m || this.readyState === 2) break;
            const l = rest.slice(0, m.index);
            rest = rest.slice(m.index + m[0].length);
            line(l);
          }
        },
        end: () => lost(false),
        failed: () => lost(false),
      });
    }
    close() { this.readyState = 2; clearTimer(this.#timer); if (this.#id && pending.delete(this.#id)) nat.abort(this.#id); }
  }
  handlersOf(EventSource, ["open", "message", "error"]);
  for (const [k, v] of Object.entries({ CONNECTING: 0, OPEN: 1, CLOSED: 2 })) { EventSource[k] = v; EventSource.prototype[k] = v; }

  return {
    api: { Headers, Blob, File, FileReader, ProgressEvent, FormData, Response, Request, XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload, EventSource, fetch: (input, init) => fetch(input, init) },
    arrived, dataURL, bytesOf, handlersOf, picked, ...forService,
  };
};
