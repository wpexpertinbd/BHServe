// App state: a port of the SwiftUI app's AppState (snapshot + busy + error + the run helpers).
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { RunResult, Snapshot } from "./types";

if (!(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
  // A dead bridge must never look like an empty-but-working app.
  throw new Error("BHServe: the Tauri bridge is missing — this page only runs inside the app.");
}

export interface Step { ok: boolean | null; text: string }
export interface ActionResult { title: string; ok: boolean; steps: Step[] }

interface Info { path: string; os: string; version: string; startPage?: string }

interface Store {
  snap: Snapshot | null;
  info: Info | null;
  busy: boolean;
  note: string | null;
  error: string | null;
  result: ActionResult | null;
  setError(e: string | null): void;
  setResult(r: ActionResult | null): void;
  /** Refresh; resolves to the fresh snapshot (null when it could not be read). */
  reload(): Promise<Snapshot | null>;
  /** `fresh`: a snapshot just read, when the caller's render is older (e.g. right after an install). */
  control(action: string, target: string, fresh?: Snapshot | null): Promise<void>;
  runUser(args: string[], note: string, env?: Record<string, string>): Promise<boolean>;
  runCapturing(args: string[], note: string, title: string, env?: Record<string, string>): Promise<boolean>;
  query(args: string[]): Promise<RunResult>;
}

const Ctx = createContext<Store | null>(null);
export const useStore = () => {
  const s = useContext(Ctx);
  if (!s) throw new Error("useStore outside provider");
  return s;
};

const envList = (env?: Record<string, string>) => (env ? Object.entries(env) : undefined);

/** Engine output → ✓/✗ steps for the result sheet (AppState.parseSteps). */
export function parseSteps(out: string): Step[] {
  return out
    .split("\n")
    .map((l) => l.trimEnd())
    .filter((l) => l.trim() !== "")
    .map((l): Step | null => {
      const t = l.trim();
      let text = t;
      for (const p of ["✓ ", "✗ ", "! ", "✓", "✗"]) {
        if (text.startsWith(p)) { text = text.slice(p.length); break; }
      }
      // skip the engine's own header lines (e.g. "Site 'x' added")
      if (text.startsWith("Site '") || text.startsWith("Installing ")) return null;
      return { ok: t.startsWith("✓") ? true : t.startsWith("✗") ? false : null, text };
    })
    .filter((s): s is Step => s !== null);
}

export function StoreProvider({ children }: { children: ReactNode }) {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [info, setInfo] = useState<Info | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ActionResult | null>(null);
  const busyRef = useRef(false);
  const didInit = useRef(false);
  const lastJson = useRef("");

  const reload = useCallback(async () => {
    try {
      if (!didInit.current) {
        didInit.current = true;
        // make sure ~/.bhserve exists (idempotent, needs no Homebrew) so `api` works
        await invoke<RunResult>("engine_run", { args: ["init"] }).catch(() => undefined);
      }
      const s = await invoke<Snapshot>("engine_api");
      const j = JSON.stringify(s);
      if (j !== lastJson.current) {
        lastJson.current = j;
        setSnap(s);
      }
      setError(null);
      return s;
    } catch (e) {
      setError(String(e));
      return null;
    }
  }, []);

  // One action at a time (like the Swift app's `busy` guard); a second click while busy says so.
  const guarded = useCallback(async <T,>(n: string, fn: () => Promise<T>): Promise<T | undefined> => {
    if (busyRef.current) {
      setError("BHServe is busy with another action — try again in a moment.");
      return undefined;
    }
    busyRef.current = true;
    setBusy(true);
    setNote(n);
    try {
      return await fn();
    } finally {
      busyRef.current = false;
      setBusy(false);
      setNote(null);
    }
  }, []);

  const exec = (args: string[], env?: Record<string, string>, admin = false) =>
    invoke<RunResult>("engine_run", { args, env: envList(env), admin });

  const control = useCallback(
    async (action: string, target: string, fresh?: Snapshot | null) => {
      const cur = fresh ?? snap;
      await guarded(`${action} ${target}…`, async () => {
        // Same rule as AppState.control: DNS runs as the user, only its one-time setup needs admin;
        // nginx/all need root for :80/:443 until the password-less helper is installed.
        let needsPrompt = false;
        if (info?.os === "macos") {
          const hs = await invoke<{ dnsNeedsAdmin: boolean }>("host_state", { tld: cur?.config.tld ?? "test" });
          const dnsLike = target === "dnsmasq" || target === "dns";
          needsPrompt =
            (dnsLike && hs.dnsNeedsAdmin) ||
            ((target === "nginx" || target === "all") && !cur?.helper) ||
            (target === "all" && action === "start" && hs.dnsNeedsAdmin);
        }
        try {
          const r = await exec([action, target], undefined, needsPrompt);
          if (!r.ok) setError(r.stderr.trim() || r.stdout.trim() || `${action} ${target} failed`);
        } catch (e) {
          setError(String(e));
        }
        await reload();
      });
    },
    [guarded, info, snap, reload],
  );

  const runUser = useCallback(
    async (args: string[], n: string, env?: Record<string, string>) =>
      (await guarded(n, async () => {
        try {
          const r = await exec(args, env);
          if (!r.ok) {
            setError(r.stderr.trim() || r.stdout.trim() || `${args.join(" ")} failed`);
            return false;
          }
          await reload();
          return true;
        } catch (e) {
          setError(String(e));
          return false;
        }
      })) ?? false,
    [guarded, reload],
  );

  const runCapturing = useCallback(
    async (args: string[], n: string, title: string, env?: Record<string, string>) =>
      (await guarded(n, async () => {
        try {
          const r = await exec(args, env);
          setResult({ title, ok: r.ok, steps: parseSteps(r.ok ? r.stdout : r.stderr || r.stdout) });
          await reload();
          return r.ok;
        } catch (e) {
          setResult({ title, ok: false, steps: [{ ok: false, text: String(e) }] });
          return false;
        }
      })) ?? false,
    [guarded, reload],
  );

  const query = useCallback((args: string[]) => exec(args), []);

  // Menu-bar Start/Stop/Restart All arrive as events (the webview lives on while the window is hidden).
  const controlRef = useRef(control);
  controlRef.current = control;
  useEffect(() => {
    const un = listen<string>("tray-action", (e) => {
      if (["start", "stop", "restart"].includes(e.payload)) controlRef.current(e.payload, "all");
    });
    return () => { un.then((f) => f()); };
  }, []);

  // bootAutostart: once the first snapshot is in, start everything if "start services on launch" is on.
  const booted = useRef(false);
  useEffect(() => {
    if (!snap || !info || booted.current) return;
    booted.current = true;
    if (snap.config.autostart) controlRef.current("start", "all");
  }, [snap, info]);

  useEffect(() => {
    invoke<Info>("engine_info").then(setInfo).catch((e) => setError(String(e)));
    reload();
    const t = window.setInterval(() => {
      if (!document.hidden && !busyRef.current) reload();
    }, 5000);
    return () => window.clearInterval(t);
  }, [reload]);

  const value = useMemo<Store>(
    () => ({ snap, info, busy, note, error, result, setError, setResult, reload, control, runUser, runCapturing, query }),
    [snap, info, busy, note, error, result, reload, control, runUser, runCapturing, query],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
