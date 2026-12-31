using System.Text.Json;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// The brains — the C# analog of the mac <c>engine/bhserve</c> script. The WinUI
/// app calls these methods in-process; <c>bhserve.exe</c> exposes the same surface
/// on the command line.
/// </summary>
public sealed class Engine
{
    /// <summary>Stdout sink (the CLI sets this to Console.WriteLine; the GUI can capture it).</summary>
    public Action<string> Out { get; init; } = Console.WriteLine;
    public Action<string> Err { get; init; } = Console.Error.WriteLine;

    /// <summary>What was saved but does not work yet, because Windows was told no or did not keep it. The command goes on
    /// to its end and then says that not all of it is done.</summary>
    public List<string> NotDone { get; } = new();

    private void Ok(string m)   => Out($"  ✓ {m}");
    private void No(string m)   => Err($"  ✗ {m}");
    private void Warn(string m) => Out($"  ! {m}");
    private void Info(string m) => Out($"    {m}");
    private void Hdr(string m)  => Out($"\n{m}");

    private static void NeedInit()
    {
        if (!Directory.Exists(Paths.Config))
            throw new BhException("not initialized — run: bhserve init");
    }

    // ── init ────────────────────────────────────────────────────────────────────
    public void Init()
    {
        Hdr($"Initializing BHServe at {Paths.Home}");
        if (NewDo("init")) return;
        Paths.EnsureSkeleton();
        foreach (var d in new[] { "client_body", "proxy", "fastcgi", "uwsgi", "scgi" })
            Directory.CreateDirectory(Path.Combine(Paths.Tmp, d));
        Directory.CreateDirectory(Path.Combine(Paths.Home, "nginx", "sites"));

        var cfg = Config.Load();
        if (!File.Exists(Paths.ConfigJson)) { cfg.Save(); Ok($"wrote default config: {Paths.ConfigJson}"); }
        else Ok($"config already exists: {Paths.ConfigJson}");

        NginxConfig.RenderMain(cfg);
        Ok($"directories ready under {Paths.Home}");
    }

    // ── install / lifecycle ─────────────────────────────────────────────────────
    public void Install(string tool)
    {
        NeedInit();
        if (string.IsNullOrEmpty(tool))
            throw new BhException("usage: bhserve install <all|nginx|apache|php@8.4|mariadb|redis|memcached|mkcert|mailpit|fnm|cloudflared>");
        var cfg = Config.Load();

        if (tool == "all")
        {
            // The core stack — everything BHServe needs to serve a PHP site, self-contained.
            foreach (var t in new[] { "nginx", $"php@{cfg.DefaultPhp}", "mariadb", "mkcert" }) Install(t);
            return;
        }

        try
        {
            string? exe = tool switch
            {
                "nginx"      => Get("nginx",   cfg, () => Downloader.InstallNginx()),
                "apache" or "httpd" => GetApache(cfg),
                "mysql"      => Get("mysql",   cfg, () => Downloader.InstallDb()),
                "mariadb"    => Get("mariadb", cfg, () => Downloader.InstallMariadb()),
                "postgresql" or "postgres" => Get("postgresql", cfg, () => Downloader.InstallPostgres()),
                "mongodb"    => Get("mongodb",   cfg, () => Downloader.InstallMongo()),
                "redis"      => Get("redis",     cfg, () => Downloader.InstallRedis()),
                "memcached"  => Get("memcached", cfg, () => Downloader.InstallMemcached()),
                "mkcert"     => Get("mkcert",    cfg, () => Downloader.InstallMkcert()),
                "mailpit"    => Get("mailpit",   cfg, () => Downloader.InstallMailpit()),
                "fnm" or "node" => Get("fnm",    cfg, () => Downloader.InstallFnm()),
                "python" or "python3" => Get("python", cfg, () => Downloader.InstallPython()),
                "cloudflared" => !_force && Tools.CloudflaredExe() is not null ? Done("cloudflared") : Run("cloudflared", () => Downloader.InstallCloudflared()),
                "vcredist" or "vcruntime" => VcRedist.Install(m => Info(m))
                                              ? "Microsoft Visual C++ runtime" : throw new BhException(VcRedist.Guidance("vcruntime140.dll")),
                _ when tool.StartsWith("php") => InstallPhp(tool, cfg),
                _ => throw new BhException($"unknown tool: {tool}"),
            };
            if (exe is not null) Ok($"{tool} installed: {exe}");
            if (tool == "mongodb") MongoSetup(cfg);
            else if (tool.StartsWith("php") && Tools.MongodExe() is not null) MongoSetup(cfg);   // a new PHP folder lost the extension
        }
        catch (BhException) { throw; }
        catch (Exception ex) { throw new BhException($"install {tool} failed: {ex.Message}"); }
    }

    // ── site requirements ────────────────────────────────────────────────────────
    // Most users skip the readme and try to add a site with NOTHING installed (no nginx/PHP/DB),
    // which produces a dead site. The GUI uses these to install + start the core stack first.

    /// <summary>The service keys a site of this type needs to actually serve.</summary>
    private List<string> RequiredServices(string type, string php, string server)
    {
        var cfg = Config.Load();
        if (type == "node") return new List<string> { "nginx", "fnm" };
        if (type == "python") return new List<string> { "nginx", "python" };
        // An Apache site is a BACKEND behind nginx: Apache listens only on 127.0.0.1:8080, while nginx
        // owns :80/:443 (+ TLS + *.test) and proxies to it. So "Apache" needs BOTH nginx AND apache —
        // otherwise an Apache-only install has nothing serving :80 and the site is dead.
        var req = server == "apache" ? new List<string> { "nginx", "apache" } : new List<string> { "nginx" };
        if (type is "php" or "laravel" or "wordpress") req.Add(Services.PhpKey(php, cfg));
        if (type is "wordpress" or "laravel")
            req.Add(DbServer.EngineForSites(cfg) ?? "mariadb");
        return req;
    }

    private static string ServiceLabel(string key, Config cfg) => key switch
    {
        "nginx"   => "nginx (web server)",
        "apache"  => "Apache (web server)",
        "mariadb" => "MariaDB (database)",
        "mysql"   => "MySQL (database)",
        "fnm"     => "Node.js (fnm)",
        "python"  => "Python (interpreter)",
        "mkcert"  => "mkcert (HTTPS certificates)",
        _ when key.StartsWith("php") => $"PHP {Services.PhpVersion(key, cfg)}",
        _ => key,
    };

    /// <summary>The core stack BHServe needs before any site works (used by the first-run setup prompt):
    /// web server, the default PHP, a database, and mkcert for HTTPS. Returns the ones not installed.</summary>
    public List<(string key, string label)> MissingCore()
    {
        var cfg = Config.Load();
        var core = new[] { "nginx", Services.PhpKey("default", cfg), "mariadb", "mkcert" };
        return core.Where(k => !Services.Installed(k, cfg))
                   .Select(k => (k, ServiceLabel(k, cfg)))
                   .ToList();
    }

    /// <summary>Required services for this site type that aren't installed yet (key + friendly label).
    /// The GUI shows these and blocks "Add site" until they're installed.</summary>
    public List<(string key, string label)> MissingForSite(string type, string php, string server)
    {
        var cfg = Config.Load();
        return RequiredServices(type, php, server)
            .Where(k => !Services.Installed(k, cfg))
            .Select(k => (k, ServiceLabel(k, cfg)))
            .ToList();
    }

    /// <summary>Install any missing required services for this site and start the ones it needs, so a
    /// freshly-added site actually serves. Best-effort + idempotent; writes progress via Out.</summary>
    public void EnsureSiteServices(string type, string php, string server)
    {
        var cfg = Config.Load();
        var required = RequiredServices(type, php, server);
        foreach (var key in required)
            if (!Services.Installed(key, cfg)) Install(key);
        foreach (var key in required)
        {
            try { if (Services.Installed(key, cfg)) Start(key); } catch { /* fnm isn't startable; start failures surface elsewhere */ }
        }
    }

    // Set during Update so the "already installed" guards are bypassed and the latest is re-fetched.
    private bool _force;

    private string? Get(string key, Config cfg, Func<Task<string>> install)
    {
        if (!_force && Services.Installed(key, cfg)) { Ok($"{key} already installed"); return null; }
        Hdr($"{(_force ? "Updating" : "Installing")} {key}");
        return install().GetAwaiter().GetResult();
    }

    private string? Done(string key) { Ok($"{key} already installed"); return null; }
    private string? Run(string key, Func<Task<string>> install) { Hdr($"Installing {key}"); return install().GetAwaiter().GetResult(); }

    private string? GetApache(Config cfg)
    {
        if (!_force && Services.Installed("apache", cfg)) { Ok("apache already installed"); return null; }
        Hdr("Installing Apache (Apache Lounge build)");
        try { return Downloader.InstallApache().GetAwaiter().GetResult(); }
        catch (Exception ex)
        {
            throw new BhException(
                $"Apache download failed ({ex.Message}). Apache Lounge URLs change per build — " +
                $"grab httpd-2.4.x-win64-VS17.zip from apachelounge.com and extract into {Path.Combine(Paths.Bin, "apache")}.");
        }
    }

    private string? InstallPhp(string tool, Config cfg)
    {
        var verArg = tool == "php" ? "default" : tool[(tool.IndexOf('@') + 1)..];
        var ver = Services.PhpVersion(Services.PhpKey(verArg, cfg), cfg);
        if (!_force && Tools.PhpCgiExe(ver) is not null) { Ok($"php {ver} already installed"); return null; }
        Hdr($"Installing PHP {ver} (NTS x64 from windows.php.net)");
        var ioncube = Tools.PhpCgiExe(ver) is null || PhpCgi.HasIonCube(ver);   // an update keeps it off when it was off
        var exe = Downloader.InstallPhp(ver).GetAwaiter().GetResult();
        // php.net builds link the Microsoft VC runtime, which a clean Windows does not ship. Without
        // it php-cgi.exe cannot start at all (modal "VCRUNTIME140.dll was not found"), so catch it at
        // INSTALL time — when the user is present and expecting a prompt — instead of letting every
        // site 502 later. Best-effort: never fail the PHP install over it.
        if (!VcRedist.Installed(Path.GetDirectoryName(exe), out var vcMissing))
        {
            Warn($"the Microsoft Visual C++ runtime is missing ({vcMissing}) — PHP cannot run without it");
            try { VcRedist.Install(m => Info(m)); } catch (Exception ex) { Warn($"auto-install failed: {ex.Message}"); }
            if (!VcRedist.Installed()) Warn(VcRedist.Guidance(vcMissing));
        }
        // Auto-enable ionCube so encoded apps (WHMCS, etc.) work out of the box on every PHP version.
        // Best-effort: an ionCube loader-download hiccup must never fail the PHP install itself.
        try { if (ioncube && !NewDo("php", "ioncube", ver)) Php.Ioncube(ver, Out); }
        catch (Exception ex) { Warn($"ionCube not auto-enabled for php {ver}: {ex.Message} (run later: bhserve php ioncube {ver})"); }
        return exe;
    }

    /// <summary>Re-fetch the LATEST build of a tool. The new files are checked beside the old ones; the service stops
    /// only for the swap, and runs again afterwards if it ran before, also when the update failed. The data dir and
    /// the settings are never touched — a DB engine update keeps every existing database.</summary>
    public void Update(string tool)
    {
        NeedInit();
        if (string.IsNullOrEmpty(tool)) throw new BhException("usage: bhserve update <tool>");
        var cfg = Config.Load();
        if (tool == "all")
        {
            // One by one: each server stops for its own update only. The same ones as "install all".
            foreach (var t in new[] { "nginx", $"php@{cfg.DefaultPhp}", "mariadb", "mkcert" }) Update(t);
            return;
        }
        var again = new List<Action>();
        Downloader.BeforeSwap = () =>
        {
            if (tool is "python" or "python3")
                foreach (var n in PySite.List().Where(PySite.Running).ToList()) { PySite.Stop(n); again.Add(() => PySiteStart(n)); }
            else if (tool is not ("fnm" or "node" or "mkcert" or "cloudflared" or "vcredist" or "vcruntime") && IsRunning(tool, cfg))
            {
                Stop(tool);
                again.Add(() => Start(tool));
            }
            System.Threading.Thread.Sleep(500);   // let the process release its file locks
        };
        _force = true;
        var wrong = "";
        try { Install(tool); }
        finally
        {
            _force = false;
            Downloader.BeforeSwap = null;
            foreach (var start in again)
                try { start(); } catch (Exception e) { No(e.Message); wrong = e.Message; }
        }
        if (wrong.Length > 0) throw new BhException($"{tool} was updated, but did not start again: {wrong}");

        // DB engines: no dump, the data dir is never touched; mariadb-upgrade just reconciles the system tables
        // (MySQL does that itself on start). It needs the server, so one that was off runs for a moment.
        if (tool is "mariadb" or "mysql")
        {
            var active = DbServer.ActiveEngine();
            if (active is not null && active != tool) return;
            if (active is not null) { var up = DbServer.RunUpgrade(tool); if (up.Length > 0) Ok(up); return; }
            var chosen = DbServer.Choice();   // starting it here is not choosing it
            try
            {
                Start(tool);
                var up = DbServer.RunUpgrade(tool);
                if (up.Length > 0) Ok(up);
            }
            finally { Stop(tool); DbServer.RestoreChoice(chosen); }
        }
    }

