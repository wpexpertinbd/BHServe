import test from "node:test";
import assert from "node:assert/strict";
import type { Snapshot } from "../types.ts";
import { saveSettings } from "./saveSettings.ts";

const OLD = { tld: "test", http_port: "80", https_port: "443" };
function fake(fails: string[], up = true) {
  const snap = { services: ["nginx", "dnsmasq"].map((key) => ({ key, installed: true, running: up })) } as unknown as Snapshot;
  const calls: string[] = [], shown: string[] = [];
  const run = (c: string, warn?: (r: string) => string) => {
    calls.push(c);
    if (fails[0] !== c) return true;
    fails.shift(); warn?.("port in use"); return false;
  };
  return { calls, shown, latest: () => snap, setError: (t: string | null) => { if (t) shown.push(t); },
    control: async (a: string, t: string, w?: (r: string) => string) => run(`${a} ${t}`, w),
    runUser: async (args: string[], _n: string, _e?: object, w?: (r: string) => string) => run(args.slice(2).join(" "), w) };
}

test("all changes, then one restart", async () => {
  const f = fake([]);
  assert.equal(await saveSettings(f, [["tld", "dev"], ["http_port", "8088"]], OLD, "linux"), true);
  assert.deepEqual(f.calls, ["tld dev", "http_port 8088", "restart nginx"]);
});
test("a refused change takes the earlier ones back", async () => {
  const f = fake(["https_port 9"]);
  assert.equal(await saveSettings(f, [["http_port", "8088"], ["https_port", "9"]], OLD, "linux"), false);
  assert.deepEqual(f.calls, ["http_port 8088", "https_port 9", "http_port 80", "restart nginx"]);
  assert(/Nothing was changed: port in use/.test(f.shown[0]));
});
test("when nginx does not start with them, the old ones come back, through the same steps", async () => {
  const f = fake(["restart nginx"]);
  assert.equal(await saveSettings(f, [["http_port", "8081"], ["https_port", "80"], ["http_port", "443"]], OLD, "windows"), false);
  assert.deepEqual(f.calls, ["http_port 8081", "https_port 80", "http_port 443", "restart nginx",
    "http_port 8081", "https_port 443", "http_port 80", "restart nginx"]);
});
test("a failed way back is said too", async () => {
  const f = fake(["restart nginx", "http_port 80"]);
  await saveSettings(f, [["http_port", "8088"]], OLD, "linux");
  assert(/failed too/.test(f.shown[0]));
});
test("a stopped nginx stays stopped, and a Mac learns the new ending", async () => {
  const f = fake([], false);
  assert.equal(await saveSettings(f, [["tld", "dev"]], OLD, "macos"), true);
  assert.deepEqual(f.calls, ["tld dev", "start dnsmasq"]);
});
test("a change that was saved although its command failed is taken back too", async () => {
  const f = fake(["tld dev"]);
  (f.latest() as unknown as { config: object }).config = { tld: "dev" };
  assert.equal(await saveSettings(f, [["tld", "dev"], ["http_port", "8088"]], OLD, "linux"), false);
  assert.deepEqual(f.calls, ["tld dev", "tld test", "restart nginx"]);
});
