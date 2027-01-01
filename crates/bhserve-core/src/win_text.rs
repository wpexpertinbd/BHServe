//! What the Windows engine writes into the files of nginx and Apache. Texts only, so they are tested on every system.
//! Lines end with \n here; [`crlf`] makes them Windows lines when a file is written.

/// Where Apache listens behind nginx.
pub const APACHE_PORT: u16 = 8080;

pub fn slashes(path: &str) -> String {
    path.replace('\\', "/")
}
pub fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// What every site file needs to know. `home` with forward slashes.
pub struct Place {
    pub home: String,
    pub http: i32,
    pub https: i32,
}

/// The part of a site that is the same for every kind.
pub struct Front<'a> {
    pub name: &'a str,
    pub domain: &'a str,
    pub aliases: &'a [String],
    /// There is a certificate for the domain.
    pub secure: bool,
}

pub struct App<'a> {
    pub port: i64,
    /// Node: the backend's port, and what goes there ("api|storage").
    pub backend: Option<(i64, &'a str)>,
}

impl Front<'_> {
    fn names(&self) -> String {
        let mut v: Vec<&str> = Vec::new();
        for h in std::iter::once(self.domain).chain(self.aliases.iter().map(String::as_str)) {
            if !h.trim().is_empty() && !v.iter().any(|o| o.eq_ignore_ascii_case(h)) {
                v.push(h);
            }
        }
        v.join(" ")
    }
}

impl Place {
    fn listen(&self, f: &Front) -> String {
        let (home, d) = (&self.home, f.domain);
        let http = format!("    listen 127.0.0.1:{};\n", self.http);
        if !f.secure {
            return format!("{http}    # HTTPS not provisioned — run: bhserve secure {d}");
        }
        format!("{http}    listen 127.0.0.1:{} ssl;\n    ssl_certificate \"{home}/certs/{d}.pem\";\n    ssl_certificate_key \"{home}/certs/{d}-key.pem\";", self.https)
    }
    fn head(&self, f: &Front, rest: &str) -> String {
        format!("# BHServe site: {}  ({})  {rest}\nserver {{\n{}\n    server_name {};\n", f.name, f.domain, self.listen(f), f.names())
    }
    fn logs(&self, f: &Front) -> String {
        let (home, n) = (&self.home, f.name);
        format!("    access_log \"{home}/logs/{n}-access.log\";\n    error_log  \"{home}/logs/{n}-error.log\";\n")
    }

