# shellcheck shell=bash
# BHServe — Linux / Debian platform delta layer  (apt + systemd)
# =============================================================================
# Sourced by ../engine/bhserve at the very end (just before the command dispatch)
# and ONLY when `uname` is Linux — so macOS is never affected by anything here.
#
# Strategy (see linux/engine/DELTAS.md): don't fork the engine. The macOS engine is
# already factored into small functions; here we redefine just the Homebrew/macOS
# surface so the SAME engine drives an apt-based Ubuntu/Debian stack:
#   • BHServe runs its OWN nginx + php-fpm processes (binaries from apt, all configs
#     under ~/.bhserve) — exactly like the Mac runs brew binaries with its own config.
#   • At install time it DISABLES the distro's systemd unit for any service it manages
#     itself (nginx/php-fpm/mariadb/…) so there's no :80/:443/:3306 collision.
#   • DB / cache / mail use systemd (the Linux analog of `brew services`).
#
# The single elegant lever: on Linux BREW_PREFIX="" — so the engine's hardcoded
# "$BREW_PREFIX/etc/nginx/mime.types" resolves to the real "/etc/nginx/mime.types",
# and "$BREW_PREFIX/<relative-probe>" resolves to a real "/usr/…" path. Only the few
# locators that point into a brew keg (nginx/php-fpm binaries) need an explicit override.
# =============================================================================

BREW_PREFIX=""
# Keep BREW non-empty so the engine's "[ -n "$BREW" ] || die "Homebrew not found"" guards
# pass; we never call brew (install/update/uninstall/doctor are overridden below).
BREW="linux"
export PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:${PATH}"

# ── Elevation + invoking-user awareness ──────────────────────────────────────
# Privileged verbs are run by the GUI via `pkexec env BHSERVE_HOME=… bash <engine> <verb>`
# (a single polkit prompt per action) or from a terminal via `sudo bhserve …`. Either way
# we then run as root but must act ON BEHALF OF the desktop user: target THEIR ~/.bhserve,
# set workers/sockets to THEIR uid, and chown anything we create back to them on exit (so
# the user can still edit their own site files). No standing passwordless sudoers is created.
_BH_VERB="${1:-}"; _BH_SUB="${2:-}"
# Remember an explicitly-passed `--root`. The GUI's "Location" field lets `site add` create a
# directory OUTSIDE sites_root, and `site add` is a privileged verb (pkexec) — so the project
# folder, its public/ and the landing page would all be left owned by root, and the user could
# not write into their own project (nor could php-fpm, which runs as them).
_BH_ARG_ROOT=""
_bh_capture_arg_root(){
  local _p="" _a
  for _a in "$@"; do
    if [ "$_p" = "--root" ]; then _BH_ARG_ROOT="$_a"; return 0; fi
    _p="$_a"
  done
  return 0
}
_bh_capture_arg_root "$@"
if [ "$(id -u)" = 0 ]; then
  # BHSERVE_OWNER_UID: set by the boot-time system unit (loginitem), where there is no
  # PKEXEC_UID/SUDO_UID — without it a boot `start all` would resolve USER_NAME=root and
  # render nginx/php-fpm workers as ROOT. Interactive pkexec/sudo still win the fallback chain.
  _ru="${PKEXEC_UID:-${SUDO_UID:-${BHSERVE_OWNER_UID:-}}}"
  if [ -n "${_ru:-}" ] && [ "$_ru" != 0 ]; then
    USER_NAME="$(getent passwd "$_ru" | cut -d: -f1)"
    GROUP_NAME="$(id -gn "$USER_NAME" 2>/dev/null || echo "$USER_NAME")"
    export HOME="$(getent passwd "$_ru" | cut -d: -f6)"
    BH_HOME="${BHSERVE_HOME:-$HOME/.bhserve}"
  fi
  SUDO=""   # already root — no nested elevation
else
  SUDO="${BHSERVE_SUDO:-sudo}"
  # From the GUI there is NO controlling terminal, so a privileged op that needs a password
  # would BLOCK on an invisible sudo/polkit prompt → the app hangs ("BHServe Is Not
  # Responding"). This is exactly what an unprivileged OLS reload (`sudo systemctl restart
  # lsws`, no NOPASSWD rule) did. Use NON-INTERACTIVE sudo in GUI context only: NOPASSWD-
  # allowed ops still run; everything else fails fast (such calls are best-effort `|| true`),
  # so nothing can hang. Privileged verbs run via pkexec as root (SUDO="" above) and are
  # unaffected. Deliberately NOT gated on `! -t 1`: sudo prompts on /dev/tty (not stdout), so
  # a terminal user piping output (`bhserve install X | tee log`) must keep the normal prompt.
  if [ "${BHSERVE_GUI:-}" = 1 ]; then SUDO="$SUDO -n"; fi
fi
# A folder really inside the user's home: "..", or a link on the way, can lead to one of the system.
_bh_own_folder(){
  local d h; d="$(readlink -f -- "$1" 2>/dev/null)" && h="$(readlink -f -- "$HOME")" || return 0
  case "$d" in "$h"/*) if [ -d "$d" ]; then chown -hR "$USER_NAME":"$GROUP_NAME" "$d" 2>/dev/null || true; fi ;; esac
}
# Hand ownership of anything we created as root back to the invoking user.
_bh_fix_ownership(){
  local _rc=$?   # preserve the real exit code — the GUI relies on it to detect failures
  { [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ]; } || return $_rc
  [ -d "$BH_HOME" ] && chown -R "$USER_NAME":"$GROUP_NAME" "$BH_HOME" 2>/dev/null || true
  # mkcert run as root leaves the user's CA key root-only: later certificates could not be signed.
  [ -d "$HOME/.local/share/mkcert" ] && chown -hR "$USER_NAME":"$GROUP_NAME" "$HOME/.local/share/mkcert" 2>/dev/null || true
  case "$_BH_VERB:$_BH_SUB" in
    site:add|pysite:add|nodesite:add)
      _bh_own_folder "$(jget sites_root "$HOME/BHServe/www" 2>/dev/null)"
      # A custom --root lives outside sites_root, so the sweep above never reaches it. Restrict to
      # paths under the user's home for the same reason sites_root is: never chown -R a system dir.
      _bh_own_folder "${_BH_ARG_ROOT:-}" ;;
  esac
  return $_rc
}
trap _bh_fix_ownership EXIT

# ── Service registry ─────────────────────────────────────────────────────────
# key | apt package | version-probe binary (path WITHOUT leading slash, so
#       "$BREW_PREFIX/$probe" == "/usr/…") | role
# Note: no bare "php" row — on Debian every PHP is versioned (php-fpmX.Y); the engine's
# default_php (e.g. 8.4) already resolves to the "php@8.4" key, never bare "php".
# The PostgreSQL version of this computer: the installed one, else the one its Ubuntu/Debian ships
# (16 on 24.04, 18 on 26.04 — a fixed 16 could not be installed there).
_pg_ver(){
  local d; for d in /usr/lib/postgresql/*/bin/postgres; do [ -x "$d" ] && { d="${d#/usr/lib/postgresql/}"; echo "${d%%/*}"; }; done | sort -rn | head -1 | grep . && return 0
  case "$(. /etc/os-release 2>/dev/null; echo "${ID:-}${VERSION_ID:-}")" in   # known ones without the slower apt question
    ubuntu22.04) echo 14; return ;; ubuntu24.04) echo 16; return ;; ubuntu26.04) echo 18; return ;;
    debian12) echo 15; return ;; debian13) echo 17; return ;; esac
  apt-cache depends postgresql 2>/dev/null | sed -n 's/.*Depends: postgresql-\([0-9][0-9]*\)$/\1/p' | head -1 | grep . || echo 16
}
_PG_VER="$(_pg_ver)"
services() {
  sed "s/@PG@/$_PG_VER/g" <<'EOF'
php@8.6|php8.6-fpm|usr/sbin/php-fpm8.6|php
php@8.5|php8.5-fpm|usr/sbin/php-fpm8.5|php
php@8.4|php8.4-fpm|usr/sbin/php-fpm8.4|php
php@8.3|php8.3-fpm|usr/sbin/php-fpm8.3|php
php@8.2|php8.2-fpm|usr/sbin/php-fpm8.2|php
php@8.1|php8.1-fpm|usr/sbin/php-fpm8.1|php
php@8.0|php8.0-fpm|usr/sbin/php-fpm8.0|php
php@7.4|php7.4-fpm|usr/sbin/php-fpm7.4|php
nginx|nginx|usr/sbin/nginx|web
httpd|apache2|usr/sbin/apache2|web
openlitespeed|openlitespeed|usr/local/lsws/bin/lswsctrl|web
mariadb|mariadb-server|usr/sbin/mariadbd|db
mysql|mysql-server|usr/sbin/mysqld|db
postgresql@@PG@|postgresql-@PG@|usr/lib/postgresql/@PG@/bin/postgres|db
mongodb|mongodb-org-server|usr/bin/mongod|db
redis|redis-server|usr/bin/redis-server|cache
memcached|memcached|usr/bin/memcached|cache
dnsmasq|dnsmasq|usr/sbin/dnsmasq|dns
mkcert|mkcert|usr/bin/mkcert|tls
mailpit|mailpit|usr/local/bin/mailpit|mail
fnm|fnm|usr/local/bin/fnm|node
python|python3-venv|usr/bin/python3|python
EOF
}

# MariaDB and MySQL both materialise /usr/sbin/mysqld (MariaDB as a symlink → it's the `mysql` row's
# probe), so a bare -x probe can't tell them apart, and they CONFLICT on Debian/Ubuntu (only one is
# installable at a time). Decide by package via dpkg; everything else falls back to the shared probe.
# (cmd_api now calls svc_installed, so this disambiguation reaches the GUI too.)
svc_installed(){
  case "$1" in
    mariadb) dpkg-query -W -f='${Status}\n' mariadb-server  2>/dev/null | grep -q 'ok installed' ;;
    mysql)   dpkg-query -W -f='${Status}\n' 'mysql-server*' 2>/dev/null | grep -q 'ok installed' ;;
    # python3 is always there; what sites need is the package that makes virtual environments
    python)  dpkg-query -W -f='${Status}\n' python3-venv    2>/dev/null | grep -q 'ok installed' ;;
    *)       local p; p="$(svc_probe "$1")"; [ -n "$p" ] && [ -x "$BREW_PREFIX/$p" ] ;;
  esac
}

# ── Binary locators (the few brew-keg paths that BREW_PREFIX="" can't fix) ────
NGINX_BIN(){ _bh_drop_bin nginx; }
# Root + password-less mode: hand out the wrapper that runs the program as the desktop user (as-user.sh).
# If the wrapper is missing, fail closed: the path does not exist, so nothing is started as root.
# Exported here, not in the function: callers run it in $( ), where an export would be lost.
if [ "$(id -u)" = 0 ]; then export BH_DROP_USER="${USER_NAME:-}"; fi
_bh_drop_bin(){
  # What root just wrote (a new site's certificate key) must be the user's before the user's nginx reads it.
  if [ -x "/usr/sbin/$1" ] && _bh_must_drop; then _bh_own_home; echo "$_bh_engine_dir/$1-as-user"
  else echo "/usr/sbin/$1"; fi
}
# fnm installs to /usr/local/bin (not on the merged-/usr path) — the engine's $BREW_PREFIX/bin
# would resolve to /bin/fnm and report "fnm not installed".
FNM_BIN(){ local f; for f in /usr/local/bin/fnm /usr/bin/fnm; do [ -x "$f" ] && { echo "$f"; return; }; done; echo /usr/local/bin/fnm; }
# Apache on Debian/Ubuntu is the apache2 binary; it needs its APACHE_* runtime vars set.
APACHE_BIN(){ _bh_drop_bin apache2; }

# php-fpm is versioned on Debian: php-fpm8.4, php-fpm8.3, …  The bare "php" key maps
# to the configured default version.
php_fpm_bin(){
  local key="$1" v
  if [ "$key" = "php" ]; then v="$(jget default_php 8.5)"; v="${v#php@}"; else v="${key#php@}"; fi
  echo "/usr/sbin/php-fpm$v"
}

# Debian's php.ini belongs to root and is shared with PHP outside BHServe. The editor therefore works on
# BHServe's own copy per version, made from the one this version's FPM uses; fpm_start uses it when it exists.
php_ini_path(){
  local key="$1" f src bin info
  if _bh_other_user; then _bh_run_user php ini path "$key"; return; fi
  bin="$(php_fpm_bin "$key")"; [ -x "$bin" ] || die "$key not installed"
  f="$(php_own_ini "$key")"
  if [ ! -f "$f" ]; then
    # Once the copy is there it is the one that counts, so it must not start without the settings in use now.
    info="$("$bin" -i 2>/dev/null)" || die "$key does not say which php.ini it uses — nothing was changed"
    src="$(sed -n 's/^Loaded Configuration File => \(\/.*\)$/\1/p' <<<"$info" | head -1)"
    mkdir -p "$(dirname "$f")"
    if [ -n "$src" ]; then
      cat "$src" > "$f.new" && mv "$f.new" "$f" || { rm -f "$f.new"; die "$src can't be read — nothing was changed"; }
    else printf '; php.ini for %s in BHServe\n; Add your settings below.\n' "$key" > "$f"; fi
  fi
  printf '%s\n' "$f"
}

# Resolve a php key, but when resolving the DEFAULT (no explicit version) and the configured
# default isn't installed (e.g. registry default 8.4 on a release that only ships 8.5), fall back
# to the newest INSTALLED php so a `site add` without --php still gets a working pool. An EXPLICIT
# version is honoured as-is (so a deliberate choice isn't silently changed).
php_key(){
  local v="${1:-}" was_default=0
  case "$v" in ""|default) v="$(jget default_php 8.5)"; was_default=1 ;; esac
  case "$v" in php) echo php; return ;; php@*) v="${v#php@}" ;; esac
  if [ "$was_default" = 1 ] && [ ! -x "/usr/sbin/php-fpm$v" ]; then
    local nf; nf="$(ls /usr/sbin/php-fpm* 2>/dev/null | grep -oE '[0-9]+\.[0-9]+' | sort -rV | head -1)"
    [ -n "$nf" ] && v="$nf"
  fi
  echo "php@$v"
}

# ── Portable static PHP (static-php-cli · dl.static-php.dev) ──────────────────
# The hybrid fallback for PHP versions the distro/Ondřej can't provide (e.g. 8.4 on a brand-new
# Ubuntu that only ships 8.5). These are FULLY STATIC php-fpm binaries (no system libs) so they run
# on any release. We install one to /usr/local/lib/bhserve/php/<v>/php-fpm and symlink it in at the
# SAME /usr/sbin/php-fpm<v> path the distro uses — so detection, version-probe, pool rendering and
# serving all work with zero further changes.
#
# Use the 'bulk' preset, NOT 'common': the 'common' build ships pdo_mysql + mysqlnd but NOT the
# mysqli extension, and mysqli is REQUIRED by both WordPress and phpMyAdmin — i.e. the default
# stack. 'bulk' includes mysqli (verified) so the default PHP works standalone. (~29MB vs 11MB.)
_STATIC_PHP_BASE="https://dl.static-php.dev/static-php-cli/bulk"
# HTTPS-only curl flags (incl. redirects) for every download that lands a root-installed/-executed
# artifact — defence against a protocol-downgrade or http redirect MITM. Used unquoted on purpose so
# the two tokens word-split into separate args.
_CURL_HTTPS='--proto =https --proto-redir =https'
_static_php_arch(){ case "$(uname -m)" in aarch64|arm64) echo aarch64 ;; *) echo x86_64 ;; esac; }
_static_php_install(){
  local v="$1" arch file tmp bin sysdir
  # Guard: v flows into "$SUDO ln -sf …/usr/sbin/php-fpm$v" and (in the heal path) "$SUDO rm" —
  # never let anything but a bare major.minor near a privileged path.
  [[ "$v" =~ ^[0-9]+\.[0-9]+$ ]] || { no "invalid PHP version '$v'"; return 1; }
  arch="$(_static_php_arch)"
  # Never clobber a real distro php-fpm binary — if one is already at the standard path (and it's
  # not our own symlink), the distro provides this version; nothing to do.
  if [ -e "/usr/sbin/php-fpm$v" ] && ! _is_static_php "$v"; then
    ok "PHP $v already provided by the distro package"; return 0
  fi
  hdr "Installing PHP $v  (portable static build)"
  file="$(curl $_CURL_HTTPS -fsSL "$_STATIC_PHP_BASE/" 2>/dev/null \
          | grep -oE "php-$v\.[0-9]+-fpm-linux-$arch\.tar\.gz" | sort -uV | tail -1)"
  [ -n "$file" ] || { no "no portable PHP $v build available for $arch"; return 1; }
  sysdir="/usr/local/lib/bhserve/php/$v"; tmp="$(mktemp -d)"
  # --no-same-owner: don't honour uid/gid baked into the archive; -C an isolated mktemp dir, then
  # install ONLY the php-fpm we find (a hostile member elsewhere in the tree is never used).
  if curl $_CURL_HTTPS -fsSL "$_STATIC_PHP_BASE/$file" -o "$tmp/fpm.tgz" \
     && tar --no-same-owner -xzf "$tmp/fpm.tgz" -C "$tmp" 2>/dev/null \
     && bin="$(find "$tmp" -type f -name 'php-fpm' | head -1)" && [ -n "$bin" ]; then
    if $SUDO mkdir -p "$sysdir" && $SUDO install -m 0755 "$bin" "$sysdir/php-fpm" \
       && $SUDO ln -sf "$sysdir/php-fpm" "/usr/sbin/php-fpm$v"; then
      rm -rf "$tmp"; ok "PHP $v installed (portable · $file)"; return 0
    fi
    rm -rf "$tmp"; no "PHP $v could not be copied to $sysdir"; return 1
  fi
  rm -rf "$tmp"; no "portable PHP $v download/extract failed"; return 1
}
# True when php-fpm<v> is a portable static build (symlink into our lib dir), not a distro package.
_is_static_php(){ local l="/usr/sbin/php-fpm$1"; [ -L "$l" ] && readlink -f "$l" 2>/dev/null | grep -q "/usr/local/lib/bhserve/php/"; }

