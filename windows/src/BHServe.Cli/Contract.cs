using System.Net.Sockets;
using System.Text.Json;
using System.Text.Json.Nodes;
using BHServe.Core;

namespace BHServe.Cli;

/// <summary>
/// The bash engine's GUI contract, spoken by the Windows CLI so the cross-platform (Tauri) app can
/// drive Windows exactly like macOS/Linux: <c>api</c> prints the same JSON snapshot (camelCase keys,
/// php keys as <c>php@X</c>, a <c>config</c> block), and the verbs the app sends with bash-style
/// arguments (<c>db … --engine</c>, <c>--json</c> lists, <c>loginitem</c>) are mapped onto BHServe.Core.
/// Data and behaviour stay in Core; this file only translates.
/// </summary>
internal static class Contract
{
    private static readonly string[] ToolSites = { "phpmyadmin", "adminer", "mailpit" };

    // ── api ─────────────────────────────────────────────────────────────────────────
    public static string Api(Engine engine)
    {
        var cfg = Config.Load();
        var snap = engine.Api();

        var services = new JsonArray();
        foreach (var s in snap.Services)
        {
            if (s.Key == "php") continue;   // the unnumbered alias duplicates the default version
            services.Add(new JsonObject
            {
                ["key"] = s.Key,
                ["formula"] = s.Key,
                ["role"] = Role(s.Role),
                ["installed"] = s.Installed,
                ["running"] = s.Running,
                ["enabled"] = s.AutoStart,
                ["version"] = s.Version,
            });
        }

        // Port probes for app sites run in parallel: a closed localhost port can take the full
        // timeout on Windows, and one api call may cover many sites.
        var sites = snap.Sites.Select(st => Task.Run(() => SiteJson(st))).ToArray();
        Task.WaitAll(sites);

        var cfgJson = new JsonObject
        {
            ["tld"] = cfg.Tld,
            ["http_port"] = cfg.HttpPort,
            ["https_port"] = cfg.HttpsPort,
            ["default_php"] = Services.PhpKey(cfg.DefaultPhp, cfg),
            ["default_web"] = cfg.DefaultWeb,
            ["brew_prefix"] = "",
            ["sites_root"] = cfg.SitesRoot,
            // "start services when BHServe launches": on Windows that setting has always been
            // start_services_on_launch (the WinUI app's toggle); `autostart` was never read there.
            ["autostart"] = cfg.StartServicesOnLaunch,
        };
        var root = new JsonObject
        {
            ["config"] = cfgJson,
            ["services"] = services,
            ["sites"] = new JsonArray(sites.Select(t => (JsonNode)t.Result).ToArray()),
            ["helper"] = true,      // no privileged helper on Windows: the engine asks UAC itself
            ["brew"] = true,        // no Homebrew on Windows: never "missing"
            ["cloudflared"] = Tools.CloudflaredExe() is not null,
            ["loginitem"] = LoginItem.Enabled(),
            ["dbfast"] = false,
            ["dbfastSupported"] = false,
        };
        return root.ToJsonString();
    }

    private static string Role(ServiceRole r) => r switch
    {
        ServiceRole.Tool => "tls",   // mkcert is the only Tool, and the GUI groups it as tls
        _ => r.ToString().ToLowerInvariant(),
    };

