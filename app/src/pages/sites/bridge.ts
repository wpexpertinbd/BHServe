// Native helpers from the Rust bridge (folder picker, editor, terminal, .env) — the Swift app did
// these with NSOpenPanel / `open -a` / FileManager (AppState.openInEditor, openTerminal, saveEnv).
import { invoke } from "@tauri-apps/api/core";
import { openPath } from "@tauri-apps/plugin-opener";

type OnError = (e: string) => void;

/** bhChooseFolder: the picked absolute path, or null if cancelled / failed. Starts at `start` when it is a path. */
export async function pickFolder(start: string | undefined, onError: OnError): Promise<string | null> {
  try {
    const s = start?.trim();
    return await invoke<string | null>("pick_folder", s && s.startsWith("/") ? { start: s } : {});
  } catch (e) {
    onError(String(e));
    return null;
  }
}

/** Open a folder in the file manager (AppState.openInFinder). */
export async function openFolder(path: string | undefined, onError: OnError) {
  if (!path) return;
  try { await openPath(path); } catch (e) { onError(String(e)); }
}

/** VS Code → Cursor → Sublime Text → PhpStorm; no editor installed → reveal the folder instead (as Swift). */
export async function openInEditor(path: string | undefined, onError: OnError) {
  if (!path) return;
  try {
    const used = await invoke<string | null>("open_in_editor", { path });
    if (used === null) await openPath(path);
  } catch (e) {
    onError(String(e));
  }
}

/** Open a terminal at the folder — iTerm if installed, else Terminal.app (AppState.openTerminal). */
export async function openTerminal(path: string | undefined, onError: OnError) {
  if (!path) return;
  try { await invoke<void>("open_terminal", { path }); } catch (e) { onError(String(e)); }
}

export const envRead = (site: string, part: "fe" | "be") =>
  invoke<{ path: string; content: string }>("env_read", { site, part });
export const envWrite = (site: string, part: "fe" | "be", content: string) =>
  invoke<void>("env_write", { site, part, content });
