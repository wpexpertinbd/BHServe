#!/bin/bash
# Linux, password-less mode: the root engine starts, tests, reloads and stops nginx/Apache through this,
# so root never parses (or loads modules from) a config the desktop user can edit.
#   as-user.sh is linked/copied as nginx-as-user and apache2-as-user; the name picks the program.
case "${0##*/}" in
  nginx-as-user)   bin=/usr/sbin/nginx ;;
  apache2-as-user) bin=/usr/sbin/apache2 ;;
  *) echo "unknown name" >&2; exit 2 ;;
esac
# Already the desktop user (the new engine asks nginx about its files): only root can and has to change over.
[ "$(id -u)" = 0 ] || exec "$bin" "$@"
u="${BH_DROP_USER:-}"
[ -n "$u" ] && [ "$(id -u "$u" 2>/dev/null || echo 0)" != 0 ] || { echo "no desktop user to run as" >&2; exit 2; }
exec runuser -u "$u" -- "$bin" "$@"
