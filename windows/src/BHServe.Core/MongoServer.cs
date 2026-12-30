using System.Diagnostics;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// MongoDB on Windows: the makers' own build, data in <c>%LOCALAPPDATA%\BHServe\mongodata</c>, only on
/// 127.0.0.1:27017 and without a password until you set one for a database (as with the other databases).
/// </summary>
public static class MongoServer
{
    public const int Port = 27017;
    private static string DataDir => Path.Combine(Paths.Home, "mongodata");

    /// <summary>BHServe's own server, not another MongoDB on this computer: that one is never listed, changed or stopped.</summary>
    public static bool Running() => Ours() && CacheProc.PortOpen(Port);

    private static bool Ours() => Proc.Find("mongodb", "mongod").Count > 0;

    public static (bool ok, string msg) Start()
    {
        if (ShutdownGuard.IsShuttingDown) return (false, "shutting down");
        if (NewEngine.Start("mongodb", "start") is { } done) return done;
        if (Running()) return (true, "MongoDB already running");
        if (Tools.MongodExe() is not { } exe) return (false, "MongoDB is not installed");
        if (!Ours() && CacheProc.PortOpen(Port)) return (false, $"another program already uses port {Port} (a MongoDB of its own?) — stop it first");
        Directory.CreateDirectory(DataDir);
        Directory.CreateDirectory(Paths.Logs);
        var log = Path.Combine(Paths.Logs, "mongodb.log");
        if (File.Exists(log) && new FileInfo(log).Length > 20_000_000) try { File.Delete(log); } catch { }
        try
        {
            CacheProc.Start("mongodb", "mongod", exe,
                $"--dbpath \"{DataDir}\" --port {Port} --bind_ip 127.0.0.1 --logpath \"{log}\" --logappend", Port, 45);   // the first start makes its files
            return (true, $"MongoDB started on :{Port}");
        }
        catch (BhException e) { return (false, $"{e.Message} — see {log}"); }
    }

    public static void Stop()
    {
        if (NewEngine.Did("mongodb", "stop")) return;
        if (Running())
        {
            try { MongoDatabase.Run("stop"); } catch { }   // lets it close its files
            for (var i = 0; i < 40 && Running(); i++) System.Threading.Thread.Sleep(250);
        }
        CacheProc.Stop("mongodb", "mongod");   // whatever is left; its journal survives that
    }
}

/// <summary>PHP's MongoDB extension: BHServe, Adminer and the user's sites talk to MongoDB through it.</summary>
public static class MongoPhp
{
    // The makers' builds for our PHP (NTS x64), checked against these SHA-256 sums.
    private static readonly Dictionary<string, (string file, string sha)> Builds = new()
    {
        ["8.1"] = ("2.5.11/php_mongodb-2.5.11-8.1-nts-vs16-x86_64.zip", "70667f1f34635cb01ef7780d97ec75565ccb95c95c7a13ac8e06dd5dae5426a7"),
        ["8.2"] = ("2.6.0/php_mongodb-2.6.0-8.2-nts-vs16-x86_64.zip", "b5cf517ac4d3a0be0bcaebdce42fb6e9d2add8deed9b4806030d42a7b662ec41"),
        ["8.3"] = ("2.6.0/php_mongodb-2.6.0-8.3-nts-vs16-x86_64.zip", "531f818ccb5f3b3db43521efc954d494697cac248740049ba3f74d1874145b3c"),
        ["8.4"] = ("2.6.0/php_mongodb-2.6.0-8.4-nts-vs17-x86_64.zip", "935c5ecb6025ca0334f19a01521b51abaa37147fa69bca82c67e7c734f6c4bd5"),
        ["8.5"] = ("2.6.0/php_mongodb-2.6.0-8.5-nts-vs17-x86_64.zip", "74dd79442cb1662c918812c05bfafabfb5821f815e518d64039df68c9c37d00f"),
        ["8.6"] = ("2.6.0/php_mongodb-2.6.0-8.6-nts-vs18-x86_64.zip", "b61fd10e5ed661db86f55d583dc86ccb5535fd5f1261468a604e0dd0891904ea"),
    };

    private static (string exe, string dll, string ini)? PathsFor(string version)
    {
        if (Tools.PhpExe(version) is not { } exe) return null;
        var dir = Path.GetDirectoryName(exe)!;
        return (exe, Path.Combine(dir, "ext", "php_mongodb.dll"), Path.Combine(dir, "php.ini"));
    }

    /// <summary>The extension is there and switched on (no process is started).</summary>
    public static bool Has(string version) =>
        PathsFor(version) is { } p && File.Exists(p.dll) && File.Exists(p.ini) && Regex.IsMatch(File.ReadAllText(p.ini), @"(?m)^extension=mongodb\r?$");

