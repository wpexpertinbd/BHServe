// Site sheets — ports of AddSiteSheet (SitesView.swift), RemoveSiteSheet (SiteActionUI.swift),
// SubdomainsSheet / ShareSheet / SiteLogsSheet (WebsitesPanel.swift) and EditNodeSheet /
// NodeLogsSheet / PyLogsSheet / NodeAppFields (NodeSiteUI.swift).
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../../store";
import type { Site } from "../../types";
import { Modal, MenuPanel } from "../../ui";
import { useSiteActions } from "./actions";
import { envRead, envWrite, pickFolder } from "./bridge";
import "../sites.css";
import { Icon } from "../../icons";
import {
  DEFAULT_API_PATHS, cleanName, hasBackend, missingForSite, nameError, nginxRunning, phpChoices,
  rootError, tunnelUrl, validPort, validSubdomain, type Requirement,
} from "./common";

/** Click-to-open menu (never hover-only); closes on outside click, Escape or picking an item. */
export function Menu({ label, children, disabled }: { label: ReactNode; children: (close: () => void) => ReactNode; disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent | TouchEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", down);
    document.addEventListener("touchstart", down);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      document.removeEventListener("touchstart", down);
      window.removeEventListener("keydown", key);
    };
  }, [open]);
  return (
    <div className="menu-wrap" ref={ref}>
      <button className="circle gray" aria-label="More actions" title="More actions" aria-expanded={open}
        disabled={disabled} onClick={() => setOpen(!open)}>{label}</button>
      {open && <MenuPanel className="site-menu" role="menu">{children(() => setOpen(false))}</MenuPanel>}
    </div>
  );
}

const Field = ({ label, children }: { label: string; children: ReactNode }) => (
  <label className="sx-field"><span className="muted small">{label}</span>{children}</label>
);
const Err = ({ text }: { text: string | null }) => (text ? <div className="sx-err small">{text}</div> : null);

/** Path text field + "Choose…" (native folder picker, bhChooseFolder). Starts at the typed path when it
 *  is one, else at `start`. */
function PathInput({ value, onChange, placeholder, start, autoFocus }: {
  value: string; onChange(v: string): void; placeholder: string; start?: string; autoFocus?: boolean;
}) {
  const s = useStore();
  const choose = async () => {
    const from = value.trim().startsWith("/") ? value.trim() : start;
    const p = await pickFolder(from, s.setError);
    if (p) onChange(p);
  };
  return (
    <div className="sx-name">
      <input className="sx-input mono" placeholder={placeholder} value={value} autoFocus={autoFocus} onChange={(e) => onChange(e.target.value)} />
      <button type="button" className="btn" onClick={() => void choose()}>Choose…</button>
    </div>
  );
}

/** Folder + command + port block (NodeAppFields). */
export function NodeAppFields({ title, dir, cmd, port, setDir, setCmd, setPort }: {
  title: string; dir: string; cmd: string; port: string;
  setDir(v: string): void; setCmd(v: string): void; setPort(v: string): void;
}) {
  return (
    <fieldset className="sx-box">
      <legend className="small">{title}</legend>
      <PathInput placeholder="/path/to/app" value={dir} onChange={setDir} />
      <div className="sx-pair">
        <input className="sx-input mono" placeholder="run command (e.g. npm run dev)" value={cmd} onChange={(e) => setCmd(e.target.value)} />
        <input className="sx-input mono sx-port" placeholder="port" inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value)} />
      </div>
      {dir.trim() !== "" && !dir.trim().startsWith("/") && <Err text="Use an absolute folder path (starting with /)." />}
      {port.trim() !== "" && !validPort(port) && <Err text="Port must be a number from 1 to 65535." />}
    </fieldset>
  );
}

const absDir = (d: string) => d.trim().startsWith("/");
const nodeFieldsOk = (feDir: string, fePort: string, beDir: string, bePort: string) =>
  absDir(feDir) && validPort(fePort) && (beDir.trim() === "" || (absDir(beDir) && validPort(bePort)));

