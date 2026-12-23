using System.Diagnostics;
using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>
/// MySQL/MariaDB database operations via the bundled <c>mysql.exe</c> client over
/// TCP as passwordless root (the <c>cmd_db</c> analog). System schemas are hidden.
/// </summary>
public static class Database
{
    private static readonly string[] SystemSchemas = { "information_schema", "performance_schema", "mysql", "sys" };

    public static bool HasRootPassword => Config.Load().RootPassword.Length > 0;

    private static string BaseArgs
    {
        get
        {
            return $"-u root -h 127.0.0.1 -P {DbServer.Port} --connect-timeout=5";   // password: MYSQL_PWD (see Mysql)
        }
    }

    /// <summary>Set (or clear, with "") the root@localhost / root@127.0.0.1 password and persist it
    /// so every later connection uses it. Local-dev only.</summary>
    public static void SetRootPassword(string newPw)
    {
        if (!DbServer.Running()) throw new BhException("database server not running — bhserve start mariadb");
        var p = Esc(newPw);
        var sql =
            $"ALTER USER 'root'@'localhost' IDENTIFIED BY '{p}';" +
            $"ALTER USER 'root'@'127.0.0.1' IDENTIFIED BY '{p}';" +
            "FLUSH PRIVILEGES;";
        var (code, outp) = Mysql(sql);
        if (code != 0) throw new BhException("set root password failed:\n" + outp);
        var cfg = Config.Load(); cfg.RootPassword = newPw; cfg.Save();
    }

    /// <summary>Run SQL as root. Neither the root password nor the SQL (it can hold a new password) goes on the
    /// command line, which other programs can read: the password travels in MYSQL_PWD, the SQL through stdin.</summary>
    private static (int code, string output) Mysql(string sql)
    {
        // Use the client that MATCHES the running engine (a MariaDB client can't load MySQL's
        // caching_sha2_password plugin, and vice-versa) and tell it where its auth-plugin DLLs live —
        // the client can't find lib\plugin by default, so loading caching_sha2_password / mysql_native_password
        // fails with ERROR 1156/2059. --plugin-dir fixes it.
        var engine = DbServer.ActiveEngine();
        var cli = (engine is not null ? Tools.MysqlClientFor(engine) : Tools.MysqlClientExe())
                  ?? throw new BhException("mysql client not found");
        var bin = Path.GetDirectoryName(cli)!;
        var pdir = Path.GetFullPath(Path.Combine(bin, "..", "lib", "plugin"));
        var pdArg = Directory.Exists(pdir) ? $"--plugin-dir=\"{pdir}\" " : "";
        var psi = new ProcessStartInfo
        {
            FileName = cli, Arguments = $"{BaseArgs} {pdArg}-N --binary-mode",
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardInput = true, StandardInputEncoding = new System.Text.UTF8Encoding(false),
            RedirectStandardOutput = true, RedirectStandardError = true,
            WorkingDirectory = bin,
        };
        var pw = Config.Load().RootPassword;
        if (pw.Length > 0) psi.Environment["MYSQL_PWD"] = pw; else psi.Environment.Remove("MYSQL_PWD");
        using var p = Process.Start(psi)!;
        var errTask = p.StandardError.ReadToEndAsync();
        // A refused login ends the client before it reads: its own message says why, not our broken pipe.
        try { p.StandardInput.Write(sql); p.StandardInput.Close(); } catch (IOException) { }
        var outp = p.StandardOutput.ReadToEnd();
        var err = errTask.GetAwaiter().GetResult();
        p.WaitForExit();
        // MariaDB's client prints a harmless "--ssl-verify-server-cert is disabled … passwordless
        // login" warning to stderr on local logins. Drop it so it can't be mistaken for a database
        // name in List() or clutter error messages.
        err = string.Join('\n', err.Split('\n').Where(l => !l.Contains("ssl-verify-server-cert")));
        return (p.ExitCode, outp + err);
    }

    private static void ValidName(string name)
    {
        if (!Regex.IsMatch(name, "^[A-Za-z0-9_]+$"))
            throw new BhException($"invalid db name '{name}' (letters, digits, underscore)");
    }

