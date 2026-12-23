using System.Text.Json;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>What BHServe itself made for a site, written down when the site is added
/// (<c>sites-meta\&lt;name&gt;.json</c>). A site from before 2.0.3 has no such file: nothing is known about it.</summary>
public sealed class SiteMeta
{
    /// <summary>The project folder and the folder that was served then (Laravel: project\public).</summary>
    public string Project { get; set; } = "";
    public string DocRoot { get; set; } = "";
    /// <summary>The database BHServe CREATED for this site ("" = none, or it was there before), and the server it is in.</summary>
    public string Database { get; set; } = "";
    public string DbEngine { get; set; } = "";

    private static string Dir => Path.Combine(Paths.Home, "sites-meta");
    private static string FileOf(string name) => Path.Combine(Dir, $"{name}.json");
    private static readonly JsonSerializerOptions Opts = new() { WriteIndented = true };

    public static SiteMeta? Load(string name)
    {
        try { return File.Exists(FileOf(name)) ? JsonSerializer.Deserialize<SiteMeta>(File.ReadAllText(FileOf(name)), Opts) : null; }
        catch { return null; }   // unreadable = nothing is known, so nothing is deleted
    }

    public void Save(string name)
    {
        Directory.CreateDirectory(Dir);
        File.WriteAllText(FileOf(name), JsonSerializer.Serialize(this, Opts));
    }

    public static void Delete(string name) { try { File.Delete(FileOf(name)); } catch { } }

    /// <summary>A database was dropped by hand: one made later under the same name is not the site's any more.</summary>
    public static void ForgetDatabase(string db, string? engine)
    {
        if (!Directory.Exists(Dir)) return;
        foreach (var f in Directory.EnumerateFiles(Dir, "*.json"))
        {
            var name = Path.GetFileNameWithoutExtension(f);
            if (Load(name) is not { } m || !string.Equals(m.Database, db, StringComparison.OrdinalIgnoreCase) || m.DbEngine != engine) continue;   // MySQL and MariaDB each have their own
            m.Database = ""; m.DbEngine = "";
            m.Save(name);
        }
    }
}

/// <summary>What "remove with files and database" deletes. Path / Database are "" when it stays; then the reason says why.</summary>
public sealed record SitePlan(string Name, string Path, string Kind, string PathReason, string Database, string DbReason);

/// <summary>Everything the plan depends on, collected by the engine so that the decision itself can be tested.</summary>
public sealed class SitePlanInput
{
    public string Name = "";
    public string Root = "";                                // the folder in the site's nginx file, "" = unknown
    public SiteMeta? Meta;
    public string AppKind = "";                             // "Node" / "Python": the project is the user's own
    public IReadOnlyList<string> OtherFolders = Array.Empty<string>();   // what other sites and apps use
    public IReadOnlyList<string> OtherSites = Array.Empty<string>();
    public IReadOnlyList<string> AllowedIn = Array.Empty<string>();      // the user's folder, the sites folder
    public IReadOnlyList<string> Protected = Array.Empty<string>();      // never these, nor a folder holding one
    public IReadOnlyList<string>? Databases;                // null = the server is not running
}

public static class SitePlanner
{
    public const string NoDbRecord = "BHServe has no record of creating a database for this site. If it has one, delete it under Databases.";

    /// <summary>demo.one and demo-one both become demo_one.</summary>
    public static string DbName(string site) => Regex.Replace(site, "[^A-Za-z0-9_]", "_");

    public static SitePlan Make(SitePlanInput i)
    {
        var (path, kind, pathWhy) = Files(i);
        var (db, dbWhy) = Db(i);
        return new SitePlan(i.Name, path, kind, pathWhy, db, dbWhy);
    }

    private static (string path, string kind, string why) Files(SitePlanInput i)
    {
        if (i.AppKind.Length > 0) return ("", "root", $"This is a {i.AppKind} app. BHServe never deletes its project folder.");
        if (i.Root.Length == 0) return ("", "root", "BHServe does not know this site's folder, so no files are deleted.");
        string dir = Full(i.Root), kind = "root";
        // Laravel is served from <project>\public: the project is meant, if the site still points there.
        if (i.Meta is { Project.Length: > 0 } m && Same(m.DocRoot, dir) && Proc.IsUnder(dir, Full(m.Project)))
        { dir = Full(m.Project); kind = "project"; }

        if (!Directory.Exists(dir)) return ("", kind, $"The folder {dir} does not exist.");
        // A folder can also be reached through a link: compare where the folders really are.
        var real = Real(dir);
        if (!i.AllowedIn.Any(a => a.Length > 0 && Proc.IsUnder(real, Real(Full(a)))))
            return ("", kind, $"{dir} is not inside your user folder or the sites folder. Delete it yourself if you no longer need it.");
        if (i.Protected.Any(p => p.Length > 0 && Holds(real, Real(Full(p)))))
            return ("", kind, $"{dir} holds more than this site.");
        // The same folder, one inside it, or one around it (a site serving the whole sites folder uses none of them).
        var shared = i.Protected.Where(p => p.Length > 0).Select(p => Real(Full(p))).ToList();
        if (i.OtherFolders.Where(o => o.Length > 0).Select(o => Real(Full(o)))
            .Any(o => Holds(real, o) || (Proc.IsUnder(real, o) && !shared.Any(p => Same(p, o)))))
            return ("", kind, $"{dir} is also used by another site.");
        return (real, kind, "");   // where it really is: a link that points elsewhere by the time of the answer is noticed
    }

