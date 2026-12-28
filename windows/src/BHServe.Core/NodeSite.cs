using System.Diagnostics;
using System.Net.Sockets;
using System.Text.Json;

namespace BHServe.Core;

/// <summary>One supervised process (frontend or backend) of a Node-app site.</summary>
public sealed class NodeProc
{
    public string Dir { get; set; } = "";
    public string Cmd { get; set; } = "";   // e.g. "npm run dev"
    public int Port { get; set; }
}

/// <summary>A Node-app site: a frontend (and optional backend) reverse-proxied behind nginx.</summary>
public sealed class NodeSiteConfig
{
    public string Name { get; set; } = "";
    public NodeProc Frontend { get; set; } = new();
    public NodeProc? Backend { get; set; }
    /// <summary>What goes to the backend, separated by |: "api|storage". Older files hold one path: "/api".</summary>
    public string ApiPath { get; set; } = "api";
    [System.Text.Json.Serialization.JsonIgnore]
    public string ApiPaths => string.Join("|", NodeSite.ParseApiPaths(ApiPath));
}

/// <summary>
/// Node-app site type — the analog of the mac <c>nodesite</c> engine. Supervises a
/// frontend (+ optional backend) Node process and fronts them with an nginx
/// reverse-proxy vhost (<c>/api</c> → backend, everything else → frontend). Config
/// lives at <c>node-sites\&lt;name&gt;.json</c>.
/// </summary>
public static class NodeSite
{
    private static string Dir => Path.Combine(Paths.Home, "node-sites");
    private static string ConfPath(string name) => Path.Combine(Dir, $"{name}.json");
    public static string SettingsFile(string name) => ConfPath(name);
    private static string RunFile(string name, string which) => Path.Combine(Paths.Run, $"nodesite-{name}-{which}.json");
    private static string LogFile(string name, string which) => Path.Combine(Paths.Logs, $"nodesite-{name}-{which}.log");

    private static readonly JsonSerializerOptions Opts = new() { WriteIndented = true };

    public static IReadOnlyList<string> List() =>
        Directory.Exists(Dir)
            ? Directory.EnumerateFiles(Dir, "*.json").Select(Path.GetFileNameWithoutExtension).Where(n => n is not null).Cast<string>().OrderBy(n => n).ToList()
            : Array.Empty<string>();

    public static NodeSiteConfig? Load(string name)
    {
        try { return File.Exists(ConfPath(name)) ? JsonSerializer.Deserialize<NodeSiteConfig>(File.ReadAllText(ConfPath(name)), Opts) : null; }
        catch { return null; }
    }

    public static void Save(NodeSiteConfig cfg)
    {
        Directory.CreateDirectory(Dir);
        File.WriteAllText(ConfPath(cfg.Name), JsonSerializer.Serialize(cfg, Opts));
    }

    public static void Delete(string name)
    {
        try { File.Delete(ConfPath(name)); } catch { }
    }

    /// <summary>be / backend / fe / frontend → "backend" or "frontend".</summary>
    public static string Part(string part) => part switch
    {
        "" or "fe" or "frontend" => "frontend",
        "be" or "backend" => "backend",
        _ => throw new BhException($"unknown part: {part} (fe or be)"),
    };

    /// <summary>"api|storage" → its paths. They become part of an nginx rule, so only plain path names are allowed.</summary>
    public static IReadOnlyList<string> ParseApiPaths(string? list)
    {
        var paths = (list ?? "").Split('|').Select(p => p.Trim().Trim('/')).Where(p => p.Length > 0).Distinct().ToList();
        foreach (var p in paths)
            if (p.Contains("..") || !System.Text.RegularExpressions.Regex.IsMatch(p, @"\A[A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+)*\z"))
                throw new BhException($"invalid API path '{p}' (words separated by |, for example api|storage)");
        return paths;
    }

    private static bool PortOpen(int port)
    {
        try { using var c = new TcpClient(); return c.ConnectAsync("127.0.0.1", port).Wait(400) && c.Connected; }
        catch { return false; }
    }

