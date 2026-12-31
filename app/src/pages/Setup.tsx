// Basic setup: the first-run wizard on macOS, Windows and Linux. Pick (or keep) the usual stack, one
// click installs and starts it, then the first site. Reopen it any time from Settings.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import type { Snapshot } from "../types";
import { phpKey, realSites, startsWithComputer } from "./sites/common";
import { AddSiteSheet } from "./sites/Sheets";
import { Icon, type IconName } from "../icons";
import "./setup.css";

interface Shadow { tool: string; dir: string }

const SKIP_KEY = "bhserve.setup.skipped";
export const skipSetup = () => localStorage.setItem(SKIP_KEY, "1");
const has = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.installed);
const hasPhp = (snap: Snapshot | null) => !!snap?.services.some((x) => x.role === "php" && x.installed);
const up = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.running);

/** Shows by itself only on an empty install (state loaded, no sites, web server or PHP missing), so an
 *  existing, working install never sees it. */
export function needsSetup(snap: Snapshot | null): boolean {
  if (!snap || localStorage.getItem(SKIP_KEY)) return false;
  return realSites(snap).length === 0 && (snap.brew === false || !has(snap, "nginx") || !hasPhp(snap));
}

type State = "wait" | "run" | "ok" | "fail";
interface Step { key: string; title: string; state: State }

const TITLES: Record<string, string> = {
  web: "Web server", php: "PHP", db: "Database", https: "Trusted HTTPS", nopassword: "Start and stop without a password",
  start: "Start everything", phpmyadmin: "phpMyAdmin", adminer: "Adminer", mailpit: "Mailpit", boot: "Start with the computer",
};