    private static (string db, string why) Db(SitePlanInput i)
    {
        var db = i.Meta?.Database ?? "";
        if (db.Length == 0 || db != DbName(i.Name)) return ("", NoDbRecord);
        if (i.OtherSites.FirstOrDefault(s => string.Equals(DbName(s), db, StringComparison.OrdinalIgnoreCase)) is { } other)
            return ("", $"The site {other} uses the same database name ({db}).");
        if (i.OtherFolders.FirstOrDefault(o => o.Length > 0 && NamesDatabase(o, db)) is { } user)
            return ("", $"The site in {user} uses this database too.");
        if (i.Databases is not null && !i.Databases.Contains(db, StringComparer.OrdinalIgnoreCase))
            return ("", $"The database {db} does not exist any more.");
        return (db, "");
    }

    /// <summary>Do the settings of the app in this folder (WordPress, Laravel) name the database?</summary>
    private static bool NamesDatabase(string folder, string db)
    {
        var rx = new Regex($@"DB_(NAME|DATABASE)['""]?\s*[=,]\s*['""]?{Regex.Escape(db)}(['""\s]|$)", RegexOptions.Multiline | RegexOptions.IgnoreCase);
        foreach (var f in new[] { "wp-config.php", ".env", Path.Combine("..", ".env") })
            try { if (rx.IsMatch(File.ReadAllText(Path.Combine(folder, f)))) return true; } catch { }
        return false;
    }

    /// <summary>null = the plan is what the user agreed to. An expected value of null was not given.</summary>
    public static string? Mismatch(SitePlan p, string? expectPath, string? expectDb)
    {
        var pathOk = expectPath is null || (expectPath.Length == 0 ? p.Path.Length == 0 : p.Path.Length > 0 && Same(expectPath, p.Path));
        var dbOk = expectDb is null || expectDb == p.Database;
        return pathOk && dbOk ? null
            : "nothing was deleted: this site changed since you confirmed. Open Remove again and check what will be deleted";
    }

    private static bool Same(string a, string b) =>
        a.Length > 0 && string.Equals(Full(a), Full(b), StringComparison.OrdinalIgnoreCase);

    /// <summary><paramref name="dir"/> is that folder or a parent of it.</summary>
    private static bool Holds(string dir, string other) => Same(dir, other) || Proc.IsUnder(other, dir);

    private static string Full(string p) => Path.TrimEndingDirectorySeparator(Path.GetFullPath(p));

    /// <summary>The path with every link in it followed.</summary>
    private static string Real(string path, int links = 0)
    {
        try
        {
            var cur = Path.GetPathRoot(path) ?? "";
            foreach (var part in path[cur.Length..].Split(new[] { Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar }, StringSplitOptions.RemoveEmptyEntries))
            {
                cur = Path.Combine(cur, part);
                if (Directory.Exists(cur) && new DirectoryInfo(cur).ResolveLinkTarget(true) is { } t)
                    cur = links < 20 ? Real(t.FullName, links + 1) : t.FullName;   // the way to the target can hold links too
            }
            return Path.TrimEndingDirectorySeparator(cur);
        }
        catch { return path; }
    }

    /// <summary>Delete a folder with everything in it. Links inside it are removed, not followed.</summary>
    public static void DeleteFolder(string dir)
    {
        for (var attempt = 0; ; attempt++)
        {
            try { Directory.Delete(dir, true); return; }
            catch (DirectoryNotFoundException) { return; }
            catch (UnauthorizedAccessException) when (attempt == 0) { ClearReadOnly(new DirectoryInfo(dir)); }   // git marks its files read-only
            catch (Exception e) when (attempt < 5 && e is IOException or UnauthorizedAccessException) { Thread.Sleep(400); }
        }
    }

    private static void ClearReadOnly(DirectoryInfo d)
    {
        foreach (var f in d.EnumerateFileSystemInfos())
        {
            if ((f.Attributes & FileAttributes.ReparsePoint) != 0) continue;
            if ((f.Attributes & FileAttributes.ReadOnly) != 0) f.Attributes &= ~FileAttributes.ReadOnly;
            if (f is DirectoryInfo sub) ClearReadOnly(sub);
        }
    }
}
