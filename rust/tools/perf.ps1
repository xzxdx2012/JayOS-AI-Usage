param([string]$Mailbox, [switch]$NoBuild)
$root = Split-Path $PSScriptRoot
$target = Join-Path $root 'target\perf'
if (-not $NoBuild) {
    $env:CARGO_PROFILE_RELEASE_LTO = 'off'; $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'; $env:CARGO_PROFILE_RELEASE_INCREMENTAL = 'true'
    cargo build --release -p jayos --features perf --target-dir $target --manifest-path (Join-Path $root 'Cargo.toml')
    if ($LASTEXITCODE) { exit 1 }
}
$exe = Join-Path $target 'release\jayos.exe'
$out = Join-Path ([IO.Path]::GetTempPath()) "jayos-perf-$PID"
$pages = 'root account platforms brand providers login background panels language island jelly system hotkeys alerts notch remind sounds sound-done sound-ask agents mailbox mail-members mail-wait mail-keep insights unused advanced'.Split(' ') | ForEach-Object { "settings:$_" }
$windows = 'expanded floating accounts picker providers usage mailbox lab mailsetup wizard'.Split(' ')
$rows = @($windows + $pages) | ForEach-Object -ThrottleLimit 4 -Parallel {
    $force, $page = $_.Split(':')
    $dir = Join-Path $using:out ($_ -replace ':', '-')
    $data = Join-Path $dir 'data'
    New-Item -ItemType Directory -Force $data | Out-Null
    '{"Language":"zh"}' | Set-Content (Join-Path $data 'ui-state.json')
    if ($using:Mailbox) { Copy-Item $using:Mailbox (Join-Path $data 'mailbox.json') }
    $i = [Diagnostics.ProcessStartInfo]::new($using:exe, 'perf')
    $i.UseShellExecute = $false
    foreach ($v in @{ JAYOS_OFFSCREEN = '1'; JAYOS_DEMO = '1'; JAYOS_DEMO_REQ = 'none'; JAYOS_DATA_DIR = $data; JAYOS_SNAPSHOT = $dir; JAYOS_FORCE = $force; JAYOS_SHEET_PAGE = "$page" }.GetEnumerator()) { $i.Environment[$v.Key] = $v.Value }
    $p = [Diagnostics.Process]::Start($i)
    if (-not $p.WaitForExit(3500)) { $p.Kill(); $p.WaitForExit() }
    $file = Join-Path $dir ($force -in 'expanded', 'floating' ? 'panel.txt' : 'popup.txt')
    [pscustomobject]@{ Window = $_; Ms = (Test-Path $file) ? [double](Get-Content $file) : $null }
}
$rows | Sort-Object Ms -Descending | Format-Table
Remove-Item -Recurse -Force $out
