using BHServe.Core;

// Transparent CLI over BHServe.Core — the Windows analog of `engine/bhserve`.
// Usage mirrors the mac verbs so muscle memory + docs carry across.

// UTF-8 out: the GUI decodes stdout as UTF-8 (paths with non-ASCII user names would break on an OEM code page).
try { Console.OutputEncoding = new System.Text.UTF8Encoding(false); } catch { }
// Hidden: the administrator half of a hosts change (see Core/Elevation.Hosts): +name adds, -name removes. Every
// name is checked again in Hosts, because this runs with administrator rights.
if (args.Length > 1 && args[0] == "__hosts")
    return args.Skip(1).Select(a => a.Length > 1 && (a[0] == '+' ? Hosts.Add(a[1..]) : a[0] == '-' && Hosts.Remove(a[1..]))).ToList().All(ok => ok) ? 0 : 1;
var engine = new Engine();
var cmd = args.Length > 0 ? args[0] : "status";
var rest = args.Skip(1).ToArray();
// The cross-platform GUI names services the macOS/Linux way (httpd, postgresql@17, dnsmasq).
if (cmd is "install" or "update" or "uninstall" or "start" or "stop" or "restart" or "enable" or "disable" && rest.Length > 0)
{
    var key = BHServe.Cli.Contract.WindowsKey(rest[0]);
    if (key is null) { Console.WriteLine($"  · {rest[0]}: not used on Windows (names resolve through the hosts file)"); return 0; }
    rest[0] = key;
}

