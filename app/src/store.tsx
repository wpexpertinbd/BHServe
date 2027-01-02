// App state: snapshot + busy + error + the run helpers.
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { RunResult, Snapshot } from "./types";
import { askNow } from "./poll";
import { actionKey, dropNotice, failText, putNotice, resultSteps, warnText, type Notice, type Step } from "./notices";

if (!(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
  // A dead bridge must never look like an empty-but-working app.
  throw new Error("BHServe: the Tauri bridge is missing — this page only runs inside the app.");
}

export interface ActionResult { title: string; ok: boolean; steps: Step[] }

interface Info { path: string; os: string; version: string; startPage?: string }

interface Store {
  snap: Snapshot | null;
  info: Info | null;
  busy: boolean;
  note: string | null;
  /** Failed actions. Each stays until it is dismissed or that action succeeds; a refresh never clears it. */
  errors: Notice[];
  /** The last refresh failed; gone with the next good one. */
  refreshError: string | null;
  result: ActionResult | null;
  /** `key` names the action. null removes that action's error, or all of them without a key. */
  setError(text: string | null, key?: string, warn?: boolean): void;
  setResult(r: ActionResult | null): void;
  /** Refresh; resolves to the fresh snapshot (null when it could not be read). */
  reload(): Promise<Snapshot | null>;
  /** The newest snapshot, for code that runs on after its render (the actions refresh it themselves). */
  latest(): Snapshot | null;
  /** All run helpers resolve to false when the action failed; its error is then on screen. */
  control(action: string, target: string, warn?: (reason: string) => string): Promise<boolean>;
  /** `warn`: a step that may fail; makes a warning out of the reason. */
  runUser(args: string[], note: string, env?: Record<string, string>, warn?: (reason: string) => string): Promise<boolean>;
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

export function StoreProvider({ children }: { children: ReactNode }) {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [info, setInfo] = useState<Info | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [errors, setErrors] = useState<Notice[]>([]);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [result, setResult] = useState<ActionResult | null>(null);
  const busyRef = useRef(false);
  const didInit = useRef(false);
  const lastJson = useRef("");
  const snapRef = useRef<Snapshot | null>(null);
  const asked = useRef(0), shown = useRef(0);
  const latest = useCallback(() => snapRef.current, []);

  const setError = useCallback((text: string | null, key?: string, warn?: boolean) => {
    setErrors((l) => text !== null ? putNotice(l, { key: key ?? text, text, warn }) : key === undefined ? [] : dropNotice(l, key));
  }, []);

  const reload = useCallback(async () => {
    const id = ++asked.current;
    try {
      if (!didInit.current) {
        didInit.current = true;
        // make sure ~/.bhserve exists (idempotent, needs no Homebrew) so `api` works
        await invoke<RunResult>("engine_run", { args: ["init"] }).catch(() => undefined);
      }
      const s = await invoke<Snapshot>("engine_api");
      if (id < shown.current) return snapRef.current; // a newer answer is already on screen
      shown.current = id;
      const j = JSON.stringify(s);
      if (j !== lastJson.current) {
        lastJson.current = j;
        snapRef.current = s;
        setSnap(s);
      }
      setRefreshError(null);
      return s;
    } catch (e) {
      setRefreshError(String(e));
      return null;
    }
  }, []);

  // One action at a time (like the Swift app's `busy` guard); a second click while busy says so.
  const guarded = useCallback(async <T,>(n: string, fn: () => Promise<T>): Promise<T | undefined> => {
    if (busyRef.current) {
      setError("BHServe is busy with another action — try again in a moment.", "busy");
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
      setError(null, "busy");
    }
  }, [setError]);

  const exec = (args: string[], env?: Record<string, string>) =>
    invoke<RunResult>("engine_run", { args, env: envList(env) });

  /** One engine run: its error stays under the action's key, its success clears it, and the page is refreshed. */
  const act = useCallback(
    async (args: string[], n: string, run: () => Promise<RunResult>, warn?: (reason: string) => string) =>
      (await guarded(n, async () => {
        const key = actionKey(args);
        let ok = false;
        try {
          const r = await run();
          ok = r.ok;
          const why = failText(r, `${key} failed`);
          setError(ok ? warnText(r) || null : warn ? warn(why) : why, key, ok || !!warn);
        } catch (e) {
          setError(warn ? warn(String(e)) : String(e), key, !!warn);
        }
        await reload(); // after a failure too: part of the work may be done
        return ok;
      })) ?? false,
    [guarded, reload, setError],
  );

  const control = useCallback(
    (action: string, target: string, warn?: (reason: string) => string) => act([action, target], `${action} ${target}…`, () => exec([action, target]), warn),
    [act],
  );

  const runUser = useCallback(
    (args: string[], n: string, env?: Record<string, string>, warn?: (reason: string) => string) =>
      act(args, n, () => exec(args, env), warn),
    [act],
  );

  const runCapturing = useCallback(
    async (args: string[], n: string, title: string, env?: Record<string, string>) =>
      (await guarded(n, async () => {
        let ok = false;
        try {
          const r = await exec(args, env);
          ok = r.ok;
          setResult({ title, ok, steps: resultSteps(r) });
          setError(ok ? null : failText(r, `${actionKey(args)} failed`), actionKey(args)); // stays when the sheet is closed
        } catch (e) {
          setResult({ title, ok: false, steps: [{ ok: false, text: String(e) }] });
          setError(String(e), actionKey(args));
        }
        await reload();
        return ok;
      })) ?? false,
    [guarded, reload, setError],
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

  // Windows: a shutdown was cancelled, and these did not start again.
  useEffect(() => {
    const un = listen<string>("not-back", (e) => setError(`Windows was not shut down after all, but these did not start again: ${e.payload}. Please start them yourself.`, "not-back"));
    return () => { un.then((f) => f()); };
  }, [setError]);

  // bootAutostart: once the first snapshot is in, start everything if "start services on launch" is on.
  const booted = useRef(false);
  useEffect(() => {
    if (!snap || !info || booted.current) return;
    booted.current = true;
    if (snap.config.autostart) controlRef.current("start", "all");
  }, [snap, info]);

  useEffect(() => {
    invoke<Info>("engine_info").then(setInfo).catch((e) => setError(String(e), "engine_info"));
    reload();
    let asking = false; // a slow answer is waited for, not asked for again
    const ask = () => {
      if (!askNow({ hidden: document.hidden, busy: busyRef.current, asking, answered: snapRef.current !== null })) return;
      asking = true;
      void reload().finally(() => { asking = false; });
    };
    const t = window.setInterval(ask, 5000);
    document.addEventListener("visibilitychange", ask); // the window was opened: not up to 5 s with the old status
    return () => { window.clearInterval(t); document.removeEventListener("visibilitychange", ask); };
  }, [reload, setError]);

  const value = useMemo<Store>(
    () => ({ snap, info, busy, note, errors, refreshError, result, setError, setResult, reload, latest, control, runUser, runCapturing, query }),
    [snap, info, busy, note, errors, refreshError, result, setError, reload, latest, control, runUser, runCapturing, query],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
