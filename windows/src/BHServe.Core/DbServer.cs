using System.Diagnostics;
using System.Text.Json;

namespace BHServe.Core;

/// <summary>
/// Manages BHServe's MySQL/MariaDB server on :3306. MySQL and MariaDB are separate engines
/// with SEPARATE data dirs (incompatible system tables), but only one runs on the port at a
/// time. The run-file records which engine is actually running, so status reflects reality
/// rather than which engine happens to be installed.
/// </summary>
public static class DbServer
{
    public const int Port = 3306;
    private static string RunFile => Path.Combine(Paths.Run, "mysqld.json");

    private static string DataDirFor(string engine) => Path.Combine(Paths.Home, engine == "mariadb" ? "data-mariadb" : "data");
    private static bool InitializedFor(string engine) => Directory.Exists(Path.Combine(DataDirFor(engine), "mysql"));
    /// <summary>The engine started last: with both installed, that is the one the databases are in.</summary>
    private static string ChoiceFile => Path.Combine(Paths.Config, "db-engine");
    internal static string Choice() { try { return File.ReadAllText(ChoiceFile).Trim(); } catch { return ""; } }
    public static void Choose(string engine)
    {
        if (engine is not ("mysql" or "mariadb") || Choice() == engine) return;
        try { Directory.CreateDirectory(Paths.Config); File.WriteAllText(ChoiceFile, engine); } catch { }
    }

    /// <summary>Back to the choice from before, "" = none was made.</summary>
    internal static void RestoreChoice(string engine)
    {
        if (engine.Length > 0) Choose(engine); else try { File.Delete(ChoiceFile); } catch { }
    }

    /// <summary>Which engine to use: one that is installed, and switched on when that is asked for. With two left
    /// it is the chosen one, else the only one that has data, else MariaDB.</summary>
    public static string? Pick(Func<string, bool> installed, Func<string, bool> enabled, Func<string, bool> hasData, string chosen)
    {
        var left = new[] { "mariadb", "mysql" }.Where(e => installed(e) && enabled(e)).ToList();
        if (left.Count < 2) return left.FirstOrDefault();
        if (left.Contains(chosen)) return chosen;
        var used = left.Where(hasData).ToList();
        return used.Count == 1 ? used[0] : left[0];
    }

    private static bool Installed(string engine) => Tools.MysqldExe(engine) is not null;

    /// <summary>The engine "start all" brings up; null = none is installed and switched on.</summary>
    public static string? AutoEngine(Config cfg) => Pick(Installed, e => Services.Enabled(e, cfg), InitializedFor, Choice());

    /// <summary>The engine a new site uses: the running one, else the one that would start; null = none installed.</summary>
    public static string? EngineForSites(Config cfg) =>
        ActiveEngine() ?? AutoEngine(cfg) ?? Pick(Installed, _ => true, InitializedFor, Choice());

    private static string DefaultEngine() => EngineForSites(Config.Load()) ?? "mariadb";

    /// <summary>BHServe's own server answers. Another MySQL on this computer (XAMPP, a Windows service) is not it:
    /// that one is never listed, changed or stopped.</summary>
    public static bool Running() => ActiveEngine() is not null;

    /// <summary>The engine ACTUALLY running on :3306, told by the program folder it runs from, or null.</summary>
    public static string? ActiveEngine()
    {
        // Ours can run while another one has the port.
        if (!CacheProc.PortOpen(Port) || PortOwner(Port) is not { } owner) return null;
        foreach (var engine in new[] { "mariadb", "mysql" })
            if (Proc.Find(engine, "mysqld", "mariadbd").Contains(owner)) return engine;
        return null;
    }

    [System.Runtime.InteropServices.DllImport("iphlpapi.dll")]
    private static extern uint GetExtendedTcpTable([System.Runtime.InteropServices.Out] uint[] table, ref int size, bool sorted, int family, int kind, uint reserved);

