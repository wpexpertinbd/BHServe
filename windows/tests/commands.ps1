# Whole commands with real servers: start and stop everything, what starts by itself, PHP's settings and ionCube,
# the end of the session. A home of its own with copies of an installed BHServe's programs; needs its ports to be free
# (3306, 5432, 6379, 8025, 11211, 27017 and PHP's), so BHServe must be stopped on this computer.
#   windows\tests\commands.ps1 -Engine <bhserve.exe> -Ends <session_ends.exe> -Bin <...\BHServe\bin> -Php 8.4
# (session_ends.exe: crates\bhserve-core\examples)
param([string]$Engine, [string]$Ends, [string]$Bin, [string]$Php = "8.4", [string]$Work = "$env:USERPROFILE\bhserve commands $PID")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
if (Test-Path $Work) { throw "$Work is there already" }
$h = "$Work\home"; $env:BHSERVE_HOME = $h; $script:bad = 0; $phpPort = 9100 + 10 * $Php.Split(".")[0] + $Php.Split(".")[1]
function Up($port) { $c = [Net.Sockets.TcpClient]::new(); try { $c.ConnectAsync("127.0.0.1", $port).Wait(500) -and $c.Connected } catch { $false } finally { $c.Dispose() } }
foreach ($p in 3306, 5432, 6379, 8025, 11211, 27017, $phpPort) { if (Up $p) { throw "port $p is in use: stop BHServe first" } }
function Run { $ErrorActionPreference = "Continue"; $script:said = (& $Engine @args 2>&1 | ForEach-Object { "$_" }) -join "`n"; $LASTEXITCODE }
function End-Session($how) { $script:said = (& $Ends $how) -join "`n" }
$yes = [char]0x2713; $no = [char]0x2717
function Check($what, $good) { if ($good) { "ok    $what" } else { "FAIL  $what`n$script:said"; $script:bad++ } }
function Ours { @(Get-Process | Where-Object { $_.Path -like "*\$(Split-Path $Work -Leaf)\*" }) }
try {
    New-Item -ItemType Directory -Force "$h\bin\php" | Out-Null
    $tools = @("nginx", "mariadb", "redis", "memcached", "mailpit", "postgresql", "mongodb") | Where-Object { Test-Path "$Bin\$_" }
    foreach ($t in $tools) { Copy-Item "$Bin\$t" "$h\bin\$t" -Recurse }
    Copy-Item "$Bin\php\$Php" "$h\bin\php\$Php" -Recurse
    Remove-Item "$h\bin\php\$Php\php.ini"

    Check "the first setup" ((Run init) -eq 0 -and (Test-Path "$h\nginx\nginx.conf") -and (Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json).tld -eq "test")
    @{ tld = "test"; http_port = 19080; https_port = 19443; default_php = $Php; sites_root = "$Work\www"; note = "kept" } | ConvertTo-Json | Set-Content -Encoding ascii "$h\config\bhserve.json"
    Check "a second one keeps the settings" ((Run init) -eq 0 -and $script:said -match "already exists" -and (Get-Content "$h\config\bhserve.json" -Raw) -match "kept")

    # What starts by itself.
    foreach ($t in "redis", "memcached") { Check "$t is chosen" ((Run enable $t) -eq 0) }
    $list = Get-Content "$h\config\enabled"
    Check "the usual ones stay chosen" ($list -contains "php@$Php" -and $list -contains "nginx" -and $list -contains "mariadb" -and $list -contains "redis")
    Run enable mysql | Out-Null; $list = Get-Content "$h\config\enabled"
    Check "MySQL or MariaDB, not both" ($list -contains "mysql" -and $list -notcontains "mariadb")
    Run enable mariadb | Out-Null; Run disable memcached | Out-Null; $list = Get-Content "$h\config\enabled"
    Check "and back, and one less" ($list -contains "mariadb" -and $list -notcontains "mysql" -and $list -notcontains "memcached")
    Check "an unknown one" ((Run enable apache2) -eq 1 -and (Run start nothing) -eq 1 -and (Run start "php@../x") -eq 1)
    foreach ($t in "memcached", "mailpit", "postgresql", "mongodb") { Run enable $t | Out-Null }

    # Everything. One that can't start does not hold up the others.
    # Another process has the port: the servers would take over an open one of ours.
    $taken = Start-Process powershell -PassThru -WindowStyle Hidden '-NoProfile -Command "$l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 8025); $l.Start(); Start-Sleep 120"'
    for ($i = 0; $i -lt 60 -and -not (Up 8025); $i++) { Start-Sleep -Milliseconds 250 }
    try { $code = Run start all } finally { $taken.Kill(); $taken.WaitForExit() }
    Check "one fails, the others start" ($code -eq 1 -and $script:said -match "(?m)^  $no Mailpit: " -and $script:said -match "(?m)^  $no not everything started: Mailpit$" -and (Up 19080) -and (Up $phpPort) -and (Up 3306) -and (Up 6379) -and (Up 11211))
    Check "again, with the port free" ((Run start all) -eq 0 -and (Up 8025) -and $script:said -match "already running")
    $ini = "$h\bin\php\$Php\php.ini"; $text = Get-Content $ini -Raw
    Check "PHP is prepared" ($text -match "BHServe defaults applied" -and $text -match "(?m)^memory_limit = 1024M\r?$" -and $text -match "php-sessions" -and $text -match "cacert\.pem" -and (Get-Item "$h\bin\cacert.pem").Length -gt 100000)
    Check "its file" ((Run php ini path $Php) -eq 0 -and $script:said -match "php\.ini$")
    [IO.File]::WriteAllText($ini, $text.Replace("memory_limit = 1024M", "memory_limit = 3G"))
    Check "the user's value stays" ((Run php reload $Php) -eq 0 -and (Get-Content $ini -Raw) -match "(?m)^memory_limit = 3G\r?$")
    [IO.File]::WriteAllText($ini, [IO.File]::ReadAllText($ini), [Text.UTF8Encoding]::new($true))
    Check "an editor's mark at its start goes, the rest stays" ((Run php reload $Php) -eq 0 -and [IO.File]::ReadAllBytes($ini)[0] -ne 0xEF -and (Get-Content $ini -Raw) -match "(?m)^memory_limit = 3G\r?$")
    Check "the versions" ((Run php status) -eq 0 -and $script:said -match "(?m)^  $yes $([regex]::Escape($Php)) +running +ionCube: no$")

    # ionCube. Not every new PHP has one yet.
    $code = Run php ioncube $Php
    if ($script:said -match "has no loader for PHP") { "skip  ionCube: none for PHP $Php yet" } else {
        Check "ionCube" ($code -eq 0)
        Check "it is loaded" ((Run php status) -eq 0 -and $script:said -match "ionCube: loaded")
        # Workers that began without it.
        $with = [IO.File]::ReadAllText($ini); [IO.File]::WriteAllText($ini, ($with -replace "(?m)^zend_extension=.*ioncube.*\r?\n", ""))
        Run restart "php@$Php" | Out-Null; Start-Sleep 3 <# each worker reads it by itself #>; [IO.File]::WriteAllText($ini, $with); $old = (Get-Content "$h\run\php-$Php.json" -Raw | ConvertFrom-Json).Pid
        Check "workers without it are replaced" ((Run __heal-php) -eq 0 -and (Get-Content "$h\logs\php-heal.log" -Raw -Encoding UTF8) -match "PHP $([regex]::Escape($Php)) .*$yes" -and (Get-Content "$h\run\php-$Php.json" -Raw | ConvertFrom-Json).Pid -ne $old)
        if ($script:bad) { Get-Content "$h\logs\php-heal.log" -Tail 5 -Encoding UTF8 }
        Check "ionCube in all versions" ((Run ioncube) -eq 0 -and $script:said -match "PHP $([regex]::Escape($Php)) $yes")
        $now = (Get-Content "$h\run\php-$Php.json" -Raw | ConvertFrom-Json).Pid
        Check "healthy ones are left alone" ((Run __heal-php) -eq 0 -and (Get-Content "$h\run\php-$Php.json" -Raw | ConvertFrom-Json).Pid -eq $now)
        Run stop "php@$Php" | Out-Null; $loader = (Get-ChildItem "$h\bin\ioncube" -Recurse -Filter "ioncube_loader_win_$Php.dll").FullName
        for ($i = 0; (Test-Path $loader) -and $i -lt 20; $i++) { Remove-Item $loader -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 250 }
        Check "nobody holds the loader after a stop ($i)" (-not (Test-Path $loader))
        Check "a loader that is gone comes back" ((Run php ioncube $Php) -eq 0 -and (Get-ChildItem "$h\bin\ioncube" -Recurse -Filter "ioncube_loader_win_$Php.dll"))
    }

    # All of it again, and gone.
    $was = (Get-Content "$h\run\nginx.pid" -Raw).Trim()
    Check "restart" ((Run restart all) -eq 0 -and (Get-Content "$h\run\nginx.pid" -Raw).Trim() -ne $was -and (Up 3306))
    Check "stop" ((Run stop all) -eq 0 -and -not (Ours) -and -not (Up 3306))
    Check "nothing to stop" ((Run stop all) -eq 0 -and $script:said -eq "  $yes all services stopped")
    Check "the repair after a login starts nothing that was stopped" ((Run __heal-php) -eq 0 -and -not (Ours))

    # The user cancels it: what ran comes back, nothing else.
    Run start all | Out-Null; Run stop redis | Out-Null; $before = (Ours | ForEach-Object Name | Sort-Object -Unique) -join " "
    Set-Content "$h\run\tunnel-gone.pid" 999999
    End-Session cancelled; Check "a tunnel that had ended is not opened again" ($script:said -match "start mariadb" -and $script:said -notmatch "tunnel")
    Remove-Item "$h\run\tunnel-gone.pid" -ErrorAction SilentlyContinue; $again = $script:said -split "`n"
    Check "cancelled: the databases are gone before it goes on" (-not (Ours) -and $again -contains "start mariadb" -and $again -contains "start php@$Php" -and $again -notcontains "start redis")
    foreach ($c in $again) { $w = $c -split " "; Run @w | Out-Null }
    Check "and all of it comes back" (((Ours | ForEach-Object Name | Sort-Object -Unique) -join " ") -eq $before -and (Up 3306))

    # Windows ends the session.
    Run start all | Out-Null; $before = (Ours).Count
    function Closed { ([regex]::Matches(((Get-ChildItem "$h\data-mariadb" -Filter *.err | ForEach-Object { Get-Content $_.FullName -Raw }) -join "`n"), ": Shutdown complete")).Count }
    $closed = Closed; $more = @{ postgresql = "database system is shut down"; mongodb = "shutdown complete|Now exiting" }
    foreach ($t in @($more.Keys)) { if ($tools -contains $t) { Check "$t runs" (Up $(if ($t -eq "mongodb") { 27017 } else { 5432 })); $more[$t] = @($more[$t], (Get-Item "$h\logs\$t.log").Length) } }
    $time = Measure-Command { End-Session really }
    Check "the end of the session: all $before programs in $([int]$time.TotalMilliseconds) ms" ($before -gt 10 -and $time.TotalSeconds -lt 5 -and -not (Ours))
    Check "the database closed its files" ((Closed) -eq $closed + 1)
    foreach ($t in @($more.Keys)) { if ($tools -contains $t) { $script:said = [IO.File]::ReadAllText("$h\logs\$t.log").Substring($more[$t][1]); Check "$t closed its files" ($said -match $more[$t][0]) } }
} finally {
    & $Engine stop all | Out-Null
    Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
}
if ($script:bad) { throw "$script:bad failed" }
exit 0
