# The old engine (bhserve.exe, C#) and the new one (bhserve-engine.exe, crates/bhserve-core) must answer the same: the
# same command on the same data folder, now, with whatever runs. Reads only.
#   windows\tests\compare.ps1 -Old <bhserve.exe> -New <bhserve-engine.exe> -What "after start"
param([string]$Old, [string]$New, [string]$What = "")
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

function Get-Difference($path, $a, $b) {
    if ($a -is [pscustomobject] -and $b -is [pscustomobject]) {
        foreach ($k in @($a.PSObject.Properties.Name) + @($b.PSObject.Properties.Name) | Sort-Object -Unique) {
            $x = $a.PSObject.Properties[$k]; $y = $b.PSObject.Properties[$k]
            if (-not $x) { "${path}.${k}: only new" } elseif (-not $y) { "${path}.${k}: only old" } else { Get-Difference "$path.$k" $x.Value $y.Value }
        }
    } elseif ($a -is [array] -and $b -is [array] -and $a.Count -eq $b.Count) {
        for ($i = 0; $i -lt $a.Count; $i++) { Get-Difference "$path[$i]" $a[$i] $b[$i] }
    } elseif ("$($a | ConvertTo-Json -Compress -Depth 9)" -cne "$($b | ConvertTo-Json -Compress -Depth 9)") {
        "${path}: old $($a | ConvertTo-Json -Compress -Depth 9), new $($b | ConvertTo-Json -Compress -Depth 9)"
    }
}
function Api($exe) {
    $t = [Diagnostics.Stopwatch]::StartNew(); $j = (& $exe api) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "$exe api: exit $LASTEXITCODE" }
    $j = $j | ConvertFrom-Json
    # The order of the names is a matter of language settings in C#; the app sorts them itself.
    $j.sites = @($j.sites | Sort-Object name)
    @{ Json = $j; Ms = $t.ElapsedMilliseconds }
}

$bad = @()
$o = Api $Old; $n = Api $New
$bad += @(Get-Difference "api" $o.Json $n.Json)
$logs = @((& $Old logs --list) -join "" | ConvertFrom-Json)
$list = @((& $New logs --list) -join "" | ConvertFrom-Json)
if (($list -join "|") -cne ($logs -join "|")) { $bad += "logs --list: old $logs, new $list" }
foreach ($l in $logs + "nothing.log", "..\config\bhserve.json") {
    # A log can grow between the two readings.
    for ($try = 0; $try -lt 3; $try++) {
        $a = (& $Old logs $l 50 2>&1) -join "`n"; $ca = $LASTEXITCODE; $b = (& $New logs $l 50 2>&1) -join "`n"; $cb = $LASTEXITCODE
        if ($a -ceq $b -and $ca -eq $cb) { break }; Start-Sleep 1
    }
    if ($try -eq 3) { $bad += "logs $l (exit $ca / $cb)" }
}
if ($bad) { $bad | ForEach-Object { Write-Host "  $_" }; throw "the engines differ: $What" }
Write-Host "same answer: $What - $($o.Json.services.Count) services, $($o.Json.sites.Count) sites, $($logs.Count) logs (old $($o.Ms) ms, new $($n.Ms) ms)"
$global:LASTEXITCODE = 0   # the refused log name above ends with 1, and a CI step fails with the last code it sees
