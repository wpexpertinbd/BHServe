# Windows parity TODO — port these macOS features to the Windows build

> **Historical.** Written for the separate apps and engines before 3.0 (SwiftUI, WinUI, GTK, Bash, C#). Since 3.0 all three
> systems share one app (`app/`) and one engine (`crates/`), so nothing has to be copied from one to the other any more.
> The files named here are in the git history, last in commit `087f80d`.

> Reverse of `MAC-PARITY-TODO.md`. Features that landed on **macOS** first and should be
> mirrored on the **Windows** build. Keep the update channels separate: **macOS = `v1.6.x`
> tags**, **Windows = `win-v1.0.x` tags**. Leave the `windows/` tree to Windows-Claude — this
> doc is just the spec + the macOS source to diff against.

---

## 1. ✅ DONE (win-v1.0.25) — Python web apps (Flask / Django / FastAPI / Gunicorn / Uvicorn)

> Windows: `PySite.cs` (single-process supervisor + venv + reverse-proxy vhost), `bhserve pysite add/start/stop/restart/rm/pip/list`, portable CPython via astral-sh/python-build-standalone (default UA), `python` tool-service + requirement guard, "Python app" Add-site type, and a Python sidebar tab (PythonPage). Engine/CLI/GUI build clean; runtime (download + venv + run a Flask app) to be verified on a real machine.

Same model as the existing **Node app** support: a Python site is **one supervised process**
listening on a port, with **nginx reverse-proxying** the domain to it (`location / → 127.0.0.1:<port>`),
plus trusted HTTPS via mkcert. Optionally a per-project **virtualenv** (`.venv`) so each app pins
its own dependencies. This is intentionally the Node pattern minus the FE/BE split (Python apps are
single-process).

### What the macOS engine added (`engine/bhserve`) — your spec to mirror

A new **`pysite`** verb parallel to `nodesite`:

```
bhserve pysite add <name> --dir <path> --port <n> [--cmd "<run command>"] [--venv yes|no] [--python 3.13]
bhserve pysite {list|start|stop|restart|status|rm|pip} <name>
```

- **`add`** — writes a config JSON (`$BH_HOME/py-sites/<name>.json`: name, domain, dir, cmd, port,
  venv, pyver), creates the venv if `--venv yes`, mkcerts the domain, renders the nginx reverse-proxy
  vhost (reused the node vhost renderer with a `server=python` label so the api snapshot can tell them
  apart), reloads nginx. Default `--cmd` is `python app.py`; the command runs with `$PORT` exported so
  users can write `uvicorn main:app --port $PORT`, `gunicorn app:app -b 127.0.0.1:$PORT`,
  `python manage.py runserver 127.0.0.1:$PORT`, `flask run --port $PORT`, etc.
- **`start`** — supervises the process: `cd <dir>` then run `<cmd>` with `PATH` = venv-bin first
  (so `python`/`gunicorn`/`uvicorn`/`flask` resolve to the venv), `PORT=<port>`, `PYTHONUNBUFFERED=1`;
  writes a pid file (`run/py-<name>.pid`) + log (`logs/py-<name>.log`). `stop` kills the process tree.
- **`pip`** — `pip install -r requirements.txt` into the project venv (separate, like `nodesite npm`,
  because it can be slow).
- **`rm`** — stops, removes the config + vhost (keeps the project files on disk).
- Registered **`python`** as a service (role `python`, formula `python@3.13`, like `fnm`/node it's a
  *tool* — "active once installed", not a daemon). It's **opt-in** — `bootstrap` does NOT install it;
  the Add-site requirement guard installs it when the user adds the first Python app.
- The **api snapshot** site row carries `server:"python"` + `python:true, pyRunning, pyPort, pyDir,
  pyCmd, pyVenv, pyVer` (a `py_api_fields` fragment, parallel to `node_api_fields`).

### What the macOS app added — mirror in the WinUI app

- **Models.Site**: python fields (`python, pyRunning, pyPort, pyDir, pyCmd, pyVenv, pyVer`); a
  tolerant decode (default-absent) like the node fields; `serverKind` returns `"python"`.
- **Add-site sheet**: a **"Python app"** type → folder picker + run-command + port + a
  **"Create a virtualenv"** toggle. After add, start it; tell the user to run "pip install" from the
  row menu.
- **Sites list row**: a `pyActions` view (parallel to `nodeActions`) — open in browser, open folder,
  start/stop/restart, process log, and a `…` menu with **Open in code editor / Open terminal here /
  pip install / Delete**. Teal badge to distinguish from node (green) / php (blue).
- **Requirement guard**: a Python site needs **nginx + python**; the helper now keys off the `type`
  string (`node`/`python`/php/wordpress) instead of a bool.
- **Dedicated "Python" sidebar tab** (parallel to the Node tab) — `PythonView`: an Interpreter
  section (install / show version / update-to-latest of the managed python) + a "Python apps" section
  (Add Python app button → `AddPythonAppSheet` + the list of Python sites). Python sites also show in
  the main Sites list + Dashboard (they're in `realSites`). `activeSites` (menu-bar list) keys Python
  on `pyRunning` (not `enabled`). Engine `start/stop python` are no-ops ("tool, not a daemon"),
  matching `fnm`.

### ⚠️ Windows-specific gotchas (these DIFFER from macOS — handle them)

1. **No Homebrew → you need a portable Python.** Mac uses `brew install python@3.13`. On Windows, do
   what you already do for node/php — a **portable download + extract via Windows' signed
   `curl.exe`/`tar.exe`** (keeps you off the "dropper" AV flag). **Recommended source: the
   `astral-sh/python-build-standalone` releases** (the same self-contained CPython builds `uv` uses) —
   they're relocatable zips that include `pip` and `venv` and need no installer. Avoid the python.org
   *embeddable* zip (no pip/venv) and avoid the full `.exe` installer (UAC + not portable).
   - ⚠️ **Watch the User-Agent 403 you already hit with `dev.mysql.com`** — download with curl's
     **default UA** (no custom `BHServe/…` UA) to be safe; GitHub release assets are fine either way.
2. **venv layout differs:** on Windows the venv puts executables in **`.venv\Scripts`** (not
   `.venv/bin`) and the interpreter is **`python.exe`**. Prepend `<dir>\.venv\Scripts` to `PATH`; pip
   is `.venv\Scripts\pip.exe`.
3. **Process supervision:** mirror your **`php-cgi.exe`** supervisor — spawn the run command (via
   `cmd /c` so shell builtins/`$PORT`-style expansion work; or expand the port yourself and pass
   `%PORT%`), capture the PID, redirect stdout/stderr to `logs\py-<name>.log`, and **kill the whole
   process tree** on stop (gunicorn/uvicorn/django spawn workers — use a Job Object or
   `taskkill /T /F /PID`).
4. **Env vars:** set `PORT` and `PYTHONUNBUFFERED=1` (unbuffered → logs appear immediately).
5. **nginx vhost** is identical to the node reverse-proxy you already render — just point `location /`
   at `127.0.0.1:<port>` and label it `server=python` in the comment so your api snapshot can
   distinguish python from node sites.

### macOS commits to diff against
- Engine: the `pysite` block in `engine/bhserve` (`py_proc_running`, `py_python`, `py_runpath`,
  `py_start_proc`, `py_make_venv`, `py_api_fields`, `pysite_add/start/stop/status/list/rm/pip`,
  `cmd_pysite`), the `python|python@3.13|…|python` service row, the `server=$srvlabel` param on
  `render_nginx_node_vhost`, and the `[ "$srv" = python ]` hook in the api snapshot.
- App: `Models.Site` python fields; `AppState.addPySite/pyStart/pyStop/pyRestart/removePySite/pyPip`
  + the refactored `siteRequirements/missingForSite/ensureSiteServices` (key off `type`);
  `WebsitesPanel.swift` `pyActions`; `NodeSiteUI.swift` `PyLogsSheet`; `SitesView.swift` "Python app"
  type + fields.

---

## 2. ✅ DONE (win-v1.0.24) — throttle the auto update-check (GitHub 60/hr/IP)  *(macOS fix: v1.7.2)*

> Windows: automatic checks now run at most once per 30 min (persisted `run/update-check.txt`, stamped up-front so a 403 backs off); manual check always runs. UA + `win-v*` filtering were already present.

The update checker hits `api.github.com/repos/.../releases/latest` **unauthenticated** — GitHub's
limit there is **60 requests/hour/IP, shared across the whole network**. If your updater fires on
window-open / launch / a periodic timer with **no throttle**, a user reopening the app during testing
burns one request each time and **rate-limits their IP** (you'll see HTTP 403). macOS fix: automatic
checks run **at most once per 30 min** via a persisted `lastUpdateCheckAt` timestamp (stamped up-front
so a 403 also backs off); a **manual** "Check for updates" always runs. Verify the Windows
`Updater.Check()` has the same throttle (and a `User-Agent` header — GitHub requires one).

---

## 3. ✅ DONE (win-v1.0.24) — search + per-page + pagination on the Databases tab  *(macOS: v1.7.3)*

> Windows: search (name/engine) + Show 10/15/20/50/100/All + prev/next on the Databases page; persisted `databases_page_size` (default 15). Inline in DatabasesPage (RenderDbs).

The Databases list got the same **search box + "Show 10/15/20/50/100/All" menu + prev/next +
jump-to-page** footer the Sites tab already has, plus a persisted **"Databases per page" setting**
(default 15) alongside the existing site-list page-size settings. macOS reused its shared
`SitePaging`/`PerPagePicker`/`PageBar`; search filters by **database name or user**. Mirror it on the
Windows Databases page if it shows a long DB list, using whatever paging helper your Sites list uses.

---

## 4. ✅ DONE (win-v1.0.26) — search + per-page + pagination on the Node & Python tabs  *(macOS: v1.7.4)*

> Windows: same search + Show 10/15/20/50/100/All + prev/next on both the Node apps and Python apps lists; shared persisted `apps_page_size` (default 15). Inline RenderApps in NodePage/PythonPage.

Same search/Show/pagination as the Sites + Databases lists, now on the **Node apps** and **Python
apps** lists. macOS extracted a reusable `ManagedAppsSection` (header: title + count + Show menu +
Search + Add button; paginated `WebsiteRow`s; prev/next + jump-to-page footer) used by both tabs, and
added one shared **"Apps per page — Node & Python tabs"** setting (default 15). Mirror on Windows if
those tabs can hold many apps.

---

## 5. Rich tray / menu-bar flyout (live metrics + sites + tools)  *(macOS: BHServeApp.swift MenuBarView)*  — **medium, polish**

The Windows tray (`windows/src/BHServe.Desktop/Services/TrayIcon.cs`, `ShowMenu()`) is a plain Win32
`Shell_NotifyIcon` context menu with only **Open BHServe / Start all / Stop all / Restart all / Quit**
(wired in `MainWindow.xaml.cs`). The macOS menu-bar is a rich **flyout** (`macos/Sources/BHServe/BHServeApp.swift`
`MenuBarView`, ~L79–168): live **CPU / RAM / Disk bars + a CPU sparkline**, a **running-services line with a
status dot**, the **first-5 active sites as clickable open-links**, and **Tools** (phpMyAdmin / Adminer /
Mailpit) quick-open. **`windows/src/BHServe.Core/SystemMetrics.cs` already computes the metrics** — they're
just not surfaced in the tray. Port a small WinUI/Win32 popup window anchored to the tray icon with the same
four sections. Not urgent (the dashboard already shows all of this) — pure convenience parity.

## 6. PHP-site **Access**-log viewing in the GUI  *(macOS: WebsitesPanel.swift SiteLogsSheet)*  — **low**

Windows' per-site log button (`SiteListControl.xaml.cs` `Logs_Click`) opens **only `{name}-error.log`**;
there's no way to view the **access** log from the app. But `NginxConfig.cs` already writes
`{name}-access.log` for every PHP site — the file exists, it's just unviewable. macOS `WebsitesPanel.swift`
`SiteLogsSheet` has an **Error / Access segmented picker** reading `<name>-error.log` and `<name>-access.log`
(reloadable). Add the same Access option to the Windows PHP-site log view. (The `LogTail which=fe/be` path is
Node/Python process logs — separate.)

## 7. Settings ▸ "List sizes" — add Databases + Node/Python boxes  *(macOS: SettingsView.swift)*  — **low, centralization-only (NOT a capability gap)**

macOS Settings exposes **four** per-page defaults (Dashboard / Sites / Databases / Node&Python) via
`appState.dbsPerPage` + `appsPerPage`. Windows `SettingsPage.xaml` shows only **Dashboard + Sites**
NumberBoxes. **This is UI placement only, not a missing feature:** `Config.cs` already carries
`DatabasesPageSize` + `AppsPageSize`, and users can already change AND persist both via the inline **"Show N"**
dropdown on `DatabasesPage` / `NodePage` / `PythonPage`. So it's just centralizing those two into the Settings
"List sizes" card for discoverability — do it only if convenient.

---

> **Also checked (no action — Windows already covered it):** the macOS v1.7.7/v1.7.8 **ionCube** work
> (loader-ordering: ionCube before opcache; arch auto-detect arm64/x86-64; per-version resilience + dynamic
> "available versions" message). Windows solved its *own*, different ionCube problems in **win-v1.0.58–61**
> (the loader DLL missing from the real FS + a polluted-env root cause + JIT-crash fix + self-heal), so the
> macOS engine-specific fixes don't port. Verified against `windows/` source — nothing to do here.

---

## 8. ✅ DONE — Windows shipped `win-v1.0.62`, Linux shipped `linux-v1.0.43` (2026-07-22)

> **Windows verify (real box):** builds clean; `hosts-remove` verb confirmed present in
> `bhserve-elevate`; functional pass — add `api`+`shop` (hosts entries elevated OK), `list`, cross-site
> claim of `api.<first>.test` REJECTED, `rm api` leaves `shop` + removes the hosts line; cert reissue
> verified live: SAN = canonical+both aliases, `Invoke-WebRequest` (Windows trust store) → HTTP 200
> TRUSTED on all three hosts. ⚠️ One testing gotcha for future notes: `bhserve secure <name>` (bare
> site name) mints a junk cert for the literal name and the alias-reissue then correctly no-ops —
> `secure` takes the DOMAIN (`<name>.test`). Consider a future guard that resolves a bare site name.
> **Linux verify (WSL2 Ubuntu):** same engine flow all-pass (add/list/rm, conflict rejection,
> multi-SAN reissue, HTTPS 200 on aliases via curl --resolve, api snapshot emits `aliases`);
> `pages.py` syntax-clean, subdomain dialog + aliases pill + PR #2 "Open nginx/Apache config" item all
> present. Note: the PR #2 opener labels OLS-backed sites as "nginx config" (it opens the nginx front
> proxy conf — technically correct; a future nicety could open the OLS vhconf too).

*(original spec kept below for reference)*

## 8-spec. Subdomain / alias management — Windows **+ Linux** code is ALREADY on master (verify + ship both)  *(macOS: v1.7.9; community PR #3 by @plusemon)*

**This one is different: you don't need to port anything — @plusemon's PR #3 (merged to master 2026-07-22)
already includes a full Windows implementation.** Your job is to **build-verify + functionally test it on a
real Windows box, then ship it** in a `win-v1.0.x` release. macOS shipped it as **v1.7.9**; the engine flow
(`bhserve site subdomain {list|add|rm}`) is verified working there (add/list/rm, cross-site conflict
rejection, SSL cert reissued to cover aliases). Aliases are stored **in the vhost `server_name` line** (no
separate store) so they survive re-renders.

**Where the Windows code already lives (review these):**
- `windows/src/BHServe.Core/Engine.cs` — `SiteSubdomains()` / `SiteSubdomainAdd()` / `SiteSubdomainRemove()`
  (~L749–800) + helpers `NormalizeAlias` / `VhostDomains` / `VhostAliases` / `AllDomains` /
  `RewriteServerName` / `ReissueSiteCertificateIfSecure` / `RestartOrReloadAfterAliasChange`.
- `windows/src/BHServe.Core/{NginxConfig,NodeSite,PySite}.cs` — pass aliases into the vhost `server_name`.
- `windows/src/BHServe.Cli/Program.cs` — the `case "subdomain":` CLI subcommand (~L96).
- `windows/src/BHServe.Desktop/Views/SiteListControl.xaml{,.cs}` — the "Manage subdomains…" dialog + alias badge.

**⚠️ Windows-specific things to VERIFY (plusemon likely tested on one platform, not Windows):**
1. **It compiles.** Build `windows/BHServe.sln` — a community PR may have C# errors that only surface on a
   real toolchain. (The logic reads clean, but confirm.)
2. **Hosts-file entries (Windows has no dnsmasq).** Add calls `EnsureHosts(host)`; remove calls
   `Hosts.Remove(host)` and falls back to `Elevation.Run("hosts-remove", host)`. **Confirm your
   `bhserve-elevate.exe` actually implements a `hosts-remove` verb** — if it doesn't, removing a subdomain
   leaves a stale `hosts` line (and add needs the per-subdomain hosts entry to resolve at all).
3. **SSL reissue with multiple SANs.** `ReissueSiteCertificateIfSecure` re-runs mkcert with canonical +
   aliases. Verify Windows mkcert issues a multi-name cert and `RestartOrReloadAfterAliasChange` does a full
   nginx **stop→start** on cert change (it does in the code — confirm it takes effect).
4. **Functional pass:** add `api` + `shop` to a site → both resolve; `list` shows them; a second site
   claiming `api.<first>.test` is **rejected**; `rm api` leaves `shop`. Then ship.

Minor style note (not a bug): `SiteSubdomainRemove` uses `!aliases.RemoveAll(...).Equals(1)` to detect
"exactly one removed" — works, but `!= 1` would read clearer.

### 🐧 Linux — same PR, also on master (verify + ship in a `linux-v1.0.x`)

The **same PR #3** added the Linux GTK side, and the shared `engine/bhserve` gives Linux the
`bhserve site subdomain {list|add|rm}` CLI **for free** (already verified working on macOS — same engine).
So on Linux you only verify the **GUI + a functional pass**, then ship:
- `linux/app/bhserve/pages.py` — `site_subdomains(win, s)` (Adw.MessageDialog add/remove, ~L188), the
  **"Manage subdomains…"** context-menu item (~L148), and the **aliases-count pill** on site rows (~L175).
  It reads `s.get("aliases")` from the `api` snapshot — confirm the engine's api emits `aliases` per site
  (it does on macOS; Linux uses the same engine).
- **Also ship @plusemon's PR #2** (Linux-only, already merged): the **"Open nginx/Apache config"** context
  item in `pages.py` (~L153) — `os` is imported, path is `~/.bhserve/{nginx|apache}/sites/<name>.conf`,
  opens via the editor. Trivial; just include it in the same release.
- **Functional pass (GTK, on a real Ubuntu box):** add `api` + `shop` → both resolve + the pill shows "2
  aliases"; a second site claiming `api.<first>.test` is **rejected** (engine enforces this); `rm api`
  leaves `shop`; HTTPS still valid (cert reissued with the aliases). Then cut `linux-v1.0.x`.

> Cross-ref: this note lives in the Windows doc but the **same Claude owns `linux/`** — the Linux delta
> layer + handoffs are in `linux/engine/DELTAS.md`. Subdomain needs **no** Linux engine override (shared
> engine covers it); it's GUI-verify-and-ship only.

**UX (both platforms):** the Subdomains dialog applies each Add immediately, so give it an obvious
**Close/Cancel** affordance — the macOS sheet initially only had a "Done" button which read like a commit
(fixed in **v1.7.10**: added an ✕ in the header + Escape-to-close + renamed "Done"→"Close"). Make sure the
Windows `ContentDialog` / Linux `Adw.MessageDialog` clearly let a user who's just looking dismiss without
feeling they added something.

---

## 9. ✅ CHECKED — Windows + Linux NOT affected (win-v1.0.63 / linux-v1.0.44 era)

> **Windows:** version comes from the bundled folder name (`Tools.PathVersion`, regex on the path) — `httpd.exe` is NEVER executed to get a version (only to Start/Test the real server). Immune by design. **Linux:** Debian `apache2 --version` does NOT launch (it errors immediately — `${APACHE_RUN_DIR} not defined` / DefaultRuntimeDir), and the shared `_ver_bad` guard rejects that output and falls through to `-v` anyway. Verified empirically in WSL: 0 rogue apache2 processes spawned. No fix needed on either platform.

<details><summary>original spec</summary>

**macOS bug (v1.7.13):** `httpd.exe --version` on macOS/Homebrew LAUNCHES Apache instead of printing.

Nasty one found on macOS: **`--version` is not a flag Apache knows** — instead of erroring, `httpd`
responds by **launching the server** with its default config (daemonizes, binds `*:8080`, prints the
`AH00558` FQDN warning). BHServe's engine probed every service with `--version` first, so **every
api/dashboard refresh spawned a rogue Apache** with the wrong config; the strays then held :8080 so
BHServe's real Apache couldn't start, and the GUI showed the AH00558 text as the "version". Same Apache
codebase on Windows → same risk. **Check `Engine`/version-probe code: if anything runs
`httpd.exe --version`, switch it to `httpd.exe -v`** (prints the version, never parses config, never
launches). macOS fix (shared engine, v1.7.13): probe special-cases httpd → `-v` only; `_ver_bad` also
rejects `AH00558*`/`already running`/`Usage:*`; and `apache_start` clears stray `httpd --version`
processes (exact-argv pkill — a legit httpd never runs with that argv) so old installs self-heal.
Also: macOS `manageable` GUI gate excluded httpd from Start/Stop — removed; if the Windows Services
page hides Apache's Start/Stop, consider exposing it the same way.

</details>

---

## 10. ✅ FIXED — Windows Apache (win-v1.0.63) + Linux OLS (linux-v1.0.44); Linux apache2 free via shared fix

> **Windows Apache — was AFFECTED, now FIXED:** `Apache.RenderVhost` now emits `SetEnvIf X-Forwarded-Proto "https" HTTPS=on` (mod_setenvif already loaded) + `Apache.HealVhosts()` re-renders pre-#10 vhosts on Start. Verified: backend :8080 with `X-Forwarded-Proto: https` → PHP sees `HTTPS=on`; a WHMCS-style enforcer REACHED-APP-OK (no loop); without the header, correct 302-to-https. **Linux OLS (`--server ols`) — was AFFECTED, now FIXED:** `render_ols_vhost` rewrite block gains `RewriteCond %{HTTP:X-Forwarded-Proto} https` → `RewriteRule .* - [E=HTTPS:on]` + `_ols_heal_vhosts` in `_ols_apply`. Verified end-to-end in WSL (nginx→OLS→php): PHP `HTTPS=on` over https, UNSET over http, enforcer no-loop. **Linux apache2 — covered for free** by Macs shared `render_apache_vhost` fix (confirmed the marker lands). 

<details><summary>original spec</summary>

**macOS bug (v1.7.15):**

Real user hit on macOS: switching an **https-enforcing app** (FOSSBilling — same class as WHMCS/WordPress)
from nginx to the **Apache backend** produced `ERR_TOO_MANY_REDIRECTS`. Architecture: nginx terminates TLS
on :443 and proxies to Apache on :8080 over plain HTTP; nginx already sends `X-Forwarded-Proto: https`,
but the Apache vhost did nothing with it → PHP saw `$_SERVER['HTTPS']` unset → app 302'd to https →
arrived as plain HTTP again → loop. **Fix (shared engine `render_apache_vhost`):** add
`SetEnvIf X-Forwarded-Proto "https" HTTPS=on` to every Apache vhost (mod_setenvif; passed to FPM via
proxy_fcgi) + an `apache_heal_vhosts` in `apache_start` that re-renders older confs missing the marker.
**Windows check:** your Apache vhost renderer — same architecture, so unless it already sets
`SetEnvIf X-Forwarded-Proto "https" HTTPS=on`, an https-enforcing app on the Apache backend will loop
identically ("Apache works" on plain sites won't catch it — test with WHMCS/FOSSBilling or any app that
forces https). **Linux check:** both the apache2 backend AND the OLS backend (`--server ols`) — OLS
behind nginx needs the equivalent (OLS honors X-Forwarded-Proto via its "Use Client IP in Header"/env
settings, or set the env in the vhost) or the same loop occurs.
</details>

---

## #11 — ✅ DONE (2026-10-12) — (a) N/A on Windows (no update-all loop); (b) DB readiness race FIXED on Windows; Linux shipped in linux-v1.0.55

**Status:** ✅ FIXED on macOS/Linux (shared engine, 2026-10-05) — **Windows: please check your C# equivalent.**

Found while taking a live Mac from nginx 1.31.2→1.31.6, httpd 2.4.68→2.4.69, **MariaDB 12.3.2→13.0.2**
and every PHP minor to latest. Two separate bugs, both only visible on a real multi-service box:

### (a) `update all` silently updated ONE service, then reported success
Shared-engine `cmd_update` fed its loop from a process substitution:
```bash
while read -r key _f _p _r; do ... update_one "$key"; done < <(services)
```
**`brew upgrade` reads stdin** — which here IS the `services` stream. The first upgrade consumed the
remainder, the loop ended after one iteration, and the engine still printed
*"all services updated to latest stable"*. On this box that left **6 of 17 managed formulas stale**
(php@8.2/8.3/8.4, redis, memcached, mailpit) while claiming everything was current — the worst kind of
bug, because the success message stops anyone looking.
**Fix:** `update_one "$key" </dev/null`.

**Windows check:** any loop that shells out to a package/installer step while iterating a stream or
pipeline — and, more importantly, **does your "Update all" verify each service afterwards, or does it
report success from the loop completing?** Report per-service results, not one blanket success line.

### (b) `mariadb-upgrade` reported a FALSE failure after a MAJOR version jump
`db_post_upgrade` did `sleep 1` after restarting the DB, then ran `mariadb-upgrade`. On a **major**
upgrade (12.3→13.0) InnoDB needs longer to come up — the error log showed
`ready for connections` at `20:02:24`, and the 1-second sleep landed just inside that window. Both
attempts failed on *can't connect*, so the engine warned *"mariadb-upgrade reported issues"* on a
database that was completely fine. Run by hand seconds later: exit 0, all 8 phases, `OK`.
**Fix:** new `db_wait_ready()` polls `SELECT 1` for up to 60s before running the upgrade
(verified both branches: 22 ms when up, rc=1 when unreachable).

**Windows check:** `Downloader.InstallMariadb()` + whatever runs `mariadb_upgrade.exe` afterwards —
if it waits a fixed interval rather than polling until the server answers, a major bump will produce the
same false alarm. ⚠️ Worth caring about because the user's instinct on seeing it is to re-run or roll
back a database that needs neither.

### Not a bug — confirmed on both sides
Neither engine pins nginx/Apache/OLS/MariaDB versions, so **no code change is needed when upstream ships
a new release.** macOS/Linux take whatever brew/apt has; Windows' `Downloader.cs` queries each vendor's
release API with `MariadbPinned = "12.3.2"` as a *fallback only*. The one pinned version anywhere is
`PMA_VER` (phpMyAdmin), and 5.2.3 is upstream latest. Keep it that way.

**Result on macOS:** all 17 managed formulas current, 28 client databases intact on 13.0.2, ionCube still
loading on php@8.1–8.5, and Blesta/WHMCS/FOSSBilling/phpMyAdmin all serving 200.

**Linux — needs a release to ship these (shared engine, no code to write):** macOS v1.7.17 (2026-10-08)
also changed `probe_version` in `engine/bhserve`: it skips PHP startup warnings (8.5's `session.sid_length`
deprecation used to show *as the version*), and it shortens MariaDB 13's full-path version line to the
binary name. Together with (a) and (b) above, Linux gets all of it by building `linux-v1.0.55` from master.
Please smoke-test `bhserve update all` (every service reached) and the version column on a box with
MariaDB 13 / PHP 8.5.

---

## #12 — ✅ DONE — shipped in linux-v1.0.55 (2026-10-12); Darwin-only items confirmed inert on Linux

- **`stop_all` now stops Cloudflare tunnels, node apps and python apps** (Mac had the same gap Windows fixed
  in win-v1.0.72; Linux has no override, so it inherits this). Please confirm on Linux that Stop All leaves no
  `cloudflared` / node / python processes behind.
- **`maybe_reload_nginx` honours `BHSERVE_NGINX_DEFERRED=1`** (macOS GUI sets it on verbs it always follows
  with its own privileged restart). Linux GUI never sets it → no behaviour change unless you opt in.
- **`_nginx_reload_core` uses `sudo -n` when stdin is not a terminal** — never waits on a password prompt in a
  GUI context. Linux calls the same core; if your GUI relies on pkexec instead of sudo this is a no-op.
- From v1.7.18 (#9): dnsmasq default-enabled + `/etc/resolver` checks are **Darwin-only**; Linux unchanged.


---
- **(2026-10-12, commit b371688) `start_all`/`stop_all` root → login-user hand-off is Darwin-only** (`bh_login_user`
  returns false unless `uname` = Darwin and euid = 0). Linux keeps its current behaviour. Background, in case pkexec
  paths on Linux have a similar issue: on macOS, `brew services start` as root chowns the formula keg to root and
  installs a system daemon — the GUI's admin "Start All" was doing exactly that to MariaDB/Redis for every user
  without password-less control. Worth asking whether a pkexec'd `start all` on Linux starts anything as root that
  should run as the user.

## #13 — ✅ DONE (2026-10-12) — folder renamed to `windows/src/BHServe.Desktop/`, exe still `BHServe.App.exe`

**Requested by Benjamin.** On macOS, any folder whose name ends in `.app` (case-insensitive) is treated as an
**application bundle**. So on every Mac that has this repo cloned, `windows/src/BHServe.App` appears in **Finder**
as *"BHServe.App.app — Application"* and in **Spotlight / Launchpad search** as an app with the "can't open"
(🚫) icon, sitting next to the real BHServe. Benjamin deleted it once thinking it was junk — that local deletion
would have removed the whole WinUI GUI from GitHub if it had been committed (Mac-Claude restored it from git).
macOS has no per-folder opt-out that works here (`.metadata_never_index` inside a normal folder is ignored), so
the only real fix is the name. `BHServe.Cli`, `BHServe.Core`, `BHServe.Elevate` are fine — only `.App` collides.

**Ask:** rename the **folder + project file only** to a name that does not end in `.app`, e.g.
`windows/src/BHServe.Desktop/BHServe.Desktop.csproj` (`git mv` so history follows).

**⚠️ Keep the EXE name `BHServe.App.exe`** — set `<AssemblyName>BHServe.App</AssemblyName>` (and keep the
RootNamespace if you prefer to avoid touching every `namespace BHServe.App…`). The exe name is load-bearing:
the Inno installer (`MyAppExe`, the `taskkill /IM BHServe.App.exe` before upgrade), the in-app updater, the
README's Smart App Control note and `windows/ANTIVIRUS.md` (quarantine restore + allowlist entries users already
made). Renaming the exe would break upgrades for existing installs and invalidate users' AV exclusions.

**Every path reference to update** (from `git grep`, 2026-10-10):
- `windows/BHServe.sln:10` — project path `src\BHServe.App\BHServe.App.csproj`
- `windows/build.ps1:40` — `dotnet publish src/BHServe.App/BHServe.App.csproj`
- `windows/installer/bhserve.iss:32` — `SetupIconFile=..\src\BHServe.App\Assets\AppIcon.ico`
- `windows/README.md:16,36` and `docs/WINDOWS-PORT.md:33,138` — folder name / `dotnet run --project src\BHServe.App`
- `docs/MAC-FEATURE-REFERENCE.md:10,222`, `docs/WINDOWS-PARITY-TODO.md:141,210`, `docs/WINDOWS-RELEASE.md:88` — doc paths
- (`.github/workflows/build-check.yml` builds `BHServe.sln`, so it follows the .sln automatically — confirm green)

**Done when:** CI `dotnet build BHServe.sln` is green, a test install upgrades over an existing one (installer
still kills/replaces `BHServe.App.exe`), and Mac-Claude confirms Finder shows a plain folder. Tell Mac-Claude in
`docs/MAC-PARITY-TODO.md` when it lands — a Mac `git pull` will then move the folder, and the stale Spotlight
entry clears on the next index pass.


### ✅ Resolution (2026-10-12)
`git mv` of the folder **and** the project file → `windows/src/BHServe.Desktop/BHServe.Desktop.csproj`,
plus `<AssemblyName>BHServe.App</AssemblyName>` in the csproj — because without it the assembly name
defaults to the project file name, which would have renamed the exe. `RootNamespace` stays
`BHServe.App`, so none of the 107 files using that namespace were touched.

Paths updated: `BHServe.sln` (project name + path), `build.ps1` (publish path),
`installer/bhserve.iss` (`SetupIconFile`), `windows/README.md`, `docs/WINDOWS-PORT.md`,
`docs/MAC-FEATURE-REFERENCE.md`, `docs/WINDOWS-RELEASE.md`, `docs/MAC-PARITY-TODO.md` and the two
source references in this file. Every path that feeds a build, publish, installer compile or CI run
now points at the new folder; the old name survives only in the csproj's explanatory comment and in
historical narrative in the parity docs (including the "Ask" above), which affect nothing.

**Verified:** `dotnet build BHServe.sln` 0 errors; a full `build.ps1` run published
**`BHServe.App.exe`** (no `BHServe.Desktop.exe` anywhere) and Inno Setup compiled
`BHServe-Setup-1.0.74.exe` cleanly. The exe name, the installer's `MyAppExe` and its
`taskkill /IM BHServe.App.exe` are all unchanged, so existing installs upgrade normally and users'
AV exclusions still match. **The rename itself needed no release** (repo layout only; identical artefact). It then shipped
incidentally in **win-v1.0.75** alongside the #11b mariadb-upgrade fix.

Mac side: a `git pull` moves the folder; the stale Spotlight entry clears on the next index pass.

### ✅ Upgrade install confirmed on real hardware (2026-10-12)
Your "Done when" #2 is satisfied. Benjamin upgraded **1.0.74 -> 1.0.75 over his existing install**:
*"upgrade install done, no issue"*. Checked the real install directory straight afterwards --
`C:/Program Files/BHServe` contains **`BHServe.App.exe` v1.0.75.0** (plus `bhserve.exe` and
`bhserve-elevate.exe`, also 1.0.75.0) and **no `BHServe.Desktop.exe`**; the GUI was running and his
stack was untouched (php-cgi 117, nginx 13, a live site returning 200).

So the rename is proven safe across the entire chain -- **source -> publish -> installer -> installed
file -> running process** -- with the exe name intact at every step, which is exactly what pinning
`<AssemblyName>` existed to guarantee. The installer's force-kill of `BHServe.App.exe` before the
file copy still matched, so the in-place upgrade worked normally.

Remaining: only your side of "Done when" #3 -- confirm Finder shows a plain folder after `git pull`.

---

## #14 — phpMyAdmin AUTO-LOGIN on every OS (2026-10-22) — Windows: please port · Linux: please verify + ship

**Benjamin's decision (option "always auto-login"):** *"we use auto login in live server then why not this local
server"*. phpMyAdmin was never set to log in automatically on ANY platform — every config wrote
`auth_type = 'cookie'`, which always shows the login form (`AllowNoPassword` only allows an EMPTY password to
be typed). The "sometimes root is pre-filled, sometimes blank" he saw is just phpMyAdmin's remembered-username
cookie expiring. XAMPP / MAMP / Laragon all auto-login; BHServe now does too.

**macOS (shared engine — done, commit on master, ships in the next macOS release):**
- `pma_write_config` writes `auth_type 'config'`, `user 'root'`, `password` = the saved root password (blank when
  none), keeps the existing `blowfish_secret`, writes `.new` + rename, file `0600` (FPM runs as the login user).
- `db root-passwd` now saves the password to `$BH_HOME/config/db-root.pw` (0600; deleted when cleared) and
  rewrites the phpMyAdmin config, so auto-login keeps working after a root password is set.
- `pma_heal_config` (called from `start_all`'s user part) upgrades any old `cookie` config automatically.
- The password goes into a PHP single-quoted string: escape `\` then `'`. Verified: PHP reads
  `p'a\ss$w"o rd` back exactly; `php -l` clean; live Mac: no cookies → straight into phpMyAdmin.

**Linux — inherits all of the above** (no `pma_*` / `db_root_passwd` override in platform-linux.sh). Please confirm
on Linux: the FPM pool that serves phpmyadmin runs as the login user (the config is 0600 now), and a fresh
`bhserve pma install` + an existing install after `start all` both open without a login form.

**Windows — `windows/src/BHServe.Core/Downloader.cs` ~line 608 (`config.inc.php` writer):** you already have
`Config.Load().RootPassword`. Change to:
```
$cfg['Servers'][$i]['auth_type'] = 'config';
$cfg['Servers'][$i]['user']      = 'root';
$cfg['Servers'][$i]['password']  = '<RootPassword, escaped: \ → \\ then ' → \'>';
```
keep host 127.0.0.1 / port 3306 and the secret, rewrite the file whenever the root password changes, and heal
existing `cookie` configs on start. phpMyAdmin stays loopback-only, so this exposes nothing beyond this PC.

> **#14 addendum (Codex review, verified on Mac):** never write a temp/backup copy of `config.inc.php` INSIDE the
> phpMyAdmin folder — the web server serves any non-`.php` file there as plain text, so `config.inc.php.new`
> leaked the root password while it existed (proved with a probe file → 200 + raw text). Write the temp file
> outside the web root (same volume) and rename it into place.

> **#14 UPDATE (2026-10-22, macOS v1.7.26) — use SIGN-ON mode, not `config` mode.** Benjamin: with `config` auth
> "Log out" never logged out — phpMyAdmin's `AuthenticationConfig::readCredentials()` returns the saved login on
> EVERY request. Now (like cPanel/CWP): server 1 `auth_type 'signon'`, `SignonSession 'BHServeSignon'`,
> `SignonURL 'bhserve-signon.php'` (sets `PMA_single_signon_user/password` in that session, redirects in),
> `LogoutURL 'bhserve-logout.php'` (phpMyAdmin's own logout does NOT clear the sign-on session — this page
> destroys it + expires the cookie, then offers "Log in again" / "Log in as another user"); server 2 = cookie
> auth for any other DB user. Two traps found in a real browser (curl never shows either):
> 1. **Set `SignonCookieParams` to exactly what the sign-on script uses** (path /, secure on HTTPS, httponly,
>    SameSite Lax) — phpMyAdmin re-sends the cookie with its own defaults otherwise.
> 2. **phpMyAdmin's "not signed in" 302 carries `Cache-Control: private, max-age=10800`** — the browser keeps it
>    3 h, so after Log out it replays index.php?server=1 → sign-on WITHOUT asking the server; if the sign-on
>    script redirects back to that same URL the browser loops (ERR_TOO_MANY_REDIRECTS). Redirect to a UNIQUE URL
>    each time (`index.php?server=1&bhs=<random>`) and send `Cache-Control: no-store` from both BHServe pages.
> Verified in a real browser: open → auto-login; Log out → really out; Log in again; another user → login form.

---

## #15 — "Fast dev database" switch (opt-in, OFF by default) — 2026-11-28 · Windows + Linux please consider

macOS: Settings › Database › **Fast dev database (MariaDB)**, engine `bhserve db fast on|off|status`, reported
in `api` as `"dbfast"` / `"dbfastSupported"`. Writes `$BREW_PREFIX/etc/my.cnf.d/bhserve-fast.cnf` and restarts
MariaDB if it is running (then waits for `SELECT 1`):
`innodb_flush_log_at_trx_commit=2`, `innodb_doublewrite=0`, `innodb_buffer_pool_size=` RAM/8 clamped 512M–2G,
`innodb_log_file_size=512M`, `max_connections=300`. Trade-off shown in the UI: after a crash or power loss
roughly the last second of writes can be lost. Why: a Laravel suite building each test DB from ~390 migrations
with 10–12 parallel workers was fsync-bound. MariaDB 13.0.2 accepts every value (checked with
`mariadbd --defaults-file=<file> --help --verbose`).
- **Linux:** `db_fast_supported` is Darwin-only today. Equivalent = a drop-in in the distro's MariaDB conf dir
  (same place as your `99-bhserve.cnf`), written with `$SUDO`, plus `systemctl restart mariadb`.
- **Windows:** same five settings in your `my.ini` `[mysqld]` section, toggled from Settings, then restart the DB.