# ── apt helpers ──────────────────────────────────────────────────────────────
# Privileged runner (SUDO is set above: "" when already root via pkexec/sudo, else "sudo").
# Use `env` for the var: a bare "VAR=val cmd" after an EMPTY $SUDO makes bash try to RUN
# "VAR=val" as a command (the assignment prefix isn't re-recognised post-expansion).
# DPkg::Lock::Timeout=300 → wait up to 5 min for the dpkg lock (system apt-daily/unattended-
# upgrades or a previous BHServe install) instead of failing instantly with "Could not get lock".
_apt(){ $SUDO env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 -o DPkg::Lock::Timeout=300 "$@"; }
_APT_UPDATED=false
_apt_update_once(){ $_APT_UPDATED && return 0; _apt update >/dev/null 2>&1 || _apt update || true; _APT_UPDATED=true; }

_is_ubuntu(){ grep -qi ubuntu /etc/os-release 2>/dev/null; }
_codename(){ ( . /etc/os-release 2>/dev/null; echo "${VERSION_CODENAME:-stable}" ); }

# Ondřej Surý's repo provides php7.4–8.4 (+ -fpm) — the PPA on Ubuntu, deb.sury.org on Debian.
_ensure_php_repo(){
  if _is_ubuntu; then
    _php_repo_prepare
  else
    ls /etc/apt/sources.list.d/ 2>/dev/null | grep -qi sury && { _APT_UPDATED=false; return 0; }
    hdr "Adding the Sury PHP repository…"
    _apt install -y ca-certificates curl >/dev/null 2>&1 || true
    $SUDO install -d -m 0755 /usr/share/keyrings
    curl $_CURL_HTTPS -fsSL https://packages.sury.org/php/apt.gpg | $SUDO tee /usr/share/keyrings/sury-php.gpg >/dev/null
    echo "deb [signed-by=/usr/share/keyrings/sury-php.gpg] https://packages.sury.org/php/ $(_codename) main" \
      | $SUDO tee /etc/apt/sources.list.d/sury-php.list >/dev/null
  fi
  _APT_UPDATED=false
}

