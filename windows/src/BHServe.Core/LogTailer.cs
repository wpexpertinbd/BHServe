using System.Text.RegularExpressions;

namespace BHServe.Core;

/// <summary>Reading log files a running program still writes to (a plain read is refused by Windows then).</summary>
public static class LogTailer
{
    private static StreamReader Open(string path) =>
        new(new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete));

    public static IEnumerable<string> Lines(string path, int lines)
    {
        using var r = Open(path);
        var last = new Queue<string>();
        while (r.ReadLine() is { } l) { last.Enqueue(l); if (last.Count > lines) last.Dequeue(); }
        return last.ToList();
    }

    /// <summary>The last part of a file ("" when there is none yet).</summary>
    public static string Text(string path, int maxBytes)
    {
        if (!File.Exists(path)) return "";
        using var r = Open(path);
        r.BaseStream.Seek(-Math.Min(r.BaseStream.Length, maxBytes), SeekOrigin.End);
        return r.ReadToEnd();
    }

    /// <summary>The app asks for the macOS/Linux names of the Node and Python logs.</summary>
    public static string WindowsName(string name)
    {
        var node = Regex.Match(name, @"\Anode-(.+)-(fe|be)\.log\z");
        if (node.Success) return $"nodesite-{node.Groups[1].Value}-{(node.Groups[2].Value == "fe" ? "frontend" : "backend")}.log";
        var py = Regex.Match(name, @"\Apy-(.+)\.log\z");
        return py.Success ? $"pysite-{py.Groups[1].Value}.log" : name;
    }
}
