// Site actions — one function per AppState.swift method used by the pages, with the same engine args,
// busy note, env and trailing nginx restart. No React here, so it can be tested with a fake engine.
import type { SitePlan, Snapshot } from "../../types";
import { actionKey } from "../../notices.ts";
import { hostUrl, needsStart, portNumber, siteRequirements, svcInstalled, svcRunning } from "./common.ts";

/** For verbs ALWAYS followed by a restart of nginx: the engine skips its own unprivileged
 *  reload (AppState.nginxDeferred). Use ONLY where that restart really follows. */
const DEFERRED = { BHSERVE_NGINX_DEFERRED: "1" };

type Env = Record<string, string>;
/** What the actions need from the store. Every run refreshes `latest()`. */
export interface Runner {
  reload(): Promise<Snapshot | null>;
  latest(): Snapshot | null;
  control(action: string, target: string): Promise<boolean>;
  runUser(args: string[], note: string, env?: Env, warn?: (reason: string) => string): Promise<boolean>;
  runCapturing(args: string[], note: string, title: string, env?: Env): Promise<boolean>;
  setError(text: string | null, key?: string, warn?: boolean): void;
}

export interface NewSite { name: string; php: string; server: string; type: string; root: string | null; https: boolean }
export interface NodeSiteInput {
  name: string; feDir: string; feCmd: string; fePort: string;
  beDir: string; beCmd: string; bePort: string; apiPaths: string;
}

/** "080" → "80": the engines paste the port into nginx and JSON as it is. */
const port = (p: string) => String(portNumber(p) ?? "");