    public static void Ensure(string version, Action<string> log)
    {
        if (Has(version)) return;
        if (NewEngine.Do((kind, text) => { if (kind == "ok") log(text); }, "php", "mongodb", version) is { } a)
        {
            if (!a.Ok) throw new BhException(a.Why);
            return;
        }
        if (PathsFor(version) is not { } p) throw new BhException($"php {version} is not installed");
        if (!Builds.TryGetValue(version, out var b)) throw new BhException($"PHP's MongoDB extension needs PHP 8.1 or newer (this is {version})");
        if (!File.Exists(p.dll)) Downloader.InstallMongoExtension(b.file, b.sha, p.dll).GetAwaiter().GetResult();
        var text = File.ReadAllText(p.ini);
        File.WriteAllText(p.ini, text.TrimEnd() + "\r\nextension=mongodb\r\n");
        var (code, outp) = MongoDatabase.Php(p.exe, new[] { "-m" }, "");
        if (code != 0 || !Regex.IsMatch(outp, @"(?mi)^mongodb\r?$"))
        {
            File.WriteAllText(p.ini, text);   // never leave a PHP that fails on every start
            throw new BhException($"PHP {version} can't load the MongoDB extension:\n{outp.Trim()}"[..Math.Min(600, 48 + outp.Trim().Length)]);
        }
        log($"PHP {version} can use MongoDB");
        if (PhpCgi.Running(version)) Php.IniReload(version);
    }

    /// <summary>A PHP with the extension: the default one if it has it, else any.</summary>
    public static string? Exe()
    {
        var d = Services.PhpVersion(Services.PhpKey("default", Config.Load()), Config.Load());
        return new[] { d }.Concat(Services.PhpVersions).Where(Has).Select(Tools.PhpExe).FirstOrDefault(e => e is not null);
    }
}

/// <summary>MongoDB databases and their users, through engine/mongo-admin.php (shared with macOS and Linux).</summary>
public static class MongoDatabase
{
    internal static (int code, string output) Php(string exe, IEnumerable<string> args, string password)
    {
        var psi = new ProcessStartInfo
        {
            FileName = exe, UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true, WorkingDirectory = Path.GetDirectoryName(exe)!,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        psi.Environment["BHSERVE_DB_PASSWORD"] = password;   // never on the command line
        using var p = ChildProc.Start(psi)!;
        var o = p.StandardOutput.ReadToEndAsync(); var e = p.StandardError.ReadToEndAsync();
        if (!p.WaitForExit(30000)) { try { p.Kill(true); } catch { } return (1, "no answer"); }
        Task.WaitAll(new Task[] { o, e }, 2000);
        return (p.ExitCode, p.ExitCode == 0 ? o.Result : (e.Result + o.Result));
    }

    public static string Run(string cmd, string name = "", string password = "")
    {
        var php = MongoPhp.Exe() ?? throw new BhException("PHP can't talk to MongoDB yet — bhserve php mongodb");
        var script = Path.Combine(Paths.Config, "mongo-admin.php");
        Directory.CreateDirectory(Paths.Config);
        using (var s = typeof(MongoDatabase).Assembly.GetManifestResourceStream("mongo-admin.php")
                       ?? throw new BhException("mongo-admin.php is missing from this build"))
        using (var r = new StreamReader(s))
        {
            var text = r.ReadToEnd();
            if (!File.Exists(script) || File.ReadAllText(script) != text) File.WriteAllText(script, text);
        }
        var args = new List<string> { "-d", "display_startup_errors=0", script, cmd };
        if (name.Length > 0) args.Add(name);
        var (code, outp) = Php(php, args, password);
        if (code != 0) throw new BhException("MongoDB: " + outp.Trim());
        return outp;
    }

    private static void Ready()
    {
        if (Tools.MongodExe() is null) throw new BhException("MongoDB is not installed");
        if (!MongoServer.Running()) throw new BhException("MongoDB is not running — start it first");
    }

    public static IReadOnlyList<(string name, bool hasUser)> List()
    {
        if (Tools.MongodExe() is null || !MongoServer.Running()) return Array.Empty<(string, bool)>();
        try
        {
            return Run("list").Split('\n', StringSplitOptions.RemoveEmptyEntries)
                .Select(l => l.TrimEnd('\r').Split('\t')).Where(f => f.Length == 2).Select(f => (f[0], f[1] == "1")).ToList();
        }
        catch (BhException) { return Array.Empty<(string, bool)>(); }
    }

    public static void Create(string name, string password) { Ready(); Run("create", name, password); }
    public static void SetPassword(string name, string password) { Ready(); Run("passwd", name, password); }
    public static void Drop(string name) { Ready(); Run("drop", name); }
}