    pub fn php_site(&self, f: &Front, root: &str, php: &str, port: u16) -> String {
        let home = &self.home;
        format!(
            "{}    root \"{}\";
    index index.php index.html index.htm;

{}
    location / {{ try_files $uri $uri/ /index.php?$query_string; }}

    location ~ \\.php$ {{
        try_files $uri =404;
        include \"{home}/nginx/conf/fastcgi_params\";
        fastcgi_pass 127.0.0.1:{port};
        fastcgi_index index.php;
        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
        fastcgi_param PATH_INFO $fastcgi_path_info;
    }}

    location ~ /\\.(?!well-known).* {{ deny all; }}
}}
",
            self.head(f, &format!("php={php} server=nginx")),
            slashes(root),
            self.logs(f)
        )
    }

    pub fn apache_front(&self, f: &Front, root: &str, php: &str) -> String {
        format!(
            "{}    root \"{}\";   # served by Apache (:{APACHE_PORT}); kept for tooling

{}
    location / {{
        proxy_pass http://127.0.0.1:{APACHE_PORT};
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 600;
    }}
}}
",
            self.head(f, &format!("php={php} server=apache")),
            slashes(root),
            self.logs(f)
        )
    }

    /// A web tool with a server of its own (Mailpit).
    pub fn proxy(&self, f: &Front, port: i64) -> String {
        format!(
            "{}    location / {{
        proxy_pass http://127.0.0.1:{port};
        proxy_set_header Host $host;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection \"upgrade\";
        proxy_read_timeout 600;
    }}
}}
",
            self.head(f, &format!("php=- server=proxy -> 127.0.0.1:{port}"))
        )
    }

    pub fn node(&self, f: &Front, app: &App) -> String {
        let to = |port: i64| {
            format!(
                "        proxy_pass http://127.0.0.1:{port};
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection \"upgrade\";
        proxy_read_timeout 600;
    }}
"
            )
        };
        // /api and /api/… but not /apidocs, like the macOS/Linux engine
        let api = app.backend.as_ref().map(|(port, paths)| {
            let paths = if paths.is_empty() { "api" } else { paths };
            let block = format!("    location ~ ^/({})(/|$) {{\n{}", paths.replace('.', "\\."), to(*port));
            block.lines().map(|l| format!("    {l}\n")).collect::<String>()
        });
        format!("{}{}\n{}    location / {{\n{}}}\n", self.head(f, "php=- server=node"), self.logs(f), api.unwrap_or_default(), to(app.port))
    }

    pub fn python(&self, f: &Front, app: &App) -> String {
        format!(
            "{}{}    location / {{
        proxy_pass http://127.0.0.1:{};
        proxy_set_header Host $host;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection \"upgrade\";
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 600;
    }}
}}
",
            self.head(f, "php=- server=python"),
            self.logs(f),
            app.port
        )
    }

    /// Apache's own file of a site. `php_folder`: where php-cgi.exe is, "" when that version is not installed.
    pub fn apache_site(&self, f: &Front, root: &str, php: &str, php_folder: &str) -> String {
        let (home, name, domain, root, php_folder) = (&self.home, f.name, f.domain, slashes(root), slashes(php_folder));
        // Without the alias here Apache does not know the name nginx passes on, and answers with its default page.
        let alias = if f.aliases.is_empty() { String::new() } else { format!("\n    ServerAlias {}", f.aliases.join(" ")) };
        format!(
            "# BHServe Apache backend: {name} ({domain}) php={php}
<VirtualHost 127.0.0.1:{APACHE_PORT}>
    ServerName {domain}{alias}
    DocumentRoot \"{root}\"
    # TLS terminates at nginx; nginx proxies to us over plain HTTP with X-Forwarded-Proto.
    # Mark https-proxied requests so php-cgi sees $_SERVER['HTTPS']=on — without this,
    # https-enforcing apps (WHMCS/Blesta/WordPress/FOSSBilling) never see https and 302
    # to https forever → ERR_TOO_MANY_REDIRECTS (parity #10; macOS fix v1.7.15).
    SetEnvIf X-Forwarded-Proto \"https\" HTTPS=on
    <Directory \"{root}\">
        Options Indexes FollowSymLinks
        AllowOverride All
        Require all granted
    </Directory>
    ScriptAlias \"/__bhphp/\" \"{php_folder}/\"
    <Directory \"{php_folder}\">
        Require all granted
        Options +ExecCGI
    </Directory>
    Action application/x-httpd-php \"/__bhphp/php-cgi.exe\"
    AddType application/x-httpd-php .php
    ErrorLog \"{home}/logs/{name}-apache-error.log\"
</VirtualHost>
"
        )
    }

    pub fn nginx_main(&self) -> String {
        let (home, http) = (&self.home, self.http);
        format!(
            "# Generated by BHServe (Windows) — do not edit by hand (regenerated on init / site changes).
# No `user` directive: Windows nginx ignores it. PHP runs as php-cgi.exe over TCP.
# On Windows only one worker does any work, however many there are (nginx.org/en/docs/windows.html).
worker_processes 1;
error_log \"{home}/logs/nginx-error.log\";
pid \"{home}/run/nginx.pid\";
events {{
    worker_connections 4096;
}}
http {{
    include \"{home}/nginx/conf/mime.types\";
    default_type application/octet-stream;
    access_log \"{home}/logs/nginx-access.log\";
    client_body_temp_path \"{home}/tmp/client_body\";
    proxy_temp_path       \"{home}/tmp/proxy\";
    fastcgi_temp_path     \"{home}/tmp/fastcgi\";
    uwsgi_temp_path       \"{home}/tmp/uwsgi\";
    scgi_temp_path        \"{home}/tmp/scgi\";

    sendfile on;
    tcp_nopush on;
    tcp_nodelay on;
    keepalive_timeout 65;
    types_hash_max_size 4096;
    server_names_hash_bucket_size 128;
    server_tokens off;
    client_max_body_size 2048m;

    fastcgi_buffers 16 16k;
    fastcgi_buffer_size 32k;
    fastcgi_busy_buffers_size 64k;
    fastcgi_read_timeout 600;
    fastcgi_connect_timeout 60;

    gzip on;
    gzip_comp_level 5;
    gzip_min_length 256;
    gzip_proxied any;
    gzip_vary on;
    gzip_types text/plain text/css text/xml text/javascript application/json
               application/javascript application/xml application/xml+rss
               application/rss+xml image/svg+xml application/wasm font/ttf font/otf;

    # Catch-all default so an unknown host doesn't leak the first site.
    server {{
        listen 127.0.0.1:{http} default_server;
        server_name _;
        return 444;
    }}

    include \"{home}/nginx/sites/*.conf\";
}}
"
        )
    }

    /// `server`: Apache's own folder (…/Apache24).
    pub fn apache_main(&self, server: &str) -> String {
        let (home, server) = (&self.home, slashes(server));
        let modules: String = [
            "authz_core", "dir", "mime", "rewrite", "headers", "setenvif", "log_config", "env", "alias", "cgi", "actions",
        ]
        .iter()
        .map(|m| format!("LoadModule {m}_module \"{server}/modules/mod_{m}.so\"\n"))
        .collect();
        format!(
            "# Generated by BHServe (Windows) — Apache backend behind nginx. Do not edit by hand.
ServerRoot \"{server}\"
Listen 127.0.0.1:{APACHE_PORT}
# (the winnt MPM is compiled into httpd.exe on Windows — no LoadModule needed)
{modules}ServerName localhost
PidFile \"{home}/run/httpd.pid\"
DefaultRuntimeDir \"{home}/run\"
TypesConfig \"{server}/conf/mime.types\"
DirectoryIndex index.php index.html index.htm
ErrorLog \"{home}/logs/apache-error.log\"
LogLevel warn
LimitRequestBody 0
<Directory />
    AllowOverride none
    Require all denied
</Directory>
# Catch-all default vhost — MUST be the FIRST vhost so Apache uses it for any Host that
# matches no real site. Apache's default for an unmatched Host is its first-listed vhost;
# without this, a site momentarily missing during a server switch (nginx↔apache) would leak
# the first real site's page (a user saw another shop's content for ~1s). Now that window
# returns a clean 404 instead. (Loaded before the site includes below.)
<VirtualHost 127.0.0.1:{APACHE_PORT}>
    ServerName bhserve-default.invalid
    <Location \"/\">
        Require all denied
        ErrorDocument 403 \"<!doctype html><meta charset='utf-8'><title>BHServe</title><p style='font:15px sans-serif;margin:3em'>This site is switching web servers - refresh in a moment.</p>\"
    </Location>
</VirtualHost>
IncludeOptional \"{home}/apache/sites/*.conf\"
"
        )
    }

    /// A site file of an older version: it named a folder of an nginx that an update removed, or our own folder without
    /// quotes, which a user name with a space splits in two.
    pub fn healed(&self, text: &str) -> String {
        let home = &self.home;
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\r', '\n']);
            let end = line.strip_prefix(body).unwrap_or_default();
            let start = body.trim_start();
            let indent = body.strip_suffix(start).unwrap_or_default();
            let (key, value) = start.split_once(char::is_whitespace).unwrap_or((start, ""));
            let value = value.trim_start();
            // What stands after the ; (a comment) stays.
            let (path, tail) = value.split_once(';').unwrap_or((value, ""));
            let old_include = key == "include" && {
                let p = path.trim_end();
                p.strip_suffix("/conf/fastcgi_params").and_then(|p| p.rsplit_once("nginx-")).is_some_and(|(_, v)| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
            };
            let path_key = matches!(key, "include" | "access_log" | "error_log" | "ssl_certificate" | "ssl_certificate_key");
            let ours = path_key && home.contains(' ') && !path.contains('"') && path.strip_prefix(home.as_str()).is_some_and(|p| p.starts_with('/'));
            if !value.contains(';') || !(old_include || ours) {
                out.push_str(line);
            } else if old_include {
                out.push_str(&format!("{indent}include \"{home}/nginx/conf/fastcgi_params\";{tail}{end}"));
            } else {
                let gap = start.strip_prefix(key).and_then(|r| r.strip_suffix(value)).unwrap_or(" ");
                out.push_str(&format!("{indent}{key}{gap}\"{path}\";{tail}{end}"));
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The texts of the C# engine (2.3.0), written by it: every one of them must be the same.
    #[test]
    fn the_same_texts_as_before() {
        let all = include_str!("../tests/windows-texts.txt").replace("\r\n", "\n");
        let place = Place { home: "C:/Users/A User/BHServe".into(), http: 80, https: 8443 };
        let aliases = ["api.shop.test".to_string(), "b.shop.test".to_string()];
        let one = Front { name: "shop", domain: "shop.test", aliases: &aliases, secure: true };
        let two = Front { name: "old", domain: "old.test", aliases: &[], secure: false };
        let root = "C:\\My Sites\\shop";
        let node = App { port: 3000, backend: Some((8000, "api|v1.0/x")) };
        let mine = [
            ("nginx-main", place.nginx_main()),
            ("php", place.php_site(&one, root, "php@8.4", 9184)),
            ("php-plain", place.php_site(&two, root, "php", 9185)),
            ("apache-front", place.apache_front(&one, root, "php@8.4")),
            ("proxy", place.proxy(&two, 8025)),
            ("node", place.node(&one, &node)),
            ("node-front-only", place.node(&two, &App { port: 3000, backend: None })),
            ("python", place.python(&two, &App { port: 5000, backend: None })),
            ("apache-site", place.apache_site(&one, root, "php@8.4", "C:/Users/A User/BHServe/bin/php/8.4")),
            ("apache-site-plain", place.apache_site(&two, root, "php@8.4", "")),
            ("apache-main", place.apache_main("C:/Users/A User/BHServe/bin/apache/Apache24")),
        ];
        for (name, text) in mine {
            let old = all.split("=== ").find_map(|p| p.strip_prefix(name)?.strip_suffix('\n')?.strip_prefix('\n')).unwrap();
            for (n, (a, b)) in old.lines().zip(text.lines()).enumerate() {
                assert_eq!(b, a, "{name}, line {}", n + 1);
            }
            assert_eq!(text, old, "{name}");
        }
    }

    #[test]
    fn old_site_files_are_healed() {
        let p = Place { home: "C:/Users/a b/BHServe".into(), http: 80, https: 443 };
        let old = "server {\r\n    include C:/x/nginx-1.29.0/conf/fastcgi_params;\r\n    access_log C:/Users/a b/BHServe/logs/x.log;\r\n    error_log  \"C:/Users/a b/BHServe/logs/x.log\";\r\n    include C:/other/fastcgi_params;\r\n}";
        let new = "server {\r\n    include \"C:/Users/a b/BHServe/nginx/conf/fastcgi_params\";\r\n    access_log \"C:/Users/a b/BHServe/logs/x.log\";\r\n    error_log  \"C:/Users/a b/BHServe/logs/x.log\";\r\n    include C:/other/fastcgi_params;\r\n}";
        assert_eq!(p.healed(old), new);
        assert_eq!(p.healed(new), new);
        let p = Place { home: "C:/BHServe".into(), http: 80, https: 443 };
        let plain = "access_log C:/BHServe/logs/x.log;\n";
        assert_eq!(p.healed(plain), plain);
        assert_eq!(crlf("a\r\nb\nc"), "a\r\nb\r\nc");
    }
}
