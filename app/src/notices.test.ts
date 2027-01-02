import test from "node:test";
import assert from "node:assert/strict";
import { actionKey, dropNotice, failText, putNotice, resultSteps, warnText, type Notice } from "./notices.ts";

const run = (ok: boolean, stdout = "", stderr = "") => ({ ok, code: ok ? 0 : 1, stdout, stderr });

test("a retry with other values is the same action, another site is not", () => {
  assert.equal(actionKey(["config", "set", "http_port", "80"]), "config set http_port");
  assert.equal(actionKey(["site", "add", "shop", "--php", "php@8.5"]), actionKey(["site", "add", "shop", "--php", "php@8.4"]));
  assert.equal(actionKey(["site", "subdomain", "add", "shop", "api"]), "site subdomain add shop");
  assert.equal(actionKey(["start", "nginx"]), "start nginx");
});

test("an error stays until its own action succeeds", () => {
  let list: Notice[] = putNotice([], { key: "start nginx", text: "port in use" });
  list = putNotice(list, { key: "install redis", text: "no network" });
  assert.equal(dropNotice(list, "start mariadb"), list);
  list = putNotice(list, { key: "start nginx", text: "still in use" });
  assert.deepEqual(list.map((n) => n.text), ["no network", "still in use"]);
  assert.deepEqual(dropNotice(list, "start nginx").map((n) => n.key), ["install redis"]);
});

test("a failure names what failed, also when only the normal output says it", () => {
  assert.equal(failText(run(false, "✓ nginx started\n  ✗ mariadb failed to start\n"), "x"), "mariadb failed to start");
  assert.equal(failText(run(false, "", "  ✗ port 80 is in use\n"), "x"), "port 80 is in use");
  assert.equal(failText(run(false), "start all failed"), "start all failed");
});

test("a good run tells its warnings, once each", () => {
  assert.equal(warnText(run(true, "✓ PHP 8.5 installed\n  ! PHP 8.5 can't load gmp: damaged\n  ! PHP 8.5 can't load gmp: damaged\n  · more!\n")), "PHP 8.5 can't load gmp: damaged");
  assert.equal(warnText(run(true, "✓ nginx started\n")), "");
});

test("a failed run also shows what was done", () => {
  const steps = resultSteps(run(false, "✓ database ready\n", "✗ download failed\n"));
  assert.deepEqual(steps.map((s) => s.ok), [true, false]);
  assert.equal(resultSteps(run(false, "✓ database ready")).at(-1)?.ok, false);
});
