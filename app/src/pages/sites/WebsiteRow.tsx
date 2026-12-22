// One website row with its actions — port of WebsiteRow (WebsitesPanel.swift).
import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "../../store";
import type { Site } from "../../types";
import { Confirm, Dot } from "../../ui";
import { useSiteActions } from "./actions";
import { EditNodeSheet, EnvEditorSheet, LogsSheet, Menu, RemoveSiteSheet, ShareSheet, SubdomainsSheet } from "./Sheets";
import { openFolder, openInEditor, openTerminal, pickFolder } from "./bridge";
import "../sites.css";
import { Icon, type IconName } from "../../icons";
import { hasBackend, nodeRunning, phpChoices, rootError, runDot, serverKind, siteUrl, tunnelUrl } from "./common";

type Sheet = null | "logs" | "share" | "remove" | "subdomains" | "editNode" | "envFe" | "envBe" | "confirmDelete" | "confirmUnsecure";

function Circle({ icon, tint, label, onClick, disabled }: { icon: IconName; tint: string; label: string; onClick(): void; disabled?: boolean }) {
  return (
    <button className={`circle ${tint}`} title={label} aria-label={label} disabled={disabled} onClick={onClick}>
      <Icon name={icon} />
    </button>
  );
}

const open = (fn: () => Promise<void>) => { fn().catch(() => undefined); };

