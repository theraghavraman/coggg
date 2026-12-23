// IndexedDB (3.2) on the natives __c_key, __c_unkey and __c_db: requests,
// transactions and cursors. Keys are texts that sort as keys do; the store
// itself, versions and turns are the browser's (databases.rs). prelude.js
// calls this once.
globalThis.__c_idb = function (nat, page) {
  "use strict";
  const { EventTarget, Event, DOMException, dispatchEvent, handlersOf, background, begin, pack, unpack, addTimer, reportError, Blob } = page;
  const N = Symbol("cognet.db");
  const fail = (name, why) => { throw new DOMException(why, name); };
  // An answer, or the error it is.
  const db = (kind, ...a) => { const r = nat.db(kind, ...a); if (typeof r === "string") { const i = r.indexOf("\n"); throw new DOMException(r.slice(i + 1), r.slice(0, i)); } return r; };

  // ------------------------------------------------------------------ keys
  const keyOf = (v) => { const k = nat.key(v); if (k === null) fail("DataError", "The value can't be a key"); return k; };
  const valueOf = (k) => nat.unkey(k);
  class IDBKeyRange {
    constructor(key, low, high, lowOpen, highOpen) {
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: [low, high, lowOpen, highOpen] });
    }
    get lower() { const k = this[N][0]; return k === null ? undefined : valueOf(k); }
    get upper() { const k = this[N][1]; return k === null ? undefined : valueOf(k); }
    get lowerOpen() { return this[N][2]; }
    get upperOpen() { return this[N][3]; }
    includes(v) { const k = keyOf(v), [a, b, ao, bo] = this[N]; return (a === null || (ao ? k > a : k >= a)) && (b === null || (bo ? k < b : k <= b)); }
    static only(v) { const k = keyOf(v); return new IDBKeyRange(N, k, k, false, false); }
    static lowerBound(v, open) { return new IDBKeyRange(N, keyOf(v), null, !!open, true); }
    static upperBound(v, open) { return new IDBKeyRange(N, null, keyOf(v), true, !!open); }
    static bound(a, b, ao, bo) {
      const l = keyOf(a), u = keyOf(b);
      if (l > u || (l === u && (ao || bo))) fail("DataError", "The range is the wrong way round");
      return new IDBKeyRange(N, l, u, !!ao, !!bo);
    }
    get [Symbol.toStringTag]() { return "IDBKeyRange"; }
  }
  // The range someone means: one, a key, or all.
  const rangeOf = (v, must) => {
    if (v instanceof IDBKeyRange) return v[N];
    if (v === undefined || v === null) { if (must) fail("DataError", "A key or a range is missing"); return [null, null, false, false]; }
    const k = keyOf(v);
    return [k, k, false, false];
  };

  // Key paths
  const NAME = /^[$_\p{ID_Start}][$_\u200c\u200d\p{ID_Continue}]*$/u;
  const validPath = (p) => typeof p === "string" && (p === "" || p.split(".").every((n) => NAME.test(n)));
  const pathOf = (p) => {
    if (Array.isArray(p)) { p = p.map(String); if (!p.length || !p.every(validPath)) fail("SyntaxError", "The key path is not valid"); return p; }
    p = String(p);
    if (!validPath(p)) fail("SyntaxError", `"${p}" is not a valid key path`);
    return p;
  };
  // What a path leads to; undefined if nowhere.
  const follow = (v, path) => {
    if (path === "") return v;
    for (const n of path.split(".")) {
      if (typeof v === "string" && n === "length") { v = v.length; continue; }
      if (v === null || typeof v !== "object") return undefined;
      if (v instanceof Blob) { if (!/^(size|type|name|lastModified)$/.test(n)) return undefined; v = v[n]; continue; }
      if (!Object.hasOwn(v, n)) return undefined;
      v = v[n];
    }
    return v;
  };
  // Its key; null if it isn't one, undefined if there is nothing.
  const keyAt = (v, path) => {
    if (!Array.isArray(path)) { const x = follow(v, path); return x === undefined ? undefined : nat.key(x); }
    const l = [];
    for (const p of path) { const x = follow(v, p); if (x === undefined) return undefined; l.push(x); }
    return nat.key(l);
  };
  const keysFor = (v, index) => {
    if (index.multi && !Array.isArray(index.path)) {
      const x = follow(v, index.path);
      if (Array.isArray(x)) return [...new Set(x.map((y) => nat.key(y)).filter((k) => k !== null))];
    }
    const k = keyAt(v, index.path);
    return k ? [k] : [];
  };

  // -------------------------------------------------------------- requests
  class IDBRequest extends EventTarget {
    constructor(key, source, transaction) {
      super();
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: { done: false, result: undefined, error: null, source, transaction }, writable: true });
    }
    get readyState() { return this[N].done ? "done" : "pending"; }
    get result() { if (!this[N].done) fail("InvalidStateError", "The request isn't done"); return this[N].result; }
    get error() { if (!this[N].done) fail("InvalidStateError", "The request isn't done"); return this[N].error; }
    get source() { return this[N].source; }
    get transaction() { return this[N].transaction; }
    get [Symbol.toStringTag]() { return "IDBRequest"; }
  }
  handlersOf(IDBRequest, ["success", "error"]);
  class IDBOpenDBRequest extends IDBRequest { get [Symbol.toStringTag]() { return "IDBOpenDBRequest"; } }
  handlersOf(IDBOpenDBRequest, ["blocked", "upgradeneeded"]);
  class IDBVersionChangeEvent extends Event {
    constructor(t, i) { super(t, i); this.oldVersion = (i && i.oldVersion) || 0; this.newVersion = i && i.newVersion !== undefined ? i.newVersion : null; }
    get [Symbol.toStringTag]() { return "IDBVersionChangeEvent"; }
  }
  // An event goes up from a request to its transaction and its database.
  // Errors of listeners are told; whether there were any.
  function rise(path, ev) {
    let wrong = false;
    const hear = (e) => { wrong = true; };
    page.watchErrors(hear, () => {
      Object.defineProperty(ev, "target", { value: path[0], writable: true });
      page.dispatchAlong(path, ev);
    });
    return wrong;
  }

  // ---------------------------------------------------------- transactions
  class IDBTransaction extends EventTarget {
    constructor(key, database, names, mode, durability) {
      super();
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: { id: nat.unique(), database, names, mode, durability, stores: new Map(), queue: [], begun: false, active: true, over: false, error: null, waiting: false, before: null, committing: false }, writable: true });
    }
    get objectStoreNames() { return namesList(this[N].mode === "versionchange" ? Object.keys(this[N].database[N].plan) : this[N].names); }
    get mode() { return this[N].mode; }
    get durability() { return this[N].durability; }
    get db() { return this[N].database; }
    get error() { return this[N].error; }
    objectStore(name) {
      name = String(name);
      const t = this[N], plan = t.database[N].plan;
      if (t.over) fail("InvalidStateError", "The transaction is over");
      if (!Object.hasOwn(plan, name) || (t.mode !== "versionchange" && !t.names.includes(name))) fail("NotFoundError", `There is no store "${name}" here`);
      let s = t.stores.get(name);
      if (!s) t.stores.set(name, (s = new IDBObjectStore(N, this, name)));
      return s;
    }
    commit() {
      const t = this[N];
      if (t.over || !t.active || t.committing) fail("InvalidStateError", "The transaction is over");
      t.committing = true; t.active = false;
      work(this);
    }
    abort() {
      const t = this[N];
      if (t.over || t.committing) fail("InvalidStateError", "The transaction is over");
      undo(this, null);
    }
    get [Symbol.toStringTag]() { return "IDBTransaction"; }
  }
  handlersOf(IDBTransaction, ["abort", "complete", "error"]);
  const live = (tx) => { const t = tx[N]; if (t.over || !t.active) fail("TransactionInactiveError", "The transaction is over or busy"); return t; };
  // Something to do for a transaction, when its turn has come.
  function request(source, tx, run, again) {
    const t = live(tx), r = again || new IDBRequest(N, source, tx);
    if (again) { again[N].done = false; again[N].result = undefined; again[N].error = null; }
    t.queue.push([r, run]);
    work(tx);
    return r;
  }
  function work(tx) {
    const t = tx[N];
    if (t.waiting || !t.begun || t.over) return;
    t.waiting = true;
    page.soon(() => { t.waiting = false; step(tx); });
  }
  // The next request; or, if there is none left, the end.
  function step(tx) {
    const t = tx[N];
    if (t.over || !t.begun) return;
    const next = t.queue.shift();
    if (!next) {
      t.over = true; t.active = false;
      nat.db("finish", t.id, true);
      return;
    }
    const [r, run] = next;
    let error = null;
    try { r[N].result = run(); } catch (e) { error = e instanceof DOMException ? e : new DOMException(String(e), "UnknownError"); r[N].result = undefined; }
    r[N].done = true; r[N].error = error;
    const path = [r, tx, t.database], was = t.committing;
    t.active = !was;
    const ev = new Event(error ? "error" : "success", { bubbles: !!error, cancelable: !!error });
    const wrong = rise(path, ev);
    page.settle();
    t.active = false;
    if (t.over) return;
    if (wrong && !was) return undo(tx, new DOMException("A listener failed", "AbortError"));
    if (error && !ev.defaultPrevented) return undo(tx, error);
    work(tx);
  }
  // Ends a transaction and takes back what it did.
  function undo(tx, error) {
    const t = tx[N];
    if (t.over) return;
    t.over = true; t.active = false; t.error = error;
    const left = t.queue.splice(0);
    if (t.before) { t.database[N].plan = t.before; t.database[N].version = t.old; }
    nat.db("finish", t.id, false);
    page.soon(() => {
      for (const [r] of left) {
        r[N].done = true; r[N].result = undefined; r[N].error = new DOMException("The transaction was aborted", "AbortError");
        rise([r, tx, t.database], new Event("error", { bubbles: true, cancelable: true }));
      }
      if (t.opening) t.opening[N].transaction = null;
      rise([tx, t.database], new Event("abort", { bubbles: true }));
      if (t.ended) t.ended(false);
      background.delete(t.id);
    });
  }
  function started(tx) {
    const t = tx[N];
    background.set(t.id, (kind, ...a) => {
      if (kind === "go") { t.begun = true; work(tx); } else if (kind === "done") {
        background.delete(t.id);
        if (t.opening) t.opening[N].transaction = null;
        rise([tx, t.database], new Event("complete"));
        if (t.ended) t.ended(true);
      } else if (kind === "lost") {
        t.error = new DOMException(a[1], a[0]);
        rise([tx, t.database], new Event("abort", { bubbles: true }));
      }
    });
  }

  // ------------------------------------------------------- stores, indexes
  class DOMStringList {
    constructor(l) { l.forEach((n, i) => { this[i] = n; }); Object.defineProperty(this, "length", { value: l.length }); }
    item(i) { return this[i] === undefined ? null : this[i]; }
    contains(n) { return Array.prototype.includes.call(this, String(n)); }
    [Symbol.iterator]() { return Array.prototype[Symbol.iterator].call(this); }
    get [Symbol.toStringTag]() { return "DOMStringList"; }
  }
  const namesList = (l) => new DOMStringList([...l].sort());
  const readValue = (l, at) => { if (l[at] === null || l[at] === undefined) return [undefined, at + 1]; const n = l[at + 1]; return [unpack(l[at], l.slice(at + 2, at + 2 + n)), at + 2 + n]; };
  const limit = (n) => { if (n === undefined) return null; n = Number(n); if (!(n >= 0 && n <= 4294967295)) throw new TypeError("The count is not valid"); return Math.floor(n) || null; };
  // Reading, which stores and indexes do alike: `where` gives the names.
  const reading = {
    get(q) { const [s, i] = where(this), r = rangeOf(q, true); return request(this, txOf(this), () => readValue(db("run", txOf(this)[N].id, "get", s(), i(), ...r), 0)[0]); },
    getKey(q) { const [s, i] = where(this), r = rangeOf(q, true); return request(this, txOf(this), () => { const [k] = db("run", txOf(this)[N].id, "key", s(), i(), ...r); return k === null ? undefined : valueOf(k); }); },
    getAll(q, n) { return many(this, q, n, "values"); },
    getAllKeys(q, n) { return many(this, q, n, "keys"); },
    getAllRecords(o) { return many(this, o && o.query, o && o.count, "records", o && o.direction); },
    count(q) { const [s, i] = where(this), r = rangeOf(q); return request(this, txOf(this), () => db("run", txOf(this)[N].id, "count", s(), i(), ...r)[0]); },
    openCursor(q, d) { return cursor(this, q, d, true); },
    openKeyCursor(q, d) { return cursor(this, q, d, false); },
  };
  function many(on, q, n, part, direction = "next") {
    // The newer way of asking: { query, count, direction }.
    if (q !== null && typeof q === "object" && !(q instanceof IDBKeyRange) && nat.key(q) === null && part !== "records") { direction = q.direction || "next"; n = q.count; q = q.query; }
    const [s, i] = where(on), r = rangeOf(q), most = limit(n);
    return request(on, txOf(on), () => {
      const l = db("run", txOf(on)[N].id, "all", s(), i(), ...r, most, part, direction.startsWith("prev"), direction.endsWith("unique")), out = [];
      if (part === "keys") return l.map(valueOf);
      for (let at = 0; at < l.length;) {
        const head = part === "records" ? [valueOf(l[at++]), valueOf(l[at++])] : null;
        const [v, next] = readValue(l, at);
        at = next;
        out.push(head ? { key: head[0], primaryKey: head[1], value: v } : v);
      }
      return out;
    });
  }
  const txOf = (o) => (o instanceof IDBIndex ? o.objectStore : o).transaction;
  const gone = (o) => {
    const store = o instanceof IDBIndex ? o.objectStore : o;
    if (store[N].gone || (o !== store && o[N].gone)) fail("InvalidStateError", "It has been deleted");
    live(store.transaction);
  };
  const where = (o) => { gone(o); return o instanceof IDBIndex ? [() => o.objectStore[N].name, () => o[N].name] : [() => o[N].name, () => null]; };
  const upgrading = (o) => { const t = o.transaction[N]; if (t.mode !== "versionchange") fail("InvalidStateError", "That goes only while the version changes"); if (o[N] && o[N].gone) fail("InvalidStateError", "It has been deleted"); live(o.transaction); return t; };

  class IDBObjectStore {
    constructor(key, transaction, name) {
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: { transaction, name, gone: false, indexes: new Map() }, writable: true });
    }
    get transaction() { return this[N].transaction; }
    get name() { return this[N].name; }
    set name(v) {
      v = String(v);
      const t = upgrading(this), old = this[N].name, plan = t.database[N].plan;
      if (v === old) return;
      if (Object.hasOwn(plan, v)) fail("ConstraintError", `There is a "${v}" already`);
      now(this.transaction, "name-store", old, v);
      plan[v] = plan[old]; delete plan[old];
      this[N].name = v; t.stores.delete(old); t.stores.set(v, this);
    }
    get keyPath() { return planOf(this).path; }
    get autoIncrement() { return planOf(this).auto; }
    get indexNames() { return namesList(Object.keys(planOf(this).indexes)); }
    put(v, k) { return put(this, v, k, arguments.length > 1, false); }
    add(v, k) { return put(this, v, k, arguments.length > 1, true); }
    delete(q) { writable(this); const r = rangeOf(q, true); return request(this, this.transaction, () => { db("run", this.transaction[N].id, "delete", this[N].name, ...r); return undefined; }); }
    clear() { writable(this); return request(this, this.transaction, () => { db("run", this.transaction[N].id, "clear", this[N].name); return undefined; }); }
    index(name) {
      name = String(name);
      if (this.transaction[N].over || this[N].gone) fail("InvalidStateError", "The transaction is over");
      if (!Object.hasOwn(planOf(this).indexes, name)) fail("NotFoundError", `There is no index "${name}"`);
      let i = this[N].indexes.get(name);
      if (!i) this[N].indexes.set(name, (i = new IDBIndex(N, this, name)));
      return i;
    }
    createIndex(name, path, o) {
      name = String(name);
      upgrading(this);
      const p = planOf(this), id = this.transaction[N].id;
      if (Object.hasOwn(p.indexes, name)) fail("ConstraintError", `There is an index "${name}" already`);
      const x = { path: pathOf(path), unique: !!(o && o.unique), multi: !!(o && o.multiEntry) };
      if (x.multi && Array.isArray(x.path)) fail("InvalidAccessError", "Several paths can't have several entries");
      p.indexes[name] = x;
      // Its keys for the records there are, once those before it are there.
      this.transaction[N].queue.push([quiet(), () => {
        const l = db("run", id, "all", this[N].name, null, null, null, false, false, null, "records", false, false), keys = [];
        for (let at = 0; at < l.length;) { const own = l[at + 1], [v, next] = readValue(l, at + 2); at = next; for (const k of keysFor(v, x)) keys.push(k, own); }
        db("run", id, "make-index", this[N].name, name, JSON.stringify(x.path), x.unique, x.multi, ...keys);
      }]);
      work(this.transaction);
      return this.index(name);
    }
    deleteIndex(name) {
      name = String(name);
      upgrading(this);
      const p = planOf(this);
      if (!Object.hasOwn(p.indexes, name)) fail("NotFoundError", `There is no index "${name}"`);
      delete p.indexes[name];
      const i = this[N].indexes.get(name);
      if (i) i[N].gone = true;
      this[N].indexes.delete(name);
      now(this.transaction, "drop-index", this[N].name, name);
    }
    get [Symbol.toStringTag]() { return "IDBObjectStore"; }
  }
  const planOf = (s) => s[N].plan && s[N].gone ? s[N].plan : s.transaction[N].database[N].plan[s[N].name];
  // Changes of the stores wait for the requests before them.
  const quiet = () => new IDBRequest(N, null, null);
  const now = (tx, what, ...a) => { tx[N].queue.push([quiet(), () => { db("run", tx[N].id, what, ...a); }]); work(tx); };
  const writable = (s) => { gone(s); if (s.transaction[N].mode === "readonly") fail("ReadOnlyError", "The transaction only reads"); };
  // Bytes as they are now, whatever becomes of the buffers they are in.
  const own = (words) => words.map((w) => (typeof w === "string" ? w : w.slice()));
  function put(s, v, k, given, add) {
    writable(s);
    const p = planOf(s), inside = p.path !== null, tx = s.transaction;
    if (inside && given && k !== undefined) fail("DataError", "The store takes its keys from the values");
    if (!inside && !p.auto && (!given || k === undefined)) fail("DataError", "The store needs a key");
    let key = given && k !== undefined ? keyOf(k) : null;
    // The value as it is now.
    tx[N].active = false;
    let words;
    try { words = own(pack(v, [], true)); } finally { tx[N].active = true; }
    const copy = inside || Object.keys(p.indexes).length ? unpack(words[0], words.slice(1)) : null;
    let make = false;
    if (inside) {
      key = keyAt(copy, p.path);
      if (key === null) fail("DataError", "What the key path leads to can't be a key");
      if (key === undefined) {
        if (!p.auto) fail("DataError", "The key path leads to nothing");
        // There must be room for the key.
        let o = copy;
        const names = p.path.split(".");
        for (const n of names.slice(0, -1)) { if (o === null || typeof o !== "object") fail("DataError", "There is no place for the key"); if (!Object.hasOwn(o, n)) break; o = o[n]; }
        if (o === null || typeof o !== "object") fail("DataError", "There is no place for the key");
        make = true;
      }
    } else if (key === null) make = true;
    return request(s, tx, () => {
      const id = tx[N].id, name = s[N].name;
      if (make) {
        const [n] = db("run", id, "next", name);
        key = nat.key(n);
        if (inside) {
          let o = copy;
          const names = p.path.split(".");
          for (const x of names.slice(0, -1)) { if (!Object.hasOwn(o, x)) o[x] = {}; o = o[x]; }
          o[names[names.length - 1]] = n;
          words = pack(copy, [], true);
        }
      }
      const value = valueOf(key), indexes = [];
      for (const [n, x] of Object.entries(p.indexes)) { const keys = keysFor(copy, x); indexes.push(n, keys.length, ...keys); }
      db("run", id, "put", name, key, typeof value === "number" ? value : null, add, Object.keys(p.indexes).length, ...indexes, ...words);
      return value;
    });
  }
  class IDBIndex {
    constructor(key, objectStore, name) {
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: { objectStore, name, gone: false, plan: planOf(objectStore).indexes[name] }, writable: true });
    }
    get objectStore() { return this[N].objectStore; }
    get name() { return this[N].name; }
    set name(v) {
      v = String(v);
      const s = this[N].objectStore, old = this[N].name;
      upgrading(s);
      if (this[N].gone) fail("InvalidStateError", "It has been deleted");
      const l = planOf(s).indexes;
      if (v === old) return;
      if (Object.hasOwn(l, v)) fail("ConstraintError", `There is an index "${v}" already`);
      l[v] = l[old]; delete l[old];
      this[N].name = v; s[N].indexes.delete(old); s[N].indexes.set(v, this);
      now(s.transaction, "name-index", s[N].name, old, v);
    }
    get keyPath() { return this[N].plan.path; }
    get unique() { return this[N].plan.unique; }
    get multiEntry() { return this[N].plan.multi; }
    get [Symbol.toStringTag]() { return "IDBIndex"; }
  }
  for (const C of [IDBObjectStore, IDBIndex]) for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(reading))) Object.defineProperty(C.prototype, k, d);

  // --------------------------------------------------------------- cursors
  class IDBCursor {
    constructor(key, state) { if (key !== N) throw new TypeError("Illegal constructor"); Object.defineProperty(this, N, { value: state }); }
    get source() { return this[N].source; }
    get direction() { return this[N].direction; }
    get key() { const c = this[N]; return c.at === null ? undefined : (c.key ??= [valueOf(c.at)])[0]; }
    get primaryKey() { const c = this[N]; return c.own === null ? undefined : (c.primary ??= [valueOf(c.own)])[0]; }
    get request() { return this[N].request; }
    continue(k) {
      const c = moving(this);
      let to = null;
      if (k !== undefined) {
        to = keyOf(k);
        if (c.back ? to >= c.at : to <= c.at) fail("DataError", "The key lies behind the cursor");
      }
      go(this, 0, to, null);
    }
    continuePrimaryKey(k, p) {
      const c = moving(this);
      if (!(c.source instanceof IDBIndex) || c.once) fail("InvalidAccessError", "The cursor doesn't go by both keys");
      const to = keyOf(k), own = keyOf(p);
      if (c.back ? to > c.at || (to === c.at && own >= c.own) : to < c.at || (to === c.at && own <= c.own)) fail("DataError", "The keys lie behind the cursor");
      go(this, 0, to, own);
    }
    advance(n) {
      n = Number(n);
      if (!(n >= 1 && n <= 4294967295)) throw new TypeError("The count has to be 1 or more");
      moving(this);
      go(this, Math.floor(n) - 1, null, null);
    }
    update(v) {
      const c = this[N], s = c.source instanceof IDBIndex ? c.source.objectStore : c.source;
      writable(s);
      if (!c.ready || !c.values) fail("InvalidStateError", "The cursor has no value");
      const p = planOf(s);
      if (p.path !== null) {
        if (keyAt(v, p.path) !== c.own) fail("DataError", "The key would change");
        return request(this, s.transaction, putNow(s, v, null));
      }
      return request(this, s.transaction, putNow(s, v, c.own));
    }
    delete() {
      const c = this[N], s = c.source instanceof IDBIndex ? c.source.objectStore : c.source, own = c.own;
      writable(s);
      if (!c.ready || !c.values) fail("InvalidStateError", "The cursor has no value");
      return request(this, s.transaction, () => { db("run", s.transaction[N].id, "delete", s[N].name, own, own, false, false); return undefined; });
    }
    get [Symbol.toStringTag]() { return "IDBCursor"; }
  }
  // Puts a value under a key that is known.
  function putNow(s, v, key) {
    const words = own(pack(v, [], true)), copy = unpack(words[0], words.slice(1)), p = planOf(s);
    key ??= keyAt(copy, p.path);
    return () => {
      const value = valueOf(key), indexes = [];
      for (const [n, x] of Object.entries(p.indexes)) { const keys = keysFor(copy, x); indexes.push(n, keys.length, ...keys); }
      db("run", s.transaction[N].id, "put", s[N].name, key, typeof value === "number" ? value : null, false, Object.keys(p.indexes).length, ...indexes, ...words);
      return value;
    };
  }
  class IDBCursorWithValue extends IDBCursor {
    get value() { return this[N].value; }
    get [Symbol.toStringTag]() { return "IDBCursorWithValue"; }
  }
  const moving = (o) => { const c = o[N]; gone(c.source); if (!c.ready) fail("InvalidStateError", "The cursor is on its way, or at the end"); return c; };
  function cursor(source, q, direction = "next", values) {
    const names = where(source), range = rangeOf(q), tx = txOf(source);
    direction = String(direction);
    if (!["next", "nextunique", "prev", "prevunique"].includes(direction)) throw new TypeError(`"${direction}" is no direction`);
    const c = { source, direction, names, range, values, back: direction.startsWith("prev"), once: direction.endsWith("unique"), at: null, own: null, key: null, primary: null, value: undefined, ready: false, request: null };
    const o = values ? new IDBCursorWithValue(N, c) : new IDBCursor(N, c);
    c.request = request(source, tx, () => move(o, 0, null, null));
    return c.request;
  }
  const go = (o, skip, to, own) => { const c = o[N]; c.ready = false; request(c.source, txOf(c.source), () => move(o, skip, to, own), c.request); };
  function move(o, skip, to, own) {
    const c = o[N], [s, i] = c.names;
    const l = db("run", txOf(c.source)[N].id, "step", s(), i(), ...c.range, c.back, c.once, c.at, c.own, skip, to, own, c.values);
    c.key = c.primary = null;
    if (l[0] === null) { c.at = c.own = null; c.value = undefined; return null; }
    c.at = l[0]; c.own = l[1]; c.ready = true;
    if (c.values) c.value = readValue(l, 2)[0];
    return o;
  }

  // ------------------------------------------------------------- databases
  class IDBDatabase extends EventTarget {
    constructor(key, name, id) {
      super();
      if (key !== N) throw new TypeError("Illegal constructor");
      Object.defineProperty(this, N, { value: { name, id, version: 0, plan: {}, closing: false, changing: null, txs: new Set() }, writable: true });
    }
    get name() { return this[N].name; }
    get version() { return this[N].version; }
    get objectStoreNames() { return namesList(Object.keys(this[N].plan)); }
    createObjectStore(name, o) {
      name = String(name);
      const d = this[N], tx = d.changing;
      if (!tx) fail("InvalidStateError", "Stores are made only while the version changes");
      live(tx);
      const path = o && o.keyPath !== undefined && o.keyPath !== null ? pathOf(o.keyPath) : null, auto = !!(o && o.autoIncrement);
      if (Object.hasOwn(d.plan, name)) fail("ConstraintError", `There is a store "${name}" already`);
      if (auto && (path === "" || Array.isArray(path))) fail("InvalidAccessError", "Such a key path can't have numbers put in");
      d.plan[name] = { path, auto, indexes: {} };
      now(tx, "make-store", name, JSON.stringify(path), auto);
      return tx.objectStore(name);
    }
    deleteObjectStore(name) {
      name = String(name);
      const d = this[N], tx = d.changing;
      if (!tx) fail("InvalidStateError", "Stores are deleted only while the version changes");
      live(tx);
      if (!Object.hasOwn(d.plan, name)) fail("NotFoundError", `There is no store "${name}"`);
      const s = tx[N].stores.get(name);
      if (s) { s[N].plan = { ...d.plan[name], indexes: {} }; s[N].gone = true; }
      tx[N].stores.delete(name);
      delete d.plan[name];
      now(tx, "drop-store", name);
    }
    transaction(names, mode = "readonly", o) {
      const d = this[N];
      if (d.closing) fail("InvalidStateError", "The database is closed");
      if (d.changing) fail("InvalidStateError", "The version is changing");
      names = [...new Set((typeof names === "string" || !(names && names[Symbol.iterator]) ? [names] : [...names]).map(String))];
      if (!["readonly", "readwrite", "readwriteflush"].includes(mode)) throw new TypeError(`"${mode}" is no kind of transaction`);
      for (const n of names) if (!Object.hasOwn(d.plan, n)) fail("NotFoundError", `There is no store "${n}"`);
      if (!names.length) fail("InvalidAccessError", "A transaction needs a store");
      const tx = new IDBTransaction(N, this, names.sort(), mode, (o && o.durability) || "default"), t = tx[N];
      started(tx);
      d.txs.add(tx);
      t.ended = () => { d.txs.delete(tx); if (d.closing && !d.txs.size) shut(this); };
      // It lasts until the scripts that are running are done.
      page.after(() => { t.active = false; work(tx); });
      nat.db("begin", d.id, t.id, mode !== "readonly", ...names);
      return tx;
    }
    close() { const d = this[N]; if (d.closing) return; d.closing = true; if (!d.txs.size && !d.changing) shut(this); }
    get [Symbol.toStringTag]() { return "IDBDatabase"; }
  }
  handlersOf(IDBDatabase, ["abort", "close", "error", "versionchange"]);
  const shut = (o) => { background.delete(o[N].id); nat.db("close", o[N].id); };

  function ask(name, version, remove) {
    const r = new IDBOpenDBRequest(N, null, null), id = nat.unique(), conn = nat.unique(), database = new IDBDatabase(N, name, conn), d = database[N];
    const done = (result, error) => { r[N].done = true; r[N].result = result; r[N].error = error; background.delete(id); };
    background.set(conn, (kind, a, b) => {
      if (kind === "versionchange") {
        if (!d.closing) rise([database], new IDBVersionChangeEvent("versionchange", { oldVersion: a, newVersion: b }));
        page.settle();
        nat.db("answered", conn);
      } else if (kind === "closed") { background.delete(conn); d.closing = true; rise([database], new Event("close")); }
    });
    background.set(id, (kind, a, b, c) => {
      if (kind === "blocked") rise([r], new IDBVersionChangeEvent("blocked", { oldVersion: a, newVersion: b }));
      else if (kind === "failed") { done(undefined, new DOMException(b, a)); background.delete(conn); rise([r], new Event("error", { bubbles: true, cancelable: true })); }
      else if (kind === "deleted") { done(undefined, null); background.delete(conn); rise([r], new IDBVersionChangeEvent("success", { oldVersion: a, newVersion: null })); }
      else if (kind === "opened") {
        d.version = a; d.plan = JSON.parse(b); d.changing = null;
        if (d.closing) { done(undefined, new DOMException("The database was closed", "AbortError")); shut(database); rise([r], new Event("error", { bubbles: true, cancelable: true })); return; }
        done(database, null);
        rise([r], new Event("success"));
      } else if (kind === "upgrade") {
        d.plan = JSON.parse(c); d.version = b;
        const tx = new IDBTransaction(N, database, [], "versionchange", "default"), t = tx[N];
        t.id = change; t.begun = true; t.opening = r; t.old = a; t.before = JSON.parse(c);
        d.changing = tx;
        started(tx);
        t.ended = (well) => {
          d.changing = null;
          if (well) return;
          done(undefined, new DOMException("The change of version was aborted", "AbortError"));
          background.delete(conn);
          rise([r], new Event("error", { bubbles: true, cancelable: true }));
        };
        r[N].done = true; r[N].result = database; r[N].transaction = tx;
        const wrong = rise([r], new IDBVersionChangeEvent("upgradeneeded", { oldVersion: a, newVersion: b }));
        page.settle();
        t.active = false;
        r[N].done = false;
        if (t.over) return;
        if (wrong) undo(tx, new DOMException("A listener failed", "AbortError")); else work(tx);
      }
    });
    const change = nat.unique();
    db("ask", name, id, conn, change, version === undefined ? null : version, remove);
    return r;
  }
  class IDBFactory {
    constructor(key) { if (key !== N) throw new TypeError("Illegal constructor"); }
    open(name, version) {
      if (!arguments.length) throw new TypeError("A database needs a name");
      if (version !== undefined) { version = Number(version); if (!(version >= 1 && version <= 9007199254740991)) throw new TypeError("The version has to be 1 or more"); version = Math.floor(version); }
      return ask(String(name), version, false);
    }
    deleteDatabase(name) { return ask(String(name), undefined, true); }
    async databases() { const l = db("list"), out = []; for (let i = 0; i < l.length; i += 2) out.push({ name: l[i], version: l[i + 1] }); return out; }
    cmp(a, b) { const x = keyOf(a), y = keyOf(b); return x < y ? -1 : x > y ? 1 : 0; }
    get [Symbol.toStringTag]() { return "IDBFactory"; }
  }
  return { api: { IDBCursor, IDBCursorWithValue, IDBDatabase, IDBFactory, IDBIndex, IDBKeyRange, IDBObjectStore, IDBOpenDBRequest, IDBRequest, IDBTransaction, IDBVersionChangeEvent, DOMStringList, indexedDB: new IDBFactory(N) } };
};
