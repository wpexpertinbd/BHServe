// Port of PasswordGen (Models.swift): unambiguous, shell/SQL-safe charset
// (no quotes, backslash, dollar, or O/0/l/1). Uses crypto.getRandomValues with
// rejection sampling so every character is equally likely (never Math.random).
const CHARS = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#%^*-_=+";

export function makePassword(length = 16): string {
  const n = CHARS.length;
  const limit = 256 - (256 % n); // bytes >= limit would bias the result: drop them
  let out = "";
  const buf = new Uint8Array(length * 2);
  while (out.length < length) {
    crypto.getRandomValues(buf);
    for (const b of buf) {
      if (b < limit) {
        out += CHARS[b % n];
        if (out.length === length) break;
      }
    }
  }
  return out;
}
