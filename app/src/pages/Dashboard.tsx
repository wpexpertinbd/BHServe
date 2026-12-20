import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../store";
import { shortVersion, type Site } from "../types";
import { Dot } from "../ui";
import { Icon, type IconName } from "../icons";
import { openFolder } from "./sites/bridge";
import "./dashboard.css";

export const SYSTEM_SITES = ["phpmyadmin", "adminer", "mailpit"];

const TOOLS: { name: string; title: string; sub: string; icon: IconName; tint: string }[] = [
  { name: "phpmyadmin", title: "phpMyAdmin", sub: "MySQL / MariaDB", icon: "database", tint: "orange" },
  { name: "adminer", title: "Adminer", sub: "All databases", icon: "table", tint: "blue" },
  { name: "mailpit", title: "Mailpit", sub: "Catch test emails", icon: "mail", tint: "violet" },
];

const SIZES = [5, 10] as const;
const SIZE_KEY = "bhserve.dashboard.pageSize";
const url = (s: Site) => `${s.secure ? "https" : "http"}://${s.domain}`;

export default function Dashboard({ go }: { go(page: string): void }) {
  const s = useStore();
  const snap = s.snap!;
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
  useEffect(() => { if (page > pages - 1) setPage(pages - 1); }, [page, pages]);
  const shown = sites.slice(page * size, page * size + size);
  const pickSize = (n: number) => { setSize(n); setPage(0); localStorage.setItem(SIZE_KEY, String(n)); };

  return (
    <div className="stack">
      <div className="cards">
        <Card icon="globe" tint="blue" title="Web Server" on={!!web?.running} value={web?.running ? "nginx" : "Stopped"}
          sub={web?.running ? `${shortVersion(web.version)} · ${sites.length} sites` : `${sites.length} sites`} />
        <Card icon="code" tint="violet" title="PHP" on={phpRunning.length > 0} value={phpRunning.length ? phpRunning.join(", ") : "Stopped"}
          sub={`${php.filter((x) => x.installed).length} installed`} />
        <Card icon="database" tint="orange" title="Database" on={!!db?.running}
          value={db?.running ? (db.key === "mysql" ? "MySQL" : "MariaDB") : db ? "Stopped" : "Not installed"}
          sub={db ? shortVersion(db.version) : "—"} />
        <Card icon="bolt" tint="amber" title="Cache" on={caches.some((c) => c.running)}
          value={caches.length ? caches.filter((c) => c.running).map((c) => c.key).join(", ") || "Stopped" : "None"}
          sub={`${caches.length} installed`} />
      </div>

      <section>
        <div className="section-head">
          <h3 className="group-title">Quick access</h3>
        </div>
        <div className="tools">
          {tools.map((t) => (
            <button key={t.name} className="card tool" disabled={!t.site}
              title={t.site ? `Open ${t.site.domain}` : `${t.title} is not set up — turn it on in Settings`}
              onClick={() => t.site && openUrl(url(t.site)).catch(() => undefined)}>
              <span className={`tile ${t.tint}`}><Icon name={t.icon} size={18} /></span>
              <span className="tool-text"><span className="tool-name">{t.title}</span><span className="muted small">{t.site ? t.sub : "Not set up"}</span></span>
            </button>
          ))}
          <button className="card tool" onClick={() => void openFolder(snap.config.sites_root, s.setError)} title={snap.config.sites_root}>
            <span className="tile amber"><Icon name="folder" size={18} /></span>
            <span className="tool-text"><span className="tool-name">Sites folder</span><span className="muted small">Open in file manager</span></span>
          </button>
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
                <Dot on={on} />
                <div className="row-main">
                  <div className="site-name">{site.domain}</div>
                  <div className="muted small">
                    {site.node ? "Node" : site.python ? "Python" : [site.php && site.php !== "-" ? site.php : "", site.server ?? "nginx"].filter(Boolean).join(" · ")}
                    {site.secure ? " · HTTPS" : ""}
                  </div>
                </div>
                <button className="btn small" onClick={() => openUrl(url(site)).catch(() => undefined)}>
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
    </div>
  );
}

function Card({ title, value, sub, on, icon, tint }: { title: string; value: string; sub: string; on: boolean; icon: IconName; tint: string }) {
  return (
    <div className="card stat">
      <div className="stat-top">
        <div className="stat-title"><Dot on={on} /> {title}</div>
        <span className={`tile ${tint}`}><Icon name={icon} size={18} /></span>
      </div>
      <div className="stat-value" title={value}>{value}</div>
      <div className="muted small">{sub}</div>
    </div>
  );
}
