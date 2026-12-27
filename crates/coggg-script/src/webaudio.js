// Web Audio (5.0): the nodes of a graph as scripts see them. The graph itself
// is worked out elsewhere (synth in coggg-media); each node here has its
// number there, and nat.db("sound-…") says what changes. prelude.js calls
// this once.
globalThis.__c_webaudio = function (nat, page) {
  "use strict";
  const { EventTarget, Event, DOMException, dispatchEvent, handlersOf, background, microtask, listen, calls } = page;
  const S = Symbol("coggg.sound");
  const fail = (name, why) => { throw new DOMException(why, name); };
  const own = (key) => { if (key !== S) throw new TypeError("Illegal constructor"); };
  const db = (what, ...a) => { const r = nat.db("sound-" + what, ...a); if (typeof r === "string") { const i = r.indexOf("\n"); fail(r.slice(0, i), r.slice(i + 1)); } return r; };
  const raw = (b) => (ArrayBuffer.isView(b) ? b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) : b);
  const floats = (b) => new Float32Array(raw(b));
  const pack = (v) => { const f = v instanceof Float32Array ? v : Float32Array.from(v); return new Uint8Array(f.buffer, f.byteOffset, f.byteLength).slice(); };
  const num = (v, what) => { v = +v; if (!Number.isFinite(v)) throw new TypeError(`${what} must be a finite number`); return v; };
  const time = (v, what) => { v = num(v, what); if (v < 0) throw new RangeError(`${what} must not be negative`); return v; };
  const whole = (v, a, b, what) => { v = Math.trunc(+v) || 0; if (v < a || v > b) fail("IndexSizeError", `${what} must be from ${a} to ${b}`); return v; };
  // Nodes that nobody has any more may go once they are silent.
  const gone = new FinalizationRegistry(([ctx, op, id]) => { if (!closed.has(ctx)) db(op, ctx, id); });
  const closed = new Set();
  let nodes = 1;

  // ------------------------------------------------------------- AudioBuffer
  // Large ones are sent once, unless a script asked for their numbers since.
  const SMALL = 1 << 17;
  class AudioBuffer {
    constructor(o) {
      if (!o) throw new TypeError("AudioBuffer needs its options");
      const n = Math.trunc(o.numberOfChannels ?? 1), length = Math.trunc(o.length), rate = num(o.sampleRate, "sampleRate");
      if (!(n >= 1 && n <= 32) || !(length >= 1) || rate < 3000 || rate > 768000) fail("NotSupportedError", "There can be no such AudioBuffer");
      if (n * length > 1 << 28) throw new RangeError("The AudioBuffer is too large");
      Object.defineProperty(this, S, { value: { rate, length, all: Array.from({ length: n }, () => new Float32Array(length)), id: nodes++, sent: new Set(), fresh: false, shown: false } });
    }
    get sampleRate() { return this[S].rate; }
    get length() { return this[S].length; }
    get duration() { return this[S].length / this[S].rate; }
    get numberOfChannels() { return this[S].all.length; }
    getChannelData(c) {
      const s = this[S];
      c = whole(c, 0, s.all.length - 1, "The channel");
      s.fresh = s.shown = true;
      return s.all[c];
    }
    copyFromChannel(to, c, from = 0) {
      const l = this[S].all[whole(c, 0, this[S].all.length - 1, "The channel")];
      to.set(l.subarray(from, from + to.length));
    }
    copyToChannel(from, c, at = 0) {
      const l = this[S].all[whole(c, 0, this[S].all.length - 1, "The channel")];
      if (at < l.length) l.set(from.subarray(0, l.length - at), at);
      this[S].fresh = true;
    }
  }
  const madeBuffer = (rate, n, b) => {
    const all = floats(b), length = Math.max(1, all.length / n);
    const buffer = new AudioBuffer({ numberOfChannels: n, length, sampleRate: rate });
    for (let c = 0; c < n; c++) buffer[S].all[c].set(all.subarray(c * length, (c + 1) * length));
    return buffer;
  };
  const send = (ctx, buffer) => {
    const s = buffer[S], n = s.all.length;
    if (s.fresh || (s.shown && s.length * n <= SMALL)) { s.sent.clear(); s.fresh = false; }
    if (!s.sent.has(ctx)) {
      const all = new Float32Array(s.length * n);
      s.all.forEach((c, i) => all.set(c, i * s.length));
      db("sound", ctx, s.id, s.rate, n, pack(all));
      s.sent.add(ctx);
      gone.register(buffer, [ctx, "forget", s.id]);
    }
    return s.id;
  };

  // -------------------------------------------------------------- AudioParam
  class AudioParam {
    constructor(key, node, i, o) { own(key); Object.defineProperty(this, S, { value: { node, i, rate: "a-rate", min: -3.4028234663852886e38, max: 3.4028234663852886e38, ...o } }); }
    get defaultValue() { return this[S].start; }
    get minValue() { return this[S].min; }
    get maxValue() { return this[S].max; }
    get automationRate() { return this[S].rate; }
    set automationRate(v) {
      const s = this[S];
      if (v !== "a-rate" && v !== "k-rate") return;
      if (s.fixed && v !== s.rate) fail("InvalidStateError", "This param's rate can't change");
      s.rate = v;
      tell(s.node, "coarse", s.i, v === "k-rate");
    }
    get value() { const r = tell(this[S].node, "value", this[S].i, 0, 0); return r.length ? r[0] : this[S].last ?? this[S].start; }
    set value(v) { v = num(v, "value"); this[S].last = v; tell(this[S].node, "set", this[S].i, v, 0); }
    #change(how, v, at, more = 0, curve) { tell(this[S].node, "change", this[S].i, v, at, how, more, ...(curve ? [curve] : [])); return this; }
    setValueAtTime(v, at) { return this.#change("set", num(v, "The value"), time(at, "The time")); }
    linearRampToValueAtTime(v, at) { return this.#change("linear", num(v, "The value"), time(at, "The time")); }
    exponentialRampToValueAtTime(v, at) {
      v = num(v, "The value");
      if (v === 0) throw new RangeError("An exponential ramp can't lead to 0");
      return this.#change("exponential", v, time(at, "The time"));
    }
    setTargetAtTime(v, at, constant) { return this.#change("target", num(v, "The value"), time(at, "The time"), time(constant, "The time constant")); }
    setValueCurveAtTime(l, at, long) {
      l = Float32Array.from(l);
      if (l.length < 2) fail("InvalidStateError", "A curve needs two values or more");
      l.forEach((v) => num(v, "A value of the curve"));
      long = num(long, "The duration");
      if (long <= 0) throw new RangeError("The duration must be more than 0");
      return this.#change("curve", 0, time(at, "The time"), long, pack(l));
    }
    cancelScheduledValues(at) { tell(this[S].node, "cancel", this[S].i, time(at, "The time"), 0); return this; }
    cancelAndHoldAtTime(at) { tell(this[S].node, "hold", this[S].i, time(at, "The time"), 0); return this; }
  }

  // --------------------------------------------------------------- AudioNode
  const tell = (node, op, ...a) => { const { ctx, id } = node[S]; return closed.has(ctx[S].id) ? [] : db(op, ctx[S].id, id, ...a); };
  class AudioNode extends EventTarget {
    constructor(key, ctx, o) {
      super();
      own(key);
      if (!(ctx instanceof BaseAudioContext)) throw new TypeError("The first argument must be an AudioContext");
      const id = o.id ?? 1 + nodes++;
      Object.defineProperty(this, S, { value: { ctx, inputs: 1, outputs: 1, channels: 2, mode: "max", way: "speakers", ...o, id } });
      if (o.kind) {
        if (closed.has(ctx[S].id)) return;
        [this[S].gives = 0] = db("add", ctx[S].id, id, o.kind, ...(o.with || []));
        gone.register(this, [ctx[S].id, "gone", id]);
      }
    }
    get context() { return this[S].ctx; }
    get numberOfInputs() { return this[S].inputs; }
    get numberOfOutputs() { return this[S].outputs; }
    get channelCount() { return this[S].channels; }
    set channelCount(v) {
      v = Math.trunc(v);
      if (!(v >= 1 && v <= (this[S].most || 32)) || (this[S].fixed && v !== this[S].channels)) fail("NotSupportedError", "This node can't have so many channels");
      mixing(this, "channels", v);
    }
    get channelCountMode() { return this[S].mode; }
    set channelCountMode(v) {
      if (!["max", "clamped-max", "explicit"].includes(v)) return;
      if ((this[S].fixed && v !== this[S].mode) || (this[S].most && v === "max")) fail("NotSupportedError", "This node can't mix its channels like that");
      mixing(this, "mode", v);
    }
    get channelInterpretation() { return this[S].way; }
    set channelInterpretation(v) { if (v === "speakers" || v === "discrete") mixing(this, "way", v); }
    connect(to, out = 0, into = 0) {
      const s = this[S];
      if (to instanceof AudioParam) {
        if (to[S].node[S].ctx !== s.ctx) fail("InvalidAccessError", "The param belongs to another context");
        out = whole(out, 0, s.outputs - 1, "The output");
        tell(this, "link", out, to[S].node[S].id, to[S].i, true);
        return;
      }
      if (!(to instanceof AudioNode)) throw new TypeError("A node connects to an AudioNode or an AudioParam");
      if (to[S].ctx !== s.ctx) fail("InvalidAccessError", "The node belongs to another context");
      out = whole(out, 0, s.outputs - 1, "The output");
      into = whole(into, 0, to[S].inputs - 1, "The input");
      tell(this, "link", out, to[S].id, into, false);
      if (to[S].wakes) s.ctx[S].alive.add(to);
      return to;
    }
    disconnect(a, out, into) {
      if (a === undefined) tell(this, "cut");
      else if (typeof a === "number") tell(this, "cut", whole(a, 0, this[S].outputs - 1, "The output"));
      else {
        const param = a instanceof AudioParam, to = param ? a[S].node : a;
        if (!(to instanceof AudioNode)) throw new TypeError("There is no such connection");
        if (out !== undefined) out = whole(out, 0, this[S].outputs - 1, "The output");
        if (param) into = a[S].i;
        tell(this, "cut", out ?? null, to[S].id, into === undefined ? null : +into, param);
      }
    }
  }
  const mixing = (n, k, v) => { const s = n[S]; s[k] = v; tell(n, "mixing", s.channels, s.mode, s.way); };
  const param = (node, i, start, o) => { const p = new AudioParam(S, node, i, { start, ...o }); return p; };
  // Params as properties, with what the options say of them.
  const give = (node, params) => { for (const [k, p] of Object.entries(params)) Object.defineProperty(node, k, { value: p, enumerable: true, configurable: true }); };
  const options = (node, o, names, params = []) => {
    if (o === undefined || o === null) return;
    for (const k of ["channelCount", "channelCountMode", "channelInterpretation"]) if (o[k] !== undefined) node[k] = o[k];
    for (const k of params) if (o[k] !== undefined) node[k].value = o[k];
    for (const k of names) if (o[k] !== undefined) node[k] = o[k];
  };
  const half = (ctx) => ctx.sampleRate / 2;
  const DETUNE = { min: -153600, max: 153600 };

  class AudioDestinationNode extends AudioNode {
    constructor(key, ctx, channels) { super(key, ctx, { id: 0, outputs: 1, channels, mode: "explicit" }); }
    get maxChannelCount() { return this[S].ctx instanceof OfflineAudioContext ? this[S].channels : 2; }
  }
  class GainNode extends AudioNode {
    constructor(ctx, o) { super(S, ctx, { kind: "gain" }); give(this, { gain: param(this, 0, 1) }); options(this, o, [], ["gain"]); }
  }
  class DelayNode extends AudioNode {
    constructor(ctx, o) {
      const most = num(o?.maxDelayTime ?? 1, "maxDelayTime");
      if (most <= 0 || most >= 180) fail("NotSupportedError", "The longest delay must be between 0 and 180 seconds");
      super(S, ctx, { kind: "delay", with: [most] });
      give(this, { delayTime: param(this, 0, 0, { min: 0, max: most }) });
      options(this, o, [], ["delayTime"]);
    }
  }
  class StereoPannerNode extends AudioNode {
    constructor(ctx, o) { super(S, ctx, { kind: "pan", mode: "clamped-max", most: 2 }); give(this, { pan: param(this, 0, 0, { min: -1, max: 1 }) }); options(this, o, [], ["pan"]); }
  }
  const FILTERS = ["lowpass", "highpass", "bandpass", "lowshelf", "highshelf", "peaking", "notch", "allpass"];
  const answers = (node, f, mag, phase) => {
    if (mag.length !== f.length || phase.length !== f.length) fail("InvalidAccessError", "The arrays must be equally long");
    const r = tell(node, "answers", pack(f));
    if (r.length) { const l = floats(r[0]); mag.set(l.subarray(0, f.length)); phase.set(l.subarray(f.length)); }
  };
  class BiquadFilterNode extends AudioNode {
    #type = "lowpass";
    constructor(ctx, o) {
      super(S, ctx, { kind: "filter" });
      give(this, { frequency: param(this, 0, 350, { min: 0, max: half(ctx) }), detune: param(this, 1, 0, DETUNE), Q: param(this, 2, 1), gain: param(this, 3, 0, { max: 1541.2737 }) });
      options(this, o, ["type"], ["frequency", "detune", "Q", "gain"]);
    }
    get type() { return this.#type; }
    set type(v) { if (FILTERS.includes(v)) { this.#type = v; tell(this, "put", "type", v); } }
    getFrequencyResponse(f, mag, phase) { answers(this, f, mag, phase); }
  }
  class IIRFilterNode extends AudioNode {
    constructor(ctx, o) {
      const b = Float64Array.from(o.feedforward), a = Float64Array.from(o.feedback);
      if (!b.length || !a.length || b.length > 20 || a.length > 20) fail("NotSupportedError", "An IIR filter has 1 to 20 factors");
      if (a[0] === 0 || b.every((v) => v === 0)) fail("InvalidStateError", "These factors make no filter");
      const p = (l) => new Uint8Array(l.buffer);
      super(S, ctx, { kind: "iir", with: [p(b), p(a)] });
      options(this, o, []);
    }
    getFrequencyResponse(f, mag, phase) { answers(this, f, mag, phase); }
  }
  class WaveShaperNode extends AudioNode {
    #curve = null; #over = "none";
    constructor(ctx, o) { super(S, ctx, { kind: "shaper" }); options(this, o, ["curve", "oversample"]); }
    get curve() { return this.#curve; }
    set curve(v) {
      if (v !== null) { v = Float32Array.from(v); if (v.length < 2) fail("InvalidStateError", "A curve needs two values or more"); }
      this.#curve = v;
      tell(this, "put", "curve", pack(v || []));
    }
    get oversample() { return this.#over; }
    set oversample(v) { if (["none", "2x", "4x"].includes(v)) this.#over = v; }
  }
  class ConvolverNode extends AudioNode {
    #buffer = null; #normal = true;
    constructor(ctx, o) { super(S, ctx, { kind: "convolver", mode: "clamped-max", most: 2 }); if (o?.disableNormalization) this.#normal = false; options(this, o, ["buffer"]); }
    get normalize() { return this.#normal; }
    set normalize(v) { this.#normal = !!v; }
    get buffer() { return this.#buffer; }
    set buffer(b) {
      if (b !== null) {
        if (!(b instanceof AudioBuffer)) throw new TypeError("The buffer must be an AudioBuffer");
        if (![1, 2, 4].includes(b.numberOfChannels) || b.sampleRate !== this.context.sampleRate) fail("NotSupportedError", "A convolver needs 1, 2 or 4 channels at the context's rate");
      }
      this.#buffer = b;
      const { ctx } = this[S];
      if (!closed.has(ctx[S].id)) tell(this, "put", "answer", b ? send(ctx[S].id, b) : -1, this.#normal);
    }
  }
  class DynamicsCompressorNode extends AudioNode {
    constructor(ctx, o) {
      super(S, ctx, { kind: "compressor", mode: "clamped-max", most: 2 });
      const k = (i, v, min, max) => param(this, i, v, { min, max, rate: "k-rate", fixed: true });
      give(this, { threshold: k(0, -24, -100, 0), knee: k(1, 30, 0, 40), ratio: k(2, 12, 1, 20), attack: k(3, 0.003, 0, 1), release: k(4, 0.25, 0, 1) });
      options(this, o, [], ["threshold", "knee", "ratio", "attack", "release"]);
    }
    get reduction() { return tell(this, "reduction")[0] ?? 0; }
  }
  class ChannelSplitterNode extends AudioNode {
    constructor(ctx, o) { const n = whole(o?.numberOfOutputs ?? 6, 1, 32, "The number of outputs"); super(S, ctx, { kind: "splitter", with: [n], outputs: n, channels: n, mode: "explicit", way: "discrete", fixed: true }); }
  }
  class ChannelMergerNode extends AudioNode {
    constructor(ctx, o) { const n = whole(o?.numberOfInputs ?? 6, 1, 32, "The number of inputs"); super(S, ctx, { kind: "merger", with: [n], inputs: n, channels: 1, mode: "explicit", fixed: true }); }
  }
  class AnalyserNode extends AudioNode {
    #size = 2048; #min = -100; #max = -30; #smooth = 0.8;
    constructor(ctx, o) {
      super(S, ctx, { kind: "analyser" });
      if (o) { if (o.minDecibels !== undefined && o.minDecibels < this.#max) this.minDecibels = o.minDecibels; options(this, o, ["fftSize", "maxDecibels", "minDecibels", "smoothingTimeConstant"]); }
    }
    get fftSize() { return this.#size; }
    set fftSize(v) { v = Math.trunc(v); if (v < 32 || v > 32768 || v & (v - 1)) fail("IndexSizeError", "fftSize must be a power of two from 32 to 32768"); this.#size = v; }
    get frequencyBinCount() { return this.#size / 2; }
    get minDecibels() { return this.#min; }
    set minDecibels(v) { v = num(v, "minDecibels"); if (v >= this.#max) fail("IndexSizeError", "minDecibels must be less than maxDecibels"); this.#min = v; }
    get maxDecibels() { return this.#max; }
    set maxDecibels(v) { v = num(v, "maxDecibels"); if (v <= this.#min) fail("IndexSizeError", "maxDecibels must be more than minDecibels"); this.#max = v; }
    get smoothingTimeConstant() { return this.#smooth; }
    set smoothingTimeConstant(v) { v = num(v, "smoothingTimeConstant"); if (v < 0 || v > 1) fail("IndexSizeError", "smoothingTimeConstant must be from 0 to 1"); this.#smooth = v; }
    #fill(to, l, f) { const n = Math.min(to.length, l.length); for (let i = 0; i < n; i++) to[i] = f(l[i]); }
    #ask(what, ...a) { const r = tell(this, what, this.#size, ...a); return r.length ? floats(r[0]) : new Float32Array(this.#size); }
    getFloatTimeDomainData(to) { this.#fill(to, this.#ask("moments"), (v) => v); }
    getByteTimeDomainData(to) { this.#fill(to, this.#ask("moments"), (v) => Math.max(0, Math.min(255, Math.floor(128 * (1 + v))))); }
    getFloatFrequencyData(to) { this.#fill(to, this.#ask("spectrum", this.#smooth), (v) => v); }
    getByteFrequencyData(to) { const k = 255 / (this.#max - this.#min); this.#fill(to, this.#ask("spectrum", this.#smooth), (v) => Math.max(0, Math.min(255, Math.floor(k * (v - this.#min))))); }
  }
  const MODELS = ["linear", "inverse", "exponential"];
  const place = (node, first, names) => { const o = {}; names.forEach((n, i) => { o[n] = param(node, first + i, 0); }); return o; };
  class PannerNode extends AudioNode {
    #s = { panningModel: "equalpower", distanceModel: "inverse", refDistance: 1, maxDistance: 10000, rolloffFactor: 1, coneInnerAngle: 360, coneOuterAngle: 360, coneOuterGain: 0 };
    constructor(ctx, o) {
      super(S, ctx, { kind: "panner", mode: "clamped-max", most: 2 });
      const p = place(this, 0, ["positionX", "positionY", "positionZ", "orientationX", "orientationY", "orientationZ"]);
      p.orientationX[S].start = 1;
      give(this, p);
      options(this, o, Object.keys(this.#s), Object.keys(p));
    }
    static set(node, k, v) {
      const s = node.#s;
      if (k === "panningModel") { if (v === "equalpower" || v === "HRTF") s[k] = v; return; }
      if (k === "distanceModel") { if (!MODELS.includes(v)) return; }
      else {
        v = num(v, k);
        if ((k === "refDistance" || k === "rolloffFactor") && v < 0 || k === "maxDistance" && v <= 0) throw new RangeError(`${k} can't be ${v}`);
        if (k === "coneOuterGain" && (v < 0 || v > 1)) fail("InvalidStateError", "coneOuterGain must be from 0 to 1");
      }
      s[k] = v;
      tell(node, "put", "model", s.distanceModel, s.refDistance, s.maxDistance, s.rolloffFactor, s.coneInnerAngle, s.coneOuterAngle, s.coneOuterGain);
    }
    static get(node, k) { return node.#s[k]; }
    setPosition(x, y, z) { this.positionX.value = x; this.positionY.value = y; this.positionZ.value = z; }
    setOrientation(x, y, z) { this.orientationX.value = x; this.orientationY.value = y; this.orientationZ.value = z; }
  }
  {
    const { get, set } = PannerNode;
    delete PannerNode.get; delete PannerNode.set;
    for (const k of ["panningModel", "distanceModel", "refDistance", "maxDistance", "rolloffFactor", "coneInnerAngle", "coneOuterAngle", "coneOuterGain"])
      Object.defineProperty(PannerNode.prototype, k, { get() { return get(this, k); }, set(v) { set(this, k, v); }, enumerable: true, configurable: true });
  }
  class AudioListener {
    constructor(key, ctx) {
      own(key);
      Object.defineProperty(this, S, { value: { ctx, id: 1 } });
      const p = place(this, 0, ["positionX", "positionY", "positionZ", "forwardX", "forwardY", "forwardZ", "upX", "upY", "upZ"]);
      p.forwardZ[S].start = -1; p.upY[S].start = 1;
      give(this, p);
    }
    setPosition(x, y, z) { this.positionX.value = x; this.positionY.value = y; this.positionZ.value = z; }
    setOrientation(x, y, z, a, b, c) { this.forwardX.value = x; this.forwardY.value = y; this.forwardZ.value = z; this.upX.value = a; this.upY.value = b; this.upZ.value = c; }
  }
  class PeriodicWave {
    constructor(ctx, o = {}) {
      let { real, imag } = o;
      if (!real && !imag) { real = [0, 0]; imag = [0, 1]; }
      real = Float32Array.from(real || new Array(imag.length).fill(0)); imag = Float32Array.from(imag || new Array(real.length).fill(0));
      if (real.length !== imag.length || real.length < 2) fail("IndexSizeError", "real and imag must be equally long, and have two values or more");
      Object.defineProperty(this, S, { value: [pack(real), pack(imag), !o.disableNormalization] });
    }
  }

  // ----------------------------------------------------------------- sources
  class AudioScheduledSourceNode extends AudioNode {
    start(when = 0) { begin(this, when, 0); }
    stop(when = 0) {
      if (!this[S].started) fail("InvalidStateError", "The source hasn't been started");
      tell(this, "stop", time(when, "The time"));
    }
  }
  const begin = (node, when, from, long) => {
    const s = node[S];
    when = time(when, "The time");
    if (s.started) fail("InvalidStateError", "A source can be started only once");
    s.started = true;
    tell(node, "start", when, from, ...(long === undefined ? [] : [long]));
    // It stays until it has ended: somebody may want to hear of that.
    s.ctx[S].playing.set(s.id, node);
  };
  class OscillatorNode extends AudioScheduledSourceNode {
    #type = "sine";
    constructor(ctx, o) {
      super(S, ctx, { kind: "oscillator", inputs: 0 });
      give(this, { frequency: param(this, 0, 440, { min: -half(ctx), max: half(ctx) }), detune: param(this, 1, 0, DETUNE) });
      if (o?.periodicWave) this.setPeriodicWave(o.periodicWave);
      else if (o?.type === "custom") fail("InvalidStateError", "A custom oscillator needs its wave");
      options(this, o, o?.periodicWave ? [] : ["type"], ["frequency", "detune"]);
    }
    get type() { return this.#type; }
    set type(v) {
      if (v === "custom") fail("InvalidStateError", "setPeriodicWave makes an oscillator custom");
      if (["sine", "square", "sawtooth", "triangle"].includes(v)) { this.#type = v; tell(this, "put", "wave", v); }
    }
    setPeriodicWave(w) { if (!(w instanceof PeriodicWave)) throw new TypeError("That is not a PeriodicWave"); this.#type = "custom"; tell(this, "put", "parts", ...w[S]); }
  }
  class ConstantSourceNode extends AudioScheduledSourceNode {
    constructor(ctx, o) { super(S, ctx, { kind: "constant", inputs: 0 }); give(this, { offset: param(this, 0, 1) }); options(this, o, [], ["offset"]); }
  }
  class AudioBufferSourceNode extends AudioScheduledSourceNode {
    #buffer = null; #loop = [false, 0, 0];
    constructor(ctx, o) {
      super(S, ctx, { kind: "source", inputs: 0 });
      give(this, { playbackRate: param(this, 0, 1, { rate: "k-rate", fixed: true }), detune: param(this, 1, 0, { rate: "k-rate", fixed: true }) });
      options(this, o, ["buffer", "loop", "loopStart", "loopEnd"], ["playbackRate", "detune"]);
    }
    get buffer() { return this.#buffer; }
    set buffer(b) {
      if (b !== null && !(b instanceof AudioBuffer)) throw new TypeError("The buffer must be an AudioBuffer");
      if (b && this.#buffer) fail("InvalidStateError", "The buffer can be set only once");
      this.#buffer = b;
      if (this[S].started || !b) this.#put();
    }
    #put() { const { ctx } = this[S]; if (!closed.has(ctx[S].id)) tell(this, "put", "sound", this.#buffer ? send(ctx[S].id, this.#buffer) : -1); }
    #looped(i, v) { this.#loop[i] = v; tell(this, "put", "loop", ...this.#loop); }
    get loop() { return this.#loop[0]; }
    set loop(v) { this.#looped(0, !!v); }
    get loopStart() { return this.#loop[1]; }
    set loopStart(v) { this.#looped(1, num(v, "loopStart")); }
    get loopEnd() { return this.#loop[2]; }
    set loopEnd(v) { this.#looped(2, num(v, "loopEnd")); }
    start(when = 0, from = 0, long) {
      if (this[S].started) fail("InvalidStateError", "A source can be started only once");
      time(when, "The time"); from = time(from, "The offset");
      if (long !== undefined) long = time(long, "The duration");
      if (this.#buffer) this.#put();
      begin(this, when, from, long);
    }
  }
  // An <audio> or <video> goes on sounding by itself: the graph hears
  // nothing of it.
  class MediaElementAudioSourceNode extends AudioNode {
    #el;
    constructor(ctx, o) { if (!o?.mediaElement) throw new TypeError("The element is missing"); super(S, ctx, { kind: "gain", inputs: 0 }); this.#el = o.mediaElement; }
    get mediaElement() { return this.#el; }
  }

  // What is said in a call, and what a graph gives to one.
  class MediaStreamAudioSourceNode extends AudioNode {
    #stream;
    constructor(ctx, o) {
      if (!calls.isStream(o?.mediaStream)) throw new TypeError("The stream is missing");
      if (!o.mediaStream.getAudioTracks().length) fail("InvalidStateError", "The stream has no sound");
      super(S, ctx, { kind: "ear", with: [calls.numberOf(o.mediaStream)], inputs: 0 });
      this.#stream = o.mediaStream;
    }
    get mediaStream() { return this.#stream; }
  }
  class MediaStreamTrackAudioSourceNode extends AudioNode {
    constructor(ctx, o) {
      if (!(o?.mediaStreamTrack instanceof calls.api.MediaStreamTrack)) throw new TypeError("The track is missing");
      super(S, ctx, { kind: "ear", with: [calls.trackNumber(o.mediaStreamTrack)], inputs: 0 });
    }
  }
  class MediaStreamAudioDestinationNode extends AudioNode {
    constructor(ctx, o) {
      super(S, ctx, { kind: "mouth", outputs: 0, mode: "explicit" });
      Object.defineProperty(this, "stream", { value: calls.made(this[S].gives), enumerable: true, configurable: true });
      options(this, o, []);
    }
  }

  // Blocks go to a script and come back, on the page's own thread.
  class AudioProcessingEvent extends Event {
    #o;
    constructor(type, o) { super(type, o); this.#o = o; }
    get playbackTime() { return this.#o.playbackTime; }
    get inputBuffer() { return this.#o.inputBuffer; }
    get outputBuffer() { return this.#o.outputBuffer; }
  }
  class ScriptProcessorNode extends AudioNode {
    constructor(key, ctx, size, a, b) {
      super(key, ctx, { kind: "script", with: [size, a, b], channels: Math.max(1, a), mode: "explicit", fixed: true, wakes: true, size, a, b });
    }
    get bufferSize() { return this[S].size; }
  }
  const processed = (ctx, node, at, sound) => {
    const n = [...ctx[S].alive].find((n) => n[S].id === node);
    if (!n) return;
    const { size, a, b } = n[S], rate = ctx.sampleRate;
    const inputBuffer = a ? madeBuffer(rate, a, sound) : new AudioBuffer({ length: size, sampleRate: rate });
    const outputBuffer = new AudioBuffer({ numberOfChannels: b || 1, length: size, sampleRate: rate });
    dispatchEvent(n, new AudioProcessingEvent("audioprocess", { playbackTime: at + size / rate, inputBuffer, outputBuffer }));
    const all = new Float32Array(size * (b || 1));
    outputBuffer[S].all.forEach((c, i) => all.set(c, i * size));
    if (b) tell(n, "made", pack(all));
  };

  // ---------------------------------------------------------------- contexts
  class BaseAudioContext extends EventTarget {
    constructor(key, rate, channels, length) {
      super();
      own(key);
      const id = nat.unique();
      const [r] = length === undefined ? db("open", id, rate, channels) : db("open", id, rate, channels, length);
      Object.defineProperty(this, S, { value: { id, rate: r, state: "suspended", playing: new Map(), alive: new Set(), waiting: [], last: 0 } });
      background.set(id, (kind, ...a) => {
        if (kind === "ended") {
          for (const n of a) { const node = this[S].playing.get(n); this[S].playing.delete(n); if (node) dispatchEvent(node, new Event("ended")); }
        } else if (kind === "script") processed(this, ...a);
        else if (kind === "rendered") this[S].rendered(a[0]);
      });
      Object.defineProperty(this, "destination", { value: new AudioDestinationNode(S, this, channels), enumerable: true, configurable: true });
      Object.defineProperty(this, "listener", { value: new AudioListener(S, this), enumerable: true, configurable: true });
    }
    get sampleRate() { return this[S].rate; }
    get currentTime() { const s = this[S]; if (!closed.has(s.id)) s.last = db("time", s.id)[0]; return s.last; }
    get state() { return this[S].state; }
    createGain() { return new GainNode(this); }
    createDelay(maxDelayTime = 1) { return new DelayNode(this, { maxDelayTime }); }
    createStereoPanner() { return new StereoPannerNode(this); }
    createBiquadFilter() { return new BiquadFilterNode(this); }
    createIIRFilter(feedforward, feedback) { return new IIRFilterNode(this, { feedforward, feedback }); }
    createWaveShaper() { return new WaveShaperNode(this); }
    createConvolver() { return new ConvolverNode(this); }
    createDynamicsCompressor() { return new DynamicsCompressorNode(this); }
    createChannelSplitter(numberOfOutputs = 6) { return new ChannelSplitterNode(this, { numberOfOutputs }); }
    createChannelMerger(numberOfInputs = 6) { return new ChannelMergerNode(this, { numberOfInputs }); }
    createAnalyser() { return new AnalyserNode(this); }
    createPanner() { return new PannerNode(this); }
    createOscillator() { return new OscillatorNode(this); }
    createConstantSource() { return new ConstantSourceNode(this); }
    createBufferSource() { return new AudioBufferSourceNode(this); }
    createPeriodicWave(real, imag, o) { return new PeriodicWave(this, { real, imag, ...o }); }
    createBuffer(numberOfChannels, length, sampleRate) { return new AudioBuffer({ numberOfChannels, length, sampleRate }); }
    createScriptProcessor(size = 0, a = 2, b = 2) {
      if (!size) size = 2048;
      if (size < 256 || size > 16384 || size & (size - 1) || a < 0 || b < 0 || a > 32 || b > 32 || !(a || b)) fail("IndexSizeError", "There can be no such ScriptProcessorNode");
      return new ScriptProcessorNode(S, this, size, a, b);
    }
    decodeAudioData(data, ok, bad) {
      const p = new Promise((yes, no) => {
        if (!(data instanceof ArrayBuffer)) throw new TypeError("decodeAudioData needs an ArrayBuffer");
        if (data.detached) throw new DOMException("The ArrayBuffer was given away already", "DataCloneError");
        const id = nat.unique(), bytes = new Uint8Array(data.transfer ? data.transfer() : data);
        background.set(id, (kind, rate, n, sound) => {
          background.delete(id);
          if (typeof rate === "string") no(new DOMException(rate, "EncodingError"));
          else yes(madeBuffer(rate, n, sound));
        });
        db("unpack", id, bytes, this.sampleRate);
      });
      if (typeof ok === "function") p.then((b) => ok(b));
      if (typeof bad === "function" || typeof ok === "function") p.catch((e) => { if (typeof bad === "function") bad(e); });
      return p;
    }
  }
  const become = (ctx, state) => { const s = ctx[S]; if (s.state === state) return; s.state = state; microtask(() => dispatchEvent(ctx, new Event("statechange"))); };
  // A page may make a sound only after somebody clicked or typed in it.
  const hopeful = new Set();
  let listening = false;
  const run = (ctx) => {
    const s = ctx[S];
    db("run", s.id, true);
    become(ctx, "running");
    s.waiting.splice(0).forEach((f) => f());
  };
  const wake = () => { if (nat.env("touched")) { hopeful.forEach(run); hopeful.clear(); } };
  class AudioContext extends BaseAudioContext {
    constructor(o) {
      const rate = o && o.sampleRate !== undefined ? num(o.sampleRate, "sampleRate") : 0;
      if (rate && (rate < 3000 || rate > 768000)) fail("NotSupportedError", "There can be no such rate");
      super(S, rate, 2);
      if (nat.env("touched")) microtask(() => { if (this[S].state === "suspended" && !this[S].asked) run(this); });
    }
    get baseLatency() { return 512 / this.sampleRate; }
    get outputLatency() { return this[S].state === "running" ? 0.06 : 0; }
    getOutputTimestamp() { return { contextTime: Math.max(0, this.currentTime - 0.06), performanceTime: page.now() }; }
    async resume() {
      const s = this[S];
      if (s.state === "closed") fail("InvalidStateError", "The context is closed");
      s.asked = false;
      if (s.state === "running") return;
      if (nat.env("touched")) return run(this);
      hopeful.add(this);
      if (!listening) { listening = true; for (const k of ["mousedown", "mouseup", "click", "keydown", "touchend"]) listen(k, wake); }
      return new Promise((yes) => s.waiting.push(yes));
    }
    async suspend() {
      const s = this[S];
      if (s.state === "closed") fail("InvalidStateError", "The context is closed");
      hopeful.delete(this);
      s.asked = true;
      db("run", s.id, false);
      become(this, "suspended");
    }
    async close() {
      const s = this[S];
      if (s.state === "closed") fail("InvalidStateError", "The context is closed");
      s.last = this.currentTime;
      hopeful.delete(this);
      db("close", s.id);
      closed.add(s.id); background.delete(s.id);
      s.playing.clear(); s.alive.clear();
      become(this, "closed");
    }
    createMediaStreamSource(mediaStream) { return new MediaStreamAudioSourceNode(this, { mediaStream }); }
    createMediaStreamTrackSource(mediaStreamTrack) { return new MediaStreamTrackAudioSourceNode(this, { mediaStreamTrack }); }
    createMediaStreamDestination() { return new MediaStreamAudioDestinationNode(this); }
    createMediaElementSource(mediaElement) { return new MediaElementAudioSourceNode(this, { mediaElement }); }
  }
  class OfflineAudioCompletionEvent extends Event {
    #b;
    constructor(type, o) { super(type, o); this.#b = o.renderedBuffer; }
    get renderedBuffer() { return this.#b; }
  }
  class OfflineAudioContext extends BaseAudioContext {
    #length;
    constructor(a, length, rate) {
      let n = a;
      if (a !== null && typeof a === "object") ({ numberOfChannels: n = 1, length, sampleRate: rate } = a);
      n = Math.trunc(n); length = Math.trunc(length); rate = num(rate, "sampleRate");
      if (!(n >= 1 && n <= 32) || !(length >= 1) || rate < 3000 || rate > 768000) fail("NotSupportedError", "There can be no such context");
      super(S, rate, n, length);
      this.#length = length;
    }
    get length() { return this.#length; }
    startRendering() {
      const s = this[S];
      return new Promise((yes) => {
        if (s.asked) fail("InvalidStateError", "The rendering was started already");
        s.asked = true;
        s.rendered = (sound) => {
          const renderedBuffer = madeBuffer(this.sampleRate, this.destination[S].channels, sound);
          s.last = this.currentTime;
          db("close", s.id); closed.add(s.id); background.delete(s.id);
          become(this, "closed");
          yes(renderedBuffer);
          dispatchEvent(this, new OfflineAudioCompletionEvent("complete", { renderedBuffer }));
        };
        db("render", s.id);
        become(this, "running");
      });
    }
    async resume() { fail("InvalidStateError", "An OfflineAudioContext runs by itself"); }
    async suspend() { fail("NotSupportedError", "CoGgg can't suspend an OfflineAudioContext"); }
  }
  handlersOf(BaseAudioContext, ["statechange"]);
  handlersOf(OfflineAudioContext, ["complete"]);
  handlersOf(AudioScheduledSourceNode, ["ended"]);
  handlersOf(ScriptProcessorNode, ["audioprocess"]);
  const api = { AnalyserNode, AudioBuffer, AudioBufferSourceNode, AudioContext, AudioDestinationNode, AudioListener, AudioNode, AudioParam, AudioProcessingEvent, AudioScheduledSourceNode, BaseAudioContext, BiquadFilterNode, ChannelMergerNode, ChannelSplitterNode, ConstantSourceNode, ConvolverNode, DelayNode, DynamicsCompressorNode, GainNode, IIRFilterNode, MediaElementAudioSourceNode, MediaStreamAudioDestinationNode, MediaStreamAudioSourceNode, MediaStreamTrackAudioSourceNode, OfflineAudioCompletionEvent, OfflineAudioContext, OscillatorNode, PannerNode, PeriodicWave, ScriptProcessorNode, StereoPannerNode, WaveShaperNode };
  for (const c of Object.values(api)) Object.defineProperty(c.prototype, Symbol.toStringTag, { value: c.name, configurable: true });
  return { api: { ...api, webkitAudioContext: AudioContext } };
};
