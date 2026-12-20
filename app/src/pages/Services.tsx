import { useState } from "react";
import { useStore } from "../store";
import { MANAGEABLE, ROLES, shortVersion, type Service } from "../types";
import { Confirm, Dot } from "../ui";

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
  const manageable = MANAGEABLE.includes(svc.role) && svc.installed;
  const auto = !!svc.enabled;

  return (
    <div className="row">
      <Dot on={svc.running} />
      <div className="row-main">
        <div className="mono">{svc.key}</div>
        <div className="muted small">{svc.installed ? shortVersion(svc.version) : "not installed"}</div>
      </div>
      {manageable && (
        <button
          className={`btn icon star ${auto ? "on" : ""}`}
          disabled={s.busy}
          title={auto ? "Auto-starts with “Start All”" : "Click to auto-start with “Start All”"}
          aria-label="Auto-start"
          onClick={() => s.runUser([auto ? "disable" : "enable", svc.key], `${auto ? "disabling" : "enabling"} auto-start for ${svc.key}…`)}
        >
          {auto ? "★" : "☆"}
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
          <button className="btn icon" aria-label="More" disabled={s.busy} onClick={() => setMenu(!menu)}>⋯</button>
          {menu && (
            <div className="menu" onMouseLeave={() => setMenu(false)}>
              <button onClick={() => { setMenu(false); s.runUser(["update", svc.key], `updating ${svc.key}…`); }}>Update to latest</button>
              <button className="danger" onClick={() => { setMenu(false); setAskUninstall(true); }}>Uninstall</button>
            </div>
          )}
        </div>
      )}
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