try
{
    switch (cmd)
    {
        case "init":      engine.Init(); break;
        case "install":   engine.Install(Arg(rest, 0)); break;
        case "update":    engine.Update(Arg(rest, 0)); break;
        case "uninstall": engine.Uninstall(Arg(rest, 0)); break;
        case "start":     engine.Start(rest.FirstOrDefault() ?? "all"); break;
        case "stop":      engine.Stop(rest.FirstOrDefault() ?? "all"); break;
        case "restart":   engine.Restart(rest.FirstOrDefault() ?? "all"); break;
        case "enable":    engine.Enable(Arg(rest, 0)); break;
        case "disable":   engine.Disable(Arg(rest, 0)); break;
        case "secure":    engine.Secure(Arg(rest, 0)); break;
        case "unsecure":  engine.Unsecure(Arg(rest, 0)); break;
        case "resecure":  engine.Resecure(Arg(rest, 0)); break;
        case "status":    engine.Status(); break;
        case "api":       Console.WriteLine(BHServe.Cli.Contract.Api(engine)); break;
        case "loginitem": BHServe.Cli.LoginItem.Run(Arg(rest, 0)); break;
        // macOS-only verbs (privileged helper, dnsmasq, Homebrew bootstrap): nothing to do on Windows.
        case "helper" or "dns" or "bootstrap":
            Console.WriteLine($"  · {cmd}: not needed on Windows"); break;
        // Hidden: the GUI delegates php-cgi startup here so the worker is a child of THIS plain
        // console (where ionCube loads) instead of the WinUI app (where it silently doesn't).
        case "__spawn-php": PhpCgi.SpawnWorker(Arg(rest, 0)); break;
        // Hidden: DIAGNOSTIC — dump how THIS process resolves paths + whether it can write the heal log,
        // to %TEMP%\bhdiag-<pid>.txt. Lets us compare an app-launched context vs a console-launched one.
        case "__diag":
        {
            var lines = new System.Text.StringBuilder();
            void L(string s) => lines.AppendLine(s);
            try { L($"pid={Environment.ProcessId}"); } catch (Exception e) { L($"pid ERR {e.Message}"); }
            try { L($"cwd={Environment.CurrentDirectory}"); } catch (Exception e) { L($"cwd ERR {e.Message}"); }
            try { L($"LOCALAPPDATA={Environment.GetEnvironmentVariable("LOCALAPPDATA")}"); } catch { }
            try { L($"OutputRedirected={Console.IsOutputRedirected} ErrorRedirected={Console.IsErrorRedirected}"); } catch (Exception e) { L($"redir ERR {e.Message}"); }
            try { L($"Paths.Home={BHServe.Core.Paths.Home}"); } catch (Exception e) { L($"Home ERR {e.GetType().Name} {e.Message}"); }
            try { L($"Paths.Logs={BHServe.Core.Paths.Logs}"); } catch (Exception e) { L($"Logs ERR {e.GetType().Name} {e.Message}"); }
            try { L($"Paths.ConfigJson={BHServe.Core.Paths.ConfigJson} exists={System.IO.File.Exists(BHServe.Core.Paths.ConfigJson)}"); } catch (Exception e) { L($"Config ERR {e.GetType().Name} {e.Message}"); }
            // The exact write the heal log does:
            try
            {
                System.IO.Directory.CreateDirectory(BHServe.Core.Paths.Logs);
                var p = System.IO.Path.Combine(BHServe.Core.Paths.Logs, "php-heal.log");
                using var fs = new System.IO.FileStream(p, System.IO.FileMode.Append, System.IO.FileAccess.Write, System.IO.FileShare.ReadWrite);
                var b = System.Text.Encoding.UTF8.GetBytes($"{DateTime.Now:HH:mm:ss} [{Environment.ProcessId}] __diag test-write OK{Environment.NewLine}");
                fs.Write(b, 0, b.Length);
                L("heal-log write=OK");
            }
            catch (Exception e) { L($"heal-log write=FAIL {e.GetType().Name}: {e.Message}"); }
            try
            {
                var outp = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"bhdiag-{Environment.ProcessId}.txt");
                System.IO.File.WriteAllText(outp, lines.ToString());
            }
            catch { }
            break;
        }
        // Enable/reload the ionCube loader on all active PHP versions (the warm, reliable path — same
        // as the Dashboard "Enable ionCube" button). Prints a per-version summary.
        case "ioncube" when Arg(rest, 0) is "enable" or "reload" or "":
        case "enable-ioncube":
        {
            var (ok, summary) = engine.EnableIonCube();
            if (!ok) throw new BhException(summary);
            Console.WriteLine(summary);
            break;
        }
        // Hidden: single verify-and-heal pass (respawns any php version whose workers lack ionCube).
        case "__heal-php": engine.PhpHealPass(); break;
        // Hidden: the idempotent "localhost → 127.0.0.1" DB-host repair for imported sites (the GUI runs it at launch).
        case "__dbhost-fix": BHServe.Core.SiteDbHostFix.Run(BHServe.Core.Config.Load().SitesRoot); break;

        // Same work the app does when Windows ends the session (see Core/ShutdownGuard):
        // stop the databases cleanly, kill everything else fast. Hidden: it exists so the
        // shutdown path is testable and scriptable, not as everyday UI.
        case "__shutdown-stop": BHServe.Core.ShutdownGuard.StopAllForShutdown(); break;
        // Hidden: the reboot heal LOOP — keep respawning until every php version loads ionCube (or the
        // cap). The App runs this in-process at launch; also runnable manually. Optional arg = cap secs.
        case "__heal-loop": engine.PhpHealUntilHealthy(int.TryParse(Arg(rest, 0), out var hl) ? hl : 1200); break;

        case "site":
            switch (Arg(rest, 0))
            {
                case "add":
                {
                    var name = Arg(rest, 1);
                    var f = Flags(rest.Skip(2));
                    engine.SiteAdd(name,
                        php:    f.GetValueOrDefault("php", ""),
                        root:   f.GetValueOrDefault("root"),
                        server: f.GetValueOrDefault("server", ""),
                        type:   f.GetValueOrDefault("type", "others"),
                        https:  f.GetValueOrDefault("https") switch
                        {
                            null => null, "on" => true, "off" => false,
                            _ => throw new BhException("--https must be on or off"),
                        });
                    break;
                }
                case "rm" or "remove":
                {
                    // Read strictly: a misspelled option must not turn into a wider deletion.
                    var purge = false;
                    string? path = null, db = null;
                    for (var i = 2; i < rest.Length; i++)
                    {
                        if (rest[i] is "--purge" or "--delete-files" or "--all") purge = true;
                        else if (rest[i] is "--expect-path" or "--expect-db" && i + 1 < rest.Length)
                        { if (rest[i] == "--expect-path") path = rest[++i]; else db = rest[++i]; }
                        else throw new BhException($"unknown option '{rest[i]}' — nothing was deleted");
                    }
                    if (!purge && (path is not null || db is not null)) throw new BhException("--expect-path and --expect-db only go with --purge — nothing was deleted");
                    engine.SiteRemove(Arg(rest, 1), purgeFiles: purge, dropDb: purge, expectPath: path, expectDb: db);
                    break;
                }
                case "plan": BHServe.Cli.Contract.SitePlan(engine, Arg(rest, 1), rest.Contains("--json")); break;
                case "php":                engine.SitePhp(Arg(rest, 1), Arg(rest, 2)); break;
                case "server":             engine.SiteServer(Arg(rest, 1), Arg(rest, 2)); break;
                case "subdomain":
                    switch (Arg(rest, 1))
                    {
                        case "list" or "ls" or "":
                            foreach (var a in engine.SiteSubdomains(Arg(rest, 2))) Console.WriteLine(a);
                            break;
                        case "add": engine.SiteSubdomainAdd(Arg(rest, 2), Arg(rest, 3)); break;
                        case "rm" or "remove": engine.SiteSubdomainRemove(Arg(rest, 2), Arg(rest, 3)); break;
                        default: Usage(); return 1;
                    }
                    break;
                case "enable":             engine.SiteEnable(Arg(rest, 1), true); break;
                case "disable":            engine.SiteEnable(Arg(rest, 1), false); break;
                case "root":               engine.SiteRoot(Arg(rest, 1), Arg(rest, 2)); break;
                case "list" or "ls" or "": engine.Status(); break;
                default: Usage(); return 1;
            }
            break;

        case "php":
            switch (Arg(rest, 0))
            {
                // The GUI names versions php@8.4 (the service key); Core wants 8.4.
                case "ini" when Arg(rest, 1) == "path":   Console.WriteLine(engine.PhpIniPath(PhpVer(Arg(rest, 2)))); break;
                case "ini" when Arg(rest, 1) == "reload": engine.PhpIniReload(PhpVer(Arg(rest, 2))); break;
                case "mongodb":                           engine.PhpMongodb(PhpVer(Arg(rest, 1))); break;
                case "ioncube":                           engine.PhpIoncube(PhpVer(Arg(rest, 1))); break;
                case "status" or "":                      engine.PhpStatus(); break;
                default: Usage(); return 1;
            }
            break;

        case "db":      BHServe.Cli.Contract.Db(engine, rest); break;
        case "pg":      engine.Pg(Arg(rest, 0), rest.Skip(1).ToArray()); break;
        case "node" when Arg(rest, 0) is "list" or "ls" && rest.Contains("--json"): BHServe.Cli.Contract.NodeListJson(engine); break;
        case "node":    engine.Node(Arg(rest, 0), rest.Skip(1).ToArray()); break;
        case "nodesite":
            switch (Arg(rest, 0))
            {
                case "add":
                {
                    var f = Flags(rest.Skip(2));
                    engine.NodeSiteAdd(Arg(rest, 1),
                        f.GetValueOrDefault("fe-dir", ""), f.GetValueOrDefault("fe-cmd", ""),
                        int.TryParse(f.GetValueOrDefault("fe-port"), out var fp) ? fp : 0,
                        f.GetValueOrDefault("be-dir"), f.GetValueOrDefault("be-cmd"),
                        int.TryParse(f.GetValueOrDefault("be-port"), out var bp) ? bp : 0,
                        f.GetValueOrDefault("api-paths") ?? BHServe.Cli.Contract.OldApi(f.GetValueOrDefault("api", "api")));
                    break;
                }
                case "start":          engine.NodeSiteStart(Arg(rest, 1)); break;
                case "stop":           engine.NodeSiteStop(Arg(rest, 1)); break;
                case "restart":        engine.NodeSiteRestart(Arg(rest, 1)); break;
                case "rm" or "remove": engine.NodeSiteRemove(Arg(rest, 1)); break;
                case "npm":
                {
                    var which = Arg(rest, 2); if (which.Length == 0) which = "frontend";
                    var (ok, o) = engine.NodeSiteNpm(Arg(rest, 1), which);
                    InstallResult(ok, $"npm install ({which}) failed for {Arg(rest, 1)}", o);
                    break;
                }
                case "list" or "":     engine.NodeSiteList(); break;
                default: Usage(); return 1;
            }
            break;
        case "pysite":
            switch (Arg(rest, 0))
            {
                case "add":
                {
                    var f = Flags(rest.Skip(2));
                    var venv = f.GetValueOrDefault("venv", "yes");
                    engine.PySiteAdd(Arg(rest, 1),
                        f.GetValueOrDefault("dir", ""),
                        f.GetValueOrDefault("cmd", ""),
                        int.TryParse(f.GetValueOrDefault("port"), out var pp) ? pp : 0,
                        venv is not ("no" or "false" or "0"));
                    break;
                }
                case "start":          engine.PySiteStart(Arg(rest, 1)); break;
                case "stop":           engine.PySiteStop(Arg(rest, 1)); break;
                case "restart":        engine.PySiteRestart(Arg(rest, 1)); break;
                case "rm" or "remove": engine.PySiteRemove(Arg(rest, 1)); break;
                case "pip":
                {
                    var (ok, o) = engine.PySitePip(Arg(rest, 1));
                    InstallResult(ok, $"pip install failed for {Arg(rest, 1)}", o);
                    break;
                }
                case "list" or "":     engine.PySiteList(); break;
                default: Usage(); return 1;
            }
            break;
        case "doctor":  engine.Doctor(); break;
        case "logs" when Arg(rest, 0) is "--list" or "list": BHServe.Cli.Contract.LogsList(); break;
        case "logs":    engine.Logs(Arg(rest, 0), int.TryParse(Arg(rest, 1), out var ln) ? ln : 200); break;
        case "config" when Arg(rest, 0) == "set" && Arg(rest, 1) == "autostart":
            BHServe.Cli.Contract.ConfigAutostart(Arg(rest, 2)); break;
        case "config":
            switch (Arg(rest, 0))
            {
                case "set":               engine.ConfigSet(Arg(rest, 1), Arg(rest, 2)); break;
                case "show" or "" or null: engine.ConfigShow(); break;
                default: Usage(); return 1;
            }
            break;
        case "adminer": engine.ToolCommand("adminer", Arg(rest, 0)); break;
        case "pma" or "phpmyadmin": engine.ToolCommand("phpmyadmin", Arg(rest, 0)); break;
        case "mailpit": engine.Mailpit(); break;
        case "tunnel":  engine.Tunnel(Arg(rest, 0), rest.Skip(1).ToArray()); break;

        case "help" or "-h" or "--help": Usage(); break;
        default: Usage(); return 1;
    }
    return 0;
}
catch (BhException ex)
{
    Console.Error.WriteLine($"  ✗ {ex.Message}");
    return 1;
}
catch (NotImplementedException)
{
    Console.Error.WriteLine($"[stub] '{cmd}' not implemented yet — see docs/WINDOWS-PORT.md");
    return 2;
}
catch (Exception ex)
{
    // A full disk, a locked file, a network error: the app shows this message, so no stack trace.
    Console.Error.WriteLine($"  ✗ {(ex is AggregateException a ? a.GetBaseException() : ex).Message}");
    return 1;
}

