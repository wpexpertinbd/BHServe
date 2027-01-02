# phpMyAdmin logs in by itself, and only for the browser of this computer on its own address; and PHP gets the extensions
# sites need. A folder and ports of its own; nginx and PHP are copies from an installed BHServe. The database is the one on
# port 3306, if one runs there: it is only logged in to. Half a minute, with the download of phpMyAdmin.
#   windows\tests\web-login.ps1 -Engine <bhserve.exe> -Bin <...\BHServe\bin> -Php 8.5 [-Password <root's password there>]
param([string]$Engine, [string]$Bin, [string]$Php = "8.5", [string]$Password = "", [string]$Work = "$env:TEMP\bhserve web login $PID")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
if (Test-Path $Work) { throw "$Work is there already" }
$Engine, $Bin = $Engine, $Bin | ForEach-Object { Convert-Path $_ }
# A PHP version BHServe does not use here: its port is free.
$h = "$Work\home"; $www = "$Work\www"; $http = 19280; $fake = "8.1"; $pma = "$www\phpmyadmin"; $script:bad = 0
$env:BHSERVE_HOME = $h; $env:BHSERVE_SKIP_HOSTS = "1"
New-Item -ItemType Directory -Force "$h\bin\php", $www, "$Work\other", "$h\php\conf.d\$fake" | Out-Null
Copy-Item "$Bin\nginx" "$h\bin\nginx" -Recurse; Copy-Item "$Bin\php\$Php" "$h\bin\php\$fake" -Recurse
"opcache.cache_id=bhserve-web-login" | Set-Content -Encoding ascii "$h\php\conf.d\$fake\test.ini"   # not the memory of the PHP it is a copy of
function Run { $ErrorActionPreference = "Continue"; $script:said = (& $Engine @args 2>&1 | ForEach-Object { "$_" }) -join "`n"; $LASTEXITCODE }
function Check($what, $good) { if ($good) { "ok    $what" } else { "FAIL  $what`n$script:said"; $script:bad++ } }
# The answer without following it, or (-L) as a browser does, which keeps its cookies.
function Get-Page([string]$path, [string[]]$more = @()) {
    $ErrorActionPreference = "Continue"
    $out = & curl.exe -s -m 30 --resolve "phpmyadmin.test:${http}:127.0.0.1" --resolve "evil.test:${http}:127.0.0.1" -w "`n%{http_code} %{num_redirects} %{redirect_url}" @more $(if ($path -like "http*") { $path } else { "http://phpmyadmin.test:$http/$path" })
    $script:said = $out -join "`n"; $script:said
}
function Wait-Free([string]$file) { foreach ($i in 1..30) { try { [IO.File]::Open($file, "Open", "ReadWrite", "None").Close(); return } catch { Start-Sleep 1 } } }   # a virus scanner looks at new files
$jar = "$Work\cookies"; $browser = "-L", "--max-redirs", "8", "-c", $jar, "-b", $jar
try {
    # ── extensions ──
    $dir = (Get-ChildItem "$h\bin\php\$fake" -Recurse -Filter php.exe | Select-Object -First 1).DirectoryName; $ini = "$dir\php.ini"
    $new = "soap", "sockets", "sodium", "gmp", "xsl", "sqlite3", "pdo_sqlite", "ftp"
    # As BHServe 3.0.2 left it: some off, some without a line. And the variable of another PHP tool, whose php.ini has none.
    (Get-Content $ini) | Where-Object { $_ -notmatch "^;?extension=(soap|gmp)\b" } | ForEach-Object { $_ -replace "^extension=($($new -join '|'))\b", ';extension=$1' } | Set-Content -Encoding ascii $ini
    "memory_limit=1M" | Set-Content "$Work\other\php.ini"; $env:PHPRC = "$Work\other"
    Run init | Out-Null; Run config set sites_root $www | Out-Null; Run config set http_port $http | Out-Null; Run config set default_php $fake | Out-Null
    Check "PHP gets what sites need" ((Run php extensions $fake) -eq 0 -and -not ($new | Where-Object { $script:said -notmatch "\b$_\b" }) -and $script:said -notmatch "can't load")
    Check "once is enough" ((Run php extensions $fake) -eq 0 -and $script:said -match "has all the extensions")
    $env:PHPRC = ""; $modules = & "$dir\php.exe" -m; $script:said = $modules -join " "
    Check "it loads them, and does not complain" (-not ($new + "curl", "intl", "zip", "gd", "mysqli", "pdo_mysql", "pgsql", "Zend OPcache" | Where-Object { $modules -notcontains $_ }) -and $script:said -notmatch "Warning")
    Wait-Free "$dir\ext\php_gmp.dll"; "broken" | Set-Content "$dir\ext\php_gmp.dll"; (Get-Content $ini) -replace "^extension=(gmp|soap)\b", ';extension=$1' | Set-Content -Encoding ascii $ini
    Check "a damaged one is named, and stays off" ((Run php extensions $fake) -eq 0 -and $script:said -match "! .*can't load gmp: .+" -and $script:said -match "more extensions now: soap" -and -not (Select-String -Quiet -Path $ini -Pattern "^extension=gmp"))
    Remove-Item "$dir\ext\php_soap.dll"; Wait-Free "$dir\ext\php_pgsql.dll"; "broken" | Set-Content "$dir\ext\php_pgsql.dll"
    (Get-Content $ini) -replace "^extension=(pgsql|soap)\b", ';extension=$1' | Where-Object { $_ -notmatch "^; BHServe" } | Set-Content -Encoding ascii $ini   # one that was never started
    Check "one whose file is gone is named too" ((Run php extensions $fake) -eq 0 -and $script:said -match "no file for: soap" -and $script:said -match "can't load pgsql" -and $script:said -notmatch "has all")
    $loader = "$h\bin\ioncube\nonts-vc16\ioncube"; New-Item -ItemType Directory -Force $loader | Out-Null; "broken" | Set-Content "$loader\ioncube_loader_win_$fake.dll"
    "; mine`nzend_extension=C:\old\ioncube_loader_win.dll`nmemory_limit=300M" | Set-Content -Encoding ascii "$h\php\conf.d\$fake\00-ioncube.ini"; $text = Get-Content $ini -Raw
    Check "ionCube that PHP can't load is not left on" ((Run php ioncube $fake) -eq 1 -and $script:said -match "can't load ionCube" -and (Get-Content $ini -Raw) -ceq $text)
    Check "what the user has beside it stays" (((Get-Content "$h\php\conf.d\$fake\00-ioncube.ini") -join "|") -eq "; mine|memory_limit=300M")

    # ── a project of the user with this name ──
    New-Item -ItemType Directory -Force $pma | Out-Null; "<?php // mine" | Set-Content "$pma\index.php"; Run site add phpmyadmin --root $pma --server nginx --https off | Out-Null
    Run start all | Out-Null; Check "a project called phpmyadmin is left alone" (((Get-ChildItem $pma -Name -Force) -join " ") -eq "index.php")
    Check "nothing that failed comes back with a start" (-not (Select-String -Quiet -Path $ini -Pattern "^extension=(pgsql|gmp)\b"))
    Run stop all | Out-Null; Run site rm phpmyadmin | Out-Null; Remove-Item "$pma\index.php"; Remove-Item $pma

    # ── phpMyAdmin ──
    Check "phpMyAdmin" ((Run pma install) -eq 0 -and $script:said -notmatch "automatic login")
    Check "its settings" ((Get-Content "$pma\config.inc.php" -Raw) -match "'signon'" -and (Test-Path "$pma\bhserve-signon.php") -and (Test-Path "$pma\bhserve-logout.php") -and -not (Select-String -Quiet -Path "$pma\*.php" -Pattern "@@[A-Z]+@@"))
    Check "PHP starts" ((Run start php@$fake) -eq 0); Check "nginx starts" ((Run start nginx) -eq 0)
    foreach ($i in 1..20) { if ((Get-Page "bhserve-logout.php") -match "`n200 ") { break }; Start-Sleep 1 }
    $set = Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json; $set | Add-Member -Force root_password $Password; $set | ConvertTo-Json | Set-Content -Encoding utf8 "$h\config\bhserve.json"   # with the mark PowerShell 5 writes
    Check "this computer's browser is logged in" ((Get-Page "bhserve-signon.php") -match "`n302 0 http://phpmyadmin.test:$http/index.php\?server=1&bhs=\w+$")
    # nginx hangs up on a name it does not know (000): the page is not even asked.
    Check "not under another name" ((Get-Page "http://evil.test:$http/bhserve-signon.php") -match "`n(403|000) ")
    Check "not with another name in the request" ((Get-Page "bhserve-signon.php" "-H", "Host: evil.test") -match "`n(403|000) ")
    Check "not through a tunnel" ((Get-Page "bhserve-signon.php" "-H", "CF-Ray: 1") -match "`n403 " -and (Get-Page "bhserve-signon.php" "-H", "X-Forwarded-For: 203.0.113.5") -match "`n403 ")
    Check "the password is in none of the pages" (-not (Select-String -Quiet -SimpleMatch -Path "$pma\*.php" -Pattern $(if ($Password) { $Password } else { "root_password' =>" })))
    $runs = [bool](Get-NetTCPConnection -State Listen -LocalPort 3306 -ErrorAction SilentlyContinue)
    if ($runs) {
        $page = Get-Page "" $browser; $script:said = $page.Substring([Math]::Max(0, $page.Length - 300))
        Check "opened: root is logged in" ($page -match "server_databases|route=/server/databases" -and $page -match "`n200 [1-4] ")
        $set | ConvertTo-Json | Set-Content -Encoding unicode "$h\config\bhserve.json"; Remove-Item $jar
        Check "also with settings Notepad saved as UTF-16" ((Get-Page "" $browser) -match "server_databases|route=/server/databases")
        Check "Log out ends it" ((Get-Page "bhserve-logout.php" $browser) -match "You're logged out")
        $set.root_password = "not it"; $set | ConvertTo-Json | Set-Content -Encoding utf8 "$h\config\bhserve.json"
    }
    Remove-Item $jar -ErrorAction SilentlyContinue
    Check "no login possible: it says so and does not go in circles" ((Get-Page "" $browser) -match "can't log in as root" -and $script:said -match "`n200 [1-4] ")
    Check "the other user's login form" ((Get-Page "index.php?server=2" $browser) -match "pma_username" -and $script:said -match "`n200 ")

    # ── one from before 3.0.3 ──
    $old = "<?php`n`$cfg['blowfish_secret'] = 'ABCDEF0123456789ABCDEF0123456789';`n`$i = 0; `$i++;`n`$cfg['Servers'][`$i]['host'] = '127.0.0.1';`n`$cfg['Servers'][`$i]['port'] = '3306';`n`$cfg['Servers'][`$i]['auth_type'] = 'cookie';`n`$cfg['Servers'][`$i]['AllowNoPassword'] = true;`n"
    Remove-Item "$pma\bhserve-*.php"; [IO.File]::WriteAllText("$pma\config.inc.php", $old); Run start all | Out-Null; $text = Get-Content "$pma\config.inc.php" -Raw
    Check "an older one gets it with Start All" ($text -match "'signon'" -and $text -match "ABCDEF0123456789ABCDEF0123456789" -and (Test-Path "$pma\bhserve-signon.php"))
    $mine = $old + "`$cfg['MaxRows'] = 100;`n"; Remove-Item "$pma\bhserve-*.php"; [IO.File]::WriteAllText("$pma\config.inc.php", $mine); Run start all | Out-Null
    Check "settings of the user stay" ((Get-Content "$pma\config.inc.php" -Raw) -ceq $mine -and -not (Test-Path "$pma\bhserve-signon.php") -and $script:said -notmatch "your own settings")
    Check "and it is said how to get it" ((Run pma install) -eq 0 -and $script:said -match "! .*your own settings" -and (Get-Content "$pma\config.inc.php" -Raw) -ceq $mine)
    Check "it goes completely" ((Run pma uninstall) -eq 0 -and -not (Test-Path $pma))
} finally {
    $env:PHPRC = ""; Run stop all | Out-Null
    foreach ($i in 1..15) { Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue; if (-not (Test-Path $Work)) { break }; Start-Sleep 1 }
}
if ($script:bad) { throw "$script:bad checks failed" }
"all of it is right"
