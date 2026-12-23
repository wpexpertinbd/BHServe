using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>Everything a site's nginx file says about it. Kind: nginx, apache, node, python, proxy (a web tool
/// such as Mailpit), or "" for a file BHServe did not write.</summary>
public sealed record Vhost(string Name, string Kind, string Domain, IReadOnlyList<string> Aliases,
                           string Root, string Php, int Port, bool Enabled)
{
    public IEnumerable<string> Hosts => new[] { Domain }.Concat(Aliases).Where(h => h.Length > 0);
}

/// <summary>
/// The site files under <c>nginx\sites</c> (and <c>apache\sites</c>): read one back, and write it again as the
/// SAME kind of site with everything it had. New ports, a new domain ending, HTTPS on/off, subdomains, another
/// PHP or folder all go through here, so none of them can turn a Node or Apache site into something else.
/// </summary>
public static class SiteFiles
{
    private const string On = ".conf", Off = ".conf.disabled";
    private static string FileOf(string name, bool enabled) => Path.Combine(Paths.NginxSites, name + (enabled ? On : Off));

    public static string? Find(string name) =>
        File.Exists(FileOf(name, true)) ? FileOf(name, true) : File.Exists(FileOf(name, false)) ? FileOf(name, false) : null;

    /// <summary>All sites, the disabled ones too.</summary>
    public static IReadOnlyList<string> Names() =>
        !Directory.Exists(Paths.NginxSites) ? Array.Empty<string>()
        : Directory.EnumerateFiles(Paths.NginxSites).Select(f => Path.GetFileName(f)!)
            .Where(f => f.EndsWith(On) || f.EndsWith(Off))
            .Select(f => f[..^(f.EndsWith(On) ? On.Length : Off.Length)]).Distinct().OrderBy(n => n).ToList();

    public static Vhost? Load(string name)
    {
        if (Find(name) is not { } conf) return null;
        var apache = Apache.VhostFile(name);
        return Parse(name, File.ReadAllText(conf), conf.EndsWith(On), File.Exists(apache) ? File.ReadAllText(apache) : "");
    }

    public static IReadOnlyList<Vhost> LoadAll() => Names().Select(Load).OfType<Vhost>().ToList();

    public static Vhost Parse(string name, string text, bool enabled, string apacheText = "")
    {
        var hosts = Regex.Match(text, @"server_name\s+([^;]+);").Groups[1].Value
            .Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Where(d => d != "_").ToList();
        var head = Regex.Match(text, @"(?m)^\s*# BHServe site:.*$").Value;
        var kind = Regex.Match(head, @"\bserver=(\w+)").Groups[1].Value;
        var php = Regex.Match(text, @"php=(\S+)").Groups[1].Value;
        var root = RootOf(text);
        var port = int.TryParse(Regex.Match(text, @"proxy_pass http://127\.0\.0\.1:(\d+)").Groups[1].Value, out var p) ? p : 0;
        if (head.Length > 0 && kind.Length == 0) kind = root.Length > 0 ? "nginx" : "proxy";
        // Up to 2.0.2 a new port or HTTPS on/off rewrote an Apache site as a plain proxy to Apache and lost
        // its folder and PHP. Apache's own file still has both.
        if (kind == "proxy" && port == Apache.Port && apacheText.Length > 0)
        {
            kind = "apache";
            root = Regex.Match(apacheText, @"(?im)^\s*DocumentRoot\s+""([^""]+)""").Groups[1].Value;
            php = Regex.Match(apacheText, @"php=(\S+)").Groups[1].Value;
        }
        if (php.Length == 0) php = "php";
        return new Vhost(name, kind, hosts.FirstOrDefault() ?? "", hosts.Skip(1).ToList(), root, php, port, enabled);
    }

    /// <summary>Read a vhost's document root, accepting BOTH the quoted form we render now
    /// (root "C:/My Sites/shop";) and the LEGACY unquoted form still on disk in every install
    /// created before the quoting fix. Paths with spaces are the reason for the quotes: a bare
    /// `root C:/My Sites/shop;` is a FATAL nginx config error that stops every site.</summary>
    public static string RootOf(string text) => Regex.Match(text, @"(?m)^\s*root\s+([^;]+);").Groups[1].Value.Trim().Trim('"');

