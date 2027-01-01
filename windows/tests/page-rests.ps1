# Does the page rest while its window is closed or minimised, and does it draw again afterwards?
# Run it as the logged-in user, on a desktop:   page-rests.ps1 [-App "C:\Program Files\BHServe\BHServe.App.exe"]
# It starts BHServe anew with a debugging port for the page, asks the page itself, and ends that BHServe again.
param([string]$App = "C:\Program Files\BHServe\BHServe.App.exe", [int]$Port = 9333)
$ErrorActionPreference = "Stop"
Add-Type -Name Win -Namespace BHServeTest -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
'@
$api = [BHServeTest.Win]; $zero = [IntPtr]::Zero; $script:bad = 0
Get-Process BHServe.App -EA 0 | Stop-Process; Start-Sleep 2
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port"
Start-Process $App -ArgumentList "--tray"; Start-Sleep 9
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $null
$page = (Invoke-RestMethod "http://127.0.0.1:$Port/json") | Where-Object type -eq "page" | Select-Object -First 1
$no = [Threading.CancellationToken]::None
$ws = [Net.WebSockets.ClientWebSocket]::new(); $ws.ConnectAsync([Uri]$page.webSocketDebuggerUrl, $no).Wait()
function Ask([string]$code) {
    $m = @{ id = 1; method = "Runtime.evaluate"; params = @{ expression = $code; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Compress -Depth 5
    $ws.SendAsync([ArraySegment[byte]][Text.Encoding]::UTF8.GetBytes($m), "Text", $true, $no).Wait()
    $buf = [byte[]]::new(65536); $r = $ws.ReceiveAsync([ArraySegment[byte]]$buf, $no).Result
    ([Text.Encoding]::UTF8.GetString($buf, 0, $r.Count) | ConvertFrom-Json).result.result.value
}
function Look([string]$what, [bool]$rests) {
    $hidden = Ask "document.hidden"
    $frames = Ask "(async()=>{let f=0,go=true;const r=()=>{f++;if(go)requestAnimationFrame(r)};requestAnimationFrame(r);await new Promise(d=>setTimeout(d,1500));go=false;return f})()"
    $ok = $hidden -eq $rests -and ($frames -le 2) -eq $rests; if (-not $ok) { $script:bad++ }
    "{0} {1}: hidden={2}, {3} pictures in 1.5 s" -f $(if ($ok) { "ok  " } else { "FAIL" }), $what, $hidden, $frames
}
$w = $api::FindWindow([NullString]::Value, "BHServe"); if ($w -eq $zero) { throw "BHServe has no window" }
Look "started in the tray" $true
Start-Process $App; Start-Sleep 3; Look "opened" $false
$null = $api::ShowWindow($w, 6); Start-Sleep 1; Look "minimised" $true
$null = $api::ShowWindow($w, 9); Start-Sleep 1; Look "restored" $false
$null = $api::ShowWindow($w, 3); Start-Sleep 1; Look "maximised" $false
$null = $api::ShowWindow($w, 6); Start-Sleep 1; $null = $api::PostMessage($w, 0x10, $zero, $zero); Start-Sleep 1; Look "closed while minimised" $true
Start-Process $App; Start-Sleep 3; Look "opened again" $false
$null = $api::PostMessage($w, 0x10, $zero, $zero); Start-Sleep 1; Look "closed" $true
$ws.Dispose(); Get-Process BHServe.App -EA 0 | Stop-Process
if ($bad) { throw "$bad of 8 are wrong" }; "all 8 ok"
