import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import { MANAGEABLE, ROLES, serviceState, shortVersion, type RunResult, type Service } from "../types";
import { failText } from "../notices";
import { Confirm, Dot, Modal, MenuPanel } from "../ui";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Icon } from "../icons";
import { siteUrl } from "./sites/common";

export default function Services() {
  const s = useStore();
  const all = s.snap?.services ?? [];
  return (
    <div className="stack">
      {ROLES.map((r) => {
        const svcs = all.filter((x) => x.role === r.key);
        if (!svcs.length) return null;
        return (
          <section key={r.key}>
            <h3 className="group-title">{r.title}</h3>
            <div className="card list">
              {svcs.map((svc) => <Row key={svc.key} svc={svc} />)}
            </div>
          </section>
        );
      })}
      <section>
        <h3 className="group-title">Web tools</h3>
        <div className="card list">
          {WEB_TOOLS.map((t) => <ToolRow key={t.name} tool={t} />)}
        </div>
      </section>
    </div>
  );
}

const WEB_TOOLS = [
  { name: "phpmyadmin", verb: "pma", title: "phpMyAdmin", sub: "MySQL and MariaDB in the browser" },
  { name: "adminer", verb: "adminer", title: "Adminer", sub: "All databases in the browser" },
];

/** A tool is a site of its own: change it, then let nginx load the new address (macOS: that may ask
 *  for the password; Windows and Linux engines reload nginx themselves). */
export function useToolRun() {
  const s = useStore();
  return async (run: () => Promise<boolean>) => {
    if (!(await run())) return;
    if (s.info?.os === "macos" && s.latest()?.services.some((x) => x.key === "nginx" && x.running)) await s.control("restart", "nginx");
  };
}

/** phpMyAdmin / Adminer: install, open and uninstall at any time, not only in the first setup. */
function ToolRow({ tool }: { tool: (typeof WEB_TOOLS)[number] }) {
  const s = useStore();
  const toolRun = useToolRun();
  const [menu, setMenu] = useState(false);
  const [askUninstall, setAskUninstall] = useState(false);
  const svcs = s.snap?.services ?? [];
  const site = s.snap?.sites.find((x) => x.name === tool.name);
  const up = !!site && site.enabled !== false && svcs.some((x) => x.key === "nginx" && x.running);
  const needs = [
    svcs.some((x) => x.key === "nginx" && x.installed) ? "" : "nginx",
    svcs.some((x) => x.role === "php" && x.installed) ? "" : "PHP",
  ].filter(Boolean).join(" and ");
  const install = () => toolRun(() => s.runCapturing([tool.verb, "install"], `installing ${tool.title}…`, `Install ${tool.title}`));
  const update = () => toolRun(() => s.runCapturing([tool.verb, "update"], `updating ${tool.title}…`, `Update ${tool.title}`));

  return (
    <div className="row">
      <Dot on={up} idle={!!site} />
      <div className="row-main">
        <div>{tool.title}</div>
        <div className="muted small">
          {site ? [up ? "Ready" : "Stopped", site.version, site.domain].filter(Boolean).join(" · ") : needs ? `Not installed · install ${needs} first` : `Not installed · ${tool.sub}`}
        </div>
      </div>
      {!site ? (
        <button className="btn small" disabled={s.busy || !!needs} onClick={() => void install()}>Install</button>
      ) : (
        <>
          <button className="btn small" disabled={!up} onClick={() => void openUrl(siteUrl(s.snap?.config, site)).catch((e) => s.setError(String(e)))}>Open</button>
          <div className="menu-wrap">
            <button className="btn icon" aria-label="More" disabled={s.busy} onClick={() => setMenu(!menu)}><Icon name="more" /></button>
            {menu && (
              <MenuPanel onMouseLeave={() => setMenu(false)}>
                <button onClick={() => { setMenu(false); void update(); }}>Update / reinstall</button>
                <button className="danger" onClick={() => { setMenu(false); setAskUninstall(true); }}>Uninstall</button>
              </MenuPanel>
            )}
          </div>
        </>
      )}
      {askUninstall && (
        <Confirm
          title={`Uninstall ${tool.title}?`}
          body="Only the tool is removed. Your databases stay."
          action={`Uninstall ${tool.title}`}
          onNo={() => setAskUninstall(false)}
          onYes={() => void toolRun(() => s.runUser([tool.verb, "uninstall"], `uninstalling ${tool.title}…`))}
        />
      )}
    </div>
  );
}