    /// <summary>The program that gets a connection to 127.0.0.1 on this port; null = Windows does not say.</summary>
    private static int? PortOwner(int port)
    {
        if (!OperatingSystem.IsWindows()) return null;
        var size = 0;
        for (var i = 0; i < 5; i++)
        {
            var table = new uint[size / 4 + 64];
            size = table.Length * 4;
            if (GetExtendedTcpTable(table, ref size, false, 2 /* IPv4 */, 3 /* listeners, with their program */, 0) != 0) continue;
            int? any = null;
            for (var row = 1; row + 5 < table.Length && (row - 1) / 6 < table[0]; row += 6)
            {
                // State, address, port (both as on the network), the other side's two, the program.
                if (((table[row + 2] & 0xff) << 8 | table[row + 2] >> 8 & 0xff) != port) continue;
                if (table[row + 1] == 0x0100007f) return (int)table[row + 5];
                if (table[row + 1] == 0) any = (int)table[row + 5];
            }
            return any;
        }
        return null;
    }

    public static bool ActiveIsMariadb => ActiveEngine() == "mariadb";
    public static bool Initialized => InitializedFor(DefaultEngine());

    /// <summary><paramref name="pw"/>: the database password. It goes in MYSQL_PWD, never on the command line.</summary>
    private static (int code, string output) RunWait(string exe, string args, string pw = "", int timeoutSeconds = 1800)
    {
        var psi = new ProcessStartInfo { FileName = exe, Arguments = args, WorkingDirectory = Path.GetDirectoryName(exe)! };
        if (pw.Length > 0) psi.Environment["MYSQL_PWD"] = pw;
        var (code, o, e) = Proc.Capture(psi, timeoutSeconds);
        return (code, o + e);
    }

    public static (bool ok, string msg) EnsureInitialized(string engine)
    {
        if (InitializedFor(engine)) return (true, "data dir ready");
        var data = DataDirFor(engine);
        Directory.CreateDirectory(data);
        if (Directory.EnumerateFileSystemEntries(data).Any())
            return (false, $"data dir not empty and not initialized: {data}");

        (int code, string output) res;
        if (engine == "mariadb")
        {
            var installer = Tools.MariadbInstallDbExe();
            if (installer is null) return (false, "mariadb-install-db not found");
            // Windows mariadb-install-db.exe uses --datadir; no password arg = passwordless root.
            // (The --auth-root-authentication-method flag is Linux-only and errors out here.)
            res = RunWait(installer, $"--datadir=\"{data}\"");
        }
        else
        {
            var mysqld = Tools.MysqldExe("mysql");
            if (mysqld is null) return (false, "mysqld not found — install MySQL");
            res = RunWait(mysqld, $"--initialize-insecure --datadir=\"{data}\" --console");
        }
        if (!InitializedFor(engine))
        {
            try { Directory.Delete(data, true); } catch { }   // leave no half-init dir to block a retry
            var why = res.output.Trim();
            return (false, $"{engine} initialize failed" + (why.Length > 0 ? $": {why[^Math.Min(why.Length, 300)..]}" : ""));
        }
        return (true, $"initialized fresh {engine} data dir (root has no password)");
    }

    /// <summary>Start a specific engine on :3306. Refuses if the OTHER engine already holds the port.</summary>
    public static (bool ok, string msg) Start(string engine)
    {
        if (ShutdownGuard.IsShuttingDown) return (false, "shutting down");
        return NewEngine.Start(engine == "mariadb" ? "mariadb" : "mysql", "start") ?? StartHere(engine);
    }

    private static (bool ok, string msg) StartHere(string engine)
    {
        var res = StartOnce(engine);
        // Some machines (Windows on ARM, where the x64 server is emulated) can't set up MariaDB's TLS and
        // it refuses to start at all. The server listens on 127.0.0.1 only, so go without TLS there.
        return !res.ok && engine == "mariadb" && TlsBroken() && DisableTls() ? StartOnce(engine) : res;
    }