export default function Setup({ onDone }: { onDone(): void }) {
  const s = useStore();
  const os = s.info?.os;
  const mac = os === "macos", linux = os === "linux";
  const brew = s.snap?.brew !== false;

  const phps = (s.snap?.services ?? []).filter((x) => x.role === "php" && x.key.startsWith("php@")).map((x) => x.key);
  const defPhp = phpKey(s.snap?.config.default_php ?? "8.5");
  const [php, setPhp] = useState(linux ? "auto" : defPhp);
  const [web, setWeb] = useState(s.snap?.config.default_web === "apache" ? "apache" : "nginx");
  // MariaDB and MySQL replace each other, so with one installed the other is not offered.
  const haveDb = ["mariadb", "mysql"].find((k) => has(s.snap, k));
  const [db, setDb] = useState(haveDb ?? "mariadb");
  const [tools, setTools] = useState({ phpmyadmin: true, adminer: false, mailpit: false });
  // On is the advice for a new install; on a later run the choice shows, and changes, what is set now.
  const [boot, setBoot] = useState(() => needsSetup(s.snap) || startsWithComputer(s.snap, os));

  const [steps, setSteps] = useState<Step[] | null>(null);
  const [running, setRunning] = useState(false);
  const [adding, setAdding] = useState(false);
  const [shadows, setShadows] = useState<Shadow[]>([]);
  const mark = (key: string, state: State) => setSteps((l) => l?.map((x) => (x.key === key ? { ...x, state } : x)) ?? l);

  const recheckPath = () => invoke<Shadow[]>("shell_path_shadows").then(setShadows).catch(() => setShadows([]));
  const live = useRef(s);
  live.current = s;
  useEffect(() => {
    if (!mac) return;
    void recheckPath();
    // While Homebrew installs in Terminal, notice it soon after it finishes.
    const t = window.setInterval(() => {
      const c = live.current;
      if (!c.busy && c.snap?.brew === false) void c.reload();
    }, 3000);
    return () => window.clearInterval(t);
  }, [mac]);

  const chosen = (Object.keys(tools) as (keyof typeof tools)[]).filter((k) => tools[k] && (db !== "none" || k === "mailpit"));
  // Tools come after the start: phpMyAdmin needs the database and web server up.
  const plan = () => [
    "web", "php", ...(db !== "none" ? ["db"] : []), "https", ...(os === "windows" ? [] : ["nopassword"]), "start", ...chosen, ...(boot || startsWithComputer(s.latest(), os) ? ["boot"] : []),
  ];

  const applyBoot = async () =>
    (await s.runUser(["loginitem", boot ? "enable" : "disable"], "saving…"))
    && (await s.runUser(["config", "set", "autostart", String(boot)], "saving…"))
    && startsWithComputer(s.latest(), os) === boot;

  /** Linux: one engine run = one password; the engine reports each step in logs/setup.log. */
  const runLinux = async () => {
    const args = ["bootstrap", "--web", web, "--php", php, "--db", db, "--tools", chosen.join(",")];
    if (!boot) args.push("--no-boot");
    const read = async () => { const r = await s.query(["logs", "setup.log", "4000"]).catch(() => null); return r?.ok ? r.stdout : ""; };
    const before = await read(); // an earlier run's log stays until the password is given
    const poll = async () => {
      const text = await read();
      if (text === before) return;
      for (const m of text.matchAll(/^@@step (\w+) (run|ok|fail)$/gm)) mark(m[1], m[2] as State);
    };
    const t = window.setInterval(() => void poll(), 1500);
    let done = false;
    try { done = await s.runUser(args, "setting up BHServe…"); }
    finally { window.clearInterval(t); await poll(); }
    // It ended before it came to these: they were not done.
    if (!done) setSteps((all) => all?.map((x) => (x.state === "ok" || x.state === "fail" ? x : { ...x, state: "fail" as State })) ?? all);
    // Turning it off is not one of the steps the engine reports.
    if (!boot) mark("boot", !startsWithComputer(s.latest(), os) || (await applyBoot()) ? "ok" : "fail");
  };

  /** macOS + Windows: step by step (installs need no admin there; the start asks at most once).
   *  Each step is judged by what is really installed or running afterwards. */
  const runSteps = async () => {
    const install = async (k: string) => {
      if (!has(await s.reload(), k)) await s.runUser(["install", k], `installing ${k}…`);
      return has(await s.reload(), k);
    };
    const toolSite = async (k: string, args: string[]) => (await s.runUser(args, `setting up ${TITLES[k]}…`)) && !!(await s.reload())?.sites.some((x) => x.name === k);
    const jobs: Record<string, () => Promise<boolean>> = {
      web: async () => {
        if (!(await install("nginx"))) return false;
        if (web !== "apache") return s.runUser(["config", "set", "default_web", "nginx"], "saving…");
        const key = os === "windows" && (await s.reload())?.services.some((x) => x.key === "apache") ? "apache" : "httpd";
        return (await install(key)) && (await s.runUser(["enable", key], "saving…")) && (await s.runUser(["config", "set", "default_web", "apache"], "saving…"));
      },
      php: async () => (await install(php)) && (await s.runUser(["enable", php], "saving…")) && (await s.runUser(["config", "set", "default_php", php], "saving…")),
      db: async () => (await install(db)) && (await s.runUser(["enable", db], "saving…")),
      https: async () => (await install("mkcert")) && (!mac || (await install("dnsmasq"))),
      nopassword: async () => !!s.latest()?.helper || s.runUser(["helper", "install"], "turning on password-less control…"),
      start: async () => { await s.reload(); await s.control("start", "all");
        const now = await s.reload();
        return up(now, "nginx") && (web !== "apache" || up(now, "httpd") || up(now, "apache")) && up(now, php) && (db === "none" || up(now, db));
      },
      phpmyadmin: () => toolSite("phpmyadmin", ["pma", "install"]),
      adminer: () => toolSite("adminer", ["adminer", "install"]),
      mailpit: async () => (await install("mailpit")) && toolSite("mailpit", ["mailpit", "setup"]),
      boot: applyBoot,
    };
    let ok = true;
    for (const k of plan()) {
      mark(k, "run");
      const good = await jobs[k]();
      mark(k, good ? "ok" : "fail");
      ok = ok && good;
      if (!good && (k === "web" || k === "php")) return false; // nothing works without these
    }
    if (chosen.length) await s.control("restart", "nginx"); // load the tools' addresses
    return ok;
  };

  const go = async () => {
    setSteps(plan().map((key) => ({ key, title: key === "boot" && !boot ? "Do not start with the computer" : TITLES[key], state: "wait" })));
    setRunning(true);
    try { await (linux ? runLinux() : runSteps()); } finally { setRunning(false); }
  };

  const allOk = !!steps && !running && steps.every((x) => x.state === "ok");
  const leave = () => { skipSetup(); onDone(); };

  return (
    <div className="setup">
      <div className="setup-head">
        <div className="brand-mark setup-mark" aria-hidden>BH</div>
        <h1>{allOk ? "BHServe is ready" : steps ? (running ? "Setting up BHServe" : "Setup did not finish") : "Welcome to BHServe"}</h1>
        <p className="muted">
          {allOk ? "Everything is installed and running. Add your first site."
            : steps && running ? "This can take a few minutes. You can keep working meanwhile."
              : steps ? "The steps marked with a cross failed. Try again, or finish them from the Services page."
                : "Everything a WordPress or PHP site needs, installed in one go. The usual choices are already made."}
        </p>
      </div>

      {steps ? (
        <>
          <div className="card list setup-list">
            {steps.map((x) => (
              <div className="row" key={x.key}>
                <span className={`setup-state ${x.state}`} aria-label={x.state}>
                  {x.state === "run" ? <span className="spinner" /> : x.state === "ok" ? <Icon name="check" size={15} /> : x.state === "fail" ? <Icon name="x" size={15} /> : null}
                </span>
                <div className="row-main"><div>{x.title}</div></div>
              </div>
            ))}
          </div>
          {!running && (
            <div className="setup-foot">
              {allOk ? (
                <>
                  <button className="btn" onClick={leave}>Go to the Dashboard</button>
                  <button className="btn primary" onClick={() => setAdding(true)}><Icon name="plus" size={14} /> Add my first site</button>
                </>
              ) : (
                <>
                  <button className="btn" onClick={leave}>Finish by hand</button>
                  <button className="btn" onClick={() => setSteps(null)}>Change choices</button>
                  <button className="btn primary" onClick={() => void go()}>Try again</button>
                </>
              )}
            </div>
          )}
        </>
      ) : mac && !brew ? (
        <>
          <div className="card setup-box">
            <h3>First, Homebrew</h3>
            <p className="muted">BHServe installs PHP, nginx and MariaDB through Homebrew, the standard package manager for the Mac. The button opens Terminal and installs it; this page moves on by itself when it is done.</p>
            <div className="setup-foot start">
              <button className="btn primary" onClick={() => invoke("open_homebrew_installer").catch((e) => s.setError(String(e)))}>Install Homebrew</button>
              <button className="btn" onClick={() => { void s.reload(); void recheckPath(); }}>Check again</button>
            </div>
          </div>
          {shadows.length > 0 && <PathShadowCard shadows={shadows} />}
        </>
      ) : (
        <>
          {shadows.length > 0 && <PathShadowCard shadows={shadows} />}
          <div className="card list setup-list">
            <Choice icon="globe" tint="blue" title="Web server" sub={web === "apache" ? "Apache behind nginx, for sites that need .htaccess" : "Fast, and fine for WordPress and Laravel"}>
              <select aria-label="Web server" className="field" value={web} onChange={(e) => setWeb(e.target.value)}>
                <option value="nginx">nginx (recommended)</option>
                <option value="apache">nginx + Apache</option>
              </select>
            </Choice>
            <Choice icon="code" tint="violet" title="PHP" sub="You can add more versions later">
              <select aria-label="PHP version" className="field" value={php} onChange={(e) => setPhp(e.target.value)}>
                {linux && <option value="auto">Best for this system (recommended)</option>}
                {(phps.includes(defPhp) ? phps : [defPhp, ...phps]).map((p) => (
                  <option key={p} value={p}>{p.replace("php@", "PHP ")}{!linux && p === defPhp ? " (recommended)" : ""}</option>
                ))}
              </select>
            </Choice>
            <Choice icon="database" tint="orange" title="Database" sub={db === "none" ? "WordPress and most PHP apps need one" : "User root, no password, this computer only"}>
              <select aria-label="Database" className="field" value={db} onChange={(e) => setDb(e.target.value)}>
                {haveDb !== "mysql" && <option value="mariadb">MariaDB ({haveDb ? "installed" : "recommended"})</option>}
                {haveDb !== "mariadb" && <option value="mysql">MySQL{haveDb ? " (installed)" : ""}</option>}
                <option value="none">None</option>
              </select>
            </Choice>
            <Choice icon="table" tint="sky" title="Tools" sub="Manage databases in the browser, catch test emails">
              <div className="setup-checks">
                <Check label="phpMyAdmin" on={tools.phpmyadmin && db !== "none"} disabled={db === "none"} set={(v) => setTools({ ...tools, phpmyadmin: v })} />
                <Check label="Adminer" on={tools.adminer && db !== "none"} disabled={db === "none"} set={(v) => setTools({ ...tools, adminer: v })} />
                <Check label="Mailpit" on={tools.mailpit} set={(v) => setTools({ ...tools, mailpit: v })} />
              </div>
            </Choice>
            <Choice icon="bolt" tint="amber" title="Start with the computer" sub={boot ? "Your sites are up after every restart" : "You start your sites yourself after a restart"}>
              <Check label={boot ? "On" : "Off"} on={boot} set={setBoot} />
            </Choice>
            <Choice icon="check" tint="green" title="Always included" sub={`HTTPS certificates (mkcert) and .${s.snap?.config.tld ?? "test"} names (${mac ? "dnsmasq" : "hosts file"})`}>
              <span className="badge">Included</span>
            </Choice>
          </div>
          <p className="muted small setup-note">
            {linux ? "You enter your password once. After that, starting and stopping no longer asks: ports 80 and up are opened to normal users on this computer, so nginx and PHP run as you, not as root."
              : mac ? "macOS asks for your password a few times: to allow the web ports, for *.test names and to trust the certificate."
                : "Windows may ask for permission a few times."}
          </p>
          <div className="setup-foot">
            <button className="btn" onClick={leave}>Skip, I'll do it myself</button>
            <button className="btn primary" disabled={s.busy || !s.snap} onClick={() => void go()}>Install and start</button>
          </div>
        </>
      )}
      {adding && <AddSiteSheet onClose={() => { setAdding(false); leave(); }} />}
    </div>
  );
}

