# Build BHServe for Windows (x64; Windows on Arm runs it emulated) as BHServe-Setup-<ver>.exe - an Inno Setup installer
# that upgrades every older version in place.
# Run on Windows with Rust, Node 22 and Inno Setup 6 (CI: the windows job in
# .github/workflows/tauri.yml).   Output: app\dist-windows\BHServe-Setup-<ver>.exe
$ErrorActionPreference = "Stop"
$App  = Split-Path -Parent $PSScriptRoot            # app\
$Root = Split-Path -Parent $App                      # repo root
Set-Location $App

$ver = [regex]::Match((Get-Content (Join-Path $Root "Cargo.toml") -Raw), '(?m)^version = "([0-9]+\.[0-9]+\.[0-9]+)"').Groups[1].Value
if (-not $ver) { throw "no version in Cargo.toml" }
Write-Host "build  BHServe $ver for Windows (x64)" -ForegroundColor Cyan

function Invoke-Checked([string]$what, [scriptblock]$cmd) {
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE)" }
}

# No build-machine paths in the binaries (same rule as the macOS/Linux releases).
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/build --remap-path-prefix=$Root=/src"
$env:CARGO_TARGET_DIR = Join-Path $Root "target.noindex\release-dist"

Invoke-Checked "npm ci" { npm ci --silent }
# The copyright text carries the year of the build, in UTC like the macOS build (build-mac.sh).
$copyright = "Copyright (c) $([DateTime]::UtcNow.Year) BiswasHost"
New-Item -ItemType Directory -Force $env:CARGO_TARGET_DIR | Out-Null
$extra = Join-Path $env:CARGO_TARGET_DIR "copyright.json"
[IO.File]::WriteAllText($extra, (@{ bundle = @{ copyright = $copyright } } | ConvertTo-Json -Compress))
Invoke-Checked "tauri build" { npx tauri build --no-bundle --config $extra }
$gui = Join-Path $env:CARGO_TARGET_DIR "release\BHServe.exe"
if (-not (Test-Path $gui)) { throw "GUI binary not found: $gui" }
$got = (Get-Item $gui).VersionInfo.LegalCopyright
if ("$got".Trim() -cne $copyright) { throw "wrong copyright text in the app: $got" }

# The commands, and the program for administrator tasks. With Microsoft's runtime inside: they have to start before that is
# installed.
$env:RUSTFLAGS += " -C target-feature=+crt-static"
Invoke-Checked "cargo build engine" { cargo build --release --locked --manifest-path (Join-Path $Root "Cargo.toml") -p bhserve-core -p bhserve-admin }

$stage = Join-Path $App "stage-windows"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory $stage | Out-Null

Copy-Item $gui (Join-Path $stage "BHServe.App.exe")
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\bhserve-engine.exe") (Join-Path $stage "bhserve.exe")
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\bhserve-admin.exe") $stage
foreach ($f in @("BHServe.App.exe", "bhserve.exe", "bhserve-admin.exe")) {
    if (-not (Test-Path (Join-Path $stage $f))) { throw "missing from the package: $f" }
}

# WebView2 bootstrapper (Microsoft's official evergreen link); the installer runs it only when needed.
Invoke-WebRequest -UseBasicParsing "https://go.microsoft.com/fwlink/p/?LinkId=2124703" -OutFile (Join-Path $stage "MicrosoftEdgeWebview2Setup.exe")
$sig = Get-AuthenticodeSignature (Join-Path $stage "MicrosoftEdgeWebview2Setup.exe")
if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "O=Microsoft Corporation") {
    throw "WebView2 bootstrapper is not validly signed by Microsoft ($($sig.Status))"
}

# Release gate: no build-machine user folder or checkout path inside anything we ship.
$leaks = @()
foreach ($file in Get-ChildItem $stage -Recurse -File -Exclude "MicrosoftEdgeWebview2Setup.exe") {
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    $text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)     # byte-for-byte
    foreach ($n in @($env:USERPROFILE, $Root)) {
        if ($n -and ($text.Contains($n) -or $text.Contains($n.Replace('\', '/')))) { $leaks += "$($file.Name): $n" }
    }
    $utf16 = [Text.Encoding]::Unicode.GetString($bytes)
    foreach ($n in @($env:USERPROFILE, $Root)) { if ($n -and $utf16.Contains($n)) { $leaks += "$($file.Name): $n (UTF-16)" } }
}
if ($leaks.Count -gt 0) { $leaks | Sort-Object -Unique | ForEach-Object { Write-Host "  leak: $_" }; throw "refusing to package: build paths found" }

# Inno Setup
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 (ISCC.exe) not found" }
$out = Join-Path $App "dist-windows"
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
Invoke-Checked "iscc" { & $iscc "/DMyAppVersion=$ver" "/DStage=$stage" (Join-Path $App "windows\bhserve.iss") }
$setup = Join-Path $out "BHServe-Setup-$ver.exe"
if (-not (Test-Path $setup)) { throw "installer not produced: $setup" }
Write-Host ("ok     $setup ({0:N1} MB)" -f ((Get-Item $setup).Length / 1MB)) -ForegroundColor Green
