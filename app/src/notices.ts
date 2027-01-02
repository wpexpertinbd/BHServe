// Errors the user must see, and how an engine run becomes one. No React here, so it can be tested.
import type { RunResult } from "./types";

/** `key` names the action: only that action's own success (or Dismiss) removes the notice. */
export interface Notice { key: string; text: string; warn?: boolean }

export const dropNotice = (list: Notice[], key: string): Notice[] =>
  list.some((n) => n.key === key) ? list.filter((n) => n.key !== key) : list;
export const putNotice = (list: Notice[], n: Notice): Notice[] => [...dropNotice(list, n.key), n];

/** The action without its values, so a retry with a corrected value counts as the same action:
 *  "site add shop --php …" → "site add shop", "config set http_port 80" → "config set http_port". */
export function actionKey(args: string[]): string {
  const flag = args.findIndex((a) => a.startsWith("--"));
  return (flag < 0 ? args : args.slice(0, flag)).slice(0, args[1] === "subdomain" ? 4 : 3).join(" ");
}

const lines = (t: string) => t.split("\n").map((l) => l.trim()).filter(Boolean);
const unmark = (l: string) => l.replace(/^✗\s*/, "");

/** Why a run failed. An action on several services reports the failed ones among its normal output. */
export function failText(r: RunResult, fallback: string): string {
  const err = lines(r.stderr).map(unmark);
  const failed = lines(r.stdout).filter((l) => l.startsWith("✗")).map(unmark).filter((l) => !err.includes(l));
  const text = [...err, ...failed].join("\n") || r.stdout.trim() || fallback;
  return text.length > 4000 ? `…${text.slice(-4000)}` : text;
}

/** What went only half as wished in a run that was good otherwise ("PHP 8.5 can't load …"). Empty: nothing. */
export const warnText = (r: RunResult): string =>
  lines(`${r.stdout}\n${r.stderr}`).filter((l) => l.startsWith("! ")).map((l) => l.slice(2).trim()).filter((l, i, all) => all.indexOf(l) === i).join("\n").slice(0, 4000);

export interface Step { ok: boolean | null; text: string }

/** Engine output → ✓/✗ steps for the result sheet (AppState.parseSteps). */
export function parseSteps(out: string): Step[] {
  return out
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "")
    .map((t): Step | null => {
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

/** A failed run shows what was done as well as what failed. */
export function resultSteps(r: RunResult): Step[] {
  const steps = parseSteps(r.ok ? r.stdout : `${r.stdout}\n${r.stderr}`);
  return !r.ok && !steps.some((s) => s.ok === false) ? [...steps, { ok: false, text: "It did not finish." }] : steps;
}
