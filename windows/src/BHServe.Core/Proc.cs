using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace BHServe.Core;

/// <summary>One running process as far as ownership is concerned. Path is null when Windows won't tell.</summary>
public sealed record ProcInfo(int Pid, string Name, string? Path);

/// <summary>Running helper programs to their end, and telling BHServe's own servers from other people's.</summary>
public static class Proc
{
    // ── run a program and collect its output ────────────────────────────────────
    /// <summary>Run a program to its end. Both outputs are read at the same time: read one after the other,
    /// a program that writes a lot to the second one waits for us while we wait for it.
    /// A program that is not done in time is ended, with code -1.</summary>
    public static (int code, string stdout, string stderr) Capture(ProcessStartInfo psi, int timeoutSeconds = 120, bool dialogs = false)
    {
        psi.UseShellExecute = false; psi.CreateNoWindow = true;
        psi.RedirectStandardOutput = true; psi.RedirectStandardError = true;
        using var p = (dialogs ? Process.Start(psi) : ChildProc.Start(psi))
                      ?? throw new BhException($"could not start {Path.GetFileName(psi.FileName)}");
        var o = new StringBuilder(); var e = new StringBuilder();
        var readers = new[] { Pump(p.StandardOutput, o), Pump(p.StandardError, e) };
        var done = p.WaitForExit(timeoutSeconds * 1000);
        if (!done) { try { p.Kill(true); p.WaitForExit(5000); } catch { } }
        // Not forever: a server the program left running can still hold the pipes (pg_ctl, nginx).
        Task.WaitAll(readers, 3000);
        string so, se;
        lock (o) so = o.ToString();
        lock (e) se = e.ToString();
        return done ? (p.ExitCode, so, se)
                    : (-1, so, se + $"\n{Path.GetFileName(psi.FileName)} did not finish within {timeoutSeconds} seconds and was stopped");
    }

    public static (int code, string stdout, string stderr) Capture(string exe, string args, string? cwd = null, int timeoutSeconds = 120, bool dialogs = false) =>
        Capture(new ProcessStartInfo
        {
            FileName = exe, Arguments = args, WorkingDirectory = cwd ?? Path.GetDirectoryName(exe) ?? "",
        }, timeoutSeconds, dialogs);

    private static Task Pump(StreamReader r, StringBuilder into) => Task.Run(() =>
    {
        var buf = new char[4096];
        try
        {
            int n;
            while ((n = r.Read(buf, 0, buf.Length)) > 0) lock (into) into.Append(buf, 0, n);
        }
        catch { }
    });

    // ── ownership ───────────────────────────────────────────────────────────────
    /// <summary>Is <paramref name="path"/> inside <paramref name="dir"/>? (C:\bin2\x is not inside C:\bin.)</summary>
    public static bool IsUnder(string? path, string dir)
    {
        if (string.IsNullOrWhiteSpace(path) || string.IsNullOrWhiteSpace(dir)) return false;
        return Norm(path).StartsWith(Norm(dir) + "/", StringComparison.OrdinalIgnoreCase);
    }

    private static string Norm(string p) => p.Replace('\\', '/').TrimEnd('/');

    /// <summary>The processes that are BHServe's own copy of <paramref name="tool"/> (a folder under its bin,
    /// e.g. "nginx" or "php\8.4"). One whose path is unknown is never ours.</summary>
    public static List<int> Pick(IEnumerable<ProcInfo> all, string tool, IEnumerable<string> binRoots)
    {
        var roots = binRoots.ToList();
        return all.Where(p => roots.Any(r => IsUnder(p.Path, r + "/" + tool))).Select(p => p.Pid).ToList();
    }

    /// <summary>Our running copies of a tool, by process name (without .exe) and program folder.</summary>
    public static List<int> Find(string tool, params string[] names)
    {
        var all = new List<ProcInfo>();
        var slowUntil = DateTime.UtcNow.AddSeconds(3);
        foreach (var name in names)
        {
            Process[] ps;
            try { ps = Process.GetProcessesByName(name); } catch { continue; }
            foreach (var p in ps) using (p) all.Add(new ProcInfo(p.Id, name, PathOf(p, slowUntil)));
        }
        return Pick(all, tool, Tools.BinRoots());
    }