    public static IReadOnlyList<string> List()
    {
        if (!DbServer.Running()) return Array.Empty<string>();
        var (code, outp) = Mysql("SHOW DATABASES;");
        if (code != 0) throw new BhException("the databases could not be listed: " + outp.Trim());   // not the same as "there are none"
        return outp.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                   .Where(d => !d.StartsWith("WARNING", StringComparison.OrdinalIgnoreCase) && !d.Contains(' '))
                   .Where(d => !SystemSchemas.Contains(d))
                   .ToList();
    }

    public static string Create(string name)
    {
        ValidName(name);
        if (!DbServer.Running()) throw new BhException("database server not running — bhserve start mariadb");
        if (!List().Contains(name, StringComparer.OrdinalIgnoreCase)) SiteMeta.ForgetDatabase(name, DbServer.ActiveEngine());   // made by hand: not the site's own
        var (code, outp) = Mysql(
            $"CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;");
        if (code != 0) throw new BhException("create failed:\n" + outp);
        return name;
    }

    /// <summary>Create a database that must not exist yet. False = there is one with that name already.</summary>
    public static bool CreateNew(string name)
    {
        ValidName(name);
        if (!DbServer.Running()) throw new BhException("database server not running — bhserve start mariadb");
        // Without IF NOT EXISTS it works only when the name is free, so nobody else's database is taken for ours.
        var (code, outp) = Mysql($"CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;");
        if (code == 0) return true;
        return outp.Contains("1007") ? false : throw new BhException("create failed:\n" + outp);
    }

    public static void Drop(string name)
    {
        ValidName(name);
        if (!DbServer.Running()) throw new BhException("database server not running — bhserve start mariadb");
        var (code, outp) = Mysql($"DROP DATABASE IF EXISTS `{name}`;");
        if (code != 0) throw new BhException("drop failed:\n" + outp);
        SiteMeta.ForgetDatabase(name, DbServer.ActiveEngine());
    }

    /// <summary>True if a dedicated user named after the database exists.</summary>
    public static bool HasUser(string name)
    {
        if (!DbServer.Running()) return false;
        var (code, outp) = Mysql($"SELECT COUNT(*) FROM mysql.user WHERE user='{Esc(name)}';");
        return code == 0 && int.TryParse(outp.Trim(), out var n) && n > 0;
    }

    /// <summary>Create the database; if <paramref name="password"/> is non-empty, also create a
    /// dedicated user named after the DB (@localhost + @127.0.0.1) with all privileges on it.</summary>
    public static string Create(string name, string password)
    {
        Create(name);   // the no-user create (validates + creates the schema)
        if (string.IsNullOrEmpty(password)) return name;
        SetPassword(name, password);
        return name;
    }

    /// <summary>Create-or-update the dedicated user for a database and grant it full access.</summary>
    public static void SetPassword(string name, string password)
    {
        ValidName(name);
        if (!DbServer.Running()) throw new BhException("database server not running — bhserve start mariadb");
        var p = Esc(password);
        var sql =
            $"CREATE USER IF NOT EXISTS '{name}'@'localhost' IDENTIFIED BY '{p}';" +
            $"CREATE USER IF NOT EXISTS '{name}'@'127.0.0.1' IDENTIFIED BY '{p}';" +
            $"ALTER USER '{name}'@'localhost' IDENTIFIED BY '{p}';" +
            $"ALTER USER '{name}'@'127.0.0.1' IDENTIFIED BY '{p}';" +
            $"GRANT ALL PRIVILEGES ON `{name}`.* TO '{name}'@'localhost';" +
            $"GRANT ALL PRIVILEGES ON `{name}`.* TO '{name}'@'127.0.0.1';" +
            "FLUSH PRIVILEGES;";
        var (code, outp) = Mysql(sql);
        if (code != 0) throw new BhException("set password failed:\n" + outp);
    }

    private static string Esc(string s) => s.Replace("\\", "\\\\").Replace("'", "\\'").Replace("\"", "\\\"");
}