export function WebsiteRow({ site }: { site: Site }) {
  const s = useStore();
  const act = useSiteActions();
  const [sheet, setSheet] = useState<Sheet>(null);
  const close = () => setSheet(null);
  const busy = s.busy;
  const kind = serverKind(site);
  const aliases = site.aliases ?? [];
  const live = tunnelUrl(site) !== null;
  const err = s.setError;

  /** "Change root folder…": native chooser starting at the current root, applied at once (as Swift). */
  const changeRoot = async () => {
    const p = await pickFolder(site.root, err);
    if (!p || p === site.root) return;
    const bad = rootError(p);
    if (bad) { err(`Can't use ${p}: ${bad}`); return; }
    await act.setSiteRoot(site.name, p);
  };

  const versionBadge = site.node
    ? [site.fePort ? `fe :${site.fePort}` : null, hasBackend(site) && site.bePort ? `be :${site.bePort}` : null].filter(Boolean).join("  ")
    : site.python ? (site.pyPort ? `:${site.pyPort}` : "python")
      : site.php ?? "";

  return (
    <div className="row site-row">
      <Dot on={runDot(site)} idle />
      <div className="row-main">
        <div className="site-name">{site.name}</div>
        <div className="muted small" title={site.domain}>{site.domain}</div>
      </div>
      <div className="site-badges">
        {aliases.length > 0 && <span className="badge alias">{aliases.length} aliases</span>}
        <span className={`badge kind-${kind}`}>{kind}</span>
        {versionBadge && <span className="badge mono">{versionBadge}</span>}
      </div>
      <div className="site-actions">
        <Circle icon="external" tint="blue" label="Open in browser" disabled={busy} onClick={() => open(() => openUrl(siteUrl(site)))} />
        {site.node ? (
          <>
            <Circle icon="folder" tint="amber" label="Open frontend folder" disabled={busy} onClick={() => openFolder(site.feDir, err)} />
            {nodeRunning(site)
              ? <Circle icon="pause" tint="orange" label="Stop" disabled={busy} onClick={() => act.nodeStop(site.name)} />
              : <Circle icon="play" tint="green" label="Start" disabled={busy} onClick={() => act.nodeStart(site.name)} />}
            <Circle icon="restart" tint="violet" label="Restart" disabled={busy} onClick={() => act.nodeRestart(site.name)} />
            <Circle icon="list" tint="slate" label="Process logs" disabled={busy} onClick={() => setSheet("logs")} />
            <Menu label={<Icon name="more" />} disabled={busy}>
              {(c) => (
                <>
                  <button onClick={() => { c(); void openInEditor(site.feDir, err); }}>‹/› Open in code editor</button>
                  <button onClick={() => { c(); void openTerminal(site.feDir, err); }}>&gt;_ Open terminal here</button>
                  <hr />
                  <button onClick={() => { c(); setSheet("editNode"); }}>Edit config (ports/commands)</button>
                  <hr />
                  <button onClick={() => { c(); setSheet("subdomains"); }}>Manage subdomains…</button>
                  <hr />
                  <button onClick={() => { c(); setSheet("envFe"); }}>Edit frontend .env</button>
                  <button onClick={() => { c(); act.nodeNpmInstall(site.name, "fe"); }}>npm install (frontend)</button>
                  {hasBackend(site) && (
                    <>
                      <hr />
                      <button onClick={() => { c(); setSheet("envBe"); }}>Edit backend .env</button>
                      <button onClick={() => { c(); act.nodeNpmInstall(site.name, "be"); }}>npm install (backend)</button>
                    </>
                  )}
                </>
              )}
            </Menu>
            <Circle icon="trash" tint="red" label="Delete" disabled={busy} onClick={() => setSheet("confirmDelete")} />
          </>
        ) : site.python ? (
          <>
            <Circle icon="folder" tint="amber" label="Open app folder" disabled={busy} onClick={() => openFolder(site.pyDir, err)} />
            {site.pyRunning
              ? <Circle icon="pause" tint="orange" label="Stop" disabled={busy} onClick={() => act.pyStop(site.name)} />
              : <Circle icon="play" tint="green" label="Start" disabled={busy} onClick={() => act.pyStart(site.name)} />}
            <Circle icon="restart" tint="violet" label="Restart" disabled={busy} onClick={() => act.pyRestart(site.name)} />
            <Circle icon="list" tint="slate" label="Process log" disabled={busy} onClick={() => setSheet("logs")} />
            <Menu label={<Icon name="more" />} disabled={busy}>
              {(c) => (
                <>
                  <button onClick={() => { c(); void openInEditor(site.pyDir, err); }}>‹/› Open in code editor</button>
                  <button onClick={() => { c(); void openTerminal(site.pyDir, err); }}>&gt;_ Open terminal here</button>
                  <hr />
                  {(site.pyVenv ?? "yes") === "yes" && (
                    <>
                      <button onClick={() => { c(); act.pyPip(site.name); }}>pip install (requirements.txt)</button>
                      <hr />
                    </>
                  )}
                  <button onClick={() => { c(); setSheet("subdomains"); }}>Manage subdomains…</button>
                  <hr />
                  <button className="danger" onClick={() => { c(); setSheet("confirmDelete"); }}>Delete</button>
                </>
              )}
            </Menu>
          </>
        ) : (
          <>
            <Circle icon="folder" tint="amber" label="Open folder" disabled={busy} onClick={() => openFolder(site.root, err)} />
            <Circle icon="list" tint="slate" label="Logs" disabled={busy} onClick={() => setSheet("logs")} />
            <Circle icon="cloud" tint={live ? "green" : "sky"} label={live ? "Sharing publicly — manage" : "Share publicly (Cloudflare)"}
              disabled={busy} onClick={() => setSheet("share")} />
            {site.enabled !== false
              ? <Circle icon="pause" tint="orange" label="Stop" disabled={busy} onClick={() => act.setSiteEnabled(site.name, false)} />
              : <Circle icon="play" tint="green" label="Start" disabled={busy} onClick={() => act.setSiteEnabled(site.name, true)} />}
            <Menu label={<Icon name="more" />} disabled={busy}>
              {(c) => (
                <>
                  <button onClick={() => { c(); void openInEditor(site.root, err); }}>‹/› Open in code editor</button>
                  <button onClick={() => { c(); void openTerminal(site.root, err); }}>&gt;_ Open terminal here</button>
                  <hr />
                  <div className="menu-label">Change PHP</div>
                  {phpChoices(s.snap).map((p) => (
                    <button key={p} className="indent" aria-checked={p === site.php} role="menuitemradio"
                      onClick={() => { c(); if (p !== site.php) act.setSitePhp(site.name, p); }}>
                      <span className="check">{p === site.php ? "✓" : ""}</span>{p}
                    </button>
                  ))}
                  <button onClick={() => { c(); void changeRoot(); }}>Change root folder…</button>
                  {kind === "apache"
                    ? <button onClick={() => { c(); act.setSiteServer(site.name, "nginx"); }}>Switch to nginx</button>
                    : <button onClick={() => { c(); act.setSiteServer(site.name, "apache"); }}>Switch to apache</button>}
                  <hr />
                  {!site.secure ? (
                    <button onClick={() => { c(); act.secure(site.domain); }}>🔒 Install SSL (HTTPS)</button>
                  ) : (
                    <>
                      <button onClick={() => { c(); act.resecure(site.domain); }}>Reinstall SSL (fresh certificate)</button>
                      <button onClick={() => { c(); setSheet("confirmUnsecure"); }}>Remove SSL</button>
                    </>
                  )}
                  <hr />
                  <button onClick={() => { c(); setSheet("subdomains"); }}>Manage subdomains…</button>
                  <hr />
                  <button className="danger" onClick={() => { c(); setSheet("remove"); }}>Delete</button>
                </>
              )}
            </Menu>
          </>
        )}
      </div>

      {sheet === "logs" && <LogsSheet site={site} mode={site.node ? "node" : site.python ? "python" : "php"} onClose={close} />}
      {sheet === "share" && <ShareSheet site={site} onClose={close} />}
      {sheet === "remove" && <RemoveSiteSheet site={site} onClose={close} />}
      {sheet === "envFe" && <EnvEditorSheet site={site} part="fe" onClose={close} />}
      {sheet === "envBe" && <EnvEditorSheet site={site} part="be" onClose={close} />}
      {sheet === "subdomains" && <SubdomainsSheet site={site} onClose={close} />}
      {sheet === "editNode" && <EditNodeSheet site={site} onClose={close} />}
      {sheet === "confirmUnsecure" && (
        <Confirm
          title={`Remove HTTPS from “${site.domain}”?`}
          body="It will serve over http until you install SSL again."
          action="Remove SSL"
          onNo={close}
          onYes={() => act.unsecure(site.domain)}
        />
      )}
      {sheet === "confirmDelete" && (
        <Confirm
          title={`Remove “${site.name}”?`}
          body="The site is removed from BHServe. Project files are kept on disk."
          action={`Remove ${site.name}`}
          onNo={close}
          onYes={() => (site.node ? act.removeNodeSite(site.name) : act.removePySite(site.name))}
        />
      )}
    </div>
  );
}
