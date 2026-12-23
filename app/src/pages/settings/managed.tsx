// Shared pieces for the Node and Python pages: input checks, the "managed apps" list
// (port of WebsitesPanel.swift ManagedAppsSection + the node/python WebsiteRow actions),
// the folder/command/port block (NodeAppFields) and the process-log sheet (Node/PyLogsSheet).
import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../../store";
import type { Site } from "../../types";
import { useFormRun } from "../../useFormRun";
import { useSiteActions } from "../sites/actions";
import { openInEditor, pickFolder } from "../sites/bridge";
import {
  DEFAULT_API_PATHS, cleanName, dirError, hasBackend, isAbsPath, nameError, nodeRunning, oneLine, pathExample, siteUrl, validApiPaths, validPort,
} from "../sites/common";
import { Confirm, Dot, Modal, MenuPanel } from "../../ui";
import "../settings.css";
import { Icon } from "../../icons";

/** Close a popup menu on any click outside it (no hover-only dismissal). */
export function useOutside(open: boolean, close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const h = (e: MouseEvent) => { if (ref.current && !ref.current.contains(e.target as Node)) close(); };
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, [open, close]);
  return ref;
}

// ── managed-apps list (title + count + per-page + search + Add, rows, pager) ────────────────
export function ManagedApps({ title, apps, emptyText, addLabel, onAdd }: {
  title: string; apps: Site[]; emptyText: string; addLabel: string; onAdd(): void;
}) {
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  // TODO(bridge): Swift reads the default page size from Settings › "Apps per page" (UserDefaults);
  // there is no shared preference store in the Tauri app yet, so the default is 15 (Swift's default).
  const [perPage, setPerPage] = useState(15);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? apps.filter((a) => a.name.toLowerCase().includes(q) || a.domain.toLowerCase().includes(q)) : apps;
  }, [apps, query]);
  const pages = Math.max(1, Math.ceil(filtered.length / perPage));
  useEffect(() => { setPage(0); }, [query, perPage]);
  useEffect(() => { if (page > pages - 1) setPage(pages - 1); }, [page, pages]);
  const shown = filtered.slice(page * perPage, page * perPage + perPage);

  return (
    <section>
      <div className="pg-head">
        <h3 className="group-title pg-head-title">
          {title} {apps.length > 0 && <span className="muted small">{apps.length}</span>}
        </h3>
        {apps.length > 0 && (
          <>
            <select className="pg-input pg-narrow" aria-label="Show per page" value={perPage}
              onChange={(e) => setPerPage(Number(e.target.value))}>
              {[10, 15, 25, 50, 100].map((n) => <option key={n} value={n}>Show {n}</option>)}
            </select>
            <input className="pg-input pg-search" type="search" placeholder="Search" value={query}
              onChange={(e) => setQuery(e.target.value)} />
          </>
        )}
        <button className="btn small primary" onClick={onAdd}>+ {addLabel}</button>
      </div>
      {apps.length === 0 ? (
        <p className="muted pg-note">{emptyText}</p>
      ) : filtered.length === 0 ? (
        <p className="muted pg-note">No apps match “{query}”.</p>
      ) : (
        <>
          <div className="card list">{shown.map((a) => <AppRow key={a.name} site={a} />)}</div>
          {pages > 1 && (
            <div className="pg-pager">
              <button className="btn small" disabled={page === 0} onClick={() => setPage(page - 1)}>‹ Prev</button>
              <span className="muted small">Page</span>
              <input className="pg-input pg-page" inputMode="numeric" aria-label="Go to page" value={page + 1}
                onChange={(e) => {
                  const n = parseInt(e.target.value, 10);
                  if (!Number.isNaN(n)) setPage(Math.min(pages, Math.max(1, n)) - 1);
                }} />
              <span className="muted small">of {pages}</span>
              <button className="btn small" disabled={page >= pages - 1} onClick={() => setPage(page + 1)}>Next ›</button>
            </div>
          )}
        </>
      )}
    </section>
  );
}

