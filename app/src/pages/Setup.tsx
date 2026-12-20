// First-run onboarding (port of SetupView.swift): Homebrew, then the core stack, then start it.
// macOS only — the Linux .deb and the Windows installer bring their own dependencies.
import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import "./setup.css";

interface Shadow { tool: string; dir: string }

/** The first-run screen shows only once state has loaded AND it is truly empty, so it never
 *  flashes for an existing, working install. */
export function needsSetup(os: string | undefined, snap: ReturnType<typeof useStore>["snap"]): boolean {
  if (os !== "macos" || !snap) return false;
  const nginx = snap.services.some((x) => x.key === "nginx" && x.installed);
  return snap.brew === false || !nginx;
}

export default function Setup() {
  const s = useStore();
  const brew = s.snap?.brew !== false;
  const core = !!s.snap?.services.some((x) => x.key === "nginx" && x.installed);
  const [shadows, setShadows] = useState<Shadow[]>([]);
  const recheckPath = () => invoke<Shadow[]>("shell_path_shadows").then(setShadows).catch(() => setShadows([]));

  useEffect(() => {
    recheckPath();
    // Poll faster than the app's 5 s refresh so the screen moves on soon after Terminal finishes.
    const t = window.setInterval(() => { if (!s.busy) s.reload(); }, 3000);
    return () => window.clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const installCore = async () => {
    const ok = await s.runUser(["bootstrap"], "installing core services (this can take a few minutes)…");
    // Bring the stack up right away (one admin prompt): nginx takes :80/:443 and *.test DNS is set
    // up. Before, setup ended with everything stopped and DNS never set up (GitHub #9).
    if (!ok) return;
    const snap = await s.reload();
    if (snap?.services.some((x) => x.key === "nginx" && x.installed)) await s.control("start", "all", snap);
  };

  return (
    <div className="setup">
      <div className="setup-head">
        <div className="setup-logo" aria-hidden>◎</div>
        <h1>Welcome to BHServe</h1>
        <p className="muted">A free, self-controlled local dev server for macOS.</p>
      </div>

      <div className="setup-steps">
        <SetupStep n={1} title="Homebrew" done={brew}
          detail={brew ? "Installed — BHServe uses it to manage every service."
            : "BHServe installs PHP, nginx, MariaDB, etc. via Homebrew. Let's install it first."}>
          {!brew && (
            <>
              <button className="btn primary" onClick={() => invoke("open_homebrew_installer").catch((e) => s.setError(String(e)))}>
                Install Homebrew
              </button>
              <button className="btn" onClick={() => { s.reload(); recheckPath(); }}>Re-check</button>
            </>
          )}
        </SetupStep>

        {shadows.length > 0 && <PathShadowCard shadows={shadows} />}

        <SetupStep n={2} title="Core services" done={core}
          detail={core ? "nginx, PHP, MariaDB, mkcert and dnsmasq are installed."
            : "Install the core stack: nginx, PHP 8.4, MariaDB, mkcert, dnsmasq, Mailpit."}>
          {brew && !core ? (
            <>
              <button className="btn primary" disabled={s.busy} onClick={installCore}>Install core services</button>
              {s.busy && <span className="busy-note"><span className="spinner" /> {s.note}</span>}
            </>
          ) : !brew ? <span className="muted small">Finish step 1 first.</span> : null}
        </SetupStep>
      </div>
      <p className="muted small">BHServe v{s.info?.version ?? "…"} · BiswasHost</p>
    </div>
  );
}

function SetupStep({ n, title, done, detail, children }: { n: number; title: string; done: boolean; detail: string; children?: ReactNode }) {
  return (
    <div className="card setup-step">
      <div className={`setup-num ${done ? "done" : ""}`}>{done ? "✓" : n}</div>
      <div className="setup-body">
        <h3>{title}</h3>
        <p className="muted">{detail}</p>
        {children && <div className="setup-actions">{children}</div>}
      </div>
    </div>
  );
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
