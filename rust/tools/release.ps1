param([string]$Out = (Join-Path (Split-Path $PSScriptRoot) 'target\dist'))
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cargoHome = $env:CARGO_HOME ?? (Join-Path $HOME '.cargo')
$flags = @("$cargoHome\registry\src=crates", "$root=jayos", "$HOME=home") | ForEach-Object { "'--remap-path-prefix=$_'" }
cargo build --release -p jayos --manifest-path (Join-Path $root 'Cargo.toml') --config "target.x86_64-pc-windows-msvc.rustflags=[$($flags -join ',')]"
if ($LASTEXITCODE) { exit 1 }
$exe = Join-Path $root 'target\release\jayos.exe'
if ([Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe)).Contains($HOME)) { throw 'the program still holds the path of your user folder' }
New-Item -ItemType Directory -Force $Out | Out-Null
$setup = Join-Path $Out 'JayOS-Setup.exe'
Copy-Item $exe $setup
"$((Get-FileHash $setup).Hash.ToLower())  JayOS-Setup.exe" | Set-Content (Join-Path $Out 'SHA256SUMS.txt')
