using System.Diagnostics;
using System.Text.Json;
using System.Text.RegularExpressions;
using BHServe.Cli;
using BHServe.Core;

// Tests of BHServe.Core that need no server and no administrator. Everything happens in a temporary folder with a
// space in its name (Windows user names can have one), never in the real BHServe folder or hosts file.
var tmp = Path.Combine(Path.GetTempPath(), $"bhserve tests {Environment.ProcessId}");
Directory.CreateDirectory(tmp);
tmp = new DirectoryInfo(tmp).FullName; if (tmp.StartsWith("/var/")) tmp = "/private" + tmp;   // macOS: /var is a link
var home = Path.Combine(tmp, "home");
Environment.SetEnvironmentVariable("BHSERVE_HOME", home);
Environment.SetEnvironmentVariable("BHSERVE_SKIP_HOSTS", "1");

int passed = 0, failed = 0;
void Test(string name, Action body)
{
    try { body(); passed++; Console.WriteLine($"ok    {name}"); }
    catch (Exception e) { failed++; Console.WriteLine($"FAIL  {name}\n      {e.GetType().Name}: {e.Message}"); }
}
void Eq<T>(T got, T want, string what = "")
{
    if (!EqualityComparer<T>.Default.Equals(got, want)) throw new Exception($"{what} got <{got}>, expected <{want}>");
}
void True(bool ok, string what) { if (!ok) throw new Exception("not true: " + what); }
string Throws(Action a)
{
    try { a(); } catch (BhException e) { return e.Message; } catch (InvalidOperationException e) { return e.Message; }
    throw new Exception("no error was reported");
}
string Dir(params string[] p) { var d = Path.Combine(p.Prepend(tmp).ToArray()); Directory.CreateDirectory(d); return d; }

