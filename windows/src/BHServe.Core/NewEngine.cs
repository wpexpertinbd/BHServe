using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.Text;

namespace BHServe.Core;

/// <summary>What bhserve-engine.exe answered: messages for the user, and what is left to do here ("next").</summary>
public sealed class EngineAnswer
{
    public bool Ok { get; init; }
    /// <summary>All it printed. Two commands (db list, db root-status) answer with their text alone.</summary>
    public string Text { get; init; } = "";
    public IReadOnlyList<(string kind, string text)> Lines { get; init; } = Array.Empty<(string, string)>();

    public static EngineAnswer Parse(int code, string text) => new()
    {
        Ok = code == 0, Text = text,
        Lines = text.Split('\n').Select(l => l.TrimEnd('\r').Split(' ', 2)).Where(p => p.Length == 2).Select(p => (p[0], p[1])).ToList(),
    };

    private string Join(params string[] kinds) => string.Join("\n", Lines.Where(l => kinds.Contains(l.kind)).Select(l => l.text));
    /// <summary>Why it did not work.</summary>
    public string Why => Join("no") is { Length: > 0 } why ? why : "the command failed without a reason";
    /// <summary>For a start or stop: the one message about it.</summary>
    public string Message => Ok ? Join("warn", "info", "ok") : Why;
    public string Part(string name) => Join("plan_" + name);
    /// <summary>What follows this word in the "next" lines.</summary>
    public IEnumerable<string> Next(string word) =>
        Lines.Where(l => l.kind == "next" && l.text.StartsWith(word + " ")).Select(l => l.text[(word.Length + 1)..]);
}

/// <summary>
/// The new engine (Rust, crates/bhserve-core), beside this program. The commands that have moved are done by it; what needs
/// the administrator stays here (docs/PHASE2-RUST-ENGINE.md).
/// Every call can answer null: it is not there, can't run here, or does not know the command. Then nothing has happened
/// and the code of before does it.
/// </summary>
public static class NewEngine
{
    private const int NotHere = 64;
    private const int DllMissing = unchecked((int)0xC0000135);   // it ended before its first line

    private static string Exe => Path.Combine(AppContext.BaseDirectory, "bhserve-engine.exe");

    /// <summary>Sites and settings: files, and the running servers load them.</summary>
    public static EngineAnswer? Files(params string[] words) => Run("_files", "", words);
    /// <summary>Databases.</summary>
    public static EngineAnswer? Db(string password, params string[] words) => Run("_db", password, words);

    /// <summary>Start (or reload, restart) one program.</summary>
    public static (bool ok, string msg)? Start(params string[] words) => Run("_run", "", words) is { } a ? (a.Ok, a.Message) : null;
    /// <summary>The same, for a caller that gets the reason as an exception. False = the old code has to do it.</summary>
    public static bool Did(params string[] words) => Start(words) switch
    {
        null => false,
        (true, _) => true,
        (false, var why) => throw new BhException(why),
    };

    /// <summary>A whole command. Every line is said when it comes: "Start all" takes a while. Null = the old code has to do it.</summary>
    public static EngineAnswer? Do(Action<string, string> say, params string[] words) => Follow("_do", null, null, say, words);

    /// <summary>Downloads and installs, as long as it takes. When the new files are made and tried out, <paramref name="ready"/>
    /// ends what still uses the old ones; if that fails, nothing is changed.</summary>
    public static EngineAnswer? Get(Action? ready, Action<double>? progress, params string[] words) => Follow("_get", ready, progress, null, words);

    private static EngineAnswer? Follow(string door, Action? ready, Action<double>? progress, Action<string, string>? say, string[] words)
    {
        if (Prepared(door, "", words) is not { } psi) return null;
        psi.CreateNoWindow = true;
        psi.RedirectStandardInput = psi.RedirectStandardOutput = psi.RedirectStandardError = true;
        Process? p;
        try { p = ChildProc.Start(psi); }
        catch (Win32Exception) { return null; }   // blocked, or damaged
        if (p is null) return null;
        using (p)
        {
            var complaint = p.StandardError.ReadToEndAsync();
            var said = new StringBuilder();
            Exception? stopped = null;
            while (p.StandardOutput.ReadLine() is { } line)
            {
                if (line == "ready")
                {
                    try { ready?.Invoke(); p.StandardInput.WriteLine("go"); }
                    catch (Exception e) { stopped = e; }
                    p.StandardInput.Close();   // without "go" it gives up
                }
                else if (line.StartsWith("pct ")) { if (double.TryParse(line[4..], CultureInfo.InvariantCulture, out var n)) progress?.Invoke(n); }
                else
                {
                    said.Append(line).Append('\n');
                    if (line.Split(' ', 2) is [var kind, var text]) say?.Invoke(kind, text);
                }
            }
            p.WaitForExit();
            if (stopped is not null) throw stopped;
            return Answer(p.ExitCode, said.ToString(), complaint.Result);
        }
    }

    private static ProcessStartInfo? Prepared(string door, string password, string[] words)
    {
        // Windows lets no new program start while it shuts down: then we stop the servers ourselves.
        if (!OperatingSystem.IsWindows() || ShutdownGuard.IsShuttingDown || !File.Exists(Exe)) return null;
        var psi = new ProcessStartInfo { FileName = Exe, StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8 };
        foreach (var a in new[] { door, "--" }.Concat(words)) psi.ArgumentList.Add(a);
        // Both of us in the same folder, however each would find it. The password never on the command line.
        psi.Environment["BHSERVE_HOME"] = Paths.Home;
        psi.Environment["BHSERVE_DB_PASSWORD"] = password;
        return psi;
    }

    private static EngineAnswer? Run(string door, string password, string[] words)
    {
        if (Prepared(door, password, words) is not { } psi) return null;
        int code; string said, complaint;
        // An hour: it can wait for another command, and a database's first start takes minutes on a slow computer.
        try { (code, said, complaint) = Proc.Capture(psi, 3600); }
        catch (Win32Exception) { return null; }   // blocked, or damaged
        return Answer(code, said, complaint);
    }

    private static EngineAnswer? Answer(int code, string said, string complaint)
    {
        return code switch
        {
            0 or 1 or 2 => EngineAnswer.Parse(code, said),
            NotHere or DllMissing => null,
            // Somewhere in the middle: the old code must not do the same again on top of it.
            _ => throw new BhException($"bhserve-engine stopped unexpectedly (code {code}) {complaint.Trim()}".TrimEnd()),
        };
    }
}
