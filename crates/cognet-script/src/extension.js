// What scripts of extensions have besides the web's own things: `chrome`,
// after Chrome's interfaces for manifest version 3. The shell does what is
// asked for here; see `extensions.rs` there. prelude.js calls this once, and
// `begin` only where such scripts run.
globalThis.__c_extension = function (nat, page) {
  "use strict";
  const G = globalThis;
  const { background, addTimer, out, reportError } = page;
  const { parse, stringify } = JSON;
  let began = false;

  function begin(I) {
    if (began) return;
    began = true;
    const inside = I.kind !== "content", hub = nat.unique(), may = (p) => I.permissions.includes(p);
    const clone = (v) => (v === undefined ? undefined : parse(stringify(v)));
    // `lastError`, for as long as a callback runs.
    let last;
    // Ask the shell for something; a promise of the answer.
    const ask = (what, args = []) => new Promise((yes, no) => {
      const id = nat.unique();
      background.set(id, (kind, text) => {
        background.delete(id);
        if (kind === "done") yes(text === "" ? undefined : parse(text)); else no(new Error(text || "it could not be done"));
      });
      nat.ask("ext-" + what, id, hub, stringify(args));
    });
    // The same for scripts, which may give a function for the answer.
    const answered = (promise, cb) => {
      if (typeof cb !== "function") return promise;
      promise.then((v) => { cb(v); }, (e) => {
        last = { message: e.message };
        try { cb(); } finally { last = undefined; }
      }).catch(reportError);
    };
    const does = (what, change = (a) => a) => function (...a) {
      const cb = typeof a[a.length - 1] === "function" ? a.pop() : undefined;
      let p;
      try { p = ask(what, change(a)); } catch (e) { p = Promise.reject(e); }
      return answered(p, cb);
    };
    const gives = (v) => function (...a) { return answered(Promise.resolve(typeof v === "function" ? v(...a) : clone(v)), a[a.length - 1]); };

    // ------------------------------------------------------------- events
    const events = new Map();
    class Listeners {
      #all = new Set(); #name;
      constructor(name) { this.#name = name; events.set(name, this); }
      addListener(f, ...more) {
        if (typeof f !== "function") throw new TypeError("a listener has to be a function");
        if (!this.#all.size) nat.ask("ext-listen", hub, this.#name);
        this.#all.add(f);
      }
      removeListener(f) { this.#all.delete(f); if (!this.#all.size) nat.ask("ext-unlisten", hub, this.#name); }
      hasListener(f) { return this.#all.has(f); }
      hasListeners() { return this.#all.size > 0; }
      static tell(e, ...a) {
        const said = [];
        if (e) for (const f of [...e.#all]) try { said.push(f(...a)); } catch (x) { reportError(x); }
        return said;
      }
      static count(e) { return e ? e.#all.size : 0; }
    }
    const on = (o, group, ...names) => { for (const n of names) o[n] = new Listeners(group + "." + n); return o; };

    // -------------------------------------------------------------- ports
    const ports = new Map();
    class Port {
      #n; #open = true;
      constructor(n, name, sender) {
        this.#n = n; this.name = name; if (sender) this.sender = sender;
        this.onMessage = new Quiet(); this.onDisconnect = new Quiet();
        ports.set(n, this);
      }
      postMessage(m) {
        if (!this.#open) throw new Error("Attempting to use a disconnected port object");
        nat.ask("ext-port-post", this.#n, hub, stringify(m === undefined ? null : m));
      }
      disconnect() { if (this.#open) { this.#open = false; ports.delete(this.#n); nat.ask("ext-port-end", this.#n, hub); } }
      static ended(p, why) { if (!p.#open) return; p.#open = false; ports.delete(p.#n); if (why) last = { message: why }; try { Quiet.tell(p.onDisconnect, p); } finally { last = undefined; } }
    }
    // Events that only this script knows of.
    class Quiet {
      #all = new Set();
      addListener(f) { this.#all.add(f); } removeListener(f) { this.#all.delete(f); }
      hasListener(f) { return this.#all.has(f); } hasListeners() { return this.#all.size > 0; }
      static tell(e, ...a) { for (const f of [...e.#all]) try { f(...a); } catch (x) { reportError(x); } }
    }
    const connect = (tab, frame, name) => { const n = nat.unique(), p = new Port(n, name); nat.ask("ext-connect", n, hub, stringify([tab, frame, name])); return p; };

    // What the shell has to say.
    background.set(hub, (kind, ...a) => {
      if (kind === "event") {
        const [name, args] = a;
        Listeners.tell(events.get(name), ...parse(args));
      } else if (kind === "ask") {
        // A message that may be answered, by whoever does so first.
        const [id, name, text, sender] = a, e = events.get(name);
        if (!Listeners.count(e)) { nat.ask("ext-answer", id, "none", ""); return; }
        let open = true, later = false;
        const give = (v) => { if (open) { open = false; nat.ask("ext-answer", id, "value", v === undefined ? "" : stringify(v)); } };
        for (const r of Listeners.tell(e, parse(text), parse(sender), give)) {
          if (r === true) later = true;
          else if (r !== null && typeof r === "object" && typeof r.then === "function") { later = true; r.then(give, () => give()); }
        }
        if (open) nat.ask("ext-answer", id, later ? "wait" : "seen", "");
      } else if (kind === "connect") {
        const [n, name, sender] = a, e = events.get("runtime.onConnect");
        if (!Listeners.count(e)) return;
        Listeners.tell(e, new Port(n, name, parse(sender)));
      } else if (kind === "port") {
        const p = ports.get(a[0]);
        if (p) Quiet.tell(p.onMessage, parse(a[1]), p);
      } else if (kind === "port-end") {
        const p = ports.get(a[0]);
        if (p) Port.ended(p, a[1]);
      } else if (kind === "stores") {
        // [store, { name: { oldValue, newValue } }]
        const [area, changes] = [a[0], parse(a[1])];
        Listeners.tell(events.get("storage.onChanged"), changes, area);
        Listeners.tell(events.get(`storage.${area}.onChanged`), changes);
      }
    });

    // ------------------------------------------------------------ runtime
    const url = (p) => I.base + String(p).replace(/^\/+/, "");
    // `(id?, message, options?)`, as sendMessage and connect have it.
    const manifest = () => clone(I.manifest);
    const runtime = {
      id: I.id, getURL: url, getManifest: manifest,
      sendMessage(...a) {
        const cb = typeof a[a.length - 1] === "function" ? a.pop() : undefined;
        const other = typeof a[0] === "string" && a.length > 1 && /^[a-p]{32}$/.test(a[0]) || a[0] === null || (a[0] === undefined && a.length > 1);
        const to = other ? a.shift() : null;
        return answered(ask("message", [to && to !== I.id ? to : "", a[0] === undefined ? null : a[0]]), cb);
      },
      connect(a, b) { const info = typeof a === "object" && a ? a : b || {}; return connect(-1, -1, String(info.name ?? "")); },
      connectNative() { throw new Error("Cognet doesn't connect extensions with other programs"); },
      sendNativeMessage: () => Promise.reject(new Error("Cognet doesn't connect extensions with other programs")),
      getPlatformInfo: gives({ os: I.os, arch: I.arch, nacl_arch: I.arch }),
      PlatformOs: { MAC: "mac", WIN: "win", ANDROID: "android", CROS: "cros", LINUX: "linux", OPENBSD: "openbsd" },
      OnInstalledReason: { INSTALL: "install", UPDATE: "update", CHROME_UPDATE: "chrome_update", SHARED_MODULE_UPDATE: "shared_module_update" },
    };
    Object.defineProperty(runtime, "lastError", { get: () => last, enumerable: true });
    on(runtime, "runtime", "onMessage", "onConnect");

    // ------------------------------------------------------------ storage
    const area = (name) => on({
      get: does("store-get", ([keys]) => [name, keys === undefined ? null : keys]),
      set: does("store-set", ([o]) => [name, o]), remove: does("store-remove", ([k]) => [name, [].concat(k)]),
      clear: does("store-clear", () => [name]), getKeys: does("store-keys", () => [name]),
      getBytesInUse: does("store-size", ([k]) => [name, k === undefined || k === null ? null : [].concat(k)]),
      setAccessLevel: does("store-level", ([o]) => [name, String(Object(o).accessLevel)]), QUOTA_BYTES: name === "sync" ? 102400 : 10485760, ...(name === "sync" ? { QUOTA_BYTES_PER_ITEM: 8192, MAX_ITEMS: 512, MAX_WRITE_OPERATIONS_PER_MINUTE: 120, MAX_WRITE_OPERATIONS_PER_HOUR: 1800 } : {}),
    }, "storage." + name, "onChanged");
    const storage = on({ local: area("local"), sync: area("sync"), session: area("session"), managed: { get: gives({}), onChanged: new Listeners("storage.managed.onChanged") }, AccessLevel: { TRUSTED_CONTEXTS: "TRUSTED_CONTEXTS", TRUSTED_AND_UNTRUSTED_CONTEXTS: "TRUSTED_AND_UNTRUSTED_CONTEXTS" } }, "storage", "onChanged");

    // --------------------------------------------------------------- i18n
    const words = new Map(Object.entries(I.messages).map(([k, v]) => [k.toLowerCase(), v]));
    const i18n = {
      getMessage(name, put) {
        name = String(name);
        if (name === "@@extension_id") return I.id;
        if (name === "@@ui_locale") return "en";
        if (name === "@@bidi_dir") return "ltr"; if (name === "@@bidi_reversed_dir") return "rtl"; if (name === "@@bidi_start_edge") return "left"; if (name === "@@bidi_end_edge") return "right";
        const m = words.get(name.toLowerCase());
        if (!m || typeof m.message !== "string") return "";
        const all = put === undefined || put === null ? [] : [].concat(put).map(String), nth = (t) => t.replace(/\$(\$|\d)/g, (_, d) => (d === "$" ? "$" : all[d - 1] ?? ""));
        const places = Object.fromEntries(Object.entries(m.placeholders || {}).map(([k, v]) => [k.toLowerCase(), v.content || ""]));
        return m.message.replace(/\$(\$|\d|[\w@]+\$)/g, (t, d) => (d === "$" ? "$" : /^\d$/.test(d) ? all[d - 1] ?? "" : nth(places[d.slice(0, -1).toLowerCase()] ?? "")));
      },
      getUILanguage: () => "en", getAcceptLanguages: gives(["en"]), detectLanguage: gives({ isReliable: false, languages: [] }),
    };

    const chrome = { runtime, storage: may("storage") ? storage : undefined, i18n, extension: { getURL: url, inIncognitoContext: false } };
    chrome.dom = { openOrClosedShadowRoot: (e) => e.shadowRoot };

    if (inside) {
      Object.assign(runtime, {
        openOptionsPage: does("options"), reload: does("reload"), setUninstallURL: gives(undefined), requestUpdateCheck: gives({ status: "no_update" }), restart() {},
        getContexts: does("contexts"), getBackgroundPage: gives(null), getPackageDirectoryEntry: gives(null),
        ContextType: { TAB: "TAB", POPUP: "POPUP", BACKGROUND: "BACKGROUND", OFFSCREEN_DOCUMENT: "OFFSCREEN_DOCUMENT", SIDE_PANEL: "SIDE_PANEL" },
      });
      on(runtime, "runtime", "onInstalled", "onStartup", "onSuspend", "onSuspendCanceled", "onUpdateAvailable", "onMessageExternal", "onConnectExternal", "onUserScriptMessage");
      chrome.extension.getViews = () => [G]; chrome.extension.isAllowedIncognitoAccess = gives(false); chrome.extension.isAllowedFileSchemeAccess = gives(true);
      chrome.tabs = on({
        TAB_ID_NONE: -1, TAB_INDEX_NONE: -1, TabStatus: { LOADING: "loading", COMPLETE: "complete", UNLOADED: "unloaded" },
        query: does("tabs-query"), get: does("tabs-get"), getCurrent: does("tabs-current"), create: does("tabs-create"), duplicate: does("tabs-duplicate"),
        update: does("tabs-update", (a) => (typeof a[0] === "number" ? a : [null, a[0]])), remove: does("tabs-remove", ([l]) => [[].concat(l)]), reload: does("tabs-reload", (a) => (typeof a[0] === "number" ? a : [null])),
        goBack: does("tabs-back", ([t]) => [t ?? null, -1]), goForward: does("tabs-back", ([t]) => [t ?? null, 1]),
        getZoom: does("tabs-zoom", ([t]) => [t ?? null]), setZoom: does("tabs-set-zoom", (a) => (a.length > 1 ? a : [null, a[0]])),
        captureVisibleTab: does("tabs-picture"), detectLanguage: gives("und"), move: does("tabs-get", ([t]) => [[].concat(t)[0]]), group: gives(-1), ungroup: gives(undefined), highlight: gives({}), discard: gives(undefined),
        sendMessage(tab, m, ...a) { const cb = typeof a[a.length - 1] === "function" ? a.pop() : undefined; return answered(ask("tab-message", [tab, a[0]?.frameId ?? -1, m === undefined ? null : m]), cb); },
        connect(tab, o) { return connect(tab, o?.frameId ?? -1, String(o?.name ?? "")); },
      }, "tabs", "onCreated", "onUpdated", "onRemoved", "onActivated", "onHighlighted", "onMoved", "onAttached", "onDetached", "onReplaced", "onZoomChange");
      chrome.windows = on({ WINDOW_ID_NONE: -1, WINDOW_ID_CURRENT: -2, get: does("window"), getCurrent: does("window"), getLastFocused: does("window"), getAll: does("windows"), create: does("window-create"), update: does("window"), remove: gives(undefined) }, "windows", "onFocusChanged", "onCreated", "onRemoved", "onBoundsChanged");
      const target = (o) => { if (!o || typeof o !== "object" || !o.target || typeof o.target.tabId !== "number") throw new TypeError("it needs a target with a tabId"); return o; };
      if (may("scripting")) chrome.scripting = {
        ExecutionWorld: { ISOLATED: "ISOLATED", MAIN: "MAIN" }, StyleOrigin: { AUTHOR: "AUTHOR", USER: "USER" },
        executeScript: does("execute", ([o]) => { const { func, function: old, args, ...rest } = target(o), f = func || old; return [f ? { ...rest, code: `(${f}).apply(null, ${stringify(args || [])})` } : rest]; }),
        insertCSS: does("css", ([o]) => [target(o), true]), removeCSS: does("css", ([o]) => [target(o), false]),
        registerContentScripts: does("scripts-add"), getRegisteredContentScripts: does("scripts-get"), unregisterContentScripts: does("scripts-remove"), updateContentScripts: does("scripts-update"),
      };
      const act = (k, d) => ({ ["set" + k]: does("action-set", ([o]) => [k, o || {}]), ["get" + k]: does("action-get", ([o]) => [k, o || {}, d]) });
      if (I.manifest.action) chrome.action = on({
        ...act("BadgeText", ""), ...act("BadgeBackgroundColor", [0, 0, 0, 0]), ...act("BadgeTextColor", [255, 255, 255, 255]), ...act("Title", ""), ...act("Popup", ""),
        setIcon: does("action-set", ([o]) => ["Icon", o && o.imageData ? { tabId: o.tabId } : o || {}]), enable: does("action-set", ([t]) => ["Off", { tabId: t, off: false }]), disable: does("action-set", ([t]) => ["Off", { tabId: t, off: true }]),
        isEnabled: does("action-get", ([o]) => ["On", typeof o === "number" ? { tabId: o } : o || {}, true]), openPopup: does("action-open"), getUserSettings: gives({ isOnToolbar: true }),
      }, "action", "onClicked", "onUserSettingsChanged");
      if (may("sidePanel")) chrome.sidePanel = on({
        Side: { LEFT: "left", RIGHT: "right" }, setOptions: does("side-set", ([o]) => [o || {}]), getOptions: does("side-get", ([o]) => [o || {}]), setPanelBehavior: does("side-behave", ([o]) => [o || {}]), getPanelBehavior: does("side-behave", () => [{}]),
        open: does("side-open", ([o]) => [o || {}]), close: does("side-close"), getLayout: gives({ side: "right" }),
      }, "sidePanel", "onOpened", "onClosed");
      if (may("offscreen")) chrome.offscreen = {
        Reason: Object.fromEntries("TESTING AUDIO_PLAYBACK IFRAME_SCRIPTING DOM_SCRAPING BLOBS DOM_PARSER USER_MEDIA DISPLAY_MEDIA WEB_RTC CLIPBOARD LOCAL_STORAGE WORKERS BATTERY_STATUS MATCH_MEDIA GEOLOCATION".split(" ").map((k) => [k, k])),
        createDocument: does("hidden-open", ([o]) => [o || {}]), closeDocument: does("hidden-close"), hasDocument: does("hidden-is"),
      };
      if (may("identity")) chrome.identity = on({
        getRedirectURL: (p) => `https://${I.id}.chromiumapp.org/${String(p ?? "").replace(/^\/+/, "")}`, launchWebAuthFlow: does("auth-flow", ([o]) => [o || {}]),
        getAuthToken: () => Promise.reject(new Error("Cognet has no Google account to sign in with")), getProfileUserInfo: gives({ email: "", id: "" }), removeCachedAuthToken: gives(undefined), clearAllCachedAuthTokens: gives(undefined),
      }, "identity", "onSignInChanged");
      if (may("power")) chrome.power = { Level: { SYSTEM: "system", DISPLAY: "display" }, requestKeepAwake() {}, releaseKeepAwake() {}, reportActivity: gives(undefined) };
      if (I.manifest.omnibox) chrome.omnibox = on({ setDefaultSuggestion: gives(undefined) }, "omnibox", "onInputStarted", "onInputChanged", "onInputEntered", "onInputCancelled", "onDeleteSuggestion");
      if (may("alarms")) chrome.alarms = on({
        create: does("alarm-add", (a) => (typeof a[0] === "string" ? [a[0], a[1] || {}] : ["", a[0] || {}])), get: does("alarm-get", ([n]) => [typeof n === "string" ? n : ""]), getAll: does("alarm-all"),
        clear: does("alarm-remove", ([n]) => [typeof n === "string" ? n : ""]), clearAll: does("alarm-remove", () => [null]),
      }, "alarms", "onAlarm");
      if (may("contextMenus")) {
        const clicks = new Map();
        chrome.contextMenus = on({
          ACTION_MENU_TOP_LEVEL_LIMIT: 6, ContextType: Object.fromEntries("ALL PAGE FRAME SELECTION LINK EDITABLE IMAGE VIDEO AUDIO LAUNCHER BROWSER_ACTION PAGE_ACTION ACTION".split(" ").map((k) => [k, k.toLowerCase()])), ItemType: { NORMAL: "normal", CHECKBOX: "checkbox", RADIO: "radio", SEPARATOR: "separator" },
          create(o, cb) { const id = o.id ?? "" + nat.unique(); if (o.onclick) clicks.set(id, o.onclick); answered(ask("menu-add", [{ ...o, id }]), cb || (() => {})); return id; },
          update: does("menu-update"), remove: does("menu-remove", ([id]) => [id]), removeAll: does("menu-remove", () => [null]),
        }, "contextMenus", "onClicked");
      }
      if (may("declarativeNetRequest") || may("declarativeNetRequestWithHostAccess")) {
        const list = (t) => Object.fromEntries(t.split(" ").map((k) => [k.replace(/[A-Z]/g, "_$&").toUpperCase(), k]));
        const change = ([o]) => [o?.addRules || [], o?.removeRuleIds || []];
        chrome.declarativeNetRequest = on({
          updateDynamicRules: does("rules-change", (a) => [false, ...change(a)]), updateSessionRules: does("rules-change", (a) => [true, ...change(a)]), getDynamicRules: does("rules-get", ([o]) => [false, o?.ruleIds || null]), getSessionRules: does("rules-get", ([o]) => [true, o?.ruleIds || null]),
          updateEnabledRulesets: does("rulesets-change", ([o]) => [o?.enableRulesetIds || [], o?.disableRulesetIds || []]), getEnabledRulesets: does("rulesets-get"), getAvailableStaticRuleCount: gives(300000), updateStaticRules: gives(undefined), getDisabledRuleIds: gives([]),
          isRegexSupported: gives(({ regex }) => { try { new RegExp(regex); return { isSupported: true }; } catch (e) { return { isSupported: false, reason: "syntaxError" }; } }), setExtensionActionOptions: gives(undefined), getMatchedRules: gives({ rulesMatchedInfo: [] }), testMatchOutcome: gives({ matchedRules: [] }),
          MAX_NUMBER_OF_DYNAMIC_RULES: 30000, MAX_NUMBER_OF_DYNAMIC_AND_SESSION_RULES: 30000, MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES: 5000, MAX_NUMBER_OF_SESSION_RULES: 5000, MAX_NUMBER_OF_REGEX_RULES: 1000, MAX_NUMBER_OF_STATIC_RULESETS: 100, MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: 50, GUARANTEED_MINIMUM_STATIC_RULES: 30000, DYNAMIC_RULESET_ID: "_dynamic", SESSION_RULESET_ID: "_session",
          RuleActionType: list("block redirect allow upgradeScheme modifyHeaders allowAllRequests"), HeaderOperation: list("append set remove"), DomainType: list("firstParty thirdParty"), RequestMethod: list("connect delete get head options patch post put other"),
          ResourceType: Object.fromEntries("main_frame sub_frame stylesheet script image font object xmlhttprequest ping csp_report media websocket webtransport webbundle other".split(" ").map((k) => [k.toUpperCase(), k])),
        }, "declarativeNetRequest", "onRuleMatchedDebug");
      }
      chrome.permissions = on({ contains: does("may"), getAll: does("may-all"), request: does("may-ask"), remove: does("may-not") }, "permissions", "onAdded", "onRemoved");
      if (may("cookies")) chrome.cookies = on({ get: does("cookie-get"), getAll: does("cookies"), set: does("cookie-set"), remove: does("cookie-remove"), getAllCookieStores: gives([{ id: "0", tabIds: [] }]), SameSiteStatus: { NO_RESTRICTION: "no_restriction", LAX: "lax", STRICT: "strict", UNSPECIFIED: "unspecified" } }, "cookies", "onChanged");
      if (may("webNavigation")) chrome.webNavigation = on({ getFrame: does("frame"), getAllFrames: does("frames") }, "webNavigation", "onBeforeNavigate", "onCommitted", "onDOMContentLoaded", "onCompleted", "onErrorOccurred", "onCreatedNavigationTarget", "onReferenceFragmentUpdated", "onHistoryStateUpdated", "onTabReplaced");
      if (may("webRequest")) chrome.webRequest = on({ handlerBehaviorChanged: gives(undefined), MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20 }, "webRequest", "onBeforeRequest", "onBeforeSendHeaders", "onSendHeaders", "onHeadersReceived", "onAuthRequired", "onResponseStarted", "onBeforeRedirect", "onCompleted", "onErrorOccurred");
      if (may("downloads")) chrome.downloads = on({ download: does("download"), search: gives([]), open() {}, show() {}, showDefaultFolder() {}, erase: gives([]), cancel: gives(undefined), pause: gives(undefined), resume: gives(undefined), setUiOptions: gives(undefined), setShelfEnabled() {}, getFileIcon: gives("") }, "downloads", "onCreated", "onChanged", "onErased", "onDeterminingFilename");
      if (may("history")) chrome.history = on({ search: does("history"), getVisits: gives([]), addUrl: gives(undefined), deleteUrl: does("history-forget"), deleteAll: gives(undefined), deleteRange: gives(undefined) }, "history", "onVisited", "onVisitRemoved");
      if (may("bookmarks")) chrome.bookmarks = on({ getTree: does("bookmarks"), search: does("bookmarks-find", ([q]) => [typeof q === "string" ? q : q?.query || q?.url || q?.title || ""]), create: does("bookmark-add"), remove: does("bookmark-remove") }, "bookmarks", "onCreated", "onRemoved", "onChanged", "onMoved", "onChildrenReordered");
      if (may("notifications")) chrome.notifications = on({
        create: does("note", (a) => (typeof a[0] === "string" ? a : ["" + nat.unique(), a[0]])), update: gives(false), clear: gives(true), getAll: gives({}), getPermissionLevel: gives("granted"),
        TemplateType: { BASIC: "basic", IMAGE: "image", LIST: "list", PROGRESS: "progress" }, PermissionLevel: { GRANTED: "granted", DENIED: "denied" },
      }, "notifications", "onClicked", "onClosed", "onButtonClicked", "onPermissionLevelChanged");
      chrome.commands = on({ getAll: gives(Object.entries(I.manifest.commands || {}).map(([name, c]) => ({ name, description: c.description || "", shortcut: "" }))) }, "commands", "onCommand");
      if (may("idle")) chrome.idle = on({ queryState: gives("active"), setDetectionInterval() {}, getAutoLockDelay: gives(0), IdleState: { ACTIVE: "active", IDLE: "idle", LOCKED: "locked" } }, "idle", "onStateChanged");
      if (may("management")) chrome.management = on({ getSelf: gives({ id: I.id, name: I.manifest.name, version: I.manifest.version, enabled: true, type: "extension", installType: "normal" }), getAll: gives([]) }, "management", "onEnabled", "onDisabled", "onInstalled", "onUninstalled");
    }
    for (const k of Object.keys(chrome)) if (chrome[k] === undefined) delete chrome[k];
    for (const k of ["chrome", "browser"]) Object.defineProperty(G, k, { value: chrome, writable: true, configurable: true, enumerable: true });
    nat.ask("ext-hello", hub, I.kind);
  }
  return { begin };
};
