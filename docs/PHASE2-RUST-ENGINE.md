# Phase 2: one engine in Rust

Status: **approved 2026-12-28. Versions 2.1 to 2.7 are out (2026-12-31). With 3.0 the old engines and apps are gone; what this
document calls "today" is version 2.0.**

## Why

Today there are two engines that must behave the same:

| Engine | Systems | Size |
| --- | --- | --- |
| `engine/bhserve` + `engine/platform-linux.sh` (bash) | macOS, Linux | 6,200 lines; Linux replaces 72 shared functions while running |
| `windows/src/BHServe.Core`, `.Cli`, `.Elevate` (C#) | Windows | 8,100 lines |

- Every fix is written twice, and the two drift apart (many findings of the 2.0.3 review were of this kind).
- The app asks for the status every 5 seconds. On a Mac with 38 sites one answer takes 3.4 to 3.9 seconds: about 2.8 s
  goes into asking every program for its version again, about 0.7 s into `brew services list`.
- Windows ships the .NET runtime for the command line and the admin helper: the installer is 30 MB, the others are 3 MB.

## What must not change

- User data: `~/.bhserve` and `%LOCALAPPDATA%\BHServe`, all site files, `bhserve.json`, databases, certificates.
- The command line: the same verbs, arguments, exit codes and JSON. Scripts of users keep working.
- Paths other parts rely on: `/usr/lib/bhserve/engine/bhserve` (boot unit, admin rule), `/usr/bin/bhserve`,
  `Contents/Resources/engine/bhserve`, `bhserve.exe`.
- Updating: 2.0.x updates itself to every new version, on all three systems. Going back to 2.0.3 keeps working until step 6.
- Nothing that a user can write to is ever run as root.

## How it works

A new crate `crates/bhserve-core` holds the engine; a small program `bhserve` is its command line. The app and the command
line use the same code.

The move goes **one area at a time, inside the same product**. An area that has moved is answered by Rust; everything else
goes to the old engine, which stays in the package until the end.

- The app asks the crate directly, without starting a program, and starts the old engine for the rest.
- On macOS and Linux `engine/bhserve` stays the front door: root rules, the boot unit and the installers start it as
  `bash <path>`, which only works with a script. It hands a moved command to `bhserve-engine` next to it, never as root.
  Exit code 64, or a program that does not run, means the old code does the work.
- On Windows the terminal keeps `bhserve.exe` (C#) until the areas that change something move.

An area is moved for all three systems in the same step. Its old code stays until step 7 (see "Decided on the way").

One area has one owner: two engines never write the same kind of file in one version.

### How each step is proven

1. **Comparison test first.** The same command runs with the old and the new engine in two copies of a scratch home. Files,
   JSON and exit code must be equal. A wanted difference is written down in the test, with the reason.
2. The existing tests keep running against whichever engine answers: 67 engine checks, 43 Windows tests, 134 checks on real
   Linux servers, the macOS nginx test.
3. Upgrade from the published version in the Ubuntu and Windows VMs, then on the Mac.
4. One Codex review per release, over the changes of that release only. Extra High for step 6 (root rights).

## The steps

| Step | What moves | What the user notices | Risk |
| --- | --- | --- | --- |
| **0. Frame** | The crate, the pass-through, the comparison test, packaging on 3 systems | Nothing | Low |
| **1. Reading** | `api`, `logs`; on macOS and Linux also `status`, `doctor` | The app answers at once: target under 0.3 s instead of 3.5 s, and less battery | Low: only reads |
| **2. Sites and settings** | `site plan`, `config`, all site files (nginx, Apache, Node, Python, OpenLiteSpeed), subdomains, add / change / remove | Quicker site changes, the same behaviour on all systems | Medium: deletes files and writes server config |
| **3. Databases and web tools** | `db`, phpMyAdmin, Adminer, Mailpit | Same | Medium: user data |
| **4. Start and stop** | nginx, Apache, PHP, Node, Python, databases, tunnels, auto-start | Quicker Start All / Stop All | Medium to high: processes differ most between systems |
| **5. Install and update** | Homebrew, apt and dnf, Windows downloads, PHP versions, ionCube, Node versions, setup wizard | Same | Medium: depends on other people's servers |
| **6. Admin rights** | DNS, HTTPS trust, ports 80/443 on macOS, start with the computer, Linux admin rule, Windows helper | Same | High: runs as root |
| **7. Clean up** | Remove bash and C#, and the old apps (`macos/Sources`, `linux/app`, `windows/src/BHServe.Desktop`; they stay in the git history); no .NET in the Windows installer | Windows installer much smaller | Low |

Order: the safe, visible win comes first; root rights come last, when everything else has proven itself.

### Releases

| Version | Steps |
| --- | --- |
| 2.1 | 0 + 1 (and the phpMyAdmin / Adminer versions already waiting) |
| 2.2 | 2 |
| 2.3 | 3 |
| 2.4 | 4 |
| 2.5 | 5 |
| 2.6, 2.7, 3.0 | 6 + 7 and what is left of 4 and 5: see "The last part" |

Each version is complete and can be the last one for a while. A bug fix for users can go out between any two steps.

## Step 2 (version 2.2): where the cut is

A site command does two kinds of work. **Files**: the settings, the site files, what was recorded about a site, the
decision what may be deleted. **Servers**: PHP pools, reloading nginx and Apache, `/etc/hosts`, certificates, databases.
The files move now; the servers follow in steps 3, 4 and 6.

- `bhserve-engine` gets the file half of each command. It checks the arguments, writes all files as one change (all or
  nothing), and answers with the messages for the user and a list of what the servers have to do next.
- That list holds only fixed words (`reload nginx`, `start php@8.4`, `hosts`) and names that were checked before. The old
  engine carries it out, with the rights it has today. It never runs a text from the list as a command.
- Started as root on Linux, the old engine runs the file half as the user. Rust still never runs as root.
- **Everything that writes a site file goes through it**, also `secure`, phpMyAdmin, Adminer, Mailpit, Node and Python
  sites. Otherwise two engines would write the same files.
- OpenLiteSpeed's own files belong to root: the new engine makes their text, the old one puts it in place.
- Deleting has two halves: the plan is made and compared with what the user confirmed, the old engine drops the database,
  then the plan is made again and the folder deleted. If anything changed in between, nothing more is deleted.
- Windows gets `bhserve-engine.exe` for this; `bhserve.exe` asks it in the same way.

- Making a new site's folder and its first page stays in the old engine for now: on Linux only root may do that outside the
  user's home, and the new engine never runs as root.
- `engine/tests/compare-files.sh` runs every such command with both engines from the same start and compares the whole
  folder, what was said and how it ended. Wanted differences are listed there, each with its own check.

- One change at a time: the new engine holds `run/files.lock` while it writes. Two commands at once wait for each other.
- While a site is removed with its files and database, `run/removing` keeps every other change out until it is done.
- Windows keeps its own site code in 2.2 and moves with step 4 (decided 2026-12-29): there one site change is a single
  step with the nginx check, hosts file, certificates and server start, all undone together.
- Tests: `compare-files.sh` (the same as the old engine), `careful.sh` (where the new one is more careful).
- Reviewed by Codex (2026-12-29). Left on purpose: without the password-less mode, Linux still starts the servers as root
  (gone with step 4); a site change is not tried with `nginx -t` before it is saved, or a broken site could not be
  switched off (a reload that fails is reported); an OpenLiteSpeed site is still added by the old code as root.
- Not moved yet: `init`, `nginx.conf` outside a settings change, healing old Apache files, OpenLiteSpeed's own files.

Order: reading and writing site files, then `config`, then adding and changing, then the plan and deleting.

## Step 3 (version 2.3): where the cut is

- `bhserve-engine _db` does the whole of `db list|create|drop|passwd|root-status|root-passwd`, and makes or drops a site's
  own database. It starts the database's own client (`mysql`, `psql`, for MongoDB PHP with `mongo-admin.php`).
- **No password and no SQL on a command line**, where other programs can read them: SQL goes through the client's input, a
  password through the environment. (Windows does this already.)
- Who it logs in as: the user, `root` without a password, `root` with the password saved in `config/db-root.pw`, and on
  Linux last `sudo` with the system's own client. Before, Linux could do nothing any more once root had a password.
- Names are refused where a slip would hurt: a server's own databases (`mysql`, `postgres`, ...). A database named like
  a login BHServe needs (`root`, the user) never gets, changes or drops that login.
- The login files of phpMyAdmin and Adminer are written as one change, like site files (`_files tool ...`).
- Adding a site no longer takes away a root password somebody set.
- Stays where it is: downloading phpMyAdmin, Adminer and WordPress (step 5, with the other downloads); starting servers,
  PHP's Mailpit setting and the fast database mode (step 4). The site files of all three tools moved in step 2.
- Windows moves with step 4, as its sites do: its database commands belong to the same C# code (root password in the
  settings, what was made for a site) and are already careful in the same way.

- Reviewed by Codex (2026-12-29, twice). Left on purpose: a site removed and added again between adding it and making its
  new, empty database; a password in the user's own `~/.my.cnf` wins over the saved one; a server that does not answer
  gives an empty list; a server that crashes in the moment it changes root's password (set it again).
- On Linux the old code still does it when an administrator asks and only the administrator can log in to the database.

## Step 4 (version 2.4): where the cut is

macOS and Linux:

- `bhserve-engine _run` starts and stops what runs as the user: PHP (with its pool file), Node and Python apps, Apache (with
  `httpd.conf`), nginx when it needs no administrator for its ports, and tunnels. The old engine asks it, one after the
  other, and carries out its `next` lines.
- One start or stop at a time (`run/programs.lock`): two at once started a program twice and forgot the first one.
- A program is only stopped when it is surely ours: its command line names our folder, or it began at the time that was
  written down when we started it. "Stopped" is said when it is gone and its port is free.
- A start that fails tells the program's own words. A reload with broken settings keeps the running ones.
- Stays in the old engine until step 6: what needs the administrator (DNS, nginx as root on a Linux without the password-less
  mode), Homebrew's and systemd's services (databases, caches, Mailpit), and the order of Start All and Stop All, which
  goes through all of these.
- phpMyAdmin's login page reads root's saved password at every login. With the password in the page, PHP kept the old page
  for some seconds after a change and phpMyAdmin went in circles.
- Tests: `programs.sh` and `servers.sh` use the real PHP, nginx and Apache in a scratch folder. Where port 8080 is taken,
  Apache is skipped; on Linux `unshare -n` gives the test a network of its own.

Windows (sites, settings, databases, start and stop move together):

- `bhserve-engine.exe` lies beside `bhserve.exe`, which calls it (`NewEngine.cs`) and says its messages. When it is
  missing, blocked or does not know the command, the C# code of before does the work. When it stops in the middle, that is
  an error: nothing is done a second time on top of it.
- Here it does the whole command: files, `nginx -t`, and loading the running servers, with both locks (`files.lock`, then
  `programs.lock`). What it leaves to `bhserve.exe` are `next` lines: `php V`, `page FOLDER` (the first page of a new site),
  `hosts add …` and `hosts remove …`. When Windows' hosts file can't be changed after a new domain ending, the old ending is
  set back.
- Stays in C# until steps 5 and 6: downloads, WordPress, php.ini and ionCube, Microsoft's runtime, mkcert's own authority,
  the hosts file, the order of Start All and Stop All, and stopping while Windows shuts down (no new program may start
  then).
- Tests: `windows/tests/same-work.ps1` runs 79 commands with the old and the new code and compares files, pages and exit
  codes; the real servers and databases are tested in CI, on a Windows without a BHServe of the user.

For steps 5 and 6 (from the review of 2.4; all of it was like this before):

- Between asking and deleting, the folder is compared by its path only, not by what it is.
- A new domain ending that has to be set back does not look whether another command changed it meanwhile.
- The Windows installer ends a running command instead of waiting for it.
- Is the program behind a database's port really ours? Today: ours runs, and the port answers.
- `nginx.conf` is written by the old engine before the lock for starting is taken (macOS and Linux).
- A command that waits for its turn while Windows shuts down can still start a program.
- An app that ends right after its start is reported as started (macOS and Linux).

## Step 5 (version 2.5): where the cut is

What BHServe downloads itself moves; what the system's own package manager installs needs the administrator on Linux and
moves with step 6. `bhserve-engine _get` does it on all three systems:

- macOS and Linux (`get.rs`): phpMyAdmin, Adminer with its MongoDB part, WordPress, the ionCube loaders, Node versions
  (through fnm), and on macOS PHP's MongoDB extension.
- Windows (`win_get.rs`, addresses in `win_sources.rs`): every program BHServe installs and updates, and the same as above.
  It says `pct N` while it downloads. For an update it makes and tries the new files first, says `ready`, and waits for `go`:
  only then `bhserve.exe` ends the running server. Without `go` nothing is changed.
- Stays in the old engine: Homebrew, apt, static PHP, fnm, Mailpit and cloudflared on Linux, Microsoft's runtime, and the
  line in php.ini that loads ionCube.

More careful than before:

- Only https, also when the address leads to another one. Where the makers publish a checksum it is compared (not published
  in a usable way: nginx, Apache, MySQL and PostgreSQL for Windows).
- The new files are made beside the old ones and change places with them at the end. A download that fails, is cut off or
  is another file leaves everything as it was; an update that was cut off itself is put right by the next one.
- WordPress is complete before the site has any of it.
- A PostgreSQL update on Windows stays in the version the databases were made with: a newer one can't read them.

Tests: `engine/tests/downloads.sh` (real downloads by both engines, and downloads that go wrong), the live address test
(`cargo test -p bhserve-core every_address -- --ignored`), and the real installs on Windows in CI.

## Step 6, first part (version 2.6): where the cut is

Whole commands move, not only the parts of them. The old engine asks the new one first; exit code 64 still means "not mine".

- macOS and Linux (`commands.rs`, `packages.rs`, `setup.rs`): `start`, `stop`, `restart`, `enable`, `disable` for one or
  all, the first setup, `nginx.conf` (now under the lock), certificates of sites, php.ini, ionCube on macOS, the list of
  tunnels, opening at login, and on macOS `brew` for install, update and uninstall.
- Windows (`win_all.rs`, `win_php.rs`, `win_ini.rs`; `bhserve-engine _do -- WORDS`): the same, with PHP's repair, its
  MongoDB extension, and the stop when Windows ends the session.
- Stays in the old engine until 2.7: everything with the administrator (apt, systemd, names, ports, trust), OpenLiteSpeed,
  `bootstrap`, `mailpit setup`, the setup of MongoDB's login and of the web tools, `db fast`, and the tunnel's download on Linux.

More careful than before:

- When one program can't start or stop, the others go on, and the command says which one it was and fails.
- Windows shuts down: the app itself asks the databases to close their files and ends the rest. Before, it started
  `bhserve.exe` for this, which Windows may refuse at that moment. Nothing new is started while Windows ends.
- MySQL on Windows is updated inside its first number (9.x): it can't always open older databases, and never goes back.
- Installing PHP's MongoDB extension and updating the same PHP wait for each other.
- A database port on Windows counts as ours only when our program has it, not another MySQL (XAMPP, a Windows service).
- The Windows installer waits up to two minutes for a running command. A domain ending is only set back when no other
  command changed it meanwhile. A Node or Python app that fails at once is reported (macOS and Linux).

Codex reviewed all of it (`gpt-6.3-astra`, High, 2026-12-31): 39 findings. The confirmed ones were fixed, among them:
databases (also MongoDB) close their files when Windows ends, and what was stopped comes back when the user cancels that;
ports are checked by their owner for all four databases, in the C# code too; a crashed command is not done a second time by the old code;
HTTPS is only removed when the site's file can really be changed; certificate and key never get mixed; a server that did
not stop is not called restarted, and not uninstalled.

Still open, all of it like before 2.6:

- Between asking and deleting, a site's folder is compared by its path, not by what it is.
- A `php.ini` the user made without BHServe's mark gets BHServe's values at the first start.
- Two commands that change the domain ending at the same moment on Windows, one of which then fails.
- A package that was updated but did not start again is a warning, not an error (macOS).
- An engine that crashed in the middle and then can't even be asked who it is: the old code does the command again.
- A Node backend that puts itself in the background is not stopped when the frontend fails to start.

Tests: `engine/tests/commands.sh` and `windows/tests/commands.ps1` (needs BHServe's ports free).

## Step 6, second part (version 2.7): where the cut is

**`bhserve-admin`** (`crates/bhserve-admin`) is the only program of ours that runs as administrator. The engine, bash or
Rust, always runs as the user. For a step that needs the administrator it asks for one or more *tasks*.

### The tasks

| System | Tasks |
| --- | --- |
| Linux | `names NAME…`, `dns on TLD`, `dns off`, `ports on`, `ports off`, `boot on`, `boot off`, `trust`, `package install\|update\|remove KEY`, `service start\|stop\|restart\|reload KEY`, `ioncube X.Y…`, `web start`, `ols sites …`, `update NAME SIGNATURE` |
| macOS | `ports on HTTP HTTPS`, `ports off`, `dns on TLD`, `dns off` |
| Windows | `names +NAME… -NAME…`, `trust CERTIFICATE`, `runtime` |

- Several tasks go in one call, with `+` between them: the first setup needs one password, however long the installation
  takes. A task that fails does not hold up the next one; a line `@@task N ok|fail` says how each ended.
- Every word is checked against the list before the first task starts. Anything else: nothing is done at all.
- Whom it works for: `SUDO_UID`, else `PKEXEC_UID` (both set by the system's own programs, not by the caller). Neither: root
  itself, for a BHServe that belongs to root.
- What it needs from the user's folder it reads *as the user* (`trust`: the certificate). It writes nothing there.
- macOS: `ports off` also ends an nginx of root that an older version left running. Linux leaves it running: nothing that works is stopped, and the next start replaces it.
- On Windows `mkcert` only ever runs as the user. `trust` gets the finished certificate as text. `runtime` downloads
  Microsoft's setup into a folder of the administrator, asks Windows whether the signature fits this very file and leads to
  one of Microsoft's own roots, and only then starts it.
- `update` gets the package through its input, copies it into a folder of root, and checks our signature **there**. The name
  is part of what is signed, so an older version can't be passed off as a new one.

### Who asks for the password

| Where | How |
| --- | --- |
| The app (macOS, Linux) | The engine asks the app through a connection only its own child has (`BHSERVE_ASK`). The app starts `pkexec` or the macOS password window. So the window comes only when a step really needs it, and polkit remembers the approval for the app, as before |
| A terminal | `sudo bhserve-admin …` |
| `sudo bhserve …`, an old boot unit, an older app that is still open after an update | The engine notices that it is root for somebody else and starts `bhserve-admin as-user`: this starts the engine again **as the user** and stays as the one it can ask |
| Windows | The engine starts `bhserve-admin.exe` with the system's own prompt, as before |

### What changes for the user on Linux

- nginx, Apache and PHP always run as the user. The first start asks for the password once (`ports on`).
- Where the system refuses the port setting, `web start` starts nginx as the user with one single right more: to use ports
  below 1024 (`CAP_NET_BIND_SERVICE`). It asks for the password at every start, as today, but nginx is never root.
- Start with the computer runs as the user. An old boot unit is replaced the first time it runs.
- ionCube's file is kept in a folder of root. Today root's own `php` would load it from the user's folder.

- `sudo bhserve …` in a terminal works as the user and asks for single tasks only.
- A site folder outside the user's home that the user can't make is not made by root any more: a message says how.
- A MariaDB that BHServe did not install is not opened by the app any more: a message says how to set its root password once.
- "Restart" asks before anything stops. After "Remove password-less control" the next start sets it up again.
- `install all` keeps a MySQL that is there.
- All systems: a site change whose names, HTTPS trust or OpenLiteSpeed settings were not set up (a "no" to the password) ends
  as "not all of it is done" and says what is missing. The site itself is saved.

### What changes for the user on macOS

- When the ports can't be passed on (another program on 20080 or 20443, a VPN), nginx is not started as root instead, as up
  to 2.6. The message names the port and says what can be done: close that program, or choose 8080 and 8443.
- After a change to such high ports BHServe asks once to free the old ones.

### Checked before the release

- Codex read the whole change for bugs (42 points, all looked at, the real ones fixed with tests). It declined to judge the
  security of the administrator part, so its report is no clearance for that.
- It then read those fixes once more (23 points, two of them left as they are on purpose: the last one under "Still open", and
  that Linux keeps an old nginx of root running after `ports off`). Most were about OpenLiteSpeed, which only had a stand-in in
  the tests; the test on a throwaway machine now installs the real one.
- My own second reading of everything that runs as administrator, with "what can another program of the user make it do?" in
  mind, found and closed: on macOS the folder of Homebrew's dnsmasq was found through a link the user can bend (to `/etc`,
  say) and then given to the user, as in 2.6; the Linux package's `postinst` changed owners along such a path; the Windows
  installer started `tasklist` and `findstr` without their folder; a portable PHP was started as root to look at it.

Still open:

- On macOS an app dragged from the `.dmg` belongs to the user, so another program of the user can exchange it before the
  password window comes. The `.pkg` is the safer way.
- A BHServe that belongs to root itself on Linux: PHP and Apache of such an installation have no worker user of their own.
  It is not known whether that ever worked.
- Linux, only where the system keeps the ports below 1024 for the administrator, and only the first time after an update
  from 2.6: the old nginx of root ends with the first password, the new one starts with a second. Somebody who says no to the
  second one has no web server until the next start.

### What goes from the old code

Everything in `engine/platform-linux.sh` that runs a program with `$SUDO` or expects to be root, the root half of the DNS and
port code in `engine/bhserve`, `windows/src/BHServe.Elevate`, and the lists in the app of what needs a password.
There is no old code to fall back on for this part: if `bhserve-admin` is missing or blocked, a message says so.

## Step 7 (version 3.0): where the cut is

There is one engine now. `crates/bhserve-core` does everything, `crates/bhserve-admin` the tasks for the administrator, and
the app is `app/`. Deleted: the Bash engine with `platform-linux.sh`, the C# engine and command line, the SwiftUI, WinUI and
GTK apps, their build scripts and their check on GitHub (`build-check.yml`). Last in the git history: commit `087f80d`.

- **macOS and Linux:** `engine/bhserve` is a script of a few lines that starts `bhserve-engine` beside it. The boot units, the
  installers and older versions of the app start it by this name. If the program is missing or can't run, it says which file.
- **Windows:** `bhserve.exe` is the Rust program itself, under the old name. The installer has no .NET any more; an update
  deletes the .NET files and `bhserve-engine.exe` of older versions, by their names.
- **Commands** answer the same, with the same exit code. Some texts are clearer, and no command downloads a program just to
  answer a question (`node list` on Windows did).
- **Files of the user** are the same as with 2.7, so 2.7 can be installed over 3.0.
- **Releases:** `linux/apt-repo/check-signed.sh` checks a signature with the code of the updater
  (`crates/bhserve-admin/examples/check_signed.rs`), no longer with a second copy of the rule in Bash.

### The tests stand on their own

- `engine/tests/` (macOS and Linux) runs the real program on a computer of stand-ins (`world.sh`, `fake/`): its own folder, its
  own ports, made-up servers and package managers. `all.sh` runs everything side by side in about a minute.
- `windows/tests/careful.ps1` and `commands.ps1` do the same with `bhserve.exe`; what the 43 C# tests checked is there or in
  the Rust tests of the `win_*.rs` files.
- The comparison stays useful, because users' files come from the old engines: `compare.sh`, `compare-files.sh`,
  `compare.ps1` and `same-work.ps1` get the old engine from git (macOS and Windows: 2.7.0; Linux: 2.6.0, the last one there in
  Bash).

### Checked before the release

- The tests above on macOS, Ubuntu and Windows, and all seven jobs on GitHub, with nginx on the real ports of a Mac.
- `same-work.ps1`: 206 steps on Windows with 2.7.0 and 3.0.0 side by side, the same files, pages and exit codes.
- **Updating**, on installations that are in use: Windows 2.7.0 to 3.0.0, back to 2.7.0, to 3.0.0, to 2.5.0, to 3.0.0; Ubuntu
  3.0.0, 2.7.0, 2.5.0, 3.0.0. Each time the settings, sites and databases were the same, the pages answered, and on Windows the
  servers ran on. 192 files (82.5 MB) in `Program Files` became 5 (11.6 MB), none of .NET is left. On Ubuntu the servers
  that 2.5.0 ran as root run as the user after the next start.
- After the release: `bhserve self-update` on Ubuntu from 2.7.0 to the published 3.0.0. Not checked: the update from
  inside the app on macOS and Windows, whose code is the same as in 2.7.0, and a restart of either computer with 3.0.0 (on
  Ubuntu the boot unit itself was started again and worked).

### The review (Codex, 2026-12-31)

It read the code and ran nothing, and calls itself no independent security assessment. 47 findings: 15 new since 2.7.0 (R),
32 that were there before (I). Each one was checked against the code.

**Fixed (24), with tests where it could be made to happen:** R01-R09, R11-R13, I01, I04, I09, I11, I13, I14, I18-I20, I22,
I23, I27. The ones that could cost data: half an answer of the confirmation counted as "delete" (R01); the Windows installer
deleted DLLs by name in a folder that was never BHServe's (R02); `uninstall` threw away what an update that was cut off had
put aside (R03); on Windows a site could have BHServe's own database folder as its folder and take it along (I01), and
`db drop --engine mariadb` went to MySQL when that one was running (I04); WordPress was written over themes and a readme that
were there already (I09). Removing a site now also closes its tunnel, on all three systems (R04).

A second, small review read only these fixes and found 25 points. 16 were real or cheap to close and are fixed: a new
certificate that failed was still told as a success, so was an Apache that refused a site; an option as the value of another
one counted as an answer; WordPress that is there already failed without our database; `site add mariadb` was refused on
Windows with MySQL running; apps from before 3.0 with one name for two could not be removed cleanly; a tunnel opened in
the middle of a removal stayed open. The other 9 need a state nobody has by using BHServe: the sites folder set to the
database folder, two programs installed into one folder, a program holding a file so that nobody can read it.

**Stays as it is (11):**

- R10 a first page that can't be written is a warning; the site is there. R14 `logs x +5` is refused with the right way to
  write it. R15 internal commands of old versions that nothing calls.
- I02, I03 between the question and the answer somebody exchanges the folder, or makes the database again by other means. The
  name is what the user agreed to.
- I05, I15, I25 it is told at that moment. I10 `--password` is a documented option; `BHSERVE_DB_PASSWORD` is the other way.
- I24 a start command that goes to the background by itself: the app has to stay in the foreground, as with every such tool.
- I32 a `PATH` without `/usr/bin`.

**For a later version (12), none of them new. All fixed in 3.0.1, see below:** I06 a user's site named `phpmyadmin.bhserve-new` or `.bhserve-old` on Windows; I07,
I08, I12 files the user put into the folder of phpMyAdmin or Adminer go or are replaced at an update; I16 the computer goes
off in the moment root's password is changed; I17 one saved password for MySQL and MariaDB on Windows; I21 a new certificate
stays when the change after it is undone; I26 an npm script that leaves a program behind keeps the page waiting; I28 a
service that does not come back after a cancelled shutdown is not told; I29 the installer ends a BHServe in another folder,
too; I30 autostart of other Windows users stays after an uninstall; I31 a home folder that is not named `.bhserve` when the
Linux package is removed.

### 3.0.3: phpMyAdmin logs in by itself on Windows too, and PHP gets the extensions sites need

Not released yet.

- **phpMyAdmin on Windows** only had its login form. Now it is as on macOS and Linux (`pma.rs`, pages in `src/phpmyadmin/`):
  sign-on as root, a real Log out, the login form for other users as the second server. An installation from before gets it
  with Start All. The password is read from `config/bhserve.json` at each login and is in none of the pages. Settings of the
  user stay, and it is said how to get the automatic login. When root can't log in, a page says why; before, it could go in
  circles (all systems).
- **Who is logged in automatically** (phpMyAdmin and Adminer): still only this computer's browser on the site's own address,
  not through a tunnel; now also only through nginx, for other servers can repeat the name the browser asked for.
- **Extensions** (`extensions.rs`): after an installation or an update of PHP, what WordPress, OpenCart, Laravel, phpMyAdmin and
  Adminer need is switched on or installed, also ionCube, and MongoDB's when MongoDB is there. PHP is asked what it really
  loads; what it can't load goes off again and is named, with PHP's reason. Windows: `bhserve php extensions <version>`. On a Mac
  it also helps PHP 8.0 and 8.1, whose settings folder Homebrew has lost (no OPcache, no intl).
- **Windows, MongoDB's extension**: a damaged file counted as "there" and was never replaced. And `php.exe` was asked with the
  user's own environment, in which another PHP's `PHPRC` leads to another php.ini.
- **PostgreSQL on a Mac** (Adminer, and every site with PostgreSQL): "502 Bad Gateway". PostgreSQL's library first asks macOS
  for a Kerberos ticket, and macOS can end a forked program that does so. It hits some running PHPs every time and others never;
  what decides that is not known. All PHPs of the Mac where it was found were hit, and the same connection without Kerberos
  worked there. PHP's workers now have `PGGSSENCMODE=disable`; a PHP with the older settings starts again with Start All. A
  connection that needs Kerberos says `gssencmode=prefer`.
- **The app** shows the engine's warnings also when the action itself went well.
- **Windows, updates**: a folder that is still in use is waited for up to 30 s, not 5. On an ARM computer Windows' XtaCache holds
  a new PHP for longer than that.
- Cost of the added extensions on Windows: 0.5 MB for each PHP process.
- The app's copyright text has the year of the build; the build scripts write it and refuse a wrong one.

Tests: `windows/tests/web-login.ps1`, `engine/tests/commands.sh`, `engine/tests/programs.sh`, unit tests in `pma.rs`, `extensions.rs` and `win_ini.rs`.

Codex' review (16 points; it did not look at the security part): 12 fixed, 3 in part (4, 8, 9), the gravest about files of the
user with a name BHServe uses too. Left on purpose: an extension of a brand-new PHP on Windows that can't load is named but its line stays (5); on Linux an
extension the user switched off with `phpdismod` stays off (half of 9); on Linux ionCube's loader is not tried out (a part of 8),
for that would run PHP as root, and `00-bhserve-ioncube.ini` is BHServe's own file there (a part of 4).

### 3.0.2: less memory and processor time while idle

Released 2027-01-02 for macOS, Windows and Linux (commit `644ae9e`). After the release, on Ubuntu from 3.0.1: the published package
comes down and its signature counts, one changed byte is refused, the right one is installed without a restart of the servers.

Measured on a Mac with 8 PHP versions, after two days of work: 5.5 GB for the servers and our apps, 3.1 GB of it MariaDB, 0.8 GB PHP.

- **PHP** (macOS, Linux): `pm = ondemand`. A worker ends after 20 s without a request; before, up to 4 stayed for ever, with 90
  to 170 MB each after a Laravel page. The first request after that takes as long as before (1 ms). An older settings file is
  written again at the next start; a PHP that runs with it is not disturbed (Restart All does it). Windows' `php-cgi` has no
  such mode.
- **nginx**: 4 workers, not one for every processor core. On Windows 1: only one works there.
- **The app** reads the computer's usage every 2 s only while the Dashboard is open or the mouse is at the tray icon, else
  every 15 s. Disk and battery: every 30 s, else every 5 minutes. On a Mac the disks are nearly all of this work (26 to 41 ms,
  the rest 2 ms).
- **The app on Windows**: WebView2 does not notice that its window is closed or minimised, so the page drew and asked on all
  day: 4 % of a core, now 0.5 %. We hide the page together with its window (`win.rs`, `page_follows_window`). Test, on a desktop:
  `windows/tests/page-rests.ps1`.
- **The page while hidden** (all systems): it goes on asking for the status until the first answer is there (`poll.ts`), or one
  failed question at login would leave the servers stopped; and it asks at once when the window is opened. Found by Codex.
- **MariaDB with the fast dev database** (macOS): it never gives back memory by itself. After 10 minutes without work the app
  makes its cache 256 MB, and its full size again within seconds of work (`db_rest.rs`). Work is the server's processor time,
  so nobody has to ask it. Only Homebrew's own server, and only a size we have set: `run/db-rest` says which small size is
  ours. When the app ends, the database gets its memory back. Test: `macos/tests/db-rest.sh`.

A test that starts a MariaDB needs a temp folder of its own (`--tmpdir`): a server deletes all `#sql…` files in it when it
starts, also those another server works with. The first version of `db-rest.sh` did not have one, and the user's server crashed.

Codex' review (16 points) was mostly about the database part, which was then written anew: one question for the check and the
change together, no settings file of the user's, only Homebrew's data folder, a note of our own small size. A last look at only
that found 8 more points (among them: 256 MB the user sets while the app watches, and a login that may look but not change).
7 are fixed, and nobody but us has read those last fixes. Stays as it is: when the app ends in the very seconds the cache is made
small, it does not wait for that. The database keeps the small cache until the app or MariaDB starts the next time.

### 3.0.1: the 12 points

Released 2027-01-01 for macOS, Windows and Linux (commit `c90102d`). After the release: `bhserve self-update` on Ubuntu from
3.0.0 to the published 3.0.1. Not checked: the update from inside the app on macOS and Windows, whose code is as in 3.0.0.

- **Files of the user in phpMyAdmin's and Adminer's folder** (I07, I08, I12) stay, also deep inside. A new copy of phpMyAdmin
  has a list of its files (`.bhserve-files`); what is not in it is the user's. An older copy has no list: the one of the new
  copy counts where both are the same release, or else only what lies at the top and in `themes`. Two files of one name both
  stay, the user's as `old-<name>`. A folder that is a link: only the link goes.
- **The new copy lies beside it as `.bhserve-phpmyadmin-new`** (I06), which is no name of a site.
- **root's password** (I16, I17): while it is changed, and for some time after that, the one before is kept
  (`config/db-root.other`; on Windows `root_passwords` in the settings, one for MariaDB and one for MySQL). After a start
  the one that opens the server counts. `bhserve config show` on Windows does not show passwords any more.
- **Certificates** (I21) go back with the change they belong to, also when the hosts file was refused.
- **Programs left behind** (I26): two seconds after a command ended, the app does not wait for its output any more.
- **After a cancelled shutdown** (I28) what does not start gets two more tries, after all the others, and is told then. No
  second copy of a service that runs and does not answer.
- **The installer** (I29, I30) ends only programs of its own folder, and removes "start at login" of all users who are signed
  in. The entry of others stays and does nothing. The uninstall closes the app first.
- **The Linux package** (I31) also stops the servers of the folder the boot unit names: the whole path counts.

Codex' review of this (47 points) found real holes in the first version, above all: files deep in phpMyAdmin's folders were
still lost, a password was lost when the other server started first, and a pattern in the package's removal could hit
somebody else's nginx. 27 are fixed. A last look at only these fixes found 9 more points; all are fixed.

**Later (8), as in 3.0.0:** F10 on macOS and Linux an update writes phpMyAdmin's settings new, BHServe's own file says so; F22
the web tools' login after a cut-off password change is right only after the next start or change; F23, F24 a WordPress or
an update of MariaDB in the same moment as a password change; F26 `wp-config.php` can be read by other users of this
computer, as WordPress writes it; F29 the computer goes off between the two files of a new certificate; F31 two changes of
the domain ending at once; F37 a service that is started while Windows asks.

**Stays as it is (12):** F01 a site of the user named `.bhserve-phpmyadmin-new`. F08, F09 a file of the user named
`adminer.php` that is not Adminer, and links put into our folders by the user himself. F18 back to 3.0.0 with two passwords.
F28 the server's own error text. F32 a domain ending like `test-key`. F33, F34 two seconds are enough for the end of the
output, the words of a program that is left over do not count. F39 a newer message takes the place of an older one. F40, F41
where Windows does not tell the folders of programs the installer goes by names, as up to 3.0. F45 a setup that is told
to show no windows does not open the app afterwards; the app's own update shows them.

## The last part (versions 2.6, 2.7 and 3.0): plan

Status: **done. Approved 2026-12-31; 2.6.0, 2.7.0 and 3.0.0 released the same day.** It replaces "3.0 = steps 6 + 7" in the tables above.

### What is left

Counted on the code of 2.5.0. The new engine has 11,000 lines. The old ones still hold 6,500 lines of bash and 7,700 lines
of C#. A large part of that only waits to be deleted, but these areas still do real work there:

| Area | macOS | Linux | Windows | Needs the administrator |
| --- | --- | --- | --- | --- |
| First setup (`init`, `bootstrap`, repairing old files) | yes | yes | yes | Linux |
| Order of Start All / Stop All, databases, caches, Mailpit | Homebrew | systemd | own processes | Linux |
| Installing and removing programs, switching them on and off | Homebrew | apt | removing, on / off | Linux |
| HTTPS certificates of a site | yes | yes | yes | no |
| Trust for BHServe's own certificate authority | yes | yes | yes | Linux, Windows |
| php.ini, ionCube line, PHP repair | yes | yes | yes | Linux |
| Names (`*.test`): DNS or hosts file | once | yes | yes | yes |
| Ports 80 / 443 without a password, the admin rule | once | once | not needed | yes |
| Start with the computer | yes | yes | yes | Linux |
| OpenLiteSpeed | - | yes | - | yes |
| `self-update` | - | yes | - | yes |

### Why three versions and not one

Most of this needs no administrator. If it moves first, the part that runs as administrator becomes small enough to be read
line by line, and a problem after a release points to one thing. Deleting comes last, when nothing calls the old code.

| Version | What | Risk |
| --- | --- | --- |
| **2.6** | Everything left that runs as the user, on all three systems | Medium |
| **2.7** | The administrator part: one small program with a fixed list of tasks | High |
| **3.0** | Delete the old engines and the old apps | Low for the code, medium for updating |

### Version 2.6: the rest that runs as the user

- The order of Start All / Stop All, and starting databases, caches and Mailpit (macOS through `brew services`, Windows as
  its own processes, Linux through the admin rule that exists).
- `init`, `bootstrap`, `nginx.conf` under the lock, repairing files of older versions.
- Certificates for sites (`secure`, `unsecure`, `resecure`), without the trust part.
- php.ini, the ionCube line, PHP repair on Windows, stopping while Windows shuts down.
- Homebrew on macOS: install, update, remove. It never runs as root.
- `loginitem` where it needs no administrator, `tunnel` with its download, `helper status`.
- The points from the review of 2.4 that belong here (listed under step 4), and two from 2.5: a MySQL update on Windows can
  jump to a new major version; updating PHP while its MongoDB extension is being installed can lose the extension.

### Version 2.7: the administrator part

**One small program, `bhserve-admin`, is the only code of ours that runs as administrator.** Today macOS and Linux run the
whole bash engine as root for this.

- It knows a fixed list of tasks and nothing else: `names add|remove`, `dns on|off`, `ports on|off`, `trust`, `boot on|off`,
  `package install|update|remove KEY`, `service start|stop KEY`, `update`. `KEY` comes from a list inside the program.
- It takes no path, address, command or environment variable from its caller. Whom it works for it learns from the system
  (`sudo`, `pkexec`, the boot unit).
- It never reads settings from the user's folder to decide what to do, and writes nothing there.
- It starts only programs that belong to the system, with a fixed `PATH`. On Linux a download is made into a folder of root
  and checked there, so nobody can exchange it between the check and the installation.
- On Linux it lies in `/usr/lib/bhserve`, on Windows in `Program Files`, both writable only by the administrator. On macOS
  it is part of the app. The `.pkg` installs it as root's; an app dragged from the `.dmg` belongs to the user, as with every
  other Mac app that asks for a password. So on macOS nothing of ours is started as root by itself: what stays is macOS'
  own `pfctl` with a file of root, as today.
- `engine/bhserve` started with `sudo` gives everything else back to the user.

What gets better with it (all of this is like that today):

| Today | With 2.7 |
| --- | --- |
| Windows starts `mkcert.exe` as administrator from the user's folder, where any program can exchange it | `mkcert` runs as the user; only adding the certificate is done as administrator |
| Windows starts the downloaded Microsoft runtime as administrator after reading the name in its certificate, not whether the signature fits the file | Windows itself checks the signature, on a copy nobody can exchange |
| Linux installs fnm, Mailpit and the portable PHP as root without comparing a checksum | Compared where the makers publish one; otherwise it is said |
| Linux without the password-less mode starts the servers as root, with settings the user can edit, also at boot | Always as the user (decision 2) |

OpenLiteSpeed runs as root by design. Before its code moves it gets a test with the real server, on GitHub's machines only.

A BHServe that belongs to root itself (some WSL and server installs) keeps working: there the user is root.

### Version 3.0: delete the old code

- Goes: `engine/platform-linux.sh`, the bash engine, `windows/src` (engine, command line, admin helper, old app),
  `macos/Sources`, `linux/app`, `linux/build.sh`, and the old build paths. All of it stays in the git history.
- **`engine/bhserve` stays as a script of a few lines** that starts the new program. Boot units, the Linux admin prompt, the
  installers and every 2.x app start `bash …/engine/bhserve`; without it an update would break in the middle.
- Windows: `bhserve.exe` becomes the new program under the same name, and .NET leaves the installer.
- The tests need a new footing first: about 70 checks call functions of the bash engine and 43 are written in C#. They are
  rewritten for the new engine **before** anything is deleted. The comparison tests fetch the old engine from the last 2.x
  version.
- What replaces the old code where it is still the safety net (the new engine is missing or blocked by an antivirus): a
  clear message that says which file is blocked and what to do. Until then the old code does the work silently.
- Going back: 3.0 changes no user files, so installing 2.7 over it works.

### How it is proven

1. As before: comparison tests, all three systems on GitHub, both VMs, then the Mac.
2. For 2.7 also a test that tries to misuse `bhserve-admin`: wrong words, paths, links, other users, a changed environment.
3. A **security** review by Codex (Extra High) of `bhserve-admin` and of everything that calls it, before 2.7 is published. The
   reviews of 2.4 and 2.5 only looked at correct behaviour. *What came of it: Codex looked for bugs twice, but declined the
   security part. 2.7.0 was released on the owner's decision with two security readings of our own.*
4. Updating is tested from 2.5 and from the version before, with password-less mode on and off, with a restart.

### Decided (2026-12-31)

1. **Three versions:** 2.6, 2.7, 3.0.
2. **Linux: nginx and PHP always run as the user** (comes with 2.7). The first start asks for the password once and sets it up,
   as macOS does. In return any program on that computer may use the ports from 80 on. Where the system refuses the setting,
   it stays as today.

## Known traps to carry over

- macOS ships bash 3.2 and has no Homebrew in the app's PATH; a GUI app starts with an almost empty environment.
- MongoDB may listen on `[::1]` only; MariaDB must stay on 127.0.0.1 and needs a wait after a restart.
- ionCube on Windows only loads when PHP starts from a plain console program.
- `brew` reads stdin; `brew services` must not run as root.
- Linux: the admin half and the user half are separate; root writes nothing in the user's folders.
- nginx answers from its old settings for a moment after a reload.
- php.ini: a value the user changed wins over BHServe's default.
- Killing by a remembered process number needs the start time and the command line checked first.
- `panic = "abort"`: a crash in shared code would close the app. Commands that change something therefore run as a separate
  program, as today; only reading runs inside the app.

## Decided on the way

- `site plan` moves together with `site rm` (step 2): both follow the same "may this be deleted?" rules, and two versions of
  those in one release would be dangerous.
- Windows `doctor` also repairs (database host names), so it is not "only reading": it moves with step 3.
- Versions are remembered inside the running app until a program's file changes. Before, each status call also made
  Mailpit ask GitHub for its newest release, which used up GitHub's hourly limit for the update check.

- The old code of an area that has moved stays until step 7. It was to go one release later, but it still does the work for
  root (`sudo bhserve`, a BHServe that belongs to root), for OpenLiteSpeed, and where an antivirus blocks the new engine.

## Left out on purpose

- New features. Only behaviour that exists today is moved.
- Importing sites from other programs (its own plan).
- OpenLiteSpeed has no test with a real server today. Step 2 adds one before its code is moved.
