# Build the Tauri BHServe for Windows (x64; Windows on Arm runs it emulated, like the WinUI build) as
# BHServe-Setup-<ver>.exe - an Inno Setup installer that upgrades the WinUI installs in place.
# Run on Windows with Rust, Node 22, the .NET 8 SDK and Inno Setup 6 (CI: the windows job in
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
Invoke-Checked "tauri build" { npx tauri build --no-bundle }
$gui = Join-Path $env:CARGO_TARGET_DIR "release\BHServe.exe"
if (-not (Test-Path $gui)) { throw "GUI binary not found: $gui" }

# The new engine, called by bhserve.exe. With Microsoft's runtime inside: it has to start before that is installed.
$env:RUSTFLAGS += " -C target-feature=+crt-static"
Invoke-Checked "cargo build engine" { cargo build --release --locked --manifest-path (Join-Path $Root "Cargo.toml") -p bhserve-core --bin bhserve-engine }

$stage = Join-Path $App "stage-windows"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory $stage | Out-Null

# Engine CLI + UAC helper, self-contained, deterministic paths, no PDBs.
$net = @("-c", "Release", "-r", "win-x64", "--self-contained", "true", "-p:Version=$ver",
         "-p:ContinuousIntegrationBuild=true", "-p:DebugType=none", "-p:DebugSymbols=false", "-o", $stage)
Invoke-Checked "publish cli" { dotnet publish (Join-Path $Root "windows\src\BHServe.Cli\BHServe.Cli.csproj") @net }
Invoke-Checked "publish elevate" { dotnet publish (Join-Path $Root "windows\src\BHServe.Elevate\BHServe.Elevate.csproj") @net }
Copy-Item $gui (Join-Path $stage "BHServe.App.exe")
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\bhserve-engine.exe") $stage
foreach ($f in @("BHServe.App.exe", "bhserve.exe", "bhserve-engine.exe", "bhserve-elevate.exe")) {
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