    public void Uninstall(string tool)
    {
        NeedInit();
        if (string.IsNullOrEmpty(tool)) throw new BhException("usage: bhserve uninstall <tool>");
        var cfg = Config.Load();
        // The database entry covers both engines: removing one must not stop the other.
        if (tool is not ("mkcert" or "cloudflared") && !(tool is "mysql" or "mariadb" && DbServer.ActiveEngine() != tool)) Stop(tool);
        System.Threading.Thread.Sleep(400);   // let the process release file locks

        var dir = tool switch
        {
            "nginx"      => Path.Combine(Paths.Bin, "nginx"),
            "apache" or "httpd"  => Path.Combine(Paths.Bin, "apache"),
            "mysql"      => Path.Combine(Paths.Bin, "mysql"),
            "mariadb"    => Path.Combine(Paths.Bin, "mariadb"),
            "postgresql" or "postgres" => Path.Combine(Paths.Bin, "postgresql"),
            "mongodb"    => Path.Combine(Paths.Bin, "mongodb"),
            "redis"      => Path.Combine(Paths.Bin, "redis"),
            "memcached"  => Path.Combine(Paths.Bin, "memcached"),
            "mkcert"     => Path.Combine(Paths.Bin, "mkcert"),
            "mailpit"    => Path.Combine(Paths.Bin, "mailpit"),
            "fnm" or "node" => Path.Combine(Paths.Bin, "fnm"),
            "python" or "python3" => Path.Combine(Paths.Bin, "python"),
            "cloudflared"   => Path.Combine(Paths.Bin, "cloudflared"),
            _ when tool.StartsWith("php") =>
                Path.Combine(Paths.Bin, "php", Services.PhpVersion(Services.PhpKey(tool == "php" ? "default" : tool[(tool.IndexOf('@') + 1)..], cfg), cfg)),
            _ => throw new BhException($"unknown tool: {tool}"),
        };
        if (!Directory.Exists(dir)) { Warn($"{tool} not installed"); return; }
        try
        {
            if (Directory.Exists(dir + ".old")) SitePlanner.DeleteFolder(dir + ".old");   // left by an update
            SitePlanner.DeleteFolder(dir);
        }
        catch (Exception ex) { throw new BhException($"uninstall {tool}: {ex.Message}"); }
        Ok($"{tool} uninstalled");
    }

    // ── start/stop ──────────────────────────────────────────────────────────────
    /// <summary>"all" → start nginx + every PHP version an enabled site uses (the 502 fix).</summary>
    public void Start(string svc)
    {
        NeedInit();
        var cfg = Config.Load();
        if (svc is "all" or "")
        {
            HealAdminerLogin(cfg);
            if (NewDo("start", "all")) return;
            // One service that can't start must never stop the others, so each one is on its own; what
            // failed is named at the end, and the command fails.
            var failed = new List<string>();
            void Up(string what, Func<(bool ok, string msg)> start)
            {
                try
                {
                    var (ok, msg) = start();
                    if (ok) { Ok(msg); return; }
                    No($"{what}: {msg}");
                }
                catch (Exception e) { No($"{what}: {e.Message}"); }
                failed.Add(what);
            }

            // ⚠️ Start the WEB SERVERS FIRST, before php. nginx/apache don't need php up to start (they
            // just 502 until a php port answers), and starting them first means NO php problem can ever
            // leave every site down. php then comes up (and the heal loop warms ionCube) behind them.
            if (Services.Enabled("apache", cfg) && Tools.HttpdExe() is not null) Up("Apache", Apache.Start);
            if (Services.Enabled("nginx", cfg) && Tools.NginxExe() is not null) Up("nginx", () => Nginx.Start(cfg));

            // Start every ACTIVE php version: the ones sites use + the ones the user starred (★).
            foreach (var v in ActivePhpVersions(cfg))
            {
                if (Tools.PhpCgiExe(v) is null) { Warn(PhpCgi.WhyNotStarted(v)); continue; }
                Up($"PHP {v}", () => PhpCgi.Start(v) ? (true, $"php-cgi {v} on :{PhpCgi.PortFor(v)}") : (false, PhpCgi.WhyNotStarted(v)));
            }

            if (DbServer.ActiveEngine() is null && DbServer.AutoEngine(cfg) is { } engine) Up(engine == "mysql" ? "MySQL" : "MariaDB", () => DbServer.Start(engine));
            if (Services.Enabled("postgresql", cfg) && Tools.PostgresExe() is not null) Up("PostgreSQL", PgServer.Start);
            if (Services.Enabled("mongodb", cfg) && Tools.MongodExe() is not null) Up("MongoDB", MongoServer.Start);
            if (Services.Enabled("redis", cfg) && Tools.RedisServerExe() is not null) Up("Redis", () => (Redis.Start(), $"redis on :{Redis.Port}"));
            if (Services.Enabled("memcached", cfg) && Tools.MemcachedExe() is not null) Up("Memcached", () => (Memcached.Start(), $"memcached on :{Memcached.Port}"));
            if (Services.Enabled("mailpit", cfg) && Tools.MailpitExe() is not null) Up("Mailpit", () => (MailpitServer.Start(), $"mailpit on UI :{MailpitServer.UiPort}"));
            if (failed.Count > 0) throw new BhException($"not everything started: {string.Join(", ", failed)}");
            return;
        }
        if (NewDo("start", svc)) return;
        // python (and fnm/node) are TOOLS, not daemons — "active once installed", nothing to start.
        if (svc is "python" or "python3" or "fnm" or "node") { Ok($"{svc} ready (a tool — no daemon to start)"); return; }
        // Single-service start: THROW on failure (don't just print) so the GUI/notice bar reflects
        // the real result instead of a false "started", and the CLI exits non-zero.
        if (svc == "nginx") { var (ok, msg) = Nginx.Start(cfg); if (ok) Ok(msg); else throw new BhException(msg); return; }
        if (svc is "mariadb" or "mysql") { var (ok, msg) = DbServer.Start(svc); if (ok) Ok(msg); else throw new BhException(msg); return; }
        if (svc is "postgresql" or "postgres") { var (ok, msg) = PgServer.Start(); if (ok) Ok(msg); else throw new BhException(msg); return; }
        if (svc == "mongodb") { var (ok, msg) = MongoServer.Start(); if (ok) Ok(msg); else throw new BhException(msg); return; }
        if (svc == "apache")  { var (ok, msg) = Apache.Start(); if (ok) Ok(msg); else throw new BhException(msg); return; }
        if (svc == "redis")     { if (Redis.Start()) Ok($"redis on :{Redis.Port}"); else throw new BhException("redis not installed — bhserve install redis"); return; }
        if (svc == "memcached") { if (Memcached.Start()) Ok($"memcached on :{Memcached.Port}"); else throw new BhException("memcached not installed — bhserve install memcached"); return; }
        if (svc == "mailpit") { if (MailpitServer.Start()) Ok($"mailpit on UI :{MailpitServer.UiPort} / SMTP :{MailpitServer.SmtpPort}"); else throw new BhException("mailpit not installed — bhserve mailpit"); return; }
        if (svc.StartsWith("php"))
        {
            var v = PhpVersionOf(svc, cfg);
            if (PhpCgi.Start(v)) Ok($"php-cgi {v} on :{PhpCgi.PortFor(v)}"); else throw new BhException(PhpCgi.WhyNotStarted(v));
            return;
        }
        throw new BhException($"don't know how to start '{svc}'");
    }

    public void Stop(string svc)
    {
        NeedInit();
        if (NewDo("stop", svc == "" ? "all" : svc)) return;
        var cfg = Config.Load();
        if (svc is "all" or "")
        {
            var failed = new List<string>();
            void Down(string what, bool running, Action stop)
            {
                if (!running) return;
                try { stop(); Ok($"{what} stopped"); }
                catch (Exception e) { No($"{what}: {e.Message}"); failed.Add(what); }
            }
            Down("nginx", true, () => { if (!Nginx.Stop()) throw new BhException("could not be stopped"); });
            // Stop every active version + any that happens to be running (so nothing is left behind).
            var toStop = new HashSet<string>(ActivePhpVersions(cfg));
            foreach (var v in Services.PhpVersions) if (PhpCgi.Running(v)) toStop.Add(v);
            foreach (var v in toStop) Down($"php-cgi {v}", true, () => PhpCgi.Stop(v));
            Down("database", DbServer.Running(), DbServer.Stop);
            Down("PostgreSQL", PgServer.Running(), PgServer.Stop);
            Down("MongoDB", MongoServer.Running(), MongoServer.Stop);
            Down("redis", Redis.Running(), Redis.Stop);
            Down("memcached", Memcached.Running(), Memcached.Stop);
            Down("mailpit", MailpitServer.Running(), MailpitServer.Stop);
            Down("apache", Apache.Running(), Apache.Stop);
            // Node apps, Python apps and Cloudflare tunnels are long-running processes too, and
            // "stop all" never touched them — so they kept serving after a stop, and they held up
            // Windows shutdown exactly like php-cgi did.
            foreach (var n in NodeSite.List()) Down($"node-app {n}", NodeSite.Running(n), () => NodeSite.Stop(n));
            foreach (var n in PySite.List()) Down($"python-app {n}", PySite.Running(n), () => PySite.Stop(n));
            foreach (var (tn, _) in BHServe.Core.Tunnel.List().ToList()) Down($"tunnel {tn}", true, () => BHServe.Core.Tunnel.Stop(tn));
            if (failed.Count > 0) throw new BhException($"not everything stopped: {string.Join(", ", failed)}");
            return;
        }
        if (svc is "python" or "python3" or "fnm" or "node") { Ok($"{svc} is a tool — nothing to stop"); return; }
        if (svc == "nginx") { if (!Nginx.Stop()) throw new BhException("nginx could not be stopped"); Ok("nginx stopped"); return; }
        if (svc is "mariadb" or "mysql" && DbServer.ActiveEngine() is { } active && active != svc) { Ok($"{svc} is not running ({active} is)"); return; }
        if (svc is "mariadb" or "mysql") { DbServer.Stop(); Ok("database stopped"); return; }
        if (svc is "postgresql" or "postgres") { PgServer.Stop(); Ok("PostgreSQL stopped"); return; }
        if (svc == "mongodb") { MongoServer.Stop(); Ok("MongoDB stopped"); return; }
        if (svc == "apache")  { Apache.Stop(); Ok("apache stopped"); return; }
        if (svc == "redis")     { Redis.Stop(); Ok("redis stopped"); return; }
        if (svc == "memcached") { Memcached.Stop(); Ok("memcached stopped"); return; }
        if (svc == "mailpit") { MailpitServer.Stop(); Ok("mailpit stopped"); return; }
        if (svc.StartsWith("php")) { var v = PhpVersionOf(svc, cfg); PhpCgi.Stop(v); Ok($"php-cgi {v} stopped"); return; }
        throw new BhException($"don't know how to stop '{svc}'");
    }

    public void Restart(string svc)
    {
        NeedInit();
        if (svc is "all" or "") HealAdminerLogin(Config.Load());
        if (NewDo("restart", svc == "" ? "all" : svc)) return;
        string? wrong = null;
        try { Stop(svc); }
        catch (BhException e) when (svc is "all" or "") { wrong = e.Message; }   // the rest has to come back up all the same
        Start(svc);
        if (wrong is not null) throw new BhException(wrong);
    }

    private static bool IsRunning(string key, Config cfg) => key switch
    {
        "nginx" => Nginx.Running(),
        "apache" or "httpd" => Apache.Running(),
        "mysql" or "mariadb" => DbServer.ActiveEngine() == key,
        "postgresql" or "postgres" => PgServer.Running(),
        "mongodb" => MongoServer.Running(),
        "redis" => Redis.Running(),
        "memcached" => Memcached.Running(),
        "mailpit" => MailpitServer.Running(),
        _ when key.StartsWith("php") => PhpCgi.Running(PhpVersionOf(key, cfg)),
        _ => false,
    };

    /// <summary>Verify-and-heal every active php version's ionCube (see PhpCgi.EnsureIonCube).
    /// Run from the CLI (`bhserve __heal-php`) — the App schedules it 90s + 5min after launch so a
    /// boot-storm probe timeout can't leave a version serving without ionCube.</summary>
    public void PhpHealPass()
    {
        NeedInit();
        if (NewDo("php", "heal")) return;
        // Two triggers can fire near-simultaneously (App async scheduler + MainWindow timer) —
        // let the second one no-op instead of racing respawns.
        using var mutex = new System.Threading.Mutex(false, "BHServePhpHealPass");
        if (!mutex.WaitOne(0)) { Ok("php verify pass already running — skipped"); return; }
        try
        {
            var cfg = Config.Load();
            var versions = ActivePhpVersions(cfg).ToList();
            PhpCgi.HealLog($"heal pass: verifying php {string.Join(", ", versions)}");
            foreach (var v in versions)
            {
                try { PhpCgi.EnsureIonCube(v); } catch (Exception e) { PhpCgi.HealLog($"php {v}: heal error {e.GetType().Name}: {e.Message}"); }
            }
            PhpCgi.HealLog("heal pass: done");
            Ok("php verify pass complete");
        }
        finally { mutex.ReleaseMutex(); }
    }

    /// <summary>Keep verifying the running php workers and respawning any that lack ionCube, with a
    /// growing delay, until ALL configured versions actually load it (or a generous cap). THE reboot
    /// fix: on a cold boot the ionCube loader's VC-runtime dependency can fail to resolve for the first
    /// minutes of the session — PROVEN, a spawn at +75s fails while the same spawn minutes later
    /// succeeds — and the failed workers never self-correct. So instead of guessing a "warm enough"
    /// moment, we simply retry until it takes. Fully in-process (called from the App on a background
    /// task): no console window, no scheduled task. Cheap + no-op once healthy.</summary>
    public void PhpHealUntilHealthy(int maxSeconds = 1200)
    {
        NeedInit();
        using var mutex = new System.Threading.Mutex(false, "BHServePhpHealLoop");
        if (!mutex.WaitOne(0)) { PhpCgi.HealLog($"heal loop [pid {Environment.ProcessId}]: another instance already running — skipped"); return; }
        try
        {
            var cfg = Config.Load();
            var versions = ActivePhpVersions(cfg).ToList();
            // Log the START before any probing — so a stuck/slow pass can NEVER look like "it never ran".
            PhpCgi.HealLog($"heal loop START [pid {Environment.ProcessId}] versions={string.Join(",", versions)} cap={maxSeconds}s");
            var start = DateTime.UtcNow;
            var delayMs = 12000;                        // 12s → grows to 60s between passes
            var pass = 0;
            // Before any respawn passes: a version whose configured loader DLL is MISSING on disk can
            // never be fixed by respawning — re-install the loader first (the actual 2026-07 root cause).
            foreach (var v in versions)
                try { ReinstallIonCubeIfDllMissing(v); } catch { }
            while ((DateTime.UtcNow - start).TotalSeconds < maxSeconds)
            {
                pass++;
                var bad = new List<string>();
                foreach (var v in versions)
                    if (!PhpCgi.VerifyIonCube(v)) bad.Add(v);
                if (bad.Count == 0)
                {
                    PhpCgi.HealLog($"heal loop DONE — ionCube healthy on {string.Join(",", versions)} after {(int)(DateTime.UtcNow - start).TotalSeconds}s ({pass} passes)");
                    return;
                }
                PhpCgi.HealLog($"heal pass {pass} ({(int)(DateTime.UtcNow - start).TotalSeconds}s): without ionCube = {string.Join(",", bad)} — respawning (warming up)");
                foreach (var v in bad)
                {
                    try { PhpCgi.HealOnce(v); }
                    catch (Exception e) { PhpCgi.HealLog($"heal {v}: {e.GetType().Name}: {e.Message}"); }
                }
                System.Threading.Thread.Sleep(delayMs);
                if (delayMs < 60000) delayMs += 6000;
            }
            PhpCgi.HealLog($"heal loop GAVE UP after {maxSeconds}s (php serving, ionCube may be missing on some)");
        }
        finally { mutex.ReleaseMutex(); }
    }
    /// <summary>⭐ If a version's ini points at an ionCube loader DLL that does NOT exist on disk,
    /// re-run the full loader install (download + extract + rewrite the ini). THE actual fix for the
    /// long "ionCube never loads" saga: the referenced DLL was simply missing from the real filesystem,
    /// so respawning php forever could never help — the FILE had to be (re)installed. Also covers a
    /// user machine where the AV quarantines the (unsigned) loader DLL. Returns true if it reinstalled.</summary>
    private bool ReinstallIonCubeIfDllMissing(string v)
    {
        var missing = PhpCgi.MissingIonCubeDll(v);
        if (missing is null) return false;
        PhpCgi.HealLog($"php {v}: configured ionCube loader DLL is MISSING on disk ({missing}) — re-installing");
        try
        {
            Php.Ioncube(v, m => PhpCgi.HealLog($"php {v}: {m}"));
            return true;
        }
        catch (Exception e)
        {
            PhpCgi.HealLog($"php {v}: ionCube re-install FAILED: {e.Message}");
            return false;
        }
    }

