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
# The symbols name the functions in crash reports. The installer goes without them.
New-Item -ItemType Directory -Force target/symbols | Out-Null
Copy-Item target/release/texodus_native.pdb target/symbols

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

# Start the installed app with its own profile. A saved session proves that the
# window opened: a startup error only shows a dialog.
$check = Join-Path ([IO.Path]::GetTempPath()) "texodus-check-$PID"
New-Item -ItemType Directory $check | Out-Null
foreach ($name in 'first file', 'second file') { "# $name" | Set-Content "$check\$name.md" }
$env:TEXODUS_NATIVE_CONFIG_DIR = "$check\profile"
function Wait-Session($name) {
    for ($i = 0; $i -lt 120; $i++) {
        if ($app.HasExited) { throw "Texodus exited with code $($app.ExitCode)" }
        try {
            # Do not block the app from replacing the file.
            $file = [IO.File]::Open("$check\profile\session.json", 'Open', 'Read', 'ReadWrite, Delete')
            try { $text = [IO.StreamReader]::new($file).ReadToEnd() } finally { $file.Dispose() }
            if (($text | ConvertFrom-Json).paths -like "*\$name.md") { return }
        } catch { }
        Start-Sleep -Milliseconds 500
    }
    throw "Texodus did not open '$name.md'"
}
$app = Start-Process "$dir\Texodus.exe" -ArgumentList "`"$check\first file.md`"" -PassThru -RedirectStandardError "$check\errors.txt"
try {
    Wait-Session 'first file'
    # A later launch hands its file to the running app and exits.
    $later = Start-Process "$dir\Texodus.exe" -ArgumentList "`"$check\second file.md`"" -PassThru
    if (!$later.WaitForExit(30000)) {
        $later.Kill()
        throw 'A later launch did not exit'
    }
    Wait-Session 'second file'
} catch {
    Get-Content "$check\errors.txt" -ErrorAction SilentlyContinue | Write-Host
    throw
} finally {
    if (!$app.HasExited) {
        $app.Kill()
        $app.WaitForExit()
    }
    Remove-Item Env:TEXODUS_NATIVE_CONFIG_DIR
}
Remove-Item $check -Recurse -Force -ErrorAction SilentlyContinue

$process = Start-Process "$dir\Uninstall.exe" -ArgumentList '/S' -Wait -PassThru
if ($process.ExitCode -or (Test-Path "$dir\Texodus.exe")) { throw 'Uninstall failed' }
