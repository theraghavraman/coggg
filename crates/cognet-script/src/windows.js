// Windows and frames (3.2): what a page sees of the pages around it, in its
// frames and in tabs it opened. A window of another site is only good for
// sending messages and for another address. prelude.js calls this once.
globalThis.__c_windows = function (nat, page) {
  "use strict";
  const G = globalThis;
  const { ID, MessageEvent, DOMException, dispatchEvent, background, resolve, pack, unpack, copyOf, MessagePort, addTimer, IFrame, goTo, out } = page;
  // The browser knows the windows by number; see `about_windows` there.
  const about = (what, ...a) => { const r = nat.db("window-" + what, ...a); return typeof r === "string" ? [] : r; };
  let known;
  const own = () => {
    if (!known) { const [n = 0, parent, top, opener] = about("own"); known = { n, parent: parent ?? null, top: top ?? n, opener: opener ?? null }; }
    return known;
  };
  const denied = (what) => new DOMException(`Blocked: ${what} of a window of another site can't be used by a page of ${G.origin}`, "SecurityError");

  const meant = (t) => {
    t = String(t);
    if (t === "*" || t === "/") return t;
    try { return new URL(t).origin; } catch (e) { throw new DOMException(`"${t}" is not an address messages can be for`, "SyntaxError"); }
  };
  const options = (a, b) => (a !== null && typeof a === "object" ? { to: a.targetOrigin, moved: a.transfer } : { to: a, moved: b });
  function postMessage(data, a, b) {
    if (!arguments.length) throw new TypeError("postMessage needs a message");
    const { to, moved } = options(a, b), list = [...(moved || [])], target = meant(to ?? "/");
    const copy = copyOf(data, { transfer: list });
    if (target !== "*" && target !== "/" && target !== G.origin) return;
    addTimer(() => dispatchEvent(G, new MessageEvent("message", { data: copy, origin: G.origin, source: G, ports: list.filter((p) => p instanceof MessagePort) })), 0, [], false);
  }
  background.set(0, (kind, origin, from, text, ...parts) => {
    if (kind !== "message") return;
    const ports = [], source = windowOf(from);
    let ev;
    try { ev = new MessageEvent("message", { data: unpack(text, parts, ports), origin, source, ports }); } catch (e) { ev = new MessageEvent("messageerror", { origin, source }); }
    ev.isTrusted = true;
    dispatchEvent(G, ev);
  });

  // ------------------------------------------------------- windows of others
  // The page there itself, if this one may use it: one of the same site in
  // the same tab.
  const inside = (n) => nat.window(n);
  const go = (n, url, replace) => {
    if (n === own().n) { goTo(url, replace); return; }
    nat.ask("window-go", n, resolve(String(url)), !!replace);
  };
  const made = new Map();
  const QUIET = new Set(["then", Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable]);
  const PARTS = ["window", "self", "location", "close", "closed", "focus", "blur", "frames", "length", "top", "opener", "parent", "postMessage"];
  const isIndex = (k) => typeof k === "string" && /^(0|[1-9]\d{0,8})$/.test(k);
  function windowOf(n) {
    if (n === undefined || n === null) return null;
    if (n === own().n) return G;
    if (made.has(n)) return made.get(n);
    // [name, parent, opener, origin, element], or nothing once it is closed
    const look = () => about("look", n);
    const can = {
      postMessage(data, a, b) {
        if (!arguments.length) throw new TypeError("postMessage needs a message");
        const { to, moved } = options(a, b);
        nat.ask("window-post", n, meant(to ?? "/"), ...pack(data, [...(moved || [])]));
      },
      close() { nat.ask("window-close", n); }, focus() {}, blur() {},
    };
    const place = new Proxy(Object.create(null), {
      get(t, k) {
        if (k === "replace") return (url) => go(n, url, true);
        if (QUIET.has(k)) return undefined;
        throw denied("the address");
      },
      set(t, k, v) { if (k !== "href") throw denied("the address"); go(n, v, false); return true; },
      has() { throw denied("the address"); }, ownKeys: () => ["href", "replace"],
      getOwnPropertyDescriptor(t, k) { if (k === "replace") return { value: this.get(t, k), configurable: true, enumerable: false, writable: false }; if (k === "href") return { set: (v) => go(n, v, false), get: undefined, configurable: true, enumerable: false }; throw denied("the address"); },
      getPrototypeOf: () => null, setPrototypeOf: () => false, defineProperty() { throw denied("the address"); }, deleteProperty() { throw denied("the address"); },
    });
    const get = (k) => {
      switch (k) {
        case "window": case "self": case "frames": case "globalThis": return w;
        case "location": return place;
        case "closed": return look().length === 0;
        case "length": return about("frames", n).length;
        case "postMessage": case "close": case "focus": case "blur": return can[k];
        case "opener": return windowOf(look()[2]);
        case "parent": { const l = look(); return l.length ? windowOf(l[1] ?? n) : null; }
        case "top": { let at = n; for (let l = look(); l.length && l[1] !== null && l[1] !== undefined; l = about("look", at)) at = l[1]; return windowOf(at); }
      }
      if (isIndex(k)) return windowOf(about("frames", n)[k]) ?? undefined;
      if (typeof k === "string") { const [c] = about("called", n, k); if (c !== undefined) return windowOf(c); }
      if (QUIET.has(k)) return undefined;
      throw denied(`"${String(k)}"`);
    };
    // What is the same to everybody, and what this page has to do itself.
    const OWN = new Set(["window", "self", "frames", "globalThis", "parent", "top", "opener", "length", "closed", "postMessage", "close"]);
    const w = new Proxy(Object.create(null), {
      get(t, k) {
        const g = OWN.has(k) || isIndex(k) ? undefined : inside(n);
        return g === undefined ? get(k) : g[k];
      },
      set(t, k, v) {
        if (k === "location") { go(n, v, false); return true; }
        const g = inside(n);
        if (g !== undefined) { g[k] = v; return true; }
        throw denied(`"${String(k)}"`);
      },
      has(t, k) { const g = inside(n); if (g !== undefined) return k in g; if (PARTS.includes(k) || (isIndex(k) && k < about("frames", n).length)) return true; if (QUIET.has(k)) return false; throw denied(`"${String(k)}"`); },
      ownKeys: () => inside(n) !== undefined ? Reflect.ownKeys(inside(n)) : [...about("frames", n).map((_, i) => String(i)), ...PARTS],
      getOwnPropertyDescriptor(t, k) {
        const g = inside(n);
        if (g !== undefined) { const d = Reflect.getOwnPropertyDescriptor(g, k); return d && { ...d, configurable: true }; }
        if (QUIET.has(k)) return { value: undefined, configurable: true, enumerable: false, writable: false }; return { value: get(k), configurable: true, enumerable: isIndex(k), writable: k === "location" };
      },
      getPrototypeOf: () => { const g = inside(n); return g === undefined ? null : Object.getPrototypeOf(g); }, setPrototypeOf: () => false, isExtensible: () => true, preventExtensions: () => false,
      defineProperty(t, k, d) { const g = inside(n); if (g === undefined) throw denied("a property"); return Reflect.defineProperty(g, k, d); },
      deleteProperty(t, k) { const g = inside(n); if (g === undefined) throw denied("a property"); return Reflect.deleteProperty(g, k); },
    });
    made.set(n, w);
    return w;
  }

  // -------------------------------------------------------------- this window
  function open(url, target, features) {
    let address = "about:blank";
    if (url !== undefined && String(url) !== "") {
      address = resolve(String(url));
      try { new URL(address); } catch (e) { throw new DOMException(`"${url}" is not a valid address`, "SyntaxError"); }
    }
    const name = target === undefined || target === null ? "" : String(target).trim(), low = name.toLowerCase(), o = own();
    const to = low === "_self" ? o.n : low === "_parent" ? o.parent ?? o.n : low === "_top" ? o.top : name && low !== "_blank" ? about("find", name)[0] : undefined;
    if (to !== undefined) { if (url !== undefined && String(url) !== "") go(to, address, false); return windowOf(to); }
    if (!nat.env("byHand")) { out("log", `warning: a tab for ${address.slice(0, 200)} was not opened: nobody clicked`); return null; }
    const [n] = about("new");
    if (n === undefined) return null;
    nat.ask("window-open", n, address, low === "_blank" ? "" : name);
    return /\bno(opener|referrer)\b/i.test(String(features ?? "")) ? null : windowOf(n);
  }
  const value = (k, v) => Object.defineProperty(G, k, { value: v, writable: true, configurable: true, enumerable: true });
  // `var top` in an old script changes nothing, as anywhere.
  const reads = (k, get, fixed) => Object.defineProperty(G, k, { get, set: fixed ? undefined : (v) => value(k, v), configurable: true, enumerable: true });
  reads("top", () => windowOf(own().top), true);
  reads("parent", () => windowOf(own().parent ?? own().n));
  reads("opener", () => windowOf(own().opener));
  reads("frames", () => G);
  reads("length", () => (nat.env("framed") ? about("frames", own().n).length : 0));
  reads("closed", () => about("look", own().n).length === 0 && own().n !== 0, true);
  reads("frameElement", () => {
    const { n, parent } = own(), g = parent === null ? undefined : inside(parent);
    return g === undefined ? null : g.__cognet_wrap(about("look", n)[4]);
  }, true);
  let name;
  Object.defineProperty(G, "name", {
    get() { return (name ??= about("look", own().n)[0] ?? ""); },
    set(v) { name = String(v); about("name", name); }, configurable: true, enumerable: true,
  });
  Object.defineProperties(IFrame.prototype, {
    contentWindow: { get() { return this.isConnected ? windowOf(about("of", this[ID])[0]) : null; }, configurable: true, enumerable: true },
    contentDocument: { get() { const g = this.isConnected ? inside(about("of", this[ID])[0]) : undefined; return g === undefined ? null : g.document; }, configurable: true, enumerable: true },
  });
  // `frames[0]`, `frames.menu`
  const named = (k) => {
    if (!nat.env("framed")) return undefined;
    const n = isIndex(k) ? about("frames", own().n)[k] : about("called", own().n, k)[0];
    return n === undefined ? undefined : windowOf(n);
  };
  return { windowOf, named, api: { open, postMessage, close() { nat.ask("window-close", own().n); }, focus() {}, blur() {} } };
};
