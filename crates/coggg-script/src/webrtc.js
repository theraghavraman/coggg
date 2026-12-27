// Voice calls (5.1): tracks and streams of sound, navigator.mediaDevices,
// RTCPeerConnection and what belongs to it. What two sides offer each other
// (SDP) is written and read here; the connection itself, the microphone and
// the packing of voices are elsewhere (calls in coggg-shell), and
// nat.db("call-…") says what they do. prelude.js calls this once.
globalThis.__c_webrtc = function (nat, page) {
  "use strict";
  const { EventTarget, Event, DOMException, Blob, dispatchEvent, handlersOf, background, microtask, addTimer, uuid, reportError } = page;
  const S = Symbol("coggg.call");
  const { stringify } = JSON;
  const fail = (name, why) => { throw new DOMException(why, name); };
  const own = (key) => { if (key !== S) throw new TypeError("Illegal constructor"); };
  const db = (what, ...a) => { const r = nat.db(what, ...a); if (typeof r === "string") { const i = r.indexOf("\n"); fail(r.slice(0, i), r.slice(i + 1)); } return r; };
  const call = (what, ...a) => db("call-" + what, ...a);
  const rise = (o, e) => { e.isTrusted = true; dispatchEvent(o, e); };
  const hide = (o, value) => Object.defineProperty(o, S, { value });
  const enums = (v, all, what) => { v = String(v); if (!all.includes(v)) throw new TypeError(`"${v}" is not a valid ${what}`); return v; };
  const later = (f) => addTimer(f, 0, [], false);
  // Events that carry something.
  const eventOf = (name, keys) => {
    const c = { [name]: class extends Event {
      constructor(type, o = {}) { super(type, o); hide(this, o); }
    } }[name];
    for (const [k, none] of Object.entries(keys)) Object.defineProperty(c.prototype, k, { get() { return this[S][k] ?? none; }, enumerable: true, configurable: true });
    return c;
  };

  // ------------------------------------------------------------------ tracks
  const MediaStreamTrackEvent = eventOf("MediaStreamTrackEvent", { track: null });
  const live = new Set();
  class MediaStreamTrack extends EventTarget {
    // `n`: its number outside.
    constructor(key, o) { super(); own(key); hide(this, { id: uuid(), label: "", on: true, muted: false, state: "live", n: 0, wants: {}, settings: {}, ...o }); if (this[S].n) live.add(this); }
    get kind() { return "audio"; }
    get id() { return this[S].id; }
    get label() { return this[S].label; }
    get enabled() { return this[S].on; }
    set enabled(v) { const s = this[S]; s.on = !!v; if (s.n && s.state === "live") call("on", s.n, s.on); }
    get muted() { return this[S].muted; }
    get readyState() { return this[S].state; }
    get contentHint() { return this[S].hint || ""; }
    set contentHint(v) { v = String(v); if (["", "speech", "speech-recognition", "music"].includes(v)) this[S].hint = v; }
    stop() { end(this); }
    clone() {
      const s = this[S], t = new MediaStreamTrack(S, { label: s.label, on: s.on, muted: s.muted, state: s.state, wants: s.wants, settings: s.settings, microphone: s.microphone });
      if (s.n && s.state === "live") {
        if (s.microphone) hearing(t);
        [t[S].n] = call("copy", s.n, t[S].hub || 0);
        live.add(t);
      }
      return t;
    }
    getConstraints() { return { ...this[S].wants }; }
    getSettings() { return { ...this[S].settings }; }
    getCapabilities() { return this[S].microphone ? { autoGainControl: [true, false], channelCount: { max: 1, min: 1 }, deviceId: "default", echoCancellation: [true, false], groupId: "default", latency: { max: 0.02, min: 0.01 }, noiseSuppression: [true, false], sampleRate: { max: 48000, min: 48000 }, sampleSize: { max: 16, min: 16 } } : {}; }
    async applyConstraints(c) { if (this[S].state === "live") this[S].wants = { ...(c || {}) }; }
  }
  // It gives nothing more, by the page's own wish or (`why`) not.
  const end = (t, told) => {
    const s = t[S];
    if (s.state === "ended") return;
    s.state = "ended";
    live.delete(t);
    if (s.n) call("stop", s.n);
    if (s.hub) background.delete(s.hub);
    if (told) rise(t, new Event("ended"));
    for (const st of s.streams || []) settle(st);
  };
  const mute = (t, on) => { const s = t[S]; if (s.muted === on || s.state === "ended") return; s.muted = on; rise(t, new Event(on ? "mute" : "unmute")); };

  const watched = new WeakMap();
  const settle = (st) => { const f = watched.get(st); if (f) for (const g of [...f]) g(); };
  class MediaStream extends EventTarget {
    constructor(from) {
      super();
      const l = from === undefined ? [] : from instanceof MediaStream ? from.getTracks() : [...from];
      for (const t of l) if (!(t instanceof MediaStreamTrack)) throw new TypeError("A MediaStream is made of tracks");
      hide(this, { id: uuid(), tracks: new Set() });
      for (const t of l) put(this, t);
    }
    get id() { return this[S].id; }
    get active() { return [...this[S].tracks].some((t) => t.readyState === "live"); }
    getTracks() { return [...this[S].tracks]; }
    getAudioTracks() { return [...this[S].tracks]; }
    getVideoTracks() { return []; }
    getTrackById(id) { return [...this[S].tracks].find((t) => t.id === String(id)) || null; }
    addTrack(t) { if (!(t instanceof MediaStreamTrack)) throw new TypeError("addTrack needs a track"); put(this, t); settle(this); }
    removeTrack(t) { if (!(t instanceof MediaStreamTrack)) throw new TypeError("removeTrack needs a track"); take(this, t); settle(this); }
    clone() { return new MediaStream(this.getTracks().map((t) => t.clone())); }
  }
  const put = (st, t) => { st[S].tracks.add(t); (t[S].streams ||= new Set()).add(st); };
  const take = (st, t) => { st[S].tracks.delete(t); t[S].streams?.delete(st); };

  // ----------------------------------------------- what an element plays
  // One graph for all elements of the page, with a node for each track and
  // one for each element's loudness.
  let hall = 0, nodes = 1, playing = 0;
  const sound = (what, ...a) => db("sound-" + what, hall, ...a);
  const enter = () => { if (!hall) { hall = nat.unique(); background.set(hall, () => {}); sound("open", 48000, 2); } if (++playing === 1) sound("run", true); };
  const leave = () => { if (--playing === 0) { sound("close"); background.delete(hall); hall = 0; } };
  // What `srcObject` of an element does with a stream: see media.js.
  const attach = (stream, film) => {
    let going = false, gain = 0, loud = 1, ears = new Map(), known = false;
    const tune = () => {
      if (!going) return;
      const l = new Set(stream.getAudioTracks().filter((t) => t[S].n && t.readyState === "live"));
      for (const [t, n] of ears) if (!l.has(t)) { sound("cut", n); sound("gone", n); ears.delete(t); }
      for (const t of l) if (!ears.has(t)) { const n = 1 + ++nodes; sound("add", n, "ear", t[S].n); sound("link", n, 0, gain, 0); ears.set(t, n); }
    };
    const look = () => {
      const any = stream.active;
      if (any && !known) { known = true; film.streams(true); } else if (!any && known) { known = false; film.streams(false); }
      tune();
    };
    let all = watched.get(stream);
    if (!all) watched.set(stream, (all = new Set()));
    all.add(look);
    later(() => { if (all.has(look)) look(); });
    return {
      ranges: () => [], seekable: () => [], duration: () => Infinity,
      play(on) {
        if (on === going) return;
        going = on;
        if (on) {
          enter();
          gain = 1 + ++nodes;
          sound("add", gain, "gain");
          sound("set", gain, 0, loud, 0);
          sound("link", gain, 0, 0, 0);
          tune();
        } else {
          for (const n of ears.values()) { sound("cut", n); sound("gone", n); }
          ears.clear();
          sound("cut", gain); sound("gone", gain);
          leave();
        }
      },
      volume(v) { loud = v; if (going) sound("set", gain, 0, v, 0); },
      detach() { all.delete(look); this.play(false); },
    };
  };

  // ---------------------------------------------------------- the microphone
  let allowed = "prompt";
  const statuses = new Set();
  const allow = (v) => { if (v === allowed) return; allowed = v; for (const r of statuses) { const s = r.deref(); if (s) rise(s, new Event("change")); else statuses.delete(r); } };
  class PermissionStatus extends EventTarget {
    constructor(key, name) { super(); own(key); hide(this, name); if (name === "microphone") statuses.add(new WeakRef(this)); }
    get name() { return this[S]; }
    get state() { return this[S] === "microphone" ? (page.secure() ? allowed : "denied") : this[S] === "clipboard-write" ? "granted" : "denied"; }
  }
  // The track hears from outside when it begins and when it is over.
  const hearing = (t, heard) => {
    const s = t[S];
    s.hub = nat.unique();
    background.set(s.hub, (kind, why) => {
      if (kind === "hears") { if (heard) heard(null); } else if (kind === "deaf") { if (heard) heard(why); else { allow("prompt"); end(t, true); } }
      heard = null;
    });
  };
  const yes = (o, k) => {
    // `true`, `{ideal: true}`, `{exact: false}`; wanted unless it says no.
    let v = o === true || !o ? undefined : o[k];
    if (v && typeof v === "object") v = v.exact ?? v.ideal;
    return v === undefined || v === null ? true : !!v;
  };
  const microphone = (wants) => new Promise((ok, no) => {
    const o = wants === true ? {} : wants;
    const exact = (k) => (o[k] && typeof o[k] === "object" ? o[k].exact : undefined);
    const wrong = exact("deviceId");
    if (wrong !== undefined && ![].concat(wrong).some((d) => d === "default" || d === "")) { no(new OverconstrainedError("deviceId", "There is no such microphone")); return; }
    const id = nat.unique();
    background.set(id, (_, name, why) => {
      background.delete(id);
      if (name) { allow("denied"); no(new DOMException(why, name)); return; }
      allow("granted");
      const settings = { deviceId: "default", groupId: "default", echoCancellation: yes(o, "echoCancellation"), noiseSuppression: yes(o, "noiseSuppression"), autoGainControl: yes(o, "autoGainControl"), channelCount: 1, sampleRate: 48000, sampleSize: 16, latency: 0.01 };
      const t = new MediaStreamTrack(S, { label: "Microphone", microphone: true, settings, wants: { ...o } });
      hearing(t, (why) => {
        if (why === null) { ok(t); return; }
        end(t);
        no(new DOMException(`The microphone can't be used: ${why}`, "NotReadableError"));
      });
      try {
        [t[S].n] = call("microphone", t[S].hub, settings.echoCancellation, settings.noiseSuppression, settings.autoGainControl);
        live.add(t);
      } catch (e) { no(e); }
    });
    nat.ask("microphone", id);
  });
  class OverconstrainedError extends DOMException {
    #c;
    constructor(constraint, message = "") { super(message, "OverconstrainedError"); this.#c = String(constraint); }
    get constraint() { return this.#c; }
  }
  class MediaDeviceInfo {
    constructor(key, o) { own(key); hide(this, o); }
    get deviceId() { return this[S].deviceId; }
    get kind() { return this[S].kind; }
    get label() { return this[S].label; }
    get groupId() { return this[S].groupId; }
    toJSON() { return { ...this[S] }; }
  }
  class InputDeviceInfo extends MediaDeviceInfo { getCapabilities() { return {}; } }
  class MediaDevices extends EventTarget {
    constructor(key) { super(); own(key); }
    async getUserMedia(c) {
      const { audio, video } = c || {};
      if (!audio && !video) throw new TypeError("getUserMedia needs audio or video");
      if (video) fail("NotFoundError", "CoGgg can't use a camera yet");
      const st = new MediaStream([await microphone(audio)]);
      return st;
    }
    async enumerateDevices() {
      const know = allowed === "granted", one = (C, kind, label) => new C(S, { deviceId: know ? "default" : "", kind, label: know ? label : "", groupId: know ? "default" : "" });
      return [one(InputDeviceInfo, "audioinput", "Microphone"), one(MediaDeviceInfo, "audiooutput", "Loudspeaker")];
    }
    getSupportedConstraints() { return { autoGainControl: true, channelCount: true, deviceId: true, echoCancellation: true, groupId: true, latency: true, noiseSuppression: true, sampleRate: true, sampleSize: true }; }
  }
  const devices = new MediaDevices(S);

  // --------------------------------------------------------------------- SDP
  // Codecs CoGgg knows, with the numbers it offers them by.
  const CODECS = [
    { how: "opus", pt: 111, mimeType: "audio/opus", clockRate: 48000, channels: 2, map: "opus/48000/2", fmtp: "minptime=10;useinbandfec=1" },
    { how: "pcmu", pt: 0, mimeType: "audio/PCMU", clockRate: 8000, channels: 1, map: "PCMU/8000" },
    { how: "pcma", pt: 8, mimeType: "audio/PCMA", clockRate: 8000, channels: 1, map: "PCMA/8000" },
  ];
  const EXTRAS = [[1, "urn:ietf:params:rtp-hdrext:ssrc-audio-level"], [4, "urn:ietf:params:rtp-hdrext:sdes:mid"]];
  const bad = (why, line) => { throw new RTCError({ errorDetail: "sdp-syntax-error", sdpLineNumber: line }, why); };
  // A description taken apart: what the whole says, and each part.
  const read = (sdp) => {
    const lines = String(sdp).split(/\r\n|\r|\n/), all = { lines: [], parts: [] };
    if (!/^v=0/.test(lines[0])) bad("The description doesn't begin with v=0", 1);
    let part = null;
    lines.forEach((l, i) => {
      if (!l) return;
      if (!/^[a-z]=/.test(l)) bad(`Line ${i + 1} is not of a description: ${l.slice(0, 40)}`, i + 1);
      if (l.startsWith("m=")) {
        const [kind, port, proto, ...formats] = l.slice(2).split(" ");
        if (!proto || !(+port.split("/")[0] >= 0)) bad(`Line ${i + 1} makes no sense`, i + 1);
        part = { kind, port: parseInt(port), proto, formats, lines: [] };
        all.parts.push(part);
      } else (part || all).lines.push(l);
    });
    const get = (o, k) => { const p = `a=${k}:`; const l = o.lines.find((l) => l.startsWith(p)); return l === undefined ? undefined : l.slice(p.length).trim(); };
    const every = (o, k) => { const p = `a=${k}:`; return o.lines.filter((l) => l.startsWith(p)).map((l) => l.slice(p.length).trim()); };
    const group = every(all, "group").find((g) => /^BUNDLE\b/.test(g));
    all.bundle = group ? group.split(" ").slice(1) : null;
    all.lite = all.lines.includes("a=ice-lite");
    all.parts.forEach((p, i) => {
      const both = (k) => get(p, k) ?? get(all, k);
      p.mid = get(p, "mid") ?? String(i);
      p.rejected = p.port === 0 && !p.lines.includes("a=bundle-only");
      p.direction = ["sendrecv", "sendonly", "recvonly", "inactive"].find((d) => p.lines.includes("a=" + d)) || ["sendonly", "recvonly", "inactive"].find((d) => all.lines.includes("a=" + d)) || "sendrecv";
      p.user = both("ice-ufrag"); p.word = both("ice-pwd"); p.setup = both("setup") || "actpass";
      p.print = [...every(p, "fingerprint"), ...every(all, "fingerprint")].find((f) => /^sha-256 /i.test(f));
      p.ways = every(p, "candidate").map((c) => "candidate:" + c);
      p.extras = every(p, "extmap").map((e) => { const [n, uri] = e.split(" "); return [parseInt(n), uri]; });
      const maps = every(p, "rtpmap").map((m) => { const [pt, what] = m.split(" "); return [+pt, (what || "").toLowerCase()]; });
      for (const [pt, map] of [[0, "pcmu/8000"], [8, "pcma/8000"]]) if (p.formats.includes(String(pt)) && !maps.some((m) => m[0] === pt)) maps.push([pt, map]);
      p.codecs = p.kind !== "audio" ? [] : p.formats.flatMap((f) => {
        const m = maps.find((m) => m[0] === +f), c = m && CODECS.find((c) => c.map.toLowerCase() === m[1] || c.map.toLowerCase() === m[1] + "/1" || m[1] === c.map.toLowerCase() + "/1");
        return c ? [{ ...c, pt: +f }] : [];
      });
      const ids = every(p, "msid").map((m) => m.split(" ")), old = every(p, "ssrc").map((l) => /^\d+ msid:(\S+)(?: (\S+))?/.exec(l)).filter(Boolean).map((m) => [m[1], m[2]]);
      p.msids = ids.length ? ids : old.slice(0, 1);
      p.ssrcs = [...new Set(every(p, "ssrc").map((s) => parseInt(s)))].filter((n) => n > 0);
      p.sctp = p.kind === "application" && /webrtc-datachannel/.test(p.formats.join(" ")) || get(p, "sctpmap") !== undefined;
      p.most = +(get(p, "max-message-size") ?? 65536);
    });
    return all;
  };
  // The other side's view of a direction, and what is left of two.
  const turned = { sendrecv: "sendrecv", sendonly: "recvonly", recvonly: "sendonly", inactive: "inactive" };
  const sends = (d) => d === "sendrecv" || d === "sendonly", hears = (d) => d === "sendrecv" || d === "recvonly";
  const direction = (s, r) => (s ? (r ? "sendrecv" : "sendonly") : r ? "recvonly" : "inactive");
  const both = (a, b) => direction(sends(a) && sends(b), hears(a) && hears(b));

  class RTCSessionDescription {
    constructor(o) { hide(this, { type: enums(o?.type, ["offer", "pranswer", "answer", "rollback"], "RTCSdpType"), sdp: String(o.sdp ?? "") }); }
    get type() { return this[S].type; }
    get sdp() { return this[S].sdp; }
    toJSON() { return { type: this.type, sdp: this.sdp }; }
  }
  class RTCIceCandidate {
    constructor(o) {
      if (!o || (o.sdpMid == null && o.sdpMLineIndex == null)) throw new TypeError("A candidate needs sdpMid or sdpMLineIndex");
      const c = String(o.candidate ?? ""), w = c.replace(/^a=/, "").split(/\s+/), at = (k) => { const i = w.indexOf(k, 8); return i > 0 ? w[i + 1] : null; };
      const good = w.length >= 8 && /^candidate:/.test(w[0]);
      hide(this, { candidate: c, sdpMid: o.sdpMid ?? null, sdpMLineIndex: o.sdpMLineIndex ?? null, usernameFragment: o.usernameFragment ?? at("ufrag"),
        ...(good ? { foundation: w[0].slice(10), component: w[1] === "2" ? "rtcp" : "rtp", protocol: w[2].toLowerCase(), priority: +w[3], address: w[4], port: +w[5], type: w[7], relatedAddress: at("raddr"), relatedPort: at("rport") === null ? null : +at("rport"), tcpType: at("tcptype"), url: o[S] || null } : {}) });
    }
    toJSON() { const { candidate, sdpMid, sdpMLineIndex, usernameFragment } = this[S]; return { candidate, sdpMid, sdpMLineIndex, usernameFragment }; }
  }
  for (const k of ["candidate", "sdpMid", "sdpMLineIndex", "usernameFragment", "foundation", "component", "protocol", "priority", "address", "port", "type", "relatedAddress", "relatedPort", "tcpType", "url"]) Object.defineProperty(RTCIceCandidate.prototype, k, { get() { return this[S][k] ?? null; }, enumerable: true, configurable: true });
  class RTCError extends DOMException {
    constructor(o, message = "") { super(message, "OperationError"); hide(this, o); }
    get errorDetail() { return this[S].errorDetail; }
    get sdpLineNumber() { return this[S].sdpLineNumber ?? null; }
    get sctpCauseCode() { return this[S].sctpCauseCode ?? null; }
    get receivedAlert() { return null; }
    get sentAlert() { return null; }
  }

  // ------------------------------------------------ senders, receivers, pairs
  const capabilities = (kind) => (kind === "audio" ? { codecs: CODECS.map(({ mimeType, clockRate, channels, fmtp }) => ({ mimeType, clockRate, channels, ...(fmtp ? { sdpFmtpLine: fmtp } : {}) })), headerExtensions: EXTRAS.map(([, uri]) => ({ uri })) } : kind === "video" ? { codecs: [], headerExtensions: [] } : null);
  const parameters = (t) => ({ codecs: (t[S].codecs || []).map(({ pt, mimeType, clockRate, channels, fmtp }) => ({ payloadType: pt, mimeType, clockRate, channels, ...(fmtp ? { sdpFmtpLine: fmtp } : {}) })), headerExtensions: EXTRAS.map(([id, uri]) => ({ uri, id, encrypted: false })), rtcp: { cname: t[S].pc[S].cname, reducedSize: false } });
  class RTCRtpSender {
    constructor(key, pair, track, streams) { own(key); hide(this, { pair, track, streams, ssrc: 1 + Math.floor(Math.random() * 4294967294), encodings: [{ active: true }], turn: "" }); }
    get track() { return this[S].track; }
    get transport() { return this[S].pair[S].mid === null ? null : this[S].pair[S].pc[S].dtls; }
    get dtmf() { return null; }
    static getCapabilities(kind) { return capabilities(String(kind)); }
    getParameters() { const s = this[S]; s.turn = uuid(); return { transactionId: s.turn, encodings: s.encodings.map((e) => ({ ...e })), ...parameters(s.pair) }; }
    async setParameters(p) {
      const s = this[S];
      if (!s.turn || p?.transactionId !== s.turn) fail("InvalidStateError", "getParameters has to be called first");
      if (!Array.isArray(p.encodings) || p.encodings.length !== s.encodings.length) fail("InvalidModificationError", "The number of encodings can't change");
      s.turn = "";
      s.encodings = p.encodings.map((e) => ({ ...e }));
      voices(s.pair);
    }
    async replaceTrack(track) {
      const s = this[S], p = s.pair[S];
      if (track !== null && !(track instanceof MediaStreamTrack)) throw new TypeError("replaceTrack needs a track or null");
      if (p.pc[S].closed) fail("InvalidStateError", "The connection is closed");
      if (p.stopped) fail("InvalidStateError", "The transceiver is stopped");
      s.track = track;
      voices(s.pair);
    }
    setStreams(...l) { if (this[S].pair[S].pc[S].closed) fail("InvalidStateError", "The connection is closed"); this[S].streams = l; needs(this[S].pair[S].pc); }
    getStats() { return stats(this[S].pair[S].pc, this); }
  }
  class RTCRtpReceiver {
    constructor(key, pair) { own(key); hide(this, { pair, streams: [], track: new MediaStreamTrack(S, { muted: true, label: "Voice", n: pair[S].pc[S].closed ? 0 : call("listen", pair[S].pc[S].id, pair[S].slot)[0] }) }); }
    get track() { return this[S].track; }
    get transport() { return this[S].pair[S].mid === null ? null : this[S].pair[S].pc[S].dtls; }
    get jitterBufferTarget() { return this[S].target ?? null; }
    set jitterBufferTarget(v) { this[S].target = v; }
    static getCapabilities(kind) { return capabilities(String(kind)); }
    getParameters() { return parameters(this[S].pair); }
    getContributingSources() { return []; }
    getSynchronizationSources() {
      const p = this[S].pair[S], r = p.pc[S].closed ? [] : call("received", p.pc[S].id, p.slot);
      return r.length > 9 ? [{ source: r[9], rtpTimestamp: r[10], timestamp: page.now(), ...(r[11] < 128 ? { audioLevel: r[11] === 127 ? 0 : 10 ** (-r[11] / 20) } : {}) }] : [];
    }
    getStats() { return stats(this[S].pair[S].pc, this); }
  }
  const DIRECTIONS = ["sendrecv", "sendonly", "recvonly", "inactive"];
  let slots = 0;
  class RTCRtpTransceiver {
    constructor(key, pc, o) {
      own(key);
      hide(this, { pc, mid: null, direction: "sendrecv", current: null, stopped: false, byTrack: false, slot: String(++slots), codecs: null, prefers: null, ...o });
      const s = this[S];
      s.sender = new RTCRtpSender(S, this, s.track || null, s.streams || []);
      s.receiver = new RTCRtpReceiver(S, this);
    }
    get mid() { return this[S].mid; }
    get sender() { return this[S].sender; }
    get receiver() { return this[S].receiver; }
    get currentDirection() { return this[S].stopped ? "stopped" : this[S].current; }
    get direction() { return this[S].stopped ? "stopped" : this[S].direction; }
    set direction(v) {
      const s = this[S];
      if (!DIRECTIONS.includes(String(v))) throw new TypeError(`"${v}" is no direction`);
      if (s.stopped || s.pc[S].closed) fail("InvalidStateError", "The transceiver is stopped");
      if (s.direction !== v) { s.direction = String(v); needs(s.pc); }
    }
    stop() { const s = this[S]; if (s.pc[S].closed) fail("InvalidStateError", "The connection is closed"); if (!s.stopped) { halt(this); needs(s.pc); } }
    setCodecPreferences(l) {
      const known = [...l].map((c) => CODECS.find((k) => k.mimeType.toLowerCase() === String(c.mimeType).toLowerCase()));
      if (known.includes(undefined)) fail("InvalidModificationError", "CoGgg doesn't know one of these codecs");
      this[S].prefers = known.length ? [...new Set(known)] : null;
    }
  }
  const halt = (t) => {
    const s = t[S];
    s.stopped = true; s.current = null;
    if (!s.pc[S].closed) call("hush", s.pc[S].id, s.slot, s.mid ?? "");
    end(s.receiver[S].track, true);
  };
  // Send and hear what was agreed on.
  const voices = (t) => {
    const s = t[S], p = s.pc[S];
    if (p.closed || s.stopped || s.mid === null || !p.joined || !s.codecs || !s.codecs.length) return;
    const c = s.codecs[0], tr = s.sender[S].track, on = sends(s.current) && s.sender[S].encodings[0].active !== false;
    call("voice", p.id, s.mid, s.sender[S].ssrc, (s.theirs || []).join(" "));
    call("bind", p.id, s.slot, s.mid, hears(s.current) ? s.codecs.map((c) => `${c.pt} ${c.how}`).join(";") : "");
    call("send", p.id, s.slot, s.mid, c.pt, c.how, on && tr && tr.readyState === "live" ? tr[S].n : 0);
  };

  // --------------------------------------------------------------- transports
  class RTCIceTransport extends EventTarget {
    constructor(key, pc) { super(); own(key); hide(this, pc); }
    get state() { return this[S][S].ice; }
    get gatheringState() { return this[S][S].gathering; }
    get role() { const p = this[S][S]; return p.joined ? (p.controls ? "controlling" : "controlled") : null; }
    get component() { return "rtp"; }
    getLocalCandidates() { return this[S][S].ways.map((c) => c.candidate); }
    getRemoteCandidates() { return this[S][S].theirWays.slice(); }
    getSelectedCandidatePair() { return null; }
  }
  class RTCDtlsTransport extends EventTarget {
    constructor(key, pc) { super(); own(key); hide(this, { pc, state: "new", ice: new RTCIceTransport(S, pc) }); }
    get state() { return this[S].state; }
    get iceTransport() { return this[S].ice; }
    getRemoteCertificates() { return []; }
  }
  class RTCSctpTransport extends EventTarget {
    constructor(key, pc) { super(); own(key); hide(this, { pc, state: "connecting", most: 65536 }); }
    get transport() { return this[S].pc[S].dtls; }
    get state() { return this[S].state; }
    get maxMessageSize() { return this[S].most; }
    get maxChannels() { return this[S].state === "connected" ? 1024 : null; }
  }

  // ----------------------------------------------------------- data channels
  const MessageEvent = page.MessageEvent;
  const RTCDataChannelEvent = eventOf("RTCDataChannelEvent", { channel: null });
  const RTCErrorEvent = eventOf("RTCErrorEvent", { error: null });
  const MOST_WAITING = 32 << 20;
  class RTCDataChannel extends EventTarget {
    constructor(key, pc, o) { super(); own(key); hide(this, { pc, state: "connecting", waiting: 0, low: 0, binary: "arraybuffer", id: null, ...o }); }
    get label() { return this[S].label; }
    get protocol() { return this[S].protocol; }
    get ordered() { return this[S].ordered; }
    get maxPacketLifeTime() { return this[S].long; }
    get maxRetransmits() { return this[S].often; }
    get negotiated() { return this[S].negotiated; }
    get id() { return this[S].id; }
    get readyState() { return this[S].state; }
    get bufferedAmount() { return this[S].waiting; }
    get bufferedAmountLowThreshold() { return this[S].low; }
    set bufferedAmountLowThreshold(v) { this[S].low = Math.max(0, Math.trunc(+v) || 0); }
    get binaryType() { return this[S].binary; }
    set binaryType(v) { if (v === "blob" || v === "arraybuffer") this[S].binary = v; }
    send(d) {
      const s = this[S];
      if (!arguments.length) throw new TypeError("send needs something to send");
      if (s.state !== "open") fail("InvalidStateError", "The channel is not open");
      if (d instanceof Blob) { const b = d; s.blobs = (s.blobs || Promise.resolve()).then(() => b.arrayBuffer()).then((a) => { if (s.state === "open") this.send(a); }, reportError); return; }
      let bytes, n;
      if (d instanceof ArrayBuffer) bytes = new Uint8Array(d.slice(0));
      else if (ArrayBuffer.isView(d)) bytes = new Uint8Array(d.buffer.slice(d.byteOffset, d.byteOffset + d.byteLength));
      else { bytes = String(d); n = new page.TextEncoder().encode(bytes).length; }
      n ??= bytes.length;
      if (n > s.pc[S].sctp[S].most) throw new TypeError("The message is too large");
      if (s.waiting + n > MOST_WAITING) fail("OperationError", "Too much waits to be sent");
      s.waiting += n;
      call("say", s.pc[S].id, s.number, bytes);
    }
    close() {
      const s = this[S];
      if (s.state === "closing" || s.state === "closed") return;
      s.state = "closing";
      if (!s.pc[S].closed) call("shut", s.pc[S].id, s.number);
      if (!s.pc[S].joined) later(() => shut(this));
    }
  }
  const shut = (c, error) => {
    const s = c[S];
    if (s.state === "closed") return;
    if (s.state === "open") { s.state = "closing"; if (error) rise(c, new RTCErrorEvent("error", { error })); rise(c, new Event("closing")); }
    s.state = "closed";
    s.pc[S].channels.delete(s.number);
    if (error && s.state !== "closed") rise(c, new RTCErrorEvent("error", { error }));
    rise(c, new Event("close"));
  };

  // ----------------------------------------------------------- the connection
  const RTCPeerConnectionIceEvent = eventOf("RTCPeerConnectionIceEvent", { candidate: null, url: null });
  const RTCPeerConnectionIceErrorEvent = eventOf("RTCPeerConnectionIceErrorEvent", { address: null, port: null, url: "", errorCode: 0, errorText: "" });
  const RTCTrackEvent = eventOf("RTCTrackEvent", { receiver: null, track: null, streams: [], transceiver: null });
  const MediaStreamEvent = eventOf("MediaStreamEvent", { stream: null });
  const ICE = ["new", "checking", "connected", "completed", "disconnected", "failed", "closed"];
  const helpers = (c) => {
    const out = [];
    for (const s of c.iceServers || []) {
      const urls = [].concat(s?.urls ?? s?.url ?? []);
      if (!urls.length) throw new TypeError("A server needs its urls");
      for (const u of urls.map(String)) {
        if (!/^(stun|turn)s?:[^/?#]/i.test(u)) fail("SyntaxError", `"${u}" is no address of a STUN or TURN server`);
        if (/^turn/i.test(u) && (s.username === undefined || s.credential === undefined)) fail("InvalidAccessError", "A TURN server needs username and credential");
        out.push(u, String(s.username ?? ""), String(s.credential ?? ""));
      }
    }
    return out;
  };
  const setup = (c) => {
    c = { ...(c || {}) };
    c.iceServers = [...(c.iceServers || [])];
    c.bundlePolicy = enums(c.bundlePolicy ?? "balanced", ["balanced", "max-compat", "max-bundle"], "RTCBundlePolicy");
    c.iceTransportPolicy = enums(c.iceTransportPolicy ?? "all", ["all", "relay"], "RTCIceTransportPolicy");
    c.rtcpMuxPolicy = enums(c.rtcpMuxPolicy ?? "require", ["require", "negotiate"], "RTCRtcpMuxPolicy");
    c.iceCandidatePoolSize ??= 0;
    c.certificates ??= [];
    return c;
  };
  class RTCPeerConnection extends EventTarget {
    constructor(c) {
      super();
      const config = setup(c), more = helpers(config), id = nat.unique();
      hide(this, {
        id, config, closed: false, signaling: "stable", ice: "new", gathering: "new", connection: "new", ready: false, joined: false, controls: false, over: false,
        pairs: [], channels: new Map(), numbers: 0, sctp: null, cname: uuid().slice(0, 16), session: String(Math.floor(Math.random() * 9e15)), version: 1,
        // Descriptions: this side's and the other's, agreed on and not yet.
        held: [], their: null, mine: null, theirs: null, myNew: null, theirNew: null, lines: [], ways: [], theirWays: [], allWays: false,
        names: null, named: [], restart: false, chain: Promise.resolve(), busy: 0, asked: false, needed: false, counts: new Map(), asks: 0, streams: new Map(), dtls: null,
      });
      this[S].dtls = new RTCDtlsTransport(S, this);
      background.set(id, (kind, ...a) => news(this, kind, a));
      call("open", id, config.iceTransportPolicy === "relay", ...more);
    }
    get signalingState() { return this[S].closed ? "closed" : this[S].signaling; }
    get iceConnectionState() { return this[S].ice; }
    get iceGatheringState() { return this[S].gathering; }
    get connectionState() { return this[S].connection; }
    get canTrickleIceCandidates() { const t = this[S].theirNew || this[S].theirs; return t ? /a=ice-options:.*trickle/.test(t.sdp) : null; }
    get currentLocalDescription() { return shown(this, this[S].mine); }
    get currentRemoteDescription() { return shown(null, this[S].theirs); }
    get pendingLocalDescription() { return shown(this, this[S].myNew); }
    get pendingRemoteDescription() { return shown(null, this[S].theirNew); }
    get localDescription() { return this.pendingLocalDescription || this.currentLocalDescription; }
    get remoteDescription() { return this.pendingRemoteDescription || this.currentRemoteDescription; }
    get sctp() { return this[S].sctp && this[S].sctp[S].agreed ? this[S].sctp : null; }
    getConfiguration() { const c = this[S].config; return { ...c, iceServers: c.iceServers.map((s) => ({ ...s })) }; }
    setConfiguration(c) {
      const s = this[S], n = setup(c);
      if (s.closed) fail("InvalidStateError", "The connection is closed");
      if (n.bundlePolicy !== s.config.bundlePolicy || n.rtcpMuxPolicy !== s.config.rtcpMuxPolicy) fail("InvalidModificationError", "The policies can't change");
      const more = helpers(n);
      s.config = n;
      if (s.gathering === "new") call("open", s.id, n.iceTransportPolicy === "relay", ...more);
    }

    // ---- what is offered
    createOffer(a, b, c) {
      if (typeof a === "function") return legacy(this.createOffer(c), a, b);
      const o = a || {};
      return chained(this, async () => {
        const s = this[S];
        if (s.signaling !== "stable" && s.signaling !== "have-local-offer") fail("InvalidStateError", `There can be no offer in the state ${s.signaling}`);
        for (const t of o.offerToReceiveAudio === true ? [0] : []) if (!s.pairs.some((p) => !p[S].stopped && hears(p[S].direction))) { const p = s.pairs.find((p) => !p[S].stopped); if (p) p[S].direction = "sendrecv"; else s.pairs.push(new RTCRtpTransceiver(S, this, { direction: "recvonly" })); }
        if (o.offerToReceiveAudio === false) for (const p of s.pairs) if (hears(p[S].direction)) p[S].direction = direction(sends(p[S].direction), false);
        if (o.iceRestart) s.restart = true;
        await names(this);
        return { type: "offer", sdp: offer(this) };
      });
    }
    createAnswer(a, b) {
      if (typeof a === "function") return legacy(this.createAnswer(), a, b);
      return chained(this, async () => {
        const s = this[S];
        if (s.signaling !== "have-remote-offer" && s.signaling !== "have-local-pranswer") fail("InvalidStateError", `There can be no answer in the state ${s.signaling}`);
        await names(this);
        return { type: "answer", sdp: answer(this) };
      });
    }
    setLocalDescription(d, ok, no) {
      if (typeof ok === "function") return legacy(this.setLocalDescription(d), ok, no);
      return chained(this, async () => {
        const s = this[S];
        let type = d?.type, sdp = d?.sdp;
        if (type === undefined) type = ["stable", "have-local-offer", "have-remote-pranswer"].includes(s.signaling) ? "offer" : "answer";
        enums(type, ["offer", "pranswer", "answer", "rollback"], "RTCSdpType");
        if (type === "rollback") return rollback(this);
        const fits = type === "offer" ? ["stable", "have-local-offer"] : ["have-remote-offer", "have-local-pranswer"];
        if (!fits.includes(s.signaling)) fail("InvalidStateError", `A local ${type} doesn't fit the state ${s.signaling}`);
        await names(this);
        if (!sdp) sdp = type === "offer" ? offer(this) : answer(this);
        const read_ = read(sdp), desc = { type, sdp: String(sdp), read: read_ };
        if (type === "offer") {
          save(this);
          s.myNew = desc;
          place(this, read_);
          become(this, "have-local-offer");
        } else {
          s.myNew = desc;
          if (type === "answer") agree(this); else become(this, "have-local-pranswer");
        }
        if (s.gathering === "new" || s.look) { s.look = false; s.allWays = false; gather(this); }
      });
    }
    setRemoteDescription(d, ok, no) {
      if (typeof ok === "function") return legacy(this.setRemoteDescription(d), ok, no);
      return chained(this, async () => {
        const s = this[S];
        const type = enums(d?.type, ["offer", "pranswer", "answer", "rollback"], "RTCSdpType");
        if (type === "rollback") return rollback(this);
        // Both offered at once: this side gives way.
        if (type === "offer" && s.signaling === "have-local-offer") rollback(this);
        const fits = type === "offer" ? ["stable", "have-remote-offer"] : ["have-local-offer", "have-remote-pranswer"];
        if (!fits.includes(s.signaling)) fail("InvalidStateError", `A remote ${type} doesn't fit the state ${s.signaling}`);
        const read_ = read(d.sdp), desc = { type, sdp: String(d.sdp), read: read_ };
        const used = read_.parts.find((p) => !p.rejected && (p.kind === "audio" || p.sctp));
        if (used && (!used.user || !used.word)) fail("OperationError", "The description has no ice-ufrag or ice-pwd");
        if (used && !(/^[\w+/=-]{4,256}$/.test(used.user) && /^[\w+/=-]{22,256}$/.test(used.word))) fail("OperationError", "The description's ice-ufrag or ice-pwd is wrong");
        if (used && !used.print) fail("OperationError", "The description has no fingerprint CoGgg can check (sha-256)");
        const said = [];
        if (type === "offer") {
          save(this);
          if (s.joined && used && used.user !== s.their.user) s.restart = true;
          s.theirNew = desc;
          welcome(this, read_, said);
          become(this, "have-remote-offer");
        } else {
          if (read_.parts.length !== s.lines.length) fail("InvalidAccessError", "The answer has another number of parts than the offer");
          s.theirNew = desc;
          heardOf(this, read_, said);
          if (type === "answer") agree(this); else become(this, "have-remote-pranswer");
        }
        for (const p of read_.parts) for (const w of p.ways) theirWay(this, w);
        for (const f of said) f();
      });
    }
    addIceCandidate(c, ok, no) {
      if (typeof ok === "function") return legacy(this.addIceCandidate(c), ok, no);
      return chained(this, async () => {
        const s = this[S];
        if (!c || !c.candidate) return;
        if (c.sdpMid == null && c.sdpMLineIndex == null) throw new TypeError("A candidate needs sdpMid or sdpMLineIndex");
        const t = s.theirNew || s.theirs;
        if (!t) fail("InvalidStateError", "The other side's description isn't known yet");
        const part = c.sdpMid != null ? t.read.parts.find((p) => p.mid === String(c.sdpMid)) : t.read.parts[c.sdpMLineIndex];
        if (!part) fail("OperationError", "The candidate is for no part of the description");
        if (!/^(a=)?candidate:/.test(c.candidate)) fail("OperationError", "That is no candidate");
        if (c.usernameFragment != null && part.user && c.usernameFragment !== part.user) return;
        theirWay(this, String(c.candidate));
      });
    }
    restartIce() { const s = this[S]; if (s.closed) return; s.restart = true; needs(this); }

    // ---- voices
    getSenders() { return this[S].pairs.filter((p) => !p[S].stopped).map((p) => p.sender); }
    getReceivers() { return this[S].pairs.filter((p) => !p[S].stopped).map((p) => p.receiver); }
    getTransceivers() { return this[S].pairs.filter((p) => !p[S].gone); }
    addTrack(track, ...streams) {
      const s = this[S];
      if (!(track instanceof MediaStreamTrack)) throw new TypeError("addTrack needs a track");
      if (s.closed) fail("InvalidStateError", "The connection is closed");
      if (s.pairs.some((p) => !p[S].stopped && p.sender.track === track)) fail("InvalidAccessError", "The track is sent already");
      let p = s.pairs.find((p) => !p[S].stopped && !p.sender.track && !p[S].sent);
      if (p) {
        p.sender[S].track = track; p.sender[S].streams = streams;
        p[S].direction = direction(true, hears(p[S].direction));
      } else s.pairs.push((p = new RTCRtpTransceiver(S, this, { track, streams, byTrack: true })));
      needs(this);
      return p.sender;
    }
    removeTrack(sender) {
      const s = this[S];
      if (!(sender instanceof RTCRtpSender)) throw new TypeError("removeTrack needs a sender");
      if (s.closed) fail("InvalidStateError", "The connection is closed");
      const p = sender[S].pair;
      if (p[S].pc !== this) fail("InvalidAccessError", "The sender is of another connection");
      if (p[S].stopped || !sender.track) return;
      sender[S].track = null;
      if (sends(p[S].direction)) p[S].direction = direction(false, hears(p[S].direction));
      voices(p);
      needs(this);
    }
    addTransceiver(what, o = {}) {
      const s = this[S], track = what instanceof MediaStreamTrack ? what : null;
      if (!track && what !== "audio" && what !== "video") throw new TypeError("addTransceiver needs a track, \"audio\" or \"video\"");
      if (s.closed) fail("InvalidStateError", "The connection is closed");
      if (what === "video") fail("NotSupportedError", "CoGgg has no video calls yet");
      const d = enums(o.direction ?? "sendrecv", DIRECTIONS, "direction");
      const p = new RTCRtpTransceiver(S, this, { track, streams: [...(o.streams || [])], direction: d });
      s.pairs.push(p);
      needs(this);
      return p;
    }
    addStream(st) { for (const t of st.getTracks()) this.addTrack(t, st); }
    removeStream(st) { for (const x of this.getSenders()) if (x[S].streams.includes(st)) this.removeTrack(x); }
    getLocalStreams() { return [...new Set(this.getSenders().flatMap((x) => (x.track ? x[S].streams : [])))]; }
    getRemoteStreams() { return [...new Set(this.getReceivers().flatMap((x) => x[S].streams))]; }

    // ---- messages
    createDataChannel(label, o = {}) {
      const s = this[S];
      if (!arguments.length) throw new TypeError("createDataChannel needs a label");
      if (s.closed) fail("InvalidStateError", "The connection is closed");
      const small = (k) => { if (o[k] == null) return null; const n = Math.trunc(+o[k]); if (!(n >= 0 && n <= 65535)) throw new TypeError(`${k} must be from 0 to 65535`); return n; };
      const long = small("maxPacketLifeTime"), often = small("maxRetransmits"), id = small("id"), negotiated = !!o.negotiated;
      if (long !== null && often !== null) throw new TypeError("Only one of maxPacketLifeTime and maxRetransmits can be given");
      if (negotiated && id === null) throw new TypeError("A negotiated channel needs its id");
      if (id === 65535) throw new TypeError("65535 is no id");
      label = String(label);
      if (new page.TextEncoder().encode(label).length > 65535) throw new TypeError("The label is too long");
      if (negotiated && [...s.channels.values()].some((c) => c[S].id === id)) fail("OperationError", "The id is taken");
      const number = ++s.numbers, c = new RTCDataChannel(S, this, { number, label, protocol: String(o.protocol ?? ""), ordered: o.ordered !== false, long, often, negotiated, id: negotiated ? id : null });
      s.channels.set(number, c);
      call("channel", s.id, number, label, c.protocol, c.ordered, long ?? -1, often ?? -1, negotiated ? id : -1);
      const first = !s.sctp;
      s.sctp ??= new RTCSctpTransport(S, this);
      if (first) needs(this);
      return c;
    }
    getStats(what = null) {
      if (what === null) return stats(this, null);
      const x = this[S].pairs.map((p) => [p.sender, p.receiver]).flat().filter((x) => x.track === what);
      return x.length === 1 ? stats(this, x[0]) : Promise.reject(new DOMException("The track is of no sender or receiver", "InvalidAccessError"));
    }
    close() {
      const s = this[S];
      if (s.closed) return;
      s.closed = true;
      s.ice = s.connection = "closed";
      s.dtls[S].state = "closed";
      if (s.sctp) s.sctp[S].state = "closed";
      for (const p of s.pairs) { p[S].stopped = true; end(p.receiver.track); }
      for (const c of s.channels.values()) c[S].state = "closed";
      s.channels.clear();
      for (const f of s.counts.values()) f(new Map());
      call("close", s.id);
      background.delete(s.id);
    }
  }

  // Old scripts give functions instead of waiting for promises.
  const legacy = (p, ok, no) => p.then((v) => { ok(v); }, (e) => { if (typeof no === "function") no(e); });
  // One after the other. Nothing comes of them once it is closed.
  const chained = (pc, f) => {
    const s = pc[S];
    if (s.closed) return Promise.reject(new DOMException("The connection is closed", "InvalidStateError"));
    s.busy++;
    const p = s.chain.then(() => (s.closed ? new Promise(() => {}) : f()));
    const after = () => { if (--s.busy === 0 && s.needed) needs(pc); };
    s.chain = p.then(after, after);
    return p.then((v) => (s.closed ? new Promise(() => {}) : v));
  };
  const become = (pc, state) => { const s = pc[S]; if (s.signaling === state) return; s.signaling = state; rise(pc, new Event("signalingstatechange")); };
  const shown = (pc, d) => {
    if (!d) return null;
    let { sdp } = d;
    if (pc) {
      // The ways found so far belong to the first part that is used. That
      // there are no more isn't said: some give up too soon then, since they
      // can't look up a name that hides an address.
      const s = pc[S], l = s.ways.filter((w) => sdp.includes(`a=ice-ufrag:${w.user}\r\n`)).map((w) => `a=${w.candidate.candidate}\r\n`).join("");
      const i = d.read.parts.findIndex((p) => !p.rejected);
      if (l && i >= 0) {
        const parts = sdp.split(/(?=^m=)/m);
        parts[i + 1] = parts[i + 1].replace(/(\r\n)?$/, "\r\n") + l;
        sdp = parts.join("");
      }
    }
    return new RTCSessionDescription({ type: d.type, sdp });
  };
  // Names for this side, new ones if both begin to look for a way again.
  const names = async (pc) => {
    const s = pc[S];
    if (s.restart && s.names && s.gathering !== "new") { s.names = null; s.look = true; call("rename", s.id); }
    s.restart = false;
    if (!s.names && !s.over) await new Promise((ok) => s.named.push(ok));
    if (!s.names) fail("OperationError", "The connection is over");
  };
  const gather = (pc) => {
    const s = pc[S];
    s.gathering = "gathering";
    s.ways = s.ways.filter((w) => w.user === s.names.user);
    later(() => { if (!s.closed && s.gathering === "gathering") rise(pc, new Event("icegatheringstatechange")); });
    call("look", s.id);
  };
  const theirWay = (pc, way) => {
    const s = pc[S];
    s.theirWays.push(new RTCIceCandidate({ candidate: way, sdpMid: "0" }));
    // Ways for new names are of use only once both sides have them.
    if (s.joined && s.theirNew && s.theirNew.read.parts.some((p) => !p.rejected && p.user && p.user !== s.their.user)) s.held.push(way);
    else call("try", s.id, way);
  };

  // ---- writing descriptions
  const head = (pc, mids) => {
    const s = pc[S];
    return `v=0\r\no=- ${s.session} ${s.version++} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n${mids.length ? `a=group:BUNDLE ${mids.join(" ")}\r\n` : ""}a=msid-semantic: WMS\r\n`;
  };
  const transport = (s, role) => `c=IN IP4 0.0.0.0\r\na=ice-ufrag:${s.names.user}\r\na=ice-pwd:${s.names.word}\r\na=ice-options:trickle\r\na=fingerprint:${s.names.print}\r\na=setup:${role}\r\n`;
  const voice = (s, p, mid, role, dir, codecs, extras) => {
    const x = p[S].sender[S];
    let o = `m=audio 9 UDP/TLS/RTP/SAVPF ${codecs.map((c) => c.pt).join(" ")}\r\n${transport(s, role)}a=mid:${mid}\r\n`;
    o += extras.map(([n, uri]) => `a=extmap:${n} ${uri}\r\n`).join("") + `a=${dir}\r\n`;
    if (sends(dir)) {
      const id = x.track ? x.track.id : uuid(), l = x.streams.length ? x.streams.map((t) => t.id) : ["-"];
      o += l.map((t) => `a=msid:${t} ${id}\r\n`).join("");
      p[S].sent = true;
      o += `a=ssrc:${x.ssrc} cname:${s.cname}\r\na=ssrc:${x.ssrc} msid:${l[0]} ${id}\r\n`;
    }
    o += "a=rtcp-mux\r\n";
    for (const c of codecs) o += `a=rtpmap:${c.pt} ${c.map}\r\n${c.fmtp ? `a=fmtp:${c.pt} ${c.fmtp}\r\n` : ""}`;
    return o;
  };
  const channelPart = (s, mid, role) => `m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n${transport(s, role)}a=mid:${mid}\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n`;
  const refused = (p) => `m=${p.kind} 0 ${p.proto} ${p.formats.join(" ") || "0"}\r\nc=IN IP4 0.0.0.0\r\na=mid:${p.mid}\r\na=inactive\r\n`;
  const offer = (pc) => {
    const s = pc[S], out = [], mids = [], used = new Set(s.lines.map((l) => l.mid));
    let n = 0;
    const next = () => { while (used.has(String(n))) n++; used.add(String(n)); return String(n); };
    // The side that has agreed on keys keeps its part in that.
    for (const l of s.lines) {
      if (l.pair && !l.pair[S].stopped) { mids.push(l.mid); out.push(voice(s, l.pair, l.mid, "actpass", l.pair[S].direction, l.pair[S].codecs || l.pair[S].prefers || CODECS, l.extras || EXTRAS)); }
      else if (l.sctp) { mids.push(l.mid); out.push(channelPart(s, l.mid, "actpass")); }
      else out.push(refused(l));
    }
    for (const p of s.pairs) if (p[S].mid === null && !p[S].stopped) { const mid = next(); mids.push(mid); out.push(voice(s, p, mid, "actpass", p[S].direction, p[S].prefers || CODECS, EXTRAS)); }
    if (s.sctp && !s.lines.some((l) => l.sctp)) { const mid = next(); mids.push(mid); out.push(channelPart(s, mid, "actpass")); }
    return head(pc, mids) + out.join("");
  };
  const answer = (pc) => {
    const s = pc[S], t = s.theirNew.read, mids = [], out = [];
    let first = true;
    for (const p of t.parts) {
      const l = s.lines.find((l) => l.mid === p.mid);
      const joins = !p.rejected && (t.bundle ? t.bundle.includes(p.mid) : first) && (p.kind === "audio" ? l?.pair && !l.pair[S].stopped && p.codecs.length : p.sctp);
      if (!joins) { out.push(refused(p)); continue; }
      first = false;
      mids.push(p.mid);
      const role = s.joined ? (s.first ? "active" : "passive") : p.setup === "active" ? "passive" : "active";
      if (p.sctp) { out.push(channelPart(s, p.mid, role)); continue; }
      const { prefers } = l.pair[S], codecs = prefers ? prefers.map((c) => p.codecs.find((k) => k.how === c.how)).filter(Boolean) : p.codecs;
      const extras = p.extras.filter(([, uri]) => EXTRAS.some((e) => e[1] === uri));
      out.push(voice(s, l.pair, p.mid, role, both(l.pair[S].direction, turned[p.direction]), codecs.length ? codecs : p.codecs, extras));
    }
    return head(pc, mids) + out.join("");
  };

  // ---- agreeing
  // As it was before an offer that comes to nothing.
  const save = (pc) => { const s = pc[S]; if (s.signaling === "stable") s.before = { lines: s.lines.slice(), pairs: s.pairs.map((p) => [p, p[S].mid]), sctp: s.sctp }; };
  const rollback = (pc) => {
    const s = pc[S];
    if (s.signaling === "stable" || !s.before) fail("InvalidStateError", "There is nothing to take back");
    const known = new Map(s.before.pairs);
    s.lines = s.before.lines;
    for (const p of s.pairs.slice()) {
      if (known.has(p)) p[S].mid = known.get(p);
      else { p[S].mid = null; if (p[S].fromAfar && !p.sender.track) { halt(p); s.pairs.splice(s.pairs.indexOf(p), 1); } }
    }
    s.myNew = s.theirNew = null;
    become(pc, "stable");
  };
  // This side's offer: which part is which.
  const place = (pc, t) => {
    const s = pc[S], free = s.pairs.filter((p) => p[S].mid === null && !p[S].stopped);
    s.lines = t.parts.map((p, i) => {
      const old = s.lines[i];
      if (old && old.mid === p.mid) return old;
      const l = { mid: p.mid, kind: p.kind, proto: p.proto, formats: p.formats, sctp: p.sctp, pair: null };
      if (p.kind === "audio") { l.pair = free.shift() || null; if (l.pair) l.pair[S].mid = p.mid; }
      return l;
    });
  };
  // The other side's offer: voices that are new get a pair here.
  const welcome = (pc, t, said) => {
    const s = pc[S];
    s.lines = t.parts.map((p, i) => {
      let l = s.lines[i];
      if (!l || l.mid !== p.mid) {
        l = { mid: p.mid, kind: p.kind, proto: p.proto, formats: p.formats, sctp: p.sctp, pair: null, extras: p.extras };
        if (p.kind === "audio" && !p.rejected) {
          l.pair = s.pairs.find((x) => x[S].mid === null && !x[S].stopped && x[S].byTrack && sends(turned[p.direction] === "recvonly" ? "sendrecv" : p.direction === "inactive" ? "inactive" : "sendrecv")) || null;
          if (!l.pair) { l.pair = new RTCRtpTransceiver(S, pc, { direction: "recvonly", fromAfar: true }); s.pairs.push(l.pair); }
          l.pair[S].mid = p.mid;
        }
      }
      if (l.pair) { if (p.rejected) { if (!l.pair[S].stopped) halt(l.pair); } else tracksOf(pc, l.pair, p, said); }
      return l;
    });
    if (t.parts.some((p) => p.sctp && !p.rejected)) s.sctp ??= new RTCSctpTransport(S, pc);
  };
  const heardOf = (pc, t, said) => {
    t.parts.forEach((p, i) => {
      const l = pc[S].lines[i];
      if (!l.pair) return;
      if (p.rejected) { if (!l.pair[S].stopped) halt(l.pair); return; }
      l.pair[S].codecs = p.codecs;
      tracksOf(pc, l.pair, p, said);
    });
  };
  // Whether there is a voice from there now, and in which streams.
  const tracksOf = (pc, pair, p, said) => {
    const s = pc[S], r = pair.receiver[S], comes = sends(p.direction), was = r.comes;
    pair[S].theirs = p.ssrcs;
    const l = comes ? p.msids.map((m) => m[0]).filter((id) => id && id !== "-") : [];
    const streams = l.map((id) => { let st = s.streams.get(id); if (!st) { st = new MediaStream(); st[S].id = id; s.streams.set(id, st); said.push(() => rise(pc, new MediaStreamEvent("addstream", { stream: st }))); } return st; });
    for (const st of r.streams) if (!streams.includes(st) && st[S].tracks.has(r.track)) { take(st, r.track); said.push(() => { rise(st, new MediaStreamTrackEvent("removetrack", { track: r.track })); settle(st); }); }
    for (const st of streams) if (!st[S].tracks.has(r.track)) { const old = st[S].tracks.size > 0 || r.streams.includes(st); put(st, r.track); said.push(() => { if (old) rise(st, new MediaStreamTrackEvent("addtrack", { track: r.track })); settle(st); }); }
    r.streams = streams;
    r.comes = comes;
    if (comes && !was) said.push(() => rise(pc, new RTCTrackEvent("track", { receiver: pair.receiver, track: r.track, streams, transceiver: pair })));
    if (!comes && was) said.push(() => mute(r.track, true));
  };
  // Both descriptions are there.
  const agree = (pc) => {
    const s = pc[S], offered = s.myNew.type === "offer";
    s.mine = s.myNew; s.theirs = s.theirNew;
    s.myNew = s.theirNew = s.before = null;
    const m = s.mine.read, t = s.theirs.read, ok = (i) => !m.parts[i].rejected && !t.parts[i].rejected;
    t.parts.forEach((p, i) => {
      const l = s.lines[i], x = l.pair && l.pair[S];
      if (!x) return;
      if (!ok(i)) { if (!x.stopped) halt(l.pair); l.pair = null; x.gone = true; return; }
      // The first that both know, as the answer has it.
      x.codecs = offered ? p.codecs : m.parts[i].codecs;
      x.current = both(m.parts[i].direction, turned[p.direction]);
      l.extras = (offered ? p : m.parts[i]).extras;
      if (!hears(x.current)) x.receiver[S].comes = false;
    });
    s.pairs = s.pairs.filter((p) => !p[S].gone);
    const i = t.parts.findIndex((p, i) => ok(i)), used = t.parts[i];
    const messages = t.parts.some((p, i) => p.sctp && ok(i));
    if (messages) { s.sctp ??= new RTCSctpTransport(S, pc); s.sctp[S].agreed = true; const most = t.parts.find((p, i) => p.sctp && ok(i)).most; s.sctp[S].most = most === 0 ? 65536 : Math.min(most, 65536); }
    if (used) {
      const { user, word, print } = used;
      if (!s.joined) {
        s.joined = true;
        s.controls = offered || t.lite;
        // Who begins to agree on keys.
        s.first = offered ? used.setup !== "active" : m.parts[i].setup === "active";
        const all = new Map(), extras = new Map();
        t.parts.forEach((p, i) => { if (ok(i) && p.kind === "audio") { for (const c of offered ? p.codecs : m.parts[i].codecs) all.set(c.pt, c.how); for (const [n, uri] of (offered ? p : m.parts[i]).extras) extras.set(n, uri.split(":").slice(-2).join(":").replace(/^rtp-hdrext:/, "")); } });
        // Voices may come later that weren't thought of yet.
        for (const c of CODECS) if (!all.has(c.pt)) all.set(c.pt, c.how);
        for (let n = 96; n < 128; n++) if (!all.has(n)) all.set(n, "opus");
        const list = (m) => [...m].map((e) => e.join(" ")).join(";");
        call("connect", s.id, s.controls, s.first, user, word, print, messages, list(all), list(extras));
        if (s.ice === "new") to(pc, 1);
      } else {
        if (user !== s.their.user || word !== s.their.word) call("again", s.id, user, word);
        if (messages) call("connect", s.id, s.controls, s.first, user, word, print, true, "", "");
      }
      s.their = { user, word };
      s.held.splice(0).forEach((w) => call("try", s.id, w));
      for (const p of s.pairs) voices(p);
    }
    become(pc, "stable");
    s.needed = false;
    needs(pc);
  };

  // ---- whether it has to be agreed on again
  const wanting = (pc) => {
    const s = pc[S];
    if (s.restart) return true;
    if (s.sctp && !s.lines.some((l) => l.sctp && s.mine && !s.mine.read.parts.find((p) => p.mid === l.mid)?.rejected)) return true;
    return s.pairs.some((p) => {
      const x = p[S];
      if (x.stopped) return x.mid !== null && s.lines.some((l) => l.pair === p);
      if (x.mid === null || !s.mine) return true;
      const m = s.mine.read.parts.find((l) => l.mid === x.mid), t = s.theirs && s.theirs.read.parts.find((l) => l.mid === x.mid);
      if (!m) return true;
      if (s.mine.type === "offer") return m.direction !== x.direction && turned[t?.direction] !== x.direction;
      return m.direction !== both(x.direction, turned[t?.direction || "inactive"]);
    });
  };
  const needs = (pc) => {
    const s = pc[S];
    if (s.closed || s.asked) return;
    s.asked = true;
    later(() => {
      s.asked = false;
      if (s.closed) return;
      if (s.busy) { s.needed = true; return; }
      if (s.signaling !== "stable") return;
      s.needed = false;
      if (wanting(pc)) rise(pc, new Event("negotiationneeded"));
    });
  };

  // ---- what happens
  const to = (pc, n) => {
    const s = pc[S], ice = ICE[n], old = s.ice;
    if (ice === old) return;
    s.ice = ice;
    rise(pc, new Event("iceconnectionstatechange"));
    rise(s.dtls.iceTransport, new Event("statechange"));
    whole(pc);
    for (const p of s.pairs) if (p.receiver[S].comes && (ice === "disconnected" || ice === "failed")) mute(p.receiver.track, true);
  };
  const whole = (pc) => {
    const s = pc[S], { ice } = s;
    if (s.closed) return;
    const now = ice === "failed" || ice === "disconnected" || ice === "new" ? ice : (ice === "connected" || ice === "completed") && s.ready ? "connected" : "connecting";
    if (now !== s.connection) { s.connection = now; rise(pc, new Event("connectionstatechange")); }
  };
  const keys = (pc, state) => { const d = pc[S].dtls; if (d[S].state !== state) { d[S].state = state; rise(d, new Event("statechange")); } };
  const news = (pc, kind, a) => {
    const s = pc[S];
    if (kind === "names") {
      const [user, word, print] = a;
      s.names = { user, word, print };
      s.named.splice(0).forEach((f) => f());
    } else if (kind === "way") {
      const [way, url] = a, user = / ufrag (\S+)/.exec(way)?.[1];
      if (!s.names || user !== s.names.user) return;
      const t = (s.myNew || s.mine)?.read.parts, i = t ? t.findIndex((p) => !p.rejected) : -1;
      const candidate = new RTCIceCandidate({ candidate: way, sdpMid: t?.[i]?.mid ?? "0", sdpMLineIndex: Math.max(i, 0), usernameFragment: user, [S]: url });
      s.ways.push({ user, candidate });
      rise(pc, new RTCPeerConnectionIceEvent("icecandidate", { candidate, url: url || null }));
    } else if (kind === "ways") {
      s.allWays = true;
      s.gathering = "complete";
      rise(pc, new Event("icegatheringstatechange"));
      if (!s.closed) rise(pc, new RTCPeerConnectionIceEvent("icecandidate", { candidate: null }));
    } else if (kind === "state") {
      if (!s.over) to(pc, a[0]);
      if (a[0] === 2 || a[0] === 3) { if (!s.ready) keys(pc, "connecting"); else for (const p of s.pairs) if (p.receiver[S].comes) mute(p.receiver.track, false); }
    } else if (kind === "ready") {
      s.ready = true;
      keys(pc, "connected");
      if (s.sctp) { s.sctp[S].state = "connected"; rise(s.sctp, new Event("statechange")); }
      whole(pc);
      for (const p of s.pairs) if (p.receiver[S].comes) mute(p.receiver.track, false);
    } else if (kind === "channel") {
      const [number, label, protocol, ordered, long, often, id] = a;
      const c = new RTCDataChannel(S, pc, { number, label, protocol, ordered, long: long ?? null, often: often ?? null, negotiated: false, id, state: "open" });
      s.channels.set(number, c);
      rise(pc, new RTCDataChannelEvent("datachannel", { channel: c }));
      later(() => { if (c[S].state === "open") rise(c, new Event("open")); });
      // Nothing is heard before that.
      c[S].early = [];
      later(() => { const l = c[S].early; c[S].early = null; l.forEach((d) => heardOn(c, d)); });
    } else if (kind === "open") {
      const c = s.channels.get(a[0]);
      if (c && c[S].state === "connecting") { c[S].state = "open"; c[S].id = a[1]; rise(c, new Event("open")); }
    } else if (kind === "message") {
      const c = s.channels.get(a[0]);
      if (!c) return;
      if (c[S].early) c[S].early.push(a[1]); else heardOn(c, a[1]);
    } else if (kind === "sent") {
      const c = s.channels.get(a[0]);
      if (!c) return;
      const x = c[S], before = x.waiting;
      x.waiting = Math.max(0, before - a[1]);
      if (before > x.low && x.waiting <= x.low) rise(c, new Event("bufferedamountlow"));
    } else if (kind === "shut") {
      const c = s.channels.get(a[0]);
      if (c) shut(c);
    } else if (kind === "over" || kind === "failed") {
      s.over = true;
      // Nothing more is told.
      for (const f of s.counts.values()) f(new Map());
      s.counts.clear();
      s.named.splice(0).forEach((f) => f());
      const error = kind === "failed" ? new RTCError({ errorDetail: "dtls-failure" }, String(a[0])) : null;
      keys(pc, kind === "failed" ? "failed" : "closed");
      for (const c of [...s.channels.values()]) shut(c, error);
      if (s.sctp) s.sctp[S].state = "closed";
      to(pc, kind === "failed" ? 5 : 4);
      if (kind === "over") addTimer(() => { if (!s.closed) to(pc, 5); }, 5000, [], false);
    } else if (kind === "counts") {
      const f = s.counts.get(a[0]), m = new Map();
      s.counts.delete(a[0]);
      for (let i = 1; i + 1 < a.length; i += 2) m.set(a[i], a[i + 1]);
      if (f) f(m);
    }
  };
  const heardOn = (c, d) => {
    if (c[S].state !== "open" && c[S].state !== "closing") return;
    if (typeof d !== "string") { d = d instanceof ArrayBuffer ? d : d.buffer.slice(d.byteOffset, d.byteOffset + d.byteLength); if (c[S].binary === "blob") d = new Blob([d]); }
    rise(c, new MessageEvent("message", { data: d, origin: "" }));
  };

  // -------------------------------------------------------------- statistics
  class RTCStatsReport {
    constructor(key, l) { own(key); hide(this, new Map(l.map((o) => [o.id, o]))); }
    get size() { return this[S].size; }
    get(k) { return this[S].get(k); }
    has(k) { return this[S].has(k); }
    keys() { return this[S].keys(); }
    values() { return this[S].values(); }
    entries() { return this[S].entries(); }
    forEach(f, self) { this[S].forEach((v, k) => f.call(self, v, k, this)); }
    [Symbol.iterator]() { return this[S].entries(); }
  }
  const stats = async (pc, about) => {
    const s = pc[S], timestamp = page.origin() + page.now(), out = [];
    const m = s.closed || s.over ? new Map() : await new Promise((ok) => { const n = ++s.asks; s.counts.set(n, ok); call("count", s.id, n); });
    const n = (k) => m.get(k) ?? 0, one = (type, id, o) => { const r = { id, timestamp, type }; for (const k in o) if (o[k] !== undefined) r[k] = o[k]; out.push(r); return id; };
    const way = (side) => m.has(side + "Kind") && one(`${side}-candidate`, `I${side}`, { transportId: "T01", candidateType: m.get(side + "Kind"), protocol: "udp", address: m.get(side + "Address") ?? null, ip: m.get(side + "Address") ?? null, port: m.get(side + "Port"), isRemote: side === "remote" });
    const local = way("local"), remote = way("remote");
    const pair = local && one("candidate-pair", "CP01", { transportId: "T01", localCandidateId: local, remoteCandidateId: remote, state: "succeeded", nominated: true, writable: true, bytesSent: n("transportSent"), bytesReceived: n("transportReceived"), currentRoundTripTime: m.get("roundTrip"), totalRoundTripTime: n("totalRoundTrip"), responsesReceived: n("responses") });
    one("transport", "T01", { bytesSent: n("transportSent"), bytesReceived: n("transportReceived"), dtlsState: s.dtls.state, iceState: s.ice, iceRole: s.dtls.iceTransport.role ?? "unknown", selectedCandidatePairId: pair || undefined });
    one("peer-connection", "P", { dataChannelsOpened: s.numbers, dataChannelsClosed: 0 });
    for (const c of s.channels.values()) one("data-channel", `D${c[S].number}`, { label: c.label, protocol: c.protocol, dataChannelIdentifier: c.id ?? undefined, state: c.readyState });
    for (const p of s.pairs) {
      const x = p[S], c = x.codecs?.[0];
      if (x.mid === null || !c || s.closed) continue;
      const codecId = one("codec", `C${x.mid}`, { transportId: "T01", payloadType: c.pt, mimeType: c.mimeType, clockRate: c.clockRate, channels: c.channels, sdpFmtpLine: c.fmtp });
      if ((!about || about === p.sender) && sends(x.current)) {
        const t = p.sender.track, [energy = 0, long = 0] = call("sent", s.id, x.slot);
        const mediaSourceId = t ? one("media-source", `SA${x.mid}`, { kind: "audio", trackIdentifier: t.id, audioLevel: t[S].n && t.readyState === "live" ? call("loud", t[S].n)[0] : 0, totalAudioEnergy: energy, totalSamplesDuration: long }) : undefined;
        one("outbound-rtp", `O${x.mid}`, { kind: "audio", mediaType: "audio", mid: x.mid, ssrc: p.sender[S].ssrc, transportId: "T01", codecId, mediaSourceId, packetsSent: n("packetsSent"), bytesSent: n("bytesSent"), active: true });
        if (m.has("roundTrip")) one("remote-inbound-rtp", `RI${x.mid}`, { kind: "audio", ssrc: p.sender[S].ssrc, transportId: "T01", codecId, localId: `O${x.mid}`, roundTripTime: m.get("roundTrip"), packetsLost: 0, fractionLost: 0, jitter: 0 });
      }
      if ((!about || about === p.receiver) && hears(x.current)) {
        const [packetsReceived = 0, bytesReceived = 0, packetsLost = 0, packetsDiscarded = 0, given = 0, madeUp = 0, jitter = 0, energy = 0, audioLevel = 0, ssrc] = call("received", s.id, x.slot);
        one("inbound-rtp", `I${x.mid}`, { kind: "audio", mediaType: "audio", mid: x.mid, ssrc, transportId: "T01", codecId, trackIdentifier: p.receiver.track.id, packetsReceived, bytesReceived, packetsLost, packetsDiscarded, jitter, audioLevel, totalAudioEnergy: energy, totalSamplesReceived: given, concealedSamples: madeUp, totalSamplesDuration: given / 48000 });
      }
    }
    return new RTCStatsReport(S, out);
  };

  handlersOf(MediaStreamTrack, ["ended", "mute", "unmute"]);
  handlersOf(MediaStream, ["addtrack", "removetrack"]);
  handlersOf(MediaDevices, ["devicechange"]);
  handlersOf(PermissionStatus, ["change"]);
  handlersOf(RTCDataChannel, ["open", "message", "error", "closing", "close", "bufferedamountlow"]);
  handlersOf(RTCDtlsTransport, ["statechange", "error"]);
  handlersOf(RTCSctpTransport, ["statechange"]);
  handlersOf(RTCIceTransport, ["statechange", "gatheringstatechange", "selectedcandidatepairchange"]);
  handlersOf(RTCPeerConnection, ["negotiationneeded", "icecandidate", "icecandidateerror", "signalingstatechange", "iceconnectionstatechange", "icegatheringstatechange", "connectionstatechange", "track", "datachannel", "addstream", "removestream"]);
  const api = { InputDeviceInfo, MediaDeviceInfo, MediaDevices, MediaStream, MediaStreamTrack, MediaStreamTrackEvent, OverconstrainedError, RTCDataChannel, RTCDataChannelEvent, RTCDtlsTransport, RTCError, RTCErrorEvent, RTCIceCandidate, RTCIceTransport, RTCPeerConnection, RTCPeerConnectionIceErrorEvent, RTCPeerConnectionIceEvent, RTCRtpReceiver, RTCRtpSender, RTCRtpTransceiver, RTCSctpTransport, RTCSessionDescription, RTCStatsReport, RTCTrackEvent };
  for (const c of [...Object.values(api), PermissionStatus]) Object.defineProperty(c.prototype, Symbol.toStringTag, { value: c.name, configurable: true });
  return {
    api: { ...api, PermissionStatus, webkitRTCPeerConnection: RTCPeerConnection, webkitMediaStream: MediaStream },
    devices, attach,
    isStream: (o) => o instanceof MediaStream,
    // Somebody lets this page hear them: it may be heard as well.
    hears: () => allowed === "granted" && live.size > 0,
    permission: (o) => new PermissionStatus(S, String(o?.name)),
    // For Web Audio: the number of a stream's first track, and a new track
    // with a number.
    numberOf: (st) => { const t = st.getAudioTracks().sort((a, b) => (a.id < b.id ? -1 : 1))[0]; return t ? t[S].n : 0; },
    trackNumber: (t) => t[S].n,
    made: (n) => new MediaStream([new MediaStreamTrack(S, { n, label: "MediaStreamAudioDestinationNode" })]),
  };
};