# Ondřej's PPA gives multi-version PHP, but only for Ubuntu releases he's built for. A brand-new
# release (e.g. 26.04 'resolute') has NO build (404) AND his older builds need older libs that the
# new release replaced — so a codename-fallback produces unmet deps. Strategy: normalise the repo to
# THIS release; if it 404s, DISABLE it and fall back to Ubuntu's own PHP (built against this release's
# libs). The default PHP version Ubuntu ships then installs cleanly; older versions need Ondřej and
# will simply report unavailable until he builds for the release.
_php_repo_prepare(){
  local cur out f; cur="$(_codename)"
  if ! ls /etc/apt/sources.list.d/ 2>/dev/null | grep -qiE 'ondrej'; then
    hdr "Adding the Ondřej PHP repository (php7.4–8.4)…"
    _apt install -y software-properties-common ca-certificates >/dev/null 2>&1 || true
    $SUDO add-apt-repository -y ppa:ondrej/php >/dev/null 2>&1 || true
  fi
  shopt -s nullglob
  # re-enable any repo we disabled before + normalise its codename to this release (undo old rewrites)
  for f in /etc/apt/sources.list.d/*ondrej*php*.bhdisabled; do $SUDO mv "$f" "${f%.bhdisabled}" 2>/dev/null || true; done
  for f in /etc/apt/sources.list.d/*ondrej*php*.sources; do $SUDO sed -i -E "s/^([[:space:]]*Suites:).*/\1 $cur/I" "$f" 2>/dev/null || true; done
  for f in /etc/apt/sources.list.d/*ondrej*php*.list;    do $SUDO sed -i -E "s#(/ubuntu)[[:space:]]+[a-z]+[[:space:]]+main#\1 $cur main#" "$f" 2>/dev/null || true; done
  shopt -u nullglob
  out="$($SUDO apt-get update 2>&1 || true)"
  if echo "$out" | grep -qiE "ondrej.*(404|does not have a Release|no Release file)"; then
    warn "Ondřej PHP has no build for '$cur' yet — using Ubuntu's own PHP packages instead"
    shopt -s nullglob
    for f in /etc/apt/sources.list.d/*ondrej*php*.sources /etc/apt/sources.list.d/*ondrej*php*.list; do
      $SUDO mv "$f" "$f.bhdisabled" 2>/dev/null || true
    done
    shopt -u nullglob
    $SUDO apt-get update >/dev/null 2>&1 || true
  fi
}

# Common PHP extension set per version (mirrors the Mac/Windows default kit).
_php_pkgs(){
  local v="$1"
  echo "php$v-cli php$v-fpm php$v-common php$v-mysql php$v-pgsql php$v-sqlite3 php$v-curl php$v-mbstring php$v-xml php$v-zip php$v-gd php$v-intl php$v-bcmath php$v-soap php$v-readline php$v-opcache php$v-imagick php$v-gmp"
}

# Stop+disable the distro's own systemd unit for a service BHServe runs itself, so its
# auto-start can't grab :80/:443/:3306 out from under us.
_disable_system_unit(){ $SUDO systemctl disable --now "$1" >/dev/null 2>&1 || true; }

# ── install / update / uninstall  (apt, replacing the brew versions) ─────────
cmd_install() {
  need_init
  [ $# -ge 1 ] || die "usage: bhserve install <svc|all>  (e.g. nginx, php@8.4, mariadb, redis, mkcert, dnsmasq)"
  local targets=()
  if [ "$1" = all ]; then
    # MariaDB is the default DB; MySQL is an explicit alternative (they conflict), so skip it in `all`.
    while IFS='|' read -r key _ _ _; do [ -n "$key" ] && [ "$key" != mysql ] && [ "$key" != mongodb ] && targets+=("$key"); done < <(services)
  else targets=("$@"); fi
  _apt_update_once
  local key pkg v failed=0
  for key in "${targets[@]}"; do
    svc_exists "$key" || { warn "unknown service: $key (skipped)"; continue; }
    if [ "${again:-}" != "$key" ] && svc_installed "$key"; then ok "$key already installed"; case "$key" in postgresql@*) _pg_user_role start ;; esac; continue; fi
    pkg="$(svc_formula "$key")"
    case "$key" in
      php@*)
        v="${key#php@}"; _ensure_php_repo
        hdr "Installing $key"
        # Hybrid: prefer the DISTRO/Ondřej package (native, apt-managed extensions, ionCube-capable).
        # Core + WordPress-essential extensions are required; the rest are best-effort (one at a time)
        # so a package not built for this release doesn't fail the whole install.
        if _apt install -y "php$v-fpm" "php$v-cli" "php$v-common" "php$v-mysql" "php$v-curl" \
                           "php$v-mbstring" "php$v-xml" "php$v-zip" "php$v-gd" "php$v-intl" 2>/dev/null; then
          local _e
          for _e in pgsql sqlite3 bcmath soap readline opcache imagick gmp; do
            _apt install -y "php$v-$_e" >/dev/null 2>&1 || true
          done
          _disable_system_unit "php$v-fpm"; ok "$key installed (distro)"
        # Fallback: a fully-static portable build — works on any release the distro/Ondřej can't cover.
        elif _static_php_install "$v"; then
          : # _static_php_install already printed success
        else
          # Version-aware guidance. static-php-cli only builds 8.0+, so anything < 8.0 (7.4, EOL) can
          # ONLY come from Ondřej/Sury on a release they've packaged — never from the static fallback.
          # When the PPA is merely NOT-PUBLISHED-YET for this release (the .bhdisabled marker we set),
          # say so: _php_repo_prepare re-probes it on EVERY install, so 7.4 starts working by itself
          # the moment Ondřej ships packages for this release — no BHServe update needed.
          if [ "${v%%.*}" -lt 8 ]; then
            if ls /etc/apt/sources.list.d/*ondrej*php*.bhdisabled >/dev/null 2>&1; then
              no "PHP $v needs the Ondřej PHP repo, which has no packages for Ubuntu '$(_codename)' yet. BHServe re-checks on every install, so this will start working as soon as they publish builds — until then PHP $v needs Ubuntu 24.04/22.04, or pick PHP 8.0+ here."
            else
              no "PHP $v is end-of-life and isn't packaged for this release — and no static build exists below 8.0. Use Ubuntu 24.04/22.04 for PHP $v, or pick PHP 8.0+ here."
            fi
          else
            no "install $key failed — no distro package for $(_codename) and no portable build for PHP $v ($(_static_php_arch)). Static builds exist for 8.0–8.5; check the version."
          fi
          failed=1
        fi
        # Adopt a freshly-installed version as the default when the configured default isn't installed.
        # default_php may be stored bare (8.4) or prefixed (php@8.4, as `config set` writes it) — strip
        # any prefix so the check doesn't become svc_installed "php@php@8.4" (always false → hijacks default).
        if svc_installed "$key"; then
          local _dp; _dp="$(jget default_php 8.5)"; _dp="${_dp#php@}"
          svc_installed "php@$_dp" 2>/dev/null \
            || { json_set default_php "$v" 2>/dev/null && info "default PHP set to $v"; }
        fi ;;
      nginx)
        hdr "Installing nginx  (apt)"
        if _apt install -y nginx; then _disable_system_unit nginx; ok "nginx installed"; else no "install nginx failed"; failed=1; fi ;;
      httpd)
        hdr "Installing apache2  (apt)"
        if _apt install -y apache2 libapache2-mod-fcgid; then _disable_system_unit apache2; ok "apache2 installed"; else no "install apache2 failed"; failed=1; fi ;;
      openlitespeed)
        if ols_install; then ok "openlitespeed installed"; else no "install openlitespeed failed"; failed=1; fi ;;
      mariadb|mysql)
        # mysql-server and mariadb-server conflict on Debian/Ubuntu — installing one makes apt REMOVE
        # the other. Warn so the swap (and any data migration in /var/lib/mysql) isn't a surprise.
        case "$key" in
          mysql)   svc_installed mariadb && warn "MariaDB is installed — installing MySQL will replace it (apt removes mariadb-server; data in /var/lib/mysql may need migration)." ;;
          mariadb) svc_installed mysql   && warn "MySQL is installed — installing MariaDB will replace it (apt removes mysql-server)." ;;
        esac
        hdr "Installing $pkg  (apt)"
        if _apt install -y "$pkg"; then
          $SUDO systemctl start "$key" >/dev/null 2>&1 || true
          _db_open_root "$key"
          $SUDO systemctl disable "$key" >/dev/null 2>&1 || true   # no autostart; BHServe starts it on demand
          ok "$key installed"
        else no "install $key failed"; failed=1; fi ;;
      fnm)
        hdr "Installing fnm (Node version manager)"
        _apt install -y unzip curl >/dev/null 2>&1 || true
        # mktemp (not a predictable /tmp/bh-fnm) — avoids a symlink/TOCTOU race on the shared /tmp.
        local _ft _fz=fnm-linux; _ft="$(mktemp -d)"
        case "$(uname -m)" in aarch64|arm64) _fz=fnm-arm64 ;; armv7*|armhf|arm) _fz=fnm-arm32 ;; esac
        if curl $_CURL_HTTPS -fsSL "https://github.com/Schniz/fnm/releases/latest/download/$_fz.zip" -o "$_ft/fnm.zip" \
           && unzip -o "$_ft/fnm.zip" -d "$_ft" >/dev/null 2>&1 \
           && $SUDO install -m 0755 "$_ft/fnm" /usr/local/bin/fnm; then
          rm -rf "$_ft"; ok "fnm installed"
        else rm -rf "$_ft"; no "install fnm failed"; failed=1; fi ;;
      mailpit)
        hdr "Installing Mailpit"
        # `install` puts a new file in place, so this also works while Mailpit is running (an update).
        local _mt; _mt="$(mktemp -d)"
        if curl $_CURL_HTTPS -fsSL "https://github.com/axllent/mailpit/releases/latest/download/mailpit-linux-$(dpkg --print-architecture).tar.gz" -o "$_mt/m.tar.gz" \
           && tar -xzf "$_mt/m.tar.gz" -C "$_mt" mailpit \
           && $SUDO install -o root -g root -m 0755 "$_mt/mailpit" /usr/local/bin/mailpit; then
          rm -rf "$_mt"; ok "mailpit installed"; _mailpit_unit
        else rm -rf "$_mt"; no "install mailpit failed (download blocked?)"; failed=1; fi ;;
      postgresql@*)
        hdr "Installing $pkg  (apt)"
        if _apt install -y "$pkg"; then ok "$key installed"; _pg_user_role start; _disable_system_unit postgresql; else no "install $key failed"; failed=1; fi ;;
      mongodb)
        hdr "Installing MongoDB $MONGO_SERIES  (from MongoDB's own apt repository)"
        if _mongo_repo && _apt install -y "$pkg"; then
          _disable_system_unit mongod; ok "mongodb installed"
          if helper_installed; then _bh_write_sudoers "$USER_NAME" || true; fi   # start/stop without a password too
          mongo_setup
        else no "install mongodb failed"; failed=1; fi ;;
      mkcert)
        hdr "Installing mkcert + NSS tools  (apt)"
        if _apt install -y mkcert libnss3-tools; then ok "mkcert installed"; _bh_ca_trust || true; else no "install mkcert failed"; failed=1; fi ;;
      *)
        hdr "Installing $key  ($pkg)"
        if _apt install -y "$pkg"; then ok "$key installed"; else no "install $key failed"; failed=1; fi ;;
    esac
    # Truth-check: even if apt returned 0, confirm the binary is actually present.
    case "$key" in fnm|mailpit) ;; *) svc_installed "$key" || { no "$key did not install (binary missing)"; failed=1; } ;; esac
  done
  return $failed
}

cmd_update() {
  need_init; [ $# -ge 1 ] || die "usage: bhserve update <svc|all>"
  _apt_update_once
  local targets=()
  if [ "$1" = all ]; then
    while IFS='|' read -r key _ _ _; do [ -n "$key" ] && svc_installed "$key" && targets+=("$key"); done < <(services)
  else targets=("$@"); fi
  local key role bad failed=0
  for key in "${targets[@]}"; do
    svc_exists "$key" || { warn "unknown service: $key"; failed=1; continue; }
    svc_installed "$key" || { warn "$key not installed"; failed=1; continue; }
    role="$(svc_role "$key")"; bad=0
    hdr "Updating $key → latest"
    case "$key" in
      php@*)
        if _is_static_php "${key#php@}"; then _static_php_install "${key#php@}"   # re-fetch newest static patch
        else _ensure_php_repo; _apt install -y --only-upgrade $(_php_pkgs "${key#php@}") 2>&1 | tail -2; fi || bad=1 ;;
      # These two come from their makers, not from apt: installing is updating.
      fnm|mailpit) local again="$key"; cmd_install "$key" || bad=1; again="" ;;
      *)     _apt install -y --only-upgrade "$(svc_formula "$key")" 2>&1 | tail -2 || bad=1 ;;
    esac
    if [ "$bad" = 1 ]; then no "$key was not updated (the message is above)"; failed=1; continue; fi
    # Restart BHServe's own running instance onto the new binary so sites keep working.
    case "$role" in
      php) if fpm_running "$key"; then fpm_stop "$key" >/dev/null 2>&1 || true; fpm_start "$key" >/dev/null 2>&1 || bad=1; fi ;;
      web) if [ "$key" = nginx ] && nginx_running; then nginx_restart >/dev/null 2>&1 || bad=1; fi
           if [ "$key" = httpd ] && apache_running; then apache_stop >/dev/null 2>&1 || true; apache_start >/dev/null 2>&1 || bad=1; fi ;;
      db|cache|mail) if brew_svc_running "$key"; then brew_svc stop "$key" >/dev/null 2>&1 || true; sleep 1; brew_svc start "$key" >/dev/null 2>&1 || bad=1; fi ;;
    esac
    if [ "$bad" = 1 ]; then no "$key was updated, but did not start again"; failed=1; continue; fi
    ok "$key updated"
  done
  return $failed
}

cmd_uninstall() {
  need_init; [ $# -ge 1 ] || die "usage: bhserve uninstall <svc>"
  local key pkg failed=0
  for key in "$@"; do
    svc_exists "$key" || { warn "unknown service: $key"; continue; }
    svc_installed "$key" || { warn "$key not installed"; continue; }
    # Portable static PHP: not an apt package — drop the symlink + the lib dir.
    if [[ "$key" == php@* ]] && _is_static_php "${key#php@}"; then
      hdr "Uninstalling $key  (portable build)"
      svc_stop_any "$key"
      $SUDO rm -f "/usr/sbin/php-fpm${key#php@}"
      $SUDO rm -rf "/usr/local/lib/bhserve/php/${key#php@}"
      ok "$key uninstalled"; continue
    fi
    # These two are single programs BHServe put there, not apt packages.
    case "$key" in fnm|mailpit)
      hdr "Uninstalling $key"
      svc_stop_any "$key"
      if [ "$key" = mailpit ]; then
        $SUDO systemctl disable mailpit >/dev/null 2>&1 || true
        $SUDO rm -f /etc/systemd/system/mailpit.service; $SUDO systemctl daemon-reload >/dev/null 2>&1 || true
      fi
      if $SUDO rm -f "/usr/local/bin/$key" && ! svc_installed "$key"; then ok "$key uninstalled"; else no "uninstall $key failed"; failed=1; fi
      continue ;;
    esac
    pkg="$(svc_formula "$key")"
    hdr "Uninstalling $key  (apt remove $pkg)"
    svc_stop_any "$key"
    if _apt remove -y "$pkg"; then ok "$key uninstalled"; else no "uninstall $key failed"; failed=1; fi
  done
  return $failed
}

# ── Service control for DB / cache / mail = systemd (the `brew services` analog) ──
# BHServe runs nginx + php-fpm itself; everything else is a distro daemon we toggle.
_systemd_unit(){
  case "$1" in
    mariadb)         echo mariadb ;;
    mysql)           echo mysql ;;
    postgresql@*)    echo postgresql ;;
    mongodb)         echo mongod ;;
    redis)           echo redis-server ;;
    memcached)       echo memcached ;;
    dnsmasq)         echo dnsmasq ;;
    *)               echo "$1" ;;
  esac
}
brew_svc(){ # action key
  local action="$1" key="$2" unit; unit="$(_systemd_unit "$key")"
  if $SUDO systemctl "$action" "$unit" >/dev/null 2>&1; then ok "$key $action"
  else
    no "$key $action failed — see: journalctl -u $unit"
    if [ "$action" = start ]; then return 1; fi   # the app shows a failed start only when we say so
    return 0
  fi
  case "$action:$key" in start:mongodb) mongo_started || return 1 ;; esac
}

# Mailpit ships no systemd unit — its install script only drops the binary. Write a system
# unit so start/stop/enable + the api status shim all work via systemctl like every other
# daemon. Binds loopback only: SMTP 127.0.0.1:1025, web UI 127.0.0.1:8025 (nginx proxies it).
_mailpit_unit(){
  local unit=/etc/systemd/system/mailpit.service
  $SUDO tee "$unit" >/dev/null <<'UNIT'
[Unit]
Description=Mailpit (BHServe mail catcher)
After=network.target

[Service]
Type=simple
ExecStart=/usr/local/bin/mailpit --smtp 127.0.0.1:1025 --listen 127.0.0.1:8025
Restart=on-failure
DynamicUser=yes

[Install]
WantedBy=multi-user.target
UNIT
  $SUDO systemctl daemon-reload >/dev/null 2>&1 || true
  ok "mailpit systemd unit installed"
}
# Called by the shared mailpit_setup — create the unit if an earlier install predates it.
mailpit_platform_setup(){ [ -f /etc/systemd/system/mailpit.service ] || _mailpit_unit; }

# Distro MariaDB/MySQL socket (Debian/Ubuntu) — used as the fall-back when the server can't be
# queried and no socket file is present yet (the shared default /tmp/mysql.sock is macOS-only).
db_default_socket(){ echo /run/mysqld/mysqld.sock; }

# cloudflared (Cloudflare quick tunnels). Installed under the USER-owned config root (~/.bhserve/bin),
# NOT /usr/local/bin — because `tunnel` is not a privileged verb (the GUI runs it without pkexec), so
# the auto-install on first share must not need sudo. cloudflared_installed() (shared) -x's this path.
cloudflared_bin(){ echo "$BH_HOME/bin/cloudflared"; }

# Install cloudflared from Cloudflare's official static binary (no apt repo/account/sudo needed).
# Called by the shared cmd_tunnel/tunnel_start, so the GUI "Share publicly" auto-installs on first use.
cloudflared_install(){
  local arch url bin tmp
  case "$(uname -m)" in aarch64|arm64) arch=arm64 ;; armv7*|armhf|arm) arch=arm ;; *) arch=amd64 ;; esac
  url="https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-$arch"
  bin="$(cloudflared_bin)"; tmp="$(mktemp)"
  hdr "Installing cloudflared  (linux-$arch)"
  mkdir -p "$(dirname "$bin")"
  if curl $_CURL_HTTPS -fsSL "$url" -o "$tmp" && [ -s "$tmp" ]; then
    install -m 0755 "$tmp" "$bin"; rm -f "$tmp"   # ~/.bhserve is user-owned → no sudo
    cloudflared_installed && { ok "cloudflared installed ($bin)"; return 0; } || { no "cloudflared install failed"; return 1; }
  fi
  rm -f "$tmp"; no "cloudflared download failed (network blocked?)"; return 1
}

# php-fpm<v> binary path for a version (portable symlink or distro), else its cli, else "".
_php_bin_for(){
  local v="$1"; local b="/usr/sbin/php-fpm$v"
  [ -x "$b" ] && { echo "$b"; return; }
  command -v "php$v" 2>/dev/null
}
# True when the given PHP version exposes the mysqli extension.
_php_has_mysqli(){ local b; b="$(_php_bin_for "$1")"; [ -n "$b" ] && "$b" -m 2>/dev/null | grep -i '^mysqli$' >/dev/null; }

# Ensure the DEFAULT/requested PHP itself has mysqli (required by WordPress + phpMyAdmin). We heal
# the SAME version in place — never fall back to a different php the user may not have installed;
# the default stack must work standalone. Distro PHP → apt php<v>-mysql; portable static PHP →
# refetch (the source is the 'bulk' preset, which includes mysqli). All messages go to stderr;
# only the php key is printed on stdout.
db_ext_ensure(){
  local want="${1:-default}"
  case "$want" in default|"") want="$(jget default_php 8.5)";; esac
  want="${want#php@}"
  # $want reaches "$SUDO rm /usr/sbin/php-fpm$want" below — accept only a bare major.minor.
  [[ "$want" =~ ^[0-9]+\.[0-9]+$ ]] || { printf 'php@%s\n' "$want"; return 0; }
  if _php_has_mysqli "$want"; then printf 'php@%s\n' "$want"; return 0; fi
  {
    if _is_static_php "$want"; then
      # A static 'common' build lacks mysqli and can't load it as a .so — refetch the full
      # (bulk) build for this version, which has it compiled in. Force a re-download by clearing
      # our symlink first (else _static_php_install may short-circuit).
      hdr "PHP $want is missing mysqli — refetching a fuller portable build"
      $SUDO rm -f "/usr/sbin/php-fpm$want" "/usr/local/lib/bhserve/php/$want/php-fpm" 2>/dev/null || true
      _static_php_install "$want" || warn "refetch failed — could not add mysqli to PHP $want"
    else
      hdr "Adding the MySQL PHP extension (php$want-mysql)"
      _apt_update_once
      if _apt install -y "php$want-mysql"; then
        $SUDO phpenmod -v "$want" mysqli pdo_mysql >/dev/null 2>&1 || true
        ok "php$want-mysql installed (mysqli + pdo_mysql)"
      else warn "could not install php$want-mysql — phpMyAdmin needs mysqli"; fi
    fi
    fpm_running "php@$want" && { fpm_stop "php@$want" >/dev/null 2>&1; fpm_start "php@$want" >/dev/null 2>&1; } || true
  } >&2
  printf 'php@%s\n' "$want"
}

# Resolve a brew formula OR a BHServe service key to its systemd unit name.
_unit_for(){
  case "$1" in
    mariadb|mariadb-server)  echo mariadb ;;
    mysql|mysql-server)      echo mysql ;;
    postgresql*|postgres)    echo postgresql ;;
    mongodb*)                echo mongod ;;
    redis|redis-server)      echo redis-server ;;
    memcached)               echo memcached ;;
    dnsmasq)                 echo dnsmasq ;;
    mailpit)                 echo mailpit ;;
    *)                       echo "$1" ;;
  esac
}

# cmd_api builds the db/cache/mail "running" flag from `brew services list` output (empty on
# Linux → everything looked stopped). Also, shared code calls `brew services start|stop <formula>`
# directly (e.g. mailpit_setup) — on Linux route those to systemctl. Shim `brew services …`:
brew(){
  [ "${1:-}" = services ] || return 0
  local sub="${2:-}"
  case "$sub" in
    list)
      local key formula _p role unit
      while IFS='|' read -r key formula _p role; do
        case "$role" in
          db|cache|mail)
            svc_installed "$key" || continue   # don't report state for a not-really-installed engine
            unit="$(_systemd_unit "$key")"
            if systemctl is-active --quiet "$unit" 2>/dev/null; then echo "$formula started"; else echo "$formula stopped"; fi ;;
        esac
      done < <(services) ;;
    start|stop|restart)
      local unit; unit="$(_unit_for "${3:-}")"
      $SUDO systemctl "$sub" "$unit" >/dev/null 2>&1 || true ;;
  esac
  return 0
}
# dnsmasq status on Linux. BHServe-Linux resolves *.test via a managed /etc/hosts block by
# default (systemd-resolved owns 127.0.0.53:53), so dnsmasq is an OPTIONAL wildcard enhancement,
# not a required daemon — Ubuntu even ships dnsmasq-base with no running unit. Treat it like
# mkcert/fnm: "active" once installed, but still report the live daemon if one IS running.
dnsmasq_running(){
  pgrep -x dnsmasq >/dev/null 2>&1 && return 0
  systemctl is-active --quiet dnsmasq 2>/dev/null && return 0
  svc_installed dnsmasq
}

# Called in places with either the service key or the brew formula; match on the unit.
brew_svc_running(){
  local arg="$1" unit
  case "$arg" in
    mariadb-server) unit=mariadb ;;
    mysql-server)   unit=mysql ;;
    postgresql-*)   unit=postgresql ;;
    mongodb*)       unit=mongod ;;
    redis-server)   unit=redis-server ;;
    *)              unit="$(_systemd_unit "$arg")" ;;
  esac
  systemctl is-active --quiet "$unit"
}

# ── doctor (Linux flavour: detect system daemons squatting on our ports) ─────
cmd_doctor() {
  hdr "BHServe doctor  (Linux / apt)"
  command -v apt-get >/dev/null && ok "apt: $(apt-get --version | head -1)" || no "apt-get not found"
  systemctl is-system-running >/dev/null 2>&1 && ok "systemd is running" || warn "systemd not the init system (some features need it)"
  hdr "Installed services"
  local key _f _p _r
  while IFS='|' read -r key _f _p _r; do
    [ -n "$key" ] || continue
    svc_installed "$key" && ok "$key  ($(probe_version "/$(svc_probe "$key")" 2>/dev/null || echo installed))" || true
  done < <(services)
  hdr "Port / daemon conflicts"
  local p
  for p in 80 443 3306 53; do
    if ss -ltnH "( sport = :$p )" 2>/dev/null | grep -q .; then
      info "something is listening on :$p"
    fi
  done
  systemctl is-enabled --quiet nginx 2>/dev/null   && warn "the distro 'nginx' unit is enabled — BHServe runs its own; run: sudo systemctl disable --now nginx"
  systemctl is-enabled --quiet apache2 2>/dev/null && warn "the distro 'apache2' unit is enabled — disable it: sudo systemctl disable --now apache2"
  systemctl is-active  --quiet systemd-resolved 2>/dev/null && info "systemd-resolved owns 127.0.0.53:53 — BHServe uses /etc/hosts for *.test by default (wildcard dnsmasq is opt-in)"
}

# ── DNS for *.test on Linux  (hosts-file default; wildcard is opt-in) ─────────
# Ubuntu owns 127.0.0.53:53 (systemd-resolved), so the robust, daemonless default is a
# managed block in /etc/hosts — one line per BHServe domain, rewritten from the live
# vhosts on every change. We override maybe_reload_nginx (called by EVERY add/rm/secure/
# node/py path) so /etc/hosts stays in sync with no edits to the shared engine.
HOSTS_BEGIN="# BHSERVE-START (managed — do not edit; rewritten on site changes)"
HOSTS_END="# BHSERVE-END"

# All domains currently served (server_name lines across every vhost, minus the catch-all).
_bh_all_domains(){   # no site at all is a normal answer: the last address must go then too
  local f all="" d
  for f in "$BH_HOME"/nginx/sites/*.conf; do
    [ -f "$f" ] || continue
    d="$(vhost_domains "$f")" || return 1
    all="$all$d"$'\n'
  done
  printf '%s' "$all" | sed '/^$/d' | sort -u
}

# Rewrite the managed block in /etc/hosts to exactly the current domain set (idempotent).
hosts_sync_all(){
  local want block line
  want="$(_bh_all_domains)" || { warn "skipped /etc/hosts sync — a site's nginx file can't be read"; return 0; }
  block="$HOSTS_BEGIN"$'\n'
  while IFS= read -r line; do [ -n "$line" ] && block+="127.0.0.1 $line"$'\n'; done <<<"$want"
  block+="$HOSTS_END"
  # Current managed block (if any) — skip the rewrite when nothing changed (no sudo prompt).
  local cur=""
  if grep -qF "$HOSTS_BEGIN" /etc/hosts 2>/dev/null; then
    cur="$(awk -v b="$HOSTS_BEGIN" -v e="$HOSTS_END" '$0==b{f=1} f{print} $0==e{f=0}' /etc/hosts)"
  fi
  [ "$cur" = "$block" ] && return 0
  local tmp; tmp="$(mktemp)"
  # everything OUTSIDE the managed block, then append the fresh block
  awk -v b="$HOSTS_BEGIN" -v e="$HOSTS_END" '$0==b{s=1} !s{print} $0==e{s=0}' /etc/hosts > "$tmp" 2>/dev/null || true
  # SAFETY: never clobber /etc/hosts with just our block — the remainder must still carry a
  # loopback entry (it always does on a real system). If not, the read failed → abort.
  if ! grep -qiE '^[[:space:]]*(127\.0\.0\.1|::1)[[:space:]]' "$tmp"; then
    warn "skipped /etc/hosts sync — existing file looks unreadable/empty (left untouched)"
    rm -f "$tmp"; return 0
  fi
  # drop trailing blank lines, then the block
  sed -e :a -e '/^\n*$/{$d;N;ba}' "$tmp" > "$tmp.2" 2>/dev/null && mv "$tmp.2" "$tmp"
  printf '%s\n%s\n' "$(cat "$tmp")" "$block" | $SUDO tee /etc/hosts >/dev/null && \
    info "synced /etc/hosts ($(printf '%s' "$want" | grep -c . ) domain(s))"
  rm -f "$tmp" "$tmp.2" 2>/dev/null || true
}

# Override: keep /etc/hosts in lock-step, then do the normal reload. Regular site_add/rm
# go through here; in non-tty (GUI) mode it still syncs hosts before deferring the reload.
maybe_reload_nginx(){
  hosts_sync_all
  # ALWAYS (re)load nginx when a site changes — the GUI runs us non-interactively. And if
  # nginx is down, START it (else the new site 502s / doesn't load at all).
  if nginx_running; then
    nginx_reload
  else
    nginx_start >/dev/null 2>&1 && ok "nginx started" || warn "start nginx to serve the site (bhserve start nginx)"
  fi
}

# nodesite/pysite add + `secure` call nginx_reload DIRECTLY (not via maybe_reload_nginx), so sync
# /etc/hosts here too — this is the real choke point every reload passes through. hosts_sync_all is
# idempotent (no-op + no sudo when nothing changed), so double calls are free.
# The reload/restart logic itself lives in the shared _nginx_reload_core so the "never restart onto
# a broken config" guards can't drift between the two copies.
nginx_reload(){
  hosts_sync_all
  _nginx_reload_core || return $?
  sleep 0.5   # nginx answers from the old config for a moment: a site opened at once got another site's certificate
}

# `bhserve dns` — default: (re)sync /etc/hosts for all sites. `bhserve dns wildcard` —
# opt-in true *.test via a dnsmasq + systemd-resolved drop-in (experimental on desktops).
cmd_dns() {
  need_init
  local mode="${1:-hosts}"
  case "$mode" in
    hosts|"")
      hdr "DNS: /etc/hosts mode (default)"
      hosts_sync_all
      ok "all BHServe domains point to 127.0.0.1 via /etc/hosts"
      info "for true wildcard *.$(jget tld test): bhserve dns wildcard" ;;
    wildcard)
      hdr "DNS: wildcard *.$(jget tld test) via dnsmasq + systemd-resolved"
      svc_installed dnsmasq || die "dnsmasq not installed — run: bhserve install dnsmasq"
      local tld; tld="$(jget tld test)"
      # dnsmasq on a private loopback (avoids resolved's 127.0.0.53:53) answering *.tld.
      $SUDO mkdir -p /etc/dnsmasq.d
      printf 'no-resolv\nlisten-address=127.0.0.54\nbind-interfaces\naddress=/%s/127.0.0.1\n' "$tld" \
        | $SUDO tee /etc/dnsmasq.d/bhserve.conf >/dev/null
      $SUDO systemctl restart dnsmasq 2>/dev/null || $SUDO systemctl start dnsmasq 2>/dev/null || true
      # route .tld lookups to that dnsmasq via a resolved drop-in
      $SUDO mkdir -p /etc/systemd/resolved.conf.d
      printf '[Resolve]\nDNS=127.0.0.54\nDomains=~%s\n' "$tld" \
        | $SUDO tee /etc/systemd/resolved.conf.d/bhserve.conf >/dev/null
      $SUDO systemctl restart systemd-resolved 2>/dev/null || true
      ok "wildcard *.$tld → 127.0.0.1 (dnsmasq on 127.0.0.54, routed via systemd-resolved)"
      info "test:  getent hosts anything.$tld" ;;
    *) die "usage: bhserve dns [hosts|wildcard]" ;;
  esac
}

# ── Start-at-login = a SYSTEM systemd unit + a per-user tray autostart ────────
# The services need ROOT to start (nginx/apache on :80/:443, systemctl for the DBs), so a
# `systemctl --user` unit (≤1.0.49) could never actually start them at login — it just hit an
# invisible password prompt and did nothing. The working design (parity with the macOS launch
# daemon / Windows service): a SYSTEM unit runs `start all` as root at BOOT (workers still drop
# to the desktop user via BHSERVE_OWNER_UID), and a user autostart .desktop shows the tray at
# login. This verb runs PRIVILEGED (pkexec) — and there's no enable/is-enabled mismatch: enable
# (root) and the api's unprivileged `systemctl is-enabled` both read the same SYSTEM state.
_loginitem_unit(){ echo /etc/systemd/system/bhserve.service; }
_loginitem_autostart(){ echo "$HOME/.config/autostart/com.biswashost.bhserve-tray.desktop"; }
loginitem_enabled(){ systemctl is-enabled bhserve.service >/dev/null 2>&1; }
# Retire the ≤1.0.49 per-user unit so it can't double-run `start all`. Bus-free removal (unit
# file + WantedBy symlink) always works; the user-bus disable is best-effort on top.
_loginitem_retire_user_unit(){
  if [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ]; then
    XDG_RUNTIME_DIR="/run/user/$(id -u "$USER_NAME")" runuser -u "$USER_NAME" -- \
      systemctl --user disable bhserve.service >/dev/null 2>&1 || true
  else
    systemctl --user disable bhserve.service >/dev/null 2>&1 || true
  fi
  rm -f "$HOME/.config/systemd/user/bhserve.service" \
        "$HOME/.config/systemd/user/default.target.wants/bhserve.service" 2>/dev/null || true
  # Not `loginctl disable-linger`: that is a setting of the whole account, other services may rely on it.
}
cmd_loginitem(){
  local sub="${1:-status}" unit auto; unit="$(_loginitem_unit)"; auto="$(_loginitem_autostart)"
  local engine="${_bh_engine_dir:-$(dirname "$(readlink -f "$0")")}/bhserve"
  case "$sub" in
    enable)
      [ "$(id -u)" = 0 ] || die "start-at-login needs admin — run: sudo bhserve loginitem enable"
      _loginitem_retire_user_unit
      # bake the desktop user's uid into the unit: at boot there is no PKEXEC_UID/SUDO_UID,
      # so the engine reads BHSERVE_OWNER_UID to run workers/sockets as the user (not root).
      local owner_uid; owner_uid="${_ru:-$(id -u "${USER_NAME:-$(id -un)}")}"
      # With password-less control the whole stack runs as the user, at boot too — otherwise boot
      # would leave a root-owned nginx/php-fpm that the user could not stop without a password.
      local run_as=""
      if _bh_rootless; then run_as="User=$USER_NAME"$'\n'"Environment=BHSERVE_GUI=1"$'\n'; fi
      cat > "$unit" <<UNIT
[Unit]
Description=BHServe — start local web services at boot
After=network.target
Wants=network.target

[Service]
Type=oneshot
RemainAfterExit=yes
${run_as}Environment=BHSERVE_OWNER_UID=$owner_uid
Environment=BHSERVE_HOME=$BH_HOME
ExecStart=/bin/bash $engine start all
ExecStop=/bin/bash $engine stop all

[Install]
WantedBy=multi-user.target
UNIT
      systemctl daemon-reload >/dev/null 2>&1 || true
      systemctl enable bhserve.service >/dev/null 2>&1 && ok "start-at-boot enabled (system service)" || warn "couldn't enable the system service"
      # tray at login: per-user autostart entry launching the GUI hidden-to-tray.
      mkdir -p "$(dirname "$auto")"
      cat > "$auto" <<DESK
[Desktop Entry]
Type=Application
Name=BHServe (tray)
Comment=Show the BHServe tray icon at login
Exec=bhserve-gui --background
Icon=com.biswashost.bhserve
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Development;
DESK
      # written by root (pkexec) into the USER's config — hand it back to them.
      if [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ]; then
        chown "$USER_NAME":"$GROUP_NAME" "$auto" "$(dirname "$auto")" 2>/dev/null || true
      fi
      ok "tray will appear at login"
      ;;
    disable)
      [ "$(id -u)" = 0 ] || die "start-at-login needs admin — run: sudo bhserve loginitem disable"
      # NOT `disable --now`: --now would run ExecStop (`stop all`) and kill the user's
      # RUNNING services just for turning the login toggle off.
      systemctl disable bhserve.service >/dev/null 2>&1 || true
      rm -f "$unit"; systemctl daemon-reload >/dev/null 2>&1 || true
      rm -f "$auto" 2>/dev/null || true
      _loginitem_retire_user_unit
      ok "start-at-login disabled" ;;
    status) loginitem_enabled && echo enabled || echo disabled ;;
    *) die "usage: bhserve loginitem {enable|disable|status}" ;;
  esac
}

# ── Password-less control (Linux) ─────────────────────────────────────────────
# One admin approval, then start/stop/restart never ask again. Nothing of BHServe's own runs as root
# for this: ports from 80 up are opened to normal users (net.ipv4.ip_unprivileged_port_start), so
# nginx, Apache and PHP run entirely as the desktop user. The only sudo rule left is "start / stop /
# restart these exact distro services" (databases, cache, mail). It replaces the ≤2.0.0 rule that let
# the user run nginx as root, which with a user-editable config was as good as full root.
# Installs, new sites (/etc/hosts) and certificates still ask.
BH_PORT_CONF="/etc/sysctl.d/60-bhserve.conf"
_bh_target_uid(){ if [ "$(id -u)" = 0 ]; then echo "${_ru:-0}"; else id -u; fi; }
_bh_port_floor(){ cat /proc/sys/net/ipv4/ip_unprivileged_port_start 2>/dev/null || echo 1024; }
_bh_rootless(){
  [ -r "$BH_PORT_CONF" ] && grep -qx "# bhserve-user-uid=$(_bh_target_uid)" "$BH_PORT_CONF" 2>/dev/null \
    && [ "$(_bh_port_floor)" -le 80 ]
}
needs_root_ports(){ local h; h="$(jget http_port 80)"; [ "$h" -lt "$(_bh_port_floor)" ]; }
helper_installed(){ _bh_rootless; }

_bh_own_home(){ chown -hR "$USER_NAME":"$GROUP_NAME" "$BH_HOME" 2>/dev/null || true; }
# True when we are root but the user's own processes must stay the user's.
_bh_must_drop(){ [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ] && _bh_rootless; }
_bh_run_user(){
  _bh_own_home
  runuser -u "$USER_NAME" -- env HOME="$HOME" BHSERVE_HOME="$BH_HOME" BHSERVE_GUI=1 /bin/bash "$_bh_self" "$@" </dev/null
}
eval "$(declare -f nginx_start | sed '1s/^nginx_start/_bh_shared_nginx_start/')"
nginx_start(){ if _bh_must_drop; then _bh_run_user start nginx; else _bh_shared_nginx_start; fi; }
eval "$(declare -f fpm_start | sed '1s/^fpm_start/_bh_shared_fpm_start/')"
fpm_start(){ if _bh_must_drop; then _bh_run_user start "$1"; else _bh_shared_fpm_start "$1"; fi; }
eval "$(declare -f apache_start | sed '1s/^apache_start/_bh_shared_apache_start/')"
apache_start(){ if _bh_must_drop; then _bh_run_user start httpd; else _bh_shared_apache_start; fi; }

eval "$(declare -f nginx_stop | sed '1s/^nginx_stop/_bh_shared_nginx_stop/')"
nginx_stop(){ if _bh_must_drop; then _bh_run_user stop nginx; else _bh_shared_nginx_stop; fi; }
eval "$(declare -f fpm_stop | sed '1s/^fpm_stop/_bh_shared_fpm_stop/')"
fpm_stop(){ if _bh_must_drop; then _bh_run_user stop "$1"; else _bh_shared_fpm_stop "$1"; fi; }

# Stop web + PHP whoever owns them, so they can come back under the right user. By signal only: root
# must not run nginx/apache on the user's config, nor trust a pid file the user can write.
_bh_stop_web(){
  local pat="nginx: master.*$BH_HOME/nginx/nginx.conf|php-fpm: master.*$BH_HOME/|apache2 -f $BH_HOME/" i=0
  pkill -TERM -f "$pat" 2>/dev/null || true
  while pgrep -f "$pat" >/dev/null 2>&1 && [ "$i" -lt 100 ]; do i=$((i+1)); sleep 0.1; done
  if pgrep -f "$pat" >/dev/null 2>&1; then pkill -KILL -f "$pat" 2>/dev/null || true; sleep 0.5; fi
  rm -f "$BH_HOME"/run/nginx.pid "$BH_HOME"/run/httpd.pid "$BH_HOME"/run/php-*.pid 2>/dev/null || true
}
_bh_port_previous(){ [ -r "$BH_PORT_CONF" ] || return 0; sed -n 's/^# previous=\([0-9]*\)$/\1/p' "$BH_PORT_CONF" | head -1; }
_bh_port_owner(){ [ -r "$BH_PORT_CONF" ] || return 0; sed -n 's/^# bhserve-user-uid=\([0-9]*\)$/\1/p' "$BH_PORT_CONF" 2>/dev/null | head -1; }
_bh_sudoers(){
  local u="$1" sc unit cmds=""; sc="$(command -v systemctl)"
  for unit in mariadb mysql postgresql mongod redis-server memcached mailpit; do
    cmds+="${cmds:+, }$sc start $unit, $sc stop $unit, $sc restart $unit"
  done
  printf '# BHServe — let %s start/stop only these services without a password.\n# Remove with: sudo bhserve helper uninstall\n%s ALL=(root) NOPASSWD: %s\n' "$u" "$u" "$cmds"
}
# A rule from before MongoDB was supported: write it again. Only for the user it already belongs to.
_bh_write_sudoers(){
  local u="$1" tmp; [ "$(id -u)" = 0 ] && [[ "$u" =~ ^[A-Za-z_][A-Za-z0-9_.-]*$ ]] && grep -q "^$u ALL=" "$SUDOERS_FILE" 2>/dev/null || return 0
  tmp="$(mktemp)"; _bh_sudoers "$u" > "$tmp"
  if visudo -cf "$tmp" >/dev/null 2>&1; then install -m 0440 -o root -g root "$tmp" "$SUDOERS_FILE"; fi
  rm -f "$tmp"
}
helper_install(){
  [ "$(id -u)" = 0 ] || die "needs admin — run: sudo bhserve helper install"
  local u="${USER_NAME:-}" uid tmp was=0
  uid="$(_bh_target_uid)"
  [ -n "$u" ] && [ "$u" != root ] && [ "$uid" != 0 ] || die "could not determine the desktop user"
  [[ "$u" =~ ^[A-Za-z_][A-Za-z0-9_.-]*$ ]] || die "user name '$u' can't be used in a sudo rule"
  local owner; owner="$(_bh_port_owner)"
  if [ -n "$owner" ] && [ "$owner" != "$uid" ] && getent passwd "$owner" >/dev/null; then
    die "password-less control is already set up for $(getent passwd "$owner" | cut -d: -f1) — it works for one user per computer"
  fi
  command -v systemctl >/dev/null || die "systemd is needed for password-less control"
  tmp="$(mktemp)"; _bh_sudoers "$u" > "$tmp"
  visudo -cf "$tmp" >/dev/null 2>&1 || { rm -f "$tmp"; die "sudoers validation failed — not installed"; }
  if nginx_running; then was=1; fi
  local floor; floor="$(_bh_port_previous)"; floor="${floor:-$(_bh_port_floor)}"
  printf '# BHServe — lets nginx run as your own user on ports 80/443 (no root, no password).\n# Remove with: sudo bhserve helper uninstall\n# bhserve-user-uid=%s\n# previous=%s\nnet.ipv4.ip_unprivileged_port_start = 80\n' "$uid" "$floor" > "$BH_PORT_CONF"
  chmod 0644 "$BH_PORT_CONF"
  sysctl -q -p "$BH_PORT_CONF" >/dev/null 2>&1 || true
  # Checked before anything is stopped, so a refusal leaves the running sites alone.
  _undo(){ rm -f "$BH_PORT_CONF" "$tmp"; sysctl -q -w "net.ipv4.ip_unprivileged_port_start=$floor" >/dev/null 2>&1 || true; }
  _bh_rootless || { _undo; die "this system refused the port setting — password-less control is not available here"; }
  install -m 0440 -o root -g root "$tmp" "$SUDOERS_FILE" || { _undo; die "couldn't write the sudo rule"; }
  rm -f "$tmp"
  _bh_stop_web
  _bh_own_home
  if [ -f "$(_loginitem_unit)" ]; then ( cmd_loginitem enable ) >/dev/null 2>&1 || true; fi   # boot as the user too
  ok "password-less control enabled — start/stop no longer asks for a password"
  if [ "$was" = 1 ]; then ( _start_all_core ) || true; fi
}
helper_uninstall(){
  [ "$(id -u)" = 0 ] || die "needs admin — run: sudo bhserve helper uninstall"
  local owner floor; owner="$(_bh_port_owner)"
  [ -z "$owner" ] || [ "$(_bh_target_uid)" = 0 ] || [ "$owner" = "$(_bh_target_uid)" ] || die "password-less control belongs to another user of this computer"
  floor="$(_bh_port_previous)"
  _bh_stop_web
  rm -f "$SUDOERS_FILE" "$BH_PORT_CONF" || die "remove failed"
  sysctl -q -w "net.ipv4.ip_unprivileged_port_start=${floor:-1024}" >/dev/null 2>&1 || true
  if [ -f "$(_loginitem_unit)" ]; then ( cmd_loginitem enable ) >/dev/null 2>&1 || true; fi
  # Not restarted here: that would run nginx as root right after an unrelated-looking click.
  ok "password-less control removed — your sites are stopped; Start asks for your password again"
}

# ── HTTPS trust (Linux) ───────────────────────────────────────────────────────
# `mkcert -install` trusts its CA system-wide, but Chrome and Firefox ignore that store: each keeps its
# own NSS database in the user's home, and mkcert silently skips a browser whose database is missing or
# somewhere it doesn't know. It also ran only once, so a browser installed (or first opened) later never
# trusted the sites. So we do the browser part ourselves, and repeat it (cheap) on every certificate/start.
_bh_mkcert_root(){ echo "$HOME/.local/share/mkcert"; }
_bh_nss_dirs(){
  local d found=0
  for d in "$HOME/.pki/nssdb" "${HOME}/.local/share/pki/nssdb"; do   # Chrome, Chromium, Edge, Brave…
    [ -f "$d/cert9.db" ] && { found=1; echo "$d"; }
  done
  # Chrome not opened yet: create the database it will pick up (it prefers this path when present).
  [ "$found" = 1 ] || echo "$HOME/.pki/nssdb"
  for d in "$HOME"/snap/*/current/.pki/nssdb "$HOME"/snap/*/current/.local/share/pki/nssdb \
           "$HOME"/.var/app/*/.pki/nssdb "$HOME"/.var/app/*/data/pki/nssdb \
           "$HOME"/.mozilla/firefox/* "$HOME"/.config/mozilla/firefox/* \
           "$HOME"/snap/firefox/common/.mozilla/firefox/* "$HOME"/snap/firefox/common/.config/mozilla/firefox/* \
           "$HOME"/.var/app/org.mozilla.firefox/.mozilla/firefox/* "$HOME"/.var/app/org.mozilla.firefox/config/mozilla/firefox/*; do
    [ -f "$d/cert9.db" ] && echo "$d"
  done
  return 0
}
# The new engine never runs as root: it writes in the user's folders.
# (runuser keeps the environment, with the password in it.)
bh_db_ask(){ _bh_as_owner env BHSERVE_HOME="$BH_HOME" "$bh_new" _db "$@" </dev/null; }
if [ "$(id -u)" = 0 ]; then bh_db_more=(--or-old yes); else bh_db_more=(--sudo "$SUDO"); fi
bh_get_ask(){
  if _bh_other_user; then
    _bh_own_home
    case "$*" in *" -- wordpress "*) 
      _bh_own_folder "${5:-}"   # an OpenLiteSpeed site's folder was just made by root
      _bh_as_owner test -w "${5:-}" || return 64 ;;   # outside the user's home it stays root's: the old code can write there
    esac
  fi
  _bh_as_owner env BHSERVE_HOME="$BH_HOME" "$bh_new" _get "$@" </dev/null
}
bh_files_ask(){ _bh_as_owner env BHSERVE_HOME="$BH_HOME" "$bh_new" _files "$@" </dev/null; }
_bh_as_owner(){ if [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ]; then runuser -u "$USER_NAME" -- env HOME="$HOME" "$@"; else "$@"; fi; }
_bh_ca_trust(){
  svc_installed mkcert || return 0
  local root pem nick d good=0 bad=0; root="$(_bh_mkcert_root)"; pem="$root/rootCA.pem"
  if [ "$(id -u)" = 0 ]; then
    if ! command -v certutil >/dev/null 2>&1; then _apt install -y libnss3-tools >/dev/null 2>&1 || true; fi
    # The user creates their own CA (any certificate run does); root only adds it to the system store.
    if [ ! -f "$pem" ]; then _bh_as_owner bash -c 't="$(mktemp -d)" && CAROOT="$1" mkcert -cert-file "$t/c.pem" -key-file "$t/k.pem" bhserve.test; rm -rf "${t:?}"' _ "$root" >/dev/null 2>&1 || true; fi
    [ -f "$pem" ] || { warn "couldn't create the local certificate authority"; return 1; }
    CAROOT="$root" TRUST_STORES=system mkcert -install >/dev/null 2>&1 || warn "couldn't add the local CA to the system store"
    [ -d "$root" ] && chown -hR "$USER_NAME":"$GROUP_NAME" "$HOME/.local/share/mkcert" 2>/dev/null || true
  fi
  [ -f "$pem" ] || return 1
  command -v certutil >/dev/null 2>&1 || { warn "certutil missing — browsers won't trust *.test (sudo apt install libnss3-tools)"; return 1; }
  nick="BHServe local CA $(sha256sum "$pem" | cut -c1-12)"
  while IFS= read -r d; do
    [ -n "$d" ] || continue
    if [ ! -f "$d/cert9.db" ]; then
      _bh_as_owner mkdir -p "$d" && _bh_as_owner chmod 700 "$d" && _bh_as_owner certutil -N --empty-password -d "sql:$d" >/dev/null 2>&1 || { bad=$((bad+1)); continue; }
    fi
    if _bh_as_owner certutil -A -d "sql:$d" -t "C,," -n "$nick" -i "$pem" >/dev/null 2>&1; then good=$((good+1)); else bad=$((bad+1)); fi
  done < <(_bh_nss_dirs)
  [ "$bad" = 0 ] || warn "$bad browser profile(s) could not be updated"
  [ "$good" -gt 0 ] || return 1
  ok "HTTPS certificates trusted by this computer's browsers (reopen a browser that is already running)"
}
eval "$(declare -f cmd_secure | sed '1s/^cmd_secure/_bh_shared_cmd_secure/')"
cmd_secure(){ _bh_ca_trust || true; _bh_shared_cmd_secure "$@"; }
eval "$(declare -f site_autosecure | sed '1s/^site_autosecure/_bh_shared_site_autosecure/')"
site_autosecure(){ _bh_ca_trust >/dev/null || true; _bh_shared_site_autosecure "$@"; }

# ── Basic setup (the GUI's first-run wizard) ──────────────────────────────────
# One privileged run = one password for the whole setup. Progress goes to logs/setup.log as
# "@@step <key> run|ok|fail" lines, which the wizard reads while this runs.
_bh_php_auto(){
  local v k; k="$(php_key default)"
  if svc_installed "$k"; then echo "$k"; return; fi
  for v in "$(jget default_php 8.5)" 8.5 8.4 8.3 8.2; do
    v="${v#php@}"
    apt-cache policy "php$v-fpm" 2>/dev/null | grep -q 'Candidate: [0-9]' && { echo "php@$v"; return; }
  done
  echo "php@8.5"   # portable build
}
cmd_bootstrap(){
  local web=nginx php=auto db=mariadb tools="phpmyadmin" boot=1
  while [ $# -gt 0 ]; do case "$1" in
    --web) web="${2:-}"; shift 2 ;;
    --php) php="${2:-}"; shift 2 ;;
    --db) db="${2:-}"; shift 2 ;;
    --tools) tools="${2:-}"; shift 2 ;;
    --no-boot) boot=0; shift ;;
    *) die "unknown flag: $1" ;;
  esac; done
  case "$web" in nginx|apache) ;; *) die "--web must be nginx or apache" ;; esac
  case "$db" in mariadb|mysql|none) ;; *) die "--db must be mariadb, mysql or none" ;; esac
  [[ "$php" = auto || "$php" =~ ^php@[0-9]\.[0-9]$ ]] || die "--php must be auto or php@X.Y"
  [[ "$tools" =~ ^[a-z,]*$ ]] || die "invalid --tools"
  [ "$(id -u)" = 0 ] || die "setup needs admin — run: sudo bhserve bootstrap"
  # The home folder is the user's, so the user (not root) creates it and writes the log.
  _bh_run_user init >/dev/null || die "could not prepare $BH_HOME"
  local log="$BH_HOME/logs/setup.log" out failed=0; out="$(mktemp)"
  _bh_as_owner rm -f "$log"
  _put(){ _bh_as_owner bash -c 'cat >> "$1"' _ "$log"; }
  # MariaDB and MySQL replace each other (apt removes the other one): keep the one that is there.
  if [ "$db" = mariadb ] && svc_installed mysql; then db=mysql; echo "MySQL is already installed — keeping it" | _put
  elif [ "$db" = mysql ] && svc_installed mariadb; then db=mariadb; echo "MariaDB is already installed — keeping it" | _put; fi
  _step(){ # key command…
    local key="$1" res=ok; shift
    printf '@@step %s run\n' "$key" | _put
    ( "$@" ) > "$out" 2>&1 </dev/null || res=fail
    { cat "$out"; printf '@@step %s %s\n' "$key" "$res"; } | _put
    if [ "$res" = ok ]; then ok "$key"; else no "$key"; failed=1; fi
  }
  _apt_update_once > "$out" 2>&1 || true
  if [ "$php" = auto ]; then php="$(_bh_php_auto)"; fi
  _do_web(){ if [ "$web" = apache ]; then cmd_install nginx httpd && enable_svc httpd && cmd_config set default_web apache; else cmd_install nginx && cmd_config set default_web nginx; fi; }
  _do_php(){ cmd_install "$php" && enable_svc "$php" && cmd_config set default_php "$php"; }
  _do_db(){ cmd_install "$db" && enable_svc "$db"; }   # MySQL is not started by "start all" unless enabled
  _do_https(){ cmd_install mkcert && _bh_ca_trust; }
  _do_start(){
    start_all
    # Only "does it accept connections": the default server drops requests for unknown names on purpose.
    nginx_running && ( exec 3<>"/dev/tcp/127.0.0.1/$(jget http_port 80)" ) 2>/dev/null || { echo "the web server is not answering"; return 1; }
    [ "$web" != apache ] || apache_running || { echo "Apache is not running"; return 1; }
    fpm_running "$php" || { echo "$php is not running"; return 1; }
    [ "$db" = none ] || brew_svc_running "$db" || { echo "$db is not running"; return 1; }
  }
  _do_boot(){ cmd_loginitem enable && cmd_config set autostart true && loginitem_enabled; }
  _step web _do_web
  _step php _do_php
  if [ "$db" != none ]; then _step db _do_db; fi
  _step https _do_https
  _step nopassword helper_install
  _step start _do_start
  case ",$tools," in *,phpmyadmin,*) _step phpmyadmin cmd_pma install ;; esac
  case ",$tools," in *,adminer,*) _step adminer cmd_adminer install ;; esac
  _do_mail(){ cmd_install mailpit && cmd_mailpit setup; }
  case ",$tools," in *,mailpit,*) _step mailpit _do_mail ;; esac
  # Running the setup again without the box switches it off again.
  if [ "$boot" = 1 ]; then _step boot _do_boot
  elif loginitem_enabled; then cmd_loginitem disable && cmd_config set autostart false || true; fi
  rm -f "$out"
  if [ "$failed" = 0 ]; then ok "BHServe is ready — add your first site"; else die "some steps failed — see Logs › setup.log"; fi
}

# ── Databases (Ubuntu client / auth / path deltas) ───────────────────────────
MYSQL_CLI(){ local c; for c in /usr/bin/mariadb /usr/bin/mysql; do [ -x "$c" ] && { echo "$c"; return; }; done; echo /usr/bin/mariadb; }
PSQL_CLI(){ echo /usr/bin/psql; }
# MongoDB isn't in Ubuntu or Debian: its makers have a repository. One series, so apt never jumps to the next major version.
MONGO_SERIES=9.0
_mongo_repo(){
  local arch id code url comp; arch="$(dpkg --print-architecture)"; code="$(_codename)"
  if _is_ubuntu; then id=ubuntu comp=multiverse; else id=debian comp=main; fi
  url="https://repo.mongodb.org/apt/$id"
  local http
  http="$(curl $_CURL_HTTPS -sSIL --connect-timeout 10 -m 30 --retry 3 --retry-all-errors -o /dev/null -w '%{http_code}' \
    "$url/dists/$code/mongodb-org/$MONGO_SERIES/$comp/binary-$arch/Packages.gz" 2>/dev/null)" || http=000
  case "$http" in
    200) ;;
    403|404) no "MongoDB has no packages for this system ($id $code, $arch)"; return 1 ;;
    *) no "couldn't reach MongoDB's server (repo.mongodb.org) — check the internet connection and try again"; return 1 ;;
  esac
  $SUDO install -d -m 0755 /usr/share/keyrings
  curl $_CURL_HTTPS -fsSL --connect-timeout 10 -m 30 --retry 3 "https://pgp.mongodb.com/server-${MONGO_SERIES%%.*}.asc" | $SUDO tee /usr/share/keyrings/bhserve-mongodb.asc >/dev/null \
    && grep -q 'BEGIN PGP PUBLIC KEY' /usr/share/keyrings/bhserve-mongodb.asc || { no "couldn't get MongoDB's signing key"; return 1; }
  echo "deb [arch=$arch signed-by=/usr/share/keyrings/bhserve-mongodb.asc] $url $code/mongodb-org/$MONGO_SERIES $comp" \
    | $SUDO tee /etc/apt/sources.list.d/bhserve-mongodb.list >/dev/null
  _APT_UPDATED=false; _apt_update_once
}
# PHP's MongoDB extension is a package here (it loads for the web and the command line alike).
php_cli(){ command -v "php${1#php@}" || echo /nonexistent; }
php_confd(){ echo /etc/bhserve/none; }   # apt switches the extension on; root's PHP must never read settings from the user's folder
mongo_conf(){ echo /etc/mongod.conf; }
mongo_ext_loaded(){ local b; b="$(_php_bin_for "${1#php@}")"; [ -n "$b" ] && "$b" -m 2>/dev/null | grep -ix mongodb >/dev/null; }
mongo_ext_add(){
  local v="${1#php@}"
  if _is_static_php "$v"; then warn "PHP $v is the portable build, which can't load the MongoDB extension"; return 2; fi
  hdr "Adding MongoDB to PHP $v  (apt)"
  _apt_update_once
  # the log is in the user's folder: written as the user, never as root
  _apt install -y "php$v-cli" "php$v-mongodb" 2>&1 | _bh_as_owner tee "$BH_HOME/logs/php-mongodb-build.log" >/dev/null || { _apt install -y "php$v-mongodb" || return 1; }
  $SUDO phpenmod -v "$v" mongodb >/dev/null 2>&1 || true
}

# Ubuntu's PostgreSQL knows only its own "postgres" user, but BHServe (and the user's sites and Adminer) connect as
# the desktop user over the local socket, where PostgreSQL checks the Linux account. Give that user a role once.
# $1 = start: if the server is stopped, start it just for this.
_pg_user_role(){
  [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ] && [ -x /usr/bin/psql ] && svc_installed "postgresql@$_PG_VER" || return 0
  local i was=1
  if ! systemctl is-active --quiet postgresql; then
    [ "${1:-}" = start ] || return 0
    was=0; systemctl start postgresql >/dev/null 2>&1 || true
  fi
  for i in 1 2 3 4 5 6 7 8 9 10; do ( cd / && runuser -u postgres -- psql -qAtc 'select 1' postgres ) >/dev/null 2>&1 && break; sleep 0.5; done
  if [ "$(cd / && runuser -u postgres -- psql -qAtc "select 1 from pg_roles where rolname='$(pg_esc "$USER_NAME")'" postgres 2>/dev/null)" != 1 ]; then
    if ( cd / && runuser -u postgres -- createuser --superuser -- "$USER_NAME" ); then ok "PostgreSQL: $USER_NAME can log in without a password (this computer only)"
    else warn "couldn't add $USER_NAME to PostgreSQL"; fi
  fi
  if [ "$was" = 0 ]; then systemctl stop postgresql >/dev/null 2>&1 || true; fi
}
adminer_pg_login(){ printf "'user' => '%s', 'server' => ':/var/run/postgresql', 'probe' => 'unix:///var/run/postgresql/.s.PGSQL.5432'" "$USER_NAME"; }
PG_BIN(){ echo "/usr/lib/postgresql/$(_pg_ver)/bin/$1"; }

# Ubuntu MariaDB root@localhost defaults to unix_socket auth → only the OS root user
# connects password-less. Try the user's own socket, then `sudo <client>` (root socket),
# then -u root, so db verbs work however the server is configured.
mysql_run(){
  local c; c="$(MYSQL_CLI)"; [ -x "$c" ] || return 127
  if "$c" -N -e "SELECT 1;" >/dev/null 2>&1; then "$c" "$@"
  elif $SUDO "$c" -N -e "SELECT 1;" >/dev/null 2>&1; then $SUDO "$c" "$@"
  elif mysql_saved_opens "$c"; then mysql_run_saved "$c" "$@"
  elif "$c" -u root -N -e "SELECT 1;" >/dev/null 2>&1; then "$c" -u root "$@"
  else return 1; fi
}

# Make root@localhost a BLANK-password native account — same posture as the Mac (root has
# no password; the server is bound to loopback only) so the engine + WordPress connect over
# TCP as root. Tries MariaDB then MySQL syntax.
_db_open_root(){
  local cli i; cli="$(MYSQL_CLI)"
  for i in 1 2 3 4 5 6; do $SUDO "$cli" -e "SELECT 1" >/dev/null 2>&1 && break; sleep 1; done
  $SUDO "$cli" -e "ALTER USER 'root'@'localhost' IDENTIFIED VIA mysql_native_password USING ''; FLUSH PRIVILEGES;" >/dev/null 2>&1 \
    || $SUDO "$cli" -e "ALTER USER 'root'@'localhost' IDENTIFIED WITH mysql_native_password BY ''; FLUSH PRIVILEGES;" >/dev/null 2>&1 \
    || $SUDO "$cli" -e "SET PASSWORD FOR 'root'@'localhost' = ''; FLUSH PRIVILEGES;" >/dev/null 2>&1 || true
  db_secure_bind
}

# The macOS db_ready_rootblank waits on /tmp/mysql.sock (Homebrew). Ubuntu's MariaDB socket is
# /run/mysqld/mysqld.sock, so that check always failed → WordPress/PHP sites silently skipped DB
# provisioning. Verify readiness via mysql_run (works whatever the socket path is).
db_ready_rootblank(){
  svc_installed mariadb || svc_installed mysql || return 1
  brew_svc_running mariadb || brew_svc start mariadb >/dev/null 2>&1 || brew_svc start mysql >/dev/null 2>&1 || true
  local i rc=0
  for i in $(seq 1 15); do
    if mysql_run -e "SELECT 1" >/dev/null 2>&1; then bh_db root-ready || rc=$?; [ "$rc" != 1 ]; return; fi
    sleep 1
  done
  return 1
}

# Ubuntu MariaDB already binds 127.0.0.1 by default; write an idempotent drop-in in the
# distro's conf.d (path differs from brew's etc/my.cnf.d) to guarantee it.
db_secure_bind(){
  local d f
  if   [ -d /etc/mysql/mariadb.conf.d ]; then d=/etc/mysql/mariadb.conf.d
  elif [ -d /etc/mysql/mysql.conf.d ];   then d=/etc/mysql/mysql.conf.d
  else return 0; fi
  f="$d/99-bhserve.cnf"
  $SUDO grep -q '127\.0\.0\.1' "$f" 2>/dev/null && return 0
  printf '# BHServe — keep the DB on localhost only (root has no password)\n[mysqld]\nbind-address = 127.0.0.1\n' \
    | $SUDO tee "$f" >/dev/null 2>&1 || true
}

# ── self-update (CLI convenience) ─────────────────────────────────────────────
# Fetch + install the newest BHServe .deb straight from GitHub releases, so terminal users don't have
# to track version numbers or chase download URLs. (The desktop app has its own in-app updater.)
# Like the app, it only installs what BiswasHost signed: this is the public half of the release key (app: update_key.in).
BHS_RELEASE_KEY='MCowBQYDK2VwAyEA2+9mHvpBVljAQZ/Gk1wK7N2Dhz1LvC7AYjiJNb6/A2c='
# <file> <asset name> <file.sig>: the signature covers a label, the asset's name and its sha256.
bhs_signed(){
  local d ok=1; d="$(mktemp -d)" || return 1
  printf -- '-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n' "$BHS_RELEASE_KEY" > "$d/key"
  if { printf 'BHServe release installer v1\0%s\0' "$2"; openssl dgst -sha256 -binary "$1"; } > "$d/msg" 2>/dev/null \
    && tr -d ' \r\n' < "$3" | openssl base64 -d -A > "$d/sig" 2>/dev/null \
    && openssl pkeyutl -verify -pubin -inkey "$d/key" -rawin -in "$d/msg" -sigfile "$d/sig" >/dev/null 2>&1; then ok=0; fi
  rm -r "$d"; return $ok
}
_bh_pkg_ok(){ case "$(dpkg-query -W -f='${Status}' bhserve 2>/dev/null || true)" in *" ok installed") ;; *) return 1 ;; esac; }
cmd_self_update(){
  local feed arch name latest cur tmp now base="https://github.com/wpexpertinbd/BHServe/releases"
  # `|| true` on every command substitution: the engine runs under `set -e`, where a failing curl/
  # dpkg-query in `var="$(…)"` would abort the function before our own error handling runs.
  cur="$(dpkg-query -W -f='${Version}' bhserve 2>/dev/null || true)"
  arch="$(dpkg --print-architecture 2>/dev/null || true)"
  hdr "Checking for the latest BHServe release…"
  command -v openssl >/dev/null || { no "openssl is needed to check the update — run: sudo apt install openssl"; return 1; }
  # The releases feed, not the API: that one allows only 60 lookups an hour for everybody behind one internet address.
  feed="$(curl $_CURL_HTTPS -fsSL "$base.atom" 2>/dev/null || true)"
  [ -n "$feed" ] || { no "couldn't reach GitHub — try again later, or download from $base"; return 1; }
  # Only the version is taken from the answer; the address is always our own releases page.
  latest="$(printf '%s\n' "$feed" | grep -oE '/releases/tag/linux-v[0-9]+(\.[0-9]+)+"' | sed -E 's#.*linux-v(.*)"#\1#' | sort -V | tail -1 || true)"
  [ -n "$latest" ] || { no "no Linux release found — see $base"; return 1; }
  info "installed: ${cur:-unknown}    latest: $latest"
  # The version alone is not enough: a package whose installation broke off has it too.
  if [ -n "$cur" ] && _bh_pkg_ok && dpkg --compare-versions "$cur" ge "$latest"; then ok "already up to date ($cur)"; return 0; fi
  name="bhserve_${latest}_$arch.deb"; tmp="$(mktemp -d)"
  hdr "Downloading + installing $latest…"
  if ! curl $_CURL_HTTPS -fsSL "$base/download/linux-v$latest/$name" -o "$tmp/$name" \
    || ! curl $_CURL_HTTPS -fsSL "$base/download/linux-v$latest/$name.sig" -o "$tmp/$name.sig"; then
    rm -r "$tmp"; no "couldn't download $name — see $base"; return 1
  fi
  if ! bhs_signed "$tmp/$name" "$name" "$tmp/$name.sig"; then
    rm -r "$tmp"; no "the download is not signed by BiswasHost — nothing was installed"; return 1
  fi
  # Install via `dpkg -i` (upgrades in place) then `apt-get -f install` to pull any new deps — NOT
  # `apt-get install <path.deb>`, which fails on apt 2.9+ (Ubuntu 25.04+) with "Unsupported file".
  # dpkg -i exits non-zero when a dep is missing (leaves the pkg unpacked); apt-get -f then configures
  # it + installs the deps — so run apt-get -f unconditionally, then VERIFY the installed version.
  $SUDO env DEBIAN_FRONTEND=noninteractive dpkg -i "$tmp/$name" >/dev/null 2>&1 || true
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get -f install -y >/dev/null 2>&1 || true
  rm -r "$tmp"
  now="$(dpkg-query -W -f='${Version}' bhserve 2>/dev/null || true)"
  if [ "$now" = "$latest" ] && _bh_pkg_ok; then ok "updated ${cur:-?} → $latest"; return 0; fi
  no "self-update failed (dpkg/apt error) — download $name from $base and run: sudo apt install ./$name"; return 1
}

# ── ionCube loaders (Linux override) ─────────────────────────────────────────
# The shared engine's php_ioncube is macOS-only: it downloads the Darwin ("dar") loader bundle and
# writes zend_extension=…ioncube_loader_dar_<mm>.so — Mach-O binaries Linux PHP can NEVER load. On
# Linux we need (a) the "lin" bundle, and (b) the ini placed in the DISTRO's own conf.d with a 00-
# prefix: ionCube must be the FIRST zend_extension or it aborts ("must appear as the first entry"),
# and Debian/Ondřej enables opcache via /etc/php/<mm>/*/conf.d/10-opcache.ini in the COMPILED-IN scan
# dir, which PHP reads BEFORE our PHP_INI_SCAN_DIR extra dir — so an entry in BHServe's conf.d would
# always load second and abort. 00-bhserve-ioncube.ini in the same distro dir sorts before 10-opcache.
IONCUBE_URL_ARM="https://downloads.ioncube.com/loader_downloads/ioncube_loaders_lin_aarch64.zip"
IONCUBE_URL_X64="https://downloads.ioncube.com/loader_downloads/ioncube_loaders_lin_x86-64.zip"

# On Debian the php key IS the minor version (php@8.1 → 8.1) — no brew binary probe needed
# (the shared php_mm falls back to $BREW_PREFIX/bin/php = the DEFAULT php, i.e. the wrong mm
# for every non-default version).
php_mm(){ php_label "$1"; }

php_ioncube(){
  local target="${1:-all}"
  local dir="$BH_HOME/ioncube"
  # Purge a stale/wrong-platform cache (e.g. macOS "dar" loaders downloaded by the pre-fix code) —
  # a cache dir that exists but has no Linux loader can never work and must not be trusted.
  if bh_get_did ioncube "$(case "$(uname -m)" in (aarch64|arm64) echo arm64 ;; (*) echo x86-64 ;; esac)"; then :
  elif [ -d "$dir/ioncube" ] && ! ls "$dir/ioncube"/ioncube_loader_lin_*.so >/dev/null 2>&1; then
    warn "ionCube cache has no Linux loaders (stale or wrong platform) — re-downloading"
    rm -rf "$dir"
  fi
  if [ ! -d "$dir/ioncube" ]; then
    mkdir -p "$dir"; hdr "Downloading ionCube loaders (Linux)"
    local url
    case "$(uname -m)" in aarch64|arm64) url="$IONCUBE_URL_ARM" ;; *) url="$IONCUBE_URL_X64" ;; esac
    curl -fsSL "$url" -o "$dir/loaders.zip" || die "download failed ($url)"
    ( cd "$dir" && unzip -oq loaders.zip ) || die "unzip failed"
    ok "loaders in $dir/ioncube"
  fi
  local key formula probe role
  while IFS='|' read -r key formula probe role; do
    [ "$role" = php ] || continue
    svc_installed "$key" || continue
    [ "$target" = all ] || [ "$target" = "$key" ] || [ "$target" = "$(php_label "$key")" ] || continue
    local mm so; mm="$(php_mm "$key")"
    # The static-php fallback builds are FULLY static — they cannot dlopen shared zend extensions.
    if _is_static_php "$mm"; then
      warn "$key: this PHP is the static fallback build, which can't load shared extensions like ionCube — use a distro/Ondřej PHP for ionCube sites"
      continue
    fi
    so="$dir/ioncube/ioncube_loader_lin_$mm.so"
    if [ ! -f "$so" ]; then
      warn "$key: ionCube ships no Linux loader for PHP $mm yet (bundle covers 7.4 & 8.1–8.5; no 8.0/8.6). WHMCS/Blesta run fine on 8.1–8.3."
      continue
    fi
    local wrote=0 sapi
    for sapi in fpm cli; do
      [ -d "/etc/php/$mm/$sapi/conf.d" ] || continue
      printf 'zend_extension=%s\n' "$so" | $SUDO tee "/etc/php/$mm/$sapi/conf.d/00-bhserve-ioncube.ini" >/dev/null && wrote=1
    done
    # Retire any broken entry the pre-fix code wrote into BHServe's own conf.d (a dar .so there
    # would print "Failed loading" on every fpm start even after this fix).
    rm -f "$BH_HOME/php/conf.d/$mm/00-ioncube.ini" 2>/dev/null || true
    if [ "$wrote" = 1 ]; then ok "ionCube configured for $key (PHP $mm)"
    else warn "$key: no /etc/php/$mm/{fpm,cli}/conf.d found — not an apt-installed PHP?"; fi
  done < <(services)
  info "restart PHP-FPM to load it: bhserve restart all  (verify: bhserve php status)"
}