static string Arg(string[] a, int i) => i < a.Length ? a[i] : "";
// The app shows the error text, so a short reason goes into it; a long output is printed as it is.
static void InstallResult(bool ok, string failed, string output)
{
    output = output.Trim();
    if (!ok && output.Length is > 0 and < 300) throw new BhException($"{failed}: {output}");
    if (output.Length > 0) Console.WriteLine(output);
    if (!ok) throw new BhException(failed);
}
static string PhpVer(string v) => v.StartsWith("php@") ? v["php@".Length..] : v;

// Parse "--php 8.4 --root C:\x" → { php:8.4, root:C:\x }
static Dictionary<string, string> Flags(IEnumerable<string> a)
{
    var d = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
    var arr = a.ToArray();
    for (var i = 0; i < arr.Length; i++)
    {
        if (!arr[i].StartsWith("--")) continue;
        var key = arr[i][2..];
        var val = (i + 1 < arr.Length && !arr[i + 1].StartsWith("--")) ? arr[++i] : "true";
        d[key] = val;
    }
    return d;
}

static void Usage() => Console.WriteLine("""
    BHServe (Windows) — usage:
      bhserve init | doctor | status | api
      bhserve install <nginx|php@8.4|mkcert>
      bhserve install vcredist            Microsoft Visual C++ runtime (PHP needs it)
      bhserve start|stop|restart [svc|all]      (svc: nginx|mariadb|mailpit|php@X)
      bhserve enable|disable <svc>
      bhserve site add <name> [--php 8.4] [--root path] [--server nginx|apache] [--type wordpress|php|laravel|others] [--https on|off]
      bhserve site plan <name> [--json]           what --purge would delete
      bhserve site rm <name> [--purge [--expect-path <path>] [--expect-db <name>]]
      bhserve site php <name> <ver> | site server <name> <nginx|apache>
      bhserve site subdomain {list|add|rm} <site> [label-or-host]
      bhserve secure <domain>
      bhserve db {list|create|drop} [name]
      bhserve node {list|install|use|uninstall} [version]
      bhserve php {ioncube <ver>|status|ini path|reload <ver>}
      bhserve pma | adminer [install|update|uninstall]  (DB UIs)
      bhserve mailpit                            (mail catcher)
      bhserve tunnel {install|start|stop|url|list} [site]
      bhserve logs [--list | <file> [lines]]
      bhserve config {show | set <key> <value>}
    """);
