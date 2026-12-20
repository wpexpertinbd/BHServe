import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../store";
import { shortVersion } from "../types";
import { Dot } from "../ui";

export const SYSTEM_SITES = ["phpmyadmin", "adminer", "mailpit"];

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

  return (
    <div className="stack">
      <div className="cards">
        <Card title="Web Server" on={!!web?.running} value={web?.running ? "nginx" : "stopped"}
          sub={web?.running ? `${shortVersion(web.version)} · ${sites.length} sites` : `${sites.length} sites`} />
        <Card title="PHP" on={phpRunning.length > 0} value={phpRunning.length ? phpRunning.join(", ") : "stopped"}
          sub={`${php.filter((x) => x.installed).length} installed`} />
        <Card title="Database" on={!!db?.running} value={db?.running ? (db.key === "mysql" ? "MySQL" : "MariaDB") : "stopped"}
          sub={db ? shortVersion(db.version) : "—"} />
        <Card title="Cache" on={caches.some((c) => c.running)}
          value={caches.length ? caches.filter((c) => c.running).map((c) => c.key).join(", ") || "stopped" : "none"}
          sub={`${caches.length} installed`} />
      </div>

      <section>
        <div className="section-head">
          <h3 className="group-title">Websites</h3>
          <button className="btn small" onClick={() => go("sites")}>Manage</button>
        </div>
        <div className="card list">
          {sites.length === 0 && <div className="row muted">No sites yet.</div>}
          {sites.map((site) => {
            const on = site.node ? !!site.feRunning : site.python ? !!site.pyRunning : site.enabled !== false;
            const url = `${site.secure ? "https" : "http"}://${site.domain}`;
            return (
              <div className="row" key={site.name}>
                <Dot on={on} />
                <div className="row-main">
                  <div>{site.domain}</div>
                  <div className="muted small">
                    {site.node ? "Node" : site.python ? "Python" : [site.php && site.php !== "-" ? site.php : "", site.server ?? "nginx"].filter(Boolean).join(" · ")}
                    {site.secure ? " · HTTPS" : ""}
                  </div>
                </div>
                <button className="btn small" onClick={() => openUrl(url)}>Open</button>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}

function Card({ title, value, sub, on }: { title: string; value: string; sub: string; on: boolean }) {
  return (
    <div className="card stat">
      <div className="stat-title"><Dot on={on} /> {title}</div>
      <div className="stat-value">{value}</div>
      <div className="muted small">{sub}</div>
    </div>
  );
}
