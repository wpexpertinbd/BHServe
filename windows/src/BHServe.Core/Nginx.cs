using System.Diagnostics;

namespace BHServe.Core;

/// <summary>nginx process lifecycle on Windows (start/stop/reload/test) — analog of the
/// mac engine's <c>nginx_start</c>/<c>nginx_stop</c>/<c>nginx_reload</c>.
/// Everything here is about BHServe's OWN nginx: another nginx on this computer (Laragon, a manual
/// install) is never counted as running and never stopped.</summary>
public static class Nginx
{
    private static string NginxDir => Path.Combine(Paths.Home, "nginx");
    private static string ConfPath => Path.Combine(NginxDir, "nginx.conf");
    private static string PidFile  => Path.Combine(Paths.Run, "nginx.pid");
    private static string InstanceArgs => $"-p \"{NginxConfig.Fwd(NginxDir)}\" -c \"{NginxConfig.Fwd(ConfPath)}\"";

    public static bool Running() => Proc.Find("nginx", "nginx").Count > 0;

    /// <summary>The master from the pid file, if that number still belongs to our nginx. The file can be old:
    /// `nginx -s stop` would then signal whatever program has the number now.</summary>
    private static int MasterPid()
    {
        try { return int.TryParse(File.ReadAllText(PidFile).Trim(), out var pid) && Proc.IsOurs(pid, "nginx") ? pid : 0; }
        catch { return 0; }
    }

    /// <summary>nginx -t: returns (ok, message). Treats "syntax is ok" as success even if the bind probe fails.</summary>
    public static (bool ok, string msg) Test(string exe)
    {
        var (_, o, e) = Proc.Capture(exe, $"-t {InstanceArgs}", timeoutSeconds: 60);
        return ((o + e).Contains("syntax is ok"), (o + e).Trim());
    }

    /// <summary>Check the settings on disk. True when nginx is not installed: nothing can judge them then.</summary>
    public static (bool ok, string msg) TestConfig() => Tools.NginxExe() is { } exe ? Test(exe) : (true, "");

    public static (bool ok, string msg) Start(Config cfg)
    {
        // Windows is ending the session — never start a server into a machine that is shutting
        // down (the shutdown sweep would kill it mid-initialisation, which is what produced the
        // "unable to start correctly" dialogs). See ShutdownGuard.
        if (ShutdownGuard.IsShuttingDown) return (false, "shutting down");
        if (NewEngine.Start("nginx", "start") is { } done) return done;
        NginxConfig.RenderMain(cfg);
        var exe = Tools.NginxExe();
        if (exe is null) return (false, "nginx not installed — run: bhserve install nginx");
        if (Running()) return (true, "nginx already running");

        var (ok, msg) = Test(exe);
        if (!ok) return (false, "nginx config test failed:\n" + msg);

        // Launch detached: nginx writes its own pid file. DON'T read the streams — that would wait until
        // nginx ends. Redirecting is enough to keep it from inheriting the caller's console handle.
        ChildProc.Start(new ProcessStartInfo
        {
            FileName = exe, Arguments = InstanceArgs,
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true,
            WorkingDirectory = Path.GetDirectoryName(exe)!,
        });
        System.Threading.Thread.Sleep(400);
        if (Running()) return (true, "nginx started");
        return (false, CacheProc.PortOpen(cfg.HttpPort)
            ? $"nginx failed to start: another program already uses port {cfg.HttpPort}. Stop it, or choose another port in Settings"
            : "nginx failed to start (see logs/nginx-error.log)");
    }

    /// <summary>Stop our nginx and wait until it is gone. False = it is still there.</summary>
    public static bool Stop()
    {
        if (NewEngine.Start("nginx", "stop") is { } done) return done.ok;
        if (Tools.NginxExe() is { } exe && MasterPid() != 0)
        {
            try { Proc.Capture(exe, $"-s stop {InstanceArgs}", timeoutSeconds: 15); } catch { }
            // `-s stop` returns before nginx has stopped
            for (var i = 0; i < 20 && Running(); i++) System.Threading.Thread.Sleep(150);
        }
        // Whatever is left of ours (an older start, no pid file): a later Start() must not find it running,
        // or a changed certificate or setting would never take effect.
        foreach (var pid in Proc.Find("nginx", "nginx")) Proc.KillOurs(pid, "nginx");
        for (var i = 0; i < 20 && Running(); i++) System.Threading.Thread.Sleep(100);
        if (Running()) return false;
        try { File.Delete(PidFile); } catch { }
        return true;
    }

    /// <summary>Make a running nginx read its settings again. Settings it refuses leave it running as it was.</summary>
    public static (bool ok, string msg) Reload(Config cfg)
    {
        if (NewEngine.Start("nginx", "reload") is { } done) return done;
        NginxConfig.RenderMain(cfg);
        var exe = Tools.NginxExe();
        if (exe is null || !Running()) return (true, "nginx is not running");
        var (ok, msg) = Test(exe);
        if (!ok) return (false, "nginx refused the new settings and keeps the old ones:\n" + msg);
        // Graceful -s reload is the primary path; full stop+start only as a fallback.
        if (MasterPid() != 0 && Proc.Capture(exe, $"-s reload {InstanceArgs}", timeoutSeconds: 30).code == 0) return (true, "nginx reloaded");
        return Restart(cfg);
    }

    /// <summary>A full stop and start: after a reload, old workers keep serving the previous certificate.</summary>
    public static (bool ok, string msg) Restart(Config cfg)
    {
        if (NewEngine.Start("nginx", "restart") is { } done) return done;
        var (ok, msg) = TestConfig();
        if (!ok) return (false, "nginx refused the new settings and keeps the old ones:\n" + msg);
        if (!Stop()) return (false, "nginx could not be stopped");
        System.Threading.Thread.Sleep(300);
        return Start(cfg);
    }
}