function AppRow({ site }: { site: Site }) {
  const s = useStore();
  const act = useSiteActions();
  const [menu, setMenu] = useState(false);
  const [askRemove, setAskRemove] = useState(false);
  const [logs, setLogs] = useState(false);
  const [editing, setEditing] = useState(false);
  const [envPart, setEnvPart] = useState<"fe" | "be" | null>(null);
  const ref = useOutside(menu, () => setMenu(false));
  const node = !!site.node;
  const verb = node ? "nodesite" : "pysite";
  const running = node ? nodeRunning(site) : !!site.pyRunning;
  const dir = (node ? site.feDir : site.pyDir) ?? "";
  const ports = node
    ? [site.fePort ? `fe :${site.fePort}` : "", hasBackend(site) && site.bePort ? `be :${site.bePort}` : ""].filter(Boolean).join("  ")
    : site.pyPort ? `:${site.pyPort}` : "python";
  const pick = (fn: () => void) => () => { setMenu(false); fn(); };
  const npm = (part: "fe" | "be") =>
    s.runUser(["nodesite", "npm", site.name, part], `npm install — ${site.name}/${part}… (can take a minute)`);

  return (
    <div className="row pg-app-row">
      <Dot on={running} idle />
      <div className="row-main">
        <div>{site.name}</div>
        <div className="muted small">{site.domain}</div>
      </div>
      <span className={`pg-badge ${node ? "node" : "py"}`}>{node ? "node" : "python"}</span>
      <span className="pg-badge mono">{ports}</span>
      <div className="pg-actions">
        <button className="btn small" onClick={() => openUrl(siteUrl(s.snap?.config, site)).catch((e) => s.setError(String(e)))}>Open</button>
        {running ? (
          <button className="btn small" disabled={s.busy}
            onClick={() => s.runUser([verb, "stop", site.name], `stopping ${site.name}…`)}>Stop</button>
        ) : (
          <button className="btn small go" disabled={s.busy}
            onClick={() => s.runUser([verb, "start", site.name], `starting ${site.name}…`)}>Start</button>
        )}
        <button className="btn small" disabled={s.busy}
          onClick={() => s.runUser([verb, "restart", site.name], `restarting ${site.name}…`)}>Restart</button>
        <div className="menu-wrap" ref={ref}>
          <button className="btn icon" aria-label="More" disabled={s.busy} onClick={() => setMenu(!menu)}><Icon name="more" /></button>
          {menu && (
            <MenuPanel>
              <button onClick={pick(() => setLogs(true))}>{node ? "Process logs" : "Process log"}</button>
              {dir && <button onClick={pick(() => { invoke("open_folder", { path: dir }).catch((e) => s.setError(String(e))); })}>
                {node ? "Open frontend folder" : "Open app folder"}</button>}
              {dir && <button onClick={pick(() => openInEditor(dir, s.setError))}>Open in code editor</button>}
              {dir && <button onClick={pick(() => {
                invoke<void>("open_terminal", { path: dir }).catch((e) => s.setError(String(e)));
              })}>Open terminal here</button>}
              {node && <button onClick={pick(() => setEditing(true))}>Edit config (ports/commands)</button>}
              {node && <button onClick={pick(() => setEnvPart("fe"))}>Edit frontend .env</button>}
              {node && <button onClick={pick(() => npm("fe"))}>npm install (frontend)</button>}
              {node && hasBackend(site) && <button onClick={pick(() => setEnvPart("be"))}>Edit backend .env</button>}
              {node && hasBackend(site) && <button onClick={pick(() => npm("be"))}>npm install (backend)</button>}
              {!node && (site.pyVenv ?? "yes") === "yes" && (
                <button onClick={pick(() => s.runUser(["pysite", "pip", site.name], `pip install — ${site.name}… (can take a minute)`))}>
                  pip install (requirements.txt)</button>
              )}
              {/* Skipped here: "Manage subdomains…" lives with the Sites page port. */}
              <button className="danger" onClick={pick(() => setAskRemove(true))}>Delete</button>
            </MenuPanel>
          )}
        </div>
      </div>
      {askRemove && (
        <Confirm
          title={`Remove “${site.name}”?`}
          body="Project files are kept on disk."
          action={`Remove ${site.name}`}
          onNo={() => setAskRemove(false)}
          onYes={() => void (node ? act.removeNodeSite(site.name) : act.removePySite(site.name))}
        />
      )}
      {logs && <LogsModal site={site} onClose={() => setLogs(false)} />}
      {editing && <NodeAppModal edit={site} onClose={() => setEditing(false)} />}
      {envPart && <EnvModal site={site} part={envPart} onClose={() => setEnvPart(null)} />}
    </div>
  );
}

