import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import type { RunResult } from "../types";
import { Icon } from "../icons";
import "./dashboard.css";

/** Start at login is on in BHServe, but macOS blocks it. Asked again when the window gets the focus back. */
export function LoginBlockedCard() {
  const s = useStore();
  const wanted = s.info?.os === "macos" && !!s.snap?.loginitem;
  const [blocked, setBlocked] = useState(false);
  useEffect(() => {
    if (!wanted) { setBlocked(false); return; }
    let live = true;
    const ask = () => invoke<boolean>("login_blocked").then((b) => live && setBlocked(b)).catch(() => undefined);
    void ask();
    window.addEventListener("focus", ask);
    return () => { live = false; window.removeEventListener("focus", ask); };
  }, [wanted]);
  if (!blocked) return null;
  return (
    <div className="card dash-hint" role="status">
      <span className="tile amber"><Icon name="bolt" size={18} /></span>
      <div className="dash-hint-text">
        <div>macOS stops BHServe from starting at login</div>
        <div className="muted small">In Login Items, under “Allow in the Background”, turn BHServe on. It may be listed as “open”.</div>
      </div>
      <button className="btn primary" onClick={() => invoke("open_login_items").catch((e) => s.setError(String(e)))}>Open Login Items</button>
    </div>
  );
}

/** Installs from before 2.0.3: nginx still runs as root through the old password rule. */
export function RootNginxCard() {
  const s = useStore();
  const [working, setWorking] = useState(false);
  if (s.info?.os !== "macos" || !s.snap?.rootNginx) return null;
  const change = async () => {
    setWorking(true);
    try {
      const r = await invoke<RunResult>("engine_run", { args: ["helper", "install"], admin: true });
      if (!r.ok) s.setError(r.stderr.trim() || r.stdout.trim() || "the change failed");
    } catch (e) {
      s.setError(String(e));
    }
    await s.reload();
    setWorking(false);
  };
  return (
    <div className="card dash-hint">
      <span className="tile amber"><Icon name="bolt" size={18} /></span>
      <div className="dash-hint-text">
        <div>Run nginx as you, not as root</div>
        <div className="muted small">Safer, and your sites work the same. It asks for your password one last time and restarts nginx.</div>
      </div>
      <button className="btn primary" disabled={s.busy || working} onClick={() => void change()}>
        {working ? <><span className="spinner" /> Changing…</> : "Change now"}
      </button>
    </div>
  );
}