// ───────────────────────── Add Site ─────────────────────────
export function AddSiteSheet({ onClose }: { onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const snap = s.snap;
  const tld = snap?.config.tld ?? "test";
  const choices = phpChoices(snap);
  const defPhp = snap?.config.default_php?.startsWith("php") ? snap.config.default_php : choices[0] ?? "php@8.5";

  const [name, setName] = useState("");
  const [type, setType] = useState("php");
  const [php, setPhp] = useState(defPhp);
  const [server, setServer] = useState("nginx");
  const [rootMode, setRootMode] = useState<"default" | "custom">("default");
  const [customRoot, setCustomRoot] = useState("");
  const [https, setHttps] = useState(true);
  const [feDir, setFeDir] = useState(""); const [feCmd, setFeCmd] = useState("npm run dev"); const [fePort, setFePort] = useState("");
  const [beDir, setBeDir] = useState(""); const [beCmd, setBeCmd] = useState(""); const [bePort, setBePort] = useState("");
  const [apiPaths, setApiPaths] = useState(DEFAULT_API_PATHS);
  const [pyDir, setPyDir] = useState(""); const [pyPort, setPyPort] = useState("");
  const [pyCmd, setPyCmd] = useState("python app.py"); const [pyVenv, setPyVenv] = useState(true);
  const [missing, setMissing] = useState<Requirement[] | null>(null);

  const isNode = type === "node", isPython = type === "python", isApp = isNode || isPython;
  const clean = cleanName(name);
  const nErr = nameError(clean, isApp);
  const rErr = rootMode === "custom" ? rootError(customRoot) : null;
  const defaultRoot = `${snap?.config.sites_root ?? "~/BHServe/www"}/${clean || "<name>"}`;

  const ready =
    clean !== "" && !nErr &&
    (isNode ? nodeFieldsOk(feDir, fePort, beDir, bePort)
      : isPython ? absDir(pyDir) && validPort(pyPort)
        : php !== "" && (rootMode === "default" || (customRoot.trim().startsWith("/") && !rErr)));

  const perform = (ensureFirst: boolean) => {
    const n = clean, p = php, sv = server, t = type, h = https;
    const r = rootMode === "custom" ? customRoot.trim() : null;
    const node = { name: n, feDir: feDir.trim(), feCmd, fePort, beDir: beDir.trim(), beCmd, bePort, apiPaths };
    const py = { dir: pyDir.trim(), port: pyPort, cmd: pyCmd, venv: pyVenv };
    onClose(); // the sheet closes at once, like the Swift dismiss(); progress shows in the top bar
    void (async () => {
      if (ensureFirst) await act.ensureSiteServices(t, p, sv);
      if (t === "node") await act.addNodeSite(node);
      else if (t === "python") await act.addPySite(n, py.dir, py.port, py.cmd, py.venv);
      else await act.addSite(n, p, sv, t, r, h);
    })();
  };

  const add = () => {
    if (!ready || s.busy) return;
    const m = missingForSite(snap, type, php, server);
    if (m.length === 0) perform(false);
    else setMissing(m);
  };

  if (missing) {
    return (
      <Modal title="Install required services?" onClose={() => setMissing(null)}>
        <p className="muted">
          ‘{clean}’ needs these installed and running: {missing.map((m) => m.label).join(", ")}. Install &amp; start them, then create the site?
        </p>
        <div className="modal-actions">
          <button className="btn" onClick={() => setMissing(null)}>Cancel</button>
          <button className="btn primary" onClick={() => perform(true)}>Install &amp; continue</button>
        </div>
      </Modal>
    );
  }

  return (
    <Modal title="Add Site" onClose={onClose}>
      <form className="sx-form" onSubmit={(e) => { e.preventDefault(); add(); }}>
        <div className="sx-name">
          <input className="sx-input" autoFocus placeholder="name" value={name} onChange={(e) => setName(e.target.value)}
            autoCapitalize="off" autoCorrect="off" spellCheck={false} />
          <span className="muted">.{tld}</span>
        </div>
        <Err text={nErr} />

        <Field label="Type">
          <select className="sx-input" value={type} onChange={(e) => setType(e.target.value)}>
            <option value="wordpress">WordPress</option>
            <option value="php">PHP</option>
            <option value="laravel">Laravel</option>
            <option value="others">Others (static)</option>
            <option value="node">Node app</option>
            <option value="python">Python app</option>
          </select>
        </Field>

        {isNode ? (
          <>
            <p className="muted small">A managed Node app: a frontend (e.g. Next.js) plus an optional backend/API (e.g. Laravel). BHServe runs both and reverse-proxies them at the domain.</p>
            <NodeAppFields title="Frontend" dir={feDir} cmd={feCmd} port={fePort} setDir={setFeDir} setCmd={setFeCmd} setPort={setFePort} />
            <NodeAppFields title="Backend / API (optional)" dir={beDir} cmd={beCmd} port={bePort} setDir={setBeDir} setCmd={setBeCmd} setPort={setBePort} />
            {beDir.trim() !== "" && (
              <Field label="API paths → backend">
                <input className="sx-input mono" placeholder="api|storage|…" value={apiPaths} onChange={(e) => setApiPaths(e.target.value)} />
              </Field>
            )}
          </>
        ) : isPython ? (
          <>
            <p className="muted small">A managed Python web app (Flask / Django / FastAPI / Gunicorn / Uvicorn). BHServe supervises the process on a port and reverse-proxies it at the domain. Your run command can use $PORT.</p>
            <PathInput placeholder="/path/to/app" value={pyDir} onChange={setPyDir} start={snap?.config.sites_root} />
            {pyDir.trim() !== "" && !absDir(pyDir) && <Err text="Use an absolute folder path (starting with /)." />}
            <Field label="Run command">
              <input className="sx-input mono" placeholder="uvicorn main:app --port $PORT" value={pyCmd} onChange={(e) => setPyCmd(e.target.value)} />
            </Field>
            <Field label="Port">
              <input className="sx-input mono sx-port" placeholder="8001" inputMode="numeric" value={pyPort} onChange={(e) => setPyPort(e.target.value)} />
            </Field>
            {pyPort.trim() !== "" && !validPort(pyPort) && <Err text="Port must be a number from 1 to 65535." />}
            <label className="sx-check"><input type="checkbox" checked={pyVenv} onChange={(e) => setPyVenv(e.target.checked)} /> Create a virtualenv (.venv) for this app</label>
            <p className="muted small">{pyVenv ? "Run “pip install (requirements.txt)” from the app’s ••• menu after adding." : "No virtualenv — the app runs with the system/Homebrew Python."}</p>
          </>
        ) : (
          <>
            <p className="muted small">
              {type === "wordpress" ? "Creates a database, downloads WordPress, and pre-fills wp-config (DB user root, no password). Just finish the title + admin step."
                : type === "php" ? "Creates a database named after the site (DB user root, no password)."
                  : type === "laravel" ? "Creates a database named after the site; vhost points to site/public (DB user root, no password)."
                    : "Just sets up the domain — no database."}
            </p>
            <Field label="PHP version">
              <select className="sx-input" value={php} onChange={(e) => setPhp(e.target.value)}>
                {!choices.includes(php) && <option value={php}>{php}</option>}
                {choices.map((p) => <option key={p} value={p}>{p}</option>)}
              </select>
            </Field>
            <Field label="Web server">
              <select className="sx-input" value={server} onChange={(e) => setServer(e.target.value)}
                title="nginx serves PHP on its own — all you need for PHP/WordPress. Apache is only for sites needing native .htaccess; it runs behind nginx, so choosing it uses nginx too.">
                <option value="nginx">nginx (serves PHP)</option>
                <option value="apache">Apache (+ nginx, for .htaccess)</option>
              </select>
            </Field>
            {server === "apache" && <p className="muted small">Apache runs behind nginx for native .htaccess support — BHServe will use both.</p>}
            <Field label="Site root">
              <select className="sx-input" value={rootMode} onChange={(e) => setRootMode(e.target.value as "default" | "custom")}>
                <option value="default">Default folder</option>
                <option value="custom">Custom folder…</option>
              </select>
            </Field>
            {rootMode === "default" ? (
              <div className="muted small mono ellipsis" title={defaultRoot}>{defaultRoot}</div>
            ) : (
              <>
                <PathInput placeholder="/path/to/site" value={customRoot} onChange={setCustomRoot} start={snap?.config.sites_root} />
                <Err text={rErr} />
              </>
            )}
            <label className="sx-check"><input type="checkbox" checked={https} onChange={(e) => setHttps(e.target.checked)} /> Enable HTTPS (trusted local certificate)</label>
          </>
        )}

        {clean !== "" && !nErr && (
          <div className="muted small ellipsis">ⓘ Will be served at {isApp || https ? "https" : "http"}://{clean}.{tld}</div>
        )}
        <div className="modal-actions">
          <button type="button" className="btn" onClick={onClose}>Cancel</button>
          <button type="submit" className="btn primary" disabled={!ready || s.busy}>Add</button>
        </div>
      </form>
    </Modal>
  );
}

// ───────────────────────── Remove (PHP site, with purge) ─────────────────────────
export function RemoveSiteSheet({ site, onClose }: { site: Site; onClose(): void }) {
  const act = useSiteActions();
  const [purge, setPurge] = useState(false);
  return (
    <Modal title="Remove site" onClose={onClose}>
      <p className="muted">Remove ‘{site.name}’? By default this removes only the site mapping and keeps your files and database.</p>
      <label className="sx-check"><input type="checkbox" checked={purge} onChange={(e) => setPurge(e.target.checked)} /> Also delete the site files and drop its database</label>
      {purge && (
        <p className="sx-warn small">⚠ This permanently deletes {site.root || "the site folder"} and the ‘{site.name}’ database. This cannot be undone.</p>
      )}
      <div className="modal-actions">
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn danger" onClick={() => { onClose(); void act.removeSite(site.name, purge); }}>
          {purge ? "Delete everything" : "Remove"}
        </button>
      </div>
    </Modal>
  );
}

// ───────────────────────── Edit Node .env (EnvEditorSheet) ─────────────────────────
// Saving restarts the site so new values (including ports) apply. A missing .env loads as "" and is
// created on save.
export function EnvEditorSheet({ site, part, onClose }: { site: Site; part: "fe" | "be"; onClose(): void }) {
  const s = useStore();
  const [content, setContent] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let live = true;
    envRead(site.name, part)
      .then((r) => { if (live) { setPath(r.path); setContent(r.content); } })
      .catch((e) => { if (live) setErr(String(e)); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [site.name, part]);

  const canSave = !loading && path !== null && !s.busy && !saving;
  const save = async () => {
    if (!canSave) return;
    setSaving(true);
    setErr(null);
    try {
      await envWrite(site.name, part, content);
    } catch (e) {
      setErr(String(e)); // stay open so nothing typed is lost
      setSaving(false);
      return;
    }
    onClose();
    // AppState.saveEnv: write, then `nodesite restart` so the new values apply.
    await s.runUser(["nodesite", "restart", site.name], `saving .env for ${site.name}…`);
  };

  // Cmd/Ctrl+S saves (wherever focus is inside the window while the sheet is open).
  const saveRef = useRef(save);
  saveRef.current = save;
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") { e.preventDefault(); void saveRef.current(); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, []);

  return (
    <Modal title={`Edit .env — ${site.name} (${part === "be" ? "backend" : "frontend"})`} onClose={onClose}>
      {path && <div className="muted small mono ellipsis" title={path}>{path}</div>}
      {loading ? (
        <p className="muted sx-gap">Loading…</p>
      ) : path !== null && (
        <textarea className="ini-editor mono sx-gap" spellCheck={false} autoCapitalize="off" autoCorrect="off"
          aria-label=".env contents" value={content} onChange={(e) => setContent(e.target.value)} />
      )}
      <Err text={err} />
      <div className="modal-actions sx-env-actions">
        <span className="muted small">Saving restarts {site.name} so new values apply.</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={!canSave} onClick={() => void save()}>{saving ? "Saving…" : "Save"}</button>
      </div>
    </Modal>
  );
}

// ───────────────────────── Subdomains ─────────────────────────
export function SubdomainsSheet({ site, onClose }: { site: Site; onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const [value, setValue] = useState("");
  const scheme = site.secure ? "https" : "http";
  const v = value.trim().toLowerCase();
  const bad = v !== "" && !validSubdomain(v);
  const aliases = site.aliases ?? [];
  return (
    <Modal title="Subdomains" onClose={onClose}>
      <div className="muted small ellipsis">{site.domain}</div>
      <form className="sx-name sx-gap" onSubmit={(e) => { e.preventDefault(); if (v && !bad && !s.busy) { setValue(""); void act.addSubdomain(site.name, v); } }}>
        <input className="sx-input" placeholder={`api or api.${site.domain}`} value={value} onChange={(e) => setValue(e.target.value)}
          autoCapitalize="off" autoCorrect="off" spellCheck={false} />
        <button type="submit" className="btn primary" disabled={!v || bad || s.busy}>Add</button>
      </form>
      <Err text={bad ? "Use lowercase letters, digits, hyphens and dots." : null} />
      {aliases.length === 0 ? (
        <p className="muted">No subdomains yet.</p>
      ) : (
        <div className="card list sx-gap">
          {aliases.map((alias) => (
            <div className="row" key={alias}>
              <div className="row-main">
                <button className="linkish" onClick={() => openUrl(`${scheme}://${alias}`)}>{scheme}://{alias}</button>
              </div>
              <button className="btn small danger" disabled={s.busy} onClick={() => act.removeSubdomain(site.name, alias)}>⊖ Remove</button>
            </div>
          ))}
        </div>
      )}
      <div className="modal-actions"><button className="btn" onClick={onClose}>Close</button></div>
    </Modal>
  );
}

// ───────────────────────── Share (Cloudflare quick tunnel) ─────────────────────────
export function ShareSheet({ site, onClose }: { site: Site; onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const [copied, setCopied] = useState(false);
  const url = tunnelUrl(site);
  const nginxUp = nginxRunning(s.snap);
  const copy = async (u: string) => {
    try {
      await navigator.clipboard.writeText(u);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1200);
    } catch {
      s.setError("Couldn't copy the link — select it and copy it by hand.");
    }
  };
  return (
    <Modal title={`Share “${site.name}” publicly`} onClose={onClose}>
      <p className="muted small">Cloudflare Tunnel gives this site a temporary public <b>https</b> address — no account or port-forwarding. The link works while sharing is on.</p>
      {!s.snap?.cloudflared ? (
        <>
          <p className="muted">cloudflared isn't installed yet.</p>
          <button className="btn go" disabled={s.busy} onClick={() => act.installCloudflared()}><Icon name="download" size={14} /> Install cloudflared (Homebrew)</button>
        </>
      ) : url ? (
        <>
          <p className="sx-ok small">● Live — anyone with this link can reach your site.</p>
          <div className="sx-name">
            <input className="sx-input mono" readOnly value={url} onFocus={(e) => e.currentTarget.select()} />
            <button className="btn icon" title="Copy link" aria-label="Copy link" onClick={() => copy(url)}><Icon name={copied ? "check" : "copy"} /></button>
            <button className="btn icon" title="Open link" aria-label="Open link" onClick={() => openUrl(url)}><Icon name="external" /></button>
          </div>
          <button className="btn danger sx-gap" disabled={s.busy} onClick={() => act.stopTunnel(site.name)}><Icon name="stop" size={13} /> Stop sharing</button>
        </>
      ) : (
        <>
          {!nginxUp && <p className="sx-warn small">⚠ Start nginx first — the tunnel forwards to your local server.</p>}
          <button className="btn primary" disabled={s.busy || !nginxUp} onClick={() => act.startTunnel(site.name)}>
            {s.busy ? "Starting…" : "Start sharing"}
          </button>
        </>
      )}
      <div className="modal-actions"><button className="btn" onClick={onClose}>Close</button></div>
    </Modal>
  );
}

// ───────────────────────── Logs (site error/access, Node fe/be, Python) ─────────────────────────
export function LogsSheet({ site, mode, onClose }: { site: Site; mode: "php" | "node" | "python"; onClose(): void }) {
  const s = useStore();
  const tabs: { key: string; label: string }[] =
    mode === "php" ? [{ key: "error", label: "Error" }, { key: "access", label: "Access" }]
      : mode === "node" ? [{ key: "fe", label: "Frontend" }, ...(hasBackend(site) ? [{ key: "be", label: "Backend" }] : [])]
        : [];
  const [tab, setTab] = useState(tabs[0]?.key ?? "");
  const [content, setContent] = useState("Loading…");
  const file = mode === "php" ? `${site.name}-${tab}.log` : mode === "node" ? `node-${site.name}-${tab}.log` : `py-${site.name}.log`;
  const { query } = s;
  const load = useCallback(async () => {
    try {
      const r = await query(["logs", file, "400"]); // read-only
      const text = r.ok ? r.stdout : "";
      setContent(text.trim() === ""
        ? (mode === "php" ? `(empty — no ${tab} entries yet)` : "(no log yet)")
        : text);
    } catch (e) {
      setContent(String(e));
    }
  }, [query, file, mode, tab]);
  useEffect(() => { void load(); }, [load]);
  return (
    <Modal title={mode === "php" ? `${site.name} logs` : `Logs — ${site.name}`} onClose={onClose}>
      <div className="sx-name">
        {tabs.length > 0 && (
          <div className="seg" role="tablist">
            {tabs.map((t) => (
              <button key={t.key} role="tab" aria-selected={tab === t.key} className={tab === t.key ? "on" : ""} onClick={() => setTab(t.key)}>{t.label}</button>
            ))}
          </div>
        )}
        <span className="spacer" />
        <button className="btn icon" title="Refresh" aria-label="Refresh" onClick={() => void load()}><Icon name="restart" /></button>
      </div>
      <pre className="sx-log mono">{content}</pre>
      <div className="modal-actions"><button className="btn primary" onClick={onClose}>Close</button></div>
    </Modal>
  );
}

// ───────────────────────── Edit Node site ─────────────────────────
export function EditNodeSheet({ site, onClose }: { site: Site; onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const [feDir, setFeDir] = useState(site.feDir ?? ""); const [feCmd, setFeCmd] = useState(site.feCmd ?? "npm run dev"); const [fePort, setFePort] = useState(site.fePort ?? "");
  const [beDir, setBeDir] = useState(site.beDir ?? ""); const [beCmd, setBeCmd] = useState(site.beCmd ?? ""); const [bePort, setBePort] = useState(site.bePort ?? "");
  const [apiPaths, setApiPaths] = useState(site.apiPaths ?? DEFAULT_API_PATHS);
  const ok = nodeFieldsOk(feDir, fePort, beDir, bePort);
  return (
    <Modal title={`Edit Node site — ${site.name}`} onClose={onClose}>
      <form className="sx-form" onSubmit={(e) => {
        e.preventDefault();
        if (!ok || s.busy) return;
        onClose();
        void act.addNodeSite({ name: site.name, feDir: feDir.trim(), feCmd, fePort, beDir: beDir.trim(), beCmd, bePort, apiPaths });
      }}>
        <div className="muted small ellipsis">{site.domain}</div>
        <NodeAppFields title="Frontend" dir={feDir} cmd={feCmd} port={fePort} setDir={setFeDir} setCmd={setFeCmd} setPort={setFePort} />
        <NodeAppFields title="Backend (optional)" dir={beDir} cmd={beCmd} port={bePort} setDir={setBeDir} setCmd={setBeCmd} setPort={setBePort} />
        {beDir.trim() !== "" && (
          <Field label="API paths → backend">
            <input className="sx-input mono" placeholder="api|storage|…" value={apiPaths} onChange={(e) => setApiPaths(e.target.value)} />
          </Field>
        )}
        <div className="modal-actions">
          <button type="button" className="btn" onClick={onClose}>Cancel</button>
          <button type="submit" className="btn primary" disabled={!ok || s.busy}>Save &amp; Restart</button>
        </div>
      </form>
    </Modal>
  );
}
