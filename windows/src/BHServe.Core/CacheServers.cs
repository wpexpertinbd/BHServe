using System.Diagnostics;
using System.Net.Sockets;
using System.Text.Json;

namespace BHServe.Core;

/// <summary>Shared start/stop/running for the simple TCP cache daemons (Redis, Memcached).</summary>
internal static class CacheProc
{
    public static bool PortOpen(int port)
    {
        try { using var c = new TcpClient(); return c.ConnectAsync("127.0.0.1", port).Wait(500) && c.Connected; }
        catch { return false; }
    }

    /// <summary>Our own copy of the tool runs and its port answers.</summary>
    public static bool Running(string tool, string process, int port) => Proc.Find(tool, process).Count > 0 && PortOpen(port);

    /// <summary>Started by the new engine; null = the code below has to do it (it also says "not installed").</summary>
    public static bool? New(string tool, string? exe)
    {
        if (ShutdownGuard.IsShuttingDown) throw new BhException("shutting down");
        return exe is not null && NewEngine.Did(tool, "start") ? true : null;
    }

    /// <summary>False = not installed. Anything else that goes wrong throws with the reason.</summary>
    public static bool Start(string tool, string process, string? exe, string args, int port, int waitSeconds = 5)
    {
        // Windows is ending the session — never start a server into a machine that is shutting
        // down (the shutdown sweep would kill it mid-initialisation, which is what produced the
        // "unable to start correctly" dialogs). See ShutdownGuard.
        if (ShutdownGuard.IsShuttingDown) throw new BhException("shutting down");
        if (exe is null) return false;
        if (Running(tool, process, port)) return true;
        if (PortOpen(port)) throw new BhException($"{tool} can't start: another program already uses port {port}");
        var psi = new ProcessStartInfo
        {
            FileName = exe, Arguments = args,
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true,   // detach: don't inherit the console
            WorkingDirectory = Path.GetDirectoryName(exe)!,
        };
        var p = ChildProc.Start(psi) ?? throw new BhException($"{tool} could not be started");
        Directory.CreateDirectory(Paths.Run);
        File.WriteAllText(Path.Combine(Paths.Run, $"{tool}.json"), JsonSerializer.Serialize(new { pid = p.Id, port }));
        var until = DateTime.UtcNow.AddSeconds(waitSeconds);
        while (!PortOpen(port))
        {
            if (p.HasExited) throw new BhException($"{tool} stopped right after starting");
            if (DateTime.UtcNow > until) throw new BhException($"{tool} started but does not answer on port {port}");
            System.Threading.Thread.Sleep(250);
        }
        return true;
    }

    /// <summary>End every running copy of ours. The run file is only a note: its number can belong to another program by now.</summary>
    public static void Stop(string tool, string process)
    {
        foreach (var pid in Proc.Find(tool, process)) Proc.KillOurs(pid, tool);
        if (Proc.Find(tool, process).Count > 0) throw new BhException($"{tool} could not be stopped");
        try { File.Delete(Path.Combine(Paths.Run, $"{tool}.json")); } catch { }
    }
}

/// <summary>Redis (port 6379). Dev mode: no persistence (--save ""). Bound to loopback only
/// (+ protected-mode) so an unauthenticated Redis is never reachable from the LAN.</summary>
public static class Redis
{
    public const int Port = 6379;
    public static bool Running() => CacheProc.Running("redis", "redis-server", Port);
    public static bool Start() => CacheProc.New("redis", Tools.RedisServerExe()) ?? CacheProc.Start("redis", "redis-server", Tools.RedisServerExe(),
        $"--bind 127.0.0.1 --protected-mode yes --port {Port} --save \"\"", Port);
    public static void Stop() { if (!NewEngine.Did("redis", "stop")) CacheProc.Stop("redis", "redis-server"); }
}

/// <summary>Memcached (port 11211). Bound to loopback (-l) with UDP disabled (-U 0) so the
/// unauthenticated cache isn't LAN-readable or usable as a UDP amplification reflector.</summary>
public static class Memcached
{
    public const int Port = 11211;
    public static bool Running() => CacheProc.Running("memcached", "memcached", Port);
    public static bool Start() => CacheProc.New("memcached", Tools.MemcachedExe()) ?? CacheProc.Start("memcached", "memcached", Tools.MemcachedExe(),
        $"-l 127.0.0.1 -U 0 -p {Port} -m 64", Port);
    public static void Stop() { if (!NewEngine.Did("memcached", "stop")) CacheProc.Stop("memcached", "memcached"); }
}
