import test from "node:test";
import assert from "node:assert/strict";
import type { Site, Snapshot } from "../../types.ts";
import { makeSiteActions } from "./siteActions.ts";

/** A fake engine: remembers every call; `on` says what one does (false = it fails). */
function fake(services: Record<string, boolean>, on: (cmd: string, snap: Snapshot) => boolean | void = () => {}) {
  const snap = {
    config: { tld: "test", http_port: 8088, https_port: 8443 }, sites: [] as Site[],
    services: Object.entries(services).map(([key, up]) => ({ key, role: key.startsWith("php") ? "php" : "x", installed: up, running: up })),
  } as unknown as Snapshot;
  const calls: string[] = [], shown: { text: string; warn?: boolean }[] = [];
  const run = (args: string[]) => { const c = args.join(" "); calls.push(c); return on(c, snap) !== false; };
  const actions = makeSiteActions({
    reload: async () => snap,
    latest: () => snap,
    control: async (a, t) => run([a, t]),
    runUser: async (args, _note, _env, warn) => { const ok = run(args); if (!ok) shown.push({ text: warn ? warn("why") : "why", warn: !!warn }); return ok; },
    runCapturing: async (args) => run(args),
    setError: (text, _key, warn) => { if (text) shown.push({ text, warn }); },
  }, async () => {});
  return { actions, calls, shown, snap };
}
const set = (snap: Snapshot, key: string, v: object) => Object.assign(snap.services.find((x) => x.key === key)!, v);
const shop = { name: "shop", php: "php@8.5", server: "nginx", type: "php", root: null, https: true };
const ADD = "site add shop --php php@8.5 --server nginx --type php --https on";

test("a refused PHP install stops everything", async () => {
  const f = fake({ nginx: true, mariadb: false, "php@8.5": false }, (c) => c !== "install php@8.5");
  assert.equal(await f.actions.ensureSiteServices("php", "php@8.5", "nginx"), false);
  assert.deepEqual(f.calls, ["install php@8.5"]);
});

test("an install that reports success but installed nothing stops too", async () => {
  const f = fake({ nginx: false });
  assert.equal(await f.actions.ensureSiteServices("others", "php@8.5", "nginx"), false);
  assert.deepEqual(f.calls, ["install nginx"]);
  assert.equal(f.shown.length, 1);
});

test("what is missing is installed and started, then the site can be added", async () => {
  const f = fake({ nginx: true, mariadb: false, "php@8.5": true }, (c, s) => {
    if (c === "install mariadb") set(s, "mariadb", { installed: true });
    if (c === "start mariadb") set(s, "mariadb", { running: true });
  });
  assert.equal(await f.actions.ensureSiteServices("php", "php@8.5", "nginx"), true);
  assert.deepEqual(f.calls, ["install mariadb", "start mariadb"]);
});

test("a service that does not come up stops the creation", async () => {
  const f = fake({ nginx: false }, (c, s) => { if (c === "install nginx") set(s, "nginx", { installed: true }); });
  assert.equal(await f.actions.ensureSiteServices("others", "php@8.5", "nginx"), false);
  assert.equal(f.shown[0].text, "nginx did not start.");
});

test("a refused site restarts nothing", async () => {
  const f = fake({}, () => false);
  assert.equal(await f.actions.addSite(shop), false);
  assert.deepEqual(f.calls, [ADD]);
});

test("a certificate that fails leaves a working http site and a warning", async () => {
  const f = fake({ mkcert: true }, (c, s) => {
    if (c === ADD) s.sites.push({ name: "shop", domain: "shop.test", secure: false });
    return !c.startsWith("secure");
  });
  assert.equal(await f.actions.addSite(shop), true);
  assert.deepEqual(f.calls, [ADD, "secure shop.test", "restart nginx"]);
  assert(f.shown.length === 1 && f.shown[0].warn && f.shown[0].text.includes("http://shop.test:8088"));
});

test("HTTPS is not asked for twice, and not at all when it is off", async () => {
  const f = fake({ mkcert: true }, (c, s) => { if (c.startsWith("site add")) s.sites.push({ name: "shop", domain: "shop.test", secure: c.endsWith("on") }); });
  await f.actions.addSite(shop);
  assert.deepEqual(f.calls, [ADD, "restart nginx"]);
  f.snap.sites.length = f.calls.length = 0;
  await f.actions.addSite({ ...shop, https: false });
  assert.deepEqual(f.calls, [ADD.replace("--https on", "--https off"), "restart nginx"]);
});

test("a removal deletes only what the dialog showed", async () => {
  const f = fake({});
  await f.actions.removeSite("shop", null);
  await f.actions.removeSite("shop", {
    name: "shop", files: { path: "/Users/me/shop", delete: true, kind: "root", reason: "" },
    database: { name: "shop", engine: "mysql", delete: false, user: false, reason: "not ours" },
  });
  assert.equal(f.calls[0], "site rm shop");
  assert.equal(f.calls[2], "site rm shop --purge --expect-path /Users/me/shop --expect-db ");
});

test("a refused change restarts nothing; a half-done removal still loads", async () => {
  const f = fake({}, () => false);
  f.snap.sites.push({ name: "shop", domain: "shop.test" });
  await f.actions.setSitePhp("shop", "php@8.4");
  await f.actions.removeSite("shop", null);
  assert.deepEqual(f.calls, ["site php shop php@8.4", "site rm shop"]);
  f.snap.sites.length = f.calls.length = 0;
  await f.actions.removeSite("shop", null);
  assert.deepEqual(f.calls, ["site rm shop", "restart nginx"]);
});

test("app ports are sent as plain numbers, and a refused edit starts nothing", async () => {
  const f = fake({}, (c) => !c.startsWith("pysite add"));
  await f.actions.addNodeSite({ name: "web", feDir: "/w ", feCmd: "npm run dev", fePort: "03000", beDir: "", beCmd: "", bePort: "", apiPaths: "api" });
  await f.actions.addPySite("py", "/p", "08001", "", true);
  assert.deepEqual(f.calls, [
    "nodesite add web --fe-dir /w --fe-cmd npm run dev --fe-port 3000", "nodesite start web",
    "pysite add py --dir /p --port 8001 --cmd python app.py --venv yes --python 3.13",
  ]);
});
