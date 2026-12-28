// Workers, ports and channels (3.2), and how a value is put into words to go
// to another thread or into a database, and is read again. prelude.js calls
// this once.
globalThis.__c_workers = function (nat, page) {
  "use strict";
  const G = globalThis;
  const { ID, EventTarget, Event, MessageEvent, ErrorEvent, DOMException, Blob, File, bytesOf, handlersOf, dispatchEvent, addTimer, background, begin, resolve, out, reportError, copyOf } = page;
  const no = (what) => new DOMException(what + " could not be cloned", "DataCloneError");

  // ------------------------------------------------------------ into words
  // A list of things: what is not plain is a list of its own, named by its
  // number in brackets. Bytes go next to the text.
  const VIEWS = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView };
  if (typeof Float16Array === "function") VIEWS.Float16Array = Float16Array;
  const ERRORS = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };
  function pack(value, transfer = [], keeps = false) {
    const things = [], parts = [], seen = new Map();
    for (const t of transfer) {
      if (t === null || typeof t !== "object" || (t instanceof ArrayBuffer && t.detached)) throw no("An object to transfer");
      if (!(t instanceof ArrayBuffer || t instanceof MessagePort || t instanceof page.art().api.ImageBitmap || t instanceof page.art().api.OffscreenCanvas || /^(Readable|Writable|Transform)Stream$/.test(t[Symbol.toStringTag]))) throw no("An object to transfer");
    }
    if (new Set(transfer).size !== transfer.length) throw no("An object that is there twice");
    const bytes = (b) => parts.push(b) - 1;
    const put = (v) => {
      switch (typeof v) {
        case "string": case "boolean": return v;
        case "number": return Number.isFinite(v) && !Object.is(v, -0) ? v : v !== v ? [-2] : v === 0 ? [-5] : [v > 0 ? -3 : -4];
        case "undefined": return [-1];
        case "bigint": return [-6, String(v)];
        case "symbol": throw no(String(v));
        case "function": throw no(v.name ? "The function " + v.name : "A function");
      }
      if (v === null) return null;
      const known = seen.get(v);
      if (known !== undefined) return [known];
      const n = things.length;
      seen.set(v, n);
      things.push(null);
      things[n] = describe(v, n);
      return [n];
    };
    const describe = (v, n) => {
      if (Array.isArray(v)) {
        const keys = Object.keys(v);
        if (keys.length === v.length) { const l = ["A"]; things[n] = l; for (let i = 0; i < v.length; i++) l.push(put(v[i])); return l; }
        const l = ["S", v.length]; for (const k of keys) l.push(k, put(v[k])); return l;
      }
      const proto = Object.getPrototypeOf(v);
      if (proto !== Object.prototype && proto !== null) {
        if (v instanceof Date) return ["D", +v === +v ? +v : null];
        if (v instanceof RegExp) return ["R", v.source, v.flags];
        if (v instanceof Map) { const l = ["M"]; for (const [k, x] of [...v]) l.push(put(k), put(x)); return l; }
        if (v instanceof Set) { const l = ["T"]; for (const x of [...v]) l.push(put(x)); return l; }
        if (v instanceof ArrayBuffer) { if (v.detached) throw no("An ArrayBuffer that was given away"); return ["B", bytes(new Uint8Array(v)), v.resizable ? v.maxByteLength : null]; }
        if (ArrayBuffer.isView(v)) { const name = v instanceof DataView ? "DataView" : v[Symbol.toStringTag]; return ["V", name, put(v.buffer), v.byteOffset, v.length ?? v.byteLength]; }
        if (v instanceof File) return ["F", bytes(bytesOf(v)), v.name, v.type, v.lastModified];
        if (v instanceof Blob) return ["L", bytes(bytesOf(v)), v.type];
        if (v instanceof Boolean || v instanceof Number || v instanceof String || v instanceof BigInt) return ["W", put(v.valueOf())];
        if (v instanceof DOMException) return ["X", v.message, v.name];
        if (Error.isError(v)) {
          const m = Object.getOwnPropertyDescriptor(v, "message");
          return ["E", ERRORS[v.name] ? v.name : "Error", m && "value" in m ? String(m.value) : null, String(v.stack || ""), Object.hasOwn(v, "cause") ? put(v.cause) : [-1]];
        }
        const { api, numberOf, lend } = page.art();
        if (v instanceof api.ImageData) return ["I", put(v.data), v.width, v.height];
        if (v instanceof api.ImageBitmap) return ["K", bytes(nat.ink("read-picture", numberOf(v))), v.width, v.height];
        if (page.isKey && page.isKey(v)) return ["C", ...page.keyParts(v, put)];
        if (!keeps) {
          if (v instanceof MessagePort) { if (!transfer.includes(v)) throw no("A MessagePort that isn't transferred"); return ["P", giveAway(v)]; }
          if (v instanceof api.OffscreenCanvas) { if (!transfer.includes(v)) throw no("An OffscreenCanvas that isn't transferred"); return ["O", lend(v), v.width, v.height]; }
        }
        const tag = Object.prototype.toString.call(v).slice(8, -1);
        if (page.isOfPage(v) || v === G || /^(Generator|AsyncGenerator|Response|Request|Headers|ReadableStream|WritableStream|TransformStream|Module|Instance|Memory|Promise|WeakMap|WeakSet|WeakRef|Window)$/.test(tag) || v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet || v instanceof WeakRef) throw no("A " + tag);
      }
      const l = ["O_"]; things[n] = l;
      for (const k of Object.keys(v)) l.push(k, put(v[k]));
      return l;
    };
    const root = put(value);
    const ports = transfer.filter((t) => t instanceof MessagePort).map(put);
    const text = JSON.stringify([root, things, ports]);
    const copies = [...parts];
    if (transfer.some((t) => t instanceof ArrayBuffer)) {
      for (const t of transfer) if (t instanceof ArrayBuffer) { const moved = new Uint8Array(t.transfer()); copies.forEach((p, i) => { if (p.buffer === t) copies[i] = moved; }); }
    }
    for (const t of transfer) if (t instanceof page.art().api.ImageBitmap) t.close();
    return [text, ...copies];
  }
  function unpack(text, parts, ports) {
    const [root, things, moved] = JSON.parse(text), made = [];
    const get = (x) => {
      if (x === null || typeof x !== "object") return x;
      const n = x[0];
      if (n >= 0) return n in made ? made[n] : make(n);
      switch (n) { case -2: return NaN; case -3: return Infinity; case -4: return -Infinity; case -5: return -0; case -6: return BigInt(x[1]); default: return undefined; }
    };
    const make = (n) => {
      const l = things[n], keep = (o) => (made[n] = o);
      switch (l[0]) {
        case "A": { const o = keep(new Array(l.length - 1)); for (let i = 1; i < l.length; i++) o[i - 1] = get(l[i]); return o; }
        case "S": { const o = keep(new Array(l[1])); for (let i = 2; i < l.length; i += 2) o[l[i]] = get(l[i + 1]); return o; }
        case "O_": { const o = keep({}); for (let i = 1; i < l.length; i += 2) { if (l[i] === "__proto__") Object.defineProperty(o, l[i], { value: get(l[i + 1]), writable: true, enumerable: true, configurable: true }); else o[l[i]] = get(l[i + 1]); } return o; }
        case "D": return keep(new Date(l[1] === null ? NaN : l[1]));
        case "R": return keep(new RegExp(l[1], l[2]));
        case "M": { const o = keep(new Map()); for (let i = 1; i < l.length; i += 2) o.set(get(l[i]), get(l[i + 1])); return o; }
        case "T": { const o = keep(new Set()); for (let i = 1; i < l.length; i++) o.add(get(l[i])); return o; }
        case "B": {
          const b = parts[l[1]];
          if (l[2] !== null) { const o = new ArrayBuffer(b.length, { maxByteLength: l[2] }); new Uint8Array(o).set(b); return keep(o); }
          return keep(b.byteOffset || b.byteLength !== b.buffer.byteLength ? b.slice().buffer : b.buffer);
        }
        case "V": return keep(new VIEWS[l[1]](get(l[2]), l[3], l[4]));
        case "F": return keep(new File([parts[l[1]]], l[2], { type: l[3], lastModified: l[4] }));
        case "L": return keep(new Blob([parts[l[1]]], { type: l[2] }));
        case "W": return keep(Object(get(l[1])));
        case "X": return keep(new DOMException(l[1], l[2]));
        case "E": {
          const C = ERRORS[l[1]], o = keep(l[2] === null ? new C() : new C(l[2]));
          Object.defineProperty(o, "stack", { value: l[3], writable: true, configurable: true });
          const cause = get(l[4]);
          if (cause !== undefined) Object.defineProperty(o, "cause", { value: cause, writable: true, configurable: true });
          return o;
        }
        case "I": { const C = page.art().api.ImageData; return keep(new C(get(l[1]), l[2], l[3])); }
        case "K": return keep(page.art().bitmap(parts[l[1]], l[2], l[3]));
        case "C": return keep(page.keyOf(l.slice(1), get));
        case "P": return keep(take(l[1]));
        case "O": return keep(page.art().borrow(l[1], l[2], l[3]));
      }
      throw new DOMException("The value can't be read", "DataError");
    };
    const all = get(root);
    if (ports) for (const p of moved) ports.push(get(p));
    return all;
  }

  // ----------------------------------------------------------------- ports
  // Two ends that send each other messages. While both are held by the same
  // scripts nothing leaves the thread; once one is given away, the browser
  // carries what they say by the numbers it has for them.
  class MessagePort extends EventTarget {
    #to = null; #number = 0; #open = false; #early = []; #flying = []; #on = null; #gone = false;
    static {
      MessagePort.join = (a, b) => { a.#to = b; b.#to = a; };
      MessagePort.take = (number) => { const p = new MessagePort(ID); p.#listen(number); nat.ask("port-claim", number); return p; };
      MessagePort.give = (p) => {
        if (p.#gone) throw no("A MessagePort that was given away");
        p.#gone = true;
        let number = p.#number;
        if (number) { background.delete(number); nat.ask("port-release", number); } else {
          const other = p.#to;
          number = nat.unique();
          const back = nat.unique();
          nat.ask("port-pair", back, number);
          if (other) { other.#to = null; other.#listen(back); } else nat.ask("port-close", back);
        }
        // What nobody has read yet goes along.
        for (const [data, ports] of [...p.#early.splice(0), ...p.#flying.splice(0)]) nat.ask("port-put", number, ...pack(data, ports));
        p.#to = null; p.#number = 0;
        return number;
      };
    }
    constructor(k) { super(); if (k !== ID) throw new TypeError("Illegal constructor"); }
    #listen(number) {
      this.#number = number;
      background.set(number, (kind, text, ...parts) => {
        const ports = [];
        let data;
        try { data = unpack(text, parts, ports); } catch (e) { dispatchEvent(this, new MessageEvent("messageerror")); return; }
        this.#take(data, ports);
      });
    }
    #take(data, ports) { if (this.#open) dispatchEvent(this, new MessageEvent("message", { data, ports })); else this.#early.push([data, ports]); }
    postMessage(data, o) {
      const moved = Array.isArray(o) ? o : (o && o.transfer) || [];
      if (moved.includes(this)) throw no("The port itself");
      if (this.#number) { nat.ask("port-post", this.#number, ...pack(data, moved)); return; }
      const to = this.#to, copy = copyOf(data, { transfer: moved });
      if (!to) return;
      to.#flying.push([copy, moved.filter((x) => x instanceof MessagePort)]);
      addTimer(() => { const m = to.#flying.shift(); if (m) to.#take(...m); }, 0, [], false);
    }
    get onmessage() { return this.#on; }
    set onmessage(f) { this.#on = typeof f === "function" || (f && typeof f === "object") ? f : null; this.start(); }
    start() { if (this.#open) return; this.#open = true; for (const [d, p] of this.#early.splice(0)) addTimer(() => this.#take(d, p), 0, [], false); }
    close() {
      if (this.#number) { background.delete(this.#number); nat.ask("port-close", this.#number); this.#number = 0; }
      if (this.#to) this.#to.#to = null;
      this.#to = null;
    }
    get [Symbol.toStringTag]() { return "MessagePort"; }
  }
  const { join, take, give: giveAway } = MessagePort;
  for (const k of ["join", "take", "give"]) delete MessagePort[k];
  handlersOf(MessagePort, ["messageerror", "close"]);
  class MessageChannel {
    #a = new MessagePort(ID); #b = new MessagePort(ID);
    constructor() { join(this.#a, this.#b); }
    get port1() { return this.#a; }
    get port2() { return this.#b; }
    get [Symbol.toStringTag]() { return "MessageChannel"; }
  }

  // Reaches all pages and workers of the site.
  class BroadcastChannel extends EventTarget {
    #id; #name; #open = true;
    constructor(name) {
      super();
      this.#name = String(name);
      this.#id = begin("channel", (kind, text, ...parts) => {
        if (!this.#open) return;
        let ev;
        try { ev = new MessageEvent("message", { data: unpack(text, parts), origin: G.origin }); } catch (e) { ev = new MessageEvent("messageerror"); }
        dispatchEvent(this, ev);
      }, this.#name);
    }
    get name() { return this.#name; }
    postMessage(data) {
      if (!this.#open) throw new DOMException("The channel is closed", "InvalidStateError");
      nat.ask("channel-post", this.#id, this.#name, ...pack(data));
    }
    close() { if (this.#open) { this.#open = false; background.delete(this.#id); nat.ask("channel-close", this.#id); } }
    get [Symbol.toStringTag]() { return "BroadcastChannel"; }
  }
  handlersOf(BroadcastChannel, ["message", "messageerror"]);

  // --------------------------------------------------------------- workers
  const told = (on) => (kind, ...a) => {
    if (kind === "message") {
      const ports = [];
      let data;
      try { data = unpack(a[0], a.slice(1), ports); } catch (e) { dispatchEvent(on, new MessageEvent("messageerror")); return; }
      dispatchEvent(on, new MessageEvent("message", { data, ports }));
    } else if (kind === "error") {
      const ev = new ErrorEvent("error", { cancelable: true, message: a[0], filename: a[1], lineno: a[2], colno: a[3] });
      dispatchEvent(on, ev);
    } else if (kind === "failed") {
      out("log", "warning: " + a[0]);
      dispatchEvent(on, new Event("error"));
    } else if (kind === "said") out(a[0], a[1]);
    else if (kind === "closed" && on instanceof Worker) ended(on);
  };
  const scriptAt = (url, o) => {
    const address = resolve(String(url)), type = o && o.type !== undefined ? String(o.type) : "classic";
    if (type !== "classic" && type !== "module") throw new TypeError(`"${type}" is no kind of worker`);
    let u;
    try { u = new URL(address); } catch (e) { throw new DOMException(`"${url}" is not a valid address`, "SyntaxError"); }
    if (!/^(data|blob):$/.test(u.protocol) && (u.origin !== G.origin || u.protocol === "file:")) if (u.protocol !== "file:" || G.location.protocol !== "file:") throw new DOMException(`The worker at ${address} belongs to another site`, "SecurityError");
    return [address, type, o && o.name !== undefined ? String(o.name) : ""];
  };
  const sent = (o) => (Array.isArray(o) ? o : (o && o.transfer) || []);
  class Worker extends EventTarget {
    #id;
    static { Worker.ended = (w) => { background.delete(w.#id); }; }
    constructor(url, o) {
      super();
      if (!arguments.length) throw new TypeError("A worker needs the address of its script");
      this.#id = begin("worker", told(this), ...scriptAt(url, o));
    }
    postMessage(data, o) { const p = pack(data, sent(o)); if (background.has(this.#id)) nat.ask("worker-post", this.#id, ...p); }
    terminate() { if (background.delete(this.#id)) nat.ask("worker-stop", this.#id); }
    get [Symbol.toStringTag]() { return "Worker"; }
  }
  const { ended } = Worker;
  delete Worker.ended;
  handlersOf(Worker, ["message", "messageerror", "error"]);
  class SharedWorker extends EventTarget {
    #port;
    constructor(url, o) {
      super();
      if (typeof o === "string") o = { name: o };
      const c = new MessageChannel(), at = scriptAt(url, o);
      this.#port = c.port1;
      begin("shared-worker", told(this), ...at, giveAway(c.port2));
    }
    get port() { return this.#port; }
    get [Symbol.toStringTag]() { return "SharedWorker"; }
  }
  handlersOf(SharedWorker, ["error"]);

  // Turns this whole place into the inside of a worker.
  function become(kind, name) {
    const shared = kind === "sharedworker", service = kind === "service";
    const keep = new Set(("self globalThis location navigator performance crypto console caches indexedDB fetch Headers Request Response Blob File FileReader FormData ProgressEvent XMLHttpRequest XMLHttpRequestEventTarget XMLHttpRequestUpload EventSource WebSocket " +
      "URL URLSearchParams AbortController AbortSignal TextEncoder TextDecoder TextEncoderStream TextDecoderStream ReadableStream ReadableStreamDefaultReader ReadableStreamDefaultController ReadableStreamBYOBReader ReadableStreamBYOBRequest ReadableByteStreamController WritableStream WritableStreamDefaultWriter WritableStreamDefaultController TransformStream TransformStreamDefaultController ByteLengthQueuingStrategy CountQueuingStrategy CompressionStream DecompressionStream " +
      "Event EventTarget CustomEvent MessageEvent ErrorEvent CloseEvent PromiseRejectionEvent StorageEvent MessageChannel MessagePort BroadcastChannel Worker setTimeout setInterval clearTimeout clearInterval queueMicrotask structuredClone atob btoa reportError isSecureContext origin crossOriginIsolated " +
      "DOMException DOMMatrix DOMMatrixReadOnly DOMPoint DOMPointReadOnly DOMRect DOMRectReadOnly DOMQuad DOMStringList ImageData ImageBitmap ImageBitmapRenderingContext OffscreenCanvas OffscreenCanvasRenderingContext2D CanvasGradient CanvasPattern Path2D TextMetrics createImageBitmap " +
      "Crypto CryptoKey SubtleCrypto Performance PerformanceEntry PerformanceMark PerformanceMeasure PerformanceObserver scheduler Scheduler TaskController TaskSignal Intl WebAssembly " +
      "IDBCursor IDBCursorWithValue IDBDatabase IDBFactory IDBIndex IDBKeyRange IDBObjectStore IDBOpenDBRequest IDBRequest IDBTransaction IDBVersionChangeEvent Cache CacheStorage WebGLContextEvent " + page.webgl().names.join(" ") + " " + (shared || service ? "" : "requestAnimationFrame cancelAnimationFrame")).split(" "));
    const { addEventListener, removeEventListener, dispatchEvent: tell } = G;
    const mine = page.usual;
    for (const k of Object.getOwnPropertyNames(G)) if (!keep.has(k) && !mine.has(k) && !k.startsWith("__coggg_")) delete G[k];
    const none = (name, base) => ({ [name]: class extends base { constructor() { throw new TypeError("Illegal constructor"); } get [Symbol.toStringTag]() { return name; } } })[name];
    const WorkerGlobalScope = none("WorkerGlobalScope", EventTarget), own = { sharedworker: "SharedWorkerGlobalScope", service: "ServiceWorkerGlobalScope" }[kind] || "DedicatedWorkerGlobalScope", Scope = none(own, WorkerGlobalScope);
    const define = (o) => { for (const [k, value] of Object.entries(o)) Object.defineProperty(G, k, { value, writable: true, configurable: true }); };
    delete G[Symbol.toStringTag];
    Object.setPrototypeOf(G, Scope.prototype);
    const WorkerLocation = { WorkerLocation: class { constructor() { throw new TypeError("Illegal constructor"); } get [Symbol.toStringTag]() { return "WorkerLocation"; } } }.WorkerLocation;
    const here = Object.create(WorkerLocation.prototype);
    for (const k of ["href", "origin", "protocol", "host", "hostname", "port", "pathname", "search", "hash"]) Object.defineProperty(here, k, { get: () => (k === "href" ? nat.env("url") : nat.env("url").startsWith("blob:") && k === "origin" ? new URL(nat.env("base")).origin : new URL(nat.env("url"))[k]), enumerable: true, configurable: true });
    here.toString = function () { return this.href; };
    Object.defineProperty(here, "toString", { enumerable: false });
    const WorkerNavigator = { WorkerNavigator: class {} }.WorkerNavigator, nav = Object.create(WorkerNavigator.prototype), old = G.navigator;
    for (const k of ["userAgent", "appName", "appVersion", "appCodeName", "platform", "product", "language", "languages", "onLine", "hardwareConcurrency", "locks", "storage", "permissions"]) if (k in old) nav[k] = old[k];
    define({
      WorkerGlobalScope, [own]: Scope, WorkerLocation, WorkerNavigator, navigator: nav, location: here, self: G,
      name, addEventListener, removeEventListener, dispatchEvent: tell,
      close: () => nat.ask("close", 0),
      importScripts: (...urls) => {
        for (const u of urls.map((u) => resolve(String(u)))) {
          const r = nat.load(u);
          if (typeof r !== "object") throw new DOMException(`${u} could not be loaded: ${r}`, "NetworkError");
          nat.runText(r[0], u);
        }
      },
    });
    if (service) page.service().become(G, define, page.listens); else if (!shared) {
      define({ postMessage: (data, o) => nat.ask("parent", 0, "message", ...pack(data, sent(o))) });
      background.set(0, told(G));
      page.handler(["message", "messageerror"]);
    } else {
      page.handler(["connect"]);
      background.set(0, (kind, number) => { const p = take(number); dispatchEvent(G, new MessageEvent("connect", { data: "", ports: [p], source: p })); });
    }
    page.handler(["error", "languagechange", "offline", "online", "rejectionhandled", "unhandledrejection"]);
    // Uncaught errors are the business of whoever made it.
    page.onError((e, message, file, line, column) => nat.ask("parent", 0, "error", message, file, line, column));
  }

  return { api: { MessagePort, MessageChannel, BroadcastChannel, Worker, SharedWorker }, pack, unpack, become, MessagePort };
};
