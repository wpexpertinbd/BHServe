using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// BHServe's part of a php.ini. The defaults are written ONCE and marked; from then on the file belongs to the
/// user, and a start, restart or update leaves every value as it is. Text in, text out, so it can be tested.
/// </summary>
public static class PhpIni
{
    public const string Marker = "; BHServe defaults applied - this file is yours now, BHServe keeps your changes";

    /// <summary>Generous uploads + performance (OPcache/realpath).</summary>
    public static readonly (string key, string val)[] Defaults =
    {
        // generous local-dev limits
        ("upload_max_filesize", "2048M"),
        ("post_max_size",       "2048M"),
        ("memory_limit",        "1024M"),
        ("max_execution_time",  "600"),
        ("max_input_time",      "600"),
        ("max_file_uploads",    "50"),
        // max_input_vars: PHP's default 1000 truncates big POSTs — phpMyAdmin's DB export/import
        // pages on a many-table DB (Blesta ~400 tables) exceed 1000 form fields → the POST is
        // silently cut → phpMyAdmin dies with "Internal error: TypeError". 10000 matches the Linux
        // FPM pools; also helps big WP option/settings forms. (2026-07-28.)
        ("max_input_vars",      "10000"),
        // ⚠️ display_startup_errors should be Off. The Apache backend runs php-cgi in CGI mode
        // (mod_actions), where a PHP startup warning (e.g. a missing/failed zend_extension) is
        // printed to stdout BEFORE the HTTP headers → Apache "malformed header: <br />" → 500 on
        // EVERY request. FastCGI (nginx) tolerates it (worker-startup noise), so the site "works on
        // nginx, 500s on Apache". Off = startup issues go to the error log, never into the response.
        ("display_startup_errors", "Off"),
        // realpath cache — WordPress includes hundreds of files; Windows file stat is slow
        ("realpath_cache_size", "4096k"),
        ("realpath_cache_ttl",  "600"),
        // OPcache — caches compiled PHP so each request doesn't recompile all of WP (huge on Windows)
        ("opcache.enable",                 "1"),
        ("opcache.enable_cli",             "0"),
        ("opcache.memory_consumption",     "256"),
        ("opcache.interned_strings_buffer","16"),
        ("opcache.max_accelerated_files",  "20000"),
        ("opcache.validate_timestamps",    "1"),   // still picks up file edits...
        ("opcache.revalidate_freq",        "2"),   // ...but only re-stats every 2s
        // JIT stays OFF: tracing JIT on Windows php-cgi crashes workers (0xc0000005 mid-request → 502)
        // under real apps (PHP 8.4 + Filament/Livewire, 2026-07-20). It only ever ran on versions
        // without ionCube anyway (the loader force-disables JIT), and its gain for web apps is minor —
        // opcache itself is the real win. Stability > JIT.
        ("opcache.jit",                    "disable"),
        ("opcache.jit_buffer_size",        "0"),
    };

    /// <summary>The value PHP uses (the last active line wins), or null when none is active.</summary>
    public static string? Get(string text, string key)
    {
        var m = Regex.Matches(text, $@"(?m)^[ \t]*{Regex.Escape(key)}[ \t]*=([^\r\n;]*)");
        return m.Count == 0 ? null : m[^1].Groups[1].Value.Trim().Trim('"').Trim();
    }

    // All lines of the key, commented ones too: php.ini often has a key twice, and PHP uses the last one.
    private static string Set(string text, string key, string val)
    {
        var rx = new Regex($@"(?m)^[ \t]*;?[ \t]*{Regex.Escape(key)}[ \t]*=[^\r\n]*");
        return rx.IsMatch(text) ? rx.Replace(text, _ => $"{key} = {val}") : text.TrimEnd() + $"\n{key} = {val}\n";
    }

    /// <summary>Up to 2.0.2 every start wrote all the defaults again, so a file that has nearly all of them is one
    /// BHServe already set up; what differs in it is the user's own.</summary>
    private static bool SetUpBefore(string text) => Defaults.Count(d => Get(text, d.key) == d.val) >= Defaults.Length / 2;

