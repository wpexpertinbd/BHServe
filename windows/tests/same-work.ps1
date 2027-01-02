# The commands for sites, settings and apps, once done by an older BHServe as it was released (2.7.0: C#) and once by this
# one: the same files, pages and exit codes have to come out. Both at the same time, each in a folder of its own with its own
# ports; real servers of the user on the same computer are not touched. nginx, mkcert and PHP are copies from an installed
# BHServe.
#   windows\tests\same-work.ps1 -Before <folder of the older BHServe> -After <bhserve.exe> -Bin <...\BHServe\bin> -Php 8.4
param([string]$Before, [string]$After, [string]$Bin, [string]$Php = "8.4", [string]$Work = "$env:TEMP\bhserve same work", [string]$Side = "")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

if (-not $Side) {
    # The jobs start in another folder.
    $Before, $After, $Bin = $Before, $After, $Bin | ForEach-Object { Convert-Path $_ }; $Work = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Work)
    # Only a folder an earlier run made is emptied.
    if (Test-Path $Work) {
        if (-not (Test-Path "$Work\bhserve-same-work.txt")) { throw "$Work is there already and was not made by this test - choose another -Work" }
        Remove-Item $Work -Recurse -Force
    }
    New-Item -ItemType Directory -Force $Work | Out-Null; "made by same-work.ps1" | Set-Content "$Work\bhserve-same-work.txt"
    $me = $MyInvocation.MyCommand.Path; $args1 = @($Before, $After, $Bin, $Php, $Work)
    $jobs = foreach ($s in "old", "new") { Start-Job { param($me, $a, $s) & $me -Before $a[0] -After $a[1] -Bin $a[2] -Php $a[3] -Work $a[4] -Side $s } -ArgumentList $me, $args1, $s }
    $jobs | Wait-Job -Timeout 900 | Out-Null
    $jobs | Receive-Job
    $old = @(Import-Clixml "$Work\old.xml"); $new = @(Import-Clixml "$Work\new.xml"); $bad = 0
    # The old list has the PHP of the settings a second time, without its number, and fnm, which it downloads to say that there
    # is no Node.
    # npm and pip write beside BHServe, on a stream of their own: the lines count, not their order.
    function Get-Text($a) {
        if ($a.Step -cmatch "^(status|site list)$") { return ($a.Said -split "`n" | Where-Object { $_ -notmatch "^\s+\S+\s+(php|fnm)\s+installed" }) -join "`n" }
        if ($a.Step -cmatch "^(nodesite npm|pysite pip) ") { return ($a.Said -split "`n" | Sort-Object -CaseSensitive) -join "`n" }
        $a.Said
    }
    for ($i = 0; $i -lt $old.Count; $i++) {
        $a = $old[$i]; $n = $new[$i]; $wrong = @()
        # Since 3.0.3 phpMyAdmin logs in by itself: two more files, and it leads to one of them instead of showing its form.
        # Both have to be there. What its form left in phpMyAdmin's tmp folder is not there either.
        if ($n.Step -ceq "GET phpmyadmin.test") {
            if ($n.Said -cne "302 another page" -or -not $n.Files["\www\phpmyadmin\bhserve-signon.php"] -or -not $n.Files["\www\phpmyadmin\bhserve-logout.php"]) { $wrong += "phpMyAdmin has no automatic login" }
            $a.Said = $n.Said
        }
        foreach ($x in $a, $n) { foreach ($f in @($x.Files.Keys) -match "^\\www\\phpmyadmin\\(bhserve-(signon|logout)\.php|tmp(\\.*)?)$") { $x.Files.Remove($f) } }
        if ($a.Code -ne $n.Code) { $wrong += "exit $($a.Code) / $($n.Code)" }
        foreach ($f in @($a.Files.Keys) + @($n.Files.Keys) | Sort-Object -Unique) { if ("$($a.Files[$f])" -cne "$($n.Files[$f])") { $wrong += "file $f`n--- old`n$($a.Files[$f])`n--- new`n$($n.Files[$f])" } }
        # The old code does not wait for PHP (502) or for nginx's new settings (000) after a change.
        if ($a.Step -cmatch "^(GET|TLS)" -and $a.Said -cne $n.Said -and -not ($a.Said -cmatch "^(502|000)" -and $n.Said -like "200 our*")) { $wrong += "page" }
        # What it says too. These are said in other words now.
        if ($a.Step -cnotmatch "^(GET|TLS|doctor$|uninstall |install php@x|node nothing|node install 22|db create x --engine oracle|site subdomain$|site server shop iis)" -and (Get-Text $a) -cne (Get-Text $n)) { $wrong += "text" }
        if ($wrong) { $bad++; Write-Host "DIFFERENT  $($a.Step)"; $wrong | ForEach-Object { Write-Host "    $_" } } else { Write-Host ("same       {0}  (exit {1}, {2} / {3} ms)" -f $a.Step, $a.Code, $a.Ms, $n.Ms) }
        if ($a.Said -cne $n.Said) { Write-Host "    old: $($a.Said -replace "`n", "`n         ")"; Write-Host "    new: $($n.Said -replace "`n", "`n         ")" }
    }
    if ($bad -or $old.Count -lt 140 -or $old.Count -ne $new.Count) { throw "$bad of $($old.Count) steps differ" }
    Write-Host "all $($old.Count) steps the same"
    return
}

