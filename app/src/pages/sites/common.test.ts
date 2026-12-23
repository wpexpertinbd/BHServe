import test from "node:test";
import assert from "node:assert/strict";
import type { Snapshot } from "../../types.ts";
import {
  adminerLink, defaultPhp, defaultServer, dirError, engineLabel, hostUrl, isAbsPath, missingForSite, parsePlan, portNumber, portSteps,
  rootError, serverChoices, serverKind, serverName, siteUrl, startsWithComputer,
} from "./common.ts";

const snap = (config: object, services: [string, string][] = [], rest: object = {}) => ({
  config: { tld: "test", http_port: 80, https_port: 443, default_php: "8.5", default_web: "nginx", ...config },
  services: services.map(([key, role]) => ({ key, role, installed: true, running: true })),
  sites: [], ...rest,
}) as unknown as Snapshot;

test("each OS accepts its own full paths", () => {
  for (const p of ["C:\\Projects\\shop", "d:/My Sites/größe", "\\\\server\\share\\shop"]) {
    assert(isAbsPath(p, "windows"), p);
    assert.equal(dirError(p, "windows"), null);
    assert.equal(rootError(p, "windows"), null);
    assert(rootError(p, "macos"), p);
  }
  for (const p of ["/Users/me/My Sites/shop", "/srv/größe"]) {
    for (const os of ["macos", "linux", undefined]) assert.equal(rootError(p, os), null);
    assert(dirError(p, "windows"), p);
  }
  for (const p of ["shop", "./shop", "C:shop", "\\shop"]) for (const os of ["windows", "linux"]) assert(dirError(p, os), p);
  assert(rootError("/srv/a;b", "linux") && rootError("C:\\a;b", "windows") && rootError("/a\nb", "linux"));
});

test("ports become plain numbers", () => {
  assert.deepEqual(["080", "00808", " 443 ", "65535"].map(portNumber), [80, 808, 443, 65535]);
  for (const p of ["", "0", "000", "65536", "-1", "8o", "80.5", "1e3"]) assert.equal(portNumber(p), null, p);
});

test("a port change never makes both ports equal on the way", () => {
  const cases = [[80, 443, 8088, 8443], [80, 443, 443, 80], [80, 443, 443, 8443], [8443, 443, 80, 8443], [80, 443, 80, 443], [8081, 8082, 8082, 8081]];
  for (const [http, https, newHttp, newHttps] of cases) {
    const now: Record<string, string> = { http_port: String(http), https_port: String(https) };
    for (const [k, v] of portSteps({ http_port: http, https_port: https }, newHttp, newHttps)) {
      now[k] = v;
      assert(now.http_port !== now.https_port);
    }
    assert.deepEqual(now, { http_port: String(newHttp), https_port: String(newHttps) });
  }
  assert.deepEqual(portSteps({ http_port: 80, https_port: 443 }, 80, 443), []);
});

test("addresses carry the configured port unless it is the standard one", () => {
  const std = { http_port: 80, https_port: 443 }, own = { http_port: 8088, https_port: 8443 };
  assert.equal(hostUrl(std, false, "shop.test"), "http://shop.test");
  assert.equal(hostUrl(std, true, "shop.test"), "https://shop.test");
  assert.equal(hostUrl(own, false, "api.shop.test"), "http://api.shop.test:8088");
  assert.equal(siteUrl(own, { name: "shop", domain: "shop.test", secure: true }), "https://shop.test:8443");
  assert.equal(hostUrl({ http_port: 443, https_port: 80 }, true, "x.test"), "https://x.test:80");
  assert.equal(adminerLink(hostUrl(own, true, "adminer.test"), "pg", "a b"), "https://adminer.test:8443/?bhs=pgsql&bhsdb=a%20b");
});

test("a new site starts with the saved defaults", () => {
  const php: [string, string][] = [["php@8.6", "php"], ["php@8.5", "php"]];
  assert.equal(defaultPhp(snap({ default_php: "8.5" }, php)), "php@8.5");
  assert.equal(defaultPhp(snap({ default_php: "php@8.5" }, php)), "php@8.5");
  assert.equal(defaultPhp(snap({ default_php: "8.1" }, php)), "php@8.6");
  assert.equal(defaultPhp(snap({ default_php: "8.1" })), "php@8.1");
  assert.equal(defaultServer(snap({ default_web: "apache" })), "apache");
  assert.equal(defaultServer(snap({})), "nginx");
});

test("OpenLiteSpeed is offered only where the engine has it", () => {
  assert.deepEqual(serverChoices(snap({}, [["nginx", "web"]])), ["nginx", "apache"]);
  const linux = snap({}, [["nginx", "web"], ["openlitespeed", "web"], ["php@8.5", "php"], ["mariadb", "db"]]);
  linux.services[1].running = false; // the engine starts it with the site
  assert.deepEqual(serverChoices(linux), ["nginx", "apache", "ols"]);
  assert.deepEqual(missingForSite(linux, "php", "php@8.5", "ols"), []);
  linux.services[1].installed = false;
  assert.deepEqual(missingForSite(linux, "php", "php@8.5", "ols").map((r) => r.key), ["openlitespeed"]);
  assert.equal(serverName(serverKind({ name: "x", domain: "x.test", server: "ols" })), "OpenLiteSpeed");
});

test("start with the computer means the sites really come up", () => {
  assert(startsWithComputer(snap({ autostart: true }, [], { loginitem: true }), "macos"));
  assert(!startsWithComputer(snap({ autostart: false }, [], { loginitem: true }), "macos"));
  assert(startsWithComputer(snap({ autostart: false }, [], { loginitem: true }), "linux"));
  assert(!startsWithComputer(snap({ autostart: true }), "windows"));
});

test("only a complete removal plan for this very site is accepted", () => {
  const plan = {
    name: "shop", files: { path: "/Users/me/shop", delete: true, kind: "root", reason: "" },
    database: { name: "", engine: "mysql", delete: false, user: false, reason: "not ours" },
  };
  assert.deepEqual(parsePlan(JSON.stringify(plan), "shop"), plan);
  assert.throws(() => parsePlan(JSON.stringify(plan), "other"));
  assert.throws(() => parsePlan(JSON.stringify({ ...plan, files: { ...plan.files, path: "" } }), "shop"));
  assert.throws(() => parsePlan(JSON.stringify({ ...plan, database: { ...plan.database, delete: true } }), "shop"));
  assert.throws(() => parsePlan("✗ unknown", "shop"));
});

test("an unknown database engine is never called MySQL", () => {
  assert.equal(engineLabel("mysql"), "MySQL / MariaDB");
  assert.equal(engineLabel("mongodb"), "MongoDB");
  assert.equal(engineLabel("other"), "other");
});
