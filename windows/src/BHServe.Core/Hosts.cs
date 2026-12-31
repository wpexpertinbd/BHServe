using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// What Windows' hosts file says about our names (it can't do wildcards, so every site has a line). Lines of ours end
/// with a mark. Only the administrator can write it: that is a task of bhserve-admin.exe (Elevation.Hosts).
/// </summary>
public static class Hosts
{
    private const string Tag = "# BHServe";

    /// <summary>A strict hostname: lowercase labels of [a-z0-9-] joined by dots, no leading/trailing
    /// hyphen, max 63 chars each and 253 in all. bhserve-admin.exe checks it again.</summary>
    public static bool IsValidDomain(string domain) =>
        !string.IsNullOrEmpty(domain) && domain.Length <= 253 &&
        Regex.IsMatch(domain, @"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+\z");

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
}
