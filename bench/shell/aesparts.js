load("JetStream/SeaMonster/sjlc.js");
const SUM = (a) => { let h = 0; for (let i = 0; i < a.length; i++) h = (h * 31 + (a[i] | 0)) % 1000000007; return h + "/" + a.length; };
const AES_P = sjcl.cipher.aes.prototype;
AES_P.O();
print("sbox", SUM(AES_P.s[0][4]), "inv", SUM(AES_P.s[1][4]));
for (let i = 0; i < 4; i++) print("enc table", i, SUM(AES_P.s[0][i]), "dec table", i, SUM(AES_P.s[1][i]));
const key = [0x7b2e0f1f, 0x9f216bee, 0x8a8c089a, 0xe2872c3b], pt = [0x1fac2c99, 0x9d8bbcd3, 0xcf329565, 0xfbabaa50];
for (let round = 0; round < 300; round++) {
  const aes = new sjcl.cipher.aes(key);
  const ct = aes.encrypt(pt), back = aes.decrypt(ct);
  if (round < 2 || round == 299) print("round", round, "keys", SUM(aes.b[0]), SUM(aes.b[1]), "ct", ct.map((x) => x >>> 0).join(","), "back", back.map((x) => x >>> 0).join(","));
}
