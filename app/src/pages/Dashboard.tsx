import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import { shortVersion, type Site } from "../types";
import { Dot } from "../ui";
import { Icon, type IconName } from "../icons";
import { openFolder } from "./sites/bridge";
import { SYSTEM_SITES, serverKind, serverName, siteUrl } from "./sites/common";
import { LoginBlockedCard, RootNginxCard } from "./MacHints";
import "./dashboard.css";

const TOOLS: { name: string; title: string; sub: string; icon: IconName; tint: string }[] = [
  { name: "phpmyadmin", title: "phpMyAdmin", sub: "MySQL / MariaDB", icon: "database", tint: "orange" },
  { name: "adminer", title: "Adminer", sub: "All databases", icon: "table", tint: "blue" },
  { name: "mailpit", title: "Mailpit", sub: "Catch test emails", icon: "mail", tint: "violet" },
];

interface Metrics {
  cpu: number; cores: number; memUsed: number; memTotal: number; diskUsed: number; diskTotal: number;
  battery: { percent: number; state: string } | null; netDown: number; netUp: number; uptime: number; ready: boolean;
}

/** Latest usage sample from the app's sampler; asked for only while the Dashboard can be seen (the sampler rests else). */
function useMetrics(): Metrics | null {
  const [m, setM] = useState<Metrics | null>(null);
  useEffect(() => {
    let live = true;
    const tick = () => {
      if (!document.hidden) void invoke<Metrics>("system_metrics").then((x) => live && setM(x)).catch(() => undefined);
    };
    tick();
    const t = window.setInterval(tick, 2000);
    document.addEventListener("visibilitychange", tick);
    return () => { live = false; window.clearInterval(t); document.removeEventListener("visibilitychange", tick); };
  }, []);
  return m;
}

const gb = (b: number) => { const g = b / 1073741824; return g >= 100 ? `${g.toFixed(0)} GB` : `${g.toFixed(1)} GB`; };
const pct = (u: number, t: number) => (t > 0 ? Math.round((u / t) * 100) : 0);
/** Bytes/second → "1.2 MB/s" (decimal units, like network tools). */
const rate = (b: number) => {
  if (b >= 1e9) return `${(b / 1e9).toFixed(1)} GB/s`;
  if (b >= 1e6) return `${(b / 1e6).toFixed(1)} MB/s`;
  if (b >= 1e3) return `${Math.round(b / 1e3)} KB/s`;
  return `${Math.round(b)} B/s`;
};

const SIZES = [5, 10] as const;
const SIZE_KEY = "bhserve.dashboard.pageSize";

