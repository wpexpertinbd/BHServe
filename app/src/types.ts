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
  brew?: boolean;
  cloudflared?: boolean;
  loginitem?: boolean;
  dbfast?: boolean;
  dbfastSupported?: boolean;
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
  const i = v.search(/[(,]/);
  if (i >= 0) v = v.slice(0, i);
  return v.trim();
}

/** Roles the engine can start/stop (ServicesView.swift `manageable`). */
export const MANAGEABLE = ["php", "web", "db", "cache", "mail", "dns"];