    /// <summary>The process we started for this part, if it still runs; else 0.</summary>
    private static int OwnPid(string name, string which) => Proc.FromRunFile(RunFile(name, which), Proc.PidIn(RunFile(name, which)));

    public static bool PartRunning(string name, string which) => OwnPid(name, which) != 0;

    public static bool Running(string name) => PartRunning(name, "frontend") || PartRunning(name, "backend");

    /// <summary>Spawn a process (cmd run via cmd.exe with the fnm node on PATH + PORT set). Null = fine, else what is wrong.</summary>
    private static string? StartProc(string name, string which, NodeProc p)
    {
        if (OwnPid(name, which) != 0) return null;
        // Not ours, or an app we lost track of: starting a second one on the same port can't work.
        if (PortOpen(p.Port)) return $"{which}: another program already uses port {p.Port}";
        if (string.IsNullOrWhiteSpace(p.Cmd)) return $"{which}: no start command";
        if (!Directory.Exists(p.Dir)) return $"{which}: folder not found: {p.Dir}";

        var log = LogFile(name, which);
        Directory.CreateDirectory(Paths.Logs);
        var psi = new ProcessStartInfo
        {
            FileName = "cmd.exe",
            Arguments = $"/c \"{Proc.WithPort(p.Cmd, p.Port)} > \"{log}\" 2>&1\"",
            WorkingDirectory = p.Dir,
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true,
        };
        var nodeBin = Tools.NodeBinDir();
        if (nodeBin is not null)
            psi.Environment["PATH"] = nodeBin + ";" + (Environment.GetEnvironmentVariable("PATH") ?? "");
        psi.Environment["PORT"] = p.Port.ToString();

        Process? proc;
        try { proc = ChildProc.Start(psi); }
        catch (System.ComponentModel.Win32Exception e) { return $"{which}: {e.Message}"; }
        if (proc is null) return $"{which}: could not be started";
        Directory.CreateDirectory(Paths.Run);
        File.WriteAllText(RunFile(name, which), JsonSerializer.Serialize(new { pid = proc.Id, port = p.Port }));
        return null;
    }

    private static void StopProc(string name, string which)
    {
        var f = RunFile(name, which);
        if (OwnPid(name, which) is var pid && pid != 0 && !Proc.Kill(pid))
            throw new BhException($"{name}: the {which} could not be stopped");
        try { File.Delete(f); } catch { }
    }

    public static (bool ok, string msg) Start(string name)
    {
        var cfg = Load(name);
        if (cfg is null) return (false, $"no node-app '{name}'");
        if (NewEngine.Start("node", "start", name) is { } done) return done;
        var parts = new List<(string which, NodeProc proc)> { ("frontend", cfg.Frontend) };
        if (cfg.Backend is not null) parts.Add(("backend", cfg.Backend));
        var wrong = parts.Select(p => StartProc(name, p.which, p.proc)).OfType<string>().ToList();
        // give them a moment to bind
        for (var i = 0; wrong.Count == 0 && i < 16 && !parts.All(p => PortOpen(p.proc.Port)); i++)
        {
            System.Threading.Thread.Sleep(500);
            wrong = parts.Where(p => OwnPid(name, p.which) == 0 && !PortOpen(p.proc.Port))
                         .Select(p => $"the {p.which} stopped right after starting — see its log").ToList();
        }
        return wrong.Count == 0
            ? (true, $"node-app {name} starting (frontend :{cfg.Frontend.Port}{(cfg.Backend is not null ? $", backend :{cfg.Backend.Port}" : "")})")
            : (false, $"{name}: {string.Join("; ", wrong)}");
    }

    /// <summary>Stop both parts, also a backend the settings no longer have: the run files say what we started.</summary>
    public static void Stop(string name)
    {
        if (NewEngine.Did("node", "stop", name)) return;
        try { StopProc(name, "frontend"); }
        finally { StopProc(name, "backend"); }
    }

