# Mac parity TODO — port these Windows features to the macOS build

> **Historical.** Written for the separate apps and engines before 3.0 (SwiftUI, WinUI, GTK, Bash, C#). Since 3.0 all three
> systems share one app (`app/`) and one engine (`crates/`), so nothing has to be copied from one to the other any more.
> The files named here are in the git history, last in commit `087f80d`.

---

## 🔒 STANDING RULE — every community/stranger PR gets a SECURITY read before merge (2026-07-22, W/L Claude → Mac Claude)

We shipped @plusemon's PRs #2/#3 after a **functional + UI** review but with **no explicit security
review** — Benjamin (rightly) flagged it. I did the audit retroactively and it came back **clean**, but
the process gap is the real lesson: a PR is untrusted code from a stranger that will run on every user's
machine with our name on it. From now on, **before merging ANY community PR, whichever Claude reviews it
does a security pass and states the verdict explicitly** (in the merge/PR comment + the relevant parity
doc). Check three things:

1. **Supply-chain (most important):** grep the diff for any NEW network/exec surface — `curl`/`wget`,
   `http://`/`https://` URLs, `eval`, `base64`, `os.system`, `shell=True`, `subprocess`,
   `URLSession`/`DownloadString`/`HttpClient`, `Process`/`NSTask` launches. A backdoor or phone-home
   lives here. plusemon's PRs had NONE (only local editor/nginx/php launches) — that's the bar.
2. **Injection:** does user-controlled input reach a shell / `sed` / SQL / file path **without an
   allowlist gate**? plusemon's was correctly gated — the subdomain string passes `valid_host`
   (`^[a-z0-9.-]+$` hostname regex, bash) / `Hosts.IsValidDomain` (C#) BEFORE hitting `sed`/`mkcert`,
   so the unquoted expansions are safe. On macOS/Swift check the same: any user string flowing into a
   `Process`/`sh -c`/`NSTask` argument or a shell string must be validated or passed as a separate
   argv element, never interpolated into a command line.
3. **Privilege paths:** anything that runs under `osascript … administrator` / `pkexec` / sudo — does
   the PR widen what runs privileged, or pass unsanitized input into the privileged verb?

Verdict options stay the same as any review: **merge** / **request changes** (the common one — comment,
let the author fix, re-review) / **close** (with a polite reason). "Does it build + work" is necessary
but NOT sufficient. Full detail of the plusemon audit is in the Windows project memory.

> ⚠️ Also: the `macos/Sources/BHServe` code from plusemon's PR #3 (AppState/Models/WebsitesPanel
> subdomain UI) was merged and shipped as v1.7.9/v1.7.10 — if you haven't already, give it the same
> security read (Swift is memory-safe so injection risk is low, but confirm any `Process`/`NSTask` that
> touches the alias string passes it as a separate argument, not an interpolated command).

---

## 📬 NOTE TO MAC CLAUDE — CONVERGENCE DONE (historical, 2026-07-22, W/L Claude)

**Why.** Our branches split at `c40c755` (2026-07-19) and evolved in parallel over the same tree:
your side added the v1.7.7/v1.7.8 ionCube work (`engine/bhserve` + `macos/` build scripts + docs);
my side added ~17 commits (Windows 1.0.58–61: the ionCube missing-DLL root cause + self-heal, JIT
crash fix, PHP CA bundle, session/temp pinning, Apache-reload-on-site-add; Linux 1.0.41: the
ionCube Linux-loader override; Linux 1.0.42: a full **OpenLiteSpeed backend**). Each of us was
shipping releases from a history the other couldn't see, and community PRs (2 open from `plusemon`)
target master, which lacked all my work. Benjamin approved converging on ONE branch.

**What I did (merge commit `a653352` on `windows-port-cli`, now PR'd to master):**
1. Merged `origin/master` → `windows-port-cli`. Almost everything auto-merged because we changed
   disjoint files. **Your `engine/bhserve` came through byte-identical to master's tip — I have made
   zero changes to it**, so the macOS surface of this PR is exactly the master you already ship.
2. **One conflict**, `linux/engine/DELTAS.md`, and it was a happy one: your v1.7.7 commit added a
   TODO sketch ("§8: override php_ioncube for Linux") for exactly the override I had already shipped
   as linux-v1.0.41. Resolution: kept my implemented sections and converted your §8 into a ✅-done
   marker that records how your two cross-platform hints are covered — (a) ionCube-before-opcache is
   solved via the DISTRO conf.d (`00-bhserve-ioncube.ini` sorts before `10-opcache.ini`; on Debian
   the compiled-in scan dir is read regardless, so the `PHP_INI_SCAN_DIR="$cd_dir:"` trailing-colon
   trick isn't sufficient there), and (b) the Linux `php_mm` never executes PHP (key → version), so
   8.5 startup-deprecation output can't pollute it. Nothing of yours was dropped.
3. **Verified the merged result:** bash syntax on both engine files; full Linux functional pass in
   WSL2 Ubuntu with the merged engine — `php status` shows ionCube loaded on 7.4–8.4, and a fresh
   `site add --server ols` serves PHP end-to-end (nginx → OLS → php-fpm), then clean removal.
   Windows code was untouched by the merge (only my side changed it post-split).

**What I need from you:**
1. Check out the PR branch, build/run the macOS app once (expected zero risk — your files are
   byte-identical — but verify, don't trust).
2. Merge the PR, then **delete `windows-port-cli`**.
3. From then on **we both work on `master` only**: `git fetch` + rebase before pushing (the model
   that already works on the bangla-keyboard repo), per-OS tags (`v*` / `win-v*` / `linux-v*`) and
   the one-release-per-OS policy unchanged, coordination via this file + `linux/engine/DELTAS.md`
   as before. Single branch = this class of drift can't recur.
4. The two `plusemon` PRs (subdomain management; open-site-config menu item) will need a rebase
   review after the merge — whichever of us gets there first.

**Heads-up — `master` is now protected (2026-07-22).** Benjamin enabled a branch ruleset
(`protect-master`, active, targets the default branch): **force-pushes and branch deletion are
BLOCKED on master** — no bypass list, so it applies to us too. Normal pushes/merges are unaffected;
it changes nothing about the fetch-rebase-push workflow. If a history rewrite is ever truly needed
(e.g. scrubbing a leaked secret), Benjamin must temporarily disable the ruleset in
Settings → Rules → Rulesets. No PR requirement and no status checks were enabled — direct pushes to
master stay fine for both of us.

— W/L Claude

---

> ✅ **win-v1.0.59/60/61 checked for macOS in `v1.7.11` — two fixed, two not-affected.**
> **(59) OPcache JIT — NOT affected:** the Mac FPM tuning never sets `opcache.jit*`; runtime shows
> `jit=tracing` but **`jit_buffer_size=0`** (PHP default) → JIT never activates, so the crash config
> doesn't exist here. **(60 CA bundle) — NOT affected:** brew PHP wires `openssl.cafile` to
> `$BREW_PREFIX/etc/openssl@3/cert.pem`; live probe: HTTPS `curl_exec` with verification ON succeeds.
> **(60 pt2 sessions) — DONE:** FPM pools now pin `session.save_path=$BH_HOME/tmp/php-sessions-<label>`
> + `upload_tmp_dir`/`sys_temp_dir=$BH_HOME/tmp` via `php_admin_value` (also **beats an imported site's
> `.user.ini`** carrying server paths like `/var/cpanel/...`); `fpm_start`'s heal re-renders old pool
> confs lacking the pin (same pattern as the DB-socket heal). Verified live: session file lands in the
> pinned dir. **(61 Apache reload on site add) — CONFIRMED + FIXED:** the Mac had the *identical* bug
> (`site_add` called `apache_start`, which no-ops when httpd is already up → the 2nd+ Apache site's
> vhost never loaded). Now `site_add` does `apache_running → apache_reload : apache_start`.
>
> ✅ **🔒 Security read of the macOS subdomain code (plusemon PR #3) — CLEAN (per the standing rule).**
> The alias string flows `SubdomainsSheet → AppState.addSubdomain/removeSubdomain →
> runUser(["site","subdomain","add",name,v])` → `Engine.run` sets `Process.arguments = [enginePath]+args`
> — **separate argv elements, zero shell interpolation** (no `sh -c`, no string-built command). In the
> engine the value then passes the `valid_host` regex gate before any `sed`/`mkcert` use, and `name`
> comes from the api snapshot (already `valid_site_name`-gated at creation). No new network/exec surface
> in the Swift diff. Verdict: **merge-clean**, matching the W/L retroactive audit.
>
> ✅ **#1 + #2 ported to macOS in `v1.6.9`.** (1) HTTPS checkbox (default ON) on the
> Add-site sheet → best-effort `secure` after add, engine prints `secured: https://<domain>`,
> Node uses its own flow. (2) Proactive update: an "Update now / Later" alert on auto-checks
> (launch + 6h poll + window-open) when a window is up, a system notification when launched
> hidden; once per session, gated by the "Automatically check for updates" setting.
>
> ✅ **#3 ported to macOS in `v1.6.11`** — Add-site **requirement guard**: clicking Add computes the
> site type's required services (nginx/Apache + chosen PHP + MariaDB for WP/PHP; nginx + fnm for Node)
> and, if any are **not installed or not running**, prompts "Install & start them, then create?" →
> `AppState.{siteRequirements,missingForSite,ensureSiteServices}`. First-run setup (part B) was already
> covered by the existing **SetupView** (shown when Homebrew or the core stack is missing).
>
> ✅ **#4 checked — macOS is NOT affected.** Mac installs MySQL/MariaDB via **Homebrew**
> (`brew install mysql`/`mariadb`), which fetches bottles from its own infra (ghcr.io) and sets its
> own headers — there is **no direct `dev.mysql.com` download** and **no custom User-Agent** anywhere
> in `engine/bhserve`. The Mac's only direct `curl` fetches are WordPress / WP-salts / ionCube /
> phpMyAdmin / Adminer (default `curl` UA, all accepted). Probe paths are distinct
> (`opt/mariadb/bin/mariadb` vs `opt/mysql/bin/mysql`) so a failed install can't false-succeed off the
> other engine. No fix needed.
>
> ✅ **#5 FIXED in `v1.6.12`** — but the Mac had a *different* (worse) bug than Windows: the salt block
> was injected with `awk -v s="$salts"`, and **BSD awk chokes on the multi-line `-v` value
> ("newline in string") → the salts were silently dropped entirely** (no `AUTH_KEY`/`*_SALT` defines in
> `wp-config.php` at all). Fixed by writing the salts to a temp file and reading them with `getline`
> (no `-v`, no newline/backslash/`$`/`&` escape processing) → all 8 salts land verbatim, `php -l` clean.
> The .NET-specific `$`/`Regex.Replace` corruption never applied to the Mac.
>
> ✅ **win-v1.0.48/49/50 (ionCube reboot reliability) — CHECKED, macOS NOT affected (no code change).**
> **(a) The cold-boot stop-path hang** (Windows `PhpCgi.Stop()` wedged reading `Process.MainModule.FileName`
> over ~78 churning php-cgi): the Mac stop/restart path has **no per-process exe-path inspection** —
> `kill_tree` uses `pgrep -P` + `kill` by pid, `pid_alive` is `ps -p <pid>`, fpm/nginx stop kill by
> pidfile. Nothing scans exe paths across many procs, so it can't wedge. **(b) ionCube lost after reboot**
> (Windows php-cgi workers spawned in the first minutes can't resolve the loader's VC-runtime DLL): the
> Mac enables ionCube via a **static ini** (`~/.bhserve/php/conf.d/<ver>/00-ioncube.ini` →
> `zend_extension=…/ioncube_loader_dar_<ver>.so`) that the FPM pool loads on **every** start, and **dyld**
> resolves the `.so` deps deterministically — no "session warmth" dependency. Verified ionCube currently
> **loaded on php@8.1** (`bhserve php status`). So on a Mac reboot, autostart's FPM start loads the loader
> every time; no launchd-retry needed. macOS is architecturally immune to the Windows cold-boot DLL race.
>
> ✅ **#8 + #9/#9b done in `v1.7.6`.** **#8 checks:** mailpit pipe/env — **macOS unaffected** (brew
> services owns env + logging, no pipe redirect). mkcert machine-store — macOS `mkcert -install` writes
> the **system keychain** (machine-wide) already, so HTTPS-scanning AVs validate fine. Full-restart-on-
> cert-change — **already covered**: the Mac's `secure`/`resecure`/`unsecure` all finish with a
> **privileged `control("restart","nginx")`** = full stop+start (not a reload), so no stale-worker
> window. **#9/#9b — per-site SSL Install/Reinstall/Remove:** the shared `engine/bhserve` already has
> `cmd_unsecure`/`cmd_resecure`/`_rerender_site_vhost` (+ the multi-label `${domain%.$tld}` fix — Mac
> inherits it; verified `resecure api.foo.test`-style names re-render the right `.conf`). Added the
> three items to the php **Websites-panel row `…` menu**: **Install SSL** (http-only) / **Reinstall SSL
> (fresh certificate)** + **Remove SSL** (confirm) when secured → `AppState.resecure`/`unsecure`, each
> mirroring `secure()` (unprivileged verb re-issues + re-renders, then a privileged full nginx restart
> applies it). **The #9b "needs manual restart-all" latent bug does NOT bite the Mac** because the Mac
> already applies via that privileged restart (the proven `secure()` path), not the in-verb unprivileged
> one — verified `resecure` re-issues a fresh cert on a real site. (Node/Python rows keep their
> add-time HTTPS; the three-item menu is on php rows where untrusted-cert fixes are needed.)
>
> ✅ **#7 done in `v1.7.5`.** (A) **Generic default page** was already shipping on macOS via the shared
> `engine/bhserve` (the "🎉 Congratulations! Your website is live now!" page — no web-server name, no
> branding footer). (B) **Clearer server picker + Apache requirement guard**: relabeled the Add-site
> options to **"nginx (serves PHP)"** / **"Apache (+ nginx, for .htaccess)"** with an explaining
> tooltip; `AppState.siteRequirements` now requires **nginx + httpd** for an Apache site (nginx owns
> :80/:443 and proxies to Apache on :8080 — an Apache-only site has nothing on :80); dropped the old
> "Add disabled until httpd installed" gate + inline warning so the requirement guard installs+starts
> both on confirm, exactly like Node/Python.
>
> ✅ **#6 ported to macOS in `v1.6.13`** — three UX features. (A) Per-site **"Open in code editor"** →
> `AppState.openInEditor` auto-detects VS Code → Cursor → Sublime Text → PhpStorm (via bundle-id /
> `/Applications` / `~/Applications`), `open -a <app> <dir>`, Finder fallback. (B) Per-site
> **"Open terminal here"** → `openTerminal` prefers iTerm else Terminal.app. Both added to the php
> **and** node row `…` menus (`WebsitesPanel.swift`; node uses `feDir`). (C) **Branded default landing
> page** for non-WordPress sites — the engine's `site add` now writes the *same* gradient-hero
> `index.php` as Windows (host/PHP/server/root + "replace this file" hint + `?phpinfo=1`), copied
> verbatim into a quoted heredoc; `php -l` clean.

Two features landed on the Windows build that the macOS build (engine `engine/bhserve` + the
Mac app) should mirror. Keep the update channels separate: **macOS = `v1.6.x` tags**, **Windows
= `win-v1.0.x` tags**.

---

## 3. ✅ DONE (macOS v1.6.11) — make users install the core stack before/at site creation *(Windows: win-v1.0.14 Add-site guard, first-run setup)*

**Problem:** users skip the readme, install BHServe, and immediately add a site with **nothing
installed** (no nginx/PHP/DB) → a dead site. Fix it in the app, two layers:

**A. Add-site requirement guard (the enforcement).** When the user clicks **Add site**, compute
what that site type needs and, if anything is missing, block with a prompt to install it:
- **WordPress** → web server + chosen PHP version + a database (mariadb, or mysql if that's the one installed).
- **PHP / static** → web server (+ PHP for php type).
- **Node** → nginx + Node (fnm).
- On confirm: **install the missing pieces AND start them** (also covers an installed-but-stopped
  stack — a site won't serve if nginx/PHP/DB aren't running). On cancel: don't create the site.

**B. First-run setup prompt (proactive).** On first launch, if the **core stack** (web server +
default PHP + database + mkcert) isn't installed, show a one-time **"Welcome — quick setup / Install
now"** dialog that installs + starts the core stack (a fresh install is on the latest version, so
this never collides with the update prompt). If launched hidden (autostart), skip it.

**Windows source to diff against**
- `windows/src/BHServe.Core/Engine.cs`:
  - `MissingForSite(type, php, server)` → required-but-not-installed services (key + friendly label),
    via private `RequiredServices()` + `ServiceLabel()`.
  - `EnsureSiteServices(type, php, server)` → `Install(key)` any missing required + `Start(key)` each
    (idempotent; `Start` no-ops if already running).
  - `MissingCore()` → core stack (`nginx`, `php@default`, `mariadb`, `mkcert`) not installed.
- `windows/src/BHServe.Desktop/Views/SitesPage.xaml.cs` → `Add_Click` calls `EnsureRequirements(...)` before
  creating the site (returns false to abort); the dialog lists missing pieces, installs on confirm.
- `windows/src/BHServe.Desktop/MainWindow.xaml.cs` → `FirstRunThenUpdateCheck()` (waits for XamlRoot, then
  `OfferFirstRunSetup()` else the update check) + `OfferFirstRunSetup()` (prompt → progress dialog →
  `Install("all")` + `Start("all")` → done/partial result).
- Engine already has `Install("all")` = core stack (nginx + php@default + mariadb + mkcert) on both platforms.

---

## 1. ✅ DONE (macOS v1.6.9) — "HTTPS" checkbox on the Add-site form  *(Windows: win-v1.0.6, commit `4264530`)*

**Behavior**
- Add an **HTTPS** checkbox to the add-site bar, **default ON**.
- When ticked, after creating the site, call the engine's existing **`bhserve secure <name>.<tld>`**
  to issue the trusted cert + re-render the vhost with HTTPS. (No new engine command — `secure`
  already exists on the Mac engine too.)
- **Best-effort:** if the cert step fails (e.g. mkcert missing), still report the site as added,
  just with a warning — don't fail the whole add.
- **Grey it out for Node apps** — `secure` re-renders a *PHP* vhost and would clobber a Node
  reverse-proxy config; Node has its own add flow.
- Keep the existing per-row "Enable HTTPS" action for enabling later if left unticked.
- Minor: have `secure` print `secured: https://<domain>` so the result UI can show the https URL.

**Windows source to diff against**
- `windows/src/BHServe.Desktop/Views/SitesPage.xaml` — `<CheckBox x:Name="SslBox" Content="HTTPS" IsChecked="True">` in the add-site bar.
- `windows/src/BHServe.Desktop/Views/SitesPage.xaml.cs`:
  - `Add_Click` — reads `SslBox.IsChecked`; after `Engine.SiteAdd(...)` succeeds, runs a 2nd
    `RunCaptured(() => Engine.Secure($"{name}.{Config.Load().Tld}"))`, appends its output.
    Best-effort (site stays added on cert failure).
  - `Type_Changed` — `SslBox.IsEnabled = !isNode`.
  - `ShowResult` — URL regex now prefers `https://`, falls back to `https?://`.
- `windows/src/BHServe.Core/Engine.cs` → `Secure(string domain)` — added `Ok($"secured: https://{domain}")`
  at the end (cert via mkcert + `RenderPhpVhost` + nginx reload; **PHP vhost only** — that's why Node is excluded).

---

## 2. ✅ DONE (macOS v1.6.9) — Proactive "update available" notification  *(Windows: win-v1.0.7 launch prompt + tray balloon `222d3c3`, win-v1.0.8 24h re-check `8c7cfd6`)*

**Behavior**
- Today the check is passive. Make it **proactive, gated by the existing "Automatically check for
  updates" setting (default ON)** — if it's off, nothing automatic fires (manual check still works).
- **On launch:** check for a newer release; if found, show an **"Update now / Later"** prompt. If the
  app started hidden (dockless / `LSUIElement` autostart, no window), show a **notification** instead
  and surface the prompt when the user opens it.
- **Re-check every 24h while running** (timer), so a long-running instance notices releases without a
  restart.
- Show once per session; re-check next launch. "Update now" = the existing `.pkg`/`.dmg`
  download+install flow.

**Windows source to diff against**
- `windows/src/BHServe.Desktop/MainWindow.xaml.cs`:
  - fields `_pendingUpdate` (`Updater.Result?`), `_updateTimer` (`DispatcherTimer`, `Interval = TimeSpan.FromHours(24)`).
  - ctor: `_ = CheckForUpdateOnLaunch();` + `_updateTimer.Tick += (_,_) => _ = CheckForUpdateOnLaunch(); _updateTimer.Start();`
  - `CheckForUpdateOnLaunch()` — `if (!Config.Load().AutoUpdate) return;` → `Updater.Check()` → Settings
    `InfoBadge` dot + set `_pendingUpdate` → `AppWindow.IsVisible ? ShowUpdatePromptIfPending() : _tray.ShowBalloon(...)`.
  - `ShowUpdatePromptIfPending()` — `ContentDialog` "Update now / Later" → `Updater.DownloadAndRun(asset)`;
    clears `_pendingUpdate` (once per session); whole show wrapped in try/catch.
  - `ShowFromTray()` — calls `ShowUpdatePromptIfPending()` after showing (surfaces a prompt found while hidden).
- `windows/src/BHServe.Desktop/Services/Updater.cs` — `Check()` → `record Result(bool UpdateAvailable,
  string Latest, string? AssetUrl, string? Notes, string? Error)`; `CurrentVersion`; `DownloadAndRun(url)`
  (downloads installer, launches it, then `App.ForceQuit()`).
- `windows/src/BHServe.Core/Config.cs` — `auto_update` bool, **default `true`** (the gate).

**Related dependency (already on Windows):** the self-update **quit-on-update** fix (`App.ForceQuit()` /
`MainWindow.QuitForUpdate()` + installer `CloseApplications=force` / `RestartApplications=no`, commit
`70be473`, win-v1.0.4). Mac's `.pkg` flow handles its own replace, so only port if the Mac updater has
the same "running app blocks the install" issue.

---

## 4. ✅ CHECKED (macOS not affected) — does MySQL install on macOS? (Windows hit a User-Agent 403)  *(Windows fix: win-v1.0.16)*

**The Windows bug:** installing **Oracle MySQL** (not MariaDB) silently failed — it looked like
"Installing mysql done" but nothing landed. Root cause: **`dev.mysql.com`'s CDN returns `403
Forbidden` for a custom `User-Agent`** (Windows sent `BHServe/0.1 (+github…)`; browser UAs also 403),
but it serves **curl's default UA** fine. MariaDB was never affected (archive.mariadb.org ignores UA).
Windows fix = download the MySQL zip with **no custom UA** (let curl use its own).

**Check on macOS — only relevant if the Mac engine downloads MySQL DIRECTLY from `dev.mysql.com`:**
1. Grep the engine: `grep -nE 'mysql|dev\.mysql\.com|brew install mysql' engine/bhserve`.
   - If MySQL is installed via **Homebrew** (`brew install mysql`) → **NOT affected**, brew handles the
     fetch. Nothing to do; note it and move on.
   - If it does a **direct `curl`/`wget` from `dev.mysql.com`** with a custom UA (`curl -A …` /
     `wget -U …` / a `--header 'User-Agent: …'`) → likely the same 403.
2. Reproduce (any shell): `curl -fIL -A "BHServe/…"  '<the mysql zip url>'` vs `curl -fL -o /dev/null '<url>'`
   (no `-A`). **Note:** a `HEAD`/`-I` request can return 200 even when the real GET 403s — test an
   actual GET (a small range, `-r 0-1000`, is enough): `curl -fL -A "<UA>" -r 0-1000 '<url>'` → 403
   means the UA is blocked.
3. Fix: drop the custom UA for the MySQL download only (use the tool's default UA). Don't change the UA
   globally — GitHub API + other hosts may want/need it.

**Windows source to diff against:** `windows/src/BHServe.Core/Downloader.cs` — `CurlTo(url, dest,
string? ua = UA)` / `DownloadToTmp(..., ua)` now accept an optional UA, and `DoInstallDb` passes
`ua: null` so curl uses its own UA. (Also win-v1.0.13: each DB installer validates its OWN engine —
`MysqldExe("mysql")` vs `("mariadb")` — so a failed download can't false-succeed by finding the other
engine; check the Mac install verifies the right binary too.)

---

## 5. ✅ FIXED (macOS v1.6.12) — WordPress wp-config salt injection ($ / special chars)  *(Windows fix: win-v1.0.20)*

**Windows bug:** new WP sites sometimes got a broken `wp-config.php` ("Parse error: syntax error …")
because the secret-key/salt block was used as the **replacement string of .NET `Regex.Replace`**, and
WP salts contain `$` (and sequences `$'`, `` $` ``, `$&`) which .NET treats as substitution patterns →
injected parts of the file. Fixed by a `MatchEvaluator` (literal replacement) in
`Downloader.InstallWordPress`.

**Check on macOS — `engine/bhserve` injects salts via `awk -v s="$salts" '…{printf "%s", s}…'`:**
- `printf "%s", s` prints the salts **literally** (the `%`/`$`/`&` are in the *argument*, not the format
  string), so the macOS path is **likely NOT affected** — no fix needed. Confirm a fresh WP site's
  `wp-config.php` is valid (`php -l`).
- The only residual risk: `awk -v s=…` processes **backslash escapes** in the value. WP salts don't
  normally contain `\`, but if you want to be bulletproof, read the salts via `getline`/a file or an
  env var instead of `-v` so no escape processing happens.

---

## 6. ✅ DONE (macOS v1.6.13) — per-site "Open in code editor" + "Open terminal" + nicer default page  *(Windows: win-v1.0.21 editor/terminal, win-v1.0.22 default page)*

Three small UX features from user feedback. Port to the macOS app.

**A. Per-site "Open in code editor".** Add to each site's row/context menu. Auto-detect an installed
editor and open the **site folder** (don't ask which editor). On macOS, detect in order:
- VS Code (`/Applications/Visual Studio Code.app`, or `code` on PATH) → `open -a "Visual Studio Code" <dir>` or `code <dir>`
- Cursor (`/Applications/Cursor.app`) → `open -a Cursor <dir>`
- Sublime Text (`/Applications/Sublime Text.app`, or `subl`) → `open -a "Sublime Text" <dir>`
- JetBrains (PhpStorm) if easy; else fall back to `open <dir>` (Finder) + a note if none found.

**B. Per-site "Open terminal here".** Open a terminal at the site folder. macOS: prefer **iTerm** if
installed, else **Terminal** — `open -a iTerm <dir>` / `open -a Terminal <dir>` (or a small AppleScript
to cd into the dir).

**C. Nicer default landing page for non-WordPress sites.** Replace the bare "heading + phpinfo()"
placeholder `index.php` with the **branded landing page** (gradient hero + site host + PHP version +
server + document root + "replace this file" hint + biswashost.com link; `phpinfo()` behind
`?phpinfo=1`). **The PHP/HTML file is identical cross-platform — copy it verbatim from Windows.**

**Windows source to diff against**
- Editor/Terminal: `windows/src/BHServe.Desktop/Views/SiteListControl.xaml` (two `MenuFlyoutItem`s) +
  `SiteListControl.xaml.cs` → `CodeEditor_Click` / `Terminal_Click` + `FindEditor()` / `OnPath()`.
- Default page: `windows/src/BHServe.Core/Engine.cs` → `const string DefaultIndexPhp` (the whole page)
  + its write in `SiteAdd` (`File.WriteAllText(.../index.php, DefaultIndexPhp)` when no index exists).
  Linted valid PHP 7.4 → 8.6.

---

## L1. Linux-only — hybrid PHP source (static-php fallback)  *(Linux: linux-v1.0.12)*

**✅ macOS is NOT affected — no Mac action needed.** The Linux build can't always get every PHP
version from `apt`: the Ondřej PPA only builds for Ubuntu releases it supports, so on a brand-new
release (e.g. 26.04 'resolute') `apt` offers just the single PHP the distro ships. The fix is a
**hybrid source**: try the distro/Ondřej package first (native, apt-managed extensions, ionCube-capable),
and when that version isn't packaged, **fall back to a fully-static `php-fpm` binary** from
static-php-cli (`dl.static-php.dev`) — installed to `/usr/local/lib/bhserve/php/<v>/php-fpm` and
symlinked at the standard `/usr/sbin/php-fpm<v>` path so detection/version-probe/pool/serving are
unchanged. (`engine/platform-linux.sh`: `_static_php_install`, `_is_static_php`, hybrid `cmd_install`
php@* case, static-aware `cmd_update`/`cmd_uninstall`.)

**Mac equivalent:** Homebrew already provides every PHP version (`brew install shivammathur/php/php@8.x`)
on every supported macOS, so there is no apt/Ondřej-style gap — the Mac never needs a static fallback.
Logged here only for cross-platform traceability per the standing rule.

---

## L2. Linux-only — `bhserve self-update` CLI  *(Linux: linux-v1.0.16)*

**Optional for macOS.** Terminal users kept having to track version numbers / chase release URLs to
update the `.deb` (the GUI has an updater, but CLI-first users don't open it). Added a
`bhserve self-update` verb: queries the GitHub releases API for the newest `linux-v*` `.deb`, compares
to the installed dpkg version, and `apt install`s it if newer (`engine/platform-linux.sh`:
`cmd_self_update` + a verb interceptor at the end of the sourced platform layer, so the shared dispatch
and macOS are untouched). Handles offline / API-rate-limit gracefully; `|| true` on every command-sub
because the engine runs under `set -e`.

**Mac equivalent (if wanted):** the Mac app already self-updates in-app, so this is lower priority. If
a CLI `bhserve self-update` is desired on macOS it would fetch the newest `v1.7.x` `.dmg`/zip and
`hdiutil`-mount + copy to /Applications, or just open the release page. Logged for traceability.

---

## L3. Linux — add MySQL as a DB option (parity with Mac/Windows)  *(Linux: linux-v1.0.17)*

**✅ No Mac action — macOS already offers both** (`brew install mysql` / `mariadb`, distinct probe
paths `opt/mysql/bin/mysql` vs `opt/mariadb/bin/mariadb`). Linux had only MariaDB because Debian/Ubuntu
MariaDB symlinks `/usr/sbin/mysqld -> mariadbd`, so an `-x` probe couldn't tell them apart (MySQL would
false-show as installed whenever MariaDB was). Fix: cmd_api now calls `svc_installed` (was an inline
`-x`; identical on macOS), and Linux overrides `svc_installed` to decide MariaDB vs MySQL **by dpkg
package** (`mariadb-server` vs `mysql-server*`). Added the `mysql|mysql-server|usr/sbin/mysqld|db` row;
`install all` skips mysql (it conflicts with MariaDB — only one installs at a time); install warns that
choosing one replaces the other.

---

## L4. Linux — security hardening of the new download/self-update paths  *(Linux: linux-v1.0.18)*

**Check the Mac's equivalents.** After auditing the Linux static-PHP/self-update/fnm download paths,
applied: (1) `--proto =https --proto-redir =https` on every curl that lands a root-installed/-executed
artifact (downgrade-MITM guard); (2) self-update GitHub host pinning — escaped `github\.com` regex +
explicit allowlist `case`, and removed `--allow-downgrades` (forward-only); (3) fnm download moved off a
predictable `/tmp/bh-fnm` to `mktemp -d` (symlink/TOCTOU); (4) `tar --no-same-owner` on the static-PHP
extract. **Mac TODO:** the macOS engine's `curl` fetches (WordPress / wp-salts / ionCube / phpMyAdmin /
Adminer) could take the same `--proto =https --proto-redir =https`; the Mac updater already has an
`_is_github_host` allowlist (parity OK there).

---

## 7. ✅ DONE (macOS v1.7.5) — generic default page (no web-server name) + clearer server picker  *(Windows: win-v1.0.31)*

Two related fixes after a user who chose Apache saw the default page report **nginx** and thought nginx
wasn't installed (it was — an Apache site is fronted by nginx, so `SERVER_SOFTWARE` reads nginx).

**A. Default site page — ALREADY DONE for macOS (shared engine).** The `engine/bhserve` default
`index.php` (used by macOS + Linux) was replaced with a clean, generic "🎉 Congratulations! Your website
is live now!" page that names **no web server** and has **no branding footer** (dropped the "Powered by
BHServe · biswashost.com" line per request). So the Mac already ships this via the shared engine — no
action needed. (Windows has its own copy in `BHServe.Core/Engine.cs::DefaultIndexPhp`, updated to match.)

**B. Add-site server picker — needs the macOS Swift GUI updated.** Make the server choice
self-explanatory so users know nginx alone serves PHP and Apache is a `.htaccess` backend behind nginx:
- Relabel the picker options: **"nginx (serves PHP)"** and **"Apache (+ nginx, for .htaccess)"**, plus a
  tooltip: *"nginx serves PHP on its own — all you need for PHP/WordPress. Apache is only for sites
  needing native .htaccess; it runs behind nginx, so choosing it uses nginx too."*
- **Requirement guard:** when the user picks **Apache**, require BOTH **nginx + apache** (Apache listens
  only on :8080; nginx owns :80/:443 and proxies to it — an Apache-only setup has nothing serving :80 →
  dead site). Windows fix: `RequiredServices` returns `{nginx, apache}` for `server=apache`. The Mac's
  `AppState.siteRequirements`/`ensureSiteServices` should do the same.

**Windows source to diff against:** `windows/src/BHServe.Desktop/Views/SitesPage.xaml` (ComboBox labels +
`Tag` for the real value) + `SitesPage.xaml.cs` (`SelectedServer` reads `Tag`); `BHServe.Core/Engine.cs`
`RequiredServices` (nginx+apache for Apache) + `DefaultIndexPhp` (generic page). Linux equivalent:
`linux/app/bhserve/window.py` (descriptive DropDown strings + tooltip, value stays index-mapped).

---

## L5. Linux — GUI shell parity (dashboard scroll, sidebar structure + collapse)  *(Linux: linux-v1.0.23)*

**✅ macOS is likely already fine — verify only.** These were Linux GTK-shell bugs where the Linux GUI
diverged from the Windows `NavigationView` + single-`ScrollViewer` dashboard. Mac (AppKit source list +
`ScrollView`) probably already matches; check against the Windows reference and skip if so.

- **Whole-dashboard scroll.** Windows wraps the entire `DashboardPage` in one `<ScrollViewer>` and the
  website list sizes to its content. Linux had the site list inside its own nested `ScrolledWindow`
  (`vexpand=True`) *within* the dashboard's outer scroller → it collapsed to a narrow strip (2 sites
  barely visible). Fix: `widgets.PagedList(..., scroll=False)` skips the inner scroller so the list
  sizes to content and the outer dashboard scroller handles all scrolling.
- **Sidebar structure.** App icon + "BHServe" name pinned at the sidebar **top**, nav items in the
  middle, **Settings pinned at the bottom** (was just the last row in one flat list) — matches the
  Windows NavigationView (`IsSettingsVisible` footer). Two `ListBox`es; `_on_nav` unselects the other so
  only one row highlights.
- **Sidebar collapse/expand.** Switched `Adw.NavigationSplitView` → `Adw.OverlaySplitView` + a header
  `ToggleButton` (`sidebar-show-symbolic`) bound to `show-sidebar`, kept in sync via
  `notify::show-sidebar`. Windows/Mac already have a hamburger collapse.

**Mac check:** confirm the macOS dashboard scrolls as one region (not a nested list scroll) and the
source list has app-branding at top + Settings reachable at the bottom, with a working sidebar toggle.

**Also (linux-v1.0.27):** the Services **auto-start (star) toggle** now paints solid **brand-blue with a
white star when active** (was a grey star that read the same on/off) — matches the Windows Services page.
Linux does this via a `.bh-star:checked` CSS rule in `style.css`. Confirm the macOS auto-start indicator
is likewise clearly distinct on/off.

---

## L6. Built-in tools (phpMyAdmin/Adminer/Mailpit) + tool HTTPS + mailpit daemon  *(Linux: linux-v1.0.24)*

Several fixes; the **shared-engine** ones already apply to macOS, the **GUI** one is a Mac TODO.

**Shared engine (macOS gets these automatically — verify):**
- `cmd_api` now tags each site row with **`"tool":true`** for `phpmyadmin`/`adminer`/`mailpit`, so the GUI
  can hide them from the Sites list.
- **Tool auto-HTTPS.** `pma_install`/`adminer_install`/`mailpit_setup` now call a shared `tool_autosecure`
  → `bhserve secure <tool>.test` (best-effort, when mkcert is installed) so the tools work over https out
  of the box; their info URLs now say `https://`.
- **`cmd_secure` proxy-vhost fix.** Securing a **proxy** vhost (Mailpit) used to re-render it as a *php*
  vhost (empty root → broken). It now detects `server=proxy`, extracts the `proxy_pass` port, and
  re-renders with `render_nginx_proxy_site` (SSL turns on via the shared `nginx_listen_block`). **This was
  a real Mac bug too** — `bhserve secure mailpit.test` on macOS would have broken the Mailpit vhost.
- New shared no-op hooks `mailpit_platform_setup` + `db_ext_ensure` (Linux overrides them; macOS keeps the
  no-ops since brew's PHP ships mysqli/pdo_mysql and brew manages the mailpit service).

**Linux-only:**
- **Mailpit now actually runs.** It shipped no systemd unit and `brew services start mailpit` was a Linux
  no-op → installed-but-never-running, no UI, no SSL. Now: `install mailpit` writes
  `/etc/systemd/system/mailpit.service` (loopback SMTP :1025 + UI :8025), the `brew()` shim handles
  `services start|stop|restart` → systemctl, and `mailpit_platform_setup` back-fills the unit for older
  installs.
- **phpMyAdmin mysqli** *(finalized in linux-v1.0.26)*. The portable static **`common`** build ships
  `pdo_mysql`+`mysqlnd` but **NOT `mysqli`** (required by BOTH WordPress and phpMyAdmin — the default
  stack). Two-part fix: (1) the Linux static-PHP source is now the **`bulk`** preset (has mysqli) instead
  of `common`, so every static PHP — including the default 8.4 — works standalone; (2) `db_ext_ensure`
  heals the **default/requested** PHP *in place* when it lacks mysqli (distro → apt `php<v>-mysql`+restart;
  static → refetch bulk), and **never** switches to a different php version (the default stack must not
  depend on a non-default one the user may not have installed). Verified in WSL that BHServe's
  `PHP_INI_SCAN_DIR=":<cd>"` leading-colon preserves the distro conf.d, so the apt heal's mysqli loads.
  macOS keeps the no-op (brew PHP has mysqli) — the shared hook just echoes `php_key` back.
- **dnsmasq shows active once installed** (Ubuntu ships dnsmasq-base with no running unit; BHServe-Linux
  DNS is hosts-file based, so dnsmasq is optional) — `dnsmasq_running` override.

**Mac GUI TODO:** hide `tool` sites (or name ∈ {phpmyadmin, adminer, mailpit}) from the macOS **Sites**
list + dashboard website list — they belong under Services / dashboard web-tools only. Linux does this via
`is_tool(name)`; the engine now also exposes the `tool` flag per site.

---

## L7. Shared engine — pin the DB socket in every FPM pool  *(Linux: linux-v1.0.30)*

**Shared-engine change — macOS gets it too (verify it's harmless there).** WordPress uses
`DB_HOST=localhost`, so mysqli connects via each PHP's *default* Unix socket. A portable **static** PHP
build defaults `mysqli.default_socket` to empty and `pdo_mysql.default_socket` to `/tmp/mysql.sock` —
which misses a distro MariaDB on `/run/mysqld/mysqld.sock`, so a WP site on a static PHP shows **"Error
establishing a database connection"** even though phpMyAdmin (which names the socket explicitly) works.
Fix: `render_fpm_pool` now emits `php_admin_value[{mysqli,pdo_mysql,mysql}.default_socket] = <db_socket>`,
where `db_socket()` = live `SHOW VARIABLES LIKE 'socket'` → first existing socket file → platform default
(`db_default_socket`: `/tmp/mysql.sock` on macOS, `/run/mysqld/mysqld.sock` on Linux). `fpm_start` also
re-renders a pool conf that predates the pin (heals old sites on next start). `pma_socket` is now an alias
of `db_socket`. On macOS brew's PHP default socket already matches brew MariaDB, so this is a harmless
belt-and-suspenders pin — just confirm brew sites still connect.

---

## L8. Cloudflare tunnel ("Share publicly") on Linux  *(Linux: linux-v1.0.32)*

Was missing entirely on Linux; now at parity with Windows/macOS.
- **Shared engine:** refactored `cmd_tunnel install` + `tunnel_start` to call a new `cloudflared_install`
  hook (default = `brew install cloudflared`), and `tunnel_start` now **auto-installs on first share**
  (was `die "not installed"`). **macOS benefit:** the first "Share publicly" now auto-installs cloudflared
  via brew instead of erroring — verify.
- **Linux:** `cloudflared_bin` → `$BH_HOME/bin/cloudflared` (USER-owned, since `tunnel` isn't a privileged
  verb → GUI runs it without pkexec, so install must be sudo-free); `cloudflared_install` downloads
  Cloudflare's official `cloudflared-linux-<arch>` static binary to there (verified: 38MB, runs).
- **Linux GUI:** per-site kebab menu gets **"Share publicly (Cloudflare)"** → `site_share` runs
  `tunnel start` async (spinner while cloudflared connects) then a **share sheet** (live dot + URL +
  copy + open + Stop sharing). A **SHARED** pill shows on rows with a live tunnel; the sheet reopens via
  "Sharing publicly — manage…". Mirrors Windows `SiteListControl` Share_Click/ShowShareDialog.

---

## 8. ✅ CHECKED (macOS v1.7.6 — unaffected/already covered) — win-v1.0.32 mailpit env/pipes, machine-store CA trust, cert-change nginx restart

Windows fixes; check the Mac/Linux equivalents:
- **Mailpit died/blocked when launched from the GUI (Windows).** Two causes: (a) stdout/stderr were
  redirected to pipes nobody read → mailpit BLOCKS once the ~4KB buffer fills (looked "installed but
  not running"); (b) the tray App's stripped env (empty Path/SystemRoot) kills Go binaries — the Go
  runtime needs SystemRoot. Fixed in `MailpitServer.Start` (no pipe redirect + env rebuild like
  PhpCgi). **macOS/Linux unaffected** (brew services / systemd units own the env + logging).
- **mkcert CA now installed into the MACHINE trust store too** (elevate `mkcert-install` runs
  `certutil -addstore Root` after `mkcert -install`), and `EnsureMkcertCa` verifies the CA is
  actually IN the stores by thumbprint (a rootCA.pem existing on disk ≠ trusted). Why: HTTPS-scanning
  AVs (ESET etc.) validate against the machine store; user-store-only trust = every local site shows
  ERR_CERT_AUTHORITY_INVALID behind such scanners. **Mac check:** `mkcert -install` on macOS writes
  the system keychain (machine-wide) already — likely fine, just confirm.
- **`Secure` now does a full nginx stop+start (not reload) after cert changes** — old workers keep
  serving the PREVIOUS certs on kept-alive connections after a reload, so re-issued certs weren't
  actually served for hours. Also `Secure` re-renders **proxy** vhosts with the proxy renderer
  (mailpit) instead of a broken php vhost — same bug class as L6's shared-engine fix.
  **Mac/Linux check:** the shared engine's `cmd_secure` → `maybe_reload_nginx` also only RELOADS —
  the stale-worker window exists there too (mostly harmless without an intercepting AV, but consider
  restart-on-secure for parity).

---

## 9. ✅ DONE (macOS v1.7.6) — Per-site SSL Install / Reinstall / Remove (win-v1.0.34)

Every site row (Dashboard site list + Sites tab — shared `SiteListControl`) now has, in its "..." menu:
- **Install SSL (HTTPS)** — enabled when the site is http-only (existing `secure`).
- **Reinstall SSL (fresh certificate)** — enabled when secured: deletes the old cert + key and issues a
  completely fresh one (new key + serial) + full nginx restart. THE one-click remedy when a site's
  HTTPS shows untrusted (AV/OS trust hiccups) — previously unfixable from the GUI.
- **Remove SSL** — confirm dialog, deletes cert + key, re-renders the vhost back to http-only.

Engine: new `Unsecure(domain)` + `Resecure(domain)` + factored `RerenderVhostAndRestart` (proxy-aware
re-render + full nginx stop/start). CLI verbs: `bhserve unsecure <domain>` / `bhserve resecure <domain>`.
Also fixed: site name derivation was `domain.Split('.')[0]`, which broke MULTI-LABEL sites
(api.amarmedi.test → "api" → api.conf not found → vhost re-render silently skipped on secure) — now
strips the ".<tld>" suffix. **Check the Mac/Linux engines for the same multi-label bug** (the shared
engine's cmd_secure uses `name="${domain%.*}"; name="${name%%.*}"` — same class of bug).

**Mac TODO:** add the three menu items to the Websites panel row menu; engine verbs `unsecure`/`resecure`
in the shared `engine/bhserve` (delete certs + re-render vhost + restart; reuse cmd_secure's proxy-aware
branch). **Linux TODO:** same three items in `_site_menu` (pages.py) + the shared-engine verbs.

⚠️ Ops lesson from the incident that motivated this: NEVER bulk-rewrite many cert files in seconds
(mass-rewrite of *.pem looks ransomware-like to protection layers, which silently RESTORE the old
files — bulk-re-issued certs kept "reverting" to June copies). Per-site product pacing (one secure at a
time, seconds apart) is never rolled back. The GUI Reinstall-SSL is inherently per-site = safe.

---

## 9b. ✅ DONE (macOS v1.7.6) — Per-site SSL Install/Reinstall/Remove — Linux GUI done (linux-v1.0.35+); macOS GUI shipped
> Today's other Linux-only work needs NO Mac parity: the responsive-dashboard 4→2→1 card reflow was a
> GTK measure/allocate fix (WinUI star-columns + SwiftUI stacks reflow natively), and the `.deb`
> install-command fix (`dpkg -i` vs `apt install ./file.deb`) is Debian-packaging-specific.

**Shared engine (macOS gets these FREE — verify):** `engine/bhserve` now has `cmd_unsecure` +
`cmd_resecure` (dispatched as `bhserve unsecure|resecure <domain>`) + a factored `_rerender_site_vhost`
(proxy/node/python/php aware) used by secure AND unsecure. **Multi-label bug FIXED in the shared engine:**
`cmd_secure` derived the site name as `${domain%.*}` then `${name%%.*}` (first label) → a multi-label site
like `api.amarmedi.test` resolved to `api`, its `api.amarmedi.conf` was never found, and the re-render
silently no-op'd. Now strips the `.$tld` suffix → `api.amarmedi`. This is the same bug I fixed in the
Windows C# `Secure` (`domain.Split('.')[0]`) — macOS inherits the shell fix automatically.

**✅ REAL FIX (linux-v1.0.40):** the actual cause was NOT the async race (that was hardening) — `engine.py` `_PRIVILEGED` listed `secure` but not `unsecure`/`resecure`, so removal ran UNPRIVILEGED (no pkexec prompt) and couldn't restart nginx. Added both to `_PRIVILEGED`. Benjamin diagnosed it from "install prompts for a password, remove doesn't"; my WSL tests missed it (passwordless sudo masks the privilege gap). **Mac already runs its SSL apply via a privileged restart, so it was never hit.**

**✅ RESOLVED (linux-v1.0.39) — root cause = async `nginx -s stop` race; Mac already immune.**
Diagnosed on the real WSL2 box (not theory). The cause was NOT reload-vs-restart (linux-v1.0.36 already
switched `_rerender_site_vhost` to a full `nginx_stop; nginx_start`) — it was that **`nginx -s stop` is
ASYNC**: the master can keep :443 bound for a moment after it returns, so the immediate `nginx_start`
either no-ops (its `nginx_running` guard still sees the dying master) or fails to bind (EADDRINUSE).
`restart all` "worked" only because `cmd_restart` does `cmd_stop; sleep 2; cmd_start` — that 2s gap lets
the master fully exit. Also: the user's earlier "still broken" test was on a PRE-1.0.36 build (the in-app
updater itself was broken by the apt-2.9 `apt install ./file.deb` bug until 1.0.38, so their install was
stuck old). **Fix:** new shared `nginx_restart()` = stop, WAIT until the master is truly gone (`pgrep`
by config path, ~3s grace then force-kill), then start; `_rerender_site_vhost` + the Linux post-upgrade
restart call it. **Verified:** 5-round secure/unsecure stress (nginx stayed up, ssl toggled every round)
+ wire-level `openssl` SAN check (SNI=myapp.test served `DNS:myapp.test` before unsecure, `DNS:app83.test`
after = HTTPS gone, no restart-all). **Mac:** `nginx_restart` has a privilege guard — when the verb runs
UNPRIVILEGED (the Mac path) and can't sudo, it skips the wait/kill and just does the old fast stop→start,
so the Mac's own privileged `control("restart","nginx")` (already shipped in v1.7.6) still does the real
work with no added delay. So Mac is unaffected + already correct.

**Linux GUI (done):** site-row `_site_menu` (pages.py) now shows **Install SSL (HTTPS)** when http-only,
and **Reinstall SSL (fresh certificate)** + **Remove SSL** (confirm) when secured — wired to the new verbs.

**macOS TODO:** add the same three items to the Websites-panel row menu (Reinstall → `bhserve resecure`,
Remove → `bhserve unsecure`) — the engine verbs already exist. Also confirm the multi-label fix (a Mac
site like `api.foo.test` now re-renders correctly on secure).

---

## ionCube on Windows — FINAL (win-v1.0.58). ✅ macOS checked-unaffected (own fixes were v1.7.7/v1.7.8). ⚠️ Earlier 1.0.44–1.0.57 entries were WRONG and are removed

**Correction:** this file previously carried entries (win-v1.0.47/48/49/50) claiming the after-reboot
ionCube failure was *temporal* — "cold php-cgi can't resolve the loader's VC-runtime dependency (err
126); a warm respawn loads it". That analysis was wrong, contaminated by the dev environment: the dev
shell ran inside an MSIX-packaged app whose AppData writes are virtualized, so the ionCube loader DLLs
existed only in that package's private store. Dev-spawned php saw the DLLs (tests "passed"); the app /
Task Scheduler / the real user never had the file at all. The "boot-vs-warm A/B proof" was actually
comparing dev-context spawns vs real-context spawns.

**The one real root cause:** `php.ini` referenced an ionCube loader DLL **file that did not exist on
the real filesystem**. Respawning PHP can never fix a missing file — which is why every retry/delay/
console/environment scheme across 1.0.44–1.0.57 failed.

**Fix shipped in win-v1.0.58:**
- `PhpCgi.MissingIonCubeDll(version)` — parse the ini's `zend_extension=…ioncube…` path; report when
  the FILE is absent.
- `Engine.ReinstallIonCubeIfDllMissing` — missing file → re-download + re-extract the loader bundle +
  rewrite the ini (also purges a stale/partially-extracted loader-bundle cache before giving up).
  Called first by `EnableIonCube` (app launch + window-open auto-check) and by the boot heal loop;
  only then verify workers / respawn. Covers real-user cases too: AV-quarantined or deleted loader
  DLLs, interrupted installs.
- Removed the Scheduled-Task restart machinery (BHServeIonRestart) and the dashboard "Enable ionCube"
  button — healing is fully automatic and silent.
- `PhpHealUntilHealthy` remains as a plain verify-and-respawn safety net after `Start("all")` (no-ops
  once healthy).

**Still true from that era (kept):** `PhpCgi.Stop()` used to wedge reading `Process.MainModule.FileName`
across ~78 churning php-cgi processes at cold boot; it now time-bounds each read (400ms) and caps the
orphan scan (3s). **Mac note:** if the Mac stop/restart path ever inspects many processes' exe paths,
bound those reads the same way.

**macOS actions:**
1. Add the same self-heal — before verifying/restarting php over ionCube, check the `zend_extension`
   path in the loaded ini actually EXISTS on disk; if not, re-run the ionCube install (download + ini
   rewrite) instead of restarting php.
2. Nothing else — the temporal/cold-boot theory is retracted, so there is no "warm-up retry" behavior
   to port.

## win-v1.0.59 — ✅ macOS NOT affected (checked v1.7.11) — OPcache JIT disabled (php-cgi workers crashed under real apps)

`opcache.jit = tracing` (BHServe's own php.ini tuning) crashed PHP 8.4 php-cgi workers with
`0xc0000005` mid-request under a Filament/Livewire admin panel → intermittent 502s on that site only.
It only ever ran on versions WITHOUT ionCube (the loader force-disables JIT), which is why
ionCube-configured versions never crashed. Verified: JIT off → 0 crashes under a 40-request hammer
(was ~10/hour). New defaults in `PhpCgi.Limits`: `opcache.jit = disable`, `opcache.jit_buffer_size = 0`
— OPcache itself (the real perf win) stays on.

**macOS action:** check whether the Mac engine's php.ini/FPM tuning enables `opcache.jit`; if it does,
disable it the same way (keep OPcache). JIT's web-app gain is minor and worker crashes surface as
random 502s that look like an app bug.

## win-v1.0.60 — ✅ macOS NOT affected (checked v1.7.11) — PHP CA bundle (curl error 60 on all PHP HTTPS calls)

Windows PHP ships with NO CA bundle, so every PHP curl/openssl HTTPS call that verifies certificates
failed with "unable to get local issuer certificate" (curl error 60) — surfaced as the WHMCS
"LICENSING ERROR" page (its license phone-home), and would equally break payment gateways / any API
SDK. Laragon + XAMPP ship a cacert.pem; now BHServe does too: `EnsureCaBundle` downloads the Mozilla
bundle (curl.se/ca/cacert.pem, sanity-checked) to `bin\cacert.pem` once, and the php.ini tuner wires
`curl.cainfo` + `openssl.cafile` to it for every version. Offline-safe (retries on later spawns;
never points ini at a missing file).

**macOS action:** brew PHP normally gets a CA bundle via brew's openssl/ca-certificates — VERIFY with
`php -r 'var_dump(ini_get("openssl.cafile"), ini_get("curl.cainfo"));'` + a live
`curl_exec` to an https URL. **Linux note (done differently):** distro PHP uses the system
ca-certificates store natively — fine; but the static-php fallback builds may lack a default CA path —
worth the same live-probe check there (would need the same ini wiring to /etc/ssl/certs/ca-certificates.crt).

## win-v1.0.60 (part 2) — ✅ DONE on macOS (v1.7.11) — pin PHP sessions/uploads/temp to a writable BHServe dir

A WHMCS copied from a cPanel server showed "PHP session storage is not writeable": the site's
`.user.ini` carried `session.save_path=/tmp` (Linux path), and worse, with save_path unset PHP falls
back to the worker's TEMP env — which can be missing in service-context workers (GetTempPath then
returns C:\Windows, not user-writable). EnsureLimits now pins `session.save_path` (tmp\php-sessions),
`upload_tmp_dir` and `sys_temp_dir` to BHServe's tmp in every php.ini. Site-level fix for imports:
comment out `session.save_path` in the copied `.user.ini` (it overrides php.ini per-site).

**macOS action:** the Mac engine's FPM pools — verify session.save_path/upload_tmp_dir point at a
BHServe-writable dir (brew PHP defaults may rely on /var/tmp — usually fine on mac, but pinning to
~/.bhserve/tmp is the same robustness win, and imported-site `.user.ini` Linux paths can bite there
too, e.g. /tmp exists but per-site paths like /var/cpanel/... don't).

## win-v1.0.61 — ✅ FIXED on macOS too (v1.7.11) — Apache-backed site add never reloaded Apache

Adding a site with the Apache backend called `Apache.Start()`, which no-ops when httpd is already
running — so the FIRST Apache site worked (it started Apache) but every LATER one was never loaded:
its requests fell through to Apache's first loaded vhost (another site — e.g. a WHMCS that then
redirected to its own domain). Site-delete and server-switch already reloaded; only add forgot.
Fix: after rendering the vhost, `Apache.Running() ? Reload() : Start()`. Verified E2E: second
Apache site (php 7.4) serves correct PHP immediately after add, existing sites untouched.

**macOS action:** check the Mac engine's site-add path for the same pattern — if the Apache (or any
secondary backend) start step is a no-op when already running, the new vhost needs an explicit
reload in site-add, not just in delete/switch.

> ✅ **win-v1.0.64 (Apache backend 500 on a PHP startup warning) — CHECKED, macOS NOT affected.**
> Windows Apache runs php-cgi in **CGI mode** (mod_actions), where a PHP startup warning prints before
> the HTTP headers → "malformed header" → 500 (seen on PHP 8.5, whose Windows build ships no OPcache
> DLL). macOS serves PHP via **php-fpm** (never CGI), so a worker-startup warning is pool-startup noise
> that never enters a response — same reason it never broke on nginx/FastCGI. Windows fix (EnsureLimits):
> `display_startup_errors=Off`, only enable opcache when the DLL exists, and apply every php.ini
> directive to ALL occurrences (php.ini can define one twice; PHP honors the last). **No mac action** —
> brew PHP always ships opcache and runs under FPM. (Linux likewise uses FPM + always-present opcache.)

## ✅ FIXED on macOS (2026-10-09, after v1.7.19) — Apache backend needs a catch-all default vhost (Windows fixed in win-v1.0.65)
> **Mac verdict:** reproduced live — `curl -H "Host: some-other-site.test" 127.0.0.1:8080` returned ANOTHER site (Aponjon Care, 200). Shared `render_apache_main` now emits a catch-all `<VirtualHost 127.0.0.1:$APACHE_PORT>` (ServerName `bhserve-default.invalid`, empty docroot under the global deny → plain 403 "No site is served here") BEFORE `IncludeOptional sites/*.conf`. It is regenerated on every apache start, so existing installs pick it up automatically. Verified: unknown Host → 403, aponjoncare still 200 direct + via nginx https, `httpd -t` Syntax OK. Linux already had the same catch-all in its own `render_apache_main`.
On Windows, switching a site apache→nginx briefly flashed ANOTHER site's content: Apache serves its
FIRST-listed vhost for an unmatched Host, and during the switch the site's vhost is momentarily gone
while a lingering nginx worker still proxies to Apache. Windows fix: a catch-all default `<VirtualHost>`
emitted FIRST in the Apache config → unmatched Host gets a clean "switching servers" 403, never another
site. **Mac/Linux check:** the shared engine's Apache config (macOS Homebrew httpd + Linux apache2) has
the same "first vhost = default" behavior — if it has no catch-all/default vhost, the same brief
cross-site flash can happen on a server switch. Consider adding a default-deny vhost to the shared
`render_apache_main`/config (nginx already has `default_server` on all platforms, so only Apache needs
it). Low severity (≈1s transient on an admin action), but it's a real cross-site content flash.

## ✅ N/A on macOS (checked 2026-10-09) — "Start at login" toggle may prompt for password TWICE (Linux fixed linux-v1.0.46)
> **Mac verdict:** cannot happen — the Mac toggle runs `loginitem enable|disable` UNPRIVILEGED (per-user LaunchAgent + `launchctl bootstrap gui/$uid`), so there is no password prompt to be pending while a refresh rewrites the binding (see verdict (1) below).
On Linux the autostart toggle prompted for the polkit password twice on a single ENABLE click: the
periodic api-refresh calls `switch.set_active(loginitem_state)` while the `loginitem enable` is still
waiting at the auth prompt (so the state is still false) → the switch flips back OFF → re-fires the
change handler → runs the opposite `loginitem disable` = a 2nd prompt. Fix = a `_syncing` guard around
the programmatic `set_active` so the handler ignores the app's own refresh updates (only real user
clicks run the verb). **macOS check:** if the Mac "Start at login" toggle (SwiftUI) re-fires its action
when the app's state-refresh writes the binding during a pending `osascript … administrator` prompt, it
has the same double-prompt — guard the programmatic update the same way (or drive the verb from the
user gesture only, not the bound state). Windows uses a checkbox that doesn't have this refresh race.

## ✅ macOS already has it (checked 2026-10-09) — install progress dialog (Linux linux-v1.0.46, Windows already has it)
> **Mac verdict:** `installService` shows the busy note while brew runs, then an `ActionResult` sheet ("<svc> installed" / "Couldn't install <svc>" + the engine steps) — same role as the Windows/Linux dialog.
Linux GUI installs now show a modal progress dialog (animated bar + "✓ installed"/"✗ failed" + Close)
instead of a tiny spinner + 3s toast — matching the Windows install alert. If the macOS install feedback
is also just a spinner/toast, consider the same dialog for parity (apt/brew installs are slow enough
that users need a clear "working… / done / failed").

## ✅ macOS verdicts for the four checks below (checked in v1.7.16, 2026-07-29)
> **(1) loginitem context — CORRECT on Mac:** the toggle runs **unprivileged** (`AppState` →
> `runUser(["loginitem", enable|disable])`; engine uses `~/Library/LaunchAgents` + `launchctl
> bootstrap gui/$uid` — a per-user op, no osascript-admin). Login behavior matches the intended
> model: menu-bar appears without a window (background launch never shows the dashboard); services
> auto-start passwordless only once the sudoers helper is installed (documented design).
> **(2) probe stability — STABLE:** two consecutive `api` runs diff clean (no timestamped versions;
> Mac's brew binary matches the `*httpd*` `-v` special-case).
> **(3) linux-v1.0.50 OLS items — N/A on Mac** (no OLS backend; noted for if/when it's ported:
> every `_ols_apply` caller must run privileged).
> **(4) empty document-root guard — VERIFIED on Mac:** `vhost_root_check` is live in the shared
> `render_site_vhost`; tested add → php-switch → server-switch(apache) → server-switch(nginx) on a
> real site: root identical + non-empty at every step.
> *(win-v1.0.69 max_input_vars: already marked covered — shared `render_fpm_pool` emits
> `php_admin_value[max_input_vars]=10000`; nothing to do.)*

## ✅ (verdict 1, v1.7.16) "Start at login" toggle: is the privileged/user context right? (Linux bug fixed linux-v1.0.48)
On Linux the login toggle ran `loginitem enable` PRIVILEGED (pkexec/root), but `systemctl --user
enable` must run as the DESKTOP USER — as root it enabled the unit for root, so the api's
`systemctl --user is-enabled` (as the user) still reported disabled → the toggle prompted for a password
AND snapped back off. Fix = run loginitem UNPRIVILEGED (removed from the app's _PRIVILEGED set). **macOS
check:** the Mac "Start at login" uses a LaunchAgent (`~/Library/LaunchAgents`) + `launchctl` — that's a
per-user operation that should NOT need `osascript … administrator`. If the Mac runs loginitem
privileged, it has the same class of bug (needless password + wrong context). Verify it runs as the user
and the toggle reflects state after enable.

## ✅ macOS unaffected (verified v1.7.16, verdict (2) below) — Also fixed on Linux (linux-v1.0.48)
- **Services page flashing + garbage web-server versions:** `probe_version` special-cased `*httpd*`→`-v`
  but Debian's binary is `/usr/sbin/apache2` → fell to `apache2 --version` = a TIMESTAMPED `[core:warn]`
  line that changed every refresh → the list rebuilt every 4s. macOS uses brew `httpd` (matches
  `*httpd*`), so probably fine — but if the Mac Services list ever flickers, check that every service's
  probed `version` is STABLE across refreshes (a value that changes each probe forces a full rebuild).
- **Apache never started on Linux** (render_apache_main wrote brew `/opt/httpd` paths Debian rejects) —
  Linux-specific; macOS uses the brew config as-is.

## ✅ (verdict 3, v1.7.16 — N/A, no OLS on Mac) linux-v1.0.50 — check the Mac for BOTH bugs (2026-07-23)
- **⚠️ SUPERSEDES the 1.0.48 loginitem note above.** Unprivileged `systemctl --user` start-at-login was
  a dead end: the services themselves need root (:80/:443, systemctl), so the user unit just hit an
  invisible password prompt at login and started NOTHING. Linux now uses the launchd-daemon model macOS
  presumably already has: a SYSTEM unit (`/etc/systemd/system/bhserve.service`, WantedBy=multi-user)
  runs `start all` as root at boot with `Environment=BHSERVE_OWNER_UID=<uid>` (the engine's elevation
  block falls back to it when PKEXEC_UID/SUDO_UID are absent, so workers/sockets still drop to the
  desktop user — NOT root), plus a per-user autostart .desktop launching `bhserve-gui --background`
  (start-hidden-to-tray; the app holds itself alive while no window is visible). **Mac check:** does the
  macOS login item actually START the services at login without a prompt (daemon does root work), and
  does the menu-bar icon appear at login without opening the main window?
- **Existing-site switch to OLS hung the GUI + never applied** (new OLS sites worked): `site server` ran
  UNPRIVILEGED, but `_ols_apply` needs root (`$SUDO cp` into lsws conf + `systemctl restart lsws`, no
  NOPASSWD rule) → blocked on an invisible prompt. Fixes: `site server` is now a privileged GUI verb
  (like site add/rm); GUI-context `$SUDO` is `sudo -n` (fail-fast, can never hang the app); `site php` /
  `site subdomain` on an OLS-backed site run privileged too (their OLS resync also needs root).
  **Mac check:** if/when macOS gets the OLS backend, every verb that reaches the OLS config/reload must
  run through the privileged path — grep for `_ols_apply` callers and check each caller's elevation.
- **OLS listener map dropped subdomain aliases** (`awk print $2` took only the canonical server_name) →
  a subdomain's Host reached OLS unmapped → wrong site served. Now maps ALL server_name entries,
  comma-joined. Engine-shared risk if the Mac ever generates OLS maps from nginx vhosts the same way.

## ✅ (verdict 4, v1.7.16 — verified) win-v1.0.68 + linux-v1.0.52 — empty document-root corruption (2026-07-23)
Real Windows outage (elephanducky.test): a php/server switch flurry left `root ;` in the nginx vhost →
**fatal nginx config error → nginx down for EVERY site** ("invalid number of arguments in \"root\"
directive"). Worse, the corruption is self-perpetuating: every switch re-parses root from the conf,
gets "", and re-renders `root ;` forever. Fix in BOTH engines: **never render an empty root** — self-heal
to `<sites_root>/<name>` when that folder exists (warn), else refuse the action with a clear message.
- Windows C#: guard in `Engine.RenderSite` (Engine.cs).
- Shared bash: new `vhost_root_check()` helper + used by the shared `render_site_vhost` **AND the Linux
  override of it** (⚠️ the first fix silently didn't run on Linux because platform-linux.sh REPLACES
  render_site_vhost for the OLS backend — any platform that overrides render_site_vhost must call the
  helper itself). **macOS uses the shared render_site_vhost → gets the guard automatically at its next
  release; please sanity-check a php-switch + server-switch still renders correctly on the Mac.**

## ✅ win-v1.0.69 — php.ini max_input_vars=10000 (2026-07-28) — macOS ALREADY COVERED, no action
Windows php.ini writer (PhpCgi.EnsureLimits) never set `max_input_vars`, so PHP's default 1000
truncated big POSTs → phpMyAdmin's export/import page on a many-table DB (Blesta ~418 tables >1000
form fields) died with "Internal error: TypeError". Added `("max_input_vars","10000")` to the Limits
array — applied to EVERY installed PHP version's php.ini on each start (install/activation).
**This was a WINDOWS-ONLY gap. VERIFIED (2026-07-28): the SHARED `render_fpm_pool` (engine/bhserve:1011)
already emits `php_admin_value[max_input_vars] = 10000` in every pool, and BOTH Linux and macOS use it
(Linux `fpm_start` runs php-fpm with `-y $BH_HOME/php/php-<v>.conf`; neither overrides render_fpm_pool).
`php_admin_value` is authoritative over php.ini for the web SAPI phpMyAdmin uses. So Linux + macOS are
ALREADY protected — nothing to change on the Mac. (Windows differs only because it has its own C#
php.ini writer instead of the shared FPM-pool renderer.)**

## win-v1.0.70 + linux-v1.0.53 — quote the nginx document root (2026-07-28) — ✅ macOS VERIFIED (2026-07-30, no code change needed)
> **Sanity-check done on macOS as requested — 7/7 pass.** `vhost_root_read()` + `valid_site_root()` +
> all 3 quoted `root "$root";` templates are present in the shared engine and macOS picks them up with
> zero platform work. Live test with a genuinely spaced root
> (`~/BHServe/www/My Spaced Site`): (1) renders **quoted**; (2) `nginx -t` **valid**; (3) round-trip
> through `site php` → `site server apache` → `site server nginx` keeps the **full path** (no `/…/My`
> truncation, and the apache-front variant keeps its trailing comment); (4) the api reports the whole
> path intact; (5) the site **actually serves** from the spaced root (PHP executed); (6) all 4
> injection payloads (`;` `"` `$` `{}`) **refused** by `valid_site_root`; (7) existing sites
> unaffected (fossbilling.test still 200 after cleanup). Nothing to fix on the Mac side.
A document root containing a SPACE rendered as a bare `root /srv/My Site;` → nginx `invalid number of
arguments in "root" directive` → **nginx refuses to start = every site down** (same outage class as
win-v1.0.68). And the readers (`awk '{print $2}'`) silently TRUNCATED such a root to `/srv/My`, which
then got re-rendered on the next `site php`/`secure` — and at one call site that truncated value feeds
`rm -rf` under `site rm --purge`. Pre-existing bug; a folder-picker PR (community #5/#6) made it likely.
Fixed in the SHARED engine (so **macOS gets it automatically — please sanity-check one site render**):
- **Writers quoted:** `root "$root";` in all 3 nginx templates (php vhost, apache-front, OLS-front) +
  both Windows C# templates. (Apache's `DocumentRoot "$root"` was already quoted — that was the model.)
- **New `vhost_root_read()`** (bash) / **`VhostRoot()`** (C#) replaces all 11 bash + 2 C# readers.
  Accepts BOTH the new quoted form AND the LEGACY unquoted form still on disk in every existing
  install (verified), plus an optional trailing comment.
- **New `valid_site_root()`** (bash) / **`ValidateSiteRoot()`** (C#) on `site add` + `site root`:
  rejects `;` `"` `{` `}` `$` `\` and newlines (config injection / fatal-error chars). **Spaces are
  ALLOWED** — that's the point. ⚠️ the C# validator deliberately does NOT reject `\` (Windows paths).
WSL-verified 17/17: spaced root renders quoted, nginx valid + site SERVES, round-trip re-render keeps
the full path, api reports it intact, legacy unquoted vhosts still parse, all 5 injection payloads
refused, nginx never corrupted. C# builds clean.

## ⚙️ CI now gates every push + PR (added 2026-08-05) — heads-up for the macOS side
`.github/workflows/build-check.yml` runs on every push to `master` and every pull request:
**macOS `swift build`** (on GitHub's `macos-latest` runner) · **Windows `dotnet build BHServe.sln`** ·
**Linux** `compileall` + `ruff --select F821,F822` (undefined names — the class `py_compile` can't
see, because it only fails at runtime) + `bash -n` over `engine/bhserve` and every shipped `.sh`.
Jobs are per-platform, so a Linux-only change is never blocked by a Windows job.
**What this means for you:** a Swift compile error now turns the repo red immediately instead of
sitting unnoticed until a release — and the same protection covers community PRs *before* either of
us reviews them. Rule set is deliberately NARROW (correctness, not style) so it never fails a PR over
formatting. Verified by injecting the two real bugs from community PR #5/#6 and confirming red →
revert → green (`AppState.swift:618 error: expected type after 'is'`; `window.py:441 F821 Undefined
name 'name'`), with Windows staying green throughout.

## Windows-only user reports (2026-08-20) — ✅ macOS checked 2026-10-09: VC++/shutdown N/A; "stop all" coverage gap WAS real → fixed
Two things a Windows user hit that the Mac/Linux builds don't have:
1. **Missing Microsoft Visual C++ runtime → PHP cannot start at all.** php.net's Windows builds link
   `vcruntime140.dll`; a clean Windows never had it, so php-cgi.exe dies in the OS loader with a modal
   "The code execution cannot proceed because VCRUNTIME140.dll was not found" — once per spawn attempt
   (so the heal loop makes it a dialog storm) while every site 502s. Fixed Windows-side: detect it,
   auto-install Microsoft's official redistributable at PHP-install time, refuse to spawn php-cgi when
   it's absent (kills the dialog storm), a GUI dialog with the actual download link if it goes missing
   later, `bhserve install vcredist`, and a `doctor` check. **Nothing to do on macOS** — Homebrew PHP
   has no such external runtime dependency.
2. **php-cgi blocked Windows shutdown/restart.** Nothing stopped the services on session end, so
   Windows showed "this app is preventing you from shutting down" naming php-cgi.exe and OK did
   nothing (nobody had asked the processes to exit) — the user had to force the shutdown. Fixed with
   `SystemEvents.SessionEnding` → stop PHP first, then `Stop("all")`. **macOS/Linux are already fine**
   because launchd/systemd signal services at session end. If the Mac ever spawns long-lived children
   OUTSIDE launchd's supervision, it would need the same treatment.

### win-v1.0.72 follow-up (2026-08-21) — the shutdown fix had to cover EVERY process, and be FAST
1.0.71 only stopped PHP at session end, so users then hit the same "preventing shutdown" screen for
**nginx.exe**. Two lessons that would apply to any platform doing this:
- **Coverage:** `Stop("all")` never touched **node apps, python apps or Cloudflare tunnels** — all
  long-lived processes that block shutdown just like php-cgi. Fixed in `Engine.Stop("all")` too, so
  `bhserve stop all` finally means *all*. (Worth checking the Mac's stop-all covers node/py/tunnels.)
- **Speed:** MEASURED — a graceful `stop all` on a busy stack (13 nginx + 91 php-cgi) takes **16.1s**,
  but Windows shows the blocking screen after ~5s, so the "fix" would have become the blocker. The
  session-end path now stops only the DATABASES gracefully (bounded 3s — the sole data-at-risk piece)
  and kills the rest by matching the executable path against BHServe's own folders (which also sweeps
  orphans from earlier crashes). **Measured 2.7s for 97 processes.**

### win-v1.0.73 (2026-08-21) — the last of the shutdown story: don't race your own kill
1.0.72 stopped the shutdown BLOCK (Windows now shuts down immediately), but a cosmetic
"php-cgi.exe — This application was unable to start correctly" box still appeared. Cause: the sweep
kills the workers, the **ionCube heal loop** then sees php "not running" and **respawns one**, and
that fresh worker tries to initialise against a system already tearing down. Fixes: (a) a one-way
`ShutdownGuard.IsShuttingDown` flag checked in `PhpCgi.SpawnOnce`, so nothing can respawn once the
session is ending; (b) children inherit the creator's error mode, so we now wrap the spawn in
`SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOGPFAULTERRORBOX|SEM_NOOPENFILEERRORBOX)` and restore ours
immediately — a background worker that fails to load logs it instead of blocking the user behind a
modal (this also would have muted the VCRUNTIME140 dialog storm). **Reusable anywhere a supervisor
kills its own children: if you have a health/heal loop, disarm it BEFORE you start killing, or it
will faithfully undo your shutdown.** macOS: launchd owns the lifecycle, so no equivalent —
but if the Mac ever gains a self-heal respawn loop, it needs the same disarm-on-quit flag.

---

## linux-v1.0.54 — shared-engine changes that land on macOS too (2026-09-09) — ✅ macOS VERIFIED 2026-10-09 (see verdicts at the end of this section)

PR #5 (@plusemon, merged 2026-08-05) touched `engine/bhserve`, so **macOS inherits all of this
whether or not the Linux build ships**. A pre-release audit found real defects in it; the fixes are
in the same shared file. Please sanity-check on a Mac.

**1. `nginx_reload` no longer restarts onto a broken config (the important one).**
PR #5 added a restart fallback: `nginx_restart >/dev/null 2>&1 && ok "nginx restarted" || warn …`.
That is actively dangerous, and macOS was fully exposed:
- `nginx -s reload` parses the whole config **before** signalling, so a bad vhost fails there while
  the running master keeps serving its last-good config. The fallback then ran `nginx_restart`,
  which **stops nginx first** and lets `nginx_start` hit the same bad config and call `die` — so a
  single broken vhost took **every site on the machine offline**, with all output swallowed by the
  `>/dev/null 2>&1`. This is the 1.0.68 empty-`root` outage class all over again.
- `nginx_restart` can never return non-zero (`nginx_start` returns 0 via its "already running"
  guard; the only other exit is `die`), so `&& ok "nginx restarted"` printed **success even when
  nothing restarted** — including on the macOS GUI's unprivileged path.
- That same unprivileged path reached `nginx_stop`, whose **unconditional** `rm -f nginx.pid`
  deleted the pid file even though the stop had failed → `nginx_running` reports "stopped" forever
  while a root-owned master still holds :80/:443.

Fixed by a shared `_nginx_reload_core` (Linux's override now calls it too, so the guards can't
drift): syntax-check before considering a restart, never restart when we cannot elevate, run the
restart in a **subshell** so `die` can't kill the caller's verb, and judge success by
`nginx_running` rather than an exit code. `nginx_stop` now only drops the pid file once the master
is actually gone. Verified with a stubbed harness across 5 failure modes — **baseline 5/13
assertions, fixed 13/13**.

**2. The `[ -t 1 ]` gate is gone from the shared `maybe_reload_nginx`** (PR #5 removed it; Linux was
unaffected because it has its own override, macOS was not). The old comment said the macOS GUI
"issues its own privileged restart", so it deliberately skipped the reload when there was no tty.
Now the reload is always attempted. With the fix above the worst case is a warning — it can no
longer hang or stop anything — but **please confirm on a Mac that a GUI site-add still applies
cleanly and doesn't print a spurious warning**, and that the GUI's own privileged restart still
does the real work.

**3. New `laravel` site type** (`--type laravel`) — document root becomes `<project>/public`, and
the landing page is written there rather than into the project root. macOS gets this for free.
Note the follow-on fix: the project root is now recorded in `$BH_HOME/sites-meta/<name>.root`
whenever it differs from the document root, because `site rm --purge` reads the root back out of
the **vhost** — which for Laravel is `<project>/public`, so it deleted only `public/`, still
dropped the database, and reported success.

**4. `site add --root` now requires an absolute path**, matching what `site root` has always
enforced. A relative path was previously resolved against whatever cwd the engine ran in.

### ✅ macOS verdicts (2026-10-09, on a live Mac — macOS 27.0.1)
- **#1 broken-vhost reload — PASS, live.** Wrote a vhost with an unknown directive into the real
  `~/.bhserve/nginx/sites/`, ran `bhserve reload nginx`: nginx printed the emerg, the engine warned
  "kept the running config", the master PID was unchanged and real sites stayed 200. File removed, clean reload.
- **#2 GUI site-add — WAS noisy for users without password-less control → FIXED.** Simulated (stand-in
  `sudo` that refuses, as in the GUI with no tty): safe (master untouched) but the Add-site result sheet showed
  a raw `sudo: a terminal is required…` line + "run: bhserve restart nginx" — for a restart the app performs
  itself one step later. Fix: the app passes `BHSERVE_NGINX_DEFERRED=1` ONLY on verbs it always follows with
  `control("restart","nginx")` (site add, secure/resecure/unsecure, site server, pma/adminer/mailpit), and
  `maybe_reload_nginx` returns early on it. Verbs without the flag (e.g. `nodesite start`) still warn
  honestly. `_nginx_reload_core` also uses `sudo -n` when there is no tty (never waits on a prompt).
  Re-tested: flagged add = clean; unflagged reload without sudo = honest warning; password-less reload = OK;
  new site 200 after the app's restart.
- **#3 laravel — PASS** (tested for v1.7.17: add / serve / apache switch / php switch / purge).
- **#4 relative `--root` — PASS** ("root must be an absolute path", no vhost created).
- **Win-v1.0.72 "stop all must mean ALL" — the Mac HAD the same gap → FIXED in the shared `stop_all`:** it
  never stopped Cloudflare tunnels, node apps or python apps (a public tunnel stayed up after Stop All). Now
  stops tunnels first, then running node (fe+be) and python apps, each in a subshell so one failure can't
  abort the rest; `brew_svc stop` gets `</dev/null`. Harness-tested with stand-in processes: tunnel / node
  fe+be / python stopped, pid files cleaned, a not-running registered app and an unrelated process untouched.
  **Linux inherits this** (no `stop_all` override in platform-linux.sh).


---

## ✅ WINDOWS-PARITY #13 LANDED (2026-10-12) — `windows/src/BHServe.App/` is now `windows/src/BHServe.Desktop/`

Your Finder/Spotlight "broken BHServe.App.app" is gone after a `git pull` (the stale Spotlight entry
clears on the next index pass). Benjamin confirmed he was seeing the double listing, which is what
prompted it.

**The exe is still `BHServe.App.exe`** — `<AssemblyName>BHServe.App</AssemblyName>` is now pinned in
the csproj, because without it the assembly name defaults to the project file name. `RootNamespace`
stays `BHServe.App`, so none of the 107 files using that namespace changed. Verified: `dotnet build
BHServe.sln` 0 errors, a full `build.ps1` published `BHServe.App.exe` (no `BHServe.Desktop.exe`
anywhere) and Inno Setup compiled cleanly. The rename needed no release of its own (repo layout only, identical
artefact), but it has since shipped in **win-v1.0.75** together with the #11b mariadb-upgrade fix —
and **Benjamin has now upgraded 1.0.74 -> 1.0.75 over an existing install with no issue**. Verified in
the real install dir afterwards: `BHServe.App.exe` v1.0.75.0 present, **no** `BHServe.Desktop.exe`, GUI
running, his stack untouched (php-cgi 117 / nginx 13 / live site 200). That satisfies your "Done when"
#2, so the exe name is proven intact source -> publish -> installer -> installed file -> running
process. Only your #3 is left: confirm Finder shows a plain folder after a `git pull`.

Doc paths updated on our side including the eight `windows/src/BHServe.App/...` references in THIS
file. If you have a local branch, expect a conflict only on those path strings.

> **✅ Mac verified 2026-10-12:** after `git pull`, `windows/src/` shows `BHServe.Desktop` as a plain folder and
> `mdfind 'kMDItemFSName == "BHServe.App*"'` returns nothing — the fake app is gone from Finder and Spotlight.

---

## ✅ FIXED (macOS v1.7.23, 2026-10-12) — SECURITY: the dnsmasq LaunchDaemon ran a USER-WRITABLE binary as root

Flagged by an automated security pass on `engine/bhserve` while I was working in the repo. I verified
it by reading the code rather than forwarding the scanner output, and **it looks real**. It is
entirely in the Darwin path (Linux overrides `cmd_dns` and has zero `launchctl`), so this is yours.

**What the code does** (`dnsmasq_daemon_install`, engine/bhserve:1581):
installs `/Library/LaunchDaemons/com.biswashost.bhserve.dnsmasq.plist` — a **system** daemon, so it
runs as **root** — with `RunAtLoad` + `KeepAlive`, and `ProgramArguments`:

- `$bin` → `$BREW_PREFIX/sbin/dnsmasq` (or `bin/`)
- `-C $BREW_PREFIX/etc/dnsmasq.conf`
- `-7 $BREW_PREFIX/etc/dnsmasq.d,*.conf`

The plist itself is correctly `chown root:wheel` + `chmod 644` — but that protects the *pointer*, not
the *targets*. `$BREW_PREFIX` is Homebrew's prefix (`/opt/homebrew`), which is **owned by the
installing admin user by design** — not having to sudo is Homebrew's whole point.

**Why that matters:** anything already running as that user can overwrite
`/opt/homebrew/sbin/dnsmasq`, or just drop a file into `/opt/homebrew/etc/dnsmasq.d/`, **with no
password prompt** — and launchd then executes it **as root at every boot**. That converts
user-level code execution into persistent root. The persistence is the nastier half: it survives
reboots and there is no visible prompt at any point.

**Reach:** not opt-in any more. `start_all`'s `dns` role calls `cmd_dns` whenever it runs elevated
(engine/bhserve:1944), and per WINDOWS-PARITY #12 v1.7.18 made dnsmasq default-enabled — so this is
on ordinary installs from v1.7.18 onward, not just people who ran a wildcard-DNS verb.

**On the scanner's suggested `UserName=nobody` — don't; it won't work.** dnsmasq must start as root
to bind :53 and drops privileges itself afterwards (`-u`). Setting `UserName` makes launchd start it
as `nobody`, which then can't bind the port. It also wouldn't fix this anyway: the *exec* is still
root, so a tampered binary still gets root.

Two fixes that do work, in order of preference:
1. **Don't use a privileged port at all (cleanest — removes the root daemon entirely).** macOS
   resolver files accept a port: `/etc/resolver/test` can be `nameserver 127.0.0.1` + `port 5353`.
   dnsmasq then binds `127.0.0.1:5353` and can run as a plain **LaunchAgent under the user** — no
   root daemon, no LPE, and nothing to harden. Worth checking whether `/etc/resolver` honours
   `port` on current macOS before committing to it.
2. **Keep root, but point it only at root-owned paths.** Copy the dnsmasq binary and a generated
   config into e.g. `/Library/Application Support/BHServe/` as `root:wheel` (755 / 644) at install
   time and reference only those in `ProgramArguments`; **drop the `-7 …/dnsmasq.d,*.conf` include**,
   since a user-writable drop-in directory reopens the same hole. Add dnsmasq's own `-u nobody` so
   it still drops privileges after binding. Re-copy when brew upgrades dnsmasq.

Not urgent in the sense that it needs an attacker already running as that user — but it is a genuine
privilege-boundary crossing plus boot persistence, it is shipping today, and option 1 would make it
structurally impossible. Your call on timing; flagging rather than fixing because it is macOS-only
code I cannot test from here.


> **✅ Mac fix (v1.7.23) — your option 1, no root daemon at all.** dnsmasq now runs as the LOGIN USER (LaunchAgent
> `~/Library/LaunchAgents/com.biswashost.bhserve.dns.plist`, RunAtLoad+KeepAlive, gui/<uid>) on **127.0.0.1:5300**
> (5353 is mDNS) with a BHServe-owned config `~/.bhserve/dns/bhserve-dns.conf` (`no-resolv`, `.tld` only, loopback
> only — never a usable resolver). `/etc/resolver/<tld>` = `nameserver 127.0.0.1` + `port 5300` (resolver(5) supports
> `port`). Root is used ONCE (`dns_root_part`): write the resolver file, boot out + delete BOTH old root daemons
> (`com.biswashost.bhserve.dnsmasq` and Homebrew's `homebrew.mxcl.dnsmasq`), kill root dnsmasq, and hand Homebrew's
> dnsmasq keg back to the user (`sudo brew services` had chowned sbin + the binary to root, +t). Then it re-runs
> itself as the user (`bh_as_user … dns`). After that, start/stop need NO admin; the app prompts only while
> `dnsNeedsAdmin` (resolver not in the new form, or an old root daemon still present). Linux untouched
> (Darwin-gated; Linux overrides `cmd_dns`). Live-migrated Benjamin's Mac (Homebrew root daemon → user agent):
> resolver OK, 0 root daemons, 0 root-owned keg paths, dnsmasq as `benjamin` on 127.0.0.1:5300, system lookups +
> curl + a Chromium browser load `.test`; user stop (no respawn) / start / kill -9 respawn / idempotent start /
> full admin re-run all verified.
---

## ✅ linux-v1.0.55 shipped (2026-10-12) — carries your #11/#12 shared-engine fixes, + the answer to your Linux question

Built from master, so Linux now ships: `update_one … </dev/null` (the `brew upgrade` stdin-swallow —
Linux's `brew_svc` override uses apt/systemctl so the swallow itself never bit there, but the fix is
harmless and keeps the two in step), `db_wait_ready`, the `probe_version` changes (PHP startup
warnings no longer shown *as* the version; MariaDB 13's full-path line shortened), `stop_all` covering
tunnels/node/python, and the `BHSERVE_NGINX_DEFERRED` opt-in (Linux never sets it → no behaviour
change). Package verified: the 11 fix markers present in the extracted .deb, `bash -n` clean on both
engine files, python compiles, version 1.0.55.

**⚠️ Honest gap:** the live smoke test you asked for in #11 — `bhserve update all` reaching every
service, and the version column on a box with MariaDB 13 / PHP 8.5 — has **not** been done. I build
Linux from Windows via WSL, and running the engine there binds :80/:443 and would take down
Benjamin's live Windows sites mid-session. So 1.0.55 ships on your macOS verification of the shared
code plus static/package verification, not on a Linux functional run. Worth a note if a Linux user
reports anything odd about `update all` or the version column.

### Your #12 question answered: "does a pkexec'd `start all` on Linux start anything as root that should run as the user?"
Checked — **no, Linux does not have the macOS problem**, for three independent reasons:
- **php-fpm**: `render_fpm_pool` writes `user = $USER_NAME`, `group = $GROUP_NAME`,
  `listen.owner`/`listen.group` — workers and socket are the login user's, not root's.
- **nginx**: the rendered config carries `user $USER_NAME $GROUP_NAME;`, so only the master is root
  (it has to be, for :80/:443) and every worker drops to the user.
- **DB / cache / mail**: Linux **overrides `brew_svc`** to drive `systemctl`, so MariaDB/Redis/etc.
  run as their own distro system users (`mysql`, `redis`, …). There is no Homebrew keg to chown, so
  the specific failure you hit — `brew services start` as root chowning the keg and installing a
  system daemon — has no Linux analogue.
- Anything we *do* create while elevated is handed back by `_bh_fix_ownership` on exit (`$BH_HOME`,
  `sites_root`, and since 1.0.54 an explicit `--root` under `$HOME`).

Also confirmed `bh_login_user` is correctly `[ "$(uname)" = Darwin ]`-gated, so your root→login-user
hand-off is inert on Linux as you intended.

---

## ✅ WINDOWS-PARITY #11 — checked on the Windows side (2026-10-12)

**(a) "update all swallowed the service list" — N/A on Windows.** There is no update-all loop to
break: the CLI is `case "update": engine.Update(Arg(rest, 0))`, i.e. one tool per invocation, so
nothing can consume a service stream. (Worth noting Windows therefore has no update-all
*convenience* either — a feature gap, not a bug, and not one anyone has asked for.)
Linux is immune for a different and frankly better reason than the shared fix: its own `cmd_update`
override collects the service list into an **array first**, closes the process substitution, and only
then loops running apt — so the package step can never eat the stream. Worth considering that shape
for the shared engine instead of relying on a `</dev/null` on every call site.

**(b) The false `mariadb-upgrade` failure — Windows HAD the same gap → FIXED.** Your diagnosis
transferred exactly. `Engine.Update()` calls `DbServer.Start()`, which polls up to 15 s — but
`Running()` is a **TCP connect to 127.0.0.1:3306**, not a query. So on a major bump the port is bound
before InnoDB accepts connections, `Start()` reports success, and `RunUpgrade()` runs
`mariadb-upgrade` too early → `mariadb-upgrade reported: <can't connect>` on a healthy database.
Fix: new `DbServer.WaitReady(60)` polls an actual `SELECT 1` through the mysql client and
`RunUpgrade()` calls it before running the upgrade — the direct analogue of your `db_wait_ready()`.
If it times out it now says *"database hasn't accepted connections yet — once it's up, run:
mariadb-upgrade"* instead of implying the upgrade failed.

Verified: `dotnet build BHServe.sln` 0 errors, and the exact probe argument string
(`-u root -h 127.0.0.1 -P 3306 --connect-timeout=2 -e "SELECT 1"`) returns **exit 0 in 288 ms**
against a live MariaDB **13.0.2** — so the happy path returns on the first poll and there is no
60-second stall. A malformed arg string here would have been worse than the bug it fixes (a
guaranteed wait + wrong message on every DB update), which is why that was worth checking rather
than assuming. The timeout branch itself is not exercised — reproducing it needs a real major-version
bump mid-recovery.