/** Node/PyLogsSheet: `logs node-<name>-fe|be.log` or `logs py-<name>.log`, last 400 lines. */
function LogsModal({ site, onClose }: { site: Site; onClose(): void }) {
  const s = useStore();
  const [part, setPart] = useState<"fe" | "be">("fe");
  const [text, setText] = useState("");
  const [loading, setLoading] = useState(true);
  const file = site.node ? `node-${site.name}-${part}.log` : `py-${site.name}.log`;
  const load = async () => {
    setLoading(true);
    try {
      const r = await s.query(["logs", file, "400"]);
      setText((r.ok ? r.stdout : r.stderr || r.stdout).trimEnd());
    } catch (e) {
      setText(String(e));
    }
    setLoading(false);
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { load(); }, [file]);
  return (
    <Modal title={`Logs — ${site.name}`} onClose={onClose}>
      <div className="pg-head">
        {site.node && (
          <div className="pg-seg" role="tablist">
            <button className={part === "fe" ? "on" : ""} onClick={() => setPart("fe")}>Frontend</button>
            {hasBackend(site) && <button className={part === "be" ? "on" : ""} onClick={() => setPart("be")}>Backend</button>}
          </div>
        )}
        <span className="spacer" />
        <button className="btn small" disabled={loading} onClick={load}>Refresh</button>
      </div>
      <pre className="pg-log mono">{loading ? "Loading…" : text || "(no log yet)"}</pre>
      <div className="modal-actions"><button className="btn" onClick={onClose}>Done</button></div>
    </Modal>
  );
}

/** Frontend / backend folder + command + port block (NodeAppFields). */
export function AppFields({ title, dir, cmd, port, cmdHint, startDir, onDir, onCmd, onPort }: {
  title: string; dir: string; cmd: string; port: string; cmdHint: string;
  /** Where "Choose…" starts when the field is empty (Python: the sites root, as Swift). */
  startDir?: string;
  onDir(v: string): void; onCmd(v: string): void; onPort(v: string): void;
}) {
  const os = useStore().info?.os;
  const [pickErr, setPickErr] = useState<string | null>(null);
  return (
    <fieldset className="pg-fields">
      <legend>{title}</legend>
      <div className="pg-inline">
        <input className="pg-input mono pg-grow" placeholder={pathExample(os)} value={dir} spellCheck={false}
          onChange={(e) => onDir(e.target.value)} />
        <button type="button" className="btn" onClick={async () => {
          setPickErr(null);
          const p = await pickFolder(isAbsPath(dir, os) ? dir : startDir, setPickErr);
          if (p) onDir(p);
        }}>Choose…</button>
      </div>
      {pickErr && <div className="pg-warn small">{pickErr}</div>}
      <div className="pg-inline">
        <input className="pg-input mono pg-grow" placeholder={cmdHint} value={cmd} spellCheck={false}
          onChange={(e) => onCmd(e.target.value)} />
        <input className="pg-input pg-port" placeholder="port" inputMode="numeric" value={port}
          onChange={(e) => onPort(e.target.value.trim())} />
      </div>
    </fieldset>
  );
}

/** What a form's own work is doing, or why it failed. */
export function FormState({ form }: { form: ReturnType<typeof useFormRun> }) {
  const { note } = useStore();
  if (form.problem) return <div className="pg-warn small pg-lines" role="alert">{form.problem}</div>;
  return form.running ? <p className="busy-note pg-working" role="status"><span className="spinner" /> <span>{note ?? "Working…"} You can close this window, the work goes on.</span></p> : null;
}

