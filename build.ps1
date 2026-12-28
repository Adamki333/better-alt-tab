# Buduje LepszyAltTab.exe. Użycie: ./build.ps1   (z testami: ./build.ps1 -Test)
param([switch]$Test)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$cargoBin = "$env:USERPROFILE\.cargo\bin"
$env:PATH = "$cargoBin;$env:PATH"

# Zamiast instalować MinGW lub Visual Studio używamy linkera LLD z zestawu Rusta (szczegóły w tools\dlltool.rs).
$sysroot = & "$cargoBin\rustc.exe" --print sysroot
$env:RUST_LLD = "$sysroot\lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe"
$tools = Join-Path $PSScriptRoot 'target\tools'
New-Item -ItemType Directory -Force $tools | Out-Null
$ld = Get-Item "$tools\ld.exe" -ErrorAction SilentlyContinue
if (-not $ld -or $ld.LastWriteTime -lt (Get-Item tools\dlltool.rs).LastWriteTime) {
    rustc -O tools\dlltool.rs -o "$tools\dlltool.exe"
    if ($LASTEXITCODE) { exit 1 }
    Copy-Item "$tools\dlltool.exe" "$tools\ld.exe" -Force
    (Get-Item "$tools\ld.exe").LastWriteTime = Get-Date
}
$env:PATH = "$tools;$env:PATH"
# Kompilator zapisuje w programie ścieżki plików źródłowych. Skracamy je, żeby nie zdradzały nazwy konta.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "-Clink-arg=-B$tools"
    "--remap-path-prefix=$env:USERPROFILE=~"
    "--remap-path-prefix=$PSScriptRoot=."
) -join [char]0x1f

if ($Test) {
    cargo test
    if ($LASTEXITCODE) { exit 1 }
}
cargo build --release
if ($LASTEXITCODE) { exit 1 }

$out = Join-Path $PSScriptRoot 'LepszyAltTab.exe'
# Działający program blokuje swój plik, więc zamykamy tylko tę kopię.
Get-Process LepszyAltTab -ErrorAction SilentlyContinue | Where-Object Path -eq $out |
    ForEach-Object { $_ | Stop-Process -Force; $_.WaitForExit() }
Copy-Item target\release\lepszy-alt-tab.exe $out -Force
"Gotowe: $out ({0:N0} KB)" -f ((Get-Item $out).Length / 1KB)

