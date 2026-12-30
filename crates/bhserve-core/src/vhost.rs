//! The text of every file nginx and Apache read on macOS and Linux. Only text is made here; nothing is written.
//! It must be the same as the old engine's, byte for byte (`engine/tests/compare.sh`): users have these files, and a
//! difference would show up as a changed site after an update.

/// What the files need to know about this computer.
pub struct Place {
    /// `~/.bhserve`
    pub home: String,
    /// Homebrew's folder; the packages' folder on Linux.
    pub prefix: String,
    pub http: u16,
    pub https: u16,
    /// macOS passes 80 and 443 on to nginx, which then listens on 20000 + the port as the user.
    pub ports_passed_on: bool,
    pub user: String,
    pub group: String,
}

/// One site as its files describe it.
pub struct Site {
    pub name: String,
    /// The main name first, then the subdomains.
    pub names: Vec<String>,
    pub root: String,
    /// The PHP as written in the file: `php@8.4`
    pub php: String,
    pub socket: String,
    /// Is there a certificate for the main name?
    pub secure: bool,
}

pub const APACHE_PORT: u16 = 8080;
pub const OLS_PORT: u16 = 8088;

/// Put values into a template: `@key@`. One pass, so a value that looks like a key stays what it is.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    template
        .split('@')
        .enumerate()
        .map(|(i, part)| match i % 2 {
            0 => part,
            _ => values.iter().find(|(k, _)| *k == part).map_or("?", |(_, v)| *v),
        })
        .collect()
}

impl Site {
    fn domain(&self) -> &str {
        self.names.first().map_or("", String::as_str)
    }
}

impl Place {
    /// The port nginx really listens on for a public one.
    pub fn listen_port(&self, port: u16) -> u16 {
        if self.ports_passed_on && port < 1024 { 20000 + port } else { port }
    }

    fn listen(&self, s: &Site) -> String {
        let (d, h) = (s.domain(), &self.home);
        let http = format!("    listen 127.0.0.1:{};\n", self.listen_port(self.http));
        if s.secure {
            let port = self.listen_port(self.https);
            format!("{http}    listen 127.0.0.1:{port} ssl;\n    ssl_certificate {h}/certs/{d}.pem;\n    ssl_certificate_key {h}/certs/{d}-key.pem;")
        } else {
            format!("{http}    # HTTPS not provisioned — run: bhserve secure {d}")
        }
    }

    fn site_file(&self, template: &str, s: &Site, more: &[(&str, &str)]) -> String {
        let (listen, names) = (self.listen(s), s.names.join(" "));
        let mut values = vec![
            ("name", s.name.as_str()),
            ("domain", s.domain()),
            ("names", &names),
            ("listen", &listen),
            ("root", &s.root),
            ("php", &s.php),
            ("socket", &s.socket),
            ("home", &self.home),
            ("prefix", &self.prefix),
        ];
        values.extend_from_slice(more);
        fill(template, &values)
    }

    /// nginx serves the site itself.
    pub fn nginx_php(&self, s: &Site) -> String {
        let port = if self.ports_passed_on { "        fastcgi_param SERVER_PORT $bh_port;" } else { "" };
        self.site_file(NGINX_PHP, s, &[("port-line", port)])
    }

    /// nginx in front of Apache, which reads .htaccess files.
    pub fn nginx_before_apache(&self, s: &Site) -> String {
        self.in_front(s, "apache", "Apache", APACHE_PORT)
    }
    /// nginx in front of OpenLiteSpeed (Linux).
    pub fn nginx_before_ols(&self, s: &Site) -> String {
        self.in_front(s, "ols", "OpenLiteSpeed", OLS_PORT)
    }
    fn in_front(&self, s: &Site, server: &str, label: &str, port: u16) -> String {
        self.site_file(NGINX_FRONT, s, &[("server", server), ("label", label), ("port", &port.to_string())])
    }

    /// A program on a local port, such as Mailpit.
    pub fn nginx_proxy(&self, s: &Site, port: u16) -> String {
        self.site_file(NGINX_PROXY, s, &[("port", &port.to_string())])
    }

