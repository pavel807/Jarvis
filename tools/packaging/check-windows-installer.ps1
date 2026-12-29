# Run only on a clean, disposable Windows runner; the installer also creates HKCU entries.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:JARVIS_RUNNER_TYPE -ne 'github-hosted') {
    throw 'This check requires a disposable GitHub-hosted runner.'
}
$setup = (Resolve-Path 'release-files\Jarvis-Windows-x64-Setup.exe').Path
$folder = Join-Path $env:RUNNER_TEMP 'Jarvis setup check'
if (Test-Path $folder) { throw 'Unexpected existing install directory' }
function Invoke-Setup([string]$Exe, [string]$Arguments) {
    $process = Start-Process -FilePath $Exe -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART $Arguments" -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw "Setup failed: $($process.ExitCode)" }
}
Invoke-Setup $setup "/LANG=russian /DIR=`"$folder`""
foreach ($name in 'Jarvis.exe','Jarvis Dive.exe','Jarvis Island.exe','audiocpp.dll','commands.toml') {
    $installed = Get-FileHash (Join-Path $folder $name)
    if ($installed.Hash -ne (Get-FileHash "dist\Jarvis\$name").Hash) { throw "Payload mismatch: $name" }
}
$commands = Join-Path $folder 'commands.toml'
$settings = Join-Path $folder 'settings.toml'
Set-Content $commands '# custom commands'
Set-Content $settings '# user preferences'
function Check-Profile {
    if ((Get-Content $commands -Raw).Trim() -ne '# custom commands' -or (Get-Content $settings -Raw).Trim() -ne '# user preferences') {
        throw 'User data was not preserved'
    }
}
Invoke-Setup $setup '/LANG=english'
Check-Profile
Invoke-Setup (Join-Path $folder 'unins000.exe') ''
Check-Profile
foreach ($name in 'Jarvis.exe','Jarvis Dive.exe','Jarvis Island.exe','audiocpp.dll') {
    if (Test-Path (Join-Path $folder $name)) { throw "Uninstall left $name" }
}
Write-Host 'Install, reinstall and uninstall passed.'