    /// <summary>Is this process number (from a file we wrote earlier) still our copy of the tool?
    /// Windows gives the numbers of ended processes to new ones.</summary>
    public static bool IsOurs(int pid, string tool)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            return !p.HasExited && Pick(new[] { new ProcInfo(pid, "", PathOf(p, DateTime.UtcNow.AddSeconds(1))) }, tool, Tools.BinRoots()).Count == 1;
        }
        catch { return false; }
    }

    /// <summary>End our copy of a tool with everything it started. Any other process is left alone.</summary>
    public static bool KillOurs(int pid, string tool) => IsOurs(pid, tool) && Kill(pid);

    /// <summary>Was this the process a run file was written for? Apps started through cmd.exe have no program
    /// path of ours, but their run file is written right after the start: a process that began at another time only
    /// got the same number.</summary>
    public static bool StartedWith(DateTime processStartUtc, DateTime runFileUtc) =>
        processStartUtc > runFileUtc.AddSeconds(-30) && processStartUtc < runFileUtc.AddSeconds(0.1);

    /// <summary>"$PORT" in a run command, as on macOS and Linux (cmd.exe itself only knows %PORT%).</summary>
    public static string WithPort(string cmd, int port) =>
        System.Text.RegularExpressions.Regex.Replace(cmd, @"\$(\{PORT\}|PORT(?![A-Za-z0-9_]))", port.ToString());

    /// <summary>The live process a run file was written for, or 0.</summary>
    public static int FromRunFile(string runFile, int pid)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            return !p.HasExited && StartedWith(p.StartTime.ToUniversalTime(), File.GetLastWriteTimeUtc(runFile)) ? pid : 0;
        }
        catch { return 0; }
    }

    /// <summary>"pid" from a json run file ({"pid":123,…}), or 0.</summary>
    public static int PidIn(string runFile)
    {
        try
        {
            if (!File.Exists(runFile)) return 0;
            using var doc = System.Text.Json.JsonDocument.Parse(File.ReadAllText(runFile));
            return doc.RootElement.GetProperty("pid").GetInt32();
        }
        catch { return 0; }
    }

    /// <summary>End a process and its children and wait until it is gone. Only for one already known to be ours.</summary>
    internal static bool Kill(int pid)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            p.Kill(true);
            return p.WaitForExit(5000);
        }
        catch (ArgumentException) { return true; }   // already gone
        catch { return false; }
    }

    // The quick way first: it asks Windows for the name and never opens the process. MainModule reads the
    // process itself, which can take very long just after a boot, so it only decides when the first answer
    // is not under our folder (a folder moved elsewhere with a link looks like that).
    private static string? PathOf(Process p, DateTime slowUntil)
    {
        var quick = OperatingSystem.IsWindows() ? ImagePath(p.Id) : null;
        if (quick is not null && Tools.BinRoots().Any(r => IsUnder(quick, r))) return quick;
        if (DateTime.UtcNow > slowUntil) return quick;
        try
        {
            var t = Task.Run(() => { try { using var q = Process.GetProcessById(p.Id); return q.MainModule?.FileName; } catch { return null; } });
            return (t.Wait(400) ? t.Result : null) ?? quick;
        }
        catch { return quick; }
    }

    private const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, EntryPoint = "QueryFullProcessImageNameW")]
    private static extern bool QueryFullProcessImageName(IntPtr h, uint flags, [Out] char[] name, ref uint size);

    private static string? ImagePath(int pid)
    {
        var h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (h == IntPtr.Zero) return null;
        try
        {
            var buf = new char[4096]; var n = (uint)buf.Length;
            return QueryFullProcessImageName(h, 0, buf, ref n) ? new string(buf, 0, (int)n) : null;
        }
        finally { CloseHandle(h); }
    }
}