    /// A Node or Python app. `api`: the port of the backend and the paths that go to it.
    pub fn nginx_app(&self, s: &Site, kind: &str, port: u16, api: Option<(u16, &str)>) -> String {
        let api = api.map(|(port, paths)| {
            let plain = !paths.is_empty() && paths.chars().all(|c| c.is_ascii_alphanumeric() || "_.|-".contains(c));
            // v1.0 is not v1x0
            let paths = if plain { paths.replace('.', "\\.") } else { paths.to_string() };
            fill(NGINX_API, &[("paths", &paths), ("port", &port.to_string())])
        });
        self.site_file(NGINX_APP, s, &[("kind", kind), ("port", &port.to_string()), ("api", &api.unwrap_or_default())])
    }

    /// Apache's own file for a site.
    pub fn apache(&self, s: &Site) -> String {
        let aliases: String = s.names.iter().skip(1).map(|n| format!(" {n}")).collect();
        let line = if aliases.is_empty() { aliases } else { format!("    ServerAlias{aliases}\n") };
        self.site_file(APACHE, s, &[("alias-line", &line), ("port", &APACHE_PORT.to_string())])
    }

    /// nginx's main file.
    pub fn nginx_main(&self) -> String {
        let redirect = if self.ports_passed_on { "    absolute_redirect off;   # or nginx would send browsers to its own port" } else { "" };
        fill(
            NGINX_MAIN,
            &[
                ("home", &self.home),
                ("prefix", &self.prefix),
                ("user", &self.user),
                ("group", &self.group),
                ("http", &self.http.to_string()),
                ("https", &self.https.to_string()),
                ("listen-port", &self.listen_port(self.http).to_string()),
                ("redirect", redirect),
            ],
        )
    }
}

/// Apache's main file. Homebrew's and Debian's Apache keep their parts in different places.
pub fn apache_main(mac: bool, home: &str, prefix: &str, user: &str, group: &str, mime: &str) -> String {
    let modules = if mac { format!("{prefix}/opt/httpd/lib/httpd/modules") } else { "/usr/lib/apache2/modules".into() };
    let port = APACHE_PORT.to_string();
    let values = [("home", home), ("prefix", prefix), ("user", user), ("group", group), ("mime", mime), ("modules", &modules), ("port", &port)];
    fill(if mac { APACHE_MAIN_MAC } else { APACHE_MAIN_LINUX }, &values)
}

const APACHE_MAIN_MAC: &str = r#"# Generated by BHServe — Apache backend behind nginx. Do not edit by hand.
ServerRoot "@prefix@/opt/httpd"
Listen 127.0.0.1:@port@
LoadModule mpm_event_module @modules@/mod_mpm_event.so
LoadModule authz_core_module @modules@/mod_authz_core.so
LoadModule unixd_module @modules@/mod_unixd.so
LoadModule dir_module @modules@/mod_dir.so
LoadModule mime_module @modules@/mod_mime.so
LoadModule rewrite_module @modules@/mod_rewrite.so
LoadModule headers_module @modules@/mod_headers.so
LoadModule setenvif_module @modules@/mod_setenvif.so
LoadModule log_config_module @modules@/mod_log_config.so
LoadModule env_module @modules@/mod_env.so
LoadModule alias_module @modules@/mod_alias.so
LoadModule proxy_module @modules@/mod_proxy.so
LoadModule proxy_fcgi_module @modules@/mod_proxy_fcgi.so
ServerName localhost
User @user@
Group @group@
PidFile "@home@/run/httpd.pid"
DefaultRuntimeDir "@home@/run"
TypesConfig "@prefix@/etc/httpd/mime.types"
DirectoryIndex index.php index.html index.htm
ErrorLog "@home@/logs/apache-error.log"
LogLevel warn
LimitRequestBody 0
<Directory />
    AllowOverride none
    Require all denied
</Directory>
# Catch-all, loaded BEFORE the sites: Apache answers an unknown Host with its FIRST vhost, so a
# request for a site it doesn't serve (e.g. mid apache->nginx switch, while an old nginx worker
# still proxies here) got ANOTHER site's content. Now it's a plain 403. (win-v1.0.65 parity)
<VirtualHost 127.0.0.1:@port@>
    ServerName bhserve-default.invalid
    DocumentRoot "@home@/apache/default"
    ErrorDocument 403 "No site is served here (BHServe). If you just switched this site's web server, reload the page."