php_status(){
  # Same as the shared version, but "configured" is detected at the DISTRO conf.d path this
  # platform writes to (the shared version only looks in BHServe's own conf.d).
  local key formula probe role
  hdr "PHP versions"
  while IFS='|' read -r key formula probe role; do
    [ "$role" = php ] || continue
    svc_installed "$key" || continue
    local b="${BREW_PREFIX}/${probe}" ic="no" mm; mm="$(php_mm "$key")"
    [ -f "/etc/php/$mm/fpm/conf.d/00-bhserve-ioncube.ini" ] && ic="yes"
    if "$b" -v 2>/dev/null | grep -qi ioncube; then ic="loaded"; fi
    ok "$(printf '%-10s' "$key") PHP $mm   ionCube: $ic"
  done < <(services)
}

# ── OpenLiteSpeed backend (Linux-only third site server: server=ols) ──────────────────────────────
# nginx stays the front door (:80/:443, TLS, *.test) and proxies OLS-backed sites to OLS on
# 127.0.0.1:8088 — the exact pattern the apache backend uses (:8080). OLS serves the files with
# native .htaccess support and forwards PHP to BHServe's EXISTING php-fpm pools over their unix
# sockets (external FastCGI) — one PHP stack, so ionCube / CA bundle / per-site version switching
# all apply unchanged. .htaccess freshness is two-layer: per-vhost `autoLoadHtaccess 1` (native,
# OLS 1.7+) + an inotify watcher that graceful-restarts OLS on any .htaccess change (covers server
# -level rewrite edge cases). OLS runs via its packaged systemd unit; workers run as the site user
# so they can reach the fpm sockets (0660, user-owned) and site files.
LSWS_ROOT="/usr/local/lsws"
OLS_PORT=8088

