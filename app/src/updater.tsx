// In-app updater state (port of AppState's self-update part). The Rust side does the checking,
// downloading and signature check; the page only shows status and asks before installing.
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Modal } from "./ui";
import { useStore } from "./store";

export const RELEASES_PAGE = "https://github.com/wpexpertinbd/BHServe/releases/latest";

export interface Available { version: string; assetName: string | null; pageUrl: string }
export type UpdateStatus =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "upToDate" }
  | { kind: "available"; a: Available }
  | { kind: "working"; a: Available }
  | { kind: "installed"; version: string }
  | { kind: "failed"; message: string };

interface Updater {
  status: UpdateStatus;
  auto: boolean;
  setAuto(v: boolean): void;
  /** True when a newer, signed installer was found (sidebar dot + prompt). */
  available: Available | null;
  prompt: boolean;
  dismissPrompt(): void;
  check(auto?: boolean): Promise<void>;
  install(): Promise<void>;
}

const Ctx = createContext<Updater | null>(null);
export const useUpdater = () => {
  const u = useContext(Ctx);
  if (!u) throw new Error("useUpdater outside provider");
  return u;
};

const AUTO_KEY = "autoUpdateCheck";
const POLL_MS = 6 * 60 * 60 * 1000;

export function UpdaterProvider({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<UpdateStatus>({ kind: "idle" });
  const [auto, setAutoState] = useState(() => localStorage.getItem(AUTO_KEY) !== "false");
  const [prompt, setPrompt] = useState(false);
  const prompted = useRef(false);
  const statusRef = useRef(status);
  statusRef.current = status;

  const setAuto = useCallback((v: boolean) => {
    localStorage.setItem(AUTO_KEY, v ? "true" : "false");
    setAutoState(v);
  }, []);

  // `auto` = a quiet background check: no spinner, no "check failed" (offline at login is normal),
  // throttled by the Rust side; it only ever promotes the status to "available".
  const check = useCallback(async (isAuto = false) => {
    const k = statusRef.current.kind;
    if (k === "working" || k === "checking") return;
    if (!isAuto) setStatus({ kind: "checking" });
    try {
      const r = await invoke<{ status: string; available?: Available }>("update_check", { auto: isAuto });
      if (r.status === "available" && r.available) {
        setStatus({ kind: "available", a: r.available });
        if (isAuto && r.available.assetName && !prompted.current) {
          prompted.current = true;
          setPrompt(true);
        }
      } else if (!isAuto && r.status === "upToDate") {
        setStatus({ kind: "upToDate" });
      }
    } catch (e) {
      if (!isAuto) setStatus({ kind: "failed", message: String(e) });
    }
  }, []);

  const install = useCallback(async () => {
    const s = statusRef.current;
    if (s.kind !== "available" || !s.a.assetName) return;
    setStatus({ kind: "working", a: s.a });
    try {
      const r = await invoke<string>("update_install");
      // "quitting": the installer replaces the app (macOS .pkg reopens it); "installed": Linux .deb.
      if (r === "installed") setStatus({ kind: "installed", version: s.a.version });
    } catch (e) {
      setStatus({ kind: "failed", message: String(e) });
    }
  }, []);

  const autoRef = useRef(auto);
  autoRef.current = auto;
  useEffect(() => {
    if (autoRef.current) check(true);
    const t = window.setInterval(() => { if (autoRef.current) check(true); }, POLL_MS);
    // Opening the window is a natural moment to look again (still throttled to 1 per 30 min).
    const vis = () => { if (!document.hidden && autoRef.current) check(true); };
    document.addEventListener("visibilitychange", vis);
    return () => { window.clearInterval(t); document.removeEventListener("visibilitychange", vis); };
  }, [check]);

  const available = status.kind === "available" && status.a.assetName ? status.a : null;
  const value = useMemo<Updater>(
    () => ({ status, auto, setAuto, available, prompt, dismissPrompt: () => setPrompt(false), check, install }),
    [status, auto, setAuto, available, prompt, check, install],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

/** "Install vX now?" — the app quits while the installer runs (macOS/Windows), so say so first. */
export function UpdateConfirm({ onClose }: { onClose(): void }) {
  const u = useUpdater();
  const os = useStore().info?.os;
  const a = u.status.kind === "available" ? u.status.a : null;
  if (!a) return null;
  return (
    <Modal title={`Update to BHServe ${a.version}?`} onClose={onClose}>
      <p className="muted">
        BHServe downloads the installer and checks BiswasHost's signature before opening it.
        {os === "linux" ? " You'll be asked for your password to install it."
          : os === "macos" ? " BHServe quits while it installs and opens again afterwards."
          : " BHServe closes while the installer runs."}
        {" "}Your sites, databases and settings are kept.
      </p>
      <div className="modal-actions">
        <button className="btn" onClick={onClose}>Later</button>
        <button className="btn primary" onClick={() => { onClose(); void u.install(); }}>Update now</button>
      </div>
    </Modal>
  );
}