$env:BHSERVE_SKIP_HOSTS = "1"
$h = "$Work\$Side\home"; $www = "$Work\$Side\www"; $env:BHSERVE_HOME = $h; $b = "$Work\$Side\bin\bhserve.exe"
# Ports and a PHP version of each side's own; in the results the ones of "new" are written as those of "old".
$n = if ($Side -eq "old") { 18 } else { 19 }; $http = "${n}080"; $https = "${n}443"; $fake = if ($Side -eq "old") { "8.2" } else { "8.3" }
function Get-Same([string]$t) {
    $t = $t -replace "\S+-debug-\d+\.log", "<npm's own log>"   # its name is the time
    # One worker since 3.0.2: a wanted difference.
    $t = $t -replace "# On Windows only one worker[^`n]*`n", "" -replace "worker_processes auto;", "worker_processes 1;"
    $t = $t.Replace("$Work\$Side", "<work>").Replace("$Work\$Side".Replace("\", "/"), "<work>").Replace("$Work\$Side".Replace("\", "\\"), "<work>")
    [regex]::Replace([regex]::Replace([regex]::Replace($t, "\b19([034]\d\d)\b", '18$1'), "8\.3\b", "8.2").Replace("9183", "9182"), "[ `r]+`n", "`n").TrimEnd()
}
# A JSON file's content, whatever its layout and order.
function Get-Flat($v, $at = "") {
    if ($v -is [array]) { for ($i = 0; $i -lt $v.Count; $i++) { Get-Flat $v[$i] "$at[$i]" } }
    elseif ($v -is [pscustomobject]) { $v.PSObject.Properties | Sort-Object Name | ForEach-Object { Get-Flat $_.Value "$at.$($_.Name)" } } else { "$at=$($v | ConvertTo-Json -Compress)" }
}

New-Item -ItemType Directory -Force "$h\bin\php", $www, "$www\my_project", "$h\bin\mariadb\x\bin" | Out-Null
if ($Side -eq "old") { Copy-Item $Before "$Work\old\bin" -Recurse } else { New-Item -ItemType Directory "$Work\new\bin" | Out-Null; Copy-Item $After $b }
foreach ($t in "nginx", "mkcert") { Copy-Item "$Bin\$t" "$h\bin\$t" -Recurse }
Copy-Item "$Bin\php\$Php" "$h\bin\php\$fake" -Recurse
# Two copies of one PHP build share OPcache's memory by its name, and the second one ends at once ("unusable due to ASLR").
New-Item -ItemType Directory -Force "$h\php\conf.d\$fake" | Out-Null
"opcache.cache_id=bhserve-test-$Side" | Set-Content -Encoding ascii "$h\php\conf.d\$fake\test.ini"
"" | Set-Content "$h\bin\mariadb\x\bin\mysqld.exe"   # so that a Laravel site does not download one

# Every word there is, with nothing or with too little behind it.
$short = @(
    "help", "nonsense", "status", "doctor", "start nothing", "stop nothing", "restart nothing", "enable nothing", "disable nothing", "install nothing", "update nothing", "uninstall nothing", "install php@x",
    "start dnsmasq", "enable dns", "helper status", "bootstrap --web nginx", "secure", "unsecure", "config show", "config nothing", "config set", "loginitem status", "loginitem nothing",
    "site", "site nothing", "site plan", "site plan none", "site subdomain", "site subdomain list none", "site subdomain nothing", "site rm", "site rm none", "site rm none --force", "site rm none --expect-db x", "site php none",
    "nodesite", "nodesite nothing", "nodesite add", "nodesite start none", "nodesite stop none", "nodesite restart none", "nodesite rm none", "nodesite npm none", "nodesite npm none xx",
    "pysite", "pysite nothing", "pysite add", "pysite start none", "pysite stop none", "pysite rm none", "pysite pip none",
    "tunnel", "tunnel nothing", "tunnel start", "tunnel start none", "tunnel stop", "tunnel stop none", "tunnel url", "tunnel url none",
    "php status", "php nothing", "php ini path $fake", "php ini path 1.1", "node list --json", "node nothing", "node install",
    "db create", "db drop", "db passwd", "db nothing", "db fast", "db fast on", "db create a-b", "db drop mysql", "db create x --engine oracle", "db create x --engine mongodb", "db drop", "pg nothing", "pg create", "pg drop",
    "pma nothing", "adminer nothing"
)
$steps = $short + @(
    "config set sites_root $www", "config set http_port $http", "config set https_port $https", "config set default_php $fake",
    "config set default_web iis", "config set autostart true", "config set autostart maybe", "config set autostart false", "config set http_port 0", "config set nothing 1", "config set tld Bad", "config set tld dev-",
    "site add shop --type others --server nginx --https off", "GET shop.test",
    "site add shop.two --type laravel --server nginx --https off --root $www\my_project", "GET shop.two.test",
    "site add UPPER", "site add -x", "site add bad --root $www\a;b", "site add bad --php 9.x", "site add bad --server iis",
    "site subdomain add shop api", "site subdomain add shop api", "site subdomain add shop.two api.shop.test", "site subdomain add shop other.example",
    "site subdomain add shop deep.api", "GET api.shop.test", "site subdomain rm shop deep.api", "site subdomain rm shop nothing",
    "secure shop.test", "TLS shop.test", "site subdomain add shop www", "TLS www.shop.test", "secure nobody.test", "secure bad_name;x",
    "site root shop $www\moved", "GET shop.test", "site root shop $www\a{b", "site php shop $fake", "site php shop default", "site php shop 1", "site php none 8.4",
    "site disable shop", "site disable shop", "status", "site list", "site subdomain list shop", "tunnel start shop", "site enable shop", "site server shop nginx", "site server shop apache", "site server shop iis",
    "site add shop --type others --server nginx --https on", "TLS shop.test", "unsecure shop.test", "unsecure shop.test", "GET shop.test",
    "nodesite add nx --fe-dir $www --fe-cmd none --fe-port ${n}301 --be-dir $www --be-cmd none --be-port ${n}302 --api-paths api,/storage", "nodesite add ny --fe-dir $www --fe-cmd none --fe-port ${n}305 --be-dir $www --be-cmd none --be-port ${n}302 --api /v1",
    "nodesite list", "nodesite stop ny", "nodesite npm ny backend", "nodesite npm ny", "nodesite rm ny", "nodesite add shop --fe-dir $www --fe-cmd x --fe-port ${n}301",
    "nodesite add nx --fe-dir $www --fe-cmd none --fe-port ${n}303", "site add nx", "pysite add px --dir $www --cmd none --port ${n}304 --venv no", "site subdomain add nx www",
    "pysite list", "pysite stop px", "pysite pip px", "pysite add nx --dir $www --port ${n}304", "status", "HAND", "site subdomain add hand x", "site rm hand",
    "config set tld devbox", "GET shop.devbox", "GET api.shop.devbox", "config set http_port ${n}081", "BREAK", "config set http_port ${n}082", "site php shop $fake", "UNBREAK",
    "config set http_port $http", "config set tld test",
    "site plan shop", "site plan shop --json", "site rm shop --purge --expect-path C:\Windows --expect-db ''", "site rm shop --purge", "site plan shop.two --json", "site rm shop.two --purge", "site rm shop",
    "nodesite rm nx", "pysite rm px",
    # With downloads.
    "adminer install", "GET adminer.test", "adminer install", "adminer update", "adminer uninstall", "pma install", "GET phpmyadmin.test", "pma update", "pma uninstall",
    "install mailpit", "install mailpit", "update mailpit", "uninstall mailpit", "uninstall mailpit",
    "node install 22.12.0", "node list", "node list --json", "node use 22.12.0", "node uninstall 22.12.0", "install python", "pysite add py --dir $www\my_project --port ${n}306 --cmd none --venv yes", "pysite pip py", "pysite rm py", "uninstall python",
    "enable php@$fake", "stop php@$fake", "stop nginx"
)

function Get-Files {
    $all = @{}
    foreach ($d in "nginx\sites", "nginx\nginx.conf", "apache", "sites-meta", "node-sites", "py-sites", "config") {
        if (Test-Path "$h\$d") {
            Get-ChildItem "$h\$d" -Recurse -File | ForEach-Object {
                $t = [IO.File]::ReadAllText($_.FullName)
                if ($_.Extension -eq ".json") { $t = (Get-Flat ($t | ConvertFrom-Json)) -join "`n" }
                $all[$_.FullName.Substring($h.Length)] = Get-Same $t
            }
        }
    }
    foreach ($d in "$h\certs", $www) { if (Test-Path $d) { Get-ChildItem $d -Recurse | Where-Object Name -ne ".bhserve-files" <# since 3.0.1 #> | ForEach-Object { $all[$_.FullName.Substring("$Work\$Side".Length)] = "there" } } }
    $all
}
function Get-Page($scheme, $name) {
    $port = (Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json)."${scheme}_port"; $page = "$Work\$Side\page.txt"
    # After a change nginx's old worker still answers for a moment: 0.1 s with one worker, longer with more.
    Start-Sleep -Milliseconds 1500
    # nginx for Windows can refuse a connection for a moment while it reads its settings again: 000 is no answer yet.
    foreach ($try in 1..8) {
        Remove-Item $page -ErrorAction SilentlyContinue
        $code = & curl.exe -s -m 20 --ssl-no-revoke --resolve "${name}:${port}:127.0.0.1" -o $page -w "%{http_code}" "${scheme}://${name}:${port}/"
        if ($code -ne "000") { break }
        Start-Sleep -Milliseconds 250
    }
    if ((Test-Path $page) -and (Select-String $page -Pattern "Welcome to Your New Site" -Quiet)) { "$code our page" } else { "$code another page" }
}

& $b init | Out-Null
$result = foreach ($s in $steps) {
    $t = [Diagnostics.Stopwatch]::StartNew(); $code = 0
    $word, $rest = $s -split " ", 2
    $ErrorActionPreference = "Continue"
    $said = switch -CaseSensitive ($word) {
        "GET" { Get-Page "http" $rest }
        "TLS" { Get-Page "https" $rest }
        "HAND" { [IO.File]::WriteAllText("$h\nginx\sites\hand.conf", "server { listen 127.0.0.1:${n}077; server_name hand.test; root `"$($www -replace '\\', '/')`"; }`n"); "" }
        "BREAK" { [IO.File]::WriteAllText("$h\nginx\sites\zz.conf", "nonsense`n"); "" }
        "UNBREAK" { Remove-Item "$h\nginx\sites\zz.conf"; "" }
        default {
            # The folder has a space in it.
            $words = @($s.Replace($www, "<www>") -split " " | ForEach-Object { if ($_ -eq "''") { '""' } else { $_.Replace("<www>", $www) } })
            $o = & $b @words 2>&1 | ForEach-Object { "$_" }; $code = $LASTEXITCODE; $o
        }
    }
    $ErrorActionPreference = "Stop"
    $said = $said -join "`n"
    if ($s -match "--json$|^config show" -and $said -match "^\s*[\[{]") { $said = (Get-Flat ($said | ConvertFrom-Json)) -join "`n" }
    [pscustomobject]@{ Step = Get-Same $s; Code = $code; Said = Get-Same $said; Files = Get-Files; Ms = $t.ElapsedMilliseconds }
}
$result | Export-Clixml "$Work\$Side.xml" -Depth 5