    /// <summary>The files of a site: path → content, null = this file has to go.</summary>
    public static Dictionary<string, string?> Render(Vhost v, Config cfg)
    {
        var files = new Dictionary<string, string?>();
        if (v.Kind.Length == 0) return files;   // not ours: leave it as it is
        string? apache = null;
        string nginx;
        if (NodeSite.Load(v.Name) is { } nc) nginx = NodeSite.Vhost(nc, v.Domain, cfg, v.Aliases);
        else if (PySite.Load(v.Name) is { } pc) nginx = PySite.Vhost(pc, v.Domain, cfg, v.Aliases);
        else if (v.Kind is "node" or "python") throw new BhException($"the settings of the app '{v.Name}' can't be read — add it again");
        else if (v.Kind == "proxy") nginx = NginxConfig.ProxyVhost(v.Name, v.Domain, v.Port, cfg, v.Aliases);
        else
        {
            // NEVER render an empty root: nginx refuses the whole config over one bad vhost
            // ("invalid number of arguments in \"root\" directive") — one broken site took nginx
            // down for EVERY site.
            if (string.IsNullOrWhiteSpace(v.Root))
                throw new BhException($"site '{v.Name}' has no document root — fix it with:  bhserve site root {v.Name} <folder>");
            if (v.Kind == "apache")
            {
                nginx = NginxConfig.ApacheFront(v.Name, v.Domain, v.Root, v.Php, Apache.Port, cfg, v.Aliases);
                apache = Apache.Vhost(v.Name, v.Domain, v.Aliases, v.Root, v.Php, cfg);
            }
            else nginx = NginxConfig.PhpVhost(v.Name, v.Domain, v.Root, v.Php, cfg, v.Aliases);
        }
        files[FileOf(v.Name, v.Enabled)] = nginx;
        files[FileOf(v.Name, !v.Enabled)] = null;
        files[Apache.VhostFile(v.Name)] = apache;
        return files;
    }

    /// <summary>The same site under another domain ending, its subdomains too: shop.test + api.shop.test →
    /// shop.devbox + api.shop.devbox.</summary>
    public static Vhost Retarget(Vhost v, string tld)
    {
        if (v.Kind.Length == 0) return v;
        var domain = $"{v.Name}.{tld}";
        if (v.Domain == domain) return v;
        var old = v.Domain.StartsWith(v.Name + ".") ? v.Domain[v.Name.Length..] : "";   // ".test"
        return v with
        {
            Domain = domain,
            Aliases = v.Aliases.Select(a => old.Length > 0 && a.EndsWith(old) ? $"{a[..^old.Length]}.{tld}" : a).ToList(),
        };
    }

    /// <summary>The hosts-file names a change needs, and the ones nothing uses any more.</summary>
    public static (List<string> add, List<string> remove) HostChanges(IEnumerable<Vhost> before, IEnumerable<Vhost> after)
    {
        var a = before.SelectMany(v => v.Hosts).Distinct().ToList();
        var b = after.SelectMany(v => v.Hosts).Distinct().ToList();
        return (b.Except(a).ToList(), a.Except(b).ToList());
    }
}

/// <summary>Several files written as one change: when one can't be written, or the result turns out to be
/// wrong, everything is as it was.</summary>
public sealed class FileChange
{
    private readonly Dictionary<string, byte[]?> _before = new();

    /// <summary>path → new content; null = delete the file.</summary>
    public FileChange(IEnumerable<KeyValuePair<string, string?>> files)
    {
        try
        {
            foreach (var (path, text) in files)
            {
                var old = File.Exists(path) ? File.ReadAllBytes(path) : null;
                if (text is null && old is null) continue;
                _before[path] = old;
                if (text is null) File.Delete(path);
                else Put(path, new System.Text.UTF8Encoding(false).GetBytes(text));
            }
        }
        catch { Undo(); throw; }
    }

    public void Undo()
    {
        foreach (var (path, old) in _before)
            try { if (old is null) File.Delete(path); else Put(path, old); } catch { }
    }

    private static void Put(string path, byte[] bytes)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllBytes(path + ".new", bytes);
        File.Move(path + ".new", path, true);
    }
}