    private static JsonObject SiteJson(Site st)
    {
        var o = new JsonObject
        {
            ["name"] = st.Name,
            ["domain"] = st.Domain,
            ["aliases"] = new JsonArray(st.Aliases.Select(a => (JsonNode)JsonValue.Create(a)!).ToArray()),
            ["php"] = st.Php.Length > 0 ? (st.Php.StartsWith("php@") ? st.Php : "php@" + st.Php) : "-",
            ["root"] = st.Root,
            ["secure"] = st.Secure,
            ["enabled"] = st.Enabled,
            ["server"] = st.Server,
            ["tunnel"] = SafeTunnelUrl(st.Name),
            ["tool"] = ToolSites.Contains(st.Name),
        };
        if (ToolSites.Contains(st.Name)) o["version"] = Downloader.ToolVersion(st.Name, st.Root);
        if (NodeSite.Load(st.Name) is { } n)
        {
            o["php"] = "-"; o["root"] = ""; o["server"] = "node";
            o["node"] = true;
            o["feRunning"] = NodeSite.PartRunning(st.Name, "frontend") && PortOpen(n.Frontend.Port);
            o["beRunning"] = n.Backend is { } b0 && NodeSite.PartRunning(st.Name, "backend") && PortOpen(b0.Port);
            o["fePort"] = n.Frontend.Port > 0 ? n.Frontend.Port.ToString() : "";
            o["bePort"] = n.Backend is { Port: > 0 } b1 ? b1.Port.ToString() : "";
            o["feDir"] = n.Frontend.Dir;
            o["beDir"] = n.Backend?.Dir ?? "";
            o["feCmd"] = n.Frontend.Cmd;
            o["beCmd"] = n.Backend?.Cmd ?? "";
            o["apiPaths"] = n.ApiPaths;
        }
        else if (PySite.Load(st.Name) is { } p)
        {
            o["php"] = "-"; o["root"] = ""; o["server"] = "python";
            o["python"] = true;
            o["pyRunning"] = PySite.Running(st.Name) && PortOpen(p.Port);
            o["pyPort"] = p.Port > 0 ? p.Port.ToString() : "";
            o["pyDir"] = p.Dir;
            o["pyCmd"] = p.Cmd;
            o["pyVenv"] = p.Venv ? "yes" : "no";
            o["pyVer"] = p.PyVer;
        }
        else if (ToolSites.Contains(st.Name))
        {
            o["php"] = "-"; o["root"] = "";
            if (st.Name == "mailpit") o["server"] = "proxy";
        }
        return o;
    }

    private static string SafeTunnelUrl(string name)
    {
        try { return Tunnel.Running(name) ? Tunnel.Url(name) ?? "" : ""; } catch { return ""; }
    }

    private static bool PortOpen(int port)
    {
        if (port is <= 0 or > 65535) return false;
        try { using var c = new TcpClient(); return c.ConnectAsync("127.0.0.1", port).Wait(400) && c.Connected; }
        catch { return false; }
    }

    /// <summary><c>config set autostart true|false</c> from the GUI = the Windows launch setting.</summary>
    public static void ConfigAutostart(string val)
    {
        if (val is not ("true" or "false")) throw new BhException("autostart must be true|false");
        var cfg = Config.Load();
        cfg.StartServicesOnLaunch = val == "true";
        cfg.Autostart = cfg.StartServicesOnLaunch;
        cfg.Save();
        Console.WriteLine($"  ✓ start services when BHServe launches: {(cfg.StartServicesOnLaunch ? "on" : "off")}");
    }

    // ── site plan (what `site rm --purge` would delete) ──────────────────────────────
    public static void SitePlan(Engine engine, string name, bool json)
    {
        if (name.Length == 0) throw new BhException("usage: bhserve site plan <name> [--json]");
        var p = engine.SitePlan(name);
        if (!json)
        {
            Console.WriteLine($"  files    : {(p.Path.Length > 0 ? p.Path : "stay — " + p.PathReason)}");
            Console.WriteLine($"  database : {(p.Database.Length > 0 ? p.Database : "stays — " + p.DbReason)}");
            return;
        }
        Console.WriteLine(PlanJson(p));
    }

    public static string PlanJson(BHServe.Core.SitePlan p) => new JsonObject
    {
        ["name"] = p.Name,
        ["files"] = new JsonObject { ["path"] = p.Path, ["delete"] = p.Path.Length > 0, ["kind"] = p.Kind, ["reason"] = p.PathReason },
        // BHServe on Windows never makes a database user for a site.
        ["database"] = new JsonObject { ["name"] = p.Database, ["engine"] = "mysql", ["delete"] = p.Database.Length > 0, ["user"] = false, ["reason"] = p.DbReason },
    }.ToJsonString();

    /// <summary>The older --api takes one path ("/api"). Git Bash turns that into C:/Program Files/Git/api.</summary>
    public static string OldApi(string v) => v.Contains(':') || v.Contains(' ') ? "api" : v;

