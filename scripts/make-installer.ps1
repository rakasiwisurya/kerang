# Build dist\Kerang-<version>-windows-x64-setup.exe (counterpart of make-app.sh).
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-installer.ps1
#
# Needs: Rust, MinGW-w64, llama.cpp and Inno Setup 6 (see docs/WINDOWS.md).
# Set KERANG_LLAMA_DIR to bundle a different llama.cpp build.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

cargo build --release
if ($LASTEXITCODE) { throw 'cargo build failed' }

$llama = $env:KERANG_LLAMA_DIR
if (-not $llama) {
    $llama = (Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\ggml.llamacpp*" -Recurse -Filter llama-server.exe |
        Select-Object -First 1).DirectoryName
}
if (-not $llama) { throw 'llama-server.exe not found: winget install ggml.llamacpp' }

$loader = Get-ChildItem target\release\build -Recurse -Filter WebView2Loader.dll |
    Where-Object FullName -like '*\x64\*' |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $loader) { throw 'WebView2Loader.dll not found in target\release\build' }

$stage = 'dist\windows'
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force "$stage\llama" | Out-Null
Copy-Item target\release\kerang.exe, $loader.FullName $stage
Copy-Item "$llama\llama-server.exe", "$llama\*.dll", "$llama\LICENSE*" "$stage\llama"
# llama.cpp needs the Visual C++ runtime; ship it so the target PC does not have to.
foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
    Copy-Item "$env:SystemRoot\System32\$dll" "$stage\llama"
}

$iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup not found: winget install JRSoftware.InnoSetup' }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
& $iscc "/DAppVersion=$version" installer\kerang.iss
if ($LASTEXITCODE) { throw 'ISCC failed' }
