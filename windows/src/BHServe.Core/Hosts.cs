using System.Security.Principal;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// Windows hosts-file management (the analog of mac dnsmasq/resolver, since the
/// Windows hosts file can't do wildcards). Each managed line is tagged so we can
/// add/remove cleanly. Writing requires Administrator — callers check
/// <see cref="IsElevated"/> and surface an elevation hint when false.
/// </summary>
public static class Hosts
{
    private const string Tag = "# BHServe";

    /// <summary>A strict hostname: lowercase labels of [a-z0-9-] joined by dots, no leading/trailing
    /// hyphen, max 253 chars. Critically rejects whitespace/newlines so the value can never inject
    /// extra lines into the hosts file (this code runs elevated).</summary>
    public static bool IsValidDomain(string domain) =>
        !string.IsNullOrEmpty(domain) && domain.Length <= 253 &&
        Regex.IsMatch(domain, @"^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+\z");

    public static bool IsElevated()
    {
        if (!OperatingSystem.IsWindows()) return false;
        try
        {
            using var id = WindowsIdentity.GetCurrent();
            return new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch { return false; }
    }

    /// <summary>Our tagged line for exactly this name (adminer.test must not match myadminer.test).</summary>
    private static bool IsOurLine(string l, string domain) =>
        l.Contains(Tag) && l.Split('#')[0].Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Contains(domain);

    public static bool Has(string domain)
    {
        try
        {
            return File.Exists(Paths.HostsFile) &&
                   File.ReadLines(Paths.HostsFile)
                       .Any(l => IsOurLine(l, domain));
        }
        catch { return false; }
    }

    /// <summary>Append "127.0.0.1 domain # BHServe" if absent. Returns false (no-throw) when not elevated.</summary>
    public static bool Add(string domain)
    {
        if (!IsValidDomain(domain)) return false;   // never write unvalidated input to the hosts file
        if (Has(domain)) return true;
        if (!IsElevated()) return false;
        try
        {
            File.AppendAllText(Paths.HostsFile, $"{LineBreakFirst(Paths.HostsFile)}127.0.0.1 {domain} {Tag}{Environment.NewLine}");
            return true;
        }
        catch { return false; }
    }

    /// <summary>A file whose last line has no line break: without one first, ours would end up on that line.</summary>
    public static string LineBreakFirst(string file)
    {
        if (!File.Exists(file)) return "";
        using var f = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        if (f.Length == 0) return "";
        f.Seek(-1, SeekOrigin.End);
        return f.ReadByte() == '\n' ? "" : Environment.NewLine;
    }

    /// <summary>Remove our tagged line for a domain. Returns false when not elevated.</summary>
    public static bool Remove(string domain)
    {
        if (!IsValidDomain(domain)) return false;
        if (!Has(domain)) return true;
        if (!IsElevated()) return false;
        try
        {
            var kept = File.ReadAllLines(Paths.HostsFile)
                           .Where(l => !IsOurLine(l, domain));
            File.WriteAllLines(Paths.HostsFile, kept);
            return true;
        }
        catch { return false; }
    }
}