/** AddNodeAppSheet (edit == undefined) and EditNodeSheet (edit = the site). */
export function NodeAppModal({ edit, onClose }: { edit?: Site; onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const form = useFormRun(onClose);
  const os = s.info?.os;
  const tld = s.snap?.config.tld ?? "test";
  const [name, setName] = useState(edit?.name ?? "");
  const [feDir, setFeDir] = useState(edit?.feDir ?? "");
  const [feCmd, setFeCmd] = useState(edit?.feCmd ?? "npm run dev");
  const [fePort, setFePort] = useState(edit ? edit.fePort ?? "" : "3000");
  const [beDir, setBeDir] = useState(edit?.beDir ?? "");
  const [beCmd, setBeCmd] = useState(edit?.beCmd ?? "");
  const [bePort, setBePort] = useState(edit?.bePort ?? "");
  const [apiPaths, setApiPaths] = useState(edit?.apiPaths || DEFAULT_API_PATHS);

  const n = edit ? edit.name : cleanName(name);
  const withBe = beDir.trim() !== "";
  const problems: string[] = [];
  const badName = edit ? null : nameError(n, true);
  if (badName) problems.push(badName);
  for (const e of new Set([dirError(feDir, os), dirError(beDir, os)])) if (e) problems.push(e);
  if (fePort && !validPort(fePort)) problems.push("Frontend port must be a number 1–65535.");
  if (withBe && bePort && !validPort(bePort)) problems.push("Backend port must be a number 1–65535.");
  if (withBe && apiPaths.trim() && !validApiPaths(apiPaths.trim())) problems.push("API paths: words separated by | (e.g. api|storage).");
  if (![feCmd, beCmd].every(oneLine)) problems.push("Commands must be a single line.");
  const ready = !!n && feDir.trim() !== "" && validPort(fePort)
    && (!withBe || validPort(bePort)) && problems.length === 0;

  const submit = () => {
    if (ready) void form.run(async () => (!!edit || (await act.ensureSiteServices("node", "", "")))
      && act.addNodeSite({ name: n, feDir, feCmd, fePort, beDir, beCmd, bePort, apiPaths }));
  };

  return (
    <Modal title={edit ? `Edit Node site — ${edit.name}` : "Add Node app"} onClose={onClose}>
      <div className="pg-form">
        {edit ? (
          <div className="muted small">{edit.domain}</div>
        ) : (
          <div className="pg-inline">
            <input className="pg-input pg-grow" placeholder="myapp" value={name} autoFocus spellCheck={false}
              onChange={(e) => setName(e.target.value)} />
            <span className="muted">.{tld}</span>
          </div>
        )}
        <AppFields title="Frontend" dir={feDir} cmd={feCmd} port={fePort} cmdHint="run command (e.g. npm run dev)"
          onDir={setFeDir} onCmd={setFeCmd} onPort={setFePort} />
        <AppFields title={edit ? "Backend (optional)" : "Backend / API (optional)"} dir={beDir} cmd={beCmd} port={bePort}
          cmdHint="run command (e.g. php artisan serve --port 8000)" onDir={setBeDir} onCmd={setBeCmd} onPort={setBePort} />
        {withBe && (
          <label className="pg-label">
            <span className="small muted">API paths → backend</span>
            <input className="pg-input mono" placeholder="api|storage|…" value={apiPaths} spellCheck={false}
              onChange={(e) => setApiPaths(e.target.value)} />
          </label>
        )}
        {problems.map((p) => <div key={p} className="pg-warn small">{p}</div>)}
        <FormState form={form} />
      </div>
      <div className="modal-actions">
        <button className="btn" onClick={onClose}>{form.running ? "Close" : "Cancel"}</button>
        <button className="btn primary" disabled={!ready || s.busy || form.running} onClick={submit}>{edit ? "Save & Restart" : "Create"}</button>
      </div>
    </Modal>
  );
}

/** EnvEditorSheet: edit a Node app's frontend/backend `.env`; saving restarts the site. */
function EnvModal({ site, part, onClose }: { site: Site; part: "fe" | "be"; onClose(): void }) {
  const s = useStore();
  const [path, setPath] = useState<string | null>(null);
  const [content, setContent] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    invoke<{ path: string; content: string }>("env_read", { site: site.name, part })
      .then((r) => { if (live) { setPath(r.path); setContent(r.content); } })
      .catch((e) => { if (live) setErr(String(e)); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [site.name, part]);

  const save = async () => {
    if (loading || saving || path === null || s.busy) return;
    setSaving(true);
    setErr(null);
    try {
      await invoke<void>("env_write", { site: site.name, part, content });
    } catch (e) {
      setErr(String(e));
      setSaving(false);
      return;
    }
    setSaving(false);
    onClose();
    await s.runUser(["nodesite", "restart", site.name], `saving .env for ${site.name}…`);
  };

  return (
    <Modal title={`Edit .env — ${site.name} (${part === "be" ? "backend" : "frontend"})`} onClose={onClose}>
      {path && <div className="muted small mono pg-path" title={path}>{path}</div>}
      {loading ? (
        <p className="muted">Loading…</p>
      ) : (
        <textarea className="ini-editor mono" value={content} spellCheck={false} autoCorrect="off" autoCapitalize="off"
          aria-label=".env contents" disabled={path === null}
          onChange={(e) => setContent(e.target.value)}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") { e.preventDefault(); save(); }
          }} />
      )}
      {err && <div className="pg-warn small">{err}</div>}
      <div className="modal-actions pg-inline">
        <span className="muted small pg-grow">Saving restarts {site.name} so new values apply.</span>
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={loading || saving || path === null || s.busy} onClick={save}>
          {saving ? "Saving…" : "Save"}</button>
      </div>
    </Modal>
  );
}
