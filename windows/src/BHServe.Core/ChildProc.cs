using System.Diagnostics;
using System.Runtime.InteropServices;

namespace BHServe.Core;

/// <summary>
/// Starts BHServe's background servers with Windows' hard-error dialogs suppressed.
///
/// A child process inherits the CREATING process's error mode, so whatever we set here applies to
/// the server we launch AND to anything it launches itself — which matters because nginx forks its
/// own worker processes, and those workers were the ones putting up
/// "nginx.exe - This application was unable to start correctly" during shutdown.
///
/// Why suppress at all: these are invisible background workers. If one fails to load — killed
/// mid-initialisation at shutdown, or missing a DLL — the useful outcome is a line in the log, not
/// a modal box the user has to dismiss and can't act on. (The same inheritance is what made the
/// missing-VC-runtime failure show up as a popup storm rather than one clear message.)
///
/// Deliberately NOT applied to short-lived, user-initiated things (installers, mkcert, the
/// elevation helper): there, a Windows error dialog is genuinely useful feedback.
/// </summary>
public static class ChildProc
{
    private const uint SEM_FAILCRITICALERRORS = 0x0001;
    private const uint SEM_NOGPFAULTERRORBOX  = 0x0002;
    private const uint SEM_NOOPENFILEERRORBOX = 0x8000;

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint SetErrorMode(uint uMode);

    private const uint HANDLE_FLAG_INHERIT = 1;
    private static readonly object Gate = new();

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr GetStdHandle(int n);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetHandleInformation(IntPtr h, out uint flags);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetHandleInformation(IntPtr h, uint mask, uint flags);

    /// <summary>Keep our own stdout/stderr out of the child. Redirecting the child's output does not do
    /// that: Windows hands over EVERY inheritable handle, so nginx and mysqld held the pipe the app reads
    /// from us, and "Start All" never ended although everything was running. Returns what to restore.</summary>
    private static List<IntPtr> HideOwnOutput()
    {
        var hidden = new List<IntPtr>();
        foreach (var n in new[] { -11, -12 })
        {
            var h = GetStdHandle(n);
            if (h != IntPtr.Zero && h != new IntPtr(-1) && GetHandleInformation(h, out var f) && (f & HANDLE_FLAG_INHERIT) != 0
                && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0)) hidden.Add(h);
        }
        return hidden;
    }

    /// <summary>Process.Start, but the child (and its children) inherit a no-dialog error mode.
    /// Our own error mode is restored immediately, so a BHServe crash still reports normally.</summary>
    public static Process? Start(ProcessStartInfo psi)
    {
        if (!OperatingSystem.IsWindows()) return Process.Start(psi);   // the unit tests on a Mac
        lock (Gate)
        {
            var prev = SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
            var hidden = HideOwnOutput();
            try { return Process.Start(psi); }
            finally
            {
                foreach (var h in hidden) SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                SetErrorMode(prev);
            }
        }
    }
}
