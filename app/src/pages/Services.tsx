import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import { MANAGEABLE, ROLES, serviceState, shortVersion, type Service } from "../types";
import { Confirm, Dot, Modal, MenuPanel } from "../ui";
import { Icon } from "../icons";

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
          onClick={() => s.runCapturing(["install", svc.key], `installing ${svc.key}…`, `Install ${svc.key}`)}>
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
      const r = await invoke<{ ok: boolean; stderr: string }>("phpini_write", { key: svc.key, content });
      if (!r.ok) s.setError(r.stderr.trim() || `php.ini saved, but ${svc.key} didn't restart`);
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
