// Passkeys (5.0): navigator.credentials and PublicKeyCredential. What the
// page wants goes to the window as JSON (see passkeys.rs); keys and what is
// signed are its business. prelude.js calls this once.
globalThis.__c_credentials = function (nat, page) {
  "use strict";
  const { DOMException, background, secure } = page;
  const { parse, stringify } = JSON;
  const K = Symbol("coggg.key");
  const SET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  const text = (v) => {
    const b = ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : new Uint8Array(v);
    let s = "";
    for (let i = 0; i < b.length; i += 3) {
      const n = b[i] << 16 | (b[i + 1] || 0) << 8 | (b[i + 2] || 0);
      s += SET[n >> 18] + SET[n >> 12 & 63] + (i + 1 < b.length ? SET[n >> 6 & 63] : "") + (i + 2 < b.length ? SET[n & 63] : "");
    }
    return s;
  };
  const bytes = (s) => {
    s = String(s);
    if (!/^[\w-]*$/.test(s) || s.length % 4 === 1) throw new DOMException("That is not base64url", "EncodingError");
    const out = new Uint8Array(s.length * 3 >> 2);
    let bits = 0, n = 0, at = 0;
    for (const c of s) { bits = bits << 6 | SET.indexOf(c); n += 6; if (n >= 8) { n -= 8; out[at++] = bits >> n; bits &= (1 << n) - 1; } }
    return out.buffer;
  };
  const buffer = (v, what) => {
    if (!(v instanceof ArrayBuffer) && !ArrayBuffer.isView(v)) throw new TypeError(`${what} must be an ArrayBuffer or a view of one`);
    return text(v);
  };
  const ids = (l) => (l == null ? [] : [...l].filter((c) => c.type === "public-key").map((c) => buffer(c.id, "A credential's id")));
  const own = (o, key) => { if (key !== K) throw new TypeError("Illegal constructor"); return o; };

  class AuthenticatorResponse {
    constructor(key, s) { own(this, key); Object.defineProperty(this, K, { value: s }); }
    get clientDataJSON() { return this[K].client; }
  }
  class AuthenticatorAttestationResponse extends AuthenticatorResponse {
    get attestationObject() { return this[K].object; }
    getAuthenticatorData() { return this[K].data; }
    getPublicKey() { return this[K].key; }
    getPublicKeyAlgorithm() { return -7; }
    getTransports() { return ["internal"]; }
  }
  class AuthenticatorAssertionResponse extends AuthenticatorResponse {
    get authenticatorData() { return this[K].data; }
    get signature() { return this[K].signature; }
    get userHandle() { return this[K].user && this[K].user.byteLength ? this[K].user : null; }
  }
  class Credential {
    constructor(key, s) { own(this, key); Object.defineProperty(this, K, { value: s }); }
    get id() { return text(this[K].id); }
    get type() { return "public-key"; }
  }
  class PublicKeyCredential extends Credential {
    get rawId() { return this[K].id; }
    get response() { return this[K].response; }
    get authenticatorAttachment() { return "platform"; }
    getClientExtensionResults() { return { ...this[K].extensions }; }
    toJSON() {
      const r = this.response, s = r[K], made = r instanceof AuthenticatorAttestationResponse;
      const response = made
        ? { clientDataJSON: text(s.client), authenticatorData: text(s.data), transports: ["internal"], publicKey: text(s.key), publicKeyAlgorithm: -7, attestationObject: text(s.object) }
        : { clientDataJSON: text(s.client), authenticatorData: text(s.data), signature: text(s.signature), ...(r.userHandle && { userHandle: text(s.user) }) };
      return { id: this.id, rawId: this.id, response, authenticatorAttachment: "platform", clientExtensionResults: this.getClientExtensionResults(), type: "public-key" };
    }
    static async isUserVerifyingPlatformAuthenticatorAvailable() { return true; }
    static async isConditionalMediationAvailable() { return false; }
    static async getClientCapabilities() {
      return { conditionalCreate: false, conditionalGet: false, hybridTransport: false, passkeyPlatformAuthenticator: true, userVerifyingPlatformAuthenticator: true, relatedOrigins: false };
    }
    static parseCreationOptionsFromJSON(o) {
      return { ...o, challenge: bytes(o.challenge), user: { ...o.user, id: bytes(o.user.id) }, ...(o.excludeCredentials && { excludeCredentials: o.excludeCredentials.map((c) => ({ ...c, id: bytes(c.id) })) }) };
    }
    static parseRequestOptionsFromJSON(o) {
      return { ...o, challenge: bytes(o.challenge), ...(o.allowCredentials && { allowCredentials: o.allowCredentials.map((c) => ({ ...c, id: bytes(c.id) })) }) };
    }
  }

  const ask = (make, want, signal, extensions) => new Promise((yes, no) => {
    if (signal && signal.aborted) return no(signal.reason);
    const id = nat.unique();
    const end = (f, v) => { if (background.delete(id)) f(v); };
    background.set(id, (kind, name, said) => {
      if (kind !== "passkey") return;
      if (name) return end(no, name === "TypeError" ? new TypeError(said) : new DOMException(said, name));
      const s = {};
      for (const [k, v] of Object.entries(parse(said))) s[k] = bytes(v);
      const response = new (make ? AuthenticatorAttestationResponse : AuthenticatorAssertionResponse)(K, s);
      end(yes, new PublicKeyCredential(K, { id: s.id, response, extensions }));
    });
    if (signal) signal.addEventListener("abort", () => end(no, signal.reason), { once: true });
    nat.ask("passkey", id, stringify(want));
  });
  const verify = (v) => (v === "required" || v === "discouraged" ? v : "preferred");

  class CredentialsContainer {
    constructor(key) { own(this, key); }
    async create(o = {}) {
      const p = o && o.publicKey;
      if (!p) throw new DOMException("CoGgg makes only passkeys (publicKey)", "NotSupportedError");
      if (!p.rp || !p.user) throw new TypeError("The site (rp) and the user are missing");
      const want = {
        make: true, challenge: buffer(p.challenge, "The challenge"), user: buffer(p.user.id, "The user's id"),
        name: String(p.user.name ?? ""), display: String(p.user.displayName ?? ""),
        kinds: [...(p.pubKeyCredParams || [])].filter((k) => k.type === "public-key").map((k) => +k.alg),
        ids: ids(p.excludeCredentials), verify: verify(p.authenticatorSelection && p.authenticatorSelection.userVerification),
      };
      if (p.rp.id !== undefined) want.rp = String(p.rp.id);
      if (p.pubKeyCredParams && p.pubKeyCredParams.length && !want.kinds.length) throw new DOMException("There is no kind of key that CoGgg knows", "NotSupportedError");
      if (p.authenticatorSelection && p.authenticatorSelection.authenticatorAttachment === "cross-platform") throw new DOMException("CoGgg uses no keys outside this computer", "NotAllowedError");
      return ask(true, want, o.signal, p.extensions && p.extensions.credProps ? { credProps: { rk: true } } : {});
    }
    async get(o = {}) {
      const p = o && o.publicKey;
      if (!p) return null;
      // Passkeys among a field's suggestions: CoGgg has none there, so the
      // page waits until it asks otherwise.
      if (o.mediation === "conditional") {
        return new Promise((yes, no) => {
          if (o.signal && o.signal.aborted) return no(o.signal.reason);
          if (o.signal) o.signal.addEventListener("abort", () => no(o.signal.reason), { once: true });
        });
      }
      const want = { challenge: buffer(p.challenge, "The challenge"), ids: ids(p.allowCredentials), verify: verify(p.userVerification) };
      if (p.rpId !== undefined) want.rp = String(p.rpId);
      return ask(false, want, o.signal, {});
    }
    async store() { throw new DOMException("CoGgg keeps no passwords", "NotSupportedError"); }
    async preventSilentAccess() {}
  }
  for (const c of [AuthenticatorResponse, AuthenticatorAttestationResponse, AuthenticatorAssertionResponse, Credential, PublicKeyCredential, CredentialsContainer])
    Object.defineProperty(c.prototype, Symbol.toStringTag, { value: c.name, configurable: true });
  const container = new CredentialsContainer(K);
  return { get container() { return secure() ? container : undefined; }, api: { AuthenticatorResponse, AuthenticatorAttestationResponse, AuthenticatorAssertionResponse, Credential, PublicKeyCredential, CredentialsContainer } };
};