ols_installed(){ [ -x "$LSWS_ROOT/bin/lswsctrl" ]; }
have_ols_sites(){ grep -lq "server=ols" "$BH_HOME"/nginx/sites/*.conf 2>/dev/null; }
_bh_site_user(){ echo "${USER_NAME:-$(id -un)}"; }
_bh_site_group(){ echo "${GROUP_NAME:-$(id -gn)}"; }

# The packaged unit name varies (lshttpd on current debs, lsws/openlitespeed as aliases).
_ols_unit(){
  local u
  for u in lshttpd lsws openlitespeed; do
    systemctl cat "$u" >/dev/null 2>&1 && { echo "$u"; return 0; }
  done
  echo ""
}

# Is OLS actually SERVING? The definitive signal is the listener answering on :8088 — pidfiles
# can be stale and the packaged unit flaps (Type=forking + KillMode=none leave pid/unit state
# unreliable), which once produced a false "failed to start" while the server served fine.
ols_running(){
  (exec 3<>"/dev/tcp/127.0.0.1/$OLS_PORT") 2>/dev/null && { exec 3>&- 3<&-; return 0; }
  local p
  for p in /var/run/openlitespeed.pid /tmp/lshttpd/lshttpd.pid; do
    [ -f "$p" ] && pid_alive "$(cat "$p" 2>/dev/null)" && return 0
  done
  pgrep -x litespeed >/dev/null 2>&1
}

# ⚠️ HARD stop of EVERY OLS instance. Needed because (a) the package postinst starts OLS
# OUTSIDE systemd, so `systemctl stop` alone is a no-op on a fresh install, and (b) the unit
# ships KillMode=none, so even a unit stop can leave workers alive. A surviving stock instance
# is fatal to us: it holds *:7080/*:8088 sockets that make the first BHServe-config (re)start
# die with "address already in use" (seen live in the WSL bring-up).
_ols_kill(){
  local u i
  u="$(_ols_unit)"; [ -n "$u" ] && $SUDO systemctl stop "$u" >/dev/null 2>&1 || true
  $SUDO "$LSWS_ROOT/bin/lswsctrl" stop >/dev/null 2>&1 || true
  for i in 1 2 3 4 5 6; do ols_running || break; sleep 1; done
  if ols_running; then
    $SUDO pkill -x litespeed >/dev/null 2>&1 || true
    sleep 1
    ols_running && $SUDO pkill -9 -x litespeed >/dev/null 2>&1 || true
  fi
  $SUDO rm -f /var/run/openlitespeed.pid /tmp/lshttpd/lshttpd.pid 2>/dev/null || true
}

# Always start THROUGH systemd (so the unit tracks the process and boot autostart works);
# fall back to lswsctrl only when no unit exists.
ols_start(){
  ols_installed || { no "OpenLiteSpeed not installed — bhserve install openlitespeed"; return 1; }
  if ols_running; then ok "OpenLiteSpeed already running (:$OLS_PORT)"; return 0; fi
  local u i; u="$(_ols_unit)"
  if [ -n "$u" ]; then $SUDO systemctl start "$u" >/dev/null 2>&1 || true
  else $SUDO "$LSWS_ROOT/bin/lswsctrl" start >/dev/null 2>&1 || true; fi
  for i in 1 2 3 4 5 6 7 8; do ols_running && break; sleep 1; done
  ols_running && ok "OpenLiteSpeed started (:$OLS_PORT)" || { no "OpenLiteSpeed failed to start"; return 1; }
}

ols_stop(){
  ols_installed || return 0
  _ols_kill
  ok "OpenLiteSpeed stopped"
}

# Graceful restart — zero dropped connections; this is the "soft reload" that picks up
# config/vhost/.htaccess changes. Via systemd's ExecReload (lswsctrl restart) so the unit
# keeps tracking the re-exec'd process; direct lswsctrl only without a unit.
ols_reload(){
  ols_installed || return 0
  ols_running || return 0
  local u; u="$(_ols_unit)"
  if [ -n "$u" ] && systemctl is-active --quiet "$u" 2>/dev/null; then
    $SUDO systemctl reload "$u" >/dev/null 2>&1 || true
  else
    $SUDO "$LSWS_ROOT/bin/lswsctrl" restart >/dev/null 2>&1 || true
  fi
}

# Install from LiteSpeed's official Debian/Ubuntu repo (their documented repo.litespeed.sh
# bootstrapper, downloaded then executed — not piped). Also installs inotify-tools for the
# .htaccess watcher, rewrites the server config as a BHServe-managed file, and installs the
# watcher unit. Idempotent.
ols_install(){
  if ols_installed; then _ols_configure; return 0; fi
  hdr "Installing OpenLiteSpeed  (LiteSpeed apt repo)"
  _apt_update_once
  if [ ! -f /etc/apt/sources.list.d/lst_debian_repo.list ] && ! ols_installed; then
    local _rt; _rt="$(mktemp)"
    if curl $_CURL_HTTPS -fsSL https://repo.litespeed.sh -o "$_rt"; then
      $SUDO bash "$_rt" >/dev/null 2>&1 || $SUDO bash "$_rt" || { rm -f "$_rt"; no "could not add the LiteSpeed repo"; return 1; }
      rm -f "$_rt"
    else rm -f "$_rt"; no "could not download the LiteSpeed repo setup"; return 1; fi
    _APT_UPDATED=false; _apt_update_once
  fi
  # lsphp83 explicitly: OLS's admin console runs on it (admin_php is a symlink into
  # /usr/local/lsws/lsphp83) and the server FATALLY exits at startup when it's missing —
  # don't rely on the repo bootstrapper having pulled it. (Sites still use BHServe's php-fpm.)
  _apt install -y openlitespeed lsphp83 inotify-tools || { no "apt install openlitespeed failed"; return 1; }
  ols_installed || { no "openlitespeed installed but $LSWS_ROOT/bin/lswsctrl is missing"; return 1; }
  _ols_configure
}

# One-time (idempotent) BHServe configuration of a fresh OLS install:
#  • stop the package's auto-started server (it ships an Example vhost on *:8088)
#  • take ownership of httpd_config.conf (original backed up) — loopback listener, site user,
#    BHSERVE-SITES marker block that _ols_sync_config regenerates
#  • bind the admin console to 127.0.0.1:7080 (never LAN-exposed)
#  • install + enable the .htaccess watcher unit
_ols_configure(){
  local conf="$LSWS_ROOT/conf/httpd_config.conf"
  if ! $SUDO grep -q "BHSERVE-SITES-BEGIN" "$conf" 2>/dev/null; then
    # Take over from the package's stock instance: HARD kill (it runs outside systemd — see
    # _ols_kill), then a later COLD start with our config. Never a graceful restart across the
    # config change — the listener-address change (loopback rebind) makes graceful die fatally.
    _ols_kill
    local u; u="$(_ols_unit)"
    [ -n "$u" ] && $SUDO systemctl enable "$u" >/dev/null 2>&1 || true
    $SUDO cp "$conf" "$conf.bhserve-orig" 2>/dev/null || true
    local tmp; tmp="$(mktemp)"
    cat > "$tmp" <<OLSCONF
# BHServe-managed OpenLiteSpeed config (package original: httpd_config.conf.bhserve-orig).
# Site vhosts + the loopback listener live between the BHSERVE-SITES markers below and are
# REGENERATED by BHServe on every site change — edit anything else freely.
serverName                bhserve
user                      $(_bh_site_user)
group                     $(_bh_site_group)
priority                  0
inMemBufSize              60M
swappingDir               /tmp/lshttpd/swap
autoFix503                1
gracefulRestartTimeout    15
mime                      conf/mime.properties
showVersionNumber         0
adminEmails

errorlog logs/error.log {
  logLevel                WARN
  debugLevel              0
  rollingSize             10M
  enableStderrLog         1
}
accesslog logs/access.log {
  rollingSize             10M
  keepDays                7
  compressArchive         0
}
indexFiles                index.php, index.html

expires  {
  enableExpires           1
}
tuning  {
  maxConnections          2000
  maxSSLConnections       200
  connTimeout             300
  maxKeepAliveReq         1000
  keepAliveTimeout        5
  maxReqURLLen            32768
  maxReqHeaderSize        65536
  maxReqBodySize          2047M
  maxDynRespHeaderSize    32768
  maxDynRespSize          2047M
  maxCachedFileSize       4096
  totalInMemCacheSize     20M
  maxMMapFileSize         256K
  totalMMapCacheSize      40M
  useSendfile             1
  fileETag                28
  enableGzipCompress      1
  compressibleTypes       default
  enableDynGzipCompress   1
  gzipCompressLevel       6
}
fileAccessControl  {
  followSymbolLink        1
  checkSymbolLink         0
  requiredPermissionMask  000
  restrictedPermissionMask 000
}
perClientConnLimit  {
  staticReqPerSec         0
  dynReqPerSec            0
  outBandwidth            0
  inBandwidth             0
}
accessDenyDir  {
  dir                     /etc/*
  dir                     /dev/*
  dir                     conf/*
  dir                     admin/conf/*
}
accessControl  {
  allow                   ALL
}
# BHSERVE-SITES-BEGIN
# BHSERVE-SITES-END
OLSCONF
    $SUDO cp "$tmp" "$conf"; rm -f "$tmp"
    ok "OpenLiteSpeed config now BHServe-managed (loopback :$OLS_PORT, workers run as $(_bh_site_user))"
  fi
  # Admin console: loopback only. (Password stays whatever the package generated — see
  # $LSWS_ROOT/adminpasswd if it wrote one; the console is optional for BHServe.)
  local aconf="$LSWS_ROOT/admin/conf/admin_config.conf"
  if $SUDO grep -qE '^\s*address\s+\*:7080' "$aconf" 2>/dev/null; then
    $SUDO sed -i 's/^\(\s*address\s\+\)\*:7080/\1127.0.0.1:7080/' "$aconf" || true
    ok "OLS admin console bound to 127.0.0.1:7080"
  fi
  _ols_watcher_install
}

# The .htaccess watcher: inotify on the sites root; any .htaccess change → graceful OLS restart.
# Belt-and-suspenders on top of per-vhost autoLoadHtaccess. Root unit (lswsctrl needs root);
# debounced; exits cleanly when inotify-tools is missing.
_ols_watcher_install(){
  local script=/usr/local/lib/bhserve/ols-htaccess-watch.sh
  local unit=/etc/systemd/system/bhserve-ols-watch.service
  local sroot; sroot="$(jget sites_root "$HOME/BHServe/www")"
  # Idempotent + self-updating: skip only when the CURRENT script version is installed AND the
  # watcher is alive; otherwise (first install, script upgrade, dead unit) (re)deploy + restart.
  # Called from _ols_apply too, so every site change heals the watcher — bump the V-tag on edits.
  if [ -f "$script" ] && grep -q "BHSERVE-OLSWATCH-V3" "$script" 2>/dev/null \
     && systemctl is-active --quiet bhserve-ols-watch 2>/dev/null; then return 0; fi
  $SUDO mkdir -p /usr/local/lib/bhserve
  $SUDO tee "$script" >/dev/null <<'WATCH'
#!/bin/bash
# BHSERVE-OLSWATCH-V3
# BHServe: graceful-restart OpenLiteSpeed when any site's .htaccess changes.
# ⚠️ MUST be monitor mode (-m): single-shot `inotifywait -r` only watches directories that
# existed when it started — a site created LATER was invisible to it (found the hard way).
# ⚠️ MUST NOT use --include: with it, events in directories created AFTER start never surface
# (verified live) — so we take ALL events and filter for .htaccess in the loop instead.
# If inotifywait ever dies, the pipe ends, we exit, and systemd (Restart=always) relaunches us.
ROOT="${1:?usage: ols-htaccess-watch.sh <sites-root>}"
command -v inotifywait >/dev/null 2>&1 || exit 0
[ -d "$ROOT" ] || exit 0
inotifywait -m -q -r -e close_write -e create -e delete -e moved_to \
  --format '%w%f' "$ROOT" 2>/dev/null | while read -r _f; do
  case "$_f" in */.htaccess) ;; *) continue ;; esac
  sleep 2                                   # debounce editor save bursts...
  while read -r -t 0.3 _f; do :; done       # ...and drain whatever queued meanwhile
  # graceful reload via systemd (keeps the unit tracking the re-exec'd server); direct fallback
  systemctl reload lshttpd >/dev/null 2>&1 || /usr/local/lsws/bin/lswsctrl restart >/dev/null 2>&1 || true
