// Saving the Settings page: all changes, or none. No React here, so it can be tested with a fake engine.
import type { Snapshot } from "../types";
import { actionKey } from "../notices.ts";
import { phpKey, svcInstalled, svcRunning } from "./sites/common.ts";

type Warn = (reason: string) => string;
export interface SettingsRunner {
  latest(): Snapshot | null;
  control(action: string, target: string, warn?: Warn): Promise<boolean>;
  runUser(args: string[], note: string, env?: Record<string, string>, warn?: Warn): Promise<boolean>;
  setError(text: string | null, key?: string, warn?: boolean): void;
}

/** What the engine has saved by now, in the form of the page. */
function saved(s: SettingsRunner, k: string): string {
  const v = String((s.latest()?.config as unknown as Record<string, unknown> | undefined)?.[k] ?? "");
  return k === "default_php" ? phpKey(v) : v;
}
const NGINX_KEYS = ["tld", "http_port", "https_port"];

/** `old` = the saved values, by key. When a step or nginx's restart fails, everything goes back to them. */
export async function saveSettings(s: SettingsRunner, changes: [string, string][], old: Record<string, string>, os?: string): Promise<boolean> {
  let why = "";
  const keep: Warn = (reason) => (why = reason);
  const set = (k: string, v: string, note: string) => s.runUser(["config", "set", k, v], note, undefined, keep);
  const nginxUp = svcRunning(s.latest(), "nginx");
  const now = { ...old }, undo: [string, string][] = [];
  s.setError(null, "settings");
  let ok = true;
  for (const [k, v] of changes) {
    ok = await set(k, v, "saving settings…");
    // It can be saved although something after it failed: a declined question, say.
    if (ok || (now[k] !== v && saved(s, k) === v)) {
      undo.unshift([k, now[k]]);
      now[k] = v;
    }
    if (!ok) break;
  }
  const restart = nginxUp && undo.some(([k]) => NGINX_KEYS.includes(k));
  if (ok && restart) ok = await s.control("restart", "nginx", keep);
  if (!ok) {
    const reason = why;
    let back = true;
    for (const [k, v] of undo) back = (await set(k, v, "going back to the old settings…")) && back;
    if (restart) back = (await s.control("restart", "nginx", keep)) && back;
    // One message says it all.
    for (const args of [["restart", "nginx"], ...changes.map(([k, v]) => ["config", "set", k, v])]) s.setError(null, actionKey(args));
    s.setError(back
      ? `Nothing was changed: ${reason}\nThe old settings are in use again.`
      : `The settings could not be saved: ${reason}\nGoing back to the old ones failed too: ${why}`, "settings");
    return false;
  }
  // A new ending needs its own entry in this Mac's DNS settings (asks for the password once).
  if (os === "macos" && undo.some(([k]) => k === "tld") && svcInstalled(s.latest(), "dnsmasq")) return s.control("start", "dnsmasq");
  return true;
}
