import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "./store";
import Dashboard from "./pages/Dashboard";
import Services from "./pages/Services";
import Sites from "./pages/Sites";
import Databases from "./pages/Databases";
import Node from "./pages/Node";
import Python from "./pages/Python";
import Logs from "./pages/Logs";
import Settings from "./pages/Settings";
import { Modal } from "./ui";
import Setup, { needsSetup, skipSetup } from "./pages/Setup";
import { useUpdater, UpdateConfirm } from "./updater";
import { Icon } from "./icons";
import type { Site } from "./types";
import { SYSTEM_SITES, siteUrl } from "./pages/sites/common";

const PAGES = [
  { key: "dashboard", title: "Dashboard", icon: "dashboard" },
  { key: "services", title: "Services", icon: "services" },
  { key: "sites", title: "Sites", icon: "globe" },
  { key: "databases", title: "Databases", icon: "database" },
  { key: "node", title: "Node", icon: "node" },
  { key: "python", title: "Python", icon: "code" },
  { key: "logs", title: "Logs", icon: "logs" },
  { key: "settings", title: "Settings", icon: "settings" },
] as const;
type PageKey = (typeof PAGES)[number]["key"];

export default function App() {
  const s = useStore();
  const u = useUpdater();
  const [page, setPage] = useState<PageKey>("dashboard");
  const [navOpen, setNavOpen] = useState(false);
  const startPage = s.info?.startPage;
  useEffect(() => {
    if (startPage && PAGES.some((p) => p.key === startPage)) setPage(startPage as PageKey);
  }, [startPage]);
  // Menu-bar links: the tools that are set up + up to 10 running sites (Rust rebuilds only on change).
  useEffect(() => {
    if (!s.snap) return;
    const url = (x: Site) => siteUrl(s.snap!.config, x);
    const tools = [["phpmyadmin", "phpMyAdmin"], ["adminer", "Adminer"], ["mailpit", "Mailpit"]]
      .map(([k, title]) => ({ site: s.snap!.sites.find((x) => x.name === k), title }))
      .filter((t) => t.site)
      .map((t) => ({ title: t.title, url: url(t.site!), kind: "tool" }));
    const sites = s.snap.sites
      .filter((x) => !SYSTEM_SITES.includes(x.name))
      .filter((x) => (x.node ? !!x.feRunning : x.python ? !!x.pyRunning : x.enabled !== false))
      .slice(0, 10)
      .map((x) => ({ title: x.domain, url: url(x), kind: "site" }));
    invoke("tray_links", { links: [...tools, ...sites] }).catch(() => undefined);
  }, [s.snap]);
  const running = s.snap?.services.filter((x) => x.running).length ?? 0;
  // Sticky: once open it stays until finished or skipped, though installs change the snapshot under it.
  const [setup, setSetup] = useState(false);
  useEffect(() => { if (needsSetup(s.snap) || s.info?.startPage === "setup") setSetup(true); }, [s.snap, s.info?.startPage]);
  const title = setup ? "Setup" : PAGES.find((p) => p.key === page)?.title ?? "";

  return (
    <div className={`shell ${navOpen ? "nav-open" : ""}`}>
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark" aria-hidden>BH</div>
          <div><div className="brand-name">BHServe</div><div className="brand-sub">Local dev server</div></div>
        </div>
        <nav>
          {PAGES.map((p) => (
            <button
              key={p.key}
              className={`nav-item ${page === p.key ? "active" : ""}`}
              onClick={() => { if (setup && !s.busy) { skipSetup(); setSetup(false); } setPage(p.key); setNavOpen(false); }}
            >
              <span className="nav-icon"><Icon name={p.icon} size={17} /></span>
              {p.title}
              {p.key === "settings" && u.available && <span className="nav-badge" title="An update is available" />}
            </button>
          ))}
        </nav>
        <div className="sidebar-foot">
          <div className="running"><span className={`dot ${running ? "on" : ""}`} /> {running} running</div>
          <button className="btn block foot-start" disabled={s.busy} onClick={() => s.control("start", "all")}><Icon name="play" size={13} /> Start All</button>
          <button className="btn block foot-stop" disabled={s.busy} onClick={() => s.control("stop", "all")}><Icon name="stop" size={13} /> Stop All</button>
          <button className="btn block foot-restart" disabled={s.busy} onClick={() => s.control("restart", "all")}><Icon name="restart" size={13} /> Restart All</button>
          <div className="ver">BHServe v{s.info?.version ?? "…"}</div>
        </div>
      </aside>
      <div className="scrim" onClick={() => setNavOpen(false)} />
      <main className="content">
        <header className="topbar">
          <button className="btn icon menu-btn" aria-label="Menu" onClick={() => setNavOpen(true)}><Icon name="menu" /></button>
          <h1>{title}</h1>
          <div className="spacer" />
          {s.note && <span className="busy-note"><span className="spinner" /> {s.note}</span>}
          <button className="btn icon" title="Refresh" aria-label="Refresh" onClick={() => s.reload()}><Icon name="restart" /></button>
        </header>
        {s.errors.map((e) => (
          <div className={`banner ${e.warn ? "warn" : "error"}`} role="alert" key={e.key}>
            <span>{e.text}</span>
            <button className="btn small" onClick={() => s.setError(null, e.key)}>Dismiss</button>
          </div>
        ))}
        {s.refreshError && <div className="banner error" role="alert"><span>Couldn't refresh: {s.refreshError}</span></div>}
        <div className="page">
          {!s.snap ? (
            <div className="empty">{s.refreshError ? "Couldn't read BHServe's state." : "Loading…"}</div>
          ) : setup ? (
            <Setup onDone={() => { setSetup(false); setPage("dashboard"); }} />
          ) : page === "dashboard" ? (
            <Dashboard go={(p) => setPage(p as PageKey)} />
          ) : page === "services" ? (
            <Services />
          ) : page === "sites" ? (
            <Sites />
          ) : page === "databases" ? (
            <Databases />
          ) : page === "node" ? (
            <Node />
          ) : page === "python" ? (
            <Python />
          ) : page === "logs" ? (
            <Logs />
          ) : (
            <Settings openSetup={() => setSetup(true)} />
          )}
        </div>
      </main>
      {u.prompt && !s.result && <UpdateConfirm onClose={u.dismissPrompt} />}
      {s.result && (
        <Modal title={s.result.title} onClose={() => s.setResult(null)}>
          <ul className="steps">
            {s.result.steps.map((st, i) => (
              <li key={i} className={st.ok === true ? "ok" : st.ok === false ? "bad" : ""}>
                <span className="mark">{st.ok === true ? "✓" : st.ok === false ? "✗" : "•"}</span> {st.text}
              </li>
            ))}
          </ul>
          <div className="modal-actions">
            <button className="btn primary" onClick={() => s.setResult(null)}>Done</button>
          </div>
        </Modal>
      )}
    </div>
  );
}
