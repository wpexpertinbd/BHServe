// Shape of `bhserve api` (macOS/Linux bash engine). Keys are as the engine prints them.
export interface EngineConfig {
  tld: string;
  http_port: number;
  https_port: number;
  default_php: string;
  default_web: string;
  brew_prefix: string;
  sites_root: string;
  autostart?: boolean;
}

export interface Service {
  key: string;
  formula: string;
  role: string;
  installed: boolean;
  running: boolean;
  version: string;
  enabled?: boolean;
}

export interface Site {
  name: string;
  domain: string;
  aliases?: string[];
  php?: string;
  root?: string;
  secure?: boolean;
  enabled?: boolean;
  server?: string;
  tunnel?: string;
  tool?: boolean;
  /** phpMyAdmin and Adminer only; empty when unknown. */
  version?: string;
  node?: boolean;
  feRunning?: boolean;
  beRunning?: boolean;
  fePort?: string;
  bePort?: string;
  feDir?: string;
  beDir?: string;
  feCmd?: string;
  beCmd?: string;
  apiPaths?: string;
  python?: boolean;
  pyRunning?: boolean;
  pyPort?: string;
  pyDir?: string;
  pyCmd?: string;
  pyVenv?: string;
  pyVer?: string;
}

export interface Snapshot {
  config: EngineConfig;
  services: Service[];
  sites: Site[];
  helper?: boolean;
  /** macOS: nginx still runs as root through the old sudo rule. */
  rootNginx?: boolean;
  brew?: boolean;
  cloudflared?: boolean;
  loginitem?: boolean;
  dbfast?: boolean;
  dbfastSupported?: boolean;
}

/** `site plan <name> --json`. `delete: false` = it stays, and `reason` says why. */
export interface SitePlan {
  name: string;
  files: { path: string; delete: boolean; kind: "project" | "root"; reason: string };
  database: { name: string; engine: string; delete: boolean; user: boolean; reason: string };
}

export interface RunResult {
  ok: boolean;
  code: number;
  stdout: string;
  stderr: string;
}

export const ROLES: { key: string; title: string }[] = [
  { key: "php", title: "PHP" },
  { key: "web", title: "Web Server" },
  { key: "db", title: "Databases" },
  { key: "cache", title: "Cache" },
  { key: "dns", title: "DNS" },
  { key: "tls", title: "TLS / Certificates" },
  { key: "mail", title: "Mail" },
  { key: "node", title: "Node" },
  { key: "python", title: "Python" },
];

/** "nginx version: nginx/1.31" → "nginx/1.31"; "PHP 8.4.28 (cli) …" → "PHP 8.4.28" (as Models.swift). */
export function shortVersion(v: string): string {
  for (const p of ["nginx version: ", "Server version: ", "mariadb from ", "mysql from "]) {
    if (v.startsWith(p)) v = v.slice(p.length);
  }
  // "mariadbd Ver 11.8.6-MariaDB-5ubuntu0.1 from U…", "nginx/1.31.11", "postgres (PostgreSQL) 17.2" → the number.
  const n = v.match(/(?:Distrib )(\d+(?:\.\d+)+)/) ?? v.match(/(\d+(?:\.\d+)+)/);
  if (n) return n[1];
  const i = v.search(/[(,]/);
  if (i >= 0) v = v.slice(0, i);
  return v.trim();
}

/** Roles the engine can start/stop (ServicesView.swift `manageable`). */
export const MANAGEABLE = ["php", "web", "db", "cache", "mail", "dns"];

/** mkcert, fnm and python are tools: nothing keeps running, so once installed they are ready to use. */
export function serviceState(s: Service): "Running" | "Ready" | "Stopped" | "Not installed" {
  if (!s.installed) return "Not installed";
  if (!MANAGEABLE.includes(s.role)) return "Ready";
  return s.running ? "Running" : "Stopped";
}