function Row({ svc }: { svc: Service }) {
  const s = useStore();
  const [menu, setMenu] = useState(false);
  const [askUninstall, setAskUninstall] = useState(false);
  const [ini, setIni] = useState(false);
  const manageable = MANAGEABLE.includes(svc.role) && svc.installed;
  const auto = !!svc.enabled;
  const state = serviceState(svc);
  const toolRun = useToolRun();
  const setUpMail = () => toolRun(() => s.runUser(["mailpit", "setup"], "setting up Mailpit…"));
  const noMailSite = svc.key === "mailpit" && !s.snap?.sites.some((x) => x.name === "mailpit");
  const install = async () => {
    const done = await s.runCapturing(["install", svc.key], `installing ${svc.key}…`, `Install ${svc.key}`);
    if (done && svc.key === "mailpit") await setUpMail(); // its web address, as in the first setup
  };

  return (
    <div className="row">
      <Dot on={state === "Running" || state === "Ready"} idle={state === "Stopped"} />
      <div className="row-main">
        <div className="mono">{svc.key}</div>
        <div className="muted small">{[state, svc.installed ? shortVersion(svc.version) : ""].filter(Boolean).join(" · ")}</div>
      </div>
      {manageable && (
        <button
          className={`btn icon star ${auto ? "on" : ""}`}
          disabled={s.busy}
          title={auto ? "Auto-starts with “Start All”" : "Click to auto-start with “Start All”"}
          aria-label="Auto-start"
          onClick={() => s.runUser([auto ? "disable" : "enable", svc.key], `${auto ? "disabling" : "enabling"} auto-start for ${svc.key}…`)}
        >
          <Icon name="star" fill={auto} size={17} />
        </button>
      )}
      {!svc.installed ? (
        <button className="btn small" disabled={s.busy}
          onClick={() => void install()}>
          Install
        </button>
      ) : manageable ? (
        svc.running ? (
          <button className="btn small" disabled={s.busy} onClick={() => s.control("stop", svc.key)}>Stop</button>
        ) : (
          <button className="btn small go" disabled={s.busy} onClick={() => s.control("start", svc.key)}>Start</button>
        )
      ) : null}
      {svc.installed && (
        <div className="menu-wrap">
          <button className="btn icon" aria-label="More" disabled={s.busy} onClick={() => setMenu(!menu)}><Icon name="more" /></button>
          {menu && (
            <MenuPanel onMouseLeave={() => setMenu(false)}>
              <button onClick={() => { setMenu(false); s.runUser(["update", svc.key], `updating ${svc.key}…`); }}>Update to latest</button>
              {noMailSite && <button onClick={() => { setMenu(false); void setUpMail(); }}>Set up its web address</button>}
              {svc.role === "php" && <button onClick={() => { setMenu(false); setIni(true); }}>Edit php.ini</button>}
              <button className="danger" onClick={() => { setMenu(false); setAskUninstall(true); }}>Uninstall</button>
            </MenuPanel>
          )}
        </div>
      )}
      {ini && <PhpIniEditor svc={svc} onClose={() => setIni(false)} />}
      {askUninstall && (
        <Confirm
          title={`Uninstall ${svc.key}?`}
          body="It is stopped first, then removed. Your sites and databases stay."
          action={`Uninstall ${svc.key}`}
          onNo={() => setAskUninstall(false)}
          onYes={() => s.runUser(["uninstall", svc.key], `uninstalling ${svc.key}…`)}
        />
      )}
    </div>
  );
}

/** Edit php.ini (EditPhpIniSheet.swift). Rust reads/writes only the path the engine reports. */
function PhpIniEditor({ svc, onClose }: { svc: Service; onClose(): void }) {
  const s = useStore();
  const [path, setPath] = useState<string | null>(null);
  const [content, setContent] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    invoke<{ path: string; content: string }>("phpini_read", { key: svc.key })
      .then((r) => { setPath(r.path); setContent(r.content); })
      .catch((e) => setErr(String(e)));
  }, [svc.key]);

  const save = async () => {
    setSaving(true);
    try {
      const r = await invoke<RunResult>("phpini_write", { key: svc.key, content });
      s.setError(r.ok ? null : `php.ini is saved, but ${svc.key} did not restart: ${failText(r, "no reason given")}`, `php.ini ${svc.key}`);
      await s.reload();
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal title={`Edit php.ini — ${svc.key}`} onClose={onClose}>
      {path && <div className="muted small mono ini-path">{path}</div>}
      {err ? (
        <p className="muted">{err}</p>
      ) : path === null ? (
        <p className="muted">Loading…</p>
      ) : (
        <textarea
          className="ini-editor mono"
          spellCheck={false}
          value={content}
          onChange={(e) => setContent(e.target.value)}
          onKeyDown={(e) => { if ((e.metaKey || e.ctrlKey) && e.key === "s") { e.preventDefault(); save(); } }}
        />
      )}
      <div className="modal-actions">
        <span className="muted small spacer">Saving restarts php-fpm {svc.key} if it's running.</span>
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={!path || !!err || saving || s.busy} onClick={save}>Save</button>
      </div>
    </Modal>
  );
}
