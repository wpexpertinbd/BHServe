// Site actions — one function per AppState.swift method used by the Sites UI, with the same
// engine args, busy note, env and trailing `control("restart","nginx")`.
import { useMemo } from "react";
import { useStore } from "../../store";
import { siteRequirements, svcInstalled, svcRunning } from "./common";

/** For verbs ALWAYS followed by control("restart","nginx"): the engine skips its own unprivileged
 *  reload (AppState.nginxDeferred). Use ONLY where that restart really follows. */
const DEFERRED = { BHSERVE_NGINX_DEFERRED: "1" };

export interface NodeSiteInput {
  name: string; feDir: string; feCmd: string; fePort: string;
  beDir: string; beCmd: string; bePort: string; apiPaths: string;
}

export function useSiteActions() {
  const s = useStore();
  const { runUser, runCapturing, control, snap } = s;
  const tld = snap?.config.tld ?? "test";

  return useMemo(() => {
    const restartNginx = () => control("restart", "nginx");

    const a = {
      /** AppState.ensureSiteServices: install missing required services, then start stopped ones. */
      async ensureSiteServices(type: string, php: string, server: string) {
        const reqs = siteRequirements(snap, type, php, server);
        for (const r of reqs) {
          if (!svcInstalled(snap, r.key)) await runUser(["install", r.key], `installing ${r.label}…`);
        }
        // fnm + python are tools (active once installed), not startable daemons.
        for (const r of reqs) {
          if (r.key !== "fnm" && r.key !== "python" && !svcRunning(snap, r.key)) await control("start", r.key);
        }
      },

      /** AppState.addSite (result sheet, best-effort HTTPS, ONE nginx restart). */
      async addSite(name: string, php: string, server: string, type: string, root: string | null, https: boolean) {
        const args = ["site", "add", name, "--php", php, "--server", server, "--type", type];
        if (root && root.trim()) args.push("--root", root.trim());
        const note = type === "wordpress" ? `creating ${name} + downloading WordPress…` : `adding ${name}…`;
        const ok = await runCapturing(args, note, `Add site ‘${name}’`, DEFERRED);
        // A cert failure must NOT fail the add — the site stays added over http.
        // (Swift appends these steps to the add result; the store's result sheet can't be extended,
        // so a failure shows in the error banner instead.)
        if (ok && https) await runUser(["secure", `${name}.${tld}`], `enabling HTTPS for ${name}…`, DEFERRED);
        await restartNginx(); // ONE restart loads the new vhost (+ its SSL)
      },

      async setSitePhp(name: string, php: string) {
        await runUser(["site", "php", name, php], `switching ${name} to ${php}…`);
        await restartNginx();
      },
      async setSiteServer(name: string, server: string) {
        await runUser(["site", "server", name, server], `switching ${name} → ${server}…`, DEFERRED);
        await restartNginx();
      },
      async setSiteRoot(name: string, path: string) {
        const p = path.trim();
        if (!p) return;
        await runUser(["site", "root", name, p], `changing ${name} root…`);
        await restartNginx();
      },
      async setSiteEnabled(name: string, enabled: boolean) {
        await runUser(["site", enabled ? "enable" : "disable", name], `${enabled ? "starting" : "stopping"} ${name}…`);
        await restartNginx();
      },
      async removeSite(name: string, purge: boolean) {
        const args = ["site", "rm", name];
        if (purge) args.push("--purge");
        await runUser(args, purge ? `removing ${name} + files + database…` : `removing ${name}…`);
        await restartNginx(); // drop the vhost from the running server
      },

      async addSubdomain(name: string, value: string) {
        const v = value.trim();
        if (!v) return;
        await runUser(["site", "subdomain", "add", name, v], "adding subdomain…");
        await restartNginx();
      },
      async removeSubdomain(name: string, value: string) {
        await runUser(["site", "subdomain", "rm", name, value], "removing subdomain…");
        await restartNginx();
      },

      // HTTPS: the unprivileged verb issues/re-renders, then a privileged restart applies it.
      async secure(domain: string) {
        await runUser(["secure", domain], `securing ${domain}…`, DEFERRED);
        await restartNginx();
      },
      async resecure(domain: string) {
        await runUser(["resecure", domain], `reinstalling HTTPS for ${domain}…`, DEFERRED);
        await restartNginx();
      },
      async unsecure(domain: string) {
        await runUser(["unsecure", domain], `removing HTTPS from ${domain}…`, DEFERRED);
        await restartNginx();
      },

      // Cloudflare quick tunnels
      installCloudflared: () => runUser(["tunnel", "install"], "installing cloudflared…"),
      startTunnel: (name: string) => runUser(["tunnel", "start", name], `starting tunnel for ${name}…`),
      stopTunnel: (name: string) => runUser(["tunnel", "stop", name], "stopping tunnel…"),

      // Node sites
      async addNodeSite(i: NodeSiteInput, start = true) {
        const args = ["nodesite", "add", i.name, "--fe-dir", i.feDir, "--fe-cmd", i.feCmd, "--fe-port", i.fePort.trim()];
        if (i.beDir.trim()) args.push("--be-dir", i.beDir, "--be-cmd", i.beCmd, "--be-port", i.bePort.trim());
        if (i.apiPaths.trim()) args.push("--api-paths", i.apiPaths);
        const ok = await runUser(args, `adding Node site ${i.name}…`);
        // Swift starts even after a failed add; starting only on success keeps the add's error visible.
        if (ok && start) await a.nodeStart(i.name);
      },
      nodeStart: (n: string) => runUser(["nodesite", "start", n], `starting ${n}…`),
      nodeStop: (n: string) => runUser(["nodesite", "stop", n], `stopping ${n}…`),
      nodeRestart: (n: string) => runUser(["nodesite", "restart", n], `restarting ${n}…`),
      async removeNodeSite(n: string) {
        await runUser(["nodesite", "rm", n], `removing ${n}…`);
        await restartNginx();
      },
      nodeNpmInstall: (n: string, part: "fe" | "be") =>
        runUser(["nodesite", "npm", n, part], `npm install — ${n}/${part}… (can take a minute)`),

      // Python apps
      async addPySite(name: string, dir: string, port: string, cmd: string, venv: boolean, python = "3.13", start = true) {
        const runCmd = cmd.trim() ? cmd : "python app.py";
        const args = ["pysite", "add", name, "--dir", dir, "--port", port.trim(), "--cmd", runCmd,
          "--venv", venv ? "yes" : "no", "--python", python];
        const ok = await runUser(args, `adding Python app ${name}…`);
        if (ok && start) await a.pyStart(name);
      },
      pyStart: (n: string) => runUser(["pysite", "start", n], `starting ${n}…`),
      pyStop: (n: string) => runUser(["pysite", "stop", n], `stopping ${n}…`),
      pyRestart: (n: string) => runUser(["pysite", "restart", n], `restarting ${n}…`),
      async removePySite(n: string) {
        await runUser(["pysite", "rm", n], `removing ${n}…`);
        await restartNginx();
      },
      pyPip: (n: string) => runUser(["pysite", "pip", n], `pip install — ${n}… (can take a minute)`),
    };
    return a;
  }, [runUser, runCapturing, control, snap, tld]);
}