function Choice({ icon, tint, title, sub, children }: { icon: IconName; tint: string; title: string; sub: string; children: ReactNode }) {
  return (
    <div className="row setup-choice">
      <span className={`tile ${tint}`}><Icon name={icon} size={18} /></span>
      <div className="setup-choice-text"><div>{title}</div><div className="muted small">{sub}</div></div>
      <div className="setup-choice-ctl">{children}</div>
    </div>
  );
}

function Check({ label, on, set, disabled }: { label: string; on: boolean; set(v: boolean): void; disabled?: boolean }) {
  return <label className="setup-check"><input type="checkbox" checked={on} disabled={disabled} onChange={(e) => set(e.target.checked)} /> {label}</label>;
}

/** Another local server (XAMPP, MAMP…) has its own git/curl ahead of macOS's in the Terminal PATH. */
function PathShadowCard({ shadows }: { shadows: Shadow[] }) {
  const dirs = [...new Set(shadows.map((x) => x.dir))].sort();
  const all = dirs.join(" ").toLowerCase();
  const name = all.includes("xampp") ? "XAMPP" : all.includes("mamp") ? "MAMP" : "another app";
  return (
    <div className="setup-warn" role="alert">
      <strong>{name}'s tools come before macOS's own in your Terminal</strong>
      <p className="muted">Your Terminal uses {shadows.map((x) => x.tool).join(" and ")} from:</p>
      {dirs.map((d) => <code key={d}>{d}</code>)}
      <p className="muted">
        BHServe's Install Homebrew button already works around this. But please stop {name}'s Apache and MySQL
        before continuing: BHServe uses the same ports (80, 443, 3306). To fix your Terminal for good, remove that
        folder from the PATH line in ~/.zshrc (or ~/.zprofile), then open a new Terminal window.
      </p>
    </div>
  );
}