    // ── db (bash syntax: db <sub> [name] [--engine mysql|pg] [--json] [--password PW]) ──────────
    public static void Db(Engine engine, string[] a)
    {
        var sub = a.Length > 0 && a[0].Length > 0 ? a[0] : "list";
        string eng = "mysql", name = "";
        string? pw = null;
        bool json = false;
        var positional = new List<string>();
        for (var i = 1; i < a.Length; i++)
        {
            switch (a[i])
            {
                case "--engine" when i + 1 < a.Length: eng = a[++i]; break;
                case "--password" when i + 1 < a.Length: pw = a[++i]; break;
                case "--json": json = true; break;
                default: positional.Add(a[i]); break;
            }
        }
        if (positional.Count > 0) name = positional[0];
        if (pw is null && positional.Count > 1) pw = positional[1];   // the older `db create <name> <pw>` form
        pw ??= Environment.GetEnvironmentVariable("BHSERVE_DB_PASSWORD") ?? "";
        var pg = eng is "pg" or "postgres" or "postgresql";
        var mongo = eng is "mongodb" or "mongo";
        if (!pg && !mongo && eng is not ("mysql" or "mariadb")) throw new BhException($"unknown database engine: {eng}");
        // The new engine does all that has moved (see NewEngine); without it the code below is used.
        if (sub == "root-status" || sub == "list" && json)
        {
            if (NewEngine.Db("", sub) is { Ok: true } answer) { Console.Write(answer.Text); return; }
        }
        else if (sub is "create" or "drop" or "passwd" && name != "") { if (engine.NewDb(pw, sub, name, eng)) return; }
        else if (sub == "root-passwd" && engine.NewDb(pw, sub)) return;

        switch (sub)
        {
            case "list" when json:
            {
                var arr = new JsonArray();
                // (another program's MySQL may answer on the port while BHServe has none and so no client)
                if (DbServer.Running() && (Tools.MysqlInstalled || Tools.MariadbInstalled))
                    foreach (var d in Database.List())
                        arr.Add(new JsonObject { ["name"] = d, ["engine"] = "mysql", ["hasUser"] = SafeHasUser(d), ["user"] = d });
                if (PgServer.Running() && Tools.PsqlExe() is not null)
                    foreach (var d in PgDatabase.List())
                        arr.Add(new JsonObject { ["name"] = d, ["engine"] = "pg", ["hasUser"] = false, ["user"] = "" });
                foreach (var (d, u) in MongoDatabase.List())
                    arr.Add(new JsonObject { ["name"] = d, ["engine"] = "mongodb", ["hasUser"] = u, ["user"] = u ? d : "" });
                Console.WriteLine(arr.ToJsonString());
                break;
            }
            case "list":
                engine.Db("list"); if (PgServer.Running()) engine.Pg("list");
                foreach (var (d, _) in MongoDatabase.List()) Console.WriteLine($"  ✓ {d} (MongoDB)");
                break;
            case "create" or "drop" or "passwd" when mongo && name == "":
                throw new BhException($"usage: bhserve db {sub} <name> --engine mongodb");
            case "create" when mongo:
                MongoDatabase.Create(name, pw);
                Console.WriteLine($"  ✓ created MongoDB database '{name}'" + (pw.Length > 0 ? $" (user: {name}, authSource={name})" : ""));
                break;
            case "drop" when mongo:
                MongoDatabase.Drop(name); Console.WriteLine($"  ✓ dropped MongoDB database '{name}' (and its users)");
                break;
            case "passwd" when mongo:
                if (pw.Length == 0) throw new BhException("no password given");
                MongoDatabase.SetPassword(name, pw); Console.WriteLine($"  ✓ password set for MongoDB user '{name}' (authSource={name})");
                break;
            case "create":
                if (pg)
                {
                    if (pw.Length > 0) throw new BhException("a database user with a password is not supported for PostgreSQL on Windows yet");
                    engine.Pg("create", name);
                }
                else
                {
                    // Core's own `db create` prints the password back; the GUI shows command output, so
                    // create through Core directly and report without it.
                    if (name == "") throw new BhException("usage: bhserve db create <name> [--engine mysql|pg]");
                    Database.Create(name, pw);
                    Console.WriteLine(pw.Length > 0
                        ? $"  ✓ database '{name}' ready (user: {name}, password as entered · 127.0.0.1:{DbServer.Port})"
                        : $"  ✓ database '{name}' ready (root · 127.0.0.1:{DbServer.Port})");
                }
                break;
            case "drop":
                if (pg) engine.Pg("drop", name); else engine.Db("drop", name);
                break;
            case "passwd":
                if (pg) throw new BhException("setting a PostgreSQL user password is not supported on Windows yet");
                if (pw.Length == 0) throw new BhException("usage: bhserve db passwd <name> --password PW");
                engine.Db("passwd", name, pw);
                break;
            case "root-status":
                Console.WriteLine(!DbServer.Running() ? "unavailable" : Database.HasRootPassword ? "set" : "blank");
                break;
            case "root-passwd":
                if (pw.Contains('\n') || pw.Contains('\r')) throw new BhException("the root password must not contain a line break");
                engine.Db("rootpw", pw);
                break;
            case "fast":
                if (name is "" or "status") { Console.WriteLine("off"); break; }
                throw new BhException("the fast dev database setting is not available on Windows");
            default:
                throw new BhException("usage: bhserve db {list|create|drop|passwd|root-status|root-passwd|fast} [name] [--engine mysql|pg|mongodb] [--password PW]");
        }
    }

