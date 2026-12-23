// The rules every page shares: names, ports, folders, addresses, paging and what a new site needs.
// No React here, so it can be tested (common.test.ts). Ports of SitesView.swift (AddSiteSheet.cleanName, SitePaging), Models.swift (Site helpers)
// and AppState.swift (realSites, phpChoices, siteRequirements, missingForSite).
import type { EngineConfig, Site, SitePlan, Snapshot } from "../../types";

/** BHServe-managed tool sites — not real websites, hidden from the site lists (AppState.systemSites). */
export const SYSTEM_SITES = ["phpmyadmin", "adminer", "mailpit"];

export const DEFAULT_API_PATHS = "api|storage|sanctum|admin|livewire|vendor|build|up";

export const realSites = (snap: Snapshot | null): Site[] =>
  (snap?.sites ?? []).filter((s) => !SYSTEM_SITES.includes(s.name));

/** AddSiteSheet.cleanName: trim, lowercase, spaces → hyphens. */
export const cleanName = (raw: string) => raw.trim().toLowerCase().replace(/ /g, "-");

// The engine's own name rules (engine/bhserve): `site add` uses valid_site_name, `nodesite add` /
// `pysite add` the stricter no-dot form. Checked here too so unchecked text never reaches the engine.
const PHP_NAME = /^[a-z0-9][a-z0-9.-]*$/;
const APP_NAME = /^[a-z0-9][a-z0-9-]*$/;

/** null = valid; otherwise the reason (same wording as the engine's error). */
export function nameError(name: string, isApp: boolean): string | null {
  if (!name) return null; // empty just disables the button
  if (name.length > 63) return "Name is too long (63 characters max).";
  if (isApp ? !APP_NAME.test(name) : !PHP_NAME.test(name) || name.includes("..") || name.endsWith(".")) {
    return isApp
      ? "Use lowercase letters, digits and hyphens (start with a letter or digit)."
      : "Use lowercase letters, digits, hyphens and dots (start with a letter or digit).";
  }
  return null;
}

