// Port of SettingsView.swift (+ AppState.saveSettings / setLoginItem / setAutostart / setDbFast /
// installHelper / uninstallHelper).
import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import type { RunResult } from "../types";
import { Confirm } from "../ui";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useUpdater, UpdateConfirm, RELEASES_PAGE } from "../updater";
import { oneLine, validPort } from "./settings/managed";
import "./settings.css";

/** SettingsView.load: picker keys are "php@8.4" style. */
const phpKey = (v: string) => (v.startsWith("php") ? v : `php@${v}`);
const validTld = (t: string) => /^[a-z][a-z0-9-]*$/.test(t);
/** The engine writes sites_root into bhserve.json without JSON escaping, so `"` and `\` would corrupt it. */
// Backslashes are path separators on Windows (the engine writes JSON there); the bash engine forbids them.
const validRoot = (r: string, windows: boolean) => r.trim() !== "" && oneLine(r) && !(windows ? /"/ : /["\\]/).test(r);

export default function Settings({ openSetup }: { openSetup(): void }) {
  const s = useStore();
  const u = useUpdater();
  const [askInstall, setAskInstall] = useState(false);
  const c = s.snap?.config;
  const mac = s.info?.os === "macos";
  const [tld, setTld] = useState("");
  const [httpPort, setHttpPort] = useState("");
  const [httpsPort, setHttpsPort] = useState("");
  const [sitesRoot, setSitesRoot] = useState("");
  const [defaultPhp, setDefaultPhp] = useState("");
  const [defaultWeb, setDefaultWeb] = useState("nginx");
  const [loaded, setLoaded] = useState(false);
  const [helperBusy, setHelperBusy] = useState(false);
  const [askRemoveHelper, setAskRemoveHelper] = useState(false);

  const load = (force = false) => {
    if (!c || (!force && loaded)) return;
    setTld(c.tld); setHttpPort(String(c.http_port)); setHttpsPort(String(c.https_port));
    setSitesRoot(c.sites_root); setDefaultWeb(c.default_web); setDefaultPhp(phpKey(c.default_php));
    setLoaded(true);
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { load(); }, [c]);

  if (!c) return <div className="empty">Loading…</div>;

  const phpChoices = (s.snap?.services ?? []).filter((x) => x.role === "php" && x.installed).map((x) => x.key);
  if (defaultPhp && !phpChoices.includes(defaultPhp)) phpChoices.push(defaultPhp);

  // AppState.saveSettings: only changed keys, in this order.
  const changes: [string, string][] = [];
  if (loaded) {
    if (tld !== c.tld) changes.push(["tld", tld]);
    if (httpPort !== String(c.http_port)) changes.push(["http_port", httpPort]);
    if (httpsPort !== String(c.https_port)) changes.push(["https_port", httpsPort]);
    if (sitesRoot !== c.sites_root) changes.push(["sites_root", sitesRoot]);
    if (defaultPhp !== phpKey(c.default_php)) changes.push(["default_php", defaultPhp]);
    if (defaultWeb !== c.default_web) changes.push(["default_web", defaultWeb]);
  }
  const dirty = changes.length > 0;
  const problems: string[] = [];
  if (!validTld(tld)) problems.push("TLD: lowercase letters, digits and hyphens, starting with a letter.");
  if (!validPort(httpPort)) problems.push("HTTP port must be a number 1–65535.");
  if (!validPort(httpsPort)) problems.push("HTTPS port must be a number 1–65535.");
  if (httpPort === httpsPort && validPort(httpPort)) problems.push("HTTP and HTTPS ports must differ.");
  if (!validRoot(sitesRoot, s.info?.os === "windows"))
    problems.push(s.info?.os === "windows" ? "Sites root: a single-line path without quotes." : "Sites root: a single-line path without quotes or backslashes.");
  if (!["nginx", "apache"].includes(defaultWeb)) problems.push("Web server must be nginx or apache.");

  const save = async () => {
    if (!dirty || problems.length || s.busy) return;
    const needsRestart = changes.some(([k]) => ["tld", "http_port", "https_port"].includes(k));
    const nginxUp = !!s.snap?.services.some((x) => x.key === "nginx" && x.running);
    for (const [k, v] of changes) {
      if (!(await s.runUser(["config", "set", k, v], "saving settings…"))) return;
    }
    if (needsRestart && nginxUp) await s.control("restart", "nginx");
  };

  // Helper install/uninstall go through the OS admin prompt (the Rust side allows admin only for these).
  const helper = async (verb: "install" | "uninstall") => {
    if (s.busy || helperBusy) { s.setError("BHServe is busy with another action — try again in a moment."); return; }
    setHelperBusy(true);
    try {
      const r = await invoke<RunResult>("engine_run", { args: ["helper", verb], admin: true });
      if (!r.ok) s.setError(r.stderr.trim() || r.stdout.trim() || `helper ${verb} failed`);
    } catch (e) {
      s.setError(String(e));
    }
    await s.reload();
    setHelperBusy(false);
  };

  const dbFast = (on: boolean) => {
    if (s.busy) { s.setError("BHServe is busy with another action — try the Fast dev database switch again in a moment."); return; }
    s.runUser(["db", "fast", on ? "on" : "off"],
      on ? "turning on fast dev database (restarting MariaDB)…" : "turning off fast dev database (restarting MariaDB)…");
  };

  return (
    <div className="stack pg-settings">
      <Section title="Domains & ports">
        <Field label="TLD">
          <span className="muted">.</span>
          <input className="pg-input pg-mid" placeholder="test" value={tld} spellCheck={false}
            onChange={(e) => setTld(e.target.value.trim())} />
        </Field>
        <Field label="HTTP port">
          <input className="pg-input pg-mid" inputMode="numeric" value={httpPort} onChange={(e) => setHttpPort(e.target.value.trim())} />
        </Field>
        <Field label="HTTPS port">
          <input className="pg-input pg-mid" inputMode="numeric" value={httpsPort} onChange={(e) => setHttpsPort(e.target.value.trim())} />
        </Field>
        <Help>Ports below 1024 (80/443) require an admin prompt when nginx restarts.</Help>
      </Section>

      <Section title="Updates">
        <Field label="Current version"><span className="mono">v{s.info?.version ?? "?"}</span></Field>
        <Toggle label="Automatically check for updates" on={u.auto} onChange={u.setAuto} />
        <div className="pg-row">
          <button className="btn" disabled={u.status.kind === "checking" || u.status.kind === "working"} onClick={() => u.check(false)}>
            Check for updates
          </button>
          {u.status.kind === "checking" && <span className="busy-note"><span className="spinner" /> checking…</span>}
          {u.status.kind === "upToDate" && <span className="pg-ok">✔ You're up to date</span>}
          {u.status.kind === "available" && (u.status.a.assetName ? (
            <button className="btn primary" onClick={() => setAskInstall(true)}>Download &amp; Install v{u.status.a.version}</button>
          ) : (
            <>
              <span className="muted small">v{u.status.a.version} is out, but it has no signed installer for this computer.</span>
              <button className="btn small" onClick={() => void openUrl(RELEASES_PAGE)}>Open release page</button>
            </>
          ))}
          {u.status.kind === "working" && <span className="busy-note"><span className="spinner" /> downloading and checking v{u.status.a.version}…</span>}
          {u.status.kind === "installed" && <span className="pg-ok">✔ v{u.status.version} installed — quit and reopen BHServe to use it.</span>}
          {u.status.kind === "failed" && <span className="pg-err">{u.status.message}</span>}
        </div>
        <Help>Updates come from BHServe's GitHub releases and are installed only when BiswasHost's signature checks out.</Help>
      </Section>

      <Section title="Startup">
        <Toggle label="Launch BHServe at login" on={!!s.snap?.loginitem} disabled={s.busy}
          onChange={(v) => s.runUser(["loginitem", v ? "enable" : "disable"], v ? "enabling start-at-login…" : "disabling start-at-login…")} />
        {/* TODO(bridge): macOS "Blocked by macOS — Login Items › Allow in the Background" banner + "Open Login Items"
            needs SMAppService.statusForLegacyPlist / openSystemSettingsLoginItems. */}
        <Toggle label="Start services when BHServe launches" on={!!c.autostart} disabled={s.busy}
          onChange={(v) => s.runUser(["config", "set", "autostart", v ? "true" : "false"], "saving startup setting…")} />
        <Field label="Basic setup">
          <button className="btn small" disabled={s.busy} onClick={openSetup}>Run setup again</button>
        </Field>
        {(mac || s.info?.os === "linux") && (s.snap?.helper ? (
          <Field label="Password-less control">
            <span className="pg-ok">✔ Enabled</span>
            <button className="btn small" disabled={s.busy || helperBusy} onClick={() => setAskRemoveHelper(true)}>Remove</button>
          </Field>
        ) : (
          <>
            <div>
              <button className="btn" disabled={s.busy || helperBusy} onClick={() => helper("install")}>
                🔓 Enable password-less control (one-time)
              </button>
            </div>
            <Help>{!mac ? "Start and Stop ask for your password each time. This one-time step opens ports 80 and up to normal users on this computer, so nginx and PHP run as you instead of root, and lets you start and stop the databases. Then BHServe never asks for that again, and can start by itself after a restart." : <>nginx binds :80/:443 (root), so Start/Stop asks for your password each time. This installs a one-time sudoers rule so it never asks again — and lets BHServe auto-start at login without a prompt.</>}</Help>
          </>
        ))}
        {helperBusy && <div className="busy-note"><span className="spinner" /> {s.snap?.helper ? "removing helper…" : "installing helper…"}</div>}
      </Section>

      {s.snap?.dbfastSupported && (
        <Section title="Database">
          <Toggle label="Fast dev database (MariaDB)" on={!!s.snap?.dbfast} disabled={s.busy} onChange={dbFast} />
          <Help>Much faster for big test suites and migrations: commits are written to disk about once a second, and more memory is used for caching. After a crash or power loss, roughly the last second of writes can be lost. Turning it on or off restarts MariaDB.</Help>
        </Section>
      )}

      {/* Skipped: "List sizes" (per-page defaults) are UI preferences stored in UserDefaults on macOS; the
          Tauri pages have no shared preference store yet, so each list's own "Show" menu is used. */}

      <Section title="Defaults for new sites">
        <Field label="PHP version">
          <select className="pg-input pg-mid" value={defaultPhp} onChange={(e) => setDefaultPhp(e.target.value)}>
            {phpChoices.map((p) => <option key={p} value={p}>{p}</option>)}
          </select>
        </Field>
        <Field label="Web server">
          <select className="pg-input pg-mid" value={defaultWeb} onChange={(e) => setDefaultWeb(e.target.value)}>
            <option value="nginx">nginx</option>
            <option value="apache">apache</option>
          </select>
        </Field>
        <Field label="Sites root">
          <input className="pg-input mono pg-grow" placeholder="~/BHServe/www" value={sitesRoot} spellCheck={false}
            onChange={(e) => setSitesRoot(e.target.value)} />
        </Field>
      </Section>

      <div className="card pg-section">
        {dirty && problems.map((p) => <div key={p} className="pg-warn small">{p}</div>)}
        <div className="pg-inline pg-end">
          {s.busy && <span className="spinner" />}
          <span className="spacer" />
          <button className="btn" disabled={s.busy} onClick={() => load(true)}>Revert</button>
          <button className="btn primary" disabled={s.busy || !dirty || problems.length > 0} onClick={save}>Save changes</button>
        </div>
        {dirty && <Help>Changing TLD or ports re-renders all site vhosts and restarts nginx (admin prompt). TLD changes also need HTTPS re-issued per site.</Help>}
      </div>

      {askInstall && <UpdateConfirm onClose={() => setAskInstall(false)} />}
      {askRemoveHelper && (
        <Confirm
          title="Remove password-less control?"
          body="The sudoers rule is removed. Starting or stopping nginx will ask for your password again, and auto-start at login will prompt."
          action="Remove"
          onNo={() => setAskRemoveHelper(false)}
          onYes={() => helper("uninstall")}
        />
      )}
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="group-title">{title}</h3>
      <div className="card pg-section">{children}</div>
    </section>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="pg-field">
      <span className="pg-field-label">{label}</span>
      <div className="pg-field-ctl">{children}</div>
    </div>
  );
}

const Help = ({ children }: { children: ReactNode }) => <p className="muted small pg-note">{children}</p>;

function Toggle({ label, on, disabled, onChange }: { label: string; on: boolean; disabled?: boolean; onChange(v: boolean): void }) {
  return (
    <label className="pg-toggle">
      <span className="pg-field-label">{label}</span>
      <input type="checkbox" role="switch" checked={on} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );
}