export function makeSiteActions(s: Runner, sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))) {
  const { runUser, runCapturing, control } = s;
  const site = (name: string) => s.latest()?.sites.find((x) => x.name === name);
  const restartNginx = () => control("restart", "nginx");
  /** Change a site, then load it. A refused change restarts nothing. */
  const change = async (args: string[], note: string, env?: Env) => (await runUser(args, note, env)) && restartNginx();
  /** Remove a site. It can be gone although a later step (its database, its files) failed. */
  const remove = async (args: string[], note: string, name: string) => {
    const ok = await runUser(args, note);
    if (ok || (s.latest() && !site(name))) await restartNginx();
    return ok;
  };

  const a = {
    /** AppState.ensureSiteServices: install what the site needs, then start it. Stops at the first failure. */
    async ensureSiteServices(type: string, php: string, server: string) {
      const reqs = siteRequirements(await s.reload(), type, php, server);
      for (const r of reqs) {
        if (svcInstalled(s.latest(), r.key)) continue;
        if (!(await runUser(["install", r.key], `installing ${r.label}…`))) return false;
        if (!svcInstalled(s.latest(), r.key)) { s.setError(`${r.label} is still not installed.`, actionKey(["install", r.key])); return false; }
      }
      for (const r of reqs.filter((x) => needsStart(x.key))) {
        if (svcRunning(s.latest(), r.key)) continue;
        if (!(await control("start", r.key))) return false;
        // A database can need a moment before it answers.
        for (let i = 0; i < 5 && !svcRunning(s.latest(), r.key); i++) { await sleep(1000); await s.reload(); }
        if (!svcRunning(s.latest(), r.key)) { s.setError(`${r.label} did not start.`, actionKey(["start", r.key])); return false; }
      }
      return true;
    },

    /** AppState.addSite: result sheet, then ONE nginx restart. HTTPS may fail: the site then works over http. */
    async addSite({ name, php, server, type, root, https }: NewSite) {
      const args = ["site", "add", name, "--php", php, "--server", server, "--type", type, "--https", https ? "on" : "off"];
      if (root) args.push("--root", root);
      const had = !!site(name);
      const note = type === "wordpress" ? `creating ${name} + downloading WordPress…` : `adding ${name}…`;
      if (!(await runCapturing(args, note, `Add site ‘${name}’`, DEFERRED))) {
        if (!had && site(name)) await restartNginx(); // it is there, but a later step failed
        return false;
      }
      const added = site(name);
      if (https && added && !added.secure) {
        // The engine makes the certificate when this computer already trusts BHServe's; `secure` sets that up first.
        const args = ["secure", added.domain];
        const warn = (why: string) =>
          `The site works at ${hostUrl(s.latest()?.config, false, added.domain)}, but HTTPS could not be turned on: ${why}\nYou can try again with “Install SSL” in the site's menu.`;
        if (svcInstalled(s.latest(), "mkcert")) await runUser(args, `enabling HTTPS for ${name}…`, DEFERRED, warn);
        else s.setError(warn("mkcert is not installed (Services page)."), actionKey(args), true);
      }
      await restartNginx(); // loads the new vhost (+ its SSL)
      return true;
    },

    setSitePhp: (name: string, php: string) => change(["site", "php", name, php], `switching ${name} to ${php}…`),
    setSiteServer: (name: string, server: string) => change(["site", "server", name, server], `switching ${name} → ${server}…`, DEFERRED),
    setSiteRoot: (name: string, path: string) => change(["site", "root", name, path.trim()], `changing ${name} root…`),
    setSiteEnabled: (name: string, on: boolean) =>
      change(["site", on ? "enable" : "disable", name], `${on ? "starting" : "stopping"} ${name}…`),

    /** With a plan, its files and database go too: exactly what the dialog showed, or the engine refuses. */
    removeSite(name: string, plan: SitePlan | null) {
      const args = ["site", "rm", name];
      if (plan) {
        args.push("--purge", "--expect-path", plan.files.delete ? plan.files.path : "",
          "--expect-db", plan.database.delete ? plan.database.name : "");
      }
      return remove(args, plan ? `removing ${name} and its data…` : `removing ${name}…`, name);
    },

    addSubdomain: (name: string, v: string) => change(["site", "subdomain", "add", name, v], "adding subdomain…"),
    removeSubdomain: (name: string, v: string) => change(["site", "subdomain", "rm", name, v], "removing subdomain…"),

    // HTTPS: the unprivileged verb issues/re-renders, then a privileged restart applies it.
    async secure(domain: string) {
      const secured = () => !!s.latest()?.sites.find((x) => x.domain === domain)?.secure;
      const ok = await runUser(["secure", domain], `securing ${domain}…`, DEFERRED);
      if (ok || secured()) await restartNginx(); // on, though this computer may not trust it yet
      return ok;
    },
    resecure: (domain: string) => change(["resecure", domain], `reinstalling HTTPS for ${domain}…`, DEFERRED),
    unsecure: (domain: string) => change(["unsecure", domain], `removing HTTPS from ${domain}…`, DEFERRED),

    // Cloudflare quick tunnels
    installCloudflared: () => runUser(["tunnel", "install"], "installing cloudflared…"),
    startTunnel: (name: string) => runUser(["tunnel", "start", name], `starting tunnel for ${name}…`),
    stopTunnel: (name: string) => runUser(["tunnel", "stop", name], "stopping tunnel…"),

    // Node sites. Adding an existing name changes it: the engine stops its old processes first.
    async addNodeSite(i: NodeSiteInput) {
      const args = ["nodesite", "add", i.name, "--fe-dir", i.feDir.trim(), "--fe-cmd", i.feCmd, "--fe-port", port(i.fePort)];
      if (i.beDir.trim()) {
        args.push("--be-dir", i.beDir.trim(), "--be-cmd", i.beCmd, "--be-port", port(i.bePort));
        if (i.apiPaths.trim()) args.push("--api-paths", i.apiPaths.trim());
      }
      return (await runUser(args, `saving Node site ${i.name}…`)) && a.nodeStart(i.name);
    },
    nodeStart: (n: string) => runUser(["nodesite", "start", n], `starting ${n}…`),
    nodeStop: (n: string) => runUser(["nodesite", "stop", n], `stopping ${n}…`),
    nodeRestart: (n: string) => runUser(["nodesite", "restart", n], `restarting ${n}…`),
    removeNodeSite: (n: string) => remove(["nodesite", "rm", n], `removing ${n}…`, n),
    nodeNpmInstall: (n: string, part: "fe" | "be") =>
      runUser(["nodesite", "npm", n, part], `npm install — ${n}/${part}… (can take a minute)`),

    // Python apps
    async addPySite(name: string, dir: string, p: string, cmd: string, venv: boolean) {
      const args = ["pysite", "add", name, "--dir", dir.trim(), "--port", port(p), "--cmd", cmd.trim() || "python app.py",
        "--venv", venv ? "yes" : "no", "--python", "3.13"];
      return (await runUser(args, `saving Python app ${name}…`)) && a.pyStart(name);
    },
    pyStart: (n: string) => runUser(["pysite", "start", n], `starting ${n}…`),
    pyStop: (n: string) => runUser(["pysite", "stop", n], `stopping ${n}…`),
    pyRestart: (n: string) => runUser(["pysite", "restart", n], `restarting ${n}…`),
    removePySite: (n: string) => remove(["pysite", "rm", n], `removing ${n}…`, n),
    pyPip: (n: string) => runUser(["pysite", "pip", n], `pip install — ${n}… (can take a minute)`),
  };
  return a;
}