try
{
    // ── what a purge deletes ────────────────────────────────────────────────────
    var user = Dir("user"); var www = Dir("user", "www");
    SitePlanInput Site(string name, string root, SiteMeta? meta = null, string[]? others = null, string[]? dbs = null, string app = "", string[]? sites = null) => new()
    {
        Name = name, Root = root, Meta = meta, AppKind = app, OtherFolders = others ?? Array.Empty<string>(), OtherSites = sites ?? Array.Empty<string>(),
        AllowedIn = new[] { user, www }, Protected = new[] { user, www, home }, Databases = dbs ?? new[] { "shop", "other" },
    };
    var shop = Dir("user", "www", "shop"); var pub = Dir("user", "www", "shop", "public");
    SiteMeta Meta(string db = "") => new() { Project = shop, DocRoot = pub, Database = db, DbEngine = db.Length > 0 ? "mariadb" : "" };

    Test("plan: a Laravel site means its whole project", () =>
    {
        var p = SitePlanner.Make(Site("shop", pub, Meta("shop")));
        Eq(p.Path, shop); Eq(p.Kind, "project"); Eq(p.Database, "shop"); Eq(p.PathReason + p.DbReason, "");
    });
    Test("plan: after the folder was changed the old project is not deleted", () =>
    {
        var moved = Dir("user", "www", "moved");
        var p = SitePlanner.Make(Site("shop", moved, Meta()));
        Eq(p.Path, moved); Eq(p.Kind, "root");
    });
    Test("plan: no record = the database stays", () =>
    {
        var p = SitePlanner.Make(Site("shop", shop));
        Eq(p.Path, shop); Eq(p.Database, ""); Eq(p.DbReason, SitePlanner.NoDbRecord);
        Eq(SitePlanner.Make(Site("shop", shop, Meta())).Database, "");
    });
    Test("plan: two sites with one database name", () =>
    {
        var p = SitePlanner.Make(Site("demo.one", shop, new SiteMeta { Database = "demo_one" }, dbs: new[] { "demo_one" }, sites: new[] { "demo-one" }));
        Eq(p.Database, ""); True(p.DbReason.Contains("demo-one"), "the reason names the other site");
    });
    Test("plan: a database that is gone", () => Eq(SitePlanner.Make(Site("shop", shop, Meta("shop"), dbs: new[] { "x" })).Database, ""));
    Test("plan: an unknown folder is never guessed", () => { var p = SitePlanner.Make(Site("shop", "")); Eq(p.Path, ""); True(p.PathReason.Length > 0, "reason"); });
    Test("plan: folders that must stay", () =>
    {
        foreach (var bad in new[] { user, www, tmp, Path.GetPathRoot(tmp)!, Dir("outside"), Path.Combine(www, "missing"), Path.Combine(www, "x", "..") })
            Eq(SitePlanner.Make(Site("shop", bad)).Path, "", bad);
    });
    Test("plan: a folder another site uses", () =>
    {
        Eq(SitePlanner.Make(Site("shop", shop, others: new[] { shop })).Path, "", "the same folder");
        Eq(SitePlanner.Make(Site("shop", shop, others: new[] { pub })).Path, "", "a folder inside it");
        Eq(SitePlanner.Make(Site("shop", shop, others: new[] { shop + "2" })).Path, shop, "a similar name");
        Eq(SitePlanner.Make(Site("shop", pub, others: new[] { shop })).Path, "", "a folder around it");
        Eq(SitePlanner.Make(Site("shop", shop, others: new[] { www })).Path, shop, "a site serving the whole sites folder");
    });
    Test("plan: links", () =>
    {
        // Windows: a junction, which needs no admin rights
        void Link(string at, string to) { if (OperatingSystem.IsWindows()) Eq(Proc.Capture(new ProcessStartInfo("cmd.exe", $"/c mklink /J \"{at}\" \"{to}\"")).code, 0); else Directory.CreateSymbolicLink(at, to); }
        var link = Path.Combine(www, "link"); Link(link, shop);
        Eq(SitePlanner.Make(Site("shop", shop, others: new[] { link })).Path, "", "another site's folder reached through a link");
        var first = SitePlanner.Make(Site("linked", link)); Eq(first.Path, shop, "the plan names the real folder");
        Directory.Delete(link); Link(link, Dir("user", "www", "elsewhere"));
        True(SitePlanner.Mismatch(SitePlanner.Make(Site("linked", link)), first.Path, null) is not null, "a link that points elsewhere now is refused");
        Directory.Delete(link);
    });
    Test("plan: a database another site's settings name", () =>
    {
        var other = Dir("user", "www", "other site");
        SitePlan P() => SitePlanner.Make(Site("shop", shop, Meta("shop"), dbs: new[] { "shop" }, others: new[] { other }));
        File.WriteAllText(Path.Combine(other, "wp-config.php"), "define( 'DB_NAME', 'shop2' );\r\n"); Eq(P().Database, "shop", "a similar name");
        File.WriteAllText(Path.Combine(other, "wp-config.php"), "define( 'DB_NAME', 'shop' );\r\n"); Eq(P().Database, "", "WordPress");
        File.Delete(Path.Combine(other, "wp-config.php")); File.WriteAllText(Path.Combine(other, ".env"), "APP=x\r\nDB_DATABASE=shop\r\n"); Eq(P().Database, "", "Laravel");
        Directory.Delete(other, true);
    });
    Test("plan: Node and Python projects stay", () => Eq(SitePlanner.Make(Site("shop", shop, app: "Node")).Path, ""));
    Test("plan: what the user agreed to must still be the plan", () =>
    {
        var p = SitePlanner.Make(Site("shop", pub, Meta("shop")));
        Eq(SitePlanner.Mismatch(p, shop, "shop"), null); Eq(SitePlanner.Mismatch(p, null, null), null);
        foreach (var (path, db) in new[] { ("", "shop"), (shop, ""), (pub, "shop"), (shop, "other") })
            True(SitePlanner.Mismatch(p, path, db) is not null, $"<{path}> <{db}> is refused");
        var none = SitePlanner.Make(Site("shop", ""));
        Eq(SitePlanner.Mismatch(none, "", ""), null); True(SitePlanner.Mismatch(none, shop, "") is not null, "a path that is not in the plan");
    });
    Test("plan: the JSON the app reads", () =>
    {
        var j = JsonDocument.Parse(Contract.PlanJson(SitePlanner.Make(Site("shop", "")))).RootElement;
        Eq(j.GetProperty("name").GetString(), "shop");
        var f = j.GetProperty("files"); var d = j.GetProperty("database");
        Eq(f.GetProperty("path").GetString(), ""); Eq(f.GetProperty("delete").GetBoolean(), false); True(f.GetProperty("reason").GetString()!.Length > 0, "reason");
        True(f.GetProperty("kind").GetString() is "project" or "root", "kind");
        Eq(d.GetProperty("name").GetString(), ""); Eq(d.GetProperty("delete").GetBoolean(), false); Eq(d.GetProperty("user").GetBoolean(), false); Eq(d.GetProperty("engine").GetString(), "mysql");
    });

    // ── php.ini ─────────────────────────────────────────────────────────────────
    var folders = new[] { ("session.save_path", @"C:\Users\Jo Do\tmp\php-sessions"), ("upload_tmp_dir", @"C:\t"), ("sys_temp_dir", @"C:\t") };
    string Ini(string text, bool exists = true, string? ca = @"C:\ca.pem") => PhpIni.Apply(text, _ => true, folders, ca, _ => exists);
    const string Stock = "[PHP]\r\nmemory_limit = 128M\r\npost_max_size = 8M\r\n;zend_extension=opcache\r\n;extension=pgsql\r\n;session.save_path = \"/tmp\"\r\n";
    Test("php.ini: a new one gets the defaults once", () =>
    {
        var t = Ini(Stock);
        Eq(PhpIni.Get(t, "memory_limit"), "1024M"); Eq(PhpIni.Get(t, "session.save_path"), "C:/Users/Jo Do/tmp/php-sessions");
        True(t.Contains("\nzend_extension=opcache") && t.Contains("\nextension=pgsql"), "opcache and pgsql on");
        Eq(Ini(t), t, "a second start changes nothing");
    });
    Test("php.ini: the user's values stay", () =>
    {
        var t = Ini(Stock).Replace("memory_limit = 1024M", "memory_limit = 3G").Replace("opcache.enable = 1", "opcache.enable = 0")
            .Replace("zend_extension=opcache", ";zend_extension=opcache").Replace("\"C:/Users/Jo Do/tmp/php-sessions\"", "\"tcp://127.0.0.1:6379\"");
        Eq(Ini(t), t, "marked file"); Eq(Ini(t, exists: false).Contains("tcp://127.0.0.1:6379"), true, "a session server is not a folder");
        var old = t.Replace(PhpIni.Marker, "");   // written by 2.0.3 or older, then changed by the user
        Eq(PhpIni.Get(Ini(old), "memory_limit"), "3G", "file of an older BHServe"); Eq(PhpIni.Get(Ini(old), "opcache.enable"), "0", "file of an older BHServe");
    });
    Test("php.ini: folders that do not exist are replaced", () => Eq(PhpIni.Get(Ini("session.save_path = \"/tmp\"\n", exists: false), "session.save_path"), "C:/Users/Jo Do/tmp/php-sessions"));
    Test("php.ini: opcache line without its DLL is switched off", () =>
        True(!Regex.IsMatch(PhpIni.Apply("zend_extension=opcache\n", n => n != "opcache", folders, null, _ => true), @"(?m)^\s*zend_extension"), "off"));
    Test("php.ini: an update keeps the settings and the user's extensions", () =>
    {
        string o = Dir("php old"), n = Dir("php new"), ext = Dir("php old", "ext"); Dir("php new", "ext");
        File.WriteAllText(Path.Combine(ext, "php_redis.dll"), "mine"); File.WriteAllText(Path.Combine(ext, "php_curl.dll"), "old");
        File.WriteAllText(Path.Combine(n, "ext", "php_curl.dll"), "new");
        File.WriteAllText(Path.Combine(o, "php.ini"), "memory_limit = 3G\r\nextension=redis\r\nextension=curl\r\nextension=gone\r\nzend_extension = \"C:\\x\\ioncube.dll\"\r\n");
        PhpIni.CarryOver(o, n);
        var t = File.ReadAllText(Path.Combine(n, "php.ini"));
        True(t.Contains("memory_limit = 3G\r\nextension=redis\r\nextension=curl\r\n;extension=gone\r\nzend_extension = \"C:\\x\\ioncube.dll\"\r\n"), t);
        Eq(File.ReadAllText(Path.Combine(n, "ext", "php_redis.dll")), "mine"); Eq(File.ReadAllText(Path.Combine(n, "ext", "php_curl.dll")), "new");
    });

    // ── updates ─────────────────────────────────────────────────────────────────
    void Tool(string dir, string version, int exit)
    {
        var f = Path.Combine(dir, "tool.cmd");
        File.WriteAllText(f, OperatingSystem.IsWindows() ? $"@exit /b {exit}\r\n" : $"#!/bin/sh\nexit {exit}\n");
        if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(f, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        File.WriteAllText(Path.Combine(dir, "version"), version);
    }
    var tool = Path.Combine(tmp, "bin", "tool"); Dir("bin");
    string Installed() => File.ReadAllText(Path.Combine(tool, "version"));
    void Clean() => True(!Directory.Exists(tool + ".new") && !Directory.Exists(tool + ".old"), "nothing left beside it");
    Test("update: a new version that runs takes over, stopping the old one last", () =>
    {
        var stops = new List<string>(); Downloader.BeforeSwap = () => stops.Add(Installed());
        Downloader.Replace(tool, "tool.cmd", "-v", d => Tool(d, "1", 0)); Eq(Installed(), "1"); Eq(stops.Count, 0, "stops on a first install");
        Downloader.Replace(tool, "tool.cmd", "-v", d => { Eq(stops.Count, 0, "stops before the download"); Tool(d, "2", 0); });
        Eq(Installed(), "2"); Eq(string.Join(",", stops), "1"); Clean();
    });
    Test("update: a broken new version leaves the old one alone", () =>
    {
        Downloader.BeforeSwap = () => throw new Exception("the running service was stopped for a broken update");
        True(Throws(() => Downloader.Replace(tool, "tool.cmd", "-v", d => Tool(d, "3", 1))).Contains("stays"), "message");
        Throws(() => Downloader.Replace(tool, "tool.cmd", "-v", _ => { }));
        Throws(() => Downloader.Replace(tool, "tool.cmd", "-v", d => { Tool(d, "3", 0); throw new InvalidOperationException("disk full"); }));
        Eq(Installed(), "2"); Clean();
    });
    Downloader.BeforeSwap = null;
    Test("update: one that was cut off half way is repaired", () =>
    {
        Directory.Move(tool, tool + ".old");
        Throws(() => Downloader.Replace(tool, "tool.cmd", "-v", _ => throw new InvalidOperationException("offline")));
        Eq(Installed(), "2"); Clean();
    });

    // ── processes ───────────────────────────────────────────────────────────────
    Test("process: only programs in our folder are ours", () =>
    {
        const string bin = @"C:\Users\Jo Do\AppData\Local\BHServe\bin";
        var all = new[]
        {
            new ProcInfo(1, "nginx", bin + @"\nginx\nginx-1.29\nginx.exe"), new ProcInfo(2, "nginx", @"C:\laragon\bin\nginx\nginx.exe"),
            new ProcInfo(3, "nginx", null), new ProcInfo(4, "nginx", bin + @"2\nginx\nginx.exe"), new ProcInfo(5, "nginx", bin.ToUpperInvariant() + "/nginx/nginx.exe"),
            new ProcInfo(6, "php-cgi", bin + @"\php\8.4\php-cgi.exe"),
        };
        Eq(string.Join(",", Proc.Pick(all, "nginx", new[] { bin })), "1,5"); Eq(string.Join(",", Proc.Pick(all, "php/8.4", new[] { bin })), "6"); Eq(Proc.Pick(all, "php/8", new[] { bin }).Count, 0);
    });
    Test("process: a number that now belongs to another program is not stopped", () =>
    {
        using var other = Process.Start(OperatingSystem.IsWindows() ? new ProcessStartInfo("ping.exe", "-n 60 127.0.0.1") { RedirectStandardOutput = true } : new ProcessStartInfo("/bin/sleep", "60"))!;
        try
        {
            Directory.CreateDirectory(Paths.Run); Directory.CreateDirectory(Paths.Bin);
            var json = $"{{\"pid\":{other.Id},\"port\":9084}}";
            foreach (var f in new[] { "php-8.4.json", "nginx.json", "redis.json", "mailpit.json", "nodesite-x-frontend.json", "pysite-x.json" })
            {
                File.WriteAllText(Path.Combine(Paths.Run, f), json);
                File.SetLastWriteTimeUtc(Path.Combine(Paths.Run, f), DateTime.UtcNow.AddHours(-1));
            }
            Eq(PhpCgi.Running("8.4"), false); Eq(NodeSite.Running("x"), false); Eq(PySite.Running("x"), false);
            PhpCgi.Stop("8.4"); Nginx.Stop(); Redis.Stop(); MailpitServer.Stop(); NodeSite.Stop("x"); PySite.Stop("x");
            True(!other.WaitForExit(300), "the other program still runs");
        }
        finally { other.Kill(); }
    });
    Test("process: run file and start time belong together", () =>
    {
        var t = DateTime.UtcNow;
        True(Proc.StartedWith(t, t.AddSeconds(1)), "just started"); True(!Proc.StartedWith(t, t.AddHours(-1)), "started later"); True(!Proc.StartedWith(t.AddDays(-1), t), "started long before"); True(!Proc.StartedWith(t.AddSeconds(1), t), "started after the file was written");
    });
    Test("process: a lot of error output does not block", () =>
    {
        var file = Path.Combine(tmp, "big.txt"); File.WriteAllText(file, string.Concat(Enumerable.Repeat(new string('x', 99) + "\n", 5000)));
        var psi = OperatingSystem.IsWindows() ? new ProcessStartInfo("cmd.exe", $"/s /c \"type \"{file}\" 1>&2 & echo done\"") : new ProcessStartInfo("/bin/sh", $"-c \"cat '{file}' >&2; echo done\"");
        var (code, o, e) = Proc.Capture(psi, timeoutSeconds: 20);
        Eq(code, 0); Eq(o.Trim(), "done"); True(e.Length >= 500_000, $"all of it ({e.Length})");
    });

    Test("process: $PORT in a run command", () => Eq(Proc.WithPort("x --port $PORT -b 0.0.0.0:${PORT} $PORTS %PORT%", 5001), "x --port 5001 -b 0.0.0.0:5001 $PORTS %PORT%"));
    Test("versions of the web tools", () =>
    {
        var d = Dir("tool versions");
        File.WriteAllText(Path.Combine(d, "package.json"), "{\n  \"name\": \"phpmyadmin\",\n  \"version\": \"5.2.3\",\n  \"x\": { \"version\": \"9.9\" }\n}\n");
        File.WriteAllText(Path.Combine(d, "adminer.php"), "<?php\n/** Adminer\n* @version 6.3.3\n*/namespace\nAdminer;\n");
        Eq(Downloader.ToolVersion("phpmyadmin", d), "5.2.3"); Eq(Downloader.ToolVersion("adminer", d), "6.3.3");
        Eq(Downloader.ToolVersion("mailpit", d), ""); Eq(Downloader.ToolVersion("adminer", Path.Combine(d, "none")), ""); Eq(Downloader.ToolVersion("adminer", ""), "");
    });
    Test("update: phpMyAdmin keeps its settings and never replaces other files", () =>
    {
        string dl = Dir("pma download"), root = Path.Combine(www, "phpmyadmin"); Dir("pma download", "sub");
        File.WriteAllText(Path.Combine(dl, "config.sample.inc.php"), "new"); File.WriteAllText(Path.Combine(dl, "sub", "a.php"), "a");
        Downloader.SwapPhpMyAdmin(dl, root); True(File.ReadAllText(Path.Combine(root, "config.inc.php")).Contains("blowfish_secret"), "a config of ours");
        File.WriteAllText(Path.Combine(root, "config.inc.php"), "mine"); File.WriteAllText(Path.Combine(root, "old.php"), "");
        Downloader.SwapPhpMyAdmin(dl, root);
        Eq(File.ReadAllText(Path.Combine(root, "config.inc.php")), "mine"); True(!File.Exists(Path.Combine(root, "old.php")) && File.Exists(Path.Combine(root, "sub", "a.php")), "new files");
        True(!Directory.Exists(root + ".bhserve-new") && !Directory.Exists(root + ".bhserve-old"), "nothing left");
        File.Delete(Path.Combine(root, "config.sample.inc.php")); Throws(() => Downloader.SwapPhpMyAdmin(dl, root)); Eq(File.ReadAllText(Path.Combine(root, "config.inc.php")), "mine");
        Directory.Delete(root, true);
    });
    Test("update: Python keeps the packages of the user", () =>
    {
        string o = Dir("py old", "python"), n = Dir("py new", "python"); string Sp(string d) => Path.Combine(d, "Lib", "site-packages");
        foreach (var d in new[] { o, n }) { File.WriteAllText(Path.Combine(d, "python3.dll"), ""); File.WriteAllText(Path.Combine(d, "python313.dll"), ""); }
        Directory.CreateDirectory(Path.Combine(Sp(o), "flask")); File.WriteAllText(Path.Combine(Sp(o), "flask", "x.py"), "f"); Directory.CreateDirectory(Path.Combine(Sp(o), "pip-1.dist-info")); Directory.CreateDirectory(Path.Combine(Sp(n), "pip"));
        Downloader.KeepPythonPackages(Path.Combine(tmp, "py old"), Path.Combine(tmp, "py new"));
        True(File.Exists(Path.Combine(Sp(n), "flask", "x.py")), "flask"); True(!Directory.Exists(Path.Combine(Sp(n), "pip-1.dist-info")), "one pip");
    });

    // ── small rules ─────────────────────────────────────────────────────────────
    Test("API paths", () =>
    {
        string P(string s) => string.Join("|", NodeSite.ParseApiPaths(s));
        Eq(P("/api"), "api"); Eq(P("api| storage/|api||v1/x"), "api|storage|v1/x"); Eq(P(""), "");
        foreach (var bad in new[] { "a b", "a;b", "a{", "../x", "a)|b", "a\nb" }) Throws(() => P(bad));
        Eq(Contract.OldApi("/api"), "/api"); Eq(Contract.OldApi("C:/Program Files/Git/api"), "api");
    });
    Test("npm parts", () =>
    {
        Eq(NodeSite.Part("be"), "backend"); Eq(NodeSite.Part("backend"), "backend"); Eq(NodeSite.Part("fe"), "frontend"); Eq(NodeSite.Part("frontend"), "frontend"); Throws(() => NodeSite.Part("x"));
    });
    Test("log names", () =>
    {
        Eq(LogTailer.WindowsName("node-my-app-fe.log"), "nodesite-my-app-frontend.log"); Eq(LogTailer.WindowsName("node-a-be.log"), "nodesite-a-backend.log");
        Eq(LogTailer.WindowsName("py-a.log"), "pysite-a.log"); Eq(LogTailer.WindowsName("nginx-error.log"), "nginx-error.log");
    });
    Test("log: the end of a file another program is writing", () =>
    {
        var f = Path.Combine(tmp, "open.log");
        using var w = new StreamWriter(new FileStream(f, FileMode.Create, FileAccess.Write, FileShare.ReadWrite)); w.Write("1\n2\n3\n"); w.Flush();
        Eq(string.Join(",", LogTailer.Lines(f, 2)), "2,3");
    });
    Test("which database server starts", () =>
    {
        bool Yes(string _) => true; bool No(string _) => false;
        Eq(DbServer.Pick(No, Yes, Yes, "mysql"), null); Eq(DbServer.Pick(Yes, No, Yes, "mysql"), null, "both switched off");
        Eq(DbServer.Pick(Yes, Yes, Yes, "mysql"), "mysql"); Eq(DbServer.Pick(Yes, e => e == "mysql", Yes, "mariadb"), "mysql");
        Eq(DbServer.Pick(Yes, Yes, e => e == "mysql", ""), "mysql", "the one with data");
    });
    Test("host names", () =>
    {
        True(Hosts.IsValidDomain("a-b.shop.test"), "good"); True(Hosts.IsValidDomain("a--b.test"), "two hyphens"); True(!Hosts.IsValidDomain("a-.test"), "a hyphen at the end");
        var h = Path.Combine(tmp, "hosts"); File.WriteAllText(h, "1.1.1.1 x"); Eq(Hosts.LineBreakFirst(h), Environment.NewLine); File.WriteAllText(h, "1.1.1.1 x\n"); Eq(Hosts.LineBreakFirst(h), "");
        foreach (var bad in new[] { "a.test\n", "a b.test", "test", "-a.test", "a.test\n1.1.1.1 x.com" }) True(!Hosts.IsValidDomain(bad), bad);
    });

    // ── whole actions, without servers ──────────────────────────────────────────
    var log = new List<string>();
    var engine = new Engine { Out = log.Add, Err = log.Add };
    var sites = Dir("user", "my sites");
    engine.Init();
    engine.ConfigSet("sites_root", sites);
    string Conf(string n) => File.ReadAllText(SiteFiles.Find(n)!);
    int Listen(string n) => int.Parse(Regex.Match(Conf(n), @"listen\s+(?:127\.0\.0\.1:)?(\d+)").Groups[1].Value);

    Test("site: add, plan, purge", () =>
    {
        engine.SiteAdd("one", https: false); engine.SiteAdd("two", type: "others");
        var plan = engine.SitePlan("one");
        Eq(plan.Path, Path.Combine(sites, "one")); Eq(plan.Database, "");
        Throws(() => engine.SiteRemove("one", true, true, "", "")); Throws(() => engine.SiteRemove("one", true, true, plan.Path, "one"));
        True(Directory.Exists(plan.Path) && SiteFiles.Find("one") is not null, "a refused purge deletes nothing");
        engine.SiteRemove("one", true, true, plan.Path, "");
        True(!Directory.Exists(plan.Path) && SiteFiles.Find("one") is null && SiteMeta.Load("one") is null, "all gone");
        engine.SiteRemove("two"); True(Directory.Exists(Path.Combine(sites, "two")), "a plain remove keeps the files");
        Throws(() => engine.SitePlan("nope")); Throws(() => engine.SiteRemove("nope", true, true));
    });
    Test("site: a disabled site is purged by its own folder", () =>
    {
        var other = Dir("user", "my sites", "elsewhere"); Dir("user", "my sites", "off");
        engine.SiteAdd("off", root: other); engine.SiteEnable("off", false);
        Eq(engine.SitePlan("off").Path, other);
        engine.SiteRemove("off", true, true, other, "");
        True(!Directory.Exists(other) && Directory.Exists(Path.Combine(sites, "off")), "only its own");
    });
    Test("site: a purge waits for the server its database is in", () =>
    {
        engine.SiteAdd("dbsite"); new SiteMeta { Database = "dbsite", DbEngine = "mariadb" }.Save("dbsite");
        SiteMeta.ForgetDatabase("dbsite", "mysql"); Eq(SiteMeta.Load("dbsite")!.Database, "dbsite", "MySQL's is another one");
        True(Throws(() => engine.SiteRemove("dbsite", true, true, Path.Combine(sites, "dbsite"), "dbsite")).Contains("start MariaDB"), "message");
        True(Directory.Exists(Path.Combine(sites, "dbsite")), "files stay");
        engine.SiteRemove("dbsite");
    });
    Test("site: https off removes an old certificate", () =>
    {
        foreach (var f in new[] { "c.test.pem", "c.test-key.pem" }) File.WriteAllText(Path.Combine(Paths.Certs, f), "x");
        engine.SiteAdd("c", https: false);
        True(!File.Exists(Path.Combine(Paths.Certs, "c.test.pem")) && !Conf("c").Contains("ssl_certificate "), "http only");
        engine.SiteRemove("c");
    });
    Test("app: adding it again is an edit, and node start failures are reported", () =>
    {
        var app = Dir("user", "app");
        Throws(() => engine.NodeSiteAdd("app", app, "exit 1", 3100, app, "exit 2", 8100, "api|storage"));   // no Node here
        engine.SiteSubdomainAdd("app", "m");
        Throws(() => engine.NodeSiteAdd("app", app, "exit 1", 3200, null, null, 0, "api"));
        var n = NodeSite.Load("app")!;
        Eq(n.Frontend.Port, 3200); Eq(n.Backend, null); Eq(string.Join(",", engine.SiteSubdomains("app")), "m.app.test");
        True(Conf("app").Contains(":3200") && !Conf("app").Contains("8100"), "the site file follows");
        Throws(() => engine.SiteAdd("app")); Throws(() => engine.PySiteAdd("app", app, "", 5000, false));
        Throws(() => engine.NodeSiteAdd("app", app, "exit 1", 3200, app, "", 8100, "api")); Throws(() => engine.NodeSiteAdd("app", app, "x", 3200, null, null, 0, "a;b"));
        Throws(() => engine.NodeSiteAdd("app", app, "exit 1", 3200, app, "exit 2", 8100, "api|storage"));
        Eq(NodeSite.Load("app")!.ApiPaths, "api|storage"); True(Conf("app").Contains("(api|storage)"), "both paths go to the backend");
    });
    Test("settings: ports and domain ending keep every kind of site", () =>
    {
        engine.SiteAdd("web"); engine.SiteSubdomainAdd("web", "api"); engine.SiteAdd("dis"); engine.SiteEnable("dis", false);
        // an Apache site, as `site server web2 apache` writes it (Apache itself is not here)
        engine.SiteAdd("ap");
        foreach (var (p, t) in SiteFiles.Render(SiteFiles.Load("ap")! with { Kind = "apache" }, Config.Load()))
            if (t is not null) { Directory.CreateDirectory(Path.GetDirectoryName(p)!); File.WriteAllText(p, t); }
        engine.ConfigSet("http_port", "8081");
        foreach (var n in new[] { "web", "app", "dis", "ap" }) Eq(Listen(n), 8081, n);
        engine.ConfigSet("tld", "devbox");
        Eq(string.Join(" ", SiteFiles.Load("web")!.Hosts), "web.devbox api.web.devbox"); Eq(string.Join(" ", SiteFiles.Load("app")!.Hosts), "app.devbox m.app.devbox");
        var ap = SiteFiles.Load("ap")!; var dis = SiteFiles.Load("dis")!;
        Eq(ap.Kind, "apache"); Eq(ap.Domain, "ap.devbox"); Eq(Path.GetFullPath(ap.Root), Path.Combine(sites, "ap")); True(File.ReadAllText(Apache.VhostFile("ap")).Contains("ap.devbox"), "Apache's file");
        Eq(dis.Enabled, false); Eq(dis.Domain, "dis.devbox"); Eq(SiteFiles.Load("app")!.Kind, "node");
        Eq(Config.Load().Tld, "devbox");
    });
    if (!OperatingSystem.IsWindows()) Test("settings: nothing changes when nginx refuses", () =>
    {
        var ng = Path.Combine(Paths.Bin, "nginx"); Directory.CreateDirectory(ng); var exe = Path.Combine(ng, "nginx.exe");
        File.WriteAllText(exe, "#!/bin/sh\nif grep -rq 8099 \"$BHSERVE_HOME/nginx\"; then echo 'bad config' >&2; exit 1; fi\necho 'syntax is ok'\n");
        File.SetUnixFileMode(exe, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        string All() => string.Join("\n", Directory.EnumerateFiles(Path.Combine(home, "nginx"), "*", SearchOption.AllDirectories).Where(f => f.Contains(".conf")).OrderBy(f => f).Select(f => f + File.ReadAllText(f)));
        engine.ConfigSet("http_port", "8082");   // now everything is in its final form
        var before = All();
        True(Throws(() => engine.ConfigSet("http_port", "8099")).Contains("bad config"), "nginx's reason is shown");
        Eq(All(), before, "files"); Eq(Config.Load().HttpPort, 8082);
        File.Delete(exe);
    });
    Test("a failed start is an error", () => { Throws(() => engine.Start("nginx")); Throws(() => engine.Start("php@8.4")); Throws(() => engine.Enable("nonsense")); });
    if (failed > 0) Console.WriteLine("\nlast engine output:\n" + string.Join("\n", log.TakeLast(30)));
}
finally { try { Directory.Delete(tmp, true); } catch { } }

Console.WriteLine($"\n{passed} passed, {failed} failed");
return failed == 0 ? 0 : 1;
