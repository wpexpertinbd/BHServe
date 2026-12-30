using System.IO.Compression;
using System.Text.Json;

namespace BHServe.Core;

/// <summary>
/// Fetches portable Windows builds into <c>bin\&lt;tool&gt;\…</c> — the Windows analog of
/// the mac engine's <c>brew install</c>. No package manager: we pull the official
/// portable zips/exes and extract them ourselves.
/// </summary>
public static class Downloader
{
    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromMinutes(15) };
    private const string NginxPinned = "1.27.4";
    private const string MysqlPinned = "9.7.1";        // latest Oracle MySQL innovation (keeps --initialize-insecure)

    // ── downloads go through Windows' built-in, Microsoft-SIGNED tools ───────────────
    // curl.exe fetches files and tar.exe extracts them, so the process that pulls
    // executables off the internet and writes them to disk is curl/tar (trusted),
    // NOT bhserve.exe. That keeps antivirus behavioral scanners from flagging bhserve
    // as a "dropper" — without bundling and without a code-signing certificate.
    private static string CurlExe => Path.Combine(Environment.SystemDirectory, "curl.exe");
    private static string TarExe  => Path.Combine(Environment.SystemDirectory, "tar.exe");
    private const string UA = "BHServe/0.1 (+https://github.com/wpexpertinbd/BHServe)";

    // ArgumentList (not a single string) so every arg is escaped by the runtime — a URL or path
    // can never break out and inject extra curl/tar flags.
    private static void Shell(string exe, params string[] args)
    {
        var psi = new System.Diagnostics.ProcessStartInfo
        {
            FileName = exe,
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        var (code, _, err) = Proc.Capture(psi, timeoutSeconds: 1800, dialogs: true);
        if (code != 0) throw new InvalidOperationException($"{Path.GetFileName(exe)} failed ({code}): {err.Trim()}");
    }

    /// <summary>The new engine does it (crates/bhserve-core/src/win_get.rs). False: it is not there or can't run, and the
    /// code below, which is that of before 2.5, does it.</summary>
    private static bool New(params string[] words)
    {
        if (NewEngine.Get(BeforeSwap, OnProgress, words) is not { } a) return false;
        return a.Ok ? true : throw new InvalidOperationException(a.Why);
    }
    private static string Made(string? exe, string name) =>
        exe ?? throw new InvalidOperationException($"{name} is not there after the install (removed by an antivirus?)");

    /// <summary>Live download progress (0–100), set by the host during a tracked install.</summary>
    public static Action<double>? OnProgress;

    /// <summary>Download a file to <paramref name="dest"/> via the signed system curl.exe, reporting
    /// live progress (curl's --progress-bar on stderr is parsed for the percentage).</summary>
    private static Task CurlTo(string url, string dest, string? ua = UA)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(dest)!);
        var psi = new System.Diagnostics.ProcessStartInfo
        {
            FileName = CurlExe, UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true,
        };
        // --progress-bar (instead of -s) gives a parseable "####  45.2%" on stderr.
        var args = new List<string> { "-fL", "--progress-bar", "--show-error", "--retry", "5", "--retry-delay", "2",
                                      "--speed-limit", "2048", "--speed-time", "20", "--connect-timeout", "30" };
        // Some CDNs (notably dev.mysql.com) 403 our custom User-Agent but serve curl's default fine,
        // so callers can pass ua: null to send no -A and let curl use its own UA.
        if (!string.IsNullOrEmpty(ua)) { args.Add("-A"); args.Add(ua); }
        args.Add("-o"); args.Add(dest); args.Add(url);
        foreach (var a in args) psi.ArgumentList.Add(a);

        var p = System.Diagnostics.Process.Start(psi)!;
        var tail = new System.Text.StringBuilder();
        var buf = new char[256];
        int n;
        while ((n = p.StandardError.Read(buf, 0, buf.Length)) > 0)
        {
            tail.Append(buf, 0, n);
            if (tail.Length > 4000) tail.Remove(0, tail.Length - 1000);   // keep the tail only
            var m = System.Text.RegularExpressions.Regex.Matches(tail.ToString(), @"(\d+(?:\.\d+)?)%");
            if (m.Count > 0 && double.TryParse(m[^1].Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture, out var pct))
                OnProgress?.Invoke(pct);
        }
        p.WaitForExit();
        if (p.ExitCode != 0)
            throw new InvalidOperationException($"curl failed ({p.ExitCode}): {tail.ToString().Trim()}");
        if (!File.Exists(dest) || new FileInfo(dest).Length == 0)
            throw new InvalidOperationException($"download produced no file: {url}");
        return Task.CompletedTask;
    }

    /// <summary>Public wrapper over the curl-based downloader for callers outside this class
    /// (VcRedist). Same guarantees: the SIGNED system curl.exe does the fetch, HTTPS only, and the
    /// file lands in BHServe's tmp — so bhserve.exe is never the process that writes an exe to disk.</summary>
    public static async Task<string> DownloadPublic(string url, string fileName)
    {
        if (!url.StartsWith("https://", StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException("refusing a non-HTTPS download: " + url);
        return await DownloadToTmp(url, fileName);
    }

    private static async Task<string> DownloadToTmp(string url, string fileName, string? ua = UA)
    {
        var dest = Path.Combine(Paths.Tmp, fileName);
        await CurlTo(url, dest, ua);
        return dest;
    }

    /// <summary>Extract a zip via the signed system tar.exe (so tar, not bhserve, creates the exes).
    /// Junk helper exes that trip generic AV heuristics (e.g. mingw's sizes.exe) are excluded so
    /// they never touch disk and can't be flagged.</summary>
    private static void ExtractZip(string zip, string destDir)
    {
        Directory.CreateDirectory(destDir);
        // bsdtar: --exclude must precede -f, and its * does NOT cross '/', so match the basename.
        Shell(TarExe, "--exclude", "sizes.exe", "-xf", zip, "-C", destDir);
    }

    /// <summary>Called right before an installed tool is replaced: its processes have to end, or Windows keeps the files locked.</summary>
    public static Action? BeforeSwap { get => _beforeSwap.Value; set => _beforeSwap.Value = value; }
    /// <summary>Of this operation only: the app can run two at once.</summary>
    private static readonly AsyncLocal<Action?> _beforeSwap = new();

    /// <summary>Install or update a tool: the new files are made beside the old ones, checked, and only then take
    /// their place. When any step fails the old ones stay (or come back).</summary>
    /// <param name="exe">the program that must be in it</param>
    /// <param name="versionArg">what makes it print its version: the test run before it replaces a working one</param>
    /// <param name="fill">puts the new files into the given folder</param>
    public static void Replace(string dir, string exe, string versionArg, Action<string> fill)
    {
        string fresh = dir + ".new", old = dir + ".old";
        // An update that was cut off between its two renames.
        if (!Directory.Exists(dir) && Directory.Exists(old)) Directory.Move(old, dir);
        if (Directory.Exists(fresh)) Directory.Delete(fresh, true);
        var update = Directory.Exists(dir);
        try
        {
            Directory.CreateDirectory(fresh);
            fill(fresh);
            var program = Directory.EnumerateFiles(fresh, exe, SearchOption.AllDirectories).FirstOrDefault()
                          ?? throw new InvalidOperationException($"{exe} is not in the download (incomplete, or removed by an antivirus)");
            if (update)
            {
                var (code, o, e) = Proc.Capture(program, versionArg);
                if (code != 0) throw new InvalidOperationException($"the new {exe} does not run, the installed one stays: {(o + e).Trim()}");
                BeforeSwap?.Invoke();
                if (Directory.Exists(old)) Directory.Delete(old, true);
                MoveDir(dir, old);
            }
            try { MoveDir(fresh, dir); }
            catch when (update) { MoveDir(old, dir); throw; }
        }
        finally { try { if (Directory.Exists(fresh)) Directory.Delete(fresh, true); } catch { } }
        try { if (Directory.Exists(old)) Directory.Delete(old, true); } catch { }
    }

    /// <summary>An antivirus often still reads files that were just written or ended: a few tries.</summary>
    private static void MoveDir(string from, string to)
    {
        for (var i = 0; ; i++)
            try { Directory.Move(from, to); return; }
            catch (Exception e) when (i < 10 && e is IOException or UnauthorizedAccessException) { System.Threading.Thread.Sleep(500); }
    }

    /// <summary>The same for a tool that is one file.</summary>
    private static async Task ReplaceFile(string url, string dest)
    {
        var fresh = dest + ".new";
        try
        {
            await CurlTo(url, fresh);
            if (File.Exists(dest)) BeforeSwap?.Invoke();
            File.Move(fresh, dest, true);
        }
        finally { try { File.Delete(fresh); } catch { } }
    }

    /// <summary>Settings a user (or BHServe) put into the server's own folder come along to the new version.</summary>
    private static void KeepMyIni(string oldDir, string newDir)
    {
        if (!Directory.Exists(oldDir) || Directory.EnumerateFiles(oldDir, "my.ini", SearchOption.AllDirectories).FirstOrDefault() is not { } ini) return;
        if (Directory.EnumerateFiles(newDir, "mysqld.exe", SearchOption.AllDirectories).FirstOrDefault() is not { } exe) return;
        File.Copy(ini, Path.Combine(Path.GetDirectoryName(Path.GetDirectoryName(exe)!)!, "my.ini"), true);
    }

    /// <summary>Delete every *.exe under <paramref name="dir"/> except the named keepers (case-insensitive).</summary>
    private static void PruneExes(string dir, params string[] keep)
    {
        try
        {
            foreach (var f in Directory.EnumerateFiles(dir, "*.exe", SearchOption.AllDirectories))
                if (!keep.Contains(Path.GetFileName(f), StringComparer.OrdinalIgnoreCase))
                    try { File.Delete(f); } catch { }
        }
        catch { }
    }

    /// <summary>Install nginx — resolves the latest version from nginx.org, pin as fallback. Only the
    /// binaries in bin\nginx are replaced; the running config lives in Home\nginx and is regenerated
    /// on every Start, so an update never loses site config.</summary>
    public static async Task<string> InstallNginx()
    {
        if (New("install", "nginx")) return Made(Tools.NginxExe(), "nginx.exe");
        var ver = await LatestNginx();
        try { return DoInstallNginx(ver); }
        catch when (ver != NginxPinned && Tools.NginxExe() is null) { return DoInstallNginx(NginxPinned); }
    }

    private static async Task<string> LatestNginx()
    {
        try
        {
            var html = await ApiGet("https://nginx.org/en/download.html");
            var best = System.Text.RegularExpressions.Regex.Matches(html, @"nginx-(\d+\.\d+\.\d+)")
                .Select(m => m.Groups[1].Value).OrderByDescending(Vparse).FirstOrDefault();
            return best ?? NginxPinned;
        }
        catch { return NginxPinned; }
    }

    private static string DoInstallNginx(string ver)
    {
        var url = $"https://nginx.org/download/nginx-{ver}.zip";
        var zip = DownloadToTmp(url, $"nginx-{ver}.zip").GetAwaiter().GetResult();
        var dir = Path.Combine(Paths.Bin, "nginx");
        Replace(dir, "nginx.exe", "-v", d => ExtractZip(zip, d));
        return Tools.NginxExe() ?? throw new InvalidOperationException("nginx.exe not found after extract");
    }

    public static async Task<string> InstallPhp(string version)
    {
        if (New("install", "php", version)) return Made(Tools.PhpCgiExe(version), "php-cgi.exe");
        // Resolve the current patch + the NTS x64 zip path from the official manifest.
        var json = await Http.GetStringAsync("https://windows.php.net/downloads/releases/releases.json");
        using var doc = JsonDocument.Parse(json);
        if (!doc.RootElement.TryGetProperty(version, out var branch))
            throw new InvalidOperationException($"PHP {version} not in releases.json (try an active branch)");

        string? relPath = null;
        foreach (var prop in branch.EnumerateObject())
        {
            // keys look like "nts-vs16-x64", "nts-vs17-x64", "ts-vs16-x64", …
            if (prop.Name.StartsWith("nts-") && prop.Name.EndsWith("-x64") &&
                prop.Value.TryGetProperty("zip", out var zipEl) &&
                zipEl.TryGetProperty("path", out var pathEl))
            {
                relPath = pathEl.GetString();
                break;
            }
        }
        if (relPath is null)
            throw new InvalidOperationException($"no NTS x64 build listed for PHP {version}");

        var zip = await DownloadToTmp($"https://windows.php.net/downloads/releases/{relPath}", relPath);
        var dest = Path.Combine(Paths.Bin, "php", version);
        Replace(dest, "php.exe", "-v", d =>
        {
            ExtractZip(zip, d);
            if (!File.Exists(Path.Combine(d, "php-cgi.exe"))) throw new InvalidOperationException("php-cgi.exe is not in the download");
            PhpIni.CarryOver(dest, d);
            SeedPhpIni(d);
        });
        return Tools.PhpCgiExe(version) ?? throw new InvalidOperationException("php-cgi.exe not found after extract");
    }

    /// <summary>If the build ships only php.ini-development, copy it to php.ini (php-cgi needs one).</summary>
    private static void SeedPhpIni(string phpDir)
    {
        var ini = Path.Combine(phpDir, "php.ini");
        if (File.Exists(ini)) return;
        var seed = Path.Combine(phpDir, "php.ini-development");
        if (File.Exists(seed))
        {
            var text = File.ReadAllText(seed);
            // enable the extensions BHServe sites commonly need
            text = text.Replace(";extension_dir = \"ext\"", "extension_dir = \"ext\"");
            foreach (var ext in new[] { "curl", "mbstring", "openssl", "mysqli", "pdo_mysql", "pgsql", "pdo_pgsql", "gd", "fileinfo", "zip", "intl", "exif" })
                text = text.Replace($";extension={ext}", $"extension={ext}");
            File.WriteAllText(ini, text);
        }
    }

    public static async Task<string> InstallMkcert()
    {
        if (New("install", "mkcert")) return Made(Tools.MkcertExe(), "mkcert.exe");
        // Latest mkcert release asset for windows amd64; the pin covers GitHub's lookup being unavailable.
        string url;
        try { url = await GithubAsset("FiloSottile/mkcert", n => n.Contains("windows-amd64")); }
        catch { url = "https://github.com/FiloSottile/mkcert/releases/download/v1.4.4/mkcert-v1.4.4-windows-amd64.exe"; }
        var dir = Path.Combine(Paths.Bin, "mkcert");
        var dest = Path.Combine(dir, "mkcert.exe");
        await ReplaceFile(url, dest);
        return dest;
    }

    private static async Task<string> GithubAsset(string repo, Func<string, bool> match)
    {
        try { return await GithubAssetApi(repo, match); }
        catch (HttpRequestException) { return await GithubAssetWeb(repo, match); }
    }

    /// <summary>The same lookup through github.com's own release pages. The API allows only 60 requests an
    /// hour per network, so behind a shared address it can be used up before BHServe asks once.</summary>
    private static async Task<string> GithubAssetWeb(string repo, Func<string, bool> match)
    {
        var tags = new List<string>();
        using (var latest = await Http.GetAsync($"https://github.com/{repo}/releases/latest"))   // redirects to /releases/tag/<tag>
            if (latest.RequestMessage?.RequestUri?.AbsolutePath is { } path && path.Contains("/releases/tag/"))
                tags.Add(path[(path.IndexOf("/releases/tag/") + 14)..]);
        if (tags.Count == 0)   // only pre-releases
            foreach (System.Text.RegularExpressions.Match m in System.Text.RegularExpressions.Regex.Matches(
                         await Http.GetStringAsync($"https://github.com/{repo}/releases"), "/releases/tag/([^\"?#&]+)\""))
                if (!tags.Contains(m.Groups[1].Value)) tags.Add(m.Groups[1].Value);
        foreach (var tag in tags.Take(5))
            foreach (System.Text.RegularExpressions.Match m in System.Text.RegularExpressions.Regex.Matches(
                         await Http.GetStringAsync($"https://github.com/{repo}/releases/expanded_assets/{tag}"),
                         $"href=\"(/{System.Text.RegularExpressions.Regex.Escape(repo)}/releases/download/[^\"]+)\""))
            {
                var href = System.Net.WebUtility.HtmlDecode(m.Groups[1].Value);
                if (match(Uri.UnescapeDataString(href[(href.LastIndexOf('/') + 1)..]))) return "https://github.com" + href;
            }
        throw new InvalidOperationException($"no matching download in {repo} releases");
    }

    private static async Task<string> GithubAssetApi(string repo, Func<string, bool> match)
    {
        // /releases/latest 404s when every release is marked pre-release (e.g. nono303/memcached),
        // so fall back to the full releases list and scan newest-first.
        string json;
        try { json = await Http.GetStringAsync($"https://api.github.com/repos/{repo}/releases/latest"); }
        catch (HttpRequestException) { json = "[]"; }

        using (var doc = JsonDocument.Parse(json))
            if (doc.RootElement.ValueKind == JsonValueKind.Object && doc.RootElement.TryGetProperty("assets", out var a1))
                foreach (var a in a1.EnumerateArray())
                    if (match(a.GetProperty("name").GetString() ?? "")) return a.GetProperty("browser_download_url").GetString()!;

        var list = await Http.GetStringAsync($"https://api.github.com/repos/{repo}/releases?per_page=20");
        using var doc2 = JsonDocument.Parse(list);
        foreach (var rel in doc2.RootElement.EnumerateArray())
            if (rel.TryGetProperty("assets", out var a2))
                foreach (var a in a2.EnumerateArray())
                    if (match(a.GetProperty("name").GetString() ?? "")) return a.GetProperty("browser_download_url").GetString()!;

        throw new InvalidOperationException($"no matching asset in {repo} releases");
    }

    public static async Task<string> InstallMailpit()
    {
        if (New("install", "mailpit")) return Made(Tools.MailpitExe(), "mailpit.exe");
        var url = await GithubAsset("axllent/mailpit",
            n => n.Contains("windows", StringComparison.OrdinalIgnoreCase) && n.Contains("amd64") && n.EndsWith(".zip"));
        var zip = await DownloadToTmp(url, "mailpit.zip");
        var dir = Path.Combine(Paths.Bin, "mailpit");
        Replace(dir, "mailpit.exe", "--help", d => ExtractZip(zip, d));
        return Tools.MailpitExe() ?? throw new InvalidOperationException("mailpit.exe not found after extract");
    }

    // Pins are the OFFLINE FALLBACK only. Install/Update resolve the real latest from the
    // vendors' own release APIs, so when MariaDB 13 / MySQL 9.8 ship, "Reinstall (update)"
    // picks them up automatically — no code change needed. The pin is used only if the API
    // is unreachable.
    private const string MariadbPinned = "12.3.2";

    /// <summary>A short-timeout client for the tiny version-resolution API calls (the download
    /// client has a 15-min timeout that's wrong for a quick JSON GET).</summary>
    private static readonly HttpClient ApiHttp = new() { Timeout = TimeSpan.FromSeconds(12) };

    private static async Task<string> ApiGet(string url)
    {
        using var req = new HttpRequestMessage(HttpMethod.Get, url);
        req.Headers.TryAddWithoutValidation("User-Agent", UA);
        using var resp = await ApiHttp.SendAsync(req);
        resp.EnsureSuccessStatusCode();
        return await resp.Content.ReadAsStringAsync();
    }

    private static Version Vparse(string s) => Version.TryParse(s, out var v) ? v : new Version(0, 0);

    /// <summary>Latest MariaDB STABLE point release from the official release API; pin on failure.</summary>
    private static async Task<string> LatestMariadb()
    {
        try
        {
            using var idx = JsonDocument.Parse(await ApiGet("https://downloads.mariadb.org/rest-api/mariadb/"));
            string? major = null;
            foreach (var mr in idx.RootElement.GetProperty("major_releases").EnumerateArray())
                if (mr.GetProperty("release_status").GetString() == "Stable") { major = mr.GetProperty("release_id").GetString(); break; }
            if (major is null) return MariadbPinned;
            using var rel = JsonDocument.Parse(await ApiGet($"https://downloads.mariadb.org/rest-api/mariadb/{major}/"));
            var latest = rel.RootElement.GetProperty("releases").EnumerateObject()
                            .Select(p => p.Name).OrderByDescending(Vparse).FirstOrDefault();
            return latest ?? MariadbPinned;
        }
        catch { return MariadbPinned; }
    }

    /// <summary>Latest MySQL GA point release (endoflife.date catalog); pin on failure.</summary>
    private static async Task<string> LatestMysql()
    {
        try
        {
            using var doc = JsonDocument.Parse(await ApiGet("https://endoflife.date/api/mysql.json"));
            var latest = doc.RootElement.EnumerateArray()
                .Select(c => c.TryGetProperty("latest", out var l) ? l.GetString() : null)
                .Where(s => !string.IsNullOrEmpty(s))
                .OrderByDescending(s => Vparse(s!)).FirstOrDefault();
            return latest ?? MysqlPinned;
        }
        catch { return MysqlPinned; }
    }

    /// <summary>Download MariaDB (portable winx64 zip) into bin\mariadb — latest stable, pin fallback.
    /// Only the bin\mariadb binaries are replaced; the data dir (data-mariadb) is left untouched, so
    /// existing databases survive an update.</summary>
    public static async Task<string> InstallMariadb()
    {
        if (New("install", "mariadb")) return Made(Tools.MysqldExe("mariadb"), "mysqld.exe");
        var ver = await LatestMariadb();
        try { return DoInstallMariadb(ver); }
        catch when (ver != MariadbPinned && Tools.MysqldExe("mariadb") is null) { return DoInstallMariadb(MariadbPinned); }   // bad/missing winx64 zip → known-good pin
    }

    private static string DoInstallMariadb(string ver)
    {
        var url = $"https://archive.mariadb.org/mariadb-{ver}/winx64-packages/mariadb-{ver}-winx64.zip";
        var zip = DownloadToTmp(url, "mariadb.zip").GetAwaiter().GetResult();
        var dir = Path.Combine(Paths.Bin, "mariadb");
        Replace(dir, "mysqld.exe", "--version", d => { ExtractZip(zip, d); KeepMyIni(dir, d); });   // programs only: the data has its own folder
        // Validate the engine we just installed (NOT the ambiguous MysqldExe(), which prefers MariaDB
        // and would mask a failed extract when the other engine is present).
        return Tools.MysqldExe("mariadb")
            ?? throw new InvalidOperationException("MariaDB mysqld.exe not found after extract (download blocked by antivirus, or incomplete).");
    }

    /// <summary>Download Oracle MySQL (portable winx64 zip) into bin\mysql — latest GA, pin fallback.
    /// Replaces only the bin\mysql binaries; the data dir is untouched so databases survive.</summary>
    public static async Task<string> InstallDb()
    {
        if (New("install", "mysql")) return Made(Tools.MysqldExe("mysql"), "mysqld.exe");
        var ver = await LatestMysql();
        try { return DoInstallDb(ver); }
        catch when (ver != MysqlPinned && Tools.MysqldExe("mysql") is null) { return DoInstallDb(MysqlPinned); }
    }

    private static string DoInstallDb(string ver)
    {
        // dev.mysql.com/get/ 302-redirects to the CDN; curl follows it. Series subdir (MySQL-9.7)
        // is derived from the version.
        var series = string.Join('.', ver.Split('.').Take(2));
        var url = $"https://dev.mysql.com/get/Downloads/MySQL-{series}/mysql-{ver}-winx64.zip";
        // dev.mysql.com's CDN 403s our custom User-Agent (but serves curl's default UA) — send no -A.
        var zip = DownloadToTmp(url, "mysql.zip", ua: null).GetAwaiter().GetResult();
        var dir = Path.Combine(Paths.Bin, "mysql");
        Replace(dir, "mysqld.exe", "--version", d => { ExtractZip(zip, d); KeepMyIni(dir, d); });
        // Validate MySQL specifically (NOT the ambiguous MysqldExe(), which prefers MariaDB and would
        // falsely report success — finding MariaDB's mysqld.exe — when the MySQL extract produced nothing).
        return Tools.MysqldExe("mysql")
            ?? throw new InvalidOperationException("MySQL mysqld.exe not found after extract (download blocked by antivirus, or incomplete).");
    }

    private const string PgPinned = "16.4-1";

    /// <summary>Install PostgreSQL (EDB portable binaries) — latest version via endoflife.date, pin
    /// fallback. NOTE: a major-version bump (e.g. 16 → 18) can't read an existing pgdata in place
    /// (PostgreSQL needs pg_upgrade), so an update is best on a fresh data dir.</summary>
    public static async Task<string> InstallPostgres()
    {
        if (New("install", "postgresql")) return Made(Tools.PostgresExe(), "postgres.exe");
        var ver = await LatestPostgres();
        try { return DoInstallPostgres(ver); }
        catch when (ver != PgPinned && Tools.PostgresExe() is null) { return DoInstallPostgres(PgPinned); }
    }

    private static async Task<string> LatestPostgres()
    {
        try
        {
            using var doc = JsonDocument.Parse(await ApiGet("https://endoflife.date/api/postgresql.json"));
            var latest = doc.RootElement.EnumerateArray()
                .Select(c => c.TryGetProperty("latest", out var l) ? l.GetString() : null)
                .Where(s => !string.IsNullOrEmpty(s)).OrderByDescending(s => Vparse(s!)).FirstOrDefault();
            return latest is null ? PgPinned : $"{latest}-1";   // EDB appends a build number; -1 is the first/standard build
        }
        catch { return PgPinned; }
    }

    private static string DoInstallPostgres(string ver)
    {
        var url = $"https://get.enterprisedb.com/postgresql/postgresql-{ver}-windows-x64-binaries.zip";
        var zip = DownloadToTmp(url, "postgresql.zip").GetAwaiter().GetResult();
        var dir = Path.Combine(Paths.Bin, "postgresql");
        Replace(dir, "postgres.exe", "--version", d => ExtractZip(zip, d));   // → bin\postgresql\pgsql\bin\postgres.exe
        return Tools.PostgresExe() ?? throw new InvalidOperationException("postgres.exe not found after extract");
    }

    // Fallback only — Apache Lounge URLs carry a build date + VS toolset that change over time
    // (it has moved VS17 → VS18), so we scrape the current latest and keep this as last resort.
    private const string ApachePinned = "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.68-260617-Win64-VS18.zip";

    /// <summary>Install Apache (Apache Lounge build) — scrapes the current latest Win64 zip from the
    /// download page (its URLs carry a build date + VS toolset), pin as last resort.</summary>
    public static async Task<string> InstallApache()
    {
        if (New("install", "apache")) return Made(Tools.HttpdExe(), "httpd.exe");
        var url = await LatestApacheUrl() ?? ApachePinned;
        var zip = await DownloadToTmp(url, "httpd.zip");
        var dir = Path.Combine(Paths.Bin, "apache");
        Replace(dir, "httpd.exe", "-v", d => ExtractZip(zip, d));   // → bin\apache\Apache24\bin\httpd.exe
        return Tools.HttpdExe() ?? throw new InvalidOperationException("httpd.exe not found after extract");
    }

    private static async Task<string?> LatestApacheUrl()
    {
        try
        {
            var html = await ApiGet("https://www.apachelounge.com/download/");
            // hrefs look like: VS18/binaries/httpd-2.4.68-260617-Win64-VS18.zip
            var best = System.Text.RegularExpressions.Regex.Matches(
                    html, @"VS\d+/binaries/httpd-2\.4\.\d+-\d+-Win64-VS\d+\.zip",
                    System.Text.RegularExpressions.RegexOptions.IgnoreCase)
                .Select(m => m.Value).Distinct()
                .OrderByDescending(s =>
                {
                    var n = System.Text.RegularExpressions.Regex.Match(s, @"httpd-2\.4\.(\d+)-(\d+)-Win64-VS(\d+)",
                        System.Text.RegularExpressions.RegexOptions.IgnoreCase);
                    // newest by (httpd patch, build date, VS toolset)
                    return (int.Parse(n.Groups[1].Value), long.Parse(n.Groups[2].Value), int.Parse(n.Groups[3].Value));
                })
                .FirstOrDefault();
            return best is null ? null : "https://www.apachelounge.com/download/" + best;
        }
        catch { return null; }
    }

    public static async Task<string> InstallRedis()
    {
        if (New("install", "redis")) return Made(Tools.RedisServerExe(), "redis-server.exe");
        // tporadowski/redis ships Redis-x64-<ver>.zip (redis-server.exe inside)
        var url = await GithubAsset("tporadowski/redis",
            n => n.StartsWith("Redis-x64", StringComparison.OrdinalIgnoreCase) && n.EndsWith(".zip", StringComparison.OrdinalIgnoreCase));
        var zip = await DownloadToTmp(url, "redis.zip");
        var dir = Path.Combine(Paths.Bin, "redis");
        Replace(dir, "redis-server.exe", "--version", d => ExtractZip(zip, d));
        return Tools.RedisServerExe() ?? throw new InvalidOperationException("redis-server.exe not found after extract");
    }

    public static async Task<string> InstallMemcached()
    {
        if (New("install", "memcached")) return Made(Tools.MemcachedExe(), "memcached.exe");
        // jefyt/memcached-windows ships memcached-<ver>-win64-mingw.zip (memcached.exe + mingw deps,
        // no cygwin). Skip the sibling libevent/libressl zips in the same release.
        var url = await GithubAsset("jefyt/memcached-windows",
            n => n.StartsWith("memcached", StringComparison.OrdinalIgnoreCase)
              && n.Contains("win64") && n.EndsWith(".zip", StringComparison.OrdinalIgnoreCase));
        var zip = await DownloadToTmp(url, "memcached.zip");
        var dir = Path.Combine(Paths.Bin, "memcached");
        // The mingw build bundles throwaway helper exes (e.g. sizes.exe) that trip generic
        // AV heuristics. Keep only memcached.exe + its DLLs so nothing junk ships to users.
        Replace(dir, "memcached.exe", "-V", d => { ExtractZip(zip, d); PruneExes(d, keep: "memcached.exe"); });
        return Tools.MemcachedExe() ?? throw new InvalidOperationException("memcached.exe not found after extract");
    }

    public static async Task<string> InstallCloudflared()
    {
        if (New("install", "cloudflared")) return Made(Tools.CloudflaredExe(), "cloudflared.exe");
        var url = await GithubAsset("cloudflare/cloudflared",
            n => n.Equals("cloudflared-windows-amd64.exe", StringComparison.OrdinalIgnoreCase));
        var dest = Path.Combine(Paths.Bin, "cloudflared", "cloudflared.exe");
        await ReplaceFile(url, dest);
        return dest;
    }

    private const string PyVersionPrefix = "cpython-3.13";
    // A pinned, known-good direct CDN URL (release download, NOT api.github.com) — so the common case
    // never touches GitHub's 60/hr/IP rate-limited API. Falls back to the API-resolved latest if this 404s.
    private const string PyPinnedUrl =
        "https://github.com/astral-sh/python-build-standalone/releases/download/20250604/cpython-3.13.4+20250604-x86_64-pc-windows-msvc-install_only.tar.gz";

    /// <summary>Install a portable, relocatable CPython (astral-sh/python-build-standalone — the same
    /// builds uv uses) into bin\python. The "install_only" archive includes pip + venv and needs no
    /// installer/UAC. Download with curl's DEFAULT UA (no custom BHServe UA → avoids any CDN 403).</summary>
    public static async Task<string> InstallPython()
    {
        if (New("install", "python")) return Made(Tools.PythonExe(), "python.exe");
        try { return DoInstallPython(PyPinnedUrl); }                  // pinned direct URL — no API call
        catch
        {
            // fallback: resolve the newest via the API (subject to GitHub's rate limit)
            var url = await GithubAsset("astral-sh/python-build-standalone",
                n => n.StartsWith(PyVersionPrefix, StringComparison.OrdinalIgnoreCase)
                  && n.EndsWith("x86_64-pc-windows-msvc-install_only.tar.gz", StringComparison.OrdinalIgnoreCase));
            return DoInstallPython(url);
        }
    }

    private static string DoInstallPython(string url)
    {
        var tgz = DownloadToTmp(url, "python.tar.gz", ua: null).GetAwaiter().GetResult();
        var dir = Path.Combine(Paths.Bin, "python");
        Replace(dir, "python.exe", "--version", d => { ExtractZip(tgz, d); KeepPythonPackages(dir, d); });   // tar.exe handles .tar.gz too
        return Tools.PythonExe() ?? throw new InvalidOperationException("python.exe not found after extract");
    }

    /// <summary>What the user installed with pip comes along to the new build of the same Python version.</summary>
    public static void KeepPythonPackages(string oldDir, string newDir)
    {
        static string? Home(string d) => !Directory.Exists(d) ? null
            : Path.GetDirectoryName(Directory.EnumerateFiles(d, "python3*.dll", SearchOption.AllDirectories)
                .Where(f => Path.GetFileName(f).Length > "python3.dll".Length).OrderBy(f => f.Length).FirstOrDefault());
        static string Version(string home) => string.Join(",", Directory.EnumerateFiles(home, "python3*.dll").Select(Path.GetFileName).Order());
        if (Home(oldDir) is not { } o || Home(newDir) is not { } n || Version(o) != Version(n)) return;
        foreach (var part in new[] { Path.Combine("Lib", "site-packages"), "Scripts" })
        {
            string from = Path.Combine(o, part), to = Path.Combine(n, part);
            if (!Directory.Exists(from)) continue;
            Directory.CreateDirectory(to);
            // pip itself is newer in the new build; its version folder must not be there twice
            foreach (var d in Directory.GetDirectories(from).Where(d => !Path.GetFileName(d).StartsWith("pip", StringComparison.OrdinalIgnoreCase)))
                if (Path.Combine(to, Path.GetFileName(d)) is var t && !Directory.Exists(t)) CopyDir(d, t);
            foreach (var f in Directory.GetFiles(from))
                if (Path.Combine(to, Path.GetFileName(f)) is var t && !File.Exists(t)) File.Copy(f, t);
        }
    }

    public static async Task<string> InstallFnm()
    {
        if (New("install", "fnm")) return Made(Tools.FnmExe(), "fnm.exe");
        // fnm ships fnm-windows.zip (contains fnm.exe)
        var url = await GithubAsset("Schniz/fnm",
            n => n.Contains("windows", StringComparison.OrdinalIgnoreCase) && n.EndsWith(".zip"));
        var zip = await DownloadToTmp(url, "fnm.zip");
        var dir = Path.Combine(Paths.Bin, "fnm");
        Replace(dir, "fnm.exe", "--version", d => ExtractZip(zip, d));
        return Tools.FnmExe() ?? throw new InvalidOperationException("fnm.exe not found after extract");
    }

    /// <summary>Download + extract the Windows ionCube loaders for a VC build (cached per vc).
    /// We fetch the NON-thread-safe (nonts) bundle because BHServe's php-cgi builds are NTS — its
    /// loader imports php8.dll. The plain `ioncube_loaders_win_<vc>_x86-64.zip` is the TS bundle,
    /// whose loader imports php8ts.dll and fails to load into NTS PHP (LoadLibrary error 126).
    /// Cached under a `nonts-<vc>` dir so an old (TS) `<vc>` cache is never reused.</summary>
    public static async Task<string> InstallIoncube(string vc, bool again = false)
    {
        var dir = Path.Combine(Paths.Bin, "ioncube", $"nonts-{vc}");
        if (!again && Directory.Exists(Path.Combine(dir, "ioncube"))) return dir;   // already extracted
        if (New("ioncube", vc)) return dir;
        var url = $"https://downloads.ioncube.com/loader_downloads/ioncube_loaders_win_nonts_{vc}_x86-64.zip";
        var zip = await DownloadToTmp(url, $"ioncube_nonts_{vc}.zip");
        // A 404 returns an HTML page, not a zip — ExtractZip throws, surfaced to the caller.
        ExtractZip(zip, dir);
        return dir;
    }

    private static void CopyDir(string src, string dst)
    {
        Directory.CreateDirectory(dst);
        foreach (var d in Directory.GetDirectories(src, "*", SearchOption.AllDirectories))
            Directory.CreateDirectory(d.Replace(src, dst));
        foreach (var f in Directory.GetFiles(src, "*", SearchOption.AllDirectories))
            File.Copy(f, f.Replace(src, dst), overwrite: true);
    }

    /// <summary>Download the latest WordPress into <paramref name="root"/> and pre-write wp-config.php.</summary>
    public static async Task InstallWordPress(string root, string db)
    {
        if (New("wordpress", root, db)) return;
        var zip = await DownloadToTmp("https://wordpress.org/latest.zip", "wordpress.zip");
        var tmp = Path.Combine(Paths.Tmp, "wp-extract");
        if (Directory.Exists(tmp)) Directory.Delete(tmp, true);
        ExtractZip(zip, tmp);
        CopyDir(Path.Combine(tmp, "wordpress"), root);   // merge into the (possibly placeholder) root

        var sample = Path.Combine(root, "wp-config-sample.php");
        var cfg = Path.Combine(root, "wp-config.php");
        if (File.Exists(sample) && !File.Exists(cfg))
        {
            var txt = await File.ReadAllTextAsync(sample);
            var rootPw = Config.Load().RootPassword;
            txt = txt.Replace("database_name_here", db)
                     .Replace("username_here", "root")
                     .Replace("'password_here'", $"'{rootPw}'")
                     .Replace("localhost", "127.0.0.1");
            try
            {
                var salts = await Http.GetStringAsync("https://api.wordpress.org/secret-key/1.1/salt/");
                var saltBlock = salts.Trim();
                if (saltBlock.Length > 0)
                    // MatchEvaluator → the replacement is inserted LITERALLY. A plain string replacement
                    // would treat $ in the salts (WP salts include $, and sequences like $', $`, $&) as
                    // .NET substitution patterns and inject parts of the file → broken wp-config.php
                    // ("Parse error: syntax error … in wp-config.php").
                    txt = System.Text.RegularExpressions.Regex.Replace(
                        txt, @"define\(\s*'AUTH_KEY'.*?'NONCE_SALT'[^;]*\);",
                        _ => saltBlock, System.Text.RegularExpressions.RegexOptions.Singleline);
            }
            catch { /* keep sample salts if the API is unreachable */ }
            await File.WriteAllTextAsync(cfg, txt);
        }
    }

    /// <summary>Download + extract the latest phpMyAdmin into <paramref name="root"/> and write config.inc.php.</summary>
    public static async Task InstallPhpMyAdmin(string root)
    {
        RequireOurPhpMyAdmin(root);   // before the download
        if (New("phpmyadmin", root)) return;
        var verJson = await Http.GetStringAsync("https://www.phpmyadmin.net/home_page/version.json");
        using var doc = JsonDocument.Parse(verJson);
        var ver = doc.RootElement.GetProperty("version").GetString()
                  ?? throw new InvalidOperationException("could not resolve phpMyAdmin version");
        var url = $"https://files.phpmyadmin.net/phpMyAdmin/{ver}/phpMyAdmin-{ver}-all-languages.zip";
        var zip = await DownloadToTmp(url, "phpmyadmin.zip");

        var tmp = Path.Combine(Paths.Tmp, "pma-extract");
        if (Directory.Exists(tmp)) Directory.Delete(tmp, true);
        ExtractZip(zip, tmp);
        var inner = Directory.GetDirectories(tmp).FirstOrDefault() ?? tmp;   // phpMyAdmin-<ver>-all-languages\

        SwapPhpMyAdmin(inner, root);
    }

    public static void RequireOurPhpMyAdmin(string root)
    {
        if (Directory.Exists(root) && !File.Exists(Path.Combine(root, "config.sample.inc.php")) && Directory.EnumerateFileSystemEntries(root).Any())
            throw new BhException($"{root} is not BHServe's phpMyAdmin — nothing was changed");
    }

    /// <summary>Put a downloaded phpMyAdmin into place. It is made ready beside the one in use (the download can lie
    /// on another drive), which stays when anything fails. Its config.inc.php comes along: the user may have changed it.</summary>
    public static void SwapPhpMyAdmin(string download, string root)
    {
        RequireOurPhpMyAdmin(root);
        string fresh = root + ".bhserve-new", old = root + ".bhserve-old", config = Path.Combine(root, "config.inc.php");
        foreach (var left in new[] { fresh, old }) if (Directory.Exists(left)) SitePlanner.DeleteFolder(left);
        try
        {
            CopyDir(download, fresh);
            if (File.Exists(config)) File.Copy(config, Path.Combine(fresh, "config.inc.php"), true); else WritePhpMyAdminConfig(fresh);
            var had = Directory.Exists(root);
            if (had) MoveDir(root, old);
            try { MoveDir(fresh, root); }
            catch when (had) { MoveDir(old, root); throw; }
        }
        finally { try { if (Directory.Exists(fresh)) SitePlanner.DeleteFolder(fresh); } catch { } }
        try { if (Directory.Exists(old)) SitePlanner.DeleteFolder(old); } catch { }
    }

    private static void WritePhpMyAdminConfig(string root)
    {
        // config.inc.php: connect to BHServe's MySQL as passwordless root.
        var secret = Convert.ToHexString(System.Security.Cryptography.RandomNumberGenerator.GetBytes(16));
        var allowNoPw = Config.Load().RootPassword.Length == 0 ? "true" : "false";
        File.WriteAllText(Path.Combine(root, "config.inc.php"),
            "<?php\n" +
            $"$cfg['blowfish_secret'] = '{secret}';\n" +
            "$i = 0; $i++;\n" +
            "$cfg['Servers'][$i]['host'] = '127.0.0.1';\n" +
            "$cfg['Servers'][$i]['port'] = '3306';\n" +
            "$cfg['Servers'][$i]['auth_type'] = 'cookie';\n" +
            $"$cfg['Servers'][$i]['AllowNoPassword'] = {allowNoPw};\n");
    }

    /// <summary>Download the latest single-file Adminer to <paramref name="dest"/>.</summary>
    public static async Task InstallAdminer(string dest)
    {
        if (!New("adminer", dest)) await CurlTo("https://www.adminer.org/latest.php", dest);
    }

    /// <summary>The version of phpMyAdmin or Adminer, from the tool's own files. Empty when it can't be read. The api asks
    /// every few seconds, so only the start of each file is looked at.</summary>
    public static string ToolVersion(string name, string root)
    {
        var (file, pattern) = name switch
        {
            "phpmyadmin" => ("package.json", "\"version\": *\"([0-9][0-9.]*)\""),
            "adminer" => ("adminer.php", "@version *([0-9][0-9.]*)"),
            _ => ("", ""),
        };
        if (file == "") return "";
        try
        {
            var head = string.Join("\n", File.ReadLines(Path.Combine(root, file)).Take(name == "adminer" ? 10 : 20));
            return System.Text.RegularExpressions.Regex.Match(head, pattern).Groups[1].Value;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException) { return ""; }
    }

    /// <summary>Adminer's MongoDB driver is a file of its own and must be of the same version as adminer.php:
    /// a wrong one would break the page, so on any doubt there is none.</summary>
    public static async Task InstallAdminerMongo(string root)
    {
        if (New("adminer-mongo", root)) return;
        var dest = Path.Combine(root, "mongo.php");
        try { File.Delete(dest); } catch { }
        var ver = System.Text.RegularExpressions.Regex.Match(File.ReadAllText(Path.Combine(root, "adminer.php")), "VERSION *= *\"([0-9][0-9.]*)\"").Groups[1].Value;
        if (ver == "") throw new InvalidOperationException("unknown Adminer version");
        var fresh = dest + ".new";
        try
        {
            await CurlTo($"https://www.adminer.org/static/download/{ver}/drivers/mongo.php", fresh);
            if (!File.ReadAllText(fresh).Contains("add_driver(\"mongo\"")) throw new InvalidOperationException("the download is not valid");
            File.Move(fresh, dest, true);
        }
        finally { try { File.Delete(fresh); } catch { } }
    }

    private static void CheckSha256(string file, string sha)
    {
        using var s = File.OpenRead(file);
        if (Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(s)).Equals(sha, StringComparison.OrdinalIgnoreCase)) return;
        s.Close(); try { File.Delete(file); } catch { }
        throw new InvalidOperationException($"{Path.GetFileName(file)}: the checksum is wrong — nothing was installed");
    }

    public static async Task InstallMongoExtension(string file, string sha, string destDll)
    {
        if (New("php-mongodb", file, sha, destDll)) return;
        var zip = await DownloadToTmp("https://github.com/mongodb/mongo-php-driver/releases/download/" + file, "php_mongodb.zip");
        CheckSha256(zip, sha);
        var dir = Path.Combine(Paths.Tmp, "php_mongodb");
        if (Directory.Exists(dir)) Directory.Delete(dir, true);
        ExtractZip(zip, dir);
        File.Copy(Directory.EnumerateFiles(dir, "php_mongodb*.dll").First(), destDll, true);   // named after its version in the zip
        try { Directory.Delete(dir, true); File.Delete(zip); } catch { }
    }

    // One series, so an update never jumps to the next major version. The pin covers their list being unavailable.
    private const string MongoSeries = "9.0.";
    private const string MongoPinned = "https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-9.0.9.zip";
    private const string MongoPinnedSha = "ca8fc7941378a7a18aeffcdf02761b13da0d5affc87972354e42fcdb4463efb8";

    /// <summary>MongoDB's official zip (about 1 GB, mostly debug files): only the server is unpacked.</summary>
    public static async Task<string> InstallMongo()
    {
        if (New("install", "mongodb")) return Made(Tools.MongodExe(), "mongod.exe");
        var (url, sha) = (MongoPinned, MongoPinnedSha);
        try
        {
            using var doc = JsonDocument.Parse(await ApiGet("https://downloads.mongodb.org/current.json"));
            foreach (var v in doc.RootElement.GetProperty("versions").EnumerateArray())
            {
                if (!(v.GetProperty("version").GetString() ?? "").StartsWith(MongoSeries)) continue;
                foreach (var d in v.GetProperty("downloads").EnumerateArray())
                    if (d.TryGetProperty("target", out var t) && t.GetString() == "windows" && d.GetProperty("edition").GetString() == "base"
                        && d.GetProperty("archive") is var a && a.GetProperty("url").GetString() is { } u && u.StartsWith("https://fastdl.mongodb.org/"))
                        (url, sha) = (u, a.GetProperty("sha256").GetString()!);
            }
        }
        catch { (url, sha) = (MongoPinned, MongoPinnedSha); }
        var zip = await DownloadToTmp(url, "mongodb.zip");
        try
        {
            CheckSha256(zip, sha);
            var dir = Path.Combine(Paths.Bin, "mongodb");
            Replace(dir, "mongod.exe", "--version", d =>
                Shell(TarExe, "--exclude", "*.pdb", "--exclude", "mongos.exe", "--exclude", "*.ps1", "--exclude", "vc_redist*", "-xf", zip, "-C", d));
        }
        finally { try { File.Delete(zip); } catch { } }
        return Tools.MongodExe() ?? throw new InvalidOperationException("mongod.exe not found after extract");
    }

    static Downloader()
    {
        Http.DefaultRequestHeaders.UserAgent.ParseAdd("BHServe/0.1 (+https://github.com/wpexpertinbd/BHServe)");
    }
}
