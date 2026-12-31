# What bhserve.exe refuses, keeps and repairs. A folder of its own, no servers, half a minute.
#   windows\tests\careful.ps1 -Engine <bhserve.exe>
param([string]$Engine, [string]$Work = "$env:TEMP\bhserve careful $PID")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
if (Test-Path $Work) { throw "$Work is there already" }
$h = "$Work\home"; $www = "$Work\www"; $sites = "$h\nginx\sites"; $env:BHSERVE_HOME = $h; $env:BHSERVE_SKIP_HOSTS = "1"; $script:bad = 0
New-Item -ItemType Directory -Force $sites, $www, "$h\config", "$h\certs", "$h\node-sites", "$h\sites-meta" | Out-Null
# PowerShell 5 leaves an empty word out.
function Run { $ErrorActionPreference = "Continue"; $words = @($args | ForEach-Object { if ($_ -eq "") { "`"`"" } else { $_ } }); $script:said = (& $Engine @words 2>&1 | ForEach-Object { "$_" }) -join "`n"; $LASTEXITCODE }
function Check($what, $good) { if ($good) { "ok    $what" } else { "FAIL  $what`n$script:said"; $script:bad++ } }
function Site($name, $text) { [IO.File]::WriteAllText("$sites\$name.conf", $text) }
function Plan($name) { Run site plan $name --json | Out-Null; $script:said | ConvertFrom-Json }
function Port($name) { [int][regex]::Match((Get-Content "$sites\$name.conf*" -Raw), "listen\s+(?:127\.0\.0\.1:)?(\d+)").Groups[1].Value }
function Names($name) { ([regex]::Match((Get-Content "$sites\$name.conf*" -Raw), "server_name\s+([^;]+);").Groups[1].Value -split "\s+") -join " " }
$slash = $www.Replace("\", "/")
try {
    Remove-Item "$h\config"
    Check "nothing before the first setup" ((Run site add shop) -eq 1 -and $script:said -match "not initialized" -and -not (Test-Path "$h\config"))
    Check "the first setup" ((Run init) -eq 0)
    Check "a setting" ((Run config set sites_root $www) -eq 0)
    Check "a site" ((Run site add shop --server nginx --type others) -eq 0)
    Check "(control) its own folder goes with it" ((Plan shop).files.path -match "^.:.*\\www\\shop$")   # TEMP can be a short name (RUNNER~1)

    # Folders of others.
    Site "docs" "server { server_name docs.test; location /d/ { alias `"$slash/shop/docs/`"; } }"
    $p = Plan shop; Check "another site's alias in one line" (-not $p.files.path -and -not $p.files.delete -and $p.files.reason -match "also used by another site")
    Remove-Item "$sites\docs.conf"
    New-Item -ItemType Directory -Force "$www\half" | Out-Null
    Site "half" "server {`n    server_name half.test;`n    root `"$slash/half;old`";`n}"
    $p = Plan half; Check "a ; in a folder's name is no other folder" (-not $p.files.path -and $p.files.reason -match "does not exist")
    Site "half" "server {`n    server_name half.test;`n    root half;`n}"
    $p = Plan half; Check "a folder that is not named in full" ($p.name -eq "half" -and -not $p.files.path)
    Remove-Item "$sites\half.conf"

    # Removed with its files: only what was shown, and only its own.
    Run site add one --type others --https off | Out-Null; $p = (Plan one).files.path
    foreach ($w in @("--expect-path", "", "--expect-db", ""), @("--expect-path", $p, "--expect-db", "one"), @("--expect-path"), @("--expect-path", $p, "--expect-db"), @("--expect-db", "--expect-path", "--expect-db", ""), @("--force")) { Check "not agreed: $w" ((Run site rm one --purge @w) -eq 1 -and (Test-Path $p) -and (Test-Path "$sites\one.conf")) }
    Check "an agreement without --purge" ((Run site rm one --expect-path $p) -eq 1 -and (Test-Path "$sites\one.conf"))
    Check "all of it goes" ((Run site rm one --purge --expect-path $p --expect-db "") -eq 0 -and -not (Test-Path $p) -and -not (Test-Path "$sites\one.conf") -and -not (Test-Path "$h\sites-meta\one.json"))
    Run site add two --type others --https off | Out-Null
    Check "without --purge the files stay" ((Run site rm two) -eq 0 -and (Test-Path "$www\two") -and -not (Test-Path "$sites\two.conf"))
    New-Item -ItemType Directory -Force "$www\elsewhere", "$www\off" | Out-Null
    Run site add off --type others --root "$www\elsewhere" --https off | Out-Null; Run site disable off | Out-Null; $p = (Plan off).files.path
    Check "a disabled site goes with its own folder" ($p -match "elsewhere$" -and (Run site rm off --purge --expect-path $p --expect-db "") -eq 0 -and -not (Test-Path "$www\elsewhere") -and (Test-Path "$www\off"))
    Run site add withdb --type others --https off | Out-Null; $p = (Plan withdb).files.path
    $m = Get-Content "$h\sites-meta\withdb.json" -Raw | ConvertFrom-Json; $m.Database = "withdb"; $m.DbEngine = "mariadb"; [IO.File]::WriteAllText("$h\sites-meta\withdb.json", ($m | ConvertTo-Json))
    Check "its database's server is off: nothing goes" ((Run site rm withdb --purge --expect-path $p --expect-db withdb) -eq 1 -and $script:said -match "start MariaDB" -and (Test-Path $p))
    Run site rm withdb | Out-Null
    Check "a site that is not there" ((Run site plan nope) -eq 1 -and (Run site rm nope --purge) -eq 1)
    foreach ($f in "c.test.pem", "c.test-key.pem") { "x" | Set-Content "$h\certs\$f" }
    Check "https off removes an old certificate" ((Run site add c --type others --https off) -eq 0 -and -not (Test-Path "$h\certs\c.test.pem") -and (Get-Content "$sites\c.conf" -Raw) -notmatch "ssl_certificate ")
    Run site rm c | Out-Null

    # Apps. There is no Node here, so none starts, but what was saved stays.
    New-Item -ItemType Directory -Force "$www\app" | Out-Null; $fe = "--fe-dir", "$www\app", "--fe-cmd", "exit 1", "--fe-port"; $be = "--be-dir", "$www\app", "--be-cmd", "exit 2", "--be-port", "8100"
    Check "an app that can't start says so" ((Run nodesite add app @fe 3100 @be --api-paths "api|storage") -eq 1 -and (Test-Path "$h\node-sites\app.json"))
    Run site subdomain add app m | Out-Null; Run nodesite add app @fe 3200 | Out-Null; $a = Get-Content "$h\node-sites\app.json" -Raw | ConvertFrom-Json; $t = Get-Content "$sites\app.conf" -Raw
    Check "adding it again is a change of it" ($a.Frontend.Port -eq 3200 -and -not $a.Backend -and $t -match ":3200" -and $t -notmatch "8100" -and (Names app) -eq "app.test m.app.test")
    Check "its name is taken" ((Run site add app) -eq 1 -and (Run pysite add app --dir "$www\app" --port 5000 --venv no) -eq 1 -and (Get-Content "$sites\app.conf" -Raw) -ceq $t)
    Check "half a backend, and no such path" ((Run nodesite add app @fe 3200 --be-dir "$www\app" --be-port 8100) -eq 1 -and (Run nodesite add app @fe 3200 @be --api-paths "a;b") -eq 1 -and (Get-Content "$sites\app.conf" -Raw) -ceq $t)
    Run nodesite add app @fe 3200 @be --api-paths "api|storage" | Out-Null
    Check "two paths go to the backend" ((Get-Content "$sites\app.conf" -Raw) -match "\(api\|storage\)")
    Check "what an app needs" ((Run nodesite add) -eq 1 -and (Run pysite add px --port 5000) -eq 1 -and (Run pysite add px --dir "$www\nothing" --port 5000) -eq 1 -and (Run nodesite stop nope) -eq 1 -and (Run nodesite npm app xx) -eq 1 -and (Run pysite pip nope) -eq 1)

    # A setting that every site has in it.
    Run site subdomain add shop api | Out-Null; Run site add dis --type others --https off | Out-Null; Run site disable dis | Out-Null
    Run config set http_port 18081 | Out-Null
    Check "a port for all of them" ((Port shop) -eq 18081 -and (Port app) -eq 18081 -and (Port dis) -eq 18081)
    Check "an ending for all of them" ((Run config set tld devbox) -eq 0 -and (Names shop) -eq "shop.devbox api.shop.devbox" -and (Names app) -eq "app.devbox m.app.devbox" -and (Names dis) -eq "dis.devbox" -and (Test-Path "$sites\dis.conf.disabled"))
    Run config set tld test | Out-Null; Run nodesite rm app | Out-Null; Run site rm dis | Out-Null; Run site subdomain rm shop api | Out-Null
    Check "start at launch" ((Run config set autostart true) -eq 0 -and (Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json).start_services_on_launch -eq $true -and (Run config set autostart maybe) -eq 1)

    # A program with the number of one of ours from before.
    $other = Start-Process ping "-n 90 127.0.0.1" -PassThru -WindowStyle Hidden
    try {
        New-Item -ItemType Directory -Force "$h\run", "$h\py-sites" | Out-Null
        '{"Name":"x","ApiPath":"api","Frontend":{"Dir":"C:\\x","Cmd":"none","Port":18305}}' | Set-Content -Encoding ascii "$h\node-sites\x.json"; '{"Name":"y","Dir":"C:\\x","Port":18306}' | Set-Content -Encoding ascii "$h\py-sites\y.json"
        foreach ($f in "php-8.4", "nginx", "redis", "mailpit", "nodesite-x-frontend", "pysite-y") { "{""pid"":$($other.Id),""port"":9084}" | Set-Content -Encoding ascii "$h\run\$f.json"; (Get-Item "$h\run\$f.json").LastWriteTime = (Get-Date).AddHours(-1) }
        "$($other.Id)" | Set-Content -Encoding ascii "$h\run\nginx.pid"; (Get-Item "$h\run\nginx.pid").LastWriteTime = (Get-Date).AddHours(-1)
        foreach ($w in "php@8.4", "nginx", "redis", "mailpit", "all") { Run stop $w | Out-Null }; Run nodesite stop x | Out-Null; Run pysite stop y | Out-Null
        Check "somebody else's program is not stopped" (-not $other.WaitForExit(300))
    } finally { $other.Kill() }
    Remove-Item "$h\node-sites\x.json", "$h\py-sites\y.json"
    Check "what is not installed does not start" ((Run start nginx) -eq 1 -and (Run start php@8.4) -eq 1 -and (Run enable nonsense) -eq 1 -and (Run nonsense) -eq 1)
    Check "parts of the other systems" ((Run start dnsmasq) -eq 0 -and (Run helper status) -eq 0 -and (Run bootstrap --web nginx) -eq 0)

    # Site settings that make every page wait for Windows' localhost.
    New-Item -ItemType Directory -Force "$www\shop\vendor\x" | Out-Null; $wp = "<?php // $([char]0xe9)`r`ndefine( 'DB_HOST', 'localhost' );`r`n"
    foreach ($f in "wp-config.php", "vendor\x\config.php") { [IO.File]::WriteAllText("$www\shop\$f", $wp, [Text.Encoding]::GetEncoding(28591)) }
    Check "localhost in a site's settings" ((Run __dbhost-fix) -eq 0 -and [IO.File]::ReadAllText("$www\shop\wp-config.php", [Text.Encoding]::GetEncoding(28591)) -ceq $wp.Replace("'localhost'", "'127.0.0.1'") -and (Get-Content "$www\shop\vendor\x\config.php" -Raw) -match "localhost")
    Remove-Item "$www\shop\vendor", "$www\shop\wp-config.php" -Recurse
    # The same with other names, and another command that says it.
    [IO.File]::WriteAllText("$www\shop\WP-CONFIG.PHP", $wp, [Text.Encoding]::GetEncoding(28591)); [IO.File]::WriteAllText("$www\shop\.env", "DB_HOST=localhost`n", [Text.UTF8Encoding]::new($true))
    Check "names in capitals, and an editor's mark" ((Run __dbhost-fix) -eq 0 -and (Get-Content "$www\shop\WP-CONFIG.PHP" -Raw) -match "'127\.0\.0\.1'" -and (Get-Content "$www\shop\.env" -Raw) -match "DB_HOST=127\.0\.0\.1")
    Remove-Item "$www\shop\WP-CONFIG.PHP", "$www\shop\.env"

    # BHServe's own folder, and a site without its WordPress.
    New-Item -ItemType Directory -Force "$h\data-mariadb\x" | Out-Null; Run site add own --type others --root "$h\data-mariadb\x" --https off | Out-Null
    $p = Plan own; Check "a folder of BHServe itself" (-not $p.files.path -and (Run site rm own --purge) -eq 0 -and (Test-Path "$h\data-mariadb\x"))
    # A server that can't run, or a real one would be downloaded.
    Remove-Item "$h\data-mariadb" -Recurse; New-Item -ItemType Directory -Force "$h\bin\mariadb\bin" | Out-Null; "x" | Set-Content "$h\bin\mariadb\bin\mysqld.exe"
    Check "a site without its WordPress says so, and is there" ((Run site add wp --type wordpress) -eq 1 -and $script:said -match "WordPress is not installed" -and (Test-Path "$sites\wp.conf"))
    Run site rm wp --purge | Out-Null; New-Item -ItemType Directory -Force "$www\wp" | Out-Null; "" | Set-Content "$www\wp\wp-load.php"
    Check "WordPress that is there needs no database of ours" ((Run site add wp --type wordpress) -eq 0)
    Run site rm wp | Out-Null; Remove-Item "$h\bin\mariadb" -Recurse

    # Files written by hand.
    "x" | Set-Content "$h\certs\hand.test.pem"; "x" | Set-Content "$h\certs\hand.test-key.pem"
    Site "hand" "server { server_name hand.test; ssl_certificate x.pem; }"
    Check "its certificate stays" ((Run unsecure hand.test) -eq 1 -and (Test-Path "$h\certs\hand.test.pem"))
    $bytes = [byte[]](0x23, 0x20, 0xe9, 0xfc, 0x0a, 0x23, 0x0a); [IO.File]::WriteAllBytes("$sites\hand.conf", $bytes)
    $off = Run site disable hand; $was = Test-Path "$sites\hand.conf.disabled"; $on = Run site enable hand
    Check "off and on again it is the same file" ($off -eq 0 -and $was -and $on -eq 0 -and "$([IO.File]::ReadAllBytes("$sites\hand.conf"))" -eq "$bytes")
    Remove-Item "$sites\hand.conf"

    # HTTPS, with a mkcert that only writes files and names no authority: this computer's trust is not touched.
    New-Item -ItemType Directory -Force "$h\bin\mkcert" | Out-Null; $pem = "$h\certs\shop.test.pem"; $key = "$h\certs\shop.test-key.pem"
    Add-Type -OutputType ConsoleApplication -OutputAssembly "$h\bin\mkcert\mkcert.exe" -TypeDefinition 'using System; using System.IO; class M { static int Main(string[] a) { int made = 0; bool bad = Environment.GetEnvironmentVariable("FAKE_MKCERT") == "bad"; for (int i = 0; i + 1 < a.Length; i++) if (a[i] == "-cert-file" || a[i] == "-key-file") { File.WriteAllText(a[i + 1], bad ? "half" : "-----BEGIN " + Guid.NewGuid() + " " + String.Join(" ", a)); made++; } return bad && made > 0 ? 1 : 0; } }'
    function Both { "$([IO.File]::ReadAllText($pem)) $([IO.File]::ReadAllText($key))" }
    # The site's file can be read, but not replaced.
    function Locked($file, [scriptblock]$what) { $open = [IO.File]::Open($file, "Open", "Read", "Read"); try { & $what } finally { $open.Close() } }
    $code = Locked "$sites\shop.conf" { Run secure shop.test }
    Check "a site that can't be written gets no certificate" ($code -eq 1 -and -not (Test-Path $pem) -and -not (Test-Path $key))
    Check "HTTPS" ((Run secure shop.test) -eq 0 -and (Both) -match "BEGIN .* shop\.test" -and (Get-Content "$sites\shop.conf" -Raw) -match "ssl_certificate ")
    $was = Both; $env:FAKE_MKCERT = "bad"; $code = Run secure shop.test; Remove-Item Env:FAKE_MKCERT
    Check "half a certificate does not take the place of a good one" ($code -eq 1 -and (Both) -ceq $was)
    [IO.File]::AppendAllText("$sites\shop.conf", "# changed`n")   # or there is nothing to write
    $code = Locked "$sites\shop.conf" { Run secure shop.test }
    Check "the change failed: the certificate is the old one" ($code -eq 1 -and (Both) -ceq $was)
    $code = Locked "$h\config\bhserve.json" { Run config set tld box }
    Check "the ending could not be saved: no certificates for it" ($code -eq 1 -and -not (Get-ChildItem "$h\certs" -Filter "*.box*") -and (Both) -ceq $was)
    $env:BHSERVE_SKIP_HOSTS = "refused"; $code = Run config set tld box; $env:BHSERVE_SKIP_HOSTS = "1"
    Check "the names of a new ending were refused: no certificates for it" ($code -eq 1 -and $script:said -match "nothing was changed" -and -not (Get-ChildItem "$h\certs" -Filter "*.box*") -and (Test-Path $pem) -and (Test-Path $key) -and (Names shop) -eq "shop.test" -and (Get-Content "$sites\shop.conf" -Raw) -match "ssl_certificate ")
    Check "a new subdomain is in it" ((Run site subdomain add shop api) -eq 0 -and (Both) -match "api\.shop\.test" -and (Run site subdomain rm shop api) -eq 0)
    Check "no work is left" (-not (Get-ChildItem "$h\tmp" -Filter "get-*" -ErrorAction SilentlyContinue))
    Check "http again" ((Run unsecure shop.test) -eq 0 -and -not (Test-Path $pem) -and -not (Test-Path $key))
    Remove-Item "$h\bin\mkcert" -Recurse

    # Names of before.
    '{"Name":"old-","ApiPath":"api","Frontend":{"Dir":"C:\\x","Cmd":"none","Port":18305}}' | Set-Content -Encoding ascii "$h\node-sites\old-.json"
    Check "an app with an old kind of name can be removed" ((Run nodesite rm old-) -eq 0 -and -not (Test-Path "$h\node-sites\old-.json"))

    # Settings.
    '{"tld":"box","other":"kept"}' | Set-Content -Encoding Unicode "$h\config\bhserve.json"
    Check "settings saved as UTF-16 are kept" ((Run config set default_web nginx) -eq 0 -and (Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json).other -eq "kept")
    '{"tld":"box",' | Set-Content -Encoding ascii "$h\config\bhserve.json"
    Check "what was in a damaged file stays beside it" ((Run config set default_web nginx) -eq 0 -and (Get-Content "$h\config\bhserve.json.damaged" -Raw) -match "box")
    [IO.File]::WriteAllText("$h\config\bhserve.json", '{"tld":"test","root_password":"sEcret","root_passwords":{"mysql":"sEcret"}}')
    Check "no password is shown with the settings" ((Run config show) -eq 0 -and $script:said -notmatch "sEcret" -and $script:said -match '"tld": "test"' -and $script:said -match "\(saved\)")
    [IO.File]::WriteAllText("$h\config\bhserve.json", '{"tld":"test"}'); (Get-Item "$h\config\bhserve.json").IsReadOnly = $false
    $open = [IO.File]::Open("$h\config\bhserve.json", "Open", "Read", "Read")   # it can be read, but not replaced
    try { $code = Run config set tld box } finally { $open.Close() }
    Check "no new names when the settings can't be saved" ($code -eq 1 -and $script:said -notmatch "hosts skipped" -and (Get-Content "$sites\shop.conf" -Raw) -match "shop\.test")

    # The settings are the usual ones now, and the usual sites folder is the user's own.
    Run config set sites_root $www | Out-Null
    if ((Get-Content "$h\config\bhserve.json" -Raw | ConvertFrom-Json).sites_root -ne $www) { throw "the test would work in the user's own sites folder" }

    # Downloads (needs the internet).
    Check "a first install" ((Run install mailpit) -eq 0)
    $exe = Get-ChildItem "$h\bin" -Recurse -Filter mailpit.exe | Select-Object -First 1 -ExpandProperty FullName
    [IO.File]::AppendAllText($exe, "old"); $was = (Get-FileHash $exe).Hash
    Check "an update" ((Run update mailpit) -eq 0 -and (Get-FileHash $exe).Hash -ne $was)
    Check "nothing is left behind" (-not (Get-ChildItem $h -Recurse -Force | Where-Object { $_.Name -match "\.(new|old|gone)$|^get-.*-\d+$" }))
    Check "it goes" ((Run uninstall mailpit) -eq 0 -and -not (Test-Path $exe) -and -not (Get-ChildItem "$h\bin" -Filter "mailpit*"))
    New-Item -ItemType Directory -Force "$h\bin\mailpit.old" | Out-Null; "x" | Set-Content "$h\bin\mailpit.old\mailpit.exe"
    Check "what an update that was cut off left is not deleted" ((Run uninstall mailpit) -eq 0 -and $script:said -match "not installed" -and (Test-Path "$h\bin\mailpit.old\mailpit.exe"))
    Remove-Item "$h\bin\mailpit.old" -Recurse
    New-Item -ItemType Directory -Force "$h\pgdata" | Out-Null; "x" | Set-Content "$h\pgdata\base"
    Check "databases of an unknown PostgreSQL" ((Run install postgresql) -eq 1 -and $script:said -match "which PostgreSQL")
    Check "a version that does not exist" ((Run install php@5.1) -eq 1)

    # The web tools: only their own files.
    New-Item -ItemType Directory -Force "$www\adminer" | Out-Null; "<?php // mine" | Set-Content "$www\adminer\index.php"
    Check "Adminer is not put over other files" ((Run adminer install) -eq 1 -and (Get-Content "$www\adminer\index.php") -match "mine" -and -not (Test-Path "$www\adminer\adminer.php"))
    Remove-Item "$www\adminer" -Recurse
    Check "Adminer" ((Run adminer install) -eq 0 -and (Get-Content "$www\adminer\adminer.php" -TotalCount 9 | Out-String) -match "adminer\.org" -and (Test-Path "$www\adminer\bhserve-login.php"))
    "x" | Set-Content "$www\adminer\mine.txt"; $page = Get-Content "$www\adminer\index.php" -Raw; "old" | Set-Content "$www\adminer\bhserve-login.php"
    Check "an update of it" ((Run adminer update) -eq 0 -and (Get-Content "$www\adminer\index.php" -Raw) -ceq $page -and (Get-Content "$www\adminer\bhserve-login.php" -Raw) -match "<\?php")
    "<?php // mine" | Set-Content "$www\adminer\index.php"
    Check "a page of the user in it stays" ((Run adminer update) -eq 0 -and $script:said -match "your own page" -and (Get-Content "$www\adminer\index.php") -eq "<?php // mine" -and (Test-Path "$www\adminer\adminer.php"))
    Check "it goes, other files stay" ((Run adminer uninstall) -eq 0 -and ((Get-ChildItem "$www\adminer" -Name) -join " ") -eq ".bhserve-files index.php mine.txt" -and -not (Test-Path "$sites\adminer.conf"))
    Check "and it can come back to them, too" ((Run adminer install) -eq 0 -and (Get-Content "$www\adminer\index.php") -eq "<?php // mine" -and (Test-Path "$www\adminer\adminer.php") -and (Run adminer uninstall) -eq 0 -and (Test-Path "$www\adminer\mine.txt"))
    Check "phpMyAdmin" ((Run pma install) -eq 0 -and (Get-Content "$www\phpmyadmin\config.inc.php" -Raw) -match "blowfish_secret")
    "mine" | Set-Content "$www\phpmyadmin\config.inc.php"; "x" | Set-Content "$www\phpmyadmin\mine.php"; New-Item -ItemType Directory "$www\phpmyadmin\themes\mine" | Out-Null; "x" | Set-Content "$www\phpmyadmin\themes\mine\a.css"; "x" | Set-Content "$www\phpmyadmin\js\mine.js"
    # Other sites, whose names an update used for itself up to 3.0.
    foreach ($n in "new", "old") { New-Item -ItemType Directory "$www\phpmyadmin.bhserve-$n" | Out-Null; "x" | Set-Content "$www\phpmyadmin.bhserve-$n\index.php" }
    Check "an update keeps its settings, and files of the user" ((Run pma update) -eq 0 -and (Get-Content "$www\phpmyadmin\config.inc.php") -eq "mine" -and (Test-Path "$www\phpmyadmin\mine.php") -and (Test-Path "$www\phpmyadmin\themes\mine\a.css") -and (Test-Path "$www\phpmyadmin\js\mine.js") -and (Test-Path "$www\phpmyadmin\index.php"))
    Check "a site with a name like that stays" ((Test-Path "$www\phpmyadmin.bhserve-new\index.php") -and (Test-Path "$www\phpmyadmin.bhserve-old\index.php"))
    Check "it goes, files of the user stay" ((Run pma uninstall) -eq 0 -and $script:said -match "left your other files" -and ((Get-ChildItem "$www\phpmyadmin" -Recurse -File -Force -Name | Sort-Object) -join " ") -eq ".bhserve-files js\mine.js mine.php themes\mine\a.css")
    Check "and it can come back to them" ((Run pma install) -eq 0 -and (Test-Path "$www\phpmyadmin\index.php") -and (Get-Content "$www\phpmyadmin\js\mine.js") -eq "x" -and (Run pma uninstall) -eq 0 -and (Get-Content "$www\phpmyadmin\mine.php") -eq "x")
    Check "no work of it is left" (-not (Get-ChildItem $www -Force | Where-Object Name -like ".bhserve*"))
    Run site add adminer --root "$www\shop" --type others | Out-Null
    Check "a site of the user with that name" ((Run adminer install) -eq 1 -and (Run adminer uninstall) -eq 1 -and $script:said -match "your own" -and (Test-Path "$www\shop"))
} finally {
    Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
}
if ($script:bad) { throw "$script:bad failed" }
exit 0   # the last command of the test was refused on purpose
