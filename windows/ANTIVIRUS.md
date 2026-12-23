# Antivirus and Windows warnings

BHServe for Windows is open source, but its files are not signed with a Windows publisher certificate yet.
**Keep your protections on.** BHServe needs no antivirus exclusions, and a warning about it deserves the same
look as a warning about any other program.

## Is this the file we published?

Download only from the [Releases page](https://github.com/wpexpertinbd/BHServe/releases). GitHub shows a sha256
value next to each file; compare it with your download:

```powershell
Get-FileHash .\BHServe-Setup-x.x.x.exe -Algorithm SHA256
```

If the two differ, delete the file.

## "Windows protected your PC" (SmartScreen)

SmartScreen says that it doesn't know the publisher. It has not found anything bad, and it has not found the file
good either. If the sha256 value matches, **More info → Run anyway** starts the installer.

## "An Application Control policy has blocked this file" (Smart App Control)

Smart App Control blocks unsigned apps and has no exception for a single app. We don't recommend turning it off
for BHServe. Microsoft explains the setting, and when it can be turned on again, in its
[FAQ](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/smart-app-control-frequently-asked-questions).

## The antivirus reports or removes a file

BHServe downloads servers (nginx, PHP, MySQL, Redis, ...) and starts them. Some antivirus programs watch for that
behaviour in unsigned programs, so a false alarm is possible. A real problem is possible too. So:

1. Leave the file in quarantine.
2. Note the name of the detection, the file, its sha256 value if you have it, and the BHServe version.
3. [Open an issue](https://github.com/wpexpertinbd/BHServe/issues). We compare the file with what we or the
   server's makers published, and report a false alarm to the antivirus maker.
4. Install again when a checked build or a corrected antivirus update is out.

We don't ask you to exclude BHServe's folders: everything placed in them later would go unchecked as well.

## For maintainers

- Signing the Windows files is what really helps. `windows/build.ps1` can sign (`-CertPath` / `-CertSubject`);
  the v2 build is `app/scripts/build-windows.ps1`. SignPath Foundation offers certificates to open-source projects.
- The `.sig` file next to each installer is BHServe's own update signature. The app checks it before it installs
  an update; Windows knows nothing about it.
- Send false alarms to the maker's own form (Microsoft, ESET, ...), for each build.