</VirtualHost>
IncludeOptional @home@/apache/sites/*.conf
"#;

const APACHE_MAIN_LINUX: &str = r#"# Generated by BHServe (Linux) — apache2 backend behind nginx. Do not edit by hand.
ServerRoot "@home@/apache"
Listen 127.0.0.1:@port@
LoadModule mpm_event_module @modules@/mod_mpm_event.so
LoadModule authz_core_module @modules@/mod_authz_core.so
LoadModule dir_module @modules@/mod_dir.so
LoadModule mime_module @modules@/mod_mime.so
LoadModule rewrite_module @modules@/mod_rewrite.so
LoadModule headers_module @modules@/mod_headers.so
LoadModule setenvif_module @modules@/mod_setenvif.so
LoadModule env_module @modules@/mod_env.so
LoadModule alias_module @modules@/mod_alias.so
LoadModule proxy_module @modules@/mod_proxy.so
LoadModule proxy_fcgi_module @modules@/mod_proxy_fcgi.so
ServerName localhost
User @user@
Group @group@
PidFile "@home@/run/httpd.pid"
DefaultRuntimeDir "@home@/run"
Mutex file:@home@/run default
TypesConfig "@mime@"
DirectoryIndex index.php index.html index.htm
ErrorLog "@home@/logs/apache-error.log"
LogLevel warn
LimitRequestBody 0
<Directory />
    AllowOverride none
    Require all denied
</Directory>
# Catch-all default vhost FIRST → an unmatched Host (e.g. a vhost momentarily missing during a
# server switch) gets a clean deny, never another site's page.
<VirtualHost 127.0.0.1:@port@>
    ServerName bhserve-default.invalid
    <Location "/">
        Require all denied
    </Location>
</VirtualHost>
IncludeOptional @home@/apache/sites/*.conf
"#;

const NGINX_PHP: &str = r#"# BHServe site: @name@  (@domain@)  php=@php@ server=nginx
server {
@listen@
    server_name @names@;
    root "@root@";
    index index.php index.html index.htm;

    access_log @home@/logs/@name@-access.log;
    error_log  @home@/logs/@name@-error.log;

    location / { try_files $uri $uri/ /index.php?$query_string; }

    location ~ \.php$ {
        try_files $uri =404;
        include @prefix@/etc/nginx/fastcgi_params;
@port-line@
        fastcgi_pass unix:@socket@;
        fastcgi_index index.php;
        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
        fastcgi_param PATH_INFO $fastcgi_path_info;
    }

    location ~ /\.(?!well-known).* { deny all; }
}
"#;

const NGINX_FRONT: &str = r#"# BHServe site: @name@  (@domain@)  php=@php@ server=@server@
server {
@listen@
    server_name @names@;
    root "@root@";   # served by @label@ (:@port@); kept for tooling/metadata

    access_log @home@/logs/@name@-access.log;
    error_log  @home@/logs/@name@-error.log;

    location / {
        proxy_pass http://127.0.0.1:@port@;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 600;
    }
}
"#;

const NGINX_PROXY: &str = r#"# BHServe site: @name@  (@domain@)  php=- server=proxy
server {
@listen@
    server_name @names@;
    location / {
        proxy_pass http://127.0.0.1:@port@;
        proxy_set_header Host $host;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 600;
    }
}
"#;

const NGINX_API: &str = r#"
    location ~ ^/(@paths@)(/|$) {
        proxy_pass http://127.0.0.1:@port@;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 600;
    }"#;

const NGINX_APP: &str = r#"# BHServe site: @name@  (@domain@)  php=- server=@kind@
server {
@listen@
    server_name @names@;
    access_log @home@/logs/@name@-access.log;
    error_log  @home@/logs/@name@-error.log;
    client_max_body_size 2048m;
@api@
    location / {
        proxy_pass http://127.0.0.1:@port@;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 600;
    }
}
"#;

const APACHE: &str = r#"# BHServe Apache backend: @name@ (@domain@) php=@php@
<VirtualHost 127.0.0.1:@port@>
    ServerName @domain@
@alias-line@    # TLS terminates at nginx; mark proxied-https requests so PHP sees $_SERVER['HTTPS'].
    # Without this, https-enforcing apps (FOSSBilling/WHMCS/WordPress) see plain HTTP and
    # redirect to https forever (ERR_TOO_MANY_REDIRECTS).
    SetEnvIf X-Forwarded-Proto "https" HTTPS=on
    DocumentRoot "@root@"
    <Directory "@root@">
        Options Indexes FollowSymLinks
        AllowOverride All
        Require all granted
    </Directory>
    <FilesMatch \.php$>
        SetHandler "proxy:unix:@socket@|fcgi://localhost/"
    </FilesMatch>
    ErrorLog "@home@/logs/@name@-apache-error.log"
</VirtualHost>
"#;

const NGINX_MAIN: &str = r#"# Generated by BHServe — do not edit by hand (regenerated on init / site changes).
# If the master has to run as root (to bind :80/:443), workers drop to the invoking user so
# they can read the user-owned PHP-FPM sockets and mkcert keys (else 502 / TLS fail).
user @user@ @group@;
worker_processes auto;
worker_rlimit_nofile 65535;
error_log @home@/logs/nginx-error.log;
pid @home@/run/nginx.pid;
events {
    worker_connections 4096;
    multi_accept on;
}
http {
    include @prefix@/etc/nginx/mime.types;
    default_type application/octet-stream;
    access_log @home@/logs/nginx-access.log;
    client_body_temp_path @home@/tmp/client_body;
    proxy_temp_path       @home@/tmp/proxy;
    fastcgi_temp_path     @home@/tmp/fastcgi;
    uwsgi_temp_path       @home@/tmp/uwsgi;
    scgi_temp_path        @home@/tmp/scgi;

    # performance
    sendfile on;
    tcp_nopush on;
    tcp_nodelay on;
    keepalive_timeout 65;
    reset_timedout_connection on;
    types_hash_max_size 4096;
    server_names_hash_bucket_size 128;
    server_tokens off;
    client_max_body_size 2048m;
    client_body_buffer_size 256k;
    client_header_buffer_size 4k;
    large_client_header_buffers 4 16k;

    # fastcgi tuning (big apps + slow imports)
    fastcgi_buffers 16 16k;
    fastcgi_buffer_size 32k;
    fastcgi_busy_buffers_size 64k;
    fastcgi_read_timeout 600;
    fastcgi_connect_timeout 60;

    # static-file fd cache
    open_file_cache max=10000 inactive=30s;
    open_file_cache_valid 60s;
    open_file_cache_min_uses 2;
    open_file_cache_errors on;

    # gzip
    gzip on;
    gzip_comp_level 5;
    gzip_min_length 256;
    gzip_proxied any;
    gzip_vary on;
    gzip_types text/plain text/css text/xml text/javascript application/json
               application/javascript application/xml application/xml+rss
               application/rss+xml image/svg+xml application/wasm font/ttf font/otf;

    # The port the browser used (on macOS nginx itself may listen on 20000 + it).
    map $scheme $bh_port { default @http@; https @https@; }
@redirect@

    # Catch-all default so an unknown host doesn't leak the first site.
    server {
        listen 127.0.0.1:@listen-port@ default_server;
        server_name _;
        return 444;
    }

    include @home@/nginx/sites/*.conf;
}
"#;

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// The old engine's functions write every kind of file into a scratch folder.
    const OLD: &str = r#"
        set --; . "$LIB"; set -euo pipefail
        BREW_PREFIX=/opt/homebrew; USER_NAME=me; GROUP_NAME=staff; OLS_PORT=8088
        ports_ready(){ [ "$PASSED_ON" = true ]; }
        eval "$(sed -n '/^render_nginx_ols_proxy_vhost(){/,/^  ok /p' "$LINUX"; echo '}')"
        php="$ROOT_DIR"; d=test
        render_nginx_php_vhost plain plain.$d "$php" php@8.4
        render_nginx_php_vhost secure secure.$d "$php" php
        render_apache_vhost plain plain.$d "$php" php@8.4
        render_apache_vhost secure secure.$d "$php" php
        render_nginx_proxy_vhost apache apache.$d "$php" php@7.4
        render_nginx_ols_proxy_vhost ols ols.$d "$php" php@8.5
        render_nginx_proxy_site mailpit mailpit.$d 8025
        render_nginx_node_vhost node node.$d 3000 8000 'api|v1.0|up'
        render_nginx_node_vhost odd odd.$d 3000 8000 'a.b|(x)'
        render_nginx_node_vhost alone alone.$d 3001 "" 'api|up'
        render_nginx_node_vhost py py.$d 5000 "" "" python
        render_nginx_main "$(jget http_port 80)"
    "#;

    fn site(home: &str, root: &str, name: &str, php: &str, aliases: &[&str], secure: bool) -> Site {
        let label = if php == "php" { "default" } else { php.strip_prefix("php@").unwrap_or(php) };
        Site {
            name: name.into(),
            names: std::iter::once(format!("{name}.test")).chain(aliases.iter().map(|a| a.to_string())).collect(),
            root: root.into(),
            php: php.into(),
            socket: format!("{home}/run/php-{label}.sock"),
            secure,
        }
    }

    fn compare(dir: &Path, http: u16, https: u16, passed_on: bool) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine");
        let home = dir.join("my home/.bhserve");
        for d in ["config", "nginx/sites", "apache/sites", "certs"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let h = home.to_str().unwrap();
        let root = format!("{h}/www/My Site & \"x\" @name@ $1 `y` ünï");
        std::fs::write(home.join("config/bhserve.json"), format!("{{\n  \"http_port\": {http},\n  \"https_port\": {https}\n}}\n")).unwrap();
        std::fs::write(home.join("nginx/sites/secure.conf"), "server_name secure.test api.secure.test www.secure.test;\n").unwrap();
        for f in ["secure.test.pem", "secure.test-key.pem", "plain.test.pem"] {
            std::fs::write(home.join("certs").join(f), "").unwrap(); // a certificate without its key does not count
        }
        let engine = std::fs::read_to_string(repo.join("bhserve")).unwrap();
        let (functions, _) = engine.split_once("\ncase \"${1:-doctor}\" in\n").unwrap();
        std::fs::write(dir.join("lib.sh"), functions).unwrap();
        let old = Command::new("/bin/bash")
            .args(["-c", OLD])
            .env("LIB", dir.join("lib.sh"))
            .env("LINUX", repo.join("platform-linux.sh"))
            .env("BHSERVE_HOME", &home)
            .env("ROOT_DIR", &root)
            .env("PASSED_ON", passed_on.to_string())
            .output()
            .unwrap();
        assert!(old.status.success(), "{}{}", String::from_utf8_lossy(&old.stdout), String::from_utf8_lossy(&old.stderr));

        let place = Place {
            home: h.into(),
            prefix: "/opt/homebrew".into(),
            http,
            https,
            ports_passed_on: passed_on,
            user: "me".into(),
            group: "staff".into(),
        };
        let s = |name, php| site(h, &root, name, php, &[], false);
        let secure = site(h, &root, "secure", "php", &["api.secure.test", "www.secure.test"], true);
        let new = [
            ("nginx/sites/plain.conf", place.nginx_php(&s("plain", "php@8.4"))),
            ("nginx/sites/secure.conf", place.nginx_php(&secure)),
            ("apache/sites/plain.conf", place.apache(&s("plain", "php@8.4"))),
            ("apache/sites/secure.conf", place.apache(&secure)),
            ("nginx/sites/apache.conf", place.nginx_before_apache(&s("apache", "php@7.4"))),
            ("nginx/sites/ols.conf", place.nginx_before_ols(&s("ols", "php@8.5"))),
            ("nginx/sites/mailpit.conf", place.nginx_proxy(&s("mailpit", "-"), 8025)),
            ("nginx/sites/node.conf", place.nginx_app(&s("node", "-"), "node", 3000, Some((8000, "api|v1.0|up")))),
            ("nginx/sites/odd.conf", place.nginx_app(&s("odd", "-"), "node", 3000, Some((8000, "a.b|(x)")))),
            ("nginx/sites/alone.conf", place.nginx_app(&s("alone", "-"), "node", 3001, None)),
            ("nginx/sites/py.conf", place.nginx_app(&s("py", "-"), "python", 5000, None)),
            ("nginx/nginx.conf", place.nginx_main()),
        ];
        for (file, text) in &new {
            let old = std::fs::read_to_string(home.join(file)).unwrap();
            assert!(old.len() > 200, "{file}: the old engine wrote almost nothing");
            assert_eq!(&old, text, "{file} (http {http}, passed on: {passed_on})");
        }
        let written = ["nginx/sites", "apache/sites"].iter().map(|d| std::fs::read_dir(home.join(d)).unwrap().count()).sum::<usize>();
        assert_eq!(written + 1, new.len(), "a file of the old engine was not compared");
    }

    #[test]
    fn the_same_files_as_the_old_engine() {
        for (i, (http, https, passed_on)) in [(80, 443, true), (80, 443, false), (8080, 8443, true)].into_iter().enumerate() {
            let dir = std::env::temp_dir().join(format!("bhserve-vhost-{}-{i}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            compare(&dir.canonicalize().unwrap(), http, https, passed_on);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_value_is_never_a_template() {
        assert_eq!(fill("a @x@ b @y@", &[("x", "@y@"), ("y", "1")]), "a @y@ b 1");
    }
}
