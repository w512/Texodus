$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
if ($env:VERSION -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid version' }
$kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$tools = Get-ChildItem "$kits\*\x64\rc.exe" | Sort-Object FullName -Descending | Select-Object -First 1
if (!$tools) { throw 'Windows SDK not found' }
$env:PATH = "$($tools.DirectoryName);$env:PATH"
'1 ICON "assets/icon.ico"' | Set-Content target/icon.rc -Encoding ascii
rc.exe /fo target/icon.res target/icon.rc
if ($LASTEXITCODE) { throw 'Resource compilation failed' }
cargo rustc --release --locked -p texodus-native --bin texodus-native -- -C "link-arg=$PWD\target\icon.res" -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup
if ($LASTEXITCODE) { throw 'Windows build failed' }

$compiler = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
if (!(Test-Path $compiler)) {
    choco install nsis -y --no-progress
    if ($LASTEXITCODE) { throw 'NSIS installation failed' }
}
& $compiler "/DVERSION=$env:VERSION" scripts/texodus.nsi
if ($LASTEXITCODE) { throw 'Installer compilation failed' }

$setup = "target\dist\Texodus-$env:VERSION-x64-setup.exe"
$dir = "$env:LOCALAPPDATA\Programs\Texodus"
if (Test-Path $dir) { throw 'Installer test requires a clean runner' }
$process = Start-Process $setup -ArgumentList '/S' -Wait -PassThru
if ($process.ExitCode -or (Get-FileHash "$dir\Texodus.exe").Hash -ne (Get-FileHash target/release/texodus-native.exe).Hash) {
    throw 'Silent installation failed'
}
$process = Start-Process "$dir\Uninstall.exe" -ArgumentList '/S' -Wait -PassThru
if ($process.ExitCode -or (Test-Path "$dir\Texodus.exe")) { throw 'Uninstall failed' }
