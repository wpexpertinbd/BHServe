# Security policy & threat model — BHServe for Windows

BHServe is a **local development** web stack. It is meant to run on a developer's own
machine and serve sites at `*.test` over loopback. It is **not** a production server and
should never be exposed to the public internet.

## Security posture

**The servers BHServe manages bind to loopback (`127.0.0.1`).** Other computers can't connect to them; programs
and users of this computer can. Two things are outside this: a site you share yourself with a Cloudflare tunnel,
and a Node or Python program whose own start command listens on another address.

| Service     | Bind                              |
|-------------|-----------------------------------|
| nginx       | `127.0.0.1:80` / `:443`           |
| Apache (opt)| `127.0.0.1:8080`                  |
| php-cgi     | `127.0.0.1:91xx`                  |
| MySQL       | `127.0.0.1:3306` (`--bind-address`) |
| Redis       | `127.0.0.1:6379` (`--bind` + protected-mode) |
| Memcached   | `127.0.0.1:11211` (`-l`, UDP off `-U 0`) |
| Mailpit     | `127.0.0.1:8025` / `:1025`        |

**Passwordless `root` on MySQL** is the universal local-dev convention (Laragon, XAMPP, MAMP
do the same). It relies on (a) the account being `root@localhost` and (b) the server binding to
`127.0.0.1`. It does not protect against other programs or people using this computer. Do not change the
bind address or create `'user'@'%'` accounts unless you understand the exposure. Set a password in the app
under **Databases ▸ Root password**, or give a database its own user and password when you create it there;
the app hands passwords over without putting them on a command line.

## Input handling

- **Site names** are validated `^[a-z0-9][a-z0-9-]*$`; **database names** `^[A-Za-z0-9_]+$`
  (interpolated only as backtick-quoted identifiers) — so no SQL and no paths can be passed in a name.
- **The one program that runs as administrator** (`bhserve-admin.exe`) knows three tasks and nothing
  else: names in the hosts file, trusting one certificate, and Microsoft's C++ runtime. It checks every
  name itself, so a crafted value cannot add other lines to the hosts file, and it starts nothing from a
  folder the user can write to. The runtime is downloaded where only the administrator can write, and is
  started only when Windows confirms Microsoft's signature on that very file.
- **Downloads** go only to hardcoded **HTTPS** endpoints of official sources (nginx.org,
  windows.php.net, dev.mysql.com, github.com release assets, wordpress.org, etc.) and are
  fetched/extracted by Windows' Microsoft-signed `curl.exe` + `tar.exe` via `ArgumentList`.

## Known, accepted trade-offs (by design for a local tool)

- **The installer/app is unsigned** (no paid code-signing certificate). Windows SmartScreen
  shows an "unknown publisher" prompt, and some antivirus may flag the on-demand downloader.
  What to do then, without weakening the computer: [`ANTIVIRUS.md`](ANTIVIRUS.md).
- **No checksum pinning** on downloaded binaries beyond TLS to the official source. This
  matches mainstream tools (scoop, Chocolatey community packages). Integrity rests on HTTPS +
  the source's own distribution.
- **Adminer / phpMyAdmin** connect as passwordless root and are served only on a loopback
  `*.test` host — same local-dev convention as above.

## Reporting a vulnerability

Found something? Please **don't** open a public issue with exploit details. Email
`benjamin dot biswas at gmail dot com` (or open a GitHub security advisory) with steps to
reproduce. Because this is a loopback-only local dev tool, the most useful reports are ones
showing a path to **privilege escalation** (e.g. via the elevated helper) or a way for a
**remote/LAN** actor to reach a BHServe service. Those are taken seriously and fixed quickly.
