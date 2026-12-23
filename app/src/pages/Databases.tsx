// Port of DatabasesView.swift (+ the AppState database methods it calls).
// Passwords reach the engine ONLY via env BHSERVE_DB_PASSWORD — never argv, a URL or a log line —
// and every password field is cleared/unmounted once it has been used.
import { useCallback, useEffect, useMemo, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../store";
import { shortVersion } from "../types";
import { Confirm, Dot, Modal } from "../ui";
import { makePassword } from "./db/passwordGen";
import { useToolRun } from "./Services";
import "./databases.css";
import { Icon } from "../icons";

interface Database {
  name: string;
  engine: string; // "mysql" | "pg" | "mongodb"
  hasUser: boolean;
  user: string;
}

// macOS/Linux name it postgresql@17, Windows postgresql — take whichever the engine reports.
const DEFAULT_PG_KEY = "postgresql@17";
const engineLabel = (db: Database) => (db.engine === "pg" ? "PostgreSQL" : db.engine === "mongodb" ? "MongoDB" : "MySQL / MariaDB");
/** Our engine names → Adminer's (the ?bhs= link of engine/adminer-login.php logs in to that server at once). */
const ADMINER: Record<string, string> = { mysql: "server", pg: "pgsql", mongodb: "mongo" };

/** A web tool's address while it can be opened, else "". */
function useToolUrl() {
  const s = useStore();
  const nginx = !!s.snap?.services.some((x) => x.key === "nginx" && x.running);
  return (name: string) => {
    const t = s.snap?.sites.find((x) => x.name === name && x.enabled !== false);
    return nginx && t ? `${t.secure ? "https" : "http"}://${t.domain}/` : "";
  };
}
const adminerLink = (base: string, engine: string, db = "") =>
  `${base}?bhs=${ADMINER[engine]}${db ? `&bhsdb=${encodeURIComponent(db)}` : ""}`;
const pwEnv = (pw: string): Record<string, string> | undefined => (pw ? { BHSERVE_DB_PASSWORD: pw } : undefined);

export default function Databases() {
  const s = useStore();
  const services = s.snap?.services ?? [];
  const svc = (k: string) => services.find((x) => x.key === k);
  const installed = (k: string) => !!svc(k)?.installed;
  // The Windows engine has no PostgreSQL users (yet): no password controls for pg there.
  const pgUsers = s.info?.os !== "windows";
  const PG_KEY = services.find((x) => x.key === "postgresql" || x.key.startsWith("postgresql@"))?.key ?? DEFAULT_PG_KEY;

  const mysqlRunning = services.some((x) => (x.key === "mariadb" || x.key === "mysql") && x.running);
  const pgRunning = !!svc(PG_KEY)?.running;
  const mysqlKey = installed("mariadb") ? "mariadb" : installed("mysql") ? "mysql" : "mariadb";
  const mysqlLabel = mysqlKey === "mysql" ? "MySQL" : "MariaDB";
  const mysqlInstalled = installed("mariadb") || installed("mysql");
  const pgInstalled = installed(PG_KEY);
  const mongoInstalled = installed("mongodb");
  const mongoRunning = !!svc("mongodb")?.running;
  const anyServerRunning = mysqlRunning || pgRunning || mongoRunning;
  const engineOptions = useMemo(() => {
    const o: { tag: string; label: string }[] = [];
    if (mysqlInstalled) o.push({ tag: "mysql", label: mysqlLabel });
    if (pgInstalled) o.push({ tag: "pg", label: "PostgreSQL" });
    if (mongoInstalled) o.push({ tag: "mongodb", label: "MongoDB" });
    return o;
  }, [mysqlInstalled, pgInstalled, mongoInstalled, mysqlLabel]);

  const [databases, setDatabases] = useState<Database[]>([]);
  const [dbLoaded, setDbLoaded] = useState(false);
  const [rootStatus, setRootStatus] = useState(""); // "set" | "blank" | "unavailable" | ""
  const [newName, setNewName] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [showNewPw, setShowNewPw] = useState(false);
  const [newEngine, setNewEngine] = useState("mysql");
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  // TODO: Swift defaults this from Settings (UserDefaults "dbsPerPage"); no shared setting in the Tauri store yet.
  const [perPage, setPerPage] = useState(15);
  const [rootSheet, setRootSheet] = useState(false);

  const { query: q, setError } = s;

  // AppState.reloadRootStatus
  const reloadRootStatus = useCallback(async () => {
    if (!mysqlRunning) { setRootStatus(""); return; }
    try {
      const r = await q(["db", "root-status"]);
      if (r.ok) setRootStatus(r.stdout.trim());
    } catch { /* like Swift's try? — leave the old value */ }
  }, [q, mysqlRunning]);

  // AppState.reloadDatabases
  const reloadDatabases = useCallback(async () => {
    if (!mysqlRunning && !pgRunning && !mongoRunning) { setDatabases([]); setRootStatus(""); return; }
    try {
      const r = await q(["db", "list", "--json"]);
      if (!r.ok) throw new Error(r.stderr.trim() || r.stdout.trim() || "db list failed");
      const list = JSON.parse(r.stdout) as Database[];
      if (!Array.isArray(list)) throw new Error("db list: unexpected output");
      setDatabases(list);
      setDbLoaded(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
    await reloadRootStatus();
  }, [q, setError, mysqlRunning, pgRunning, mongoRunning, reloadRootStatus]);

  // .task + whenever one of the servers starts or stops
  useEffect(() => { void reloadDatabases(); }, [mysqlRunning, pgRunning, mongoRunning]); // eslint-disable-line react-hooks/exhaustive-deps

  // default the picker to the first available engine (or a running one)
  useEffect(() => {
    if (engineOptions.length && !engineOptions.some((o) => o.tag === newEngine)) setNewEngine(engineOptions[0].tag);
    if (!mysqlRunning && (pgRunning || mongoRunning)) setNewEngine(pgRunning ? "pg" : "mongodb");
  }, [engineOptions, mysqlRunning, pgRunning, mongoRunning]); // eslint-disable-line react-hooks/exhaustive-deps

  const filtered = useMemo(() => {
    if (!query) return databases;
    const n = query.toLowerCase();
    return databases.filter((d) => d.name.toLowerCase().includes(n) || d.user.toLowerCase().includes(n));
  }, [databases, query]);
  const pageCount = perPage <= 0 ? 1 : Math.max(1, Math.ceil(filtered.length / perPage));
  const curPage = Math.min(Math.max(0, page), pageCount - 1);
  const shown = perPage <= 0 ? filtered : filtered.slice(curPage * perPage, curPage * perPage + perPage);
  useEffect(() => { setPage(0); }, [query, perPage]);
  useEffect(() => { if (page > pageCount - 1) setPage(Math.max(0, pageCount - 1)); }, [page, pageCount]);

  const selectedEngineRunning = newEngine === "pg" ? pgRunning : newEngine === "mongodb" ? mongoRunning : mysqlRunning;

  // AppState.createDatabase
  const create = async () => {
    const clean = newName.trim();
    if (!clean) return;
    const pw = newEngine === "pg" && !pgUsers ? "" : newPassword;
    await s.runUser(["db", "create", clean, "--engine", newEngine], `creating ${clean}…`, pwEnv(pw));
    setNewName(""); setNewPassword(""); setShowNewPw(false);
    await reloadDatabases();
  };

  // AppState.setRootPassword — empty string clears it (blank password); no env then.
  const setRootPassword = async (pw: string) => {
    await s.runUser(["db", "root-passwd"], pw ? "setting root password…" : "clearing root password…", pwEnv(pw));
    await reloadRootStatus();
  };

  return (
    <div className="stack">
      {/* Servers — always in this order. */}
      <section>
        <div className="section-head">
          <h3 className="group-title">Database servers</h3>
          <button className="btn icon" title="Refresh" aria-label="Refresh" onClick={() => void reloadDatabases()}><Icon name="restart" /></button>
        </div>
        <div className="card list">
          <ServerRow label={mysqlLabel} svcKey={mysqlKey} isMysqlFamily rootStatus={rootStatus}
            onRootPassword={() => setRootSheet(true)} />
          <ServerRow label="PostgreSQL" svcKey={PG_KEY} isMysqlFamily={false} rootStatus={rootStatus}
            onRootPassword={() => undefined} />
          <ServerRow label="MongoDB" svcKey="mongodb" isMysqlFamily={false} rootStatus={rootStatus}
            onRootPassword={() => undefined} />
        </div>
      </section>

      {/* MySQL/MariaDB root user */}
      {mysqlRunning && (
        <div className="card">
          <div className="row">
            <span className="db-icon root" aria-hidden><Icon name="crown" /></span>
            <div className="row-main">
              <div className="mono">root@localhost</div>
              <div className="muted small">
                {rootStatus === "set" ? "Password set" : rootStatus === "blank" ? "No password (blank)" : "—"}
              </div>
            </div>
            <button className="btn small" disabled={s.busy} onClick={() => setRootSheet(true)}>
              {rootStatus === "set" ? "Change password" : "Set password"}
            </button>
          </div>
        </div>
      )}

      {/* Create — engine dropdown lists only the installed engines */}
      {engineOptions.length > 0 && (
        <section>
          <h3 className="group-title">Create database</h3>
          <div className="card form-card">
            <div className="form-row">
              <input className="field mono grow" placeholder="database_name" value={newName}
                autoCapitalize="off" autoCorrect="off" spellCheck={false}
                onChange={(e) => setNewName(e.target.value)} aria-label="Database name" />
              <select className="field" value={newEngine} onChange={(e) => setNewEngine(e.target.value)} aria-label="Engine">
                {engineOptions.map((o) => <option key={o.tag} value={o.tag}>{o.label}</option>)}
              </select>
            </div>
            <div className="form-row">
              {(newEngine !== "pg" || pgUsers) && <>
                <PasswordField value={newPassword} onChange={setNewPassword} shown={showNewPw} setShown={setShowNewPw}
                  placeholder="password (optional)" />
                <button className="btn small" onClick={() => { setNewPassword(makePassword()); setShowNewPw(true); }}>Generate</button>
              </>}
              <button className="btn small primary"
                disabled={s.busy || !newName.trim() || !selectedEngineRunning} onClick={() => void create()}>
                Create
              </button>
            </div>
            {!selectedEngineRunning && (
              <div className="small warn">
                ⓘ Start {newEngine === "pg" ? "PostgreSQL" : newEngine === "mongodb" ? "MongoDB" : mysqlLabel} above to create databases.
              </div>
            )}
            <div className="hint">
              Blank password = no user of its own (local logins need none). A password creates a user named after the database.
            </div>
          </div>
        </section>
      )}

      {/* List */}
      <section>
        <div className="section-head" style={{ flexWrap: "wrap", gap: 8 }}>
          <h3 className="group-title">
            Databases{anyServerRunning && databases.length > 0 && <span className="small"> · {databases.length}</span>}
          </h3>
          {anyServerRunning && databases.length > 0 && (
            <div className="list-tools">
              <select className="field" value={perPage} title="How many to show per page" aria-label="Per page"
                onChange={(e) => setPerPage(Number(e.target.value))}>
                {[10, 15, 20, 50, 100].map((n) => <option key={n} value={n}>{n}</option>)}
                <option value={0}>All</option>
              </select>
              <input className="field" type="search" placeholder="Search" value={query}
                onChange={(e) => setQuery(e.target.value)} aria-label="Search databases" />
            </div>
          )}
        </div>
        {!anyServerRunning ? (
          <p className="muted">Start a database server above to manage databases.</p>
        ) : !dbLoaded ? (
          <p className="muted">Loading databases…</p>
        ) : databases.length === 0 ? (
          <p className="muted">No user databases yet.</p>
        ) : filtered.length === 0 ? (
          <p className="muted">No databases match “{query}”.</p>
        ) : (
          <>
            <div className="card list">
              {shown.map((db) => (
                <DatabaseRow key={`${db.engine}:${db.name}`} db={db} reload={reloadDatabases} />
              ))}
            </div>
            <PageBar page={curPage} pageCount={pageCount} setPage={setPage} />
          </>
        )}
      </section>

      {rootSheet && (
        <RootPasswordSheet hasPassword={rootStatus === "set"} onClose={() => setRootSheet(false)}
          onSave={(pw) => void setRootPassword(pw)} />
      )}
    </div>
  );
}

/** DbServerRow: version + state-aware Start/Stop, Install when absent, Root password for the MySQL family. */
function ServerRow({ label, svcKey, isMysqlFamily, rootStatus, onRootPassword }: {
  label: string; svcKey: string; isMysqlFamily: boolean; rootStatus: string; onRootPassword(): void;
}) {
  const s = useStore();
  const svc = s.snap?.services.find((x) => x.key === svcKey);
  const installed = !!svc?.installed;
  const running = !!svc?.running;
  const toolUrl = useToolUrl();
  const toolRun = useToolRun();
  const engine = isMysqlFamily ? "mysql" : svcKey === "mongodb" ? "mongodb" : "pg";
  const pma = isMysqlFamily ? toolUrl("phpmyadmin") : "";
  const adminer = toolUrl("adminer");
  const hasAdminer = !!s.snap?.sites.some((x) => x.name === "adminer");
  const installAdminer = () => toolRun(() => s.runCapturing(["adminer", "install"], "installing Adminer…", "Install Adminer"));
  const status = !installed
    ? svcKey === "mongodb" && s.info?.os === "windows" ? "not installed · about 1 GB to download" : "not installed"
    : !running
      ? "stopped"
      : isMysqlFamily
        ? `running · ${rootStatus === "set" ? "password set" : "no password"}`
        : "running";
  const title = installed ? `${label} ${svc ? shortVersion(svc.version) : ""}`.trim() : label;

  return (
    <div className="row wrap">
      <Dot on={running} idle={installed} />
      <div className="row-main">
        <div style={{ fontWeight: 500 }}>{title}</div>
        <div className="muted small">{status}</div>
      </div>
      <div className="row-actions">
        {!installed ? (
          <button className="btn small" disabled={s.busy}
            onClick={() => void s.runCapturing(["install", svcKey], `installing ${svcKey}…`, `Install ${svcKey}`)}>
            Install {label}
          </button>
        ) : (
          <>
            {running && pma && <button className="btn small" onClick={() => void openUrl(pma)}>phpMyAdmin</button>}
            {running && (hasAdminer
              ? <button className="btn small" disabled={!adminer} title={adminer ? `Open ${label} in Adminer, already logged in` : "Start nginx first"}
                  onClick={() => void openUrl(adminerLink(adminer, engine))}>Adminer</button>
              : <button className="btn small" disabled={s.busy} onClick={() => void installAdminer()}>Install Adminer</button>)}
            <button className="btn small" disabled={s.busy || running} onClick={() => void s.control("start", svcKey)}>Start</button>
            <button className="btn small" disabled={s.busy || !running} onClick={() => void s.control("stop", svcKey)}>Stop</button>
            {isMysqlFamily && (
              <button className="btn small" disabled={!running} onClick={onRootPassword}>Root password…</button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function DatabaseRow({ db, reload }: { db: Database; reload(): Promise<void> }) {
  const s = useStore();
  const [confirming, setConfirming] = useState(false);
  const [pwSheet, setPwSheet] = useState(false);
  const adminer = useToolUrl()("adminer");

  // AppState.dropDatabase
  const drop = async () => {
    await s.runUser(["db", "drop", db.name, "--engine", db.engine], `dropping ${db.name}…`);
    await reload();
  };
  // AppState.setDatabasePassword
  const setPassword = async (pw: string) => {
    if (!pw) return;
    await s.runUser(["db", "passwd", db.name, "--engine", db.engine], `setting password for ${db.name}…`,
      { BHSERVE_DB_PASSWORD: pw });
    await reload();
  };

  return (
    <div className="row wrap">
      <span className={`db-icon ${db.engine === "pg" ? "pg" : db.engine === "mongodb" ? "mongo" : "mysql"}`} aria-hidden><Icon name="database" /></span>
      <div className="row-main">
        <div className="mono" title={db.name}>{db.name}</div>
        <div className="muted small">
          {engineLabel(db)}
          {db.hasUser && <> · 🔑 user: {db.user}</>}
        </div>
      </div>
      <div className="row-actions">
        {adminer && (
          <button className="btn small" title={`Open ${db.name} in Adminer`}
            onClick={() => void openUrl(adminerLink(adminer, db.engine, db.name))}>Open</button>
        )}
        {(db.engine !== "pg" || s.info?.os !== "windows") && (
          <button className="btn small" disabled={s.busy} onClick={() => setPwSheet(true)}>
            {db.hasUser ? "Change password" : "Set password"}
          </button>
        )}
        <button className="btn small icon danger" disabled={s.busy} title={`Drop ${db.name}`} aria-label={`Drop ${db.name}`}
          onClick={() => setConfirming(true)}><Icon name="trash" /></button>
      </div>
      {confirming && (
        <Confirm
          title={`Drop database “${db.name}”?`}
          body="This cannot be undone."
          action={`Drop ${db.name}`}
          onNo={() => setConfirming(false)}
          onYes={() => void drop()}
        />
      )}
      {pwSheet && <PasswordSheet db={db} onClose={() => setPwSheet(false)} onSave={(pw) => void setPassword(pw)} />}
    </div>
  );
}

function PasswordField({ value, onChange, shown, setShown, placeholder, autoFocus }: {
  value: string; onChange(v: string): void; shown: boolean; setShown(v: boolean): void;
  placeholder: string; autoFocus?: boolean;
}) {
  return (
    <div className="pw-wrap">
      <input className="field mono" type={shown ? "text" : "password"} value={value} placeholder={placeholder}
        autoComplete="new-password" autoCapitalize="off" autoCorrect="off" spellCheck={false} autoFocus={autoFocus}
        onChange={(e) => onChange(e.target.value)} aria-label={placeholder} />
      <button type="button" className="btn small" onClick={() => setShown(!shown)}
        aria-label={shown ? "Hide password" : "Show password"}>
        {shown ? "Hide" : "Show"}
      </button>
    </div>
  );
}

function RootPasswordSheet({ hasPassword, onSave, onClose }: {
  hasPassword: boolean; onSave(pw: string): void; onClose(): void;
}) {
  const [pw, setPw] = useState("");
  const [shown, setShown] = useState(false);
  void hasPassword; // kept for parity with RootPasswordSheet(hasPassword:) — Swift doesn't use it either
  const save = () => { const v = pw; setPw(""); onSave(v); onClose(); };
  return (
    <Modal title="MySQL root password" onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); save(); }}>
        <p className="muted small" style={{ marginTop: 0 }}>Sets the password for root@localhost.</p>
        <div className="form-row">
          <PasswordField value={pw} onChange={setPw} shown={shown} setShown={setShown}
            placeholder="password (leave blank for none)" autoFocus />
          <button type="button" className="btn small" onClick={() => { setPw(makePassword()); setShown(true); }}>Generate</button>
        </div>
        <p className="hint">
          {pw ? "Copy this now — it's the root account password." : "Blank = root has no password (anyone local can connect as root)."}
        </p>
        <div className="modal-actions">
          <button type="button" className="btn" onClick={onClose}>Cancel</button>
          <button type="submit" className="btn primary">{pw ? "Save" : "Set blank"}</button>
        </div>
      </form>
    </Modal>
  );
}

function PasswordSheet({ db, onSave, onClose }: { db: Database; onSave(pw: string): void; onClose(): void }) {
  // Swift pre-fills a generated password (shown, so it can be copied).
  const [pw, setPw] = useState(() => makePassword());
  const [shown, setShown] = useState(true);
  const save = () => { if (!pw) return; const v = pw; setPw(""); onSave(v); onClose(); };
  return (
    <Modal title={db.hasUser ? "Change password" : "Set password"} onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); save(); }}>
        <p className="muted small" style={{ marginTop: 0, overflowWrap: "anywhere" }}>
          User “{db.name}”{db.engine === "mysql" ? "@localhost" : ""} · {engineLabel(db)}
        </p>
        <div className="form-row">
          <PasswordField value={pw} onChange={setPw} shown={shown} setShown={setShown} placeholder="password" autoFocus />
          <button type="button" className="btn small" onClick={() => { setPw(makePassword()); setShown(true); }}>Generate</button>
        </div>
        <p className="hint" style={{ overflowWrap: "anywhere" }}>
          Copy this now — it grants ALL privileges on “{db.name}”.
        </p>
        <div className="modal-actions">
          <button type="button" className="btn" onClick={onClose}>Cancel</button>
          <button type="submit" className="btn primary" disabled={!pw}>Save</button>
        </div>
      </form>
    </Modal>
  );
}

function PageBar({ page, pageCount, setPage }: { page: number; pageCount: number; setPage(p: number): void }) {
  const [jump, setJump] = useState("");
  if (pageCount <= 1) return null;
  const n = Number.parseInt(jump, 10);
  const valid = Number.isInteger(n) && String(n) === jump.trim();
  const go = () => {
    if (!valid) return;
    setPage(Math.min(Math.max(1, n), pageCount) - 1);
    setJump("");
  };
  return (
    <div className="pagebar">
      <button className="btn small icon" aria-label="Previous page" disabled={page <= 0} onClick={() => setPage(page - 1)}>‹</button>
      <span className="muted small">Page {page + 1} of {pageCount}</span>
      <button className="btn small icon" aria-label="Next page" disabled={page >= pageCount - 1} onClick={() => setPage(page + 1)}>›</button>
      <span className="muted small">Go to</span>
      <input className="field jump" inputMode="numeric" placeholder="#" value={jump} aria-label="Page number"
        onChange={(e) => setJump(e.target.value)} onKeyDown={(e) => e.key === "Enter" && go()} />
      <button className="btn small" disabled={!valid} onClick={go}>Go</button>
    </div>
  );
}