export default function Dashboard({ go }: { go(page: string): void }) {
  const s = useStore();
  const snap = s.snap!;
  const open = (x: Site) => void openUrl(siteUrl(snap.config, x)).catch((e) => s.setError(String(e)));
  const m = useMetrics();
  const os = s.info?.os;
  const machine = os === "macos" ? "This Mac" : "This computer";
  const svc = (k: string) => snap.services.find((x) => x.key === k);
  const web = svc("nginx");
  const php = snap.services.filter((x) => x.role === "php");
  const phpRunning = php.filter((x) => x.running).map((x) => x.key.replace("php@", ""));
  const db = snap.services.find((x) => (x.key === "mariadb" || x.key === "mysql") && x.installed);
  const caches = snap.services.filter((x) => x.role === "cache" && x.installed);
  const sites = snap.sites.filter((x) => !SYSTEM_SITES.includes(x.name));
  const tools = TOOLS.map((t) => ({ ...t, site: snap.sites.find((x) => x.name === t.name) }));

  const [size, setSize] = useState<number>(() => {
    const v = Number(localStorage.getItem(SIZE_KEY));
    return (SIZES as readonly number[]).includes(v) ? v : 5;
  });
  const [page, setPage] = useState(0);
  const pages = Math.max(1, Math.ceil(sites.length / size));
  const siteCount = `${sites.length} site${sites.length === 1 ? "" : "s"}`;
  useEffect(() => { if (page > pages - 1) setPage(pages - 1); }, [page, pages]);
  const shown = sites.slice(page * size, page * size + size);
  const pickSize = (n: number) => { setSize(n); setPage(0); localStorage.setItem(SIZE_KEY, String(n)); };

  return (
    <div className="stack">
      <div className="cards">
        <Card icon="globe" tint="blue" title="Web Server" on={!!web?.running} idle={!!web?.installed} value={web?.running ? "nginx" : web?.installed ? "Stopped" : "Not installed"}
          sub={web?.running ? `${shortVersion(web.version)} · ${siteCount}` : siteCount} />
        <Card icon="code" tint="violet" title="PHP" on={phpRunning.length > 0} idle={php.some((x) => x.installed)}
          value={phpRunning.length ? phpRunning.join(", ") : php.some((x) => x.installed) ? "Stopped" : "Not installed"}
          sub={`${php.filter((x) => x.installed).length} installed`} />
        <Card icon="database" tint="orange" title="Database" on={!!db?.running} idle={!!db}
          value={db?.running ? (db.key === "mysql" ? "MySQL" : "MariaDB") : db ? "Stopped" : "Not installed"}
          sub={db ? shortVersion(db.version) : "—"} />
        <Card icon="bolt" tint="amber" title="Cache" on={caches.some((c) => c.running)} idle={caches.length > 0}
          value={caches.length ? caches.filter((c) => c.running).map((c) => c.key).join(", ") || "Stopped" : "None"}
          sub={`${caches.length} installed`} />
      </div>

      {os === "linux" && web?.installed && (!snap.helper || !snap.loginitem) && <AutoStartCard />}
      <RootNginxCard />
      <LoginBlockedCard />

      <section>
        <div className="section-head">
          <h3 className="group-title">{machine}</h3>
        </div>
        <div className="cards">
          <Usage icon="cpu" tint="green" title="CPU" ready={!!m?.ready} percent={m?.cpu ?? 0}
            value={m?.ready ? `${Math.round(m.cpu)}%` : "…"} sub={m?.cores ? `${m.cores} cores` : ""} />
          <Usage icon="memory" tint="blue" title="Memory" ready={!!m?.ready} percent={m ? pct(m.memUsed, m.memTotal) : 0}
            value={m?.ready ? `${pct(m.memUsed, m.memTotal)}%` : "…"} sub={m?.ready ? `${gb(m.memUsed)} of ${gb(m.memTotal)}` : ""} />
          <Usage icon="disk" tint="violet" title="Disk" ready={!!m?.ready && m.diskTotal > 0} percent={m ? pct(m.diskUsed, m.diskTotal) : 0}
            value={m?.ready && m.diskTotal > 0 ? `${pct(m.diskUsed, m.diskTotal)}%` : "…"}
            sub={m?.ready && m.diskTotal > 0 ? `${gb(m.diskUsed)} of ${gb(m.diskTotal)} used` : ""} />
          <Usage icon="network" tint="sky" title="Network" ready={!!m?.ready}
            value={m?.ready ? `↓ ${rate(m.netDown)}` : "…"} sub={m?.ready ? `↑ ${rate(m.netUp)} upload` : ""} />
        </div>
      </section>

      <section>
        <div className="section-head">
          <h3 className="group-title">Websites <span className="count">{sites.length}</span></h3>
          <div className="dash-head-tools">
            <div className="seg" role="group" aria-label="Sites per page">
              {SIZES.map((n) => (
                <button key={n} className={size === n ? "on" : ""} aria-pressed={size === n} onClick={() => pickSize(n)}>{n}</button>
              ))}
            </div>
            <button className="btn small" onClick={() => go("sites")}>Manage</button>
          </div>
        </div>
        <div className="card list">
          {sites.length === 0 && <div className="row muted">No sites yet.</div>}
          {shown.map((site) => {
            const on = site.node ? !!site.feRunning : site.python ? !!site.pyRunning : site.enabled !== false;
            return (
              <div className="row" key={site.name}>
                <Dot on={on} idle />
                <div className="row-main">
                  <div className="site-name">{site.domain}</div>
                  <div className="muted small">
                    {site.node ? "Node" : site.python ? "Python" : [site.php && site.php !== "-" ? site.php : "", serverName(serverKind(site))].filter(Boolean).join(" · ")}
                    {site.secure ? " · HTTPS" : ""}
                  </div>
                </div>
                <button className="btn small" onClick={() => open(site)}>
                  Open <Icon name="external" size={13} />
                </button>
              </div>
            );
          })}
        </div>
        {pages > 1 && (
          <div className="dash-pager">
            <button className="btn icon small" aria-label="Previous page" disabled={page === 0} onClick={() => setPage(page - 1)}>
              <Icon name="chevronLeft" />
            </button>
            <span className="muted small">Page {page + 1} of {pages}</span>
            <button className="btn icon small" aria-label="Next page" disabled={page >= pages - 1} onClick={() => setPage(page + 1)}>
              <Icon name="chevronRight" />
            </button>
          </div>
        )}
      </section>

      <section>
        <div className="section-head">
          <h3 className="group-title">Quick access</h3>
        </div>
        <div className="tools">
          {tools.map((t) => (
            <button key={t.name} className={`card tool ${t.site ? "" : "unset"}`}
              title={t.site ? `Open ${t.site.domain}` : `Set up ${t.title} on the Services page`}
              onClick={() => (t.site ? open(t.site) : go("services"))}>
              <span className={`tile ${t.tint}`}><Icon name={t.icon} size={18} /></span>
              <span className="tool-text"><span className="tool-name">{t.title}</span><span className="muted small">{t.site ? t.sub : "Not set up · Install"}</span></span>
            </button>
          ))}
          <button className="card tool" onClick={() => void openFolder(snap.config.sites_root, s.setError)} title={snap.config.sites_root}>
            <span className="tile amber"><Icon name="folder" size={18} /></span>
            <span className="tool-text"><span className="tool-name">Sites folder</span><span className="muted small">Open in file manager</span></span>
          </button>
        </div>
      </section>
    </div>
  );
}