done
exit 0
WATCH
  $SUDO chmod 0755 "$script"
  $SUDO tee "$unit" >/dev/null <<UNIT
[Unit]
Description=BHServe OpenLiteSpeed .htaccess watcher
After=network.target

[Service]
Type=simple
ExecStart=$script $sroot
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
UNIT
  $SUDO systemctl daemon-reload >/dev/null 2>&1 || true
  $SUDO systemctl enable bhserve-ols-watch >/dev/null 2>&1 || true
  # restart (not just enable --now): a running OLD copy of the script must be replaced
  $SUDO systemctl restart bhserve-ols-watch >/dev/null 2>&1 || true
  ok ".htaccess watcher installed (graceful OLS reload on change)"
}

# Per-site OLS vhost config. PHP goes to the site's EXISTING php-fpm pool over its unix
# socket (UDS) — the same pool nginx-backed sites use. autoLoadHtaccess picks up .htaccess
# edits without restarts (the watcher covers the rest).
render_ols_vhost(){
  local name="$1" domain="$2" root="$3" phpkey="$4"
  local label sock d="$LSWS_ROOT/conf/vhosts/bhserve-$1"
  label="$(php_label "$phpkey")"; sock="$(php_sock "$phpkey")"
  $SUDO mkdir -p "$d"
  $SUDO tee "$d/vhconf.conf" >/dev/null <<OLSVH
# BHServe OLS vhost: $name ($domain) php=$phpkey — regenerated on site changes
docRoot                   $root
vhDomain                  $domain
enableGzip                1

errorlog $BH_HOME/logs/$name-ols-error.log {
  useServer               0
  logLevel                WARN
  rollingSize             10M
}
accesslog $BH_HOME/logs/$name-ols-access.log {
  useServer               0
  rollingSize             10M
  keepDays                7
}

index  {
  useServer               0
  indexFiles              index.php, index.html, index.htm
}

scripthandler  {
  add                     fcgi:bhphp$label php
}

extprocessor bhphp$label {
  type                    fcgi
  address                 UDS:/$sock
  maxConns                20
  initTimeout             60
  retryTimeout            0
  persistConn             1
  respBuffer              0
  autoStart               0
}

rewrite  {
  enable                  1
  autoLoadHtaccess        1
  logLevel                0
  rules                   <<<END_rewrite
RewriteCond %{HTTP:X-Forwarded-Proto} https
RewriteRule .* - [E=HTTPS:on]
END_rewrite
}
OLSVH
  [ "$?" = 0 ] || return 1
  ok "site vhost (OpenLiteSpeed): $d/vhconf.conf"
}