    private static bool TlsBroken()
    {
        try
        {
            var err = new DirectoryInfo(DataDirFor("mariadb")).GetFiles("*.err").OrderByDescending(f => f.LastWriteTimeUtc).FirstOrDefault();
            if (err is null) return false;
            using var fs = new FileStream(err.FullName, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            fs.Seek(-Math.Min(fs.Length, 2000), SeekOrigin.End);   // the end = this start
            return new StreamReader(fs).ReadToEnd().Contains("Failed to setup SSL");
        }
        catch { return false; }
    }

    /// <summary>skip-ssl for the server AND its tools (they demand TLS by default) in the my.ini both read
    /// from this MariaDB version's own folder. False = already there, or not writable.</summary>
    private static bool DisableTls()
    {
        try
        {
            var bin = Path.GetDirectoryName(Tools.MysqldExe("mariadb")!)!;
            var ini = Path.Combine(Path.GetDirectoryName(bin)!, "my.ini");
            if (File.Exists(ini)) return false;
            File.WriteAllText(ini, "# BHServe: TLS does not work on this computer; the server is local only.\r\n[client]\r\nskip-ssl\r\n[mysqld]\r\nskip-ssl\r\n");
            return true;
        }
        catch { return false; }
    }

    private static (bool ok, string msg) StartOnce(string engine)
    {
        // Windows is ending the session — never start a server into a machine that is shutting
        // down (the shutdown sweep would kill it mid-initialisation, which is what produced the
        // "unable to start correctly" dialogs). See ShutdownGuard.
        if (ShutdownGuard.IsShuttingDown) return (false, "shutting down");
        engine = engine == "mariadb" ? "mariadb" : "mysql";
        if (Running())
        {
            var cur = ActiveEngine();
            if (cur == engine) Choose(engine);
            return cur == engine
                ? (true, $"{engine} already running")
                : (false, $"{cur} is already running on :{Port} — stop it before starting {engine}");
        }
        if (CacheProc.PortOpen(Port)) return (false, $"another program already uses port {Port} (a MySQL of its own?) — stop it first");
        var mysqld = Tools.MysqldExe(engine);
        if (mysqld is null) return (false, $"{engine} not installed");
        var init = EnsureInitialized(engine);
        if (!init.ok) return init;
        var data = DataDirFor(engine);

        var psi = new ProcessStartInfo
        {
            FileName = mysqld,
            // bind loopback only; big packets; dev-tuned InnoDB. --mysqlx=0 is MySQL-only.
            // --enable-named-pipe: many apps use DB_HOST='localhost', which on Windows means the
            // named pipe (not TCP) — without this their connection hangs. Matches Laragon.
            Arguments = $"--datadir=\"{data}\" --bind-address=127.0.0.1 --enable-named-pipe --max-allowed-packet=1024M " +
                        $"--innodb-buffer-pool-size=256M --innodb-flush-log-at-trx-commit=2 --port={Port}" +
                        (engine == "mariadb" ? "" : " --mysqlx=0"),
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true, WorkingDirectory = Path.GetDirectoryName(mysqld)!,
        };
        var proc = ChildProc.Start(psi);
        if (proc is null) return (false, "failed to spawn mysqld");
        Directory.CreateDirectory(Paths.Run);
        File.WriteAllText(RunFile, JsonSerializer.Serialize(new { pid = proc.Id, port = Port, engine }));

        for (var i = 0; i < 30; i++)
        {
            if (Running()) { Choose(engine); return (true, $"{engine} started on :{Port} (root · no password)"); }
            if (proc.HasExited) return (false, $"{engine} stopped right after starting (see {DataDirFor(engine)}\\*.err)");
            System.Threading.Thread.Sleep(500);
        }
        return (false, $"{engine} started but port never opened (see {DataDirFor(engine)}\\*.err)");
    }

    /// <summary>Parameterless start (provisioning) — brings up the default installed engine.</summary>
    public static (bool ok, string msg) Start() => Running() ? (true, "database already running") : Start(DefaultEngine());

    /// <summary>Wait until the server actually ANSWERS A QUERY — not merely until its port is open.
    /// Running() is a TCP connect to :3306, and on a MAJOR version bump (MariaDB 12.3 → 13.0) the
    /// port is bound seconds before InnoDB finishes recovery and starts accepting connections.
    /// Start() polls Running(), so it can hand back "started" while a query still fails. Mirrors the
    /// shared engine's db_wait_ready() (macOS hit exactly this: both mariadb-upgrade attempts failed
    /// on "can't connect" and the engine warned about a database that was completely fine — and the
    /// user's instinct on seeing that is to roll back something that needs nothing).</summary>
    public static bool WaitReady(int timeoutSeconds = 60)
    {
        var cli = Tools.MysqlClientExe();
        if (cli is null) return true;   // nothing to probe with — don't block the caller
        var pw = Config.Load().RootPassword;
        // WALL-CLOCK deadline, not an iteration count: each probe costs its own connect timeout plus
        // the sleep, so "60 iterations" was really ~180s of elapsed time.
        var deadline = DateTime.UtcNow.AddSeconds(timeoutSeconds);
        while (true)
        {
            if (ProbeAnswersQuery(cli, pw)) return true;
            if (DateTime.UtcNow >= deadline) return false;
            System.Threading.Thread.Sleep(1000);
        }
    }

    /// <summary>One readiness probe: does the server answer `SELECT 1`? A client that connects and then stalls
    /// is ended after five seconds.</summary>
    private static bool ProbeAnswersQuery(string cli, string pw)
    {
        try { return RunWait(cli, $"-u root -h 127.0.0.1 -P {Port} --connect-timeout=2 -e \"SELECT 1\"", pw, 5).code == 0; }
        catch { return false; }
    }

    /// <summary>Reconcile the data dir's system tables with the (just-installed) new engine binary —
    /// the standard post-upgrade step. MariaDB needs mariadb-upgrade; MySQL 8+/9 self-upgrades on
    /// start, so it's a no-op there. The data dir is never dumped/rebuilt — this only fixes the
    /// system schema. Returns a short status, or "" if nothing to do.</summary>
    public static string RunUpgrade(string engine)
    {
        if (engine != "mariadb" || !Running()) return "";
        var exe = Tools.MariadbUpgradeExe();
        if (exe is null) return "";
        // The port being open is not the same as the server being ready — see WaitReady. If it never becomes
        // ready the upgrade still runs: its own error text says what is wrong (a wrong saved root password).
        WaitReady();
        var pw = Config.Load().RootPassword;
        var (code, outp) = RunWait(exe, $"-u root -h 127.0.0.1 -P {Port}", pw);
        return code == 0 ? "system tables upgraded (mariadb-upgrade)"
                         : throw new BhException($"MariaDB runs, but its system tables were not upgraded: {outp.Trim()}");
    }

    /// <summary>Stop our server: asked politely first (it has files to close), then ended.</summary>
    public static void Stop()
    {
        if (NewEngine.Did("database", "stop")) return;
        List<int> Ours() => new[] { "mariadb", "mysql" }.SelectMany(e => Proc.Find(e, "mysqld", "mariadbd")).ToList();
        if (ActiveEngine() is { } engine && Tools.MysqlClientFor(engine) is { } cli)
        {
            var dir = Path.GetDirectoryName(cli)!;
            var admin = new[] { "mysqladmin.exe", "mariadb-admin.exe" }.Select(f => Path.Combine(dir, f)).FirstOrDefault(File.Exists);
            if (admin is not null)
            {
                var (code, _) = RunWait(admin, $"-u root -h 127.0.0.1 -P {Port} --connect-timeout=5 shutdown", Config.Load().RootPassword, 30);
                for (var i = 0; code == 0 && i < 40 && Ours().Count > 0; i++) System.Threading.Thread.Sleep(250);
            }
        }
        foreach (var pid in Ours()) { Proc.KillOurs(pid, "mariadb"); Proc.KillOurs(pid, "mysql"); }
        if (Ours().Count > 0) throw new BhException("the database server could not be stopped");
        try { File.Delete(RunFile); } catch { }
    }
}
