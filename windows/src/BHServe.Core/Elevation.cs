using System.Diagnostics;

namespace BHServe.Core;

/// <summary>
/// Bridges the unprivileged CLI/GUI to <c>bhserve-elevate.exe</c> for the few
/// admin-only operations (hosts file, mkcert CA). Launching with verb "runas"
/// triggers a single UAC prompt — the analog of the mac engine's osascript
/// "with administrator privileges".
/// </summary>
public static class Elevation
{
    /// <summary>Locate bhserve-elevate.exe (next to the running exe, or the published layout).</summary>
    public static string? HelperPath()
    {
        var dir = AppContext.BaseDirectory;
        foreach (var name in new[] { "bhserve-elevate.exe", "BHServe.Elevate.exe" })
        {
            var p = Path.Combine(dir, name);
            if (File.Exists(p)) return p;
        }
        return null;
    }

    /// <summary>Add and remove hosts names with ONE prompt, by running our own CLI as administrator
    /// (bhserve __hosts +a.test -b.test). bhserve-elevate takes a single name, so it is only the fallback.</summary>
    public static void Hosts(IReadOnlyList<string> add, IReadOnlyList<string> remove)
    {
        var cli = Path.Combine(AppContext.BaseDirectory, "bhserve.exe");
        if (add.Count + remove.Count > 1 && File.Exists(cli))
        {
            // A command line holds about 32,000 characters.
            foreach (var part in add.Select(d => "+" + d).Concat(remove.Select(d => "-" + d)).Chunk(150))
                if (!RunAs(cli, new[] { "__hosts" }.Concat(part))) return;   // said no once: don't ask again
            return;
        }
        foreach (var d in add) if (!Run("hosts-add", d)) return;
        foreach (var d in remove) if (!Run("hosts-remove", d)) return;
    }

    /// <summary>Run an elevated verb (e.g. "hosts-add foo.test"). Returns true on success
    /// (helper exit 0). Pops one UAC prompt; if the user cancels, returns false (no throw).</summary>
    public static bool Run(string verb, params string[] args) =>
        HelperPath() is { } helper && RunAs(helper, new[] { verb }.Concat(args));

    private static bool RunAs(string exe, IEnumerable<string> args)
    {
        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = exe,
                UseShellExecute = true,   // required for the "runas" verb (UAC)
                Verb = "runas",
                CreateNoWindow = true,
                WindowStyle = ProcessWindowStyle.Hidden,
            };
            foreach (var a in args) psi.ArgumentList.Add(a);
            var p = Process.Start(psi);
            if (p is null) return false;
            p.WaitForExit();
            return p.ExitCode == 0;
        }
        catch { return false; }   // user cancelled UAC, or helper missing
    }
}
