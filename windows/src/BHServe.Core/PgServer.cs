using System.Diagnostics;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// BHServe's own PostgreSQL server on Windows — a fresh data dir under
/// <c>%LOCALAPPDATA%\BHServe\pgdata</c>, initialized with <c>--auth=trust</c> (passwordless
/// local, the local-dev convention), bound to 127.0.0.1:5432 via pg_ctl.
/// </summary>
public static class PgServer
{
    public const int Port = 5432;
    private static string DataDir => Path.Combine(Paths.Home, "pgdata");
    private static string LogFile => Path.Combine(Paths.Logs, "postgresql.log");

    public static bool Initialized => File.Exists(Path.Combine(DataDir, "PG_VERSION"));

    /// <summary>Our own server, not another PostgreSQL on this computer.</summary>
    public static bool Running() => CacheProc.PortOpen(Port) && Proc.Find("postgresql", "postgres").Count > 0;

    // `pg_ctl start` hands our pipes to the server it leaves running: Capture waits for the program, not for their end.
    private static (int code, string output) RunWait(string exe, string args)
    {
        var (code, o, e) = Proc.Capture(exe, args, timeoutSeconds: 300);
        return (code, o + e);
    }

    public static (bool ok, string msg) EnsureInitialized()
    {
        if (Initialized) return (true, "data dir ready");
        var initdb = Tools.InitdbExe();
        if (initdb is null) return (false, "initdb not found — install PostgreSQL");
        Directory.CreateDirectory(DataDir);
        if (Directory.EnumerateFileSystemEntries(DataDir).Any())
            return (false, $"data dir not empty and not initialized: {DataDir}");
        // -U postgres superuser, trust auth (passwordless local), UTF8.
        var (code, outp) = RunWait(initdb, $"-U postgres -A trust --encoding=UTF8 -D \"{DataDir}\"");
        if (!Initialized) return (false, "initdb failed:\n" + outp);
        return (true, "initialized fresh PostgreSQL data dir (postgres · trust auth)");
    }

    public static (bool ok, string msg) Start()
    {
        // Windows is ending the session — never start a server into a machine that is shutting
        // down (the shutdown sweep would kill it mid-initialisation, which is what produced the
        // "unable to start correctly" dialogs). See ShutdownGuard.
        if (ShutdownGuard.IsShuttingDown) return (false, "shutting down");
        if (NewEngine.Start("postgresql", "start") is { } done) return done;
        if (Running()) return (true, "PostgreSQL already running");
        if (CacheProc.PortOpen(Port)) return (false, $"another program already uses port {Port} (a PostgreSQL of its own?) — stop it first");
        var init = EnsureInitialized();
        if (!init.ok) return init;
        var pgctl = Tools.PgCtlExe();
        if (pgctl is null) return (false, "pg_ctl not found");
        Directory.CreateDirectory(Paths.Logs);
        // -w wait for ready; bind loopback only.
        var (code, outp) = RunWait(pgctl,
            $"start -D \"{DataDir}\" -l \"{LogFile}\" -o \"-p {Port} -c listen_addresses=127.0.0.1\" -w -t 30");
        for (var i = 0; i < 20 && !Running(); i++) System.Threading.Thread.Sleep(400);
        return Running() ? (true, $"PostgreSQL started on :{Port} (postgres · trust)") : (false, "PostgreSQL failed to start:\n" + outp);
    }

    public static void Stop()
    {
        if (NewEngine.Did("postgresql", "stop")) return;
        var pgctl = Tools.PgCtlExe();
        if (pgctl is not null && Running())
            RunWait(pgctl, $"stop -D \"{DataDir}\" -m fast -w -t 20");
        if (Running()) throw new BhException("PostgreSQL could not be stopped");
    }
}

/// <summary>PostgreSQL database ops via psql as the passwordless <c>postgres</c> superuser.</summary>
public static class PgDatabase
{
    private static readonly string[] SystemDbs = { "postgres", "template0", "template1" };

    private static (int code, string output) Psql(string args)
    {
        var psql = Tools.PsqlExe() ?? throw new BhException("psql not found — install PostgreSQL");
        var psi = new ProcessStartInfo
        {
            FileName = psql,
            Arguments = $"-h 127.0.0.1 -p {PgServer.Port} -U postgres {args}",
            WorkingDirectory = Path.GetDirectoryName(psql)!,
        };
        psi.Environment["PGPASSWORD"] = "";   // trust auth
        var (code, o, e) = Proc.Capture(psi, timeoutSeconds: 600);
        return (code, o + e);
    }

    private static void ValidName(string name)
    {
        if (!Regex.IsMatch(name, "^[A-Za-z0-9_]+$"))
            throw new BhException($"invalid db name '{name}' (letters, digits, underscore)");
    }

    public static IReadOnlyList<string> List()
    {
        if (!PgServer.Running()) return System.Array.Empty<string>();
        var (code, outp) = Psql("-At -c \"SELECT datname FROM pg_database WHERE datistemplate = false;\"");
        if (code != 0) return System.Array.Empty<string>();
        return outp.Split('\n', System.StringSplitOptions.RemoveEmptyEntries | System.StringSplitOptions.TrimEntries)
                   .Where(d => !SystemDbs.Contains(d)).ToList();
    }

    public static string Create(string name)
    {
        ValidName(name);
        if (!PgServer.Running()) throw new BhException("PostgreSQL not running — bhserve start postgresql");
        var (code, outp) = Psql($"-c \"CREATE DATABASE \\\"{name}\\\";\"");
        if (code != 0) throw new BhException("create failed:\n" + outp);
        return name;
    }

    public static void Drop(string name)
    {
        ValidName(name);
        if (!PgServer.Running()) throw new BhException("PostgreSQL not running — bhserve start postgresql");
        var (code, outp) = Psql($"-c \"DROP DATABASE IF EXISTS \\\"{name}\\\";\"");
        if (code != 0) throw new BhException("drop failed:\n" + outp);
    }
}
