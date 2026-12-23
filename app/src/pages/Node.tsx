// Port of NodeView.swift: Node versions (fnm via `node list --json|install|use|uninstall`) + Node apps.
import { useCallback, useEffect, useState } from "react";
import { useStore } from "../store";
import { Confirm } from "../ui";
import { ManagedApps, NodeAppModal } from "./settings/managed";
import { SYSTEM_SITES } from "./sites/common";
import "./settings.css";
import { Icon } from "../icons";

interface NodeVersion { version: string; default: boolean }

const QUICK = ["18", "20", "22", "24", "lts", "latest"];
/** fnm version spec: "22", "v22.1.0", "lts", "lts/iron", "latest". Never starts with "-" (no flag injection). */
const validVersion = (v: string) => /^[A-Za-z0-9][A-Za-z0-9./-]{0,39}$/.test(v);

export default function Node() {
  const s = useStore();
  const [version, setVersion] = useState("");
  const [versions, setVersions] = useState<NodeVersion[]>([]);
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const fnm = !!s.snap?.services.some((x) => x.key === "fnm" && x.installed);
  const tld = s.snap?.config.tld ?? "test";
  const apps = (s.snap?.sites ?? []).filter((x) => x.node && !SYSTEM_SITES.includes(x.name));

  // AppState.reloadNode
  const reloadNode = useCallback(async () => {
    if (!fnm) { setVersions([]); return; }
    try {
      const r = await s.query(["node", "list", "--json"]);
      const v = r.ok ? (JSON.parse(r.stdout) as NodeVersion[]) : [];
      setVersions(Array.isArray(v) ? v : []);
    } catch {
      setVersions([]);
    }
  }, [fnm, s.query]);
  useEffect(() => { reloadNode(); }, [reloadNode]);

  const install = async (v: string) => {
    const clean = v.trim();
    if (!clean || !validVersion(clean)) return;
    await s.runUser(["node", "install", clean], `installing Node ${clean}… (downloading)`);
    await reloadNode();
  };
  const clean = version.trim();
  const badVersion = clean !== "" && !validVersion(clean);

  return (
    <div className="stack">
      <div className="pg-toolbar">
        <button className="btn icon" aria-label="Refresh" title="Refresh" disabled={s.busy}
          onClick={async () => { await s.reload(); await reloadNode(); }}><Icon name="restart" /></button>
      </div>

      <section>
        <h3 className="group-title">Versions</h3>
        {!fnm ? (
          <div className="card pg-callout">
            <p className="muted">BHServe manages Node versions with fnm. Install it to add Node versions (Node apps below run with the default version).</p>
            <button className="btn" disabled={s.busy}
              onClick={() => s.runCapturing(["install", "fnm"], "installing fnm…", "Install fnm")}>Install fnm</button>
          </div>
        ) : (
          <div className="pg-form">
            <form className="pg-inline" onSubmit={(e) => { e.preventDefault(); install(clean).then(() => setVersion("")); }}>
              <input className="pg-input pg-grow pg-max" placeholder="version (e.g. 20, 22, lts)" value={version}
                spellCheck={false} onChange={(e) => setVersion(e.target.value)} />
              <button className="btn" type="submit" disabled={s.busy || !clean || badVersion}>Install</button>
            </form>
            {badVersion && <div className="pg-warn small">Use a version like 22, v22.1.0, lts or latest.</div>}
            <div className="pg-chips">
              <span className="muted small">Quick install:</span>
              {QUICK.map((q) => (
                <button key={q} className="btn small" disabled={s.busy} onClick={() => install(q)}>{q}</button>
              ))}
            </div>
            {versions.length === 0 ? (
              <p className="muted pg-note">No Node versions installed yet.</p>
            ) : (
              <div className="card list">
                {versions.map((n) => (
                  <div className="row" key={n.version}>
                    <span className={`pg-hex ${n.default ? "on" : ""}`} aria-hidden><Icon name="node" /></span>
                    <div className="row-main"><div className="mono">{n.version}</div></div>
                    {n.default && <span className="pg-badge node">default</span>}
                    {!n.default && (
                      <button className="btn small" disabled={s.busy}
                        onClick={async () => {
                          await s.runUser(["node", "use", n.version], `setting Node ${n.version} as default…`);
                          await reloadNode();
                        }}>Use</button>
                    )}
                    <button className="btn icon danger" disabled={s.busy} title={`Uninstall ${n.version}`}
                      aria-label={`Uninstall ${n.version}`} onClick={() => setConfirmRemove(n.version)}><Icon name="trash" /></button>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      <ManagedApps
        title="Node apps"
        apps={apps}
        emptyText={`No Node apps yet. Add one — a frontend (e.g. Next.js) plus an optional backend/API (e.g. Laravel). BHServe runs both and serves them at name.${tld}.`}
        addLabel="Add Node app"
        onAdd={() => setAdding(true)}
      />

      {adding && <NodeAppModal onClose={() => setAdding(false)} />}
      {confirmRemove && (
        <Confirm
          title={`Uninstall Node ${confirmRemove}?`}
          action={`Uninstall ${confirmRemove}`}
          onNo={() => setConfirmRemove(null)}
          onYes={async () => {
            const v = confirmRemove;
            await s.runUser(["node", "uninstall", v], `uninstalling Node ${v}…`);
            await reloadNode();
          }}
        />
      )}
    </div>
  );
}
