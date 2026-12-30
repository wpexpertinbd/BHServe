# How version 2.6.0 wrote the nginx file of an OpenLiteSpeed site. Only for the comparison in crates/bhserve-core/src/vhost.rs.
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