# Heal OLS vhosts written before the HTTPS-forwarding rule (parity #10): re-render any bhserve OLS
# vhconf that lacks the X-Forwarded-Proto→HTTPS rewrite. TLS terminates at nginx and is proxied to
# OLS over plain HTTP, so without this an https-enforcing app (WHMCS/Blesta/WordPress) behind the
# OLS backend sees http → 302→https forever (ERR_TOO_MANY_REDIRECTS). Reconstructs args from the
# nginx vhost, like apache_heal_vhosts. Called from _ols_apply so existing sites self-heal.
_ols_heal_vhosts(){
  ols_installed || return 0
  local f name domain root phpkey vh
  for f in "$BH_HOME"/nginx/sites/*.conf; do
    [ -f "$f" ] || continue
    [ "$(vhost_server "$f")" = ols ] || continue
    name="$(basename "$f" .conf)"
    vh="$LSWS_ROOT/conf/vhosts/bhserve-$name/vhconf.conf"
    $SUDO grep -q 'X-Forwarded-Proto' "$vh" 2>/dev/null && continue
    domain="$(awk '/server_name/{print $2; exit}' "$f" | tr -d ';')"
    root="$(vhost_root_read "$f")"
    phpkey="$(sed -n 's/.*php=\([^[:space:]]*\).*/\1/p' "$f" | head -1)"
    [ -n "$domain" ] && [ -n "$root" ] && [ -n "$phpkey" ] \
      && render_ols_vhost "$name" "$domain" "$root" "$phpkey" >/dev/null 2>&1 || true
  done
}

# The new engine has written the site's nginx file; its OpenLiteSpeed file follows from that.
ols_site_file(){
  local f; f="$(vhost_file "$1")"; [ -f "$f" ] || return 0
  render_ols_vhost "$1" "$(site_canonical_domain "$f")" "$(vhost_root_read "$f")" "$(sed -n 's/.*php=\([^[:space:]]*\).*/\1/p' "$f" | head -1)"
}

# nginx front that proxies the whole host to OLS — mirror of the apache front.
render_nginx_ols_proxy_vhost(){
  local name="$1" domain="$2" root="$3" phpkey="$4" conf names; conf="$(vhost_file "$1")"
  names="$(vhost_server_names "$name" "$domain")"
  cat > "$conf" <<NGINX || return 1
# BHServe site: $name  ($domain)  php=$phpkey server=ols
server {
$(nginx_listen_block "$domain")
    server_name $names;
    root "$root";   # served by OpenLiteSpeed (:$OLS_PORT); kept for tooling/metadata

    access_log $BH_HOME/logs/$name-access.log;
    error_log  $BH_HOME/logs/$name-error.log;

    location / {
        proxy_pass http://127.0.0.1:$OLS_PORT;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_read_timeout 600;
    }
}
NGINX
  ok "site vhost (nginx→OpenLiteSpeed): $conf"
}

# Regenerate the BHSERVE-SITES block in httpd_config.conf from the site list (every vhost with
# server=ols gets a virtualhost def + a listener map). Deterministic — full block rewrite.
_ols_sync_config(){
  ols_installed || return 0
  local conf="$LSWS_ROOT/conf/httpd_config.conf"
  $SUDO test -f "$conf" || return 0
  local block maps="" f name domain root
  block="$(mktemp)"
  {
    echo "# BHSERVE-SITES-BEGIN"
    for f in "$BH_HOME"/nginx/sites/*.conf; do
      [ -f "$f" ] || continue
      [ "$(vhost_server "$f")" = ols ] || continue
      name="$(basename "$f" .conf)"
      # ALL server_name entries (canonical + subdomain aliases), comma-joined for the OLS
      # listener map — mapping only $2 (the canonical) left aliases unrouted: OLS got the
      # subdomain's Host, matched nothing, and served the wrong site.
      domain="$(awk '/server_name/{for(i=2;i<=NF;i++){gsub(/;/,"",$i); printf "%s%s",(i>2?", ":""),$i}; exit}' "$f")"
      root="$(vhost_root_read "$f")"
      printf 'virtualhost bhserve-%s {\n  vhRoot                  %s\n  configFile              conf/vhosts/bhserve-%s/vhconf.conf\n  allowSymbolLink         1\n  enableScript            1\n  restrained              0\n}\n' "$name" "$root" "$name"
      maps="$maps  map                     bhserve-$name $domain
"
    done
    if [ -n "$maps" ]; then
      printf 'listener BHServe {\n  address                 127.0.0.1:%s\n  secure                  0\n%s}\n' "$OLS_PORT" "$maps"
    fi
    echo "# BHSERVE-SITES-END"
  } > "$block"
  local cur new; cur="$(mktemp)"; new="$(mktemp)"
  $SUDO cat "$conf" > "$cur"
  awk -v bf="$block" '
    /# BHSERVE-SITES-BEGIN/ { skip=1; while ((getline line < bf) > 0) print line; next }
    /# BHSERVE-SITES-END/   { skip=0; next }
    !skip { print }
  ' "$cur" > "$new"
  grep -q "BHSERVE-SITES-BEGIN" "$new" || cat "$block" >> "$new"
  $SUDO cp "$new" "$conf"
  rm -f "$block" "$cur" "$new"
}

# Sync the OLS server config to the current site list and apply it (graceful, or first start).
_ols_apply(){
  ols_installed || return 0
  _ols_watcher_install   # self-heals/updates the watcher (no-op when current + running)
  _ols_heal_vhosts       # add the X-Forwarded-Proto→HTTPS rule to any pre-#10 vhost (parity #10)
  _ols_sync_config
  if ols_running; then ols_reload; else have_ols_sites && ols_start || true; fi
}

# ── Overrides: teach the shared site verbs the third backend ─────────────────────────────────────
# render_site_vhost: add the ols branch (nginx/apache branches identical to the shared engine).
render_site_vhost() {
  local name="$1" domain="$2" root="$3" phpkey="$4" server="${5:-nginx}"
  # same empty-root guard as the shared render_site_vhost (this override replaces it wholesale,
  # so it must apply the guard itself — see vhost_root_check in the shared engine).
  root="$(vhost_root_check "$name" "$root")" || return 1
  local rc=64; if [ "$server" != ols ]; then rc=0; bh_put "$domain" put "$name" "$server" "$phpkey" "$root" || rc=$?; fi
  [ "$rc" = 64 ] || return "$rc"
  case "$server" in
    apache)
      render_apache_vhost "$name" "$domain" "$root" "$phpkey" &&
      render_nginx_proxy_vhost "$name" "$domain" "$root" "$phpkey" ;;
    ols|openlitespeed)
      render_ols_vhost "$name" "$domain" "$root" "$phpkey" &&
      render_nginx_ols_proxy_vhost "$name" "$domain" "$root" "$phpkey" ;;
    *)
      render_nginx_php_vhost "$name" "$domain" "$root" "$phpkey" ;;
  esac
}

# site add: accept --server ols by creating via the shared path (as nginx — full reuse of
# provisioning/auto-secure/landing page) then switching the fresh site to OLS.
eval "$(declare -f site_add | sed '1s/^site_add/_bh_shared_site_add/')"
site_add(){
  local want_ols=0 prev="" a; local -a out=()
  for a in "$@"; do
    if [ "$prev" = "--server" ] && { [ "$a" = ols ] || [ "$a" = openlitespeed ]; }; then
      want_ols=1; a=nginx
    fi
    out+=("$a"); prev="$a"
  done
  if [ "$want_ols" = 1 ]; then ols_install || die "OpenLiteSpeed install failed"; fi
  _bh_shared_site_add "${out[@]}"
  if [ "$want_ols" = 1 ]; then site_set_server "$1" ols; fi
}

# site server: nginx|apache|ols (full replacement — the shared one only knows nginx|apache).
site_set_server() {
  [ $# -ge 2 ] || die "usage: bhserve site server <name> <nginx|apache|ols>"
  local name="$1" newsrv="$2"; valid_site_name "$name"
  local conf; conf="$(vhost_file "$1")"
  [ -f "$conf" ] || die "no site '$name'"
  case "$newsrv" in openlitespeed) newsrv=ols ;; esac
  case "$newsrv" in nginx|apache|ols) ;; *) die "server must be nginx, apache or ols" ;; esac
  [ "$newsrv" != apache ] || svc_installed httpd || die "apache needs httpd — bhserve install httpd"
  if [ "$newsrv" = ols ]; then ols_install || die "OpenLiteSpeed install failed"; fi
  local domain root php oldsrv
  oldsrv="$(vhost_server "$conf")"
  if bh_did site server "$name" "$newsrv"; then
    if [ "$oldsrv" = ols ] && [ "$newsrv" != ols ]; then $SUDO rm -rf "$LSWS_ROOT/conf/vhosts/bhserve-$name" 2>/dev/null || true; fi
    if [ "$newsrv" = ols ] || [ "$oldsrv" = ols ]; then _ols_apply; fi
    return 0
  fi
  domain="$(awk '/server_name/{print $2; exit}' "$conf" | tr -d ';')"
  root="$(vhost_root_read "$conf")"
  php="$(sed -n 's/.*php=\([^[:space:]]*\).*/\1/p' "$conf" | head -1)"
  [ "$newsrv" = nginx ] && rm -f "$BH_HOME/apache/sites/$name.conf"
  if [ "$oldsrv" = ols ] && [ "$newsrv" != ols ]; then
    $SUDO rm -rf "$LSWS_ROOT/conf/vhosts/bhserve-$name" 2>/dev/null || true
  fi
  render_site_vhost "$name" "$domain" "$root" "$php" "$newsrv"
  [ "$newsrv" = apache ] && apache_start >/dev/null 2>&1 || true
  ok "$name now served by $newsrv"
  apache_reload
  if [ "$newsrv" = ols ] || [ "$oldsrv" = ols ]; then _ols_apply; fi
  maybe_reload_nginx
}

# site php / site root: after the shared logic re-renders, sync + graceful-reload OLS when the
# site is OLS-backed (its extprocessor socket / docRoot changed).
eval "$(declare -f site_set_php | sed '1s/^site_set_php/_bh_shared_site_set_php/')"
site_set_php(){
  _bh_shared_site_set_php "$@"; local rc=$?
  local conf; conf="$(vhost_file "$1")"
  if [ -f "$conf" ] && [ "$(vhost_server "$conf")" = ols ]; then _ols_apply; fi
  return $rc
}
eval "$(declare -f site_set_root | sed '1s/^site_set_root/_bh_shared_site_set_root/')"
site_set_root(){
  _bh_shared_site_set_root "$@"; local rc=$?
  local conf; conf="$(vhost_file "$1")"
  if [ -f "$conf" ] && [ "$(vhost_server "$conf")" = ols ]; then _ols_apply; fi
  return $rc
}

# site subdomain add/rm: OLS's listener/vhost domain map is generated FROM the nginx vhosts
# (_ols_sync_config), so an OLS-backed site's alias change must resync + reload OLS too — else
# the new subdomain reaches nginx but OLS has no mapping for its Host and serves the wrong page.
eval "$(declare -f site_subdomain | sed '1s/^site_subdomain/_bh_shared_site_subdomain/')"
site_subdomain(){
  _bh_shared_site_subdomain "$@"; local rc=$?
  case "${1:-}" in add|rm|remove)
    local conf; conf="$(vhost_file "${2:-}")"
    if [ -f "$conf" ] && [ "$(vhost_server "$conf")" = ols ]; then _ols_apply; fi ;;
  esac
  return $rc
}

