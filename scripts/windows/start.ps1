# Starts SAT-Viewer in WSL and passes the TBS5580 to it. Installed by install.ps1.
$ErrorActionPreference = 'Stop'
$env:WSL_UTF8 = '1'
$distribution = 'Ubuntu-24.04'
$program = '~/.local/share/SAT-Viewer/scripts'
$usbipd = Join-Path $env:ProgramFiles 'usbipd-win\usbipd.exe'
$Host.UI.RawUI.WindowTitle = 'SAT-Viewer'

# The attach option of usbipd that repeats by itself follows a port. This loop
# looks for the box, so it may move to another port at any time.
$attach = Start-Job -ArgumentList $usbipd, $distribution {
    param($usbipd, $distribution)
    while ($true) {
        & $usbipd attach --wsl $distribution --hardware-id 734c:5580 *> $null
        Start-Sleep -Seconds 3
    }
}

$status = 1
try {
    & wsl.exe --distribution $distribution --cd '~' --exec bash -c "$program/sat-viewer.sh"
    $status = $LASTEXITCODE
    # An update may contain a new version of this script. WSL starts in the
    # current Windows folder.
    Set-Location $PSScriptRoot
    & wsl.exe --distribution $distribution --exec bash -c "cp $program/windows/start.ps1 ."
}
finally {
    $ErrorActionPreference = 'Continue'
    Stop-Job $attach
    Remove-Job $attach -Force
    & $usbipd detach --hardware-id 734c:5580 *> $null
}
if ($status -ne 0) {
    Read-Host 'SAT-Viewer wurde mit einem Fehler beendet. Enter schließt das Fenster'
}
