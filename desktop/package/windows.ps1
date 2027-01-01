# Makes dist\IMD-TV-Setup.exe and dist\IMD-TV-windows.zip, with mpv inside. Needs Visual Studio's C++ tools, 7-Zip and Inno Setup 6, as GitHub's Windows machines have.
# $MpvUrl and $MpvSha256: one release of https://github.com/shinchiro/mpv-winbuild-cmake (mpv-dev-x86_64-*.7z).
param([Parameter(Mandatory)][string]$MpvUrl, [Parameter(Mandatory)][string]$MpvSha256)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location "$PSScriptRoot\.."
New-Item -ItemType Directory -Force target\mpv, dist | Out-Null

Invoke-WebRequest $MpvUrl -OutFile target\mpv.7z
if ((Get-FileHash target\mpv.7z -Algorithm SHA256).Hash -ne $MpvSha256) { throw 'The mpv download is not the expected file' }
7z x target\mpv.7z -otarget\mpv -y | Out-Null

# The release has a library for MinGW only, so make one for Visual Studio from what the DLL exports.
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -property installationPath
$bin = (Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64" | Select-Object -Last 1).FullName
$names = & "$bin\dumpbin.exe" /exports target\mpv\libmpv-2.dll | Select-String '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(mpv_\w+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }
@('LIBRARY libmpv-2.dll', 'EXPORTS') + $names | Set-Content target\mpv\mpv.def
& "$bin\lib.exe" /def:target\mpv\mpv.def /out:target\mpv\mpv.lib /machine:x64 | Out-Null

# Without crt-static it needs a Microsoft runtime that a new PC may not have.
$env:RUSTFLAGS = "-C target-feature=+crt-static -L native=$((Resolve-Path target\mpv).Path)"
$env:PATH += ";$((Resolve-Path target\mpv).Path)"
cargo test --release --workspace
cargo build --release -p imd-tv
cmd /c "python package\licences.py > target\THIRD-PARTY.txt"
Compress-Archive -Force target\release\imd-tv.exe, target\mpv\libmpv-2.dll, LICENSE, NOTICE, target\THIRD-PARTY.txt, app\ui\*-OFL.txt dist\IMD-TV-windows.zip
$version = (cargo pkgid -p imd-tv) -replace '.*[#@]'
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /Q "/DVersion=$version" package\windows.iss
Get-ChildItem dist