    /// <param name="hasExt">is there an extension DLL with this name (opcache, pgsql…)?</param>
    /// <param name="folders">key → a folder that exists, for sessions, uploads and temporary files</param>
    /// <param name="caBundle">the certificate file, or null when there is none yet</param>
    /// <param name="exists">does this folder or file exist?</param>
    public static string Apply(string text, Func<string, bool> hasExt, IEnumerable<(string key, string folder)> folders,
                               string? caBundle, Func<string, bool> exists)
    {
        if (!text.Contains(Marker))
        {
            var before = SetUpBefore(text);
            foreach (var (key, val) in Defaults)
                if (!before || Get(text, key) is null) text = Set(text, key, val);

            // OPcache is a Zend extension, off in php.ini-development — every request then compiles all PHP again.
            if (hasExt("opcache") && !Regex.IsMatch(text, @"(?m)^[ \t]*zend_extension[ \t]*=[ \t]*""?(php_)?opcache"))
            {
                var rx = new Regex(@"(?m)^[ \t]*;[ \t]*zend_extension[ \t]*=[ \t]*opcache[^\r\n]*");
                text = rx.IsMatch(text) ? rx.Replace(text, "zend_extension=opcache", 1) : text.TrimEnd() + "\nzend_extension=opcache\n";
            }
            // PostgreSQL support ships with PHP but was off in builds installed before 2.0.1 (Adminer and sites need it).
            foreach (var ext in new[] { "pgsql", "pdo_pgsql" })
                if (hasExt(ext)) text = Regex.Replace(text, $@"(?m)^;extension={ext}(?=\r?$)", $"extension={ext}");
            text = text.TrimEnd() + $"\n{Marker}\n";
        }

        // Some builds (seen on 8.5) have no opcache DLL, and the line then prints "Failed loading Zend extension" on
        // every start, which breaks every Apache site (see display_startup_errors).
        if (!hasExt("opcache"))
            text = Regex.Replace(text, @"(?m)^([ \t]*)(zend_extension[ \t]*=[ \t]*""?(php_)?opcache)", "$1;$2");

        // Paths are filled in when there is none, or one that does not exist (another computer, a Linux /tmp).
        bool Bad(string? v) => string.IsNullOrEmpty(v) || IsPath(v) && !exists(v);
        foreach (var (key, folder) in folders)
            if (Bad(Get(text, key))) text = Set(text, key, $"\"{folder.Replace('\\', '/')}\"");
        // Windows PHP has no certificate list of its own: without one every https call fails (curl error 60).
        if (caBundle is not null)
            foreach (var key in new[] { "curl.cainfo", "openssl.cafile" })
                if (Bad(Get(text, key))) text = Set(text, key, $"\"{caBundle.Replace('\\', '/')}\"");
        return text;
    }

    // C:\x, C:/x, /tmp — but not tcp://127.0.0.1:6379
    private static bool IsPath(string v) => Regex.IsMatch(v, @"^([A-Za-z]:)?[\\/][^;]*$") && !v.Contains("://");

    /// <summary>The user's php.ini for a new build of the same PHP version: extensions the new build does not have are
    /// switched off, because PHP would complain about them on every start.</summary>
    public static string ForNewBuild(string text, Func<string, bool> hasExt) =>
        Regex.Replace(text, @"(?m)^([ \t]*)((?:zend_)?extension[ \t]*=[ \t]*""?([A-Za-z0-9_.]+)""?[ \t]*(;[^\r\n]*)?)(?=\r?$)", m =>
        {
            var name = m.Groups[3].Value;
            if (name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase)) name = name[..^4];
            if (name.StartsWith("php_", StringComparison.OrdinalIgnoreCase)) name = name[4..];
            return hasExt(name) ? m.Value : $"{m.Groups[1].Value};{m.Groups[2].Value}";
        });

    // ── files ───────────────────────────────────────────────────────────────────
    public static Func<string, bool> ExtIn(string phpDir) => name =>
        File.Exists(Path.Combine(phpDir, "ext", $"php_{name}.dll")) || File.Exists(Path.Combine(phpDir, "ext", $"{name}.dll"));

    /// <summary>Bring the php.ini of a build up to date (see Apply). Never throws: PHP also runs without it.</summary>
    public static void Prepare(string phpDir, string caBundle)
    {
        try
        {
            var ini = Path.Combine(phpDir, "php.ini");
            if (!File.Exists(ini)) return;
            // Without these PHP uses the TEMP of its process, which can be missing or not writable.
            var sessions = Path.Combine(Paths.Tmp, "php-sessions");
            Directory.CreateDirectory(sessions);
            var text = File.ReadAllText(ini);
            var now = Apply(text, ExtIn(phpDir),
                new[] { ("session.save_path", sessions), ("upload_tmp_dir", Paths.Tmp), ("sys_temp_dir", Paths.Tmp) },
                File.Exists(caBundle) ? caBundle : null, p => Directory.Exists(p) || File.Exists(p));
            if (now != text) _ = new FileChange(new Dictionary<string, string?> { [ini] = now });
        }
        catch { }
    }

    /// <summary>Take the user's php.ini and own extensions along into a new build of the same PHP version.</summary>
    public static void CarryOver(string oldDir, string newDir)
    {
        var ini = Path.Combine(oldDir, "php.ini");
        if (!File.Exists(ini)) return;
        void Missing(string from, string to, Func<string, bool> want)
        {
            if (!Directory.Exists(from)) return;
            Directory.CreateDirectory(to);
            foreach (var f in Directory.EnumerateFiles(from, "*.dll"))
            {
                var dest = Path.Combine(to, Path.GetFileName(f));
                if (want(Path.GetFileName(f)) && !File.Exists(dest)) File.Copy(f, dest);
            }
        }
        Missing(Path.Combine(oldDir, "ext"), Path.Combine(newDir, "ext"), _ => true);
        // Libraries those extensions need. (Not PHP's own icu files, which have their version in the name.)
        Missing(oldDir, newDir, n => !n.StartsWith("icu", StringComparison.OrdinalIgnoreCase));
        File.WriteAllText(Path.Combine(newDir, "php.ini"), ForNewBuild(File.ReadAllText(ini), ExtIn(newDir)));
    }
}
