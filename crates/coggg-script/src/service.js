// Service workers and caches (3.3): `navigator.serviceWorker` for pages, the
// inside of a service worker, and `caches` for both. Who the service workers
// are and who is asked is the browser's business (service.rs); what they
// keep is in caches.rs. prelude.js calls this once.
globalThis.__c_service = (nat, page) => {
  "use strict";
  const { ID, EventTarget, Event, MessageEvent, DOMException, dispatchEvent, background, begin, resolve, out, net, pack, unpack, handlersOf, handler, addTimer } = page;
  const { Request, Response, Headers, fetch } = net.api, { recordOf, bodyBytes, pour, replyFrom, requestFrom } = net;
  const ask = (kind, ...a) => { const r = nat.db(kind, ...a); if (typeof r === "string") { const i = r.indexOf("\n"); throw new DOMException(r.slice(i + 1), r.slice(0, i)); } return r; };
  const lines = (headers) => { let s = ""; for (const [k, v] of headers) s += k + ":" + v + "\n"; return s; };
  const read = (text) => text.split("\n").filter(Boolean).map((l) => { const i = l.indexOf(":"); return [l.slice(0, i), l.slice(i + 1)]; });
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const closed = (k) => { if (k !== ID) throw new TypeError("Illegal constructor"); };
  // What is shown on an object is read through one accessor each.
  const shows = (C, of, names) => { for (const n of names) Object.defineProperty(C.prototype, n, { get() { return of(this)[n]; }, enumerable: true, configurable: true }); };
  const bare = (u) => u.replace(/#.*$/, "");

  // ---------------------------------------------------------------- caches
  const asked = (q) => (q instanceof Request ? q : new Request(q));
  const web = (r) => { if (!/^https?:/i.test(r.url)) throw new TypeError(`Requests for "${r.url.split(":")[0]}:" addresses can't be kept`); if (r.method !== "GET") throw new TypeError(`A ${r.method} request can't be kept`); return r; };
  const query = (q, o = {}) => (q === undefined ? [0, "", "", "", false, false, false] : [0, q.method, bare(q.url), lines(q.headers), !!o.ignoreSearch, !!o.ignoreMethod, !!o.ignoreVary]);
  const find = (id, q, o, most) => {
    const a = query(q, o);
    a[0] = id;
    const flat = ask("cache-find", ...a, most), found = [];
    for (let i = 0; i + 4 < flat.length; i += 5) found.push(flat.slice(i, i + 5));
    return found;
  };
  const reply = ([id, , , , text]) => {
    const s = JSON.parse(text), body = s.none ? null : ask("cache-body", id)[0];
    return replyFrom({ status: s.status, statusText: s.statusText, headers: new Headers(s.headers), url: s.url, type: s.type, redirected: s.redirected }, body || null);
  };
  class Cache {
    #id;
    constructor(k, id) { closed(k); this.#id = id; }
    async match(q, o) { const f = find(this.#id, asked(q), o, 1); return f.length ? reply(f[0]) : undefined; }
    async matchAll(q, o) { return find(this.#id, q === undefined ? q : asked(q), o, 1e9).map(reply); }
    async keys(q, o) { return find(this.#id, q === undefined ? q : asked(q), o, 1e9).map(([, method, url, h]) => requestFrom({ url, method, headers: new Headers(read(h)) }, null)); }
    async delete(q, o) { const a = query(asked(q), o); a[0] = this.#id; return ask("cache-delete", ...a)[0]; }
    async add(q) { return this.addAll([q]); }
    async addAll(list) {
      const all = Array.from(list, (q) => web(asked(q)));
      const got = await Promise.all(all.map(async (r) => {
        const a = await fetch(r);
        if (!a.ok) throw new TypeError(`${r.url} can't be kept: the reply was ${a.status || a.type}`);
        return a;
      }));
      for (let i = 0; i < all.length; i++) await this.put(all[i], got[i]);
    }
    async put(q, r) {
      const a = web(asked(q));
      if (!(r instanceof Response)) throw new TypeError("What is to be kept is not a Response");
      const s = recordOf(r), vary = s.headers.get("vary") || "";
      if (s.status === 206) throw new TypeError("A part of a reply can't be kept");
      if (vary.split(",").some((v) => v.trim() === "*")) throw new TypeError("The reply is different each time (Vary: *)");
      const bytes = await bodyBytes(r);
      const text = JSON.stringify({ status: s.status, statusText: s.statusText, url: s.url, type: s.type, redirected: !!s.redirected, headers: [...s.headers], none: bytes === null });
      ask("cache-put", this.#id, "GET", bare(a.url), lines(a.headers), text, vary, bytes || new Uint8Array(0));
    }
  }
  tag(Cache, "Cache");
  class CacheStorage {
    constructor(k) { closed(k); }
    async open(name) { return new Cache(ID, ask("cache-open", String(name))[0]); }
    async has(name) { return ask("cache-names").includes(String(name)); }
    async delete(name) { return ask("cache-drop", String(name))[0]; }
    async keys() { return ask("cache-names").filter((x) => typeof x === "string"); }
    async match(q, o = {}) {
      let id = 0;
      if (o.cacheName !== undefined) {
        const all = ask("cache-names"), i = all.indexOf(String(o.cacheName));
        if (i < 0) return undefined;
        id = all[i - 1];
      }
      const f = find(id, asked(q), o, 1);
      return f.length ? reply(f[0]) : undefined;
    }
  }
  tag(CacheStorage, "CacheStorage");

  // --------------------------------------------------------- who there are
  const workers = new Map(), registrations = new Map();
  let made, known;
  class ServiceWorker extends EventTarget {
    #s;
    static { made = (w) => w.#s; }
    constructor(k, s) { super(); closed(k); this.#s = s; }
    postMessage(data, o) { nat.ask("service-post", this.#s.id, ...pack(data, Array.isArray(o) ? o : (o && o.transfer) || [])); }
  }
  shows(ServiceWorker, (w) => made(w), ["scriptURL", "state"]);
  handlersOf(ServiceWorker, ["statechange", "error"]);
  tag(ServiceWorker, "ServiceWorker");
  const workerOf = (id, scriptURL, state) => {
    if (!id) return null;
    let w = workers.get(id);
    if (!w) workers.set(id, w = new ServiceWorker(ID, { id, scriptURL, state }));
    return w;
  };
  const answer = (kind, ...a) => new Promise((ok, no) => {
    const id = begin(kind, (what, ...r) => {
      background.delete(id);
      if (what === "done") ok(r); else no(r[0] === "TypeError" ? new TypeError(r[1]) : new DOMException(r[1], r[0]));
    }, ...a);
  });
  class ServiceWorkerRegistration extends EventTarget {
    #s;
    static { known = (r) => r.#s; }
    constructor(k, s) { super(); closed(k); this.#s = s; }
    async update() { return registrationOf(await answer("service-update", this.#s.id)); }
    async unregister() { return (await answer("service-unregister", this.#s.id))[0]; }
    async getNotifications() { return []; }
    async showNotification() { throw new TypeError("Notifications are not allowed here"); }
  }
  shows(ServiceWorkerRegistration, (r) => known(r), ["scope", "installing", "waiting", "active", "updateViaCache"]);
  handlersOf(ServiceWorkerRegistration, ["updatefound"]);
  tag(ServiceWorkerRegistration, "ServiceWorkerRegistration");
  // From `[id, scope, via, three times (id, url, state)]`.
  const registrationOf = (a) => {
    if (!a.length) return undefined;
    const [id, scope, via, ...w] = a;
    let r = registrations.get(id);
    if (!r) registrations.set(id, r = new ServiceWorkerRegistration(ID, { id, scope }));
    Object.assign(known(r), { updateViaCache: via || "imports", installing: workerOf(...w.slice(0, 3)), waiting: workerOf(...w.slice(3, 6)), active: workerOf(...w.slice(6, 9)) });
    return r;
  };

  // --------------------------------------------------------------- a page
  let container = null, waiting = [], readied = null;
  const lookReady = () => {
    if (!waiting.length) return;
    const r = registrationOf(ask("service-match", nat.env("url")));
    if (r && r.active) for (const f of waiting.splice(0)) f(r);
  };
  const hear = (kind, ...a) => {
    if (kind === "registration") { registrationOf(a); lookReady(); } else if (kind === "updatefound") {
      const r = registrations.get(a[0]);
      if (r) dispatchEvent(r, new Event("updatefound"));
    } else if (kind === "state") {
      const w = workers.get(a[1]);
      if (w && made(w).state !== a[2]) { made(w).state = a[2]; dispatchEvent(w, new Event("statechange")); }
      lookReady();
    } else if (kind === "controller") { workerOf(...a); if (container) dispatchEvent(container, new Event("controllerchange")); } else if (kind === "message") {
      if (!container) return;
      const source = workerOf(...a.slice(0, 3)), ports = [];
      let ev;
      try { ev = new MessageEvent("message", { data: unpack(a[3], a.slice(4), ports), origin: nat.env("origin"), source, ports }); } catch (e) { ev = new MessageEvent("messageerror", { origin: nat.env("origin"), source }); }
      dispatchEvent(container, ev);
    } else if (kind === "said" && !within) out(a[0], a[1]);
  };
  let listening = 0, within = false;
  const listen = () => { listening ||= begin("service-listen", hear); };
  class ServiceWorkerContainer extends EventTarget {
    constructor(k) { super(); closed(k); }
    get controller() { listen(); return workerOf(...ask("service-controller")) || null; }
    get ready() { listen(); return readied ||= new Promise((f) => { waiting.push(f); lookReady(); }); }
    async register(url, o = {}) {
      listen();
      let at, scope;
      try { at = new URL(resolve(String(url))); scope = o.scope === undefined ? new URL("./", at) : new URL(resolve(String(o.scope))); } catch (e) { throw new TypeError("The address of the script or its scope is not valid"); }
      at.hash = ""; scope.hash = "";
      for (const u of [at, scope]) {
        if (!/^https?:$/.test(u.protocol)) throw new TypeError(`Service workers have no "${u.protocol}" addresses`);
        if (u.origin !== nat.env("origin")) throw new DOMException(`${u.href} belongs to another site`, "SecurityError");
        if (/%2f|%5c/i.test(u.pathname)) throw new TypeError("The address has a slash that is written as something else");
      }
      const type = o.type === undefined ? "classic" : String(o.type), via = o.updateViaCache === undefined ? "imports" : String(o.updateViaCache);
      if (!/^(classic|module)$/.test(type) || !/^(imports|all|none)$/.test(via)) throw new TypeError("Not a kind of service worker there is");
      return registrationOf(await answer("service-register", at.href, scope.href, type, via));
    }
    async getRegistration(url = "") {
      listen();
      const u = new URL(resolve(String(url)));
      if (u.origin !== nat.env("origin")) throw new DOMException(`${u.href} belongs to another site`, "SecurityError");
      return registrationOf(ask("service-match", u.href));
    }
    async getRegistrations() {
      listen();
      const flat = ask("service-all"), all = [];
      for (let i = 0; i < flat.length; i += 12) all.push(registrationOf(flat.slice(i, i + 12)));
      return all;
    }
    startMessages() { listen(); }
  }
  handlersOf(ServiceWorkerContainer, ["controllerchange", "message", "messageerror"]);
  tag(ServiceWorkerContainer, "ServiceWorkerContainer");
  const of = () => (container ||= new ServiceWorkerContainer(ID));

  // --------------------------------------------- inside a service worker
  let promisesOf, replyOf;
  class ExtendableEvent extends Event {
    #all = []; #going = true;
    static { promisesOf = (ev) => ev.#all; }
    waitUntil(p) {
      if (!this.#going) throw new DOMException("The event is over", "InvalidStateError");
      this.#all.push(Promise.resolve(p));
    }
    // Until all is done that it was told to wait for. Whether that went well.
    static async over(ev) {
      let fine = true;
      for (let i = 0; i < ev.#all.length; i++) { try { await ev.#all[i]; } catch (e) { fine = false; } }
      ev.#going = false;
      return fine;
    }
  }
  const { over } = ExtendableEvent;
  delete ExtendableEvent.over;
  tag(ExtendableEvent, "ExtendableEvent");
  class FetchEvent extends ExtendableEvent {
    #s; #answer = null;
    static { replyOf = (ev) => ev.#answer; }
    constructor(type, o) {
      super(type, o);
      if (!o || !(o.request instanceof Request)) throw new TypeError("A FetchEvent needs a request");
      this.#s = { request: o.request, clientId: o.clientId || "", resultingClientId: o.resultingClientId || "", replacesClientId: o.replacesClientId || "", preloadResponse: o.preloadResponse || Promise.resolve(undefined), handled: o.handled || new Promise(() => {}), isReload: !!o.isReload };
    }
    get request() { return this.#s.request; }
    get clientId() { return this.#s.clientId; }
    get resultingClientId() { return this.#s.resultingClientId; }
    get replacesClientId() { return this.#s.replacesClientId; }
    get preloadResponse() { return this.#s.preloadResponse; }
    get handled() { return this.#s.handled; }
    get isReload() { return this.#s.isReload; }
    respondWith(r) {
      if (this.#answer || !this.eventPhase) throw new DOMException("It is too late for a reply, or there is one", "InvalidStateError");
      this.#answer = Promise.resolve(r);
      this.stopImmediatePropagation();
      this.waitUntil(this.#answer.catch(() => {}));
    }
  }
  tag(FetchEvent, "FetchEvent");
  class ExtendableMessageEvent extends ExtendableEvent {
    #s;
    constructor(type, o = {}) { super(type, o); this.#s = { data: null, origin: "", lastEventId: "", source: null, ports: [], ...o }; }
    get data() { return this.#s.data; }
    get origin() { return this.#s.origin; }
    get lastEventId() { return this.#s.lastEventId; }
    get source() { return this.#s.source; }
    get ports() { return this.#s.ports; }
  }
  tag(ExtendableMessageEvent, "ExtendableMessageEvent");
  let clientRecord;
  class Client {
    #s;
    static { clientRecord = (c) => c.#s; }
    constructor(k, s) { closed(k); this.#s = s; }
    postMessage(data, o) { nat.ask("service-tell", 0, this.#s.id, ...pack(data, Array.isArray(o) ? o : (o && o.transfer) || [])); }
  }
  shows(Client, (c) => clientRecord(c), ["id", "url", "type", "frameType"]);
  tag(Client, "Client");
  class WindowClient extends Client {
    get visibilityState() { return "visible"; }
    get focused() { return false; }
    get ancestorOrigins() { return []; }
    async focus() { return this; }
    async navigate() { throw new TypeError("Service workers can't move pages here"); }
  }
  tag(WindowClient, "WindowClient");
  const clientOf = (id, url, type, frameType) => (id === undefined || id === "" ? null : new (type === "window" ? WindowClient : Client)(ID, { id, url, type, frameType }));
  class Clients {
    constructor(k) { closed(k); }
    async get(id) { return clientOf(...ask("service-client", String(id))) || undefined; }
    async matchAll(o = {}) {
      const flat = ask("service-clients", o.type === undefined ? "window" : String(o.type), !!o.includeUncontrolled), all = [];
      for (let i = 0; i < flat.length; i += 4) all.push(clientOf(...flat.slice(i, i + 4)));
      return all;
    }
    async claim() {
      const own = ownWorker();
      if (!/^activat/.test(own.state)) throw new DOMException("Only an active service worker can claim pages", "InvalidStateError");
      nat.ask("service-claim", 0);
    }
    async openWindow() { throw new DOMException("A service worker can't open a window here", "InvalidAccessError"); }
  }
  tag(Clients, "Clients");
  const ownWorker = () => { const a = ask("service-own"), id = a[a.length - 1]; registrationOf(a.slice(0, 12)); const w = workers.get(id) || workerOf(id, nat.env("url"), "parsed"); return w; };

  const refuse = (call, why) => { out("log", "warning: the service worker gave no reply: " + why); nat.ask("service-fail", call, String(why)); };
  async function send(call, ev, request) {
    let r;
    try { r = await replyOf(ev); } catch (e) { return refuse(call, e && e.message !== undefined ? e.message : e); }
    if (!(r instanceof Response)) return refuse(call, "what it answered with is not a Response");
    const s = recordOf(r);
    if (s.type === "error") return refuse(call, "it answered with a network error");
    if (s.type === "opaque" && request.mode !== "no-cors") return refuse(call, `the reply is another site's, and the request's mode is "${request.mode}"`);
    if (s.type === "opaqueredirect" && request.redirect !== "manual") return refuse(call, "the reply is a redirect that nobody may follow");
    if (s.redirected && request.redirect !== "follow") return refuse(call, "the reply was redirected, and this request may not be");
    if (r.bodyUsed || (r.body && r.body.locked)) return refuse(call, "the reply was read already");
    nat.ask("service-head", call, s.status, s.statusText, s.url || request.url, s.type, !!s.redirected, lines(s.headers));
    try { await pour(r, (b) => nat.ask("service-body", call, b)); } catch (e) { return refuse(call, e && e.message); }
    nat.ask("service-end", call);
  }
  const done = async (call, ev, ...first) => { for (const p of first) await p; nat.ask("service-done", call, await over(ev)); };
  let hearsFetch = () => false;
  const event = (G) => (kind, call, ...a) => {
    if (kind === "service-begun") {
      if (hearsFetch()) nat.ask("service-listens", 0);
      nat.ask("service-done", call, true);
    } else if (kind === "service-install" || kind === "service-activate") {
      const ev = new ExtendableEvent(kind.slice(8));
      dispatchEvent(G, ev);
      done(call, ev);
    } else if (kind === "service-message") {
      const ports = [], source = clientOf(...a.slice(0, 4));
      let ev;
      try { ev = new ExtendableMessageEvent("message", { data: unpack(a[4], a.slice(5), ports), origin: nat.env("origin"), source, ports }); } catch (e) { ev = new ExtendableMessageEvent("messageerror", { origin: nat.env("origin"), source }); }
      dispatchEvent(G, ev);
      done(call, ev);
    } else if (kind === "service-fetch") {
      const [url, method, h, body, mode, credentials, redirect, cache, destination, clientId, resultingClientId, isReload] = a;
      const request = requestFrom({ url, method, headers: new Headers(read(h)), mode, credentials, redirect, cache, destination }, body || null);
      const ev = new FetchEvent("fetch", { request, cancelable: true, clientId, resultingClientId, isReload });
      dispatchEvent(G, ev);
      if (replyOf(ev)) return void done(call, ev, send(call, ev, request));
      if (ev.defaultPrevented) refuse(call, "it wanted none"); else nat.ask("service-none", call);
      done(call, ev);
    } else hear(kind, call, ...a);
  };
  // Turns the inside of a worker into that of a service worker.
  function become(G, define, listens) {
    within = true;
    listen();
    hearsFetch = () => listens("fetch");
    for (const k of ["Worker", "XMLHttpRequest", "XMLHttpRequestEventTarget", "XMLHttpRequestUpload", "close"]) delete G[k];
    define({ ExtendableEvent, FetchEvent, ExtendableMessageEvent, Client, WindowClient, Clients, ServiceWorker, ServiceWorkerRegistration, clients: new Clients(ID),
      skipWaiting: async () => { nat.ask("service-skip", 0); } });
    Object.defineProperty(G, "registration", { get: () => registrationOf(ask("service-own").slice(0, 12)), configurable: true });
    Object.defineProperty(G, "serviceWorker", { get: ownWorker, configurable: true });
    background.set(0, event(G));
    handler(["install", "activate", "fetch", "message", "messageerror", "push", "sync", "notificationclick", "notificationclose"]);
  }

  return { api: { Cache, CacheStorage, ServiceWorker, ServiceWorkerContainer, ServiceWorkerRegistration }, caches: new CacheStorage(ID), container: of, become };
};