// ── Folders: each OS's own full paths ──
/** Windows: C:\x, C:/x or a network folder \\server\share. macOS + Linux: /x. */
export const isAbsPath = (p: string, os?: string) =>
  (os === "windows" ? /^([A-Za-z]:[\\/]|[\\/]{2}[^\\/]+[\\/]+[^\\/]+)/ : /^\//).test(p.trim());
export const pathExample = (os?: string) => (os === "windows" ? "C:\\path\\to\\app" : "/path/to/app");
/** Folder / command text: one line, no control characters. */
export const oneLine = (s: string) => !/[\u0000-\u001f\u007f]/.test(s);

/** An app's folder. null = fine (or still empty). */
export function dirError(path: string, os?: string): string | null {
  if (!path.trim()) return null;
  if (!isAbsPath(path, os)) return `Use a full folder path, like ${pathExample(os)}.`;
  return oneLine(path) ? null : "The folder must be a single line.";
}

/** A site's root also lands in the nginx config, so the engines refuse a few characters more. */
export function rootError(path: string, os?: string): string | null {
  const p = path.trim();
  if (dirError(p, os)) return dirError(p, os);
  if (os === "windows") return /[;"{}$]/.test(p) ? "The path must not contain ; \" { } or $." : null;
  return /[;"{}$\\]/.test(p) ? "The path must not contain ; \" { } $ or \\." : null;
}

// ── Ports: always plain numbers ("080" is 80) ──
export function portNumber(p: string): number | null {
  const n = /^\d{1,10}$/.test(p.trim()) ? parseInt(p.trim(), 10) : 0;
  return n >= 1 && n <= 65535 ? n : null;
}
export const validPort = (p: string) => portNumber(p) !== null;

type Ports = Pick<EngineConfig, "http_port" | "https_port">;

/** The engine takes one port at a time, and the two must never be equal: order the changes, and
 *  exchange them (80 ↔ 443) through a free port. */
export function portSteps(old: Ports, http: number, https: number): [string, string][] {
  const steps: [string, string][] = [];
  const set = (k: string, n: number) => steps.push([k, String(n)]);
  if (http === old.https_port && https === old.http_port) {
    set("http_port", [8081, 8082, 8083].find((p) => p !== http && p !== https)!);
    set("https_port", https);
    set("http_port", http);
  } else if (http === old.https_port) {
    set("https_port", https);
    set("http_port", http);
  } else {
    if (http !== old.http_port) set("http_port", http);
    if (https !== old.https_port) set("https_port", https);
  }
  return steps;
}

/** `--api-paths` is pasted into an nginx `location ~ ^/(…)` regex: only plain segments joined by `|`. */
export const validApiPaths = (s: string) => /^[A-Za-z0-9_.-]+(\|[A-Za-z0-9_.-]+)*$/.test(s);

/** A subdomain or full host, lowercase (the engine runs valid_host on the result). */
export const validSubdomain = (v: string) => /^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/.test(v) && !v.includes("..");

// ── Site model helpers (Models.swift) ──
export const serverKind = (s: Site) =>
  s.node ? "node" : s.python ? "python" : s.server === "openlitespeed" ? "ols" : s.server || "nginx";
export const serverName = (kind: string) => (kind === "ols" ? "OpenLiteSpeed" : kind);
export const hasBackend = (s: Site) => !!(s.beDir ?? "").trim();
export const nodeRunning = (s: Site) => !!s.node && !!s.feRunning && (!hasBackend(s) || !!s.beRunning);
export const runDot = (s: Site) => (s.node ? nodeRunning(s) : s.python ? !!s.pyRunning : s.enabled !== false);
/** Every address of this computer's web server: the configured port, left out only when it is 80 / 443. */
export function hostUrl(ports: Ports | undefined, secure: boolean | undefined, host: string) {
  const port = Number(secure ? ports?.https_port : ports?.http_port);
  return `${secure ? "https" : "http"}://${host}${!port || port === (secure ? 443 : 80) ? "" : `:${port}`}`;
}
export const siteUrl = (ports: Ports | undefined, s: Site) => hostUrl(ports, s.secure, s.domain);
/** Our engine names → Adminer's (the ?bhs= link of engine/adminer-login.php logs in to that server at once). */
const ADMINER: Record<string, string> = { mysql: "server", pg: "pgsql", mongodb: "mongo" };
export const adminerLink = (base: string, engine: string, db = "") =>
  `${base}/?bhs=${ADMINER[engine]}${db ? `&bhsdb=${encodeURIComponent(db)}` : ""}`;
export const engineLabel = (engine: string) =>
  ({ pg: "PostgreSQL", mongodb: "MongoDB", mysql: "MySQL / MariaDB" })[engine] ?? engine;
export const tunnelUrl = (s: Site) => (s.tunnel && s.tunnel.trim() !== "" ? s.tunnel : null);

// ── AppState helpers ──
export const phpChoices = (snap: Snapshot | null) =>
  (snap?.services ?? []).filter((x) => x.role === "php" && x.installed).map((x) => x.key);
export const svcInstalled = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.installed);
export const svcRunning = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.running);
export const nginxRunning = (snap: Snapshot | null) => svcRunning(snap, "nginx");

// ── What Settings says a new site gets ──
/** The engines report "8.5" or "php@8.5"; the service key is "php@8.5". */
export const phpKey = (v: string) => (v.startsWith("php") ? v : `php@${v}`);
export function defaultPhp(snap: Snapshot | null): string {
  const want = phpKey(snap?.config.default_php || "8.5"), have = phpChoices(snap);
  return have.includes(want) ? want : have[0] ?? want;
}
/** OpenLiteSpeed exists only where the engine lists it (Linux). */
export const serverChoices = (snap: Snapshot | null) =>
  ["nginx", "apache", ...(snap?.services.some((x) => x.key === "openlitespeed") ? ["ols"] : [])];
export const defaultServer = (snap: Snapshot | null) =>
  serverChoices(snap).find((x) => x === snap?.config.default_web) ?? "nginx";

/** Do the sites come up by themselves after a restart? Linux starts them at boot, without the app. */
export const startsWithComputer = (snap: Snapshot | null, os?: string) =>
  !!snap?.loginitem && (os === "linux" || !!snap.config.autostart);

export interface Requirement { key: string; label: string }

/** AppState.siteRequirements: services a site of this type needs installed AND running. */
export function siteRequirements(snap: Snapshot | null, type: string, php: string, server: string): Requirement[] {
  const reqs: Requirement[] = [];
  if (type === "node") {
    reqs.push({ key: "nginx", label: "nginx" }, { key: "fnm", label: "Node (fnm)" });
  } else if (type === "python") {
    reqs.push({ key: "nginx", label: "nginx" }, { key: "python", label: "Python" });
  } else {
    // nginx always owns :80/:443; an Apache site is fronted by nginx, so it needs BOTH.
    reqs.push({ key: "nginx", label: "nginx" });
    // Apache is "httpd" in the macOS/Linux engine and "apache" on Windows.
    if (server === "apache") reqs.push({ key: snap?.services.some((x) => x.key === "apache") ? "apache" : "httpd", label: "Apache" });
    if (server === "ols") reqs.push({ key: "openlitespeed", label: "OpenLiteSpeed" });
    if (type === "php" || type === "laravel" || type === "wordpress") {
      const db = svcRunning(snap, "mysql") ? "mysql" : svcInstalled(snap, "mariadb") ? "mariadb" : svcInstalled(snap, "mysql") ? "mysql" : "mariadb";
      reqs.push({ key: php, label: `PHP ${php.replace("php@", "")}` });
      reqs.push({ key: db, label: db === "mysql" ? "MySQL" : "MariaDB" });
    }
  }
  return reqs;
}

/** Tools have nothing to start; OpenLiteSpeed is started by the engine with its first site. */
export const needsStart = (key: string) => !["fnm", "python", "openlitespeed"].includes(key);
export const missingForSite = (snap: Snapshot | null, type: string, php: string, server: string) =>
  siteRequirements(snap, type, php, server).filter((r) => !svcInstalled(snap, r.key) || (needsStart(r.key) && !svcRunning(snap, r.key)));

/** `site plan <name> --json`: what a removal with files and database would delete. Throws on anything unexpected. */
export function parsePlan(out: string, name: string): SitePlan {
  const p = JSON.parse(out) as SitePlan;
  const ok = p?.name === name
    && typeof p.files?.delete === "boolean" && typeof p.files.path === "string" && (!p.files.delete || p.files.path !== "")
    && typeof p.database?.delete === "boolean" && typeof p.database.name === "string" && (!p.database.delete || p.database.name !== "");
  if (!ok) throw new Error("BHServe could not work out what would be deleted.");
  return p;
}

// ── Paging (SitePaging) — size <= 0 means "All" ──
export const pageCount = (count: number, size: number) => (size <= 0 ? 1 : Math.max(1, Math.ceil(count / size)));
export function pageSlice<T>(items: T[], page: number, size: number): T[] {
  if (!items.length || size <= 0) return items;
  const p = Math.min(Math.max(0, page), pageCount(items.length, size) - 1);
  return items.slice(p * size, p * size + size);
}

/** Per-page default; the Swift app keeps it in Settings (UserDefaults). Read the same key from
 *  localStorage so a ported Settings page can set it; falls back to the Swift defaults. */
export function perPageDefault(key: "sidebarSitesPerPage" | "homeSitesPerPage" | "appsPerPage", fallback: number) {
  const v = Number(localStorage.getItem(key));
  return Number.isInteger(v) && v > 0 ? v : fallback;
}