    /// <summary>The frontend/backend working directory for a site (empty if none).</summary>
    public static string ProcDir(string name, string which)
    {
        var cfg = Load(name);
        if (cfg is null) return "";
        return Part(which) == "backend" ? cfg.Backend?.Dir ?? "" : cfg.Frontend.Dir;
    }

    /// <summary>Path to a process's .env file (frontend or backend dir).</summary>
    public static string EnvPath(string name, string which)
    {
        var d = ProcDir(name, which);
        return d.Length == 0 ? "" : Path.Combine(d, ".env");
    }

    /// <summary>The tail of a process's log (best-effort; empty if none yet).</summary>
    public static string LogTail(string name, string which, int maxBytes = 40000)
    {
        try { return LogTailer.Text(LogFile(name, which), maxBytes); }
        catch { return ""; }
    }

    /// <summary>Run `npm install` in a process's dir (with the fnm node on PATH). Blocks; returns output.</summary>
    public static (bool ok, string output) Npm(string name, string which)
    {
        which = Part(which);
        if (Load(name) is not { } cfg) return (false, $"no node-app '{name}'");
        if (which == "backend" && cfg.Backend is null) return (false, $"{name} has no backend");
        var dir = ProcDir(name, which);
        if (!Directory.Exists(dir)) return (false, $"{which} folder not found: {dir}");
        var psi = new ProcessStartInfo
        {
            FileName = "cmd.exe", Arguments = "/c npm install",
            WorkingDirectory = dir,
        };
        var nodeBin = Tools.NodeBinDir();
        if (nodeBin is not null) psi.Environment["PATH"] = nodeBin + ";" + (Environment.GetEnvironmentVariable("PATH") ?? "");
        try
        {
            var (code, o, e) = Proc.Capture(psi, timeoutSeconds: 3600);
            return (code == 0, (o + e).Trim());
        }
        catch (Exception ex) { return (false, ex.Message); }
    }

    /// <summary>Render the nginx reverse-proxy vhost for a Node-app site.</summary>
    public static string Vhost(NodeSiteConfig cfg, string domain, Config appCfg, IEnumerable<string>? aliases = null)
    {
        var home = NginxConfig.Fwd(Paths.Home);
        var apiBlock = "";
        if (cfg.Backend is not null)
        {
            var paths = ParseApiPaths(cfg.ApiPath);
            var api = string.Join("|", paths.Count > 0 ? paths : new[] { "api" }).Replace(".", "\\.");
            // /api and /api/… but not /apidocs, like the macOS/Linux engine
            apiBlock = $$"""

                location ~ ^/({{api}})(/|$) {
                    proxy_pass http://127.0.0.1:{{cfg.Backend.Port}};
                    proxy_set_header Host $host;
                    proxy_set_header X-Real-IP $remote_addr;
                    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
                    proxy_set_header X-Forwarded-Proto $scheme;
                    proxy_http_version 1.1;
                    proxy_set_header Upgrade $http_upgrade;
                    proxy_set_header Connection "upgrade";
                    proxy_read_timeout 600;
                }
        """;
        }
        return $$"""
        # BHServe site: {{cfg.Name}}  ({{domain}})  php=- server=node
        server {
        {{NginxConfig.ListenBlock(domain, appCfg)}}
            server_name {{NginxConfig.ServerNames(domain, aliases)}};
            access_log "{{home}}/logs/{{cfg.Name}}-access.log";
            error_log  "{{home}}/logs/{{cfg.Name}}-error.log";
        {{apiBlock}}
            location / {
                proxy_pass http://127.0.0.1:{{cfg.Frontend.Port}};
                proxy_set_header Host $host;
                proxy_set_header X-Real-IP $remote_addr;
                proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
                proxy_set_header X-Forwarded-Proto $scheme;
                proxy_http_version 1.1;
                proxy_set_header Upgrade $http_upgrade;
                proxy_set_header Connection "upgrade";
                proxy_read_timeout 600;
            }
        }

        """;
    }
}