    private static bool SafeHasUser(string d)
    {
        try { return Database.HasUser(d); } catch { return false; }
    }

    // ── node list --json ────────────────────────────────────────────────────────────
    public static void NodeListJson(Engine engine)
    {
        var arr = new JsonArray();
        foreach (var (version, isDefault) in engine.NodeVersions())
        {
            var v = version.StartsWith('v') ? version : "v" + version;
            arr.Add(new JsonObject { ["version"] = v, ["default"] = isDefault });
        }
        Console.WriteLine(arr.ToJsonString());
    }

    // ── logs --list (bash prints a JSON array of file names) ────────────────────────
    public static void LogsList()
    {
        var names = Directory.Exists(Paths.Logs)
            ? Directory.EnumerateFiles(Paths.Logs, "*.log").Select(Path.GetFileName).OfType<string>().OrderBy(n => n, StringComparer.OrdinalIgnoreCase).ToArray()
            : Array.Empty<string>();
        Console.WriteLine(JsonSerializer.Serialize(names));
    }

    // ── service key aliases: the GUI's keys (macOS/Linux names) → Windows keys ──────
    /// <summary>httpd → apache, postgresql@17 → postgresql. Returns null for services Windows does
    /// not have at all (dnsmasq: Windows resolves *.test through the hosts file).</summary>
    public static string? WindowsKey(string key) => key switch
    {
        "httpd" => "apache",
        "dnsmasq" or "dns" => null,
        _ when key.StartsWith("postgresql@") => "postgresql",
        _ => key,
    };
}

/// <summary>Start at login: the per-user Run key, same value the WinUI app wrote, so an existing
/// user's entry keeps working after the upgrade (the new app keeps the exe name and the --tray flag).</summary>
internal static class LoginItem
{
    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string ValueName = "BHServe";
    private static string GuiExe => Path.Combine(AppContext.BaseDirectory, "BHServe.App.exe");

    public static bool Enabled()
    {
        if (!OperatingSystem.IsWindows()) return false;
        using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKey);
        return k?.GetValue(ValueName) is string;
    }

    public static void Run(string sub)
    {
        if (!OperatingSystem.IsWindows()) throw new BhException("loginitem: Windows only");
        switch (sub)
        {
            case "enable":
            {
                if (!File.Exists(GuiExe)) throw new BhException($"BHServe.App.exe not found next to bhserve.exe ({AppContext.BaseDirectory})");
                using var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunKey);
                k.SetValue(ValueName, $"\"{GuiExe}\" --tray");
                Console.WriteLine("  ✓ BHServe starts at login (tray)");
                break;
            }
            case "disable":
            {
                using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKey, writable: true);
                k?.DeleteValue(ValueName, throwOnMissingValue: false);
                Console.WriteLine("  ✓ start at login off");
                break;
            }
            case "status" or "":
                Console.WriteLine(Enabled() ? "enabled" : "disabled");
                break;
            default: throw new BhException("usage: bhserve loginitem {enable|disable|status}");
        }
    }
}