    /// <summary>USER-TRIGGERED "Enable ionCube" — the reliable warm path. For every active PHP version
    /// that has ionCube configured: if the loader DLL file is missing, re-install it first; then verify
    /// the running workers actually loaded it and respawn (up to 3 quick tries) until they do. A DIRECT
    /// one-shot — no persistent loop, no shared mutex — so it can NEVER get stuck, and it can't be
    /// blocked by a stuck heal. All operations are bounded (VerifyIonCube + the time-capped Stop).
    /// Returns a per-version summary. `quiet` marks the auto-run-on-app-open path in the log.</summary>
    public (bool ok, string summary) EnableIonCube(bool quiet = false)
    {
        NeedInit();
        if (NewEngine.Do((_, _) => { }, "php", "ioncube") is { } said) return (said.Ok, said.Message);
        var cfg = Config.Load();
        var versions = ActivePhpVersions(cfg).Where(PhpCgi.HasIonCube).ToList();
        if (versions.Count == 0) return (true, "No PHP version has ionCube configured.");
        var parts = new System.Collections.Generic.List<string>();
        var allOk = true;
        var changed = false;
        foreach (var v in versions)
        {
            if (ReinstallIonCubeIfDllMissing(v)) changed = true;   // missing FILE → re-install, not respawn
            var ok = PhpCgi.VerifyIonCube(v);
            for (var a = 0; a < 3 && !ok; a++) { changed = true; PhpCgi.HealOnce(v); ok = PhpCgi.VerifyIonCube(v); }
            parts.Add($"PHP {v} {(ok ? "✓" : "✗")}");
            if (!ok) allOk = false;
        }
        var summary = string.Join("   ", parts);
        PhpCgi.HealLog($"EnableIonCube ({(quiet ? "auto" : "manual")}{(changed ? ", healed" : "")}): {summary}");
        return (allOk, summary);
    }

    /// <summary>READ-ONLY: are all ionCube-configured PHP versions' running workers actually loading it?
    /// No spawning — a cheap health probe used by the app's auto-check and the Dashboard button.</summary>
    public bool IonCubeAllHealthy()
    {
        try
        {
            NeedInit();
            var cfg = Config.Load();
            foreach (var v in ActivePhpVersions(cfg).Where(PhpCgi.HasIonCube))
                if (!PhpCgi.VerifyIonCube(v)) return false;
            return true;
        }
        catch { return true; }   // never nag on an error
    }

    public void Enable(string svc)
    {
        NeedInit();
        if (NewDo("enable", svc)) return;
        if (!Services.Exists(svc)) throw new BhException($"unknown service: {svc}");
        var cfg = Config.Load();
        Services.Enable(svc, cfg);
        Ok($"{svc} will auto-start");
        // MySQL and MariaDB share port 3306, so only one of them can be the one that starts.
        if (svc is not ("mysql" or "mariadb")) return;
        DbServer.Choose(svc);
        var other = svc == "mysql" ? "mariadb" : "mysql";
        if (!Services.Enabled(other, cfg)) return;
        Services.Disable(other, cfg);
        if (Services.Installed(other, cfg)) Info($"{other} won't: both use port {DbServer.Port}");
    }

    public void Disable(string svc)
    {
        NeedInit();
        if (NewDo("disable", svc)) return;
        if (!Services.Exists(svc)) throw new BhException($"unknown service: {svc}");
        Services.Disable(svc, Config.Load());
        Ok($"{svc} won't auto-start");
    }

    // ── sites ─────────────────────────────────────────────────────────────────────

