# Install SAT-Viewer on Windows 11, or repair an installation:
#   irm https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/install.ps1 | iex
#
# The receiver driver exists only for Linux. SAT-Viewer therefore runs in the
# Linux environment of Windows (WSL 2), and usbipd-win passes the box to it.

function Install-SatViewer {
    $ErrorActionPreference = 'Stop'
    $env:WSL_UTF8 = '1'
    $distribution = 'Ubuntu-24.04'
    $source = 'https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main'
    $folder = Join-Path $env:LOCALAPPDATA 'SAT-Viewer'
    $usbipd = Join-Path $env:ProgramFiles 'usbipd-win\usbipd.exe'

    function Assert-Success($message) {
        if ($LASTEXITCODE -ne 0) { throw $message }
    }

    if ([Environment]::OSVersion.Version.Build -lt 22000) {
        throw 'SAT-Viewer braucht Windows 11.'
    }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw 'SAT-Viewer läuft nur auf PCs mit 64-Bit-Prozessor von Intel oder AMD.'
    }

    Write-Host '1/4  Linux-Umgebung von Windows (WSL)'
    # Windows PowerShell treats redirected error output as an exception.
    & { $ErrorActionPreference = 'Continue'; & wsl.exe --version *> $null }
    if ($LASTEXITCODE -ne 0) {
        Write-Host '     Windows fragt gleich nach Administratorrechten.'
        $setup = Start-Process wsl.exe -ArgumentList '--install', '--no-distribution' -Verb RunAs -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw 'WSL ließ sich nicht installieren.' }
        Write-Host ''
        Write-Host 'Starte Windows jetzt neu und führe diesen Befehl danach noch einmal aus.' -ForegroundColor Yellow
        return
    }

    Write-Host '2/4  Ubuntu'
    $installed = @(& wsl.exe --list --quiet) | ForEach-Object { $_.Trim() }
    if ($installed -notcontains $distribution) {
        & wsl.exe --install --distribution $distribution --no-launch
        Assert-Success 'Ubuntu ließ sich nicht installieren. Starte Windows neu und versuche es noch einmal.'
    }
    $user = (& wsl.exe --distribution $distribution --exec id -u | Select-Object -Last 1)
    if ($user -eq '0') {
        Write-Host '     Lege jetzt einen Benutzernamen und ein Passwort für Ubuntu fest.' -ForegroundColor Yellow
        Write-Host '     Tippe danach exit und drücke Enter.' -ForegroundColor Yellow
        & wsl.exe --distribution $distribution
        $user = (& wsl.exe --distribution $distribution --exec id -u | Select-Object -Last 1)
        if ($user -eq '0') { throw 'In Ubuntu fehlt noch ein Benutzer. Führe den Befehl noch einmal aus.' }
    }

    Write-Host '3/4  USB-Weitergabe (usbipd-win)'
    if (-not (Test-Path $usbipd)) {
        & winget.exe install --exact --id dorssel.usbipd-win
        if (-not (Test-Path $usbipd)) { throw 'usbipd-win ließ sich nicht installieren.' }
    }
    # The rule names the box and not its port, so that it works on all ports.
    if (-not ((& $usbipd policy list) -match '734c:5580')) {
        Write-Host '     Windows fragt noch einmal nach Administratorrechten.'
        $policy = 'policy', 'add', '--effect', 'Allow', '--operation', 'AutoBind', '--hardware-id', '734c:5580'
        $rule = Start-Process $usbipd -ArgumentList $policy -Verb RunAs -Wait -PassThru
        if ($rule.ExitCode -ne 0) { throw 'Die Freigabe der Box ist fehlgeschlagen.' }
    }

    Write-Host '4/4  SAT-Viewer'
    & wsl.exe --distribution $distribution --cd '~' --exec bash -c "curl -fsSL $source/install.sh | sh"
    Assert-Success 'SAT-Viewer ließ sich nicht installieren.'
    New-Item -ItemType Directory -Force $folder | Out-Null
    $start = Join-Path $folder 'start.ps1'
    Invoke-WebRequest "$source/scripts/windows/start.ps1" -UseBasicParsing -OutFile $start

    $shell = New-Object -ComObject WScript.Shell
    foreach ($place in 'Desktop', 'Programs') {
        $link = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath($place)) 'SAT-Viewer.lnk'))
        $link.TargetPath = 'powershell.exe'
        $link.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$start`""
        $link.WorkingDirectory = $folder
        $link.IconLocation = 'imageres.dll,18'
        $link.Save()
    }

    Write-Host ''
    Write-Host 'Fertig. Starte SAT-Viewer über das Symbol auf dem Desktop.' -ForegroundColor Green
    Write-Host 'Der erste Start dauert einige Minuten, weil er Programm und Treiber baut.'
}

Install-SatViewer
