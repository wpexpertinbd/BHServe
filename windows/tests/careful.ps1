# Where the new Windows engine is more careful than the old code was. A folder of its own, no servers, a few seconds.
#   windows\tests\careful.ps1 -Engine <bhserve-engine.exe>
param([string]$Engine, [string]$Work = "$env:TEMP\bhserve careful $PID")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
if (Test-Path $Work) { throw "$Work is there already" }
$h = "$Work\home"; $www = "$Work\www"; $sites = "$h\nginx\sites"; $env:BHSERVE_HOME = $h; $script:bad = 0
New-Item -ItemType Directory -Force $sites, $www, "$h\config", "$h\certs", "$h\node-sites", "$h\sites-meta" | Out-Null
# PowerShell 5 leaves an empty word out.
function Run { $ErrorActionPreference = "Continue"; $words = @($args | ForEach-Object { if ($_ -eq "") { "`"`"" } else { $_ } }); $script:said = (& $Engine _files "--" @words 2>&1 | ForEach-Object { "$_" }) -join "`n"; $LASTEXITCODE }
function Check($what, $good) { if ($good) { "ok    $what" } else { "FAIL  $what`n$script:said"; $script:bad++ } }
function Site($name, $text) { [IO.File]::WriteAllText("$sites\$name.conf", $text) }
function Plan($name) { Run site plan $name | Out-Null; $script:said -split "`n" }
$slash = $www.Replace("\", "/")
try {
    Check "a setting" ((Run config set sites_root $www) -eq 0)
    Check "a site" ((Run site add shop "" "" nginx others keep) -eq 0)
    Check "(control) its own folder goes with it" ((Plan shop) -match "^plan_path .:.*\\www\\shop$")   # TEMP can be a short name (RUNNER~1)

    # Folders of others.
    Site "docs" "server { server_name docs.test; location /d/ { alias `"$slash/shop/docs/`"; } }"
    Check "another site's alias in one line" (-not ((Plan shop) -match "^plan_path .") -and $script:said -match "also used by another site")
    Remove-Item "$sites\docs.conf"
    New-Item -ItemType Directory -Force "$www\half" | Out-Null
    Site "half" "server {`n    server_name half.test;`n    root `"$slash/half;old`";`n}"
    Check "a ; in a folder's name is no other folder" (-not ((Plan half) -match "^plan_path .") -and $script:said -match "does not exist")
    Site "half" "server {`n    server_name half.test;`n    root half;`n}"
    Check "a folder that is not named in full" (-not ((Plan half) -match "^plan_path ."))
    Remove-Item "$sites\half.conf"

    # Files written by hand.
    "x" | Set-Content "$h\certs\hand.test.pem"; "x" | Set-Content "$h\certs\hand.test-key.pem"
    Site "hand" "server { server_name hand.test; ssl_certificate x.pem; }"
    Check "its certificate stays" ((Run site unsecure hand.test) -eq 1 -and (Test-Path "$h\certs\hand.test.pem"))
    $bytes = [byte[]](0x23, 0x20, 0xe9, 0xfc, 0x0a, 0x23, 0x0a); [IO.File]::WriteAllBytes("$sites\hand.conf", $bytes)
    $off = Run site disable hand; $was = Test-Path "$sites\hand.conf.disabled"; $on = Run site enable hand
    Check "off and on again it is the same file" ($off -eq 0 -and $was -and $on -eq 0 -and "$([IO.File]::ReadAllBytes("$sites\hand.conf"))" -eq "$bytes")
    Remove-Item "$sites\hand.conf"

    # Names of before.
    '{"Name":"old-","ApiPath":"api","Frontend":{"Dir":"C:\\x","Cmd":"none","Port":18305}}' | Set-Content -Encoding ascii "$h\node-sites\old-.json"
    Check "an app with an old kind of name can be removed" ((Run site remove old- "" "") -eq 0 -and -not (Test-Path "$h\node-sites\old-.json"))

    # Settings.
    '{"tld":"box","other":"kept"}' | Set-Content -Encoding Unicode "$h\config\bhserve.json"
    Check "settings saved as UTF-16 are kept" ((Run config set default_web nginx) -eq 0 -and (Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json).other -eq "kept")
    '{"tld":"box",' | Set-Content -Encoding ascii "$h\config\bhserve.json"
    Check "what was in a damaged file stays beside it" ((Run config set default_web nginx) -eq 0 -and (Get-Content "$h\config\bhserve.json.damaged" -Raw) -match "box")
    [IO.File]::WriteAllText("$h\config\bhserve.json", '{"tld":"test"}'); (Get-Item "$h\config\bhserve.json").IsReadOnly = $false
    $open = [IO.File]::Open("$h\config\bhserve.json", "Open", "Read", "Read")   # it can be read, but not replaced
    try { $code = Run config set tld box } finally { $open.Close() }
    Check "no new names when the settings can't be saved" ($code -eq 1 -and $script:said -notmatch "next hosts" -and (Get-Content "$sites\shop.conf" -Raw) -match "shop\.test")

    # Downloads (needs the internet). Without "go" an update changes nothing; no word on stdin is no "go".
    function Get-It($stdin, $words) { $script:said = (cmd /d /c "${stdin}call `"$Engine`" _get -- $words 2>&1" | ForEach-Object { "$_" }) -join "`n"; $LASTEXITCODE }
    $exe = "$h\mailpit\mailpit.exe"
    $code = Get-It "" "install mailpit <nul"
    if (-not (Test-Path $exe)) { $exe = Get-ChildItem $h -Recurse -Filter mailpit.exe | Select-Object -First 1 -ExpandProperty FullName }
    Check "a first install" ($code -eq 0 -and $script:said -match "(?m)^pct " -and $exe -and (Test-Path $exe))
    [IO.File]::AppendAllText($exe, "old"); $was = (Get-FileHash $exe).Hash
    $code = Get-It "" "install mailpit <nul"
    Check "an update nobody agrees to changes nothing" ($code -eq 1 -and $script:said -match "(?m)^ready$" -and (Get-FileHash $exe).Hash -eq $was)
    $code = Get-It "echo go|" "install mailpit"
    Check "an update" ($code -eq 0 -and (Get-FileHash $exe).Hash -ne $was)
    Check "nothing is left behind" (-not (Get-ChildItem $h -Recurse -Force | Where-Object { $_.Name -match "\.(new|old)$|^get-.*-\d+$" }))
    New-Item -ItemType Directory -Force "$h\pgdata" | Out-Null; "x" | Set-Content "$h\pgdata\base"
    Check "databases of an unknown PostgreSQL" ((Get-It "" "install postgresql <nul") -eq 1 -and $script:said -match "which PostgreSQL")
    "<?php // mine" | Set-Content "$www\shop\index.php"
    Check "WordPress is not put over another site" ((Get-It "" "wordpress `"$www\shop`" shop <nul") -eq 1 -and -not (Test-Path "$www\shop\wp-admin") -and (Get-Content "$www\shop\index.php") -match "mine")
    Check "a version that does not exist" ((Get-It "" "install php 5.1 <nul") -eq 1)
} finally {
    Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
}
if ($script:bad) { throw "$script:bad failed" }
exit 0   # the last command of the test was refused on purpose
