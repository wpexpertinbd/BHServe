# Phase 2: one engine in Rust

Status: **approved 2026-12-28, step 0 and 1 (version 2.1) in progress.**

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

An area is moved for all three systems in the same step, and its old code is removed in the step after that release.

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
| 3.0 | 6 + 7 |

Each version is complete and can be the last one for a while. A bug fix for users can go out between any two steps.

## Known traps to carry over

- macOS ships bash 3.2 and has no Homebrew in the app's PATH; a GUI app starts with an almost empty environment.
- MongoDB may listen on `[::1]` only; MariaDB must stay on 127.0.0.1 and needs a wait after a restart.
- ionCube on Windows only loads when PHP starts from a plain console program: `__spawn-php` must stay one.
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

## Left out on purpose

- New features. Only behaviour that exists today is moved.
- Importing sites from other programs (its own plan).
- OpenLiteSpeed has no test with a real server today. Step 2 adds one before its code is moved.
