// Shared Sites helpers: validation, paging, URLs and the add-site requirement guard.
// Ports of SitesView.swift (AddSiteSheet.cleanName, SitePaging), Models.swift (Site helpers)
// and AppState.swift (realSites, phpChoices, siteRequirements, missingForSite).
import type { Site, Snapshot } from "../../types";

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

/** Engine valid_site_root: an absolute path without ; " { } $ \ or a newline. */
export function rootError(path: string): string | null {
  const p = path.trim();
  if (!p) return null;
  if (!p.startsWith("/")) return "Use an absolute path (starting with /).";
  if (/[;"{}$\\\n\r]/.test(p)) return "The path must not contain ; \" { } $ or \\.";
  return null;
}

export const validPort = (p: string) => /^\d{1,5}$/.test(p.trim()) && +p > 0 && +p <= 65535;

/** A subdomain or full host, lowercase (the engine runs valid_host on the result). */
export const validSubdomain = (v: string) => /^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/.test(v) && !v.includes("..");

// ── Site model helpers (Models.swift) ──
export const serverKind = (s: Site) => (s.node ? "node" : s.python ? "python" : s.server || "nginx");
export const hasBackend = (s: Site) => !!s.beDir;
export const nodeRunning = (s: Site) => !!s.node && !!s.feRunning && (!hasBackend(s) || !!s.beRunning);
export const runDot = (s: Site) => (s.node ? nodeRunning(s) : s.python ? !!s.pyRunning : s.enabled !== false);
export const siteUrl = (s: Site) => `${s.secure ? "https" : "http"}://${s.domain}`;
export const tunnelUrl = (s: Site) => (s.tunnel && s.tunnel.trim() !== "" ? s.tunnel : null);

// ── AppState helpers ──
export const phpChoices = (snap: Snapshot | null) =>
  (snap?.services ?? []).filter((x) => x.role === "php" && x.installed).map((x) => x.key);
export const svcInstalled = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.installed);
export const svcRunning = (snap: Snapshot | null, k: string) => !!snap?.services.some((x) => x.key === k && x.running);
export const nginxRunning = (snap: Snapshot | null) => svcRunning(snap, "nginx");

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
    if (type === "php" || type === "laravel" || type === "wordpress") {
      const db = svcInstalled(snap, "mariadb") ? "mariadb" : svcInstalled(snap, "mysql") ? "mysql" : "mariadb";
      reqs.push({ key: php, label: `PHP ${php.replace("php@", "")}` });
      reqs.push({ key: db, label: db === "mysql" ? "MySQL" : "MariaDB" });
    }
  }
  return reqs;
}

export const missingForSite = (snap: Snapshot | null, type: string, php: string, server: string) =>
  siteRequirements(snap, type, php, server).filter((r) => !svcInstalled(snap, r.key) || !svcRunning(snap, r.key));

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
