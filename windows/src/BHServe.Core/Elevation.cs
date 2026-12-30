using System.ComponentModel;
using System.Diagnostics;

namespace BHServe.Core;

/// <summary>
/// Asks for a task of <c>bhserve-admin.exe</c>, the only program of BHServe that runs as administrator. It knows a fixed
/// list of tasks and nothing else (crates/bhserve-admin, docs/PHASE2-RUST-ENGINE.md). One question of Windows per call.
/// </summary>
public static class Elevation
{
    /// <summary>Null when it was done, else the reason why not. Windows doesn't always give the exit code of a program
    /// that runs with more rights, so callers look at what really changed.</summary>
    public static string? Ask(params string[] words)
    {
        var program = Path.Combine(AppContext.BaseDirectory, "bhserve-admin.exe");
        if (!File.Exists(program)) return $"BHServe's program for administrator tasks is missing: {program} — reinstall BHServe";
        var psi = new ProcessStartInfo(program) { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden };
        foreach (var w in words) psi.ArgumentList.Add(w);
        try
        {
            using var p = Process.Start(psi);
            if (p is null) return "it could not be started";
            p.WaitForExit();
            return Reason(p.ExitCode);
        }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223) { return Declined; }
        catch (Exception e) { return e.Message; }
    }

    public const string Declined = "you didn't allow it";

    /// <summary>The same as `windows_reason` in crates/bhserve-admin/src/tasks.rs: what it prints can't be read here.</summary>
    private static string? Reason(int code) => code switch
    {
        0 => null,
        10 => "Windows did not give the rights of an administrator",
        11 => "Windows, or a security program, did not let BHServe change it",
        12 => "the download failed — check the internet connection and try again",
        13 => "what was downloaded is not signed by Microsoft — it was not started",
        14 => "Microsoft's setup did not finish",
        _ => "it was not done",
    };

    /// <summary>Add and remove names in the hosts file, with one question for all of them.</summary>
    public static string? Hosts(IReadOnlyList<string> add, IReadOnlyList<string> remove)
    {
        // A command line holds about 32,000 characters.
        foreach (var part in add.Select(d => "+" + d).Concat(remove.Select(d => "-" + d)).Chunk(100))
            if (Ask(new[] { "names" }.Concat(part).ToArray()) is { } why) return why;   // said no once: don't ask again
        return null;
    }
}