# Switching an OpenLiteSpeed site on or off changes that server's own list too.
eval "$(declare -f site_toggle | sed '1s/^site_toggle/_bh_shared_site_toggle/')"
site_toggle(){
  _bh_shared_site_toggle "$@"
  local conf; conf="$(vhost_file "$1")"
  if [ -f "$conf" ] && [ "$(vhost_server "$conf")" = ols ]; then _ols_apply; fi
}
# A new domain ending: the addresses are in /etc/hosts, and OpenLiteSpeed has its own list of them.
tld_changed(){
  hosts_sync_all
  if have_ols_sites; then _ols_apply; fi
}

# The web tools' files lie in the user's own folder, where a planted link would make root write somewhere else:
# download and write them as the user.
_bh_other_user(){ [ "$(id -u)" = 0 ] && [ -n "${USER_NAME:-}" ] && [ "$USER_NAME" != root ]; }
eval "$(declare -f pma_files | sed '1s/^pma_files/_bh_shared_pma_files/')"
pma_files(){ if _bh_other_user; then _bh_run_user pma _files "$1"; else _bh_shared_pma_files "$1"; fi; }
eval "$(declare -f pma_write_config | sed '1s/^pma_write_config/_bh_shared_pma_write_config/')"
pma_write_config(){ if _bh_other_user; then _bh_run_user pma _login; else _bh_shared_pma_write_config; fi; }
eval "$(declare -f adminer_files | sed '1s/^adminer_files/_bh_shared_adminer_files/')"
adminer_files(){ if _bh_other_user; then _pg_user_role start || true; _bh_run_user adminer _files "$1"; else _bh_shared_adminer_files "$1"; fi; }
eval "$(declare -f adminer_write_login | sed '1s/^adminer_write_login/_bh_shared_adminer_write_login/')"
adminer_write_login(){
  if ! _bh_other_user; then _bh_shared_adminer_write_login; return; fi
  [ -d "$BH_HOME/apps/adminer" ] || return 0
  _pg_user_role || true; _bh_run_user adminer _login
}
_rm_app_dir(){ _bh_own_home; _bh_as_owner rm -rf "${BH_HOME:?}/apps/${1:?}"; }

# site rm: also drop the OLS vhost + resync when the removed site was OLS-backed.
eval "$(declare -f site_rm | sed '1s/^site_rm/_bh_shared_site_rm/')"
site_rm(){
  local _name="" _a _was_ols=0
  local _prev=""
  for _a in "$@"; do case "$_prev:$_a" in --expect-*) ;; *:--*) ;; *) _name="$_a" ;; esac; _prev="$_a"; done
  if [ -n "$_name" ] && [ -f "$(vhost_file "$_name")" ] \
     && [ "$(vhost_server "$(vhost_file "$_name")")" = ols ]; then _was_ols=1; fi
  _bh_shared_site_rm "$@"; local rc=$?
  if [ "$_was_ols" = 1 ]; then
    $SUDO rm -rf "$LSWS_ROOT/conf/vhosts/bhserve-$_name" 2>/dev/null || true
    _ols_apply
  fi
  return $rc
}

# start/stop: `bhserve start|stop ols`, OLS joins `start all` (when it has sites) + `stop all`.
eval "$(declare -f start_all | sed '1s/^start_all/_bh_shared_start_all/')"
start_all(){
  # a browser installed since last time gets the local CA too (no-op without mkcert's CA)
  if [ -f "$(_bh_mkcert_root)/rootCA.pem" ]; then _bh_ca_trust >/dev/null 2>&1 || true; fi
  local rc=0; _bh_shared_start_all "$@" || rc=$?
  have_ols_sites && ols_start >/dev/null 2>&1 || true
  return $rc
}
eval "$(declare -f cmd_start | sed '1s/^cmd_start/_bh_shared_cmd_start/')"
cmd_start(){
  case "${1:-}" in ols|openlitespeed) ols_start; return $? ;; esac
  _bh_shared_cmd_start "$@"
}
eval "$(declare -f cmd_stop | sed '1s/^cmd_stop/_bh_shared_cmd_stop/')"
cmd_stop(){
  case "${1:-}" in
    ols|openlitespeed) ols_stop; return $? ;;
    all) _bh_shared_cmd_stop "$@"; local rc=$?; ols_running && ols_stop >/dev/null 2>&1 || true; return $rc ;;
  esac
  _bh_shared_cmd_stop "$@"
}

# ── Apache2 main config (Debian) ──────────────────────────────────────────────────────────────────
# The shared render_apache_main writes a Homebrew-shaped config (ServerRoot /opt/httpd, modules under
# /opt/httpd/lib/httpd/…) that Debian's apache2 REJECTS ("ServerRoot must be a valid directory") — so
# Apache never started on Linux (the Services page showed it perpetually "inactive"). Rewrite it for
# Debian: modules live in /usr/lib/apache2/modules, ServerRoot is a real dir, run as the invoking user,
# PidFile where apache_running looks. PHP is proxied to the php-fpm socket (mod_proxy_fcgi), so no CGI
# startup-warning issue. A catch-all default vhost first = no cross-site flash on a server switch.
render_apache_main() {
  local conf="$BH_HOME/apache/httpd.conf" moddir="/usr/lib/apache2/modules"
  mkdir -p "$BH_HOME/apache/sites" "$BH_HOME/run" "$BH_HOME/logs"
  local mime="/etc/mime.types"; [ -f "$mime" ] || mime="/etc/apache2/mime.types"
  cat > "$conf" <<APACHE
# Generated by BHServe (Linux) — apache2 backend behind nginx. Do not edit by hand.
ServerRoot "$BH_HOME/apache"
Listen 127.0.0.1:$APACHE_PORT
LoadModule mpm_event_module $moddir/mod_mpm_event.so
LoadModule authz_core_module $moddir/mod_authz_core.so
LoadModule dir_module $moddir/mod_dir.so
LoadModule mime_module $moddir/mod_mime.so
LoadModule rewrite_module $moddir/mod_rewrite.so
LoadModule headers_module $moddir/mod_headers.so
LoadModule setenvif_module $moddir/mod_setenvif.so
LoadModule env_module $moddir/mod_env.so
LoadModule alias_module $moddir/mod_alias.so
LoadModule proxy_module $moddir/mod_proxy.so
LoadModule proxy_fcgi_module $moddir/mod_proxy_fcgi.so
ServerName localhost
User ${USER_NAME:-$(id -un)}
Group ${GROUP_NAME:-$(id -gn)}
PidFile "$BH_HOME/run/httpd.pid"
DefaultRuntimeDir "$BH_HOME/run"
Mutex file:$BH_HOME/run default
TypesConfig "$mime"
DirectoryIndex index.php index.html index.htm
ErrorLog "$BH_HOME/logs/apache-error.log"
LogLevel warn
LimitRequestBody 0
<Directory />
    AllowOverride none
    Require all denied
</Directory>
# Catch-all default vhost FIRST → an unmatched Host (e.g. a vhost momentarily missing during a
# server switch) gets a clean deny, never another site's page.
<VirtualHost 127.0.0.1:$APACHE_PORT>
    ServerName bhserve-default.invalid
    <Location "/">
        Require all denied
    </Location>
</VirtualHost>
IncludeOptional $BH_HOME/apache/sites/*.conf
APACHE
  ok "apache main config: $conf"
}

# ── Clean version strings for the Linux web servers ─────────────────────────────────────────────────
# The shared probe_version special-cases *httpd* → `-v`, but Debian's binary is /usr/sbin/apache2
# (no match) → it fell to `apache2 --version`, which prints a TIMESTAMPED [core:warn] line. That value
# CHANGES every 4s api refresh → the Services page recomputed its signature and rebuilt the whole list
# → constant flashing, and the rebuild reset the auto-start star mid-click. OpenLiteSpeed's probe
# (lswsctrl) isn't a version command either. Give both a stable, clean version; delegate the rest.
eval "$(declare -f probe_version | sed '1s/^probe_version/_bh_shared_probe_version/')"
probe_version(){
  case "$1" in
    */apache2)
      printf '%s' "$("$1" -v 2>/dev/null | grep -im1 'Apache/')" | tr -d '\n' | cut -c1-46; return ;;
    */lswsctrl|*/lshttpd|*/lsws)
      local v; v="$(head -1 /usr/local/lsws/VERSION 2>/dev/null)"
      [ -n "$v" ] && { printf 'OpenLiteSpeed %s' "$v"; return; }
      printf '%s' "$(/usr/local/lsws/bin/lshttpd -v 2>/dev/null | grep -io 'LiteSpeed/[0-9.]*' | head -1)"; return ;;
  esac
  _bh_shared_probe_version "$1"
}

# ── Root does not write into the user's folders ──────────────────────────────
# ~/.bhserve and the sites belong to the user, so any program of theirs could put a link there and make
# root write through it somewhere else. As root we therefore run the functions that write there as the user
# (`_fn`), and keep for root what needs root: /etc/hosts, services, and the web servers in the old mode.
_bh_as_user_fn(){ BHSERVE_USER_PART=1 _bh_run_user _fn "$@"; }
_bh_wrap(){ # function wrapper: root → wrapper, user → the function itself
  local f="$1"
  eval "$(declare -f "$f" | sed "1s/^$f/_bh_own_$f/")"
  eval "$f(){ if _bh_other_user; then $2 $f \"\$@\"; else _bh_own_$f \"\$@\"; fi; }"
}
# OpenLiteSpeed keeps its sites in root's own folder.
_bh_write_fn(){
  if [ "$1" = render_site_vhost ] && [ "${6:-}" = ols ]; then "_bh_own_$1" "${@:2}"; return; fi
  if [ "$1" = tool_autosecure ]; then _bh_ca_trust >/dev/null || true; fi   # the system's trust store is root's
  _bh_as_user_fn "$@" || return $?
  if [ "$1" = render_fpm_pool ]; then _bh_pool_restart "$2"; fi
}
# New pool settings need a restart. The user's half does it itself, unless PHP still runs as root (old mode).
_bh_pool_restart(){
  if _bh_rootless || ! fpm_running "$1"; then return 0; fi
  fpm_stop "$1" >/dev/null 2>&1 || true
  fpm_start "$1" >/dev/null 2>&1 || true
}
# Make a folder and give it to the user. Where they may, they make it themselves; root follows no link and no "..".
_bh_make_folder(){
  local d="$1" up new
  if _bh_as_owner test -d "$d" || _bh_as_owner mkdir -p -- "$d" 2>/dev/null; then return 0; fi
  up="$d"; new=""
  while [ ! -e "$up" ] && [ ! -L "$up" ]; do new="$up"; up="$(dirname -- "$up")"; done
  case "$d/" in */../*|*/./*) up="" ;; esac
  if [ -z "$new" ] || [ "$(readlink -f -- "$up")" != "$up" ]; then die "the folder $d can't be made"; fi
  mkdir -p -- "$d" && chown -hR "$USER_NAME":"$GROUP_NAME" "$new" || die "the folder $d can't be made"
}
# Site actions: all of it as the user, then root brings the servers in line.
_bh_site_fn(){
  local fn="$1" a prev="" type="" root="" server="" rc=0 k; shift
  for a in "$@"; do case "$prev" in --type) type="$a" ;; --root|--dir) root="$a" ;; --server) server="$a" ;; esac; prev="$a"; done
  # Only OpenLiteSpeed sites still go the old way. A Node or Python app never does: root must not run what is in its folder.
  if [ "$fn" = site_set_server ]; then server="${2:-}"; fi
  case "$fn" in nodesite_*|pysite_*) ;; *)
  case "$server" in ols|openlitespeed) "_bh_own_$fn" "$@"; return ;; esac
  for a in "$@"; do
    a="$(vhost_file "${a%".$(jget tld test)"}")"
    if [ -f "$a" ] && [ "$(vhost_server "$a")" = ols ]; then "_bh_own_$fn" "$@"; return; fi
  done ;; esac
  if [ "$fn" = site_add ]; then
    [ -n "$root" ] || root="$(jget sites_root "$HOME/BHServe/www")/$1"
    if [ "$type" = laravel ]; then root="$root/public"; fi
  fi
  if [ "$fn" = site_set_root ]; then   # an app has no folder to change: refused by the user's half, so none is made
    a="$(vhost_file "$1")"; case "$([ -f "$a" ] && vhost_server "$a")" in ""|node|python|proxy) ;; *) root="${2:-}" ;; esac
  fi
  # Outside the user's home only root can make the folder; all the rest is done as the user.
  case "$root" in "$HOME"/*) ;; /*) _bh_make_folder "$root" ;; esac
  case "$fn" in *secure|site_add) _bh_ca_trust >/dev/null || true ;; esac
  case "$type" in ""|others) ;; *) db_ready_rootblank || true ;; esac
  _bh_as_user_fn "$fn" "$@" || rc=$?
  [ "$rc" = 0 ] || return "$rc"
  for k in $(site_php_keys); do
    case "$fn" in site_add|site_set_php) _bh_pool_restart "$k" ;; esac
    if svc_installed "$k" && ! fpm_running "$k"; then fpm_start "$k" >/dev/null 2>&1 || true; fi
  done
  if have_apache_sites && ! apache_running; then apache_start >/dev/null 2>&1 || true; else apache_reload; fi
  case "$fn" in
    *secure) hosts_sync_all; nginx_restart >/dev/null 2>&1 || warn "restart nginx (bhserve restart nginx)" ;;
    *) maybe_reload_nginx ;;
  esac
}
for _f in render_nginx_main migrate_vhost_binds render_apache_main apache_heal_vhosts render_fpm_pool json_set \
          vhosts_keep vhosts_back vhost_new_tld render_nginx_node_vhost \
          enable_svc disable_svc tool_autosecure render_nginx_proxy_site render_nginx_ols_proxy_vhost render_site_vhost; do _bh_wrap "$_f" _bh_write_fn; done
for _f in site_add site_rm site_set_php site_set_root site_set_server site_toggle site_subdomain \
          nodesite_add nodesite_rm nodesite_start nodesite_stop pysite_add pysite_rm pysite_start pysite_stop \
          cmd_secure cmd_unsecure cmd_resecure; do _bh_wrap "$_f" _bh_site_fn; done
unset _f
# The user's half of such a run: servers and /etc/hosts are root's half, right after it.
if [ "${BHSERVE_USER_PART:-}" = 1 ] && [ "$(id -u)" != 0 ]; then
  for _f in hosts_sync_all nginx_reload maybe_reload_nginx nginx_start nginx_restart apache_start apache_reload _bh_ca_trust; do
    eval "$_f(){ :; }"
  done
  if ! _bh_rootless; then fpm_start(){ :; }; fpm_stop(){ :; }; fi   # PHP runs as root there
  unset _f
fi

# Linux-only verb, not in the shared dispatch: intercept it here (platform-linux.sh is sourced just
# before the shared `case`), so the shared engine + macOS build stay untouched.
case "${1:-}" in
  self-update|self_update|selfupdate) cmd_self_update "${@:2}"; exit $? ;;
  _fn) [ "$(id -u)" != 0 ] && [ "${BHSERVE_USER_PART:-}" = 1 ] && declare -F "${2:-}" >/dev/null || exit 2; shift; "$@"; exit $? ;;
esac