    /// <summary>A friendly, generic landing page written as a site's index.php when it has no own
    /// index yet (non-WordPress sites). Deliberately does NOT name the web server — an "Apache" site is
    /// fronted by nginx, so SERVER_SOFTWARE reads "nginx" and confused users into thinking nginx was
    /// installed instead of Apache. Static HTML in a .php file (proves PHP serves). Single-quoted HTML
    /// attrs so the C# verbatim string needs no escaping.</summary>
    private const string DefaultIndexPhp = @"<?php // BHServe default page - replace this index.php with your own site. ?>
<!doctype html>
<html lang='en'>
<head>
<meta charset='utf-8'>
<meta name='viewport' content='width=device-width, initial-scale=1'>
<title>Welcome to Your New Site!</title>
<style>
  body { font-family:Arial, sans-serif; margin:0; padding:0; display:flex; justify-content:center; align-items:center; min-height:100vh; background-color:#f8f8f8; }
  .container { max-width:600px; width:90%; padding:32px 20px; background:#fff; border-radius:10px; box-shadow:0 4px 8px rgba(0,0,0,.1); text-align:center; }
  h1 { color:#20a53a; margin:0 0 6px; }
  h3 { color:#555; font-weight:normal; }
  ul { list-style-type:none; padding:0; }
  ul li { margin:10px 0; font-size:16px; color:#444; }
  code { background:#eef7ee; color:#20a53a; padding:1px 6px; border-radius:4px; }
</style>
</head>
<body>
  <div class='container'>
    <h1>🎉 Congratulations!<br>Your website is live now!</h1>
    <h3>This default page has been automatically generated.</h3>
    <ul>
      <li>Your site's <code>index.php</code> file is located in the root directory.</li>
      <li>Feel free to modify, delete, or replace this page to customize your site!</li>
    </ul>
  </div>
</body>
</html>
";

    // ── the new engine's answers ─────────────────────────────────────────────────
    /// <summary>Say what the new engine did and do what it left to us. False = it could not: the code after this does it.</summary>
    private bool Done(EngineAnswer? a)
    {
        if (a is null) return false;
        Say(a);
        // Also after a refusal: that can be the last step only, with the site already changed.
        foreach (var v in a.Next("php"))
            if (PhpCgi.Start(v)) Ok($"php-cgi {v} on :{PhpCgi.PortFor(v)}");
            else Warn($"{PhpCgi.WhyNotStarted(v)} (site will 502 until then)");
        foreach (var folder in a.Next("page"))
            if (!File.Exists(Path.Combine(folder, "index.php")) && !File.Exists(Path.Combine(folder, "index.html")))
                File.WriteAllText(Path.Combine(folder, "index.php"), DefaultIndexPhp);
        var (add, remove) = HostsOf(a);
        foreach (var d in add.Where(Hosts.Has)) Ok($"hosts: {d} (already mapped)");
        foreach (var d in SetHosts(add, remove)) NoName(d);
        return a.Ok ? true : throw new BhException(a.Why);
    }

    private void Say(EngineAnswer a)
    {
        foreach (var (kind, text) in a.Lines) Say(kind, text);
    }
    private void Say(string kind, string text)
    {
        switch (kind)
        {
            case "ok": Ok(text); break;
            case "warn": Warn(text); break;
            case "info": Info(text); break;
            case "failed": No(text); break;
        }
    }

    /// <summary>A whole command of the new engine. False = it could not: the code after this does it.</summary>
    private bool NewDo(params string[] words)
    {
        if (NewEngine.Do(Say, words) is not { } a) return false;
        return a.Ok ? true : throw new BhException(a.Why);
    }

    private static (List<string> add, List<string> remove) HostsOf(EngineAnswer a)
    {
        List<string> Names(string word) => a.Next("hosts " + word).SelectMany(l => l.Split(' ', StringSplitOptions.RemoveEmptyEntries)).ToList();
        return (Names("add"), Names("remove"));
    }

    /// <summary>A database command of the new engine. The password never goes on a command line.</summary>
    public bool NewDb(string password, params string[] words) { NeedInit(); return Done(NewEngine.Db(password, words)); }

    // ── sites: shared steps ──────────────────────────────────────────────────────
    private static readonly Regex SiteName = new(@"\A[a-z0-9]([a-z0-9.-]*[a-z0-9])?\z");

    /// <summary>Read a site, enabled or not.</summary>
    private Vhost SiteOf(string name)
    {
        if (!SiteName.IsMatch(name)) throw new BhException($"invalid site name '{name}'");
        return SiteFiles.Load(name) ?? throw new BhException($"no such site: {name}");
    }

    /// <summary>A PHP/HTML site: only these have a folder, a PHP version and a choice of web server.</summary>
    private Vhost PhpSiteOf(string name)
    {
        var v = SiteOf(name);
        return v.Kind is "nginx" or "apache" ? WithRoot(v) : throw new BhException($"'{name}' is not a PHP site");
    }

    /// <summary>An old version could write a site without its folder. Served from sites-root\name again if that exists.
    /// (Only for serving: nothing is ever deleted by such a guess.)</summary>
    private Vhost WithRoot(Vhost v)
    {
        if (v.Kind is not ("nginx" or "apache") || v.Root.Length > 0) return v;
        var guess = Path.Combine(Config.Load().SitesRoot, v.Name);
        if (!Directory.Exists(guess)) return v;
        Warn($"{v.Name}: document root was missing — restored to {guess}");
        return v with { Root = guess };
    }

    /// <summary>Write site files as one change that nginx and Apache accept, or none of it. Call Undo on the result
    /// when a later step of the same action fails.</summary>
    private FileChange WriteSites(IEnumerable<Vhost> sites, Config cfg)
    {
        var files = new Dictionary<string, string?>();
        foreach (var v in sites)
            foreach (var (path, text) in SiteFiles.Render(WithRoot(v), cfg)) files[path] = text;
        return WriteChecked(files, cfg);
    }

    private FileChange WriteChecked(Dictionary<string, string?> files, Config cfg)
    {
        string? Refused(Config main)
        {
            NginxConfig.RenderMain(main);
            if (Nginx.TestConfig() is (false, var n)) return "nginx refuses it:\n" + n;
            if (files.Any(f => f.Value is not null && Path.GetDirectoryName(f.Key) == Path.GetDirectoryName(Apache.VhostFile("x")))
                && Apache.TestConfig() is (false, var a)) return "apache refuses it:\n" + a;
            return null;
        }
        var change = new FileChange(files);
        try
        {
            if (Refused(cfg) is not { } why) return change;
            // Was it broken before? Then this change is not the reason, and it may be the one that repairs it.
            change.Undo();
            if (Refused(Config.Load()) is null) throw new BhException("nothing was changed, " + why);
            Warn(why);
            NginxConfig.RenderMain(cfg);
            return new FileChange(files);
        }
        catch { change.Undo(); NginxConfig.RenderMain(Config.Load()); throw; }
    }

    /// <summary>Let the running servers use the new site files. A changed certificate needs a full nginx restart:
    /// after a reload its old workers keep serving the previous one on open connections.</summary>
    private void Load(Config cfg, bool restart = false)
    {
        if (!Nginx.Running()) return;
        var (ok, msg) = restart ? Nginx.Restart(cfg) : Nginx.Reload(cfg);
        if (!ok) throw new BhException(msg);
    }

    private static void LoadApache()
    {
        var (ok, msg) = Apache.Reload();
        if (!ok) throw new BhException(msg);
    }

    /// <summary>nginx is needed to see the new site: start it when it is off.</summary>
    private void LoadOrStart(Config cfg)
    {
        if (Nginx.Running()) { Load(cfg); return; }
        var (ok, msg) = Nginx.Start(cfg);
        if (ok) Ok(msg); else Warn(msg);
    }

    /// <summary>Is a name already the address of another site?</summary>
    private static void RequireFree(string host, string site)
    {
        if (SiteFiles.LoadAll().FirstOrDefault(v => v.Name != site && v.Hosts.Contains(host, StringComparer.OrdinalIgnoreCase)) is { } other)
            throw new BhException($"{host} is already used by the site {other.Name}");
    }

    private static string PhpKeyOf(string php, Config cfg)
    {
        var key = Services.PhpKey(php, cfg);
        return Regex.IsMatch(key, @"\Aphp(@\d+\.\d+)?\z") ? key : throw new BhException($"unknown PHP version '{php}'");
    }

    // ── sites: add ───────────────────────────────────────────────────────────────
    /// <param name="https">true = with a certificate, false = without, null = one that is there is used</param>
    public void SiteAdd(string name, string php = "", string? root = null, string server = "", string type = "others", bool? https = null)
    {
        NeedInit();
        if (string.IsNullOrWhiteSpace(name)) throw new BhException("usage: bhserve site add <name> [--php 8.4] [--root path] [--https on|off]");
        if (Done(NewEngine.Files("site", "add", name, php ?? "", root ?? "", server ?? "", type, https switch { true => "on", false => "off", null => "keep" })))
        {
            var added = SiteFiles.Load(name) ?? throw new BhException($"no such site: {name}");
            var made = SiteMeta.Load(name) ?? new SiteMeta { Project = added.Root, DocRoot = added.Root };
            Provision(name, type, made.Project, made);
            Added(name, added.Domain, made.Project, added.Php, added.Kind, type, https == true);
            return;
        }
        // Allow dots for multi-label local domains (e.g. my.biswashost -> my.biswashost.test),
        // which Laragon supports. Must start and end with an alphanumeric.
        if (!SiteName.IsMatch(name))
            throw new BhException($"invalid site name '{name}' (lowercase letters, digits, hyphens, dots)");
        if (type is not ("wordpress" or "php" or "laravel" or "others"))
            throw new BhException("--type must be wordpress|php|laravel|others");
        if (NodeSite.Load(name) is not null || PySite.Load(name) is not null) throw new BhException($"'{name}' is already the name of a Node or Python app");

        var cfg = Config.Load();
        var domain = $"{name}.{cfg.Tld}";
        RequireFree(domain, name);
        if (string.IsNullOrWhiteSpace(root)) root = Path.Combine(cfg.SitesRoot, name);
        ValidateSiteRoot(root);
        root = Path.GetFullPath(root);
        if (string.IsNullOrEmpty(server)) server = cfg.DefaultWeb;
        if (server is not ("nginx" or "apache")) throw new BhException("--server must be nginx or apache");
        if (server == "apache" && !Apache.Available) throw new BhException("apache backend needs httpd — install Apache from the Services page first");
        var phpKey = PhpKeyOf(php, cfg);
        var version = Services.PhpVersion(phpKey, cfg);
        var vhostRoot = type == "laravel" ? Path.Combine(root, "public") : root;
        var before = SiteFiles.Load(name);

        Directory.CreateDirectory(vhostRoot);
        if (!File.Exists(Path.Combine(vhostRoot, "index.php")) && !File.Exists(Path.Combine(vhostRoot, "index.html")))
            File.WriteAllText(Path.Combine(vhostRoot, "index.php"), DefaultIndexPhp);

        if (PhpCgi.Start(version)) Ok($"php-cgi {version} on :{PhpCgi.PortFor(version)}");
        else Warn($"{PhpCgi.WhyNotStarted(version)} (site will 502 until then)");

        // Without HTTPS also means without a certificate an earlier site of this name left behind.
        var certs = new FileChange((https == false ? CertFiles(domain) : Array.Empty<string>()).Select(f => new KeyValuePair<string, string?>(f, null)));
        try { WriteSites(new[] { new Vhost(name, server, domain, before?.Aliases ?? Array.Empty<string>(), vhostRoot, phpKey, 0, true) }, cfg); }
        catch { certs.Undo(); throw; }
        Ok($"site vhost: {Path.Combine(Paths.NginxSites, name + ".conf")}  (server={server})");

        // What is recorded under this name is about an earlier site if no such site exists now.
        var meta = (before is null ? null : SiteMeta.Load(name)) ?? new SiteMeta();
        meta.Project = root; meta.DocRoot = vhostRoot;
        meta.Save(name);

        // Serve it first (so the site works immediately), then map the hostname.
        if (server == "apache")
        {
            // Apache.Start() leaves a running httpd alone, so a further Apache site has to be loaded with a reload:
            // its requests got the first site's pages until then.
            var (aok, amsg) = Apache.Running() ? Apache.Reload() : Apache.Start();
            if (aok) Ok(amsg); else Warn(amsg);
        }
        else if (before?.Kind == "apache") LoadApache();
        LoadOrStart(cfg);

        Provision(name, type, root, meta);
        EnsureHosts(domain);
        Added(name, domain, root, phpKey, server, type, https == true);
    }

    private void Added(string name, string domain, string root, string phpKey, string server, string type, bool https)
    {
        if (https)
            try { Secure(domain); }
            catch (BhException e) { Warn($"HTTPS is not on: {e.Message} (the site works over http)"); }

        Hdr($"Site '{name}' added");
        Info($"url    : {(File.Exists(CertFiles(domain)[0]) ? "https" : "http")}://{domain}");
        Info($"root   : {root}");
        Info($"php    : {phpKey}   server: {server}   type: {type}");
    }

    /// <summary>Per-type setup: WordPress (DB + files + wp-config) or php (DB only).</summary>
    private void Provision(string name, string type, string root, SiteMeta meta)
    {
        if (type is not ("php" or "laravel" or "wordpress")) return;
        // This site type needs a database. Make sure the server is installed + running,
        // installing it on demand (a fresh BHServe has no services yet).
        var cfg = Config.Load();
        if (DbServer.EngineForSites(cfg) is null)
            try { Install("mariadb"); }
            catch (Exception ex) { Warn(ex.Message); }
        if (!DbServer.Running())
        {
            var (ok, msg) = DbServer.Start();
            if (!ok) { Warn($"database server unavailable ({msg}) — start one from the Services page, then create the DB"); return; }
        }
        var db = SitePlanner.DbName(name);
        try
        {
            DbServer.WaitReady(20);
            if (NewDb("", "site-new", name, db)) { }
            else if (Database.CreateNew(db))
            {
                // Only a database that is new now is the site's own, and only that one is ever deleted with it.
                meta.Database = db; meta.DbEngine = DbServer.ActiveEngine() ?? "";
                meta.Save(name);
                Ok($"database '{db}' ready  (root · no password · localhost)");
            }
            else Ok($"using the existing database '{db}'");
        }
        catch (Exception ex) { Warn($"could not create database '{db}': {ex.Message}"); }

        if (type == "wordpress" && !File.Exists(Path.Combine(root, "wp-load.php")))
        {
            Hdr("Downloading WordPress (latest)");
            try { Downloader.InstallWordPress(root, db).GetAwaiter().GetResult(); Ok("WordPress installed — open the site to finish setup (title + admin user)"); }
            catch (Exception ex) { throw new BhException($"the site is there, but WordPress could not be downloaded: {ex.Message}"); }
        }
    }

    // ── sites: remove ────────────────────────────────────────────────────────────
    /// <summary>What "remove with files and database" would delete now. Deletes nothing.</summary>
    public SitePlan SitePlan(string name)
    {
        NeedInit();
        if (NewEngine.Files("site", "plan", name) is { } a)
            return a.Ok ? new SitePlan(name, a.Part("path"), a.Part("kind"), a.Part("path_why"), a.Part("database"), a.Part("database_why")) : throw new BhException(a.Why);
        return PlanFor(name, SiteOf(name).Root);
    }

    private static SitePlan PlanFor(string name, string root)
    {
        var cfg = Config.Load();
        var meta = SiteMeta.Load(name);
        var folders = new List<string>();
        foreach (var v in SiteFiles.LoadAll().Where(v => v.Name != name))
        {
            folders.Add(v.Root);
            if (SiteMeta.Load(v.Name) is { } m) folders.Add(m.Project);
        }
        foreach (var n in NodeSite.List().Where(n => n != name))
            if (NodeSite.Load(n) is { } nc) { folders.Add(nc.Frontend.Dir); folders.Add(nc.Backend?.Dir ?? ""); }
        foreach (var n in PySite.List().Where(n => n != name)) folders.Add(PySite.DirOf(n));

        static string Special(Environment.SpecialFolder f) => Environment.GetFolderPath(f);
        var user = Special(Environment.SpecialFolder.UserProfile);
        return SitePlanner.Make(new SitePlanInput
        {
            Name = name, Root = root, Meta = meta,
            AppKind = NodeSite.Load(name) is not null ? "Node" : PySite.Load(name) is not null ? "Python" : "",
            OtherFolders = folders,
            OtherSites = SiteFiles.Names().Where(n => n != name).ToList(),
            AllowedIn = new[] { user, cfg.SitesRoot },
            Protected = new[]
            {
                Paths.Home, cfg.SitesRoot, user, AppContext.BaseDirectory,
                Special(Environment.SpecialFolder.DesktopDirectory), Special(Environment.SpecialFolder.MyDocuments),
                Special(Environment.SpecialFolder.ApplicationData), Special(Environment.SpecialFolder.LocalApplicationData),
                Special(Environment.SpecialFolder.Windows), Special(Environment.SpecialFolder.ProgramFiles), Special(Environment.SpecialFolder.ProgramFilesX86),
            },
            // Known only while the server it was created in runs.
            Databases = meta is { Database.Length: > 0 } && DbServer.ActiveEngine() == meta.DbEngine ? DatabaseNames() : null,
        });

        // null = the server does not tell (still starting, another root password): dropping says why then.
        static IReadOnlyList<string>? DatabaseNames() { try { return Database.List(); } catch (BhException) { return null; } }
    }

    /// <summary>For the delete prompt: what goes with the site, or why it stays.</summary>
    public (string root, string db) SiteTargets(string name)
    {
        var p = SitePlan(name);
        return (p.Path.Length > 0 ? p.Path : $"none ({p.PathReason})", p.Database.Length > 0 ? p.Database : $"none ({p.DbReason})");
    }

    /// <param name="expectPath">what the user agreed to delete ("" = no files); null = not asked</param>
    /// <param name="expectDb">the same for the database</param>
    public void SiteRemove(string name, bool purgeFiles = false, bool dropDb = false, string? expectPath = null, string? expectDb = null)
    {
        NeedInit();
        // "=…": what the user was asked about; without it he was not.
        static string Asked(string? agreed) => agreed is null ? "" : "=" + agreed;
        if (Done(NewEngine.Files("site", "remove", name, purgeFiles ? "files" : "", dropDb ? "database" : "", Asked(expectPath), Asked(expectDb)))) return;
        var site = SiteOf(name);
        var cfg = Config.Load();
        if (purgeFiles || dropDb)
        {
            var plan = PlanFor(name, site.Root);
            if (SitePlanner.Mismatch(plan, expectPath, expectDb) is { } changed) throw new BhException(changed);
            // First what can fail: the site stays until its database and files are really gone.
            if (dropDb && plan.Database.Length > 0)
            {
                var engine = SiteMeta.Load(name)?.DbEngine ?? "";
                if (DbServer.ActiveEngine() != engine)
                    throw new BhException($"nothing was deleted: start {(engine == "mysql" ? "MySQL" : "MariaDB")} first, the database '{plan.Database}' is in it");
                try { Database.Drop(plan.Database); }
                catch (BhException e) { throw new BhException($"nothing was deleted: the database '{plan.Database}' could not be dropped: {e.Message}"); }
                Ok($"dropped database '{plan.Database}'");
            }
            else if (dropDb) Info($"database: {plan.DbReason}");
            if (purgeFiles && plan.Path.Length > 0)
            {
                try { SitePlanner.DeleteFolder(plan.Path); }
                catch (Exception e) { throw new BhException($"could not delete all of {plan.Path}{(dropDb && plan.Database.Length > 0 ? $" (its database '{plan.Database}' is already deleted)" : "")} — the site is still there, so you can try again: {e.Message}"); }
                Ok($"deleted site files: {plan.Path}");
            }
            else if (purgeFiles) Info($"files: {plan.PathReason}");
        }

        if (NodeSite.Load(name) is not null) { NodeSiteRemove(name); return; }
        if (PySite.Load(name) is not null) { PySiteRemove(name); return; }
        RemoveSiteFiles(site, cfg);
        if (!purgeFiles) Info("(site files left on disk; remove manually if desired)");
    }

    /// <summary>Take a site out of nginx, Apache and the hosts file.</summary>
    private void RemoveSiteFiles(Vhost site, Config cfg)
    {
        var apache = File.Exists(Apache.VhostFile(site.Name));
        foreach (var f in new[] { Path.Combine(Paths.NginxSites, $"{site.Name}.conf"), Path.Combine(Paths.NginxSites, $"{site.Name}.conf.disabled"), Apache.VhostFile(site.Name) })
            if (File.Exists(f)) File.Delete(f);
        SiteMeta.Delete(site.Name);
        Ok($"removed vhost for {site.Name}");
        SetHosts(Array.Empty<string>(), site.Hosts.ToList());
        Load(cfg);
        if (apache) LoadApache();
    }

    // ── sites: change ────────────────────────────────────────────────────────────
    public void SitePhp(string name, string version)
    {
        NeedInit();
        if (Done(NewEngine.Files("site", "php", name, version))) return;
        var cfg = Config.Load();
        var v = PhpSiteOf(name) with { Php = PhpKeyOf(version, cfg) };
        WriteSites(new[] { v }, cfg);
        var ver = Services.PhpVersion(v.Php, cfg);
        var started = PhpCgi.Start(ver);
        if (v.Kind == "apache") LoadApache();
        Load(cfg);
        Ok($"{name} now on {v.Php}");
        if (!started) Warn($"{PhpCgi.WhyNotStarted(ver)} (site will 502 until then)");
    }

    /// <summary>Enable (serve) or disable a site by toggling its vhost on/off (rename ↔ .disabled).</summary>
    public void SiteEnable(string name, bool enable)
    {
        NeedInit();
        if (Done(NewEngine.Files("site", enable ? "enable" : "disable", name))) return;
        var v = SiteOf(name);
        if (v.Enabled == enable) { Ok($"{name} is already {(enable ? "enabled" : "disabled")}"); return; }
        var text = File.ReadAllText(SiteFiles.Find(name)!);
        WriteChecked(new Dictionary<string, string?>
        {
            [Path.Combine(Paths.NginxSites, $"{name}.conf")] = enable ? text : null,
            [Path.Combine(Paths.NginxSites, $"{name}.conf.disabled")] = enable ? null : text,
        }, Config.Load());
        Load(Config.Load());
        Ok($"{(enable ? "enabled" : "disabled")} {name}");
    }

    /// <summary>Change a site's document root and re-render its vhost.</summary>
    public void SiteRoot(string name, string newRoot)
    {
        NeedInit();
        if (string.IsNullOrWhiteSpace(newRoot)) throw new BhException("usage: bhserve site root <name> <folder>");
        if (Done(NewEngine.Files("site", "root", name, newRoot))) return;
        ValidateSiteRoot(newRoot);
        newRoot = Path.GetFullPath(newRoot);
        var v = SiteOf(name);
        if (v.Kind is not ("nginx" or "apache")) throw new BhException($"'{name}' is not a PHP site");
        var cfg = Config.Load();
        Directory.CreateDirectory(newRoot);
        WriteSites(new[] { v with { Root = newRoot } }, cfg);
        if (v.Kind == "apache") LoadApache();
        Load(cfg);
        Ok($"{name} root → {newRoot}");
    }

    /// <summary>Switch a site between the nginx and apache backends.</summary>
    public void SiteServer(string name, string server)
    {
        NeedInit();
        if (server is not ("nginx" or "apache")) throw new BhException("usage: bhserve site server <name> <nginx|apache>");
        if (Done(NewEngine.Files("site", "server", name, server))) return;
        var cfg = Config.Load();
        var v = PhpSiteOf(name);
        if (server == "apache" && !Apache.Available) throw new BhException("apache backend needs httpd — install Apache");
        var change = WriteSites(new[] { v with { Kind = server } }, cfg);
        if (server == "apache")
        {
            var (ok, msg) = Apache.Running() ? Apache.Reload() : Apache.Start();
            if (!ok) { change.Undo(); throw new BhException($"{name} was not changed: {msg}"); }
        }
        Load(cfg);
        if (server == "nginx") LoadApache();
        Ok($"{name} now served by {server}");
    }

    public IReadOnlyList<string> SiteSubdomains(string name) { NeedInit(); return SiteOf(name).Aliases; }

    public void SiteSubdomainAdd(string name, string labelOrHost)
    {
        NeedInit();
        if (Done(NewEngine.Files("site", "subdomain-add", name, labelOrHost))) return;
        var v = SiteOf(name);
        var host = NormalizeAlias(v.Domain, labelOrHost);
        if (v.Aliases.Contains(host, StringComparer.OrdinalIgnoreCase)) throw new BhException($"{host} already exists on {name}");
        RequireFree(host, name);
        SetAliases(v, v.Aliases.Append(host).ToList());
        EnsureHosts(host);
        Ok($"subdomain added: {host} → {v.Domain}");
    }

    public void SiteSubdomainRemove(string name, string labelOrHost)
    {
        NeedInit();
        if (Done(NewEngine.Files("site", "subdomain-remove", name, labelOrHost))) return;
        var v = SiteOf(name);
        // One that is there can always go, whatever it ends in.
        var given = labelOrHost.Trim().ToLowerInvariant();
        var host = v.Aliases.Contains(given) ? given : NormalizeAlias(v.Domain, labelOrHost);
        if (!v.Aliases.Contains(host)) throw new BhException($"{host} is not a subdomain of {name}");
        SetAliases(v, v.Aliases.Where(a => a != host).ToList());
        SetHosts(Array.Empty<string>(), new[] { host });
        Ok($"subdomain removed: {host}");
    }

    private void SetAliases(Vhost v, IReadOnlyList<string> aliases)
    {
        if (v.Kind.Length == 0) throw new BhException($"the nginx file of '{v.Name}' was not written by BHServe — change it by hand");
        var cfg = Config.Load();
        v = v with { Aliases = aliases };
        WriteSites(new[] { v }, cfg);
        var secure = File.Exists(CertFiles(v.Domain)[0]);
        if (secure)
        {
            if (Tools.MkcertExe() is not { } mkc) Warn($"mkcert not installed — HTTPS for the subdomains needs: bhserve resecure {v.Domain}");
            else
                try { MakeCert(mkc, v.Domain, v.Aliases); Ok($"certificate reissued for {string.Join(" ", v.Hosts)}"); }
                catch (BhException e) { Warn($"the certificate does not cover the change: {e.Message}"); }
        }
        if (v.Kind == "apache") LoadApache();
        Load(cfg, restart: secure);
    }

    // ── https ────────────────────────────────────────────────────────────────────
    private static string[] CertFiles(string domain) => new[] { Path.Combine(Paths.Certs, $"{domain}.pem"), Path.Combine(Paths.Certs, $"{domain}-key.pem") };

    private static void MakeCert(string mkc, string domain, IEnumerable<string> aliases)
    {
        Directory.CreateDirectory(Paths.Certs);
        var names = new[] { domain }.Concat(aliases).Distinct().ToList();
        if (names.FirstOrDefault(n => !Hosts.IsValidDomain(n)) is { } bad) throw new BhException($"invalid domain '{bad}'");
        var (code, o, e) = Proc.Capture(mkc,
            $"-cert-file \"{domain}.pem\" -key-file \"{domain}-key.pem\" {string.Join(" ", names.Select(d => $"\"{d}\""))}", Paths.Certs, dialogs: true);
        if (code != 0 || !CertFiles(domain).All(File.Exists)) throw new BhException("mkcert failed:\n" + (o + e).Trim());
    }

    /// <summary>The site a domain belongs to, by its main name or a subdomain.</summary>
    private static Vhost? SiteByDomain(string domain)
    {
        var all = SiteFiles.LoadAll();
        return all.FirstOrDefault(v => v.Domain == domain) ?? all.FirstOrDefault(v => v.Aliases.Contains(domain));
    }

    public void Secure(string domain)
    {
        NeedInit();
        var mkc = Tools.MkcertExe() ?? throw new BhException("mkcert not installed — run: bhserve install mkcert");
        var site = SiteByDomain(domain);
        if (site is not null) domain = site.Domain;   // the certificate belongs to the site and covers all its names
        if (!Hosts.IsValidDomain(domain)) throw new BhException($"invalid domain '{domain}'");
        Hdr($"Provisioning trusted cert for {domain}");

        EnsureMkcertCa(mkc);
        if (Done(NewEngine.Files("site", "secure", domain))) return;
        MakeCert(mkc, domain, site?.Aliases ?? Array.Empty<string>());
        Ok($"cert: {CertFiles(domain)[0]}");

        if (site is not null)
        {
            var cfg = Config.Load();
            WriteSites(new[] { site }, cfg);
            Load(cfg, restart: true);
        }
        Ok($"secured: https://{domain}");
    }

    /// <summary>Remove HTTPS from a site: delete its cert + key and re-render the vhost
    /// (which drops the ssl listen block since the cert files are gone). The site keeps
    /// serving over http. Use Resecure for a clean fresh certificate instead.</summary>
    public void Unsecure(string domain)
    {
        NeedInit();
        var site = SiteByDomain(domain);
        if (site is not null) domain = site.Domain;
        if (!Hosts.IsValidDomain(domain)) throw new BhException($"invalid domain '{domain}'");
        Hdr($"Removing HTTPS from {domain}");
        if (Done(NewEngine.Files("site", "unsecure", domain))) return;
        var had = File.Exists(CertFiles(domain)[0]);
        var certs = new FileChange(CertFiles(domain).Select(f => new KeyValuePair<string, string?>(f, null)));
        var cfg = Config.Load();
        try { if (site is not null) WriteSites(new[] { site }, cfg); }
        catch { certs.Undo(); throw; }
        Ok(had ? "certificate removed" : "no certificate found (already http-only)");
        if (site is not null) Load(cfg, restart: true);
        Ok($"unsecured: http://{domain}");
    }

    /// <summary>Reinstall HTTPS: a completely fresh certificate (new key + new serial) in place of the old one.
    /// This is the GUI remedy when a site's certificate shows as untrusted — e.g. after an AV/OS trust
    /// hiccup — without touching anything else.</summary>
    public void Resecure(string domain) => Secure(domain);

    // ── status / api ────────────────────────────────────────────────────────────
    public Snapshot Api()
    {
        var cfg = Config.Load();
        var services = Services.All.Select(s =>
        {
            var installed = Services.Installed(s.Key, cfg);
            var running = s.Role switch
            {
                ServiceRole.Web => (s.Key == "nginx" && Nginx.Running()) || (s.Key == "apache" && Apache.Running()),
                ServiceRole.Php => PhpCgi.Running(Services.PhpVersion(s.Key, cfg)),
                ServiceRole.Db    => s.Key switch
                {
                    "mysql"      => DbServer.ActiveEngine() == "mysql",
                    "mariadb"    => DbServer.ActiveEngine() == "mariadb",
                    "postgresql" => PgServer.Running(),
                    "mongodb"    => installed && MongoServer.Running(),
                    _ => false,
                },
                ServiceRole.Mail  => s.Key == "mailpit" && MailpitServer.Running(),
                ServiceRole.Cache => (s.Key == "redis" && Redis.Running()) || (s.Key == "memcached" && Memcached.Running()),
                _ => false,
            };
            return new Service(s.Key, s.Role, installed, running, "", Services.Enabled(s.Key, cfg));
        }).ToList();
        return new Snapshot(services, ListSites());
    }

    public void Status()
    {
        var snap = Api();
        Hdr("Services");
        foreach (var s in snap.Services.Where(s => s.Installed || s.Running || s.AutoStart))
            Out($"  {(s.Running ? "●" : "○")} {s.Key,-12} {(s.Installed ? "installed" : "—"),-10} {(s.Running ? "running" : "stopped"),-8} {(s.AutoStart ? "auto" : "")}");
        Hdr("Sites");
        if (snap.Sites.Count == 0) Info("no sites yet — bhserve site add <name>");
        foreach (var st in snap.Sites)
            Out($"  ✓ {st.Name,-18} {st.Domain}  [{st.Php}]  {(st.Secure ? "https" : "http")}");
    }

    // ── elevation-backed helpers ────────────────────────────────────────────────
    /// <summary>Bring the hosts file in line, with one question of Windows for all names.
    /// Returns the names that are still missing. An old one that stays is only untidy, so it is just mentioned.</summary>
    private List<string> SetHosts(IReadOnlyList<string> add, IReadOnlyList<string> remove)
    {
        add = add.Where(d => !Hosts.Has(d)).ToList();
        remove = remove.Where(Hosts.Has).ToList();
        if (add.Count + remove.Count == 0) return new List<string>();
        // Escape hatch for CI/automation where no one can click the UAC prompt.
        if (Environment.GetEnvironmentVariable("BHSERVE_SKIP_HOSTS") is { Length: > 0 })
        {
            foreach (var d in add) Warn($"hosts skipped (BHSERVE_SKIP_HOSTS) — add manually: 127.0.0.1 {d}");
            return new List<string>();
        }
        Info("Windows asks for permission to change the hosts file…");
        var why = Elevation.Hosts(add, remove);
        // Judge success by READING THE HOSTS FILE BACK, not by the exit code of a program with more rights: some Windows
        // builds give a wrong one. A security program can also undo the change a moment later.
        for (var i = 0; why != Elevation.Declined && i < 6 && !(add.All(Hosts.Has) && !remove.Any(Hosts.Has)); i++) System.Threading.Thread.Sleep(300);
        if (why is not null && add.Any(d => !Hosts.Has(d))) Warn($"hosts file: {why}");
        foreach (var d in add.Where(Hosts.Has)) Ok($"hosts: {d} → 127.0.0.1");
        foreach (var d in remove.Where(Hosts.Has)) Warn($"hosts: {d} is still there (harmless; remove the line by hand if you like)");
        return add.Where(d => !Hosts.Has(d)).ToList();
    }

    /// <summary>Ensure 127.0.0.1 → domain in the hosts file.</summary>
    private void EnsureHosts(string domain)
    {
        if (Hosts.Has(domain)) { Ok($"hosts: {domain} (already mapped)"); return; }
        if (SetHosts(new[] { domain }, Array.Empty<string>()).Count > 0) NoName(domain);
    }
    private void NoName(string domain) => NotDone.Add(
        $"{domain} is saved, but does not open yet: its name is not in Windows' hosts file. Try again and say Yes to Windows' question. " +
        $"If a security program blocks the change, allow it there, or add this line by hand: 127.0.0.1 {domain}");

    /// <summary>Make sure that mkcert's CA exists and is really trusted, by this user and by the whole computer: security
    /// programs that look into HTTPS (ESET, Kaspersky) only ask the computer. mkcert itself always runs as the user; the
    /// administrator only adds the finished certificate.</summary>
    private void EnsureMkcertCa(string mkc)
    {
        var caroot = Proc.Capture(mkc, "-CAROOT").stdout.Trim();
        if (caroot.Length == 0) { Warn("mkcert does not say where its CA is"); return; }
        var rootPem = Path.Combine(caroot, "rootCA.pem");
        if (File.Exists(rootPem) && CaTrusted(rootPem)) return;
        if (!File.Exists(rootPem))
        {
            // It makes its CA together with the first certificate.
            var first = Path.Combine(Paths.Tmp, "first");
            Directory.CreateDirectory(Paths.Tmp);
            Proc.Capture(mkc, $"-cert-file \"{first}.pem\" -key-file \"{first}-key.pem\" first.test");
            File.Delete(first + ".pem"); File.Delete(first + "-key.pem");
        }
        string? why;
        try
        {
            using var ca = new System.Security.Cryptography.X509Certificates.X509Certificate2(rootPem);
            Info("Windows asks for permission to trust BHServe's certificates (once)…");
            why = Elevation.Ask("trust", Convert.ToBase64String(ca.RawData));
        }
        catch (Exception e) { why = e.Message; }
        if (CaTrusted(rootPem)) { Ok("mkcert CA installed (browsers + AV scanners will trust BHServe certs)"); return; }
        // For this user it goes without the administrator; Windows shows its own question.
        Proc.Capture(mkc, "-install", dialogs: true);
        if (!CaTrusted(rootPem, computer: false))
        {
            NotDone.Add($"HTTPS is set up, but Windows does not trust BHServe's certificates, so browsers will warn: {why ?? "Windows did not keep the change"}. Try again and say Yes to Windows' question");
            return;
        }
        Warn($"BHServe's certificates are not trusted by the whole computer: {why ?? "Windows did not keep the change"}. " +
             "Browsers may accept them for your account; a security program that checks HTTPS will not");
    }

    /// <summary>True when the given CA pem is present in BOTH the user and machine Root stores.
    /// The machine store matters because HTTPS-scanning security software (ESET etc.) validates
    /// against it; user-store-only trust shows ERR_CERT_AUTHORITY_INVALID behind such scanners.</summary>
    private static bool CaTrusted(string rootPem, bool computer = true)
    {
        try
        {
            using var ca = new System.Security.Cryptography.X509Certificates.X509Certificate2(rootPem);
            foreach (var loc in new[] { System.Security.Cryptography.X509Certificates.StoreLocation.CurrentUser,
                                        System.Security.Cryptography.X509Certificates.StoreLocation.LocalMachine })
            {
                if (!computer && loc == System.Security.Cryptography.X509Certificates.StoreLocation.LocalMachine) continue;
                using var store = new System.Security.Cryptography.X509Certificates.X509Store(
                    System.Security.Cryptography.X509Certificates.StoreName.Root, loc);
                store.Open(System.Security.Cryptography.X509Certificates.OpenFlags.ReadOnly);
                var hit = store.Certificates.Find(
                    System.Security.Cryptography.X509Certificates.X509FindType.FindByThumbprint, ca.Thumbprint, false);
                if (hit.Count == 0) return false;
            }
            return true;
        }
        catch { return false; }   // can't verify → run the installer (idempotent)
    }

    // ── helpers ───────────────────────────────────────────────────────────────────
    private static string PhpVersionOf(string svc, Config cfg) =>
        Services.PhpVersion(Services.PhpKey(svc == "php" ? "default" : svc[(svc.IndexOf('@') + 1)..], cfg), cfg);

    /// <summary>Distinct PHP versions referenced by the existing site vhosts (+ the default).</summary>
    private static IEnumerable<string> SitePhpVersions(Config cfg)
    {
        var set = new HashSet<string> { cfg.DefaultPhp };
        if (Directory.Exists(Paths.NginxSites))
            foreach (var f in Directory.EnumerateFiles(Paths.NginxSites, "*.conf"))
            {
                var m = Regex.Match(File.ReadAllText(f), @"php=php@?([0-9.]+)");
                if (m.Success) set.Add(m.Groups[1].Value);
            }
        return set;
    }

    /// <summary>PHP versions that "start all" / "stop all" should act on: every version a site uses
    /// (SitePhpVersions) PLUS every installed version whose auto-start ★ is on (Services.Enabled).
    /// Fixes starred-but-siteless versions (e.g. php@8.2, php@7.4) never starting/stopping with the
    /// global Start/Stop/Restart-all.</summary>
    private static IEnumerable<string> ActivePhpVersions(Config cfg)
    {
        var set = new HashSet<string>(SitePhpVersions(cfg));
        if (Services.Enabled("php", cfg)) set.Add(cfg.DefaultPhp);   // the default "php" ★
        foreach (var v in Services.PhpVersions)
            if (Services.Enabled($"php@{v}", cfg) && Tools.PhpCgiExe(v) is not null)
                set.Add(v);
        return set;
    }

    /// <summary>Reject a document root that would corrupt the vhost or a later re-parse. A folder
    /// PICKER can hand us almost anything, and an unvalidated value lands in an nginx directive
    /// (a `;` or newline = config injection / fatal error) and, via the site file, in the delete path.
    /// Spaces ARE allowed — the renderers quote the value.</summary>
    private static void ValidateSiteRoot(string root)
    {
        if (root.IndexOfAny(new[] { ';', '"', '{', '}', '$', '\n', '\r' }) >= 0)
            throw new BhException($"invalid document root '{root}' (must not contain ; \" {{ }} $ or a newline)");
    }

    private static string NormalizeAlias(string domain, string raw)
    {
        var cfg = Config.Load();
        raw = raw.Trim().ToLowerInvariant();
        var host = raw.Contains('.') ? raw : $"{raw}.{domain}";
        if (!host.EndsWith("." + cfg.Tld, StringComparison.OrdinalIgnoreCase))
            throw new BhException($"subdomain must end in .{cfg.Tld}");
        if (!Hosts.IsValidDomain(host)) throw new BhException($"invalid subdomain '{raw}'");
        if (string.Equals(host, domain, StringComparison.OrdinalIgnoreCase))
            throw new BhException("subdomain matches canonical domain");
        return host;
    }

    // enabled (*.conf) and disabled (*.conf.disabled) vhosts
    private static IReadOnlyList<Site> ListSites() => SiteFiles.LoadAll().Select(v =>
        new Site(v.Name, v.Domain, v.Aliases, v.Php, v.Root,
                 File.ReadAllText(SiteFiles.Find(v.Name)!).Contains("ssl_certificate "), v.Enabled,
                 v.Kind == "apache" ? "apache" : "nginx")).ToList();

    // ── not-yet-on-Windows (phase 4/5) ─────────────────────────────────────────────
    public string PhpIniPath(string version) => NewEngine.Do((_, _) => { }, "php", "ini", version) is { } a ? a.Ok ? a.Message : throw new BhException(a.Why) : Php.IniPath(version);
    public void PhpIniReload(string version)
    {
        if (NewDo("php", "reload", version)) return;
        if (Php.IniReload(version)) Ok($"php-cgi {version} reloaded");
        else Info($"php {version} not running — changes apply on next start");
    }

    /// <summary>The default PHP and Adminer's PHP can talk to MongoDB, and Adminer offers it.</summary>
    private void MongoSetup(Config cfg)
    {
        var versions = new HashSet<string> { Services.PhpVersion(Services.PhpKey("default", cfg), cfg) };
        var root = Path.GetFullPath(Path.Combine(cfg.SitesRoot, "adminer"));
        if (SiteFiles.Load("adminer") is { } site && AdminerLogin.Present(root))
        {
            versions.Add(Services.PhpVersion(site.Php, cfg));
            AdminerMongo(root);
            HealAdminerLogin(cfg);
        }
        foreach (var v in versions.Where(v => Tools.PhpExe(v) is not null))
            try { MongoPhp.Ensure(v, Ok); } catch (Exception e) { Warn(e.Message); }
    }

    private void AdminerMongo(string root)
    {
        if (File.Exists(Path.Combine(root, "mongo.php")) || !File.Exists(Path.Combine(root, "adminer.php"))) return;
        try { Downloader.InstallAdminerMongo(root).GetAwaiter().GetResult(); }
        catch (Exception e) { Warn($"Adminer's MongoDB part: {e.Message} — the other databases work"); }
    }

    public void PhpMongodb(string version)
    {
        NeedInit();
        var cfg = Config.Load();
        MongoPhp.Ensure(version == "" ? Services.PhpVersion(Services.PhpKey("default", cfg), cfg) : version, Ok);
    }

    public void PhpIoncube(string version)
    {
        NeedInit();
        Hdr($"Enabling ionCube for PHP {version}");
        if (NewDo("php", "ioncube", version)) return;
        Php.Ioncube(version, Ok);
    }

    public void PhpStatus()
    {
        NeedInit();
        Hdr("PHP versions");
        if (NewDo("php", "status")) return;
        foreach (var p in Php.Status())
            Out($"  ✓ {p.Version,-8} {(p.Running ? "running" : "stopped"),-8} ionCube: {p.Ioncube}");
    }

    // ── logs ────────────────────────────────────────────────────────────────────
    public void Logs(string name = "", int lines = 200)
    {
        NeedInit();
        if (name is "--list" or "list")
        {
            Hdr("Logs");
            if (Directory.Exists(Paths.Logs))
                foreach (var f in Directory.EnumerateFiles(Paths.Logs, "*.log")) Ok(Path.GetFileName(f));
            return;
        }
        if (name == "") name = "nginx-error.log";
        if (name.Contains('/') || name.Contains('\\') || name.Contains("..")) throw new BhException("invalid log name");
        var path = LogPath(name);
        if (!File.Exists(path)) { Info($"(no log yet: {name})"); return; }
        foreach (var line in LogTailer.Lines(path, lines)) Out(line);
    }

    private static string LogPath(string name)
    {
        var path = Path.Combine(Paths.Logs, name);
        return File.Exists(path) ? path : Path.Combine(Paths.Logs, LogTailer.WindowsName(name));
    }

    public IReadOnlyList<string> LogFiles() =>
        Directory.Exists(Paths.Logs)
            ? Directory.EnumerateFiles(Paths.Logs, "*.log").Select(Path.GetFileName).Where(n => n is not null).Cast<string>().OrderBy(n => n).ToList()
            : Array.Empty<string>();

    public string LogText(string name, int lines = 400)
    {
        if (name.Contains('/') || name.Contains('\\') || name.Contains("..")) return "";
        var path = LogPath(name);
        try { return File.Exists(path) ? string.Join("\n", LogTailer.Lines(path, lines)) : "(empty)"; }
        catch (IOException e) { return $"(could not be read: {e.Message})"; }
    }

    // ── doctor ──────────────────────────────────────────────────────────────────
    public void Doctor()
    {
        var cfg = Config.Load();
        Hdr("Tools");
        Tool("nginx",   Tools.NginxExe());
        Tool($"php {cfg.DefaultPhp}", Tools.PhpCgiExe(cfg.DefaultPhp));
        Tool("mysqld",  Tools.MysqldExe());
        Tool("mkcert",  Tools.MkcertExe());
        Tool("mailpit", Tools.MailpitExe());
        Tool("fnm",     Tools.FnmExe());
        // PHP physically cannot start without this, so surface it as a first-class check.
        if (VcRedist.Installed(null, out var vcMiss)) Ok("Microsoft Visual C++ runtime");
        else No($"Microsoft Visual C++ runtime MISSING ({vcMiss}) — {VcRedist.Guidance(vcMiss)}");

        Hdr("Ports");
        Port("HTTP ", cfg.HttpPort);
        Port("HTTPS", cfg.HttpsPort);
        Port("MySQL", DbServer.Port);

        Hdr("Environment");
        Info($"data dir : {Paths.Home}");
        Info($"initialized: {Directory.Exists(Paths.Config)}");

        Hdr("Database host (Windows localhost stall)");
        var fixedHosts = SiteDbHostFix.Run(cfg.SitesRoot);
        if (fixedHosts.Count == 0) Ok("all site configs already use 127.0.0.1 (no slow localhost lookups)");
        else foreach (var f in fixedHosts) Ok($"fixed localhost -> 127.0.0.1 : {f}");
    }

    private void Tool(string label, string? path)
    {
        if (path is not null) Ok($"{label,-12} {path}");
        else Warn($"{label,-12} not found (install via bhserve install / the GUI)");
    }

    private void Port(string label, int port)
    {
        var open = PortInUse(port);
        if (open) Ok($"{label} :{port}  in use (a server is listening)");
        else Info($"{label} :{port}  free");
    }

    private static bool PortInUse(int port)
    {
        try { using var c = new System.Net.Sockets.TcpClient(); return c.ConnectAsync("127.0.0.1", port).Wait(400) && c.Connected; }
        catch { return false; }
    }

    // ── config ──────────────────────────────────────────────────────────────────
    public void ConfigShow() { NeedInit(); Out(File.ReadAllText(Paths.ConfigJson)); }

    public void ConfigSet(string key, string val)
    {
        NeedInit();
        var cfg = Config.Load();
        if (key != "autostart" && NewEngine.Files("config", "set", key, val) is { } a)
        {
            if (a.Ok && key == "tld")
            {
                // Names Windows does not know lead nowhere: without them the old ending comes back.
                var (add, remove) = HostsOf(a);
                if (SetHosts(add, remove) is { Count: > 0 } missing)
                {
                    SetHosts(remove, add.Except(missing).ToList());   // back to the old names, if some were changed
                    var left = $"the hosts file could not be updated ({string.Join(", ", missing)} missing)";
                    // Another command can have chosen one meanwhile: that one stays.
                    if (Config.Load().Tld != val) throw new BhException(left);
                    if (NewEngine.Files("config", "set", "tld", cfg.Tld) is { Ok: true }) throw new BhException($"nothing was changed: {left}");
                    throw new BhException($"{left}, and the old domain ending could not be set again — try: bhserve config set tld {cfg.Tld}");
                }
                Say(a);
                return;
            }
            Done(a);
            return;
        }
        switch (key)
        {
            case "tld":
                if (val.Length > 63 || !Regex.IsMatch(val, @"\A[a-z]([a-z0-9-]*[a-z0-9])?\z")) throw new BhException("tld must be lowercase letters/digits/hyphen");
                cfg.Tld = val; break;
            case "http_port":  cfg.HttpPort  = ParsePort(val, key); break;
            case "https_port": cfg.HttpsPort = ParsePort(val, key); break;
            case "default_php": cfg.DefaultPhp = Services.PhpVersion(PhpKeyOf(val, cfg), cfg); break;
            case "default_web":
                if (val is not ("nginx" or "apache")) throw new BhException("default_web must be nginx|apache");
                cfg.DefaultWeb = val; break;
            case "sites_root":
                if (string.IsNullOrWhiteSpace(val)) throw new BhException("sites_root cannot be empty");
                cfg.SitesRoot = val; break;
            case "autostart":
                if (val is not ("true" or "false")) throw new BhException("autostart must be true|false");
                cfg.Autostart = val == "true"; break;
            default: throw new BhException($"unknown/uneditable key: {key}");
        }
        if (key is not ("http_port" or "https_port" or "tld")) { cfg.Save(); Ok($"set {key} = {val}"); return; }

        ReaddressSites(cfg);
        Ok($"set {key} = {val}");
        if (cfg.HttpPort == cfg.HttpsPort) Warn("HTTP and HTTPS have the same port now — change one of them");
        Warn("restart nginx to apply: bhserve restart nginx");
    }

    private static int ParsePort(string v, string key) =>
        int.TryParse(v, out var p) && p is > 0 and < 65536 ? p : throw new BhException($"{key} must be a port number");

    /// <summary>New ports or a new domain ending for every site, the disabled ones too: site files, certificates,
    /// hosts names and the setting itself change together, or nothing does.</summary>
    private void ReaddressSites(Config cfg)
    {
        var old = Config.Load();
        var before = SiteFiles.LoadAll().Select(WithRoot).ToList();
        foreach (var v in before.Where(v => v.Kind.Length == 0 || v.Kind is "nginx" or "apache" && v.Root.Length == 0).ToList())
        {
            Warn(v.Kind.Length == 0 ? $"{v.Name}: its nginx file was not written by BHServe — change it by hand"
                                    : $"{v.Name}: left out, it has no document root — fix it with: bhserve site root {v.Name} <folder>");
            before.Remove(v);
        }
        var after = before.Select(v => SiteFiles.Retarget(v, cfg.Tld)).ToList();
        if (after.SelectMany(v => v.Hosts.Distinct()).GroupBy(h => h).FirstOrDefault(g => g.Count() > 1) is { } twice)
            throw new BhException($"nothing was changed: two sites would get the address {twice.Key}");

        // A certificate is for one name, so sites with HTTPS need a new one to keep it.
        foreach (var (was, now) in before.Zip(after).Where(p => p.First.Domain != p.Second.Domain && File.Exists(CertFiles(p.First.Domain)[0])))
            try
            {
                MakeCert(Tools.MkcertExe() ?? throw new BhException("mkcert is not installed"), now.Domain, now.Aliases);
            }
            catch (BhException e) { Warn($"{now.Domain} works over http only ({e.Message}) — bhserve secure {now.Domain}"); }

        var change = WriteSites(after, cfg);
        try
        {
            var (add, remove) = SiteFiles.HostChanges(before, after);
            if (SetHosts(add, remove) is { Count: > 0 } missing)
            {
                SetHosts(remove, add.Except(missing).ToList());   // back to the old names, if some were changed
                throw new BhException($"nothing was changed: the hosts file could not be updated ({string.Join(", ", missing)} missing)");
            }
            cfg.Save();
        }
        catch { change.Undo(); NginxConfig.RenderMain(old); throw; }
        if (cfg.Tld != old.Tld && after.Any(v => v.Kind == "apache")) LoadApache();
    }

    public void Db(string sub, params string[] args)
    {
        NeedInit();
        var name = args.Length > 0 ? args[0] : "";
        switch (sub)
        {
            case "" or "list":
                var dbs = Database.List();
                Hdr("Databases (MySQL/MariaDB)");
                if (dbs.Count == 0) Info("none — start the server (bhserve start mariadb) then create one");
                foreach (var d in dbs) Ok(d);
                break;
            case "create":
            {
                if (name == "") throw new BhException("usage: bhserve db create <name> [password]");
                var pw = args.Length > 1 ? args[1] : "";
                Database.Create(name, pw);
                if (pw.Length > 0) Ok($"database '{name}' ready  (user: {name} · password: {pw} · 127.0.0.1:{DbServer.Port})");
                else Ok($"database '{name}' ready  (root · no password · 127.0.0.1:{DbServer.Port})");
                break;
            }
            case "passwd":
                if (name == "" || args.Length < 2) throw new BhException("usage: bhserve db passwd <name> <password>");
                Database.SetPassword(name, args[1]);
                Ok($"set password for user '{name}'");
                break;
            case "drop":
                if (name == "") throw new BhException("usage: bhserve db drop <name>");
                Database.Drop(name); Ok($"dropped database '{name}'");
                break;
            case "rootpw":
                Database.SetRootPassword(name);   // name = the new password ("" clears it)
                Ok(name.Length > 0 ? "root password set" : "root password cleared");
                break;
            default: throw new BhException("usage: bhserve db {list|create|drop|passwd|rootpw} [name] [password]");
        }
    }

    /// <summary>True if root@localhost currently has a password set.</summary>
    public bool DbHasRootPassword() { NeedInit(); return Database.HasRootPassword; }

    /// <summary>PostgreSQL database ops (mirrors Db, but for the postgres server).</summary>
    public void Pg(string sub, params string[] args)
    {
        NeedInit();
        var name = args.Length > 0 ? args[0] : "";
        switch (sub)
        {
            case "" or "list":
                var dbs = PgDatabase.List();
                Hdr("Databases (PostgreSQL)");
                if (dbs.Count == 0) Info("none — start the server (bhserve start postgresql) then create one");
                foreach (var d in dbs) Ok(d);
                break;
            case "create":
                if (name == "") throw new BhException("usage: bhserve pg create <name>");
                PgDatabase.Create(name); Ok($"PostgreSQL database '{name}' ready (postgres · 127.0.0.1:{PgServer.Port})");
                break;
            case "drop":
                if (name == "") throw new BhException("usage: bhserve pg drop <name>");
                PgDatabase.Drop(name); Ok($"dropped PostgreSQL database '{name}'");
                break;
            default: throw new BhException("usage: bhserve pg {list|create|drop} [name]");
        }
    }

    public IReadOnlyList<string> PgList() { NeedInit(); return PgDatabase.List(); }
    public bool PgRunning() => PgServer.Running();

    /// <summary>Node version management via fnm (the mac engine's `node` verb).</summary>
    public void Node(string sub, params string[] args)
    {
        NeedInit();
        var fnm = Tools.FnmExe();
        if (fnm is null)
        {
            Hdr("Installing fnm (Node version manager)");
            fnm = Downloader.InstallFnm().GetAwaiter().GetResult();
            Ok($"fnm: {fnm}");
        }
        var nodeDir = Path.Combine(Paths.Home, "node");
        Directory.CreateDirectory(nodeDir);
        var v = args.Length > 0 ? args[0] : "";
        var fnmArgs = sub switch
        {
            "" or "list" or "ls"      => "list",
            "install" or "i"          => $"install {v}",
            "use" or "default"        => $"default {v}",
            "uninstall" or "rm" or "uni" => $"uninstall {v}",
            _ => throw new BhException("usage: bhserve node {list|install|use|uninstall} [version]"),
        };
        if (sub is not ("" or "list" or "ls") && !Regex.IsMatch(v, @"\A[A-Za-z0-9./*-]+\z"))
            throw new BhException($"usage: bhserve node {sub} <version>");

        if (NewEngine.Get(null, null, new[] { "node" }.Concat(fnmArgs.Split(' ')).ToArray()) is { } a)
        {
            foreach (var (_, text) in a.Lines.Where(l => l.kind == "say")) Out(text);
            if (!a.Ok) throw new BhException(a.Why);
            if (sub is "install" or "i") Ok($"node {v} installed — run with: fnm use {v} (FNM_DIR={nodeDir})");
            return;
        }
        var psi = new System.Diagnostics.ProcessStartInfo
        {
            FileName = fnm, Arguments = fnmArgs, WorkingDirectory = nodeDir,
        };
        psi.Environment["FNM_DIR"] = nodeDir;
        var (code, o, e) = Proc.Capture(psi, timeoutSeconds: 1800);
        var outp = (o + e).TrimEnd();
        if (outp.Length > 0) Out(outp);
        if (code != 0) throw new BhException($"fnm {fnmArgs} failed");
        if (sub is "install" or "i") Ok($"node {v} installed — run with: fnm use {v} (FNM_DIR={nodeDir})");
    }

    /// <summary>Installed Node versions (via fnm) + which is the default — for the GUI list.</summary>
    public IReadOnlyList<(string version, bool isDefault)> NodeVersions()
    {
        NeedInit();
        var fnm = Tools.FnmExe();
        if (fnm is null) return Array.Empty<(string, bool)>();
        var nodeDir = Path.Combine(Paths.Home, "node");
        var psi = new System.Diagnostics.ProcessStartInfo
        {
            FileName = fnm, Arguments = "list", WorkingDirectory = nodeDir,
        };
        psi.Environment["FNM_DIR"] = nodeDir;
        string outp;
        try { var (_, o, e) = Proc.Capture(psi, timeoutSeconds: 30); outp = o + e; }
        catch { return Array.Empty<(string, bool)>(); }
        var list = new List<(string, bool)>();
        foreach (var line in outp.Replace("\r", "").Split('\n'))
        {
            var m = Regex.Match(line, @"v(\d+\.\d+\.\d+)");
            if (m.Success) list.Add((m.Groups[1].Value, line.Contains("default")));
        }
        return list;
    }

    // ── Node-app sites (supervised frontend/backend behind an nginx reverse proxy) ──
    /// <summary>Adding an existing app is an edit: its old processes end first (they have the old command, folder and
    /// port, and a backend can be gone now), its subdomains stay.</summary>
    /// <param name="apiPath">what goes to the backend: "api|storage"</param>
    public void NodeSiteAdd(string name, string feDir, string feCmd, int fePort,
                            string? beDir, string? beCmd, int bePort, string apiPath)
    {
        NeedInit();
        if (string.IsNullOrWhiteSpace(feDir) || string.IsNullOrWhiteSpace(feCmd) || fePort <= 0)
            throw new BhException("frontend dir, cmd and port are required");
        NodeProc? backend = null;
        if (!string.IsNullOrWhiteSpace(beDir))
        {
            if (string.IsNullOrWhiteSpace(beCmd) || bePort <= 0) throw new BhException("the backend needs a folder, a command and a port");
            if (bePort == fePort) throw new BhException("frontend and backend need different ports");
            backend = new NodeProc { Dir = beDir, Cmd = beCmd, Port = bePort };
        }
        var api = string.Join("|", NodeSite.ParseApiPaths(apiPath));
        var app = new NodeSiteConfig
        {
            Name = name, ApiPath = api.Length > 0 ? api : "api",
            Frontend = new NodeProc { Dir = feDir, Cmd = feCmd, Port = fePort }, Backend = backend,
        };
        var domain = SaveApp(name, "node", JsonSerializer.Serialize(app), NodeSite.SettingsFile(name), () => NodeSite.Stop(name), () => NodeSite.Save(app), fePort, bePort);
        Hdr($"Node-app '{name}' saved");
        Info($"url    : http://{domain}");
        Info($"frontend: {feCmd}  (dir {feDir}, :{fePort})");
        if (backend is not null) Info($"backend : {beCmd}  (dir {beDir}, :{bePort})  · {api} → backend");
        NodeSiteStart(name);
    }

    /// <summary>The common part of adding or changing a Node or Python app: stop the old one, save the settings and the
    /// site file, load it and map the name. When nginx refuses the new site the old settings are back.</summary>
    private string SaveApp(string name, string kind, string app, string settings, Action stop, Action save, params int[] ports)
    {
        if (!Regex.IsMatch(name, @"\A[a-z0-9][a-z0-9-]*\z")) throw new BhException($"invalid name '{name}'");
        if (ports.Any(p => p > 65535)) throw new BhException("a port is a number up to 65535");
        if (Done(NewEngine.Files("site", "app", name, kind, app))) return SiteFiles.Load(name)?.Domain ?? throw new BhException($"no such site: {name}");
        var cfg = Config.Load();
        var before = SiteFiles.Load(name);
        if (before is not null && !File.Exists(settings)) throw new BhException($"there is already a site named '{name}'");
        var domain = before?.Domain ?? $"{name}.{cfg.Tld}";
        RequireFree(domain, name);
        if (kind == "node" ? PySite.Load(name) is not null : NodeSite.Load(name) is not null) throw new BhException($"'{name}' is already the name of another app");

        stop();
        var old = File.Exists(settings) ? File.ReadAllText(settings) : null;
        try
        {
            save();
            WriteSites(new[] { new Vhost(name, kind, domain, before?.Aliases ?? Array.Empty<string>(), "", "-", ports[0], before?.Enabled ?? true) }, cfg);
        }
        catch { _ = new FileChange(new Dictionary<string, string?> { [settings] = old }); throw; }
        Ok($"{kind}-app vhost: {SiteFiles.Find(name)}");
        LoadOrStart(cfg);
        EnsureHosts(domain);
        return domain;
    }

    public void NodeSiteStart(string name)   { NeedInit(); var (ok, msg) = NodeSite.Start(name); if (ok) Ok(msg); else throw new BhException(msg); }
    public void NodeSiteStop(string name)    { NeedInit(); if (NodeSite.Load(name) is null) throw new BhException($"no node-app '{name}'"); NodeSite.Stop(name); Ok($"node-app {name} stopped"); }
    public void NodeSiteRestart(string name) { NodeSiteStop(name); System.Threading.Thread.Sleep(400); NodeSiteStart(name); }

    /// <summary>`npm install` in a node-app's frontend ("frontend") or backend ("backend") dir.</summary>
    public (bool ok, string output) NodeSiteNpm(string name, string which)
    {
        NeedInit();
        which = NodeSite.Part(which);
        var (ok, output) = NodeSite.Npm(name, which);
        if (ok) Ok($"npm install ({which}) complete for {name}");
        return (ok, output);
    }

    // Accessors the GUI uses for the logs viewer / .env editor / edit-config sheets.
    public string  NodeSiteLog(string name, string which)     { NeedInit(); return NodeSite.LogTail(name, which); }
    public string  NodeSiteEnvPath(string name, string which) { NeedInit(); return NodeSite.EnvPath(name, which); }
    public string  NodeSiteDir(string name, string which)     { NeedInit(); return NodeSite.ProcDir(name, which); }
    public NodeSiteConfig? NodeSiteConfig(string name)        { NeedInit(); return NodeSite.Load(name); }

    /// <summary>Change a node-app's commands/ports/api-path, re-render the vhost, and restart it.</summary>
    public void NodeSiteEdit(string name, string feCmd, int fePort, string? beCmd, int bePort, string apiPath)
    {
        NeedInit();
        var nc = NodeSite.Load(name) ?? throw new BhException($"no node-app '{name}'");
        NodeSiteAdd(name, nc.Frontend.Dir,
            string.IsNullOrWhiteSpace(feCmd) ? nc.Frontend.Cmd : feCmd, fePort > 0 ? fePort : nc.Frontend.Port,
            nc.Backend?.Dir, string.IsNullOrWhiteSpace(beCmd) ? nc.Backend?.Cmd : beCmd, bePort > 0 ? bePort : nc.Backend?.Port ?? 0,
            string.IsNullOrWhiteSpace(apiPath) ? nc.ApiPath : apiPath);
    }

    public void NodeSiteRemove(string name)
    {
        NeedInit();
        if (NodeSite.Load(name) is null) throw new BhException($"no node-app '{name}'");
        if (Done(NewEngine.Files("site", "remove", name, "", ""))) return;
        NodeSite.Stop(name);
        NodeSite.Delete(name);
        if (SiteFiles.Load(name) is { } site) RemoveSiteFiles(site, Config.Load());
        Ok($"removed node-app {name}");
    }

    public void NodeSiteList()
    {
        NeedInit();
        Hdr("Node-app sites");
        var any = false;
        foreach (var n in NodeSite.List())
        {
            var c = NodeSite.Load(n);
            Ok($"{n,-16} {(NodeSite.Running(n) ? "running" : "stopped"),-8} fe:{c?.Frontend.Port}{(c?.Backend is not null ? $" be:{c.Backend.Port}" : "")}");
            any = true;
        }
        if (!any) Info("none — bhserve nodesite add <name> --fe-dir … --fe-cmd … --fe-port …");
    }

    // ── Python-app sites (one supervised process behind an nginx reverse proxy) ──
    /// <summary>Adding an existing app is an edit, as with Node apps.</summary>
    public void PySiteAdd(string name, string dir, string cmd, int port, bool venv)
    {
        NeedInit();
        if (string.IsNullOrWhiteSpace(dir) || port <= 0) throw new BhException("a project folder and a port are required");
        if (!Directory.Exists(dir)) throw new BhException($"folder not found: {dir}");
        var pc = new PySiteConfig
        {
            Name = name, Dir = dir, Port = port, Venv = venv,
            Cmd = string.IsNullOrWhiteSpace(cmd) ? "python app.py" : cmd,
            PyVer = Tools.PythonVersion() ?? "",
        };
        var isNew = PySite.Load(name) is null;
        var domain = SaveApp(name, "python", JsonSerializer.Serialize(pc), PySite.SettingsFile(name), () => PySite.Stop(name), () => PySite.Save(pc), port);
        if (isNew && Tools.MkcertExe() is not null)
            try { Secure(domain); } catch (BhException e) { Warn($"HTTPS is not on: {e.Message} (the app works over http)"); }

        if (venv)
        {
            Hdr("Creating virtualenv (.venv)");
            var (vok, vout) = PySite.MakeVenv(dir);
            if (!vok) throw new BhException("the app is saved, but its virtualenv could not be made: " + vout);
            Ok("virtualenv ready (.venv) — run 'pip install' from the row menu for requirements.txt");
        }
        Hdr($"Python-app '{name}' saved");
        Info($"url : {(File.Exists(CertFiles(domain)[0]) ? "https" : "http")}://{domain}");
        Info($"run : {pc.Cmd}  (dir {dir}, :{port})");
        Info("tip : the PORT env var is set for your app — read os.environ['PORT'] in code, or use %PORT% in the command (e.g. \"gunicorn app:app -b 127.0.0.1:%PORT%\").");
        PySiteStart(name);
    }

    public void PySiteStart(string name)   { NeedInit(); var (ok, msg) = PySite.Start(name); if (ok) Ok(msg); else throw new BhException(msg); }
    public void PySiteStop(string name)    { NeedInit(); if (PySite.Load(name) is null) throw new BhException($"no python-app '{name}'"); PySite.Stop(name); Ok($"python-app {name} stopped"); }
    public void PySiteRestart(string name) { PySiteStop(name); System.Threading.Thread.Sleep(400); PySiteStart(name); }

    public (bool ok, string output) PySitePip(string name)
    {
        NeedInit();
        var (ok, output) = PySite.Pip(name);
        if (ok) Ok($"pip install complete for {name}");
        return (ok, output);
    }

    public string PySiteLog(string name)     { NeedInit(); return PySite.LogTail(name); }
    public string PySiteEnvPath(string name) { NeedInit(); return PySite.EnvPath(name); }
    public string PySiteDir(string name)     { NeedInit(); return PySite.DirOf(name); }
    public PySiteConfig? PySiteConfig(string name) { NeedInit(); return PySite.Load(name); }

    public void PySiteEdit(string name, string cmd, int port, bool? venv)
    {
        NeedInit();
        var pc = PySite.Load(name) ?? throw new BhException($"no python-app '{name}'");
        PySiteAdd(name, pc.Dir, string.IsNullOrWhiteSpace(cmd) ? pc.Cmd : cmd, port > 0 ? port : pc.Port, venv ?? pc.Venv);
    }

    public void PySiteRemove(string name)
    {
        NeedInit();
        if (PySite.Load(name) is null) throw new BhException($"no python-app '{name}'");
        if (Done(NewEngine.Files("site", "remove", name, "", ""))) return;
        PySite.Stop(name);
        PySite.Delete(name);
        if (SiteFiles.Load(name) is { } site) RemoveSiteFiles(site, Config.Load());
        Ok($"removed python-app {name}");
    }

    public void PySiteList()
    {
        NeedInit();
        Hdr("Python-app sites");
        var any = false;
        foreach (var n in PySite.List())
        {
            var c = PySite.Load(n);
            Ok($"{n,-16} {(PySite.Running(n) ? "running" : "stopped"),-8} :{c?.Port}  {c?.Cmd}");
            any = true;
        }
        if (!any) Info("none — bhserve pysite add <name> --dir … --port … [--cmd …] [--venv yes]");
    }

    /// <summary>Cloudflare quick tunnel — share a local site on a public https URL (no account).</summary>
    public void Tunnel(string sub, params string[] args)
    {
        NeedInit();
        var name = args.Length > 0 ? args[0] : "";
        switch (sub)
        {
            case "install":
                if (Tools.CloudflaredExe() is not null) { Ok("cloudflared already installed"); return; }
                Hdr("Installing cloudflared");
                Ok($"cloudflared installed: {Downloader.InstallCloudflared().GetAwaiter().GetResult()}");
                break;
            case "start":
            {
                if (name == "") throw new BhException("usage: bhserve tunnel start <site>");
                var site = SiteOf(name);
                if (!site.Enabled) throw new BhException($"'{name}' is disabled — enable it first");
                if (!Nginx.Running()) throw new BhException("nginx not running — start it first (bhserve start nginx)");
                // First share auto-installs cloudflared — the user never has to run a command.
                if (Tools.CloudflaredExe() is null)
                {
                    Hdr("Setting up public sharing (one-time cloudflared download)");
                    Ok($"cloudflared installed: {Downloader.InstallCloudflared().GetAwaiter().GetResult()}");
                }
                var cfg = Config.Load();
                var domain = site.Domain;
                var origin = File.ReadAllText(SiteFiles.Find(name)!).Contains($"listen 127.0.0.1:{cfg.HttpsPort} ssl")
                    ? $"https://127.0.0.1:{cfg.HttpsPort}" : $"http://127.0.0.1:{cfg.HttpPort}";
                Hdr($"Cloudflare tunnel → {domain}");
                var (ok, msg) = BHServe.Core.Tunnel.Start(name, domain, origin);
                if (!ok) throw new BhException(msg);
                Ok($"public URL: {msg}"); Info($"origin: {origin} (Host: {domain})");
                break;
            }
            case "stop":
                if (name == "") throw new BhException("usage: bhserve tunnel stop <site>");
                BHServe.Core.Tunnel.Stop(name); Ok($"tunnel stopped ({name})");
                break;
            case "url":
                if (name == "") throw new BhException("usage: bhserve tunnel url <site>");
                Out(BHServe.Core.Tunnel.Url(name) ?? "(no tunnel)");
                break;
            case "" or "list" or "status":
                Hdr("Tunnels");
                var any = false;
                foreach (var (n, u) in BHServe.Core.Tunnel.List()) { Ok($"{n,-16} {u}"); any = true; }
                if (!any) Info("none running — bhserve tunnel start <site>");
                break;
            default: throw new BhException("usage: bhserve tunnel {install|start <site>|stop <site>|url <site>|list}");
        }
    }

    /// <summary>Download phpMyAdmin and serve it at phpmyadmin.&lt;tld&gt; (connects to BHServe's MySQL).</summary>
    public void PhpMyAdmin()
    {
        NeedInit();
        var cfg = Config.Load();
        var root = Path.Combine(cfg.SitesRoot, "phpmyadmin");
        if (!File.Exists(Path.Combine(root, "index.php")))
        {
            Hdr("Downloading phpMyAdmin (latest, all-languages)");
            Downloader.InstallPhpMyAdmin(root).GetAwaiter().GetResult();
            Ok($"phpMyAdmin: {root}");
        }
        if (!DbServer.Running()) Warn("database not running — start it so phpMyAdmin can log in: bhserve start mariadb");
        SiteAdd("phpmyadmin", root: root, type: "others");
    }

    /// <summary>Download Adminer (single-file DB UI) and serve it at adminer.&lt;tld&gt;.</summary>
    public void Adminer()
    {
        NeedInit();
        var cfg = Config.Load();
        var root = Path.Combine(cfg.SitesRoot, "adminer");
        Directory.CreateDirectory(root);
        if (!AdminerLogin.Present(root))
        {
            if (File.Exists(Path.Combine(root, "index.php"))) throw new BhException($"{root} holds your own files — nothing was changed");
            Hdr("Downloading Adminer");
            Downloader.InstallAdminer(Path.Combine(root, "adminer.php")).GetAwaiter().GetResult();
            Ok($"adminer: {root}");
        }
        AdminerLogin.Write(root);
        SiteAdd("adminer", root: root, type: "others", server: "nginx");
        if (Tools.MongodExe() is not null) MongoSetup(cfg);
    }

    /// <summary>pma / adminer: install (HTTPS when mkcert is there) or uninstall.</summary>
    public void ToolCommand(string tool, string? verb)
    {
        if (verb is null or "" or "install" or "update")
        {
            NeedInit();
            RequireOurTool(tool, Path.GetFullPath(Path.Combine(Config.Load().SitesRoot, tool)));
            if (verb == "update") ToolRefresh(tool);
            if (Tools.MkcertExe() is not null) ToolSet(tool, true);
            else if (tool == "adminer") Adminer(); else PhpMyAdmin();
        }
        else if (verb is "uninstall" or "rm") ToolUninstall(tool);
        else throw new BhException($"usage: bhserve {tool} [install|update|uninstall]");
    }

    /// <summary>Adminer from before 2.0.1 refused every login without a password, BHServe's default.</summary>
    private void HealAdminerLogin(Config cfg)
    {
        try
        {
            var root = Path.GetFullPath(Path.Combine(cfg.SitesRoot, "adminer"));
            if (SiteFiles.Find("adminer") is null || !AdminerLogin.Present(root)) return;
            RequireOurTool("adminer", root);
            AdminerLogin.Write(root);
        }
        catch (Exception e) { Warn($"adminer login: {e.Message}"); }
    }

    private void RequireOurTool(string tool, string ours)
    {
        if (SiteFiles.Load(tool) is { } site && !(site.Root.Length > 0 && string.Equals(Path.GetFullPath(site.Root), ours, StringComparison.OrdinalIgnoreCase)))
            throw new BhException($"the site '{tool}' is your own — change it under Sites");
    }

    /// <summary>"Update / reinstall": always a fresh copy of the newest version. The copy in use is replaced
    /// only after the download worked.</summary>
    private void ToolRefresh(string tool)
    {
        NeedInit();
        var root = Path.GetFullPath(Path.Combine(Config.Load().SitesRoot, tool));
        RequireOurTool(tool, root);
        Hdr($"Downloading {tool} (latest)");
        if (tool == "phpmyadmin")
        {
            Downloader.InstallPhpMyAdmin(root).GetAwaiter().GetResult();
        }
        else
        {
            Directory.CreateDirectory(root);
            if (File.Exists(Path.Combine(root, "index.php")) && !AdminerLogin.Present(root))
                throw new BhException($"{root} holds your own files — nothing was changed");
            var fresh = Path.Combine(root, "adminer.php.new");
            try
            {
                Downloader.InstallAdminer(fresh).GetAwaiter().GetResult();
                if (!File.ReadAllText(fresh).Contains("adminer.org")) throw new BhException("the Adminer download is not valid — nothing was changed");
                AdminerLogin.Write(root);   // an older layout first gives up its index.php
                try { File.Delete(Path.Combine(root, "mongo.php")); } catch { }   // its version must match
                File.Move(fresh, Path.Combine(root, "adminer.php"), true);
            }
            finally { try { File.Delete(fresh); } catch { } }
        }
        Ok($"{tool} is up to date");
    }

    /// <summary>Remove phpMyAdmin / Adminer: the site plus the files we downloaded. Databases are never
    /// touched, and the folder is deleted only when it holds our download, not a project of the user's.</summary>
    private void ToolUninstall(string tool)
    {
        NeedInit();
        var ours = Path.GetFullPath(Path.Combine(Config.Load().SitesRoot, tool));
        RequireOurTool(tool, ours);
        if (SiteFiles.Find(tool) is not null) ToolSet(tool, false);
        if (tool == "phpmyadmin")
        {
            if (Directory.Exists(ours) && File.Exists(Path.Combine(ours, "config.sample.inc.php")) && PlanFor(tool, ours).Path.Length > 0) SitePlanner.DeleteFolder(ours);
        }
        else if (AdminerLogin.Present(ours))
        {
            foreach (var f in new[] { "index.php", "adminer.php", "bhserve-login.php", "mongo.php" }) File.Delete(Path.Combine(ours, f));
            if (!Directory.EnumerateFileSystemEntries(ours).Any()) Directory.Delete(ours);
        }
        if (Directory.Exists(ours)) Warn($"left your other files in {ours}");
        Ok($"{tool} uninstalled (your databases are untouched)");
    }

    /// <summary>Install + run Mailpit and front its web UI at mailpit.&lt;tld&gt;.</summary>
    public void Mailpit()
    {
        NeedInit();
        var cfg = Config.Load();
        if (Tools.MailpitExe() is null)
        {
            Hdr("Installing Mailpit");
            Downloader.InstallMailpit().GetAwaiter().GetResult();
            Ok("mailpit installed");
        }
        if (BHServe.Core.MailpitServer.Start())
            Ok($"mailpit running — SMTP :{BHServe.Core.MailpitServer.SmtpPort}, UI :{BHServe.Core.MailpitServer.UiPort}");
        else throw new BhException("mailpit is not installed");

        var domain = $"mailpit.{cfg.Tld}";
        if (Done(NewEngine.Files("site", "proxy", "mailpit", BHServe.Core.MailpitServer.UiPort.ToString()))) { MailpitReady(domain); return; }
        var before = SiteFiles.Load("mailpit");
        if (before is { Kind: not "proxy" }) throw new BhException("the site 'mailpit' is your own — change it under Sites");
        WriteSites(new[] { new Vhost("mailpit", "proxy", domain, before?.Aliases ?? Array.Empty<string>(), "", "-", BHServe.Core.MailpitServer.UiPort, true) }, cfg);
        Ok($"site vhost: mailpit.conf (proxy → :{BHServe.Core.MailpitServer.UiPort})");
        LoadOrStart(cfg);
        EnsureHosts(domain);
        MailpitReady(domain);
    }

    private void MailpitReady(string domain)
    {
        Hdr("Mailpit ready");
        Info($"url    : http://{domain}   (or http://127.0.0.1:{BHServe.Core.MailpitServer.UiPort})");
        Info($"SMTP   : 127.0.0.1:{BHServe.Core.MailpitServer.SmtpPort}  — point php sendmail/SMTP here");
    }

    /// <summary>The built-in web tools — served like sites but listed separately (not user sites).</summary>
    public static readonly string[] ToolNames = { "phpmyadmin", "adminer", "mailpit" };
    public static bool IsTool(string name) => ToolNames.Contains(name, StringComparer.OrdinalIgnoreCase);

    /// <summary>Enable (install + serve over HTTPS) or disable a built-in web tool.</summary>
    public void ToolSet(string tool, bool on)
    {
        NeedInit();
        tool = (tool ?? "").ToLowerInvariant();
        if (!IsTool(tool)) throw new BhException($"unknown tool '{tool}'");
        var cfg = Config.Load();
        var domain = $"{tool}.{cfg.Tld}";
        if (on)
        {
            switch (tool)
            {
                case "phpmyadmin": PhpMyAdmin(); break;
                case "adminer":    Adminer();    break;
                case "mailpit":    Mailpit();    break;
            }
            // Tools default to HTTPS (mkcert). If that can't be set up, the http vhost still works.
            try { Secure(domain); } catch (Exception ex) { Warn($"https not enabled for {tool}: {ex.Message} (served over http)"); }
        }
        else
        {
            if (tool == "mailpit" && MailpitServer.Running()) { MailpitServer.Stop(); Ok("mailpit stopped"); }
            if (SiteFiles.Find(tool) is not null) SiteRemove(tool);   // unmap the vhost/hosts; keep the downloaded files for a fast re-enable
        }
    }
}

/// <summary>A clean, user-facing error (the CLI prints the message; no stack trace).</summary>
public sealed class BhException(string message) : Exception(message);