/** Linux, installs from before the setup wizard: services need a password at every start and stay off after a reboot. */
function AutoStartCard() {
  const s = useStore();
  const fix = async () => {
    if (!s.snap?.helper && !(await s.runUser(["helper", "install"], "turning on password-less start…"))) return;
    if (!(await s.runUser(["loginitem", "enable"], "turning on start with the computer…"))) return;
    await s.runUser(["config", "set", "autostart", "true"], "saving…");
  };
  return (
    <div className="card dash-hint">
      <span className="tile amber"><Icon name="bolt" size={18} /></span>
      <div className="dash-hint-text">
        <div>Start by itself, without passwords</div>
        <div className="muted small">One password now, then your sites come up after every restart. This opens ports 80 and up to normal users on this computer, so nginx and PHP run as you, not as root.</div>
      </div>
      <button className="btn primary" disabled={s.busy} onClick={() => void fix()}>Turn on</button>
    </div>
  );
}

function Usage({ title, value, sub, icon, tint, percent, ready, invert }: {
  title: string; value: string; sub: string; icon: IconName; tint: string; percent?: number; ready: boolean; invert?: boolean;
}) {
  const p = Math.max(0, Math.min(100, percent ?? 0));
  // High use is bad for CPU/RAM/disk; for the battery a LOW charge is the warning.
  const level = invert ? (p <= 15 ? "bad" : p <= 30 ? "warn" : "ok") : p >= 90 ? "bad" : p >= 75 ? "warn" : "ok";
  return (
    <div className="card stat">
      <div className="stat-top">
        <div className="stat-title">{title}</div>
        <span className={`tile ${tint}`}><Icon name={icon} size={18} /></span>
      </div>
      <div className="stat-value">{value}</div>
      {percent !== undefined && (
        <div className={`meter ${ready ? level : ""}`} role="progressbar" aria-label={title} aria-valuenow={Math.round(p)} aria-valuemin={0} aria-valuemax={100}>
          <span style={{ width: `${ready ? p : 0}%` }} />
        </div>
      )}
      <div className="muted small">{sub || "\u00a0"}</div>
    </div>
  );
}

function Card({ title, value, sub, on, idle, icon, tint }: { title: string; value: string; sub: string; on: boolean; idle: boolean; icon: IconName; tint: string }) {
  return (
    <div className="card stat">
      <div className="stat-top">
        <div className="stat-title"><Dot on={on} idle={idle} /> {title}</div>
        <span className={`tile ${tint}`}><Icon name={icon} size={18} /></span>
      </div>
      <div className="stat-value" title={value}>{value}</div>
      <div className="muted small">{sub}</div>
    </div>
  );
}
