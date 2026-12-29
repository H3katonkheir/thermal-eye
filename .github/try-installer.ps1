# Tries the new installer on GitHub's Windows machine, the way most people get a version:
# as an update to the latest release. Not for a PC in use, because it removes the app again.
$ErrorActionPreference = 'Stop'
$app = "$env:ProgramFiles\ThermalEye"
$log = "$env:LOCALAPPDATA\ThermalEye\thermal-eye.log"
$linesRead = 0

# Waits for a line with this text, further on in the log than the last one.
function Wait-Log([string]$text, [int]$seconds) {
    foreach ($second in 1..$seconds) {
        $found = Get-Content $log -ErrorAction Ignore | Select-Object -Skip $script:linesRead |
            Select-String -SimpleMatch $text | Select-Object -First 1
        if ($found) { $script:linesRead += $found.LineNumber; return }
        Start-Sleep 1
    }
    throw "No '$text' in the log after $seconds seconds"
}

function Wait-Until([scriptblock]$condition, [string]$problem) {
    foreach ($second in 1..15) {
        if (& $condition) { return }
        Start-Sleep 1
    }
    throw $problem
}

# Start-Process -Wait would also wait for the app that an update opens.
function Invoke-Setup([string]$file, [string]$arguments) {
    $setup = Start-Process $file $arguments -PassThru
    if (-not $setup.WaitForExit(180000)) { throw "$file is still running" }
    if ($setup.ExitCode -ne 0) { throw "$file returned $($setup.ExitCode)" }
}

# Puts the app's log on the page of the run.
function Show-Log([string]$kind, [string]$result) {
    $text = "$result`n" + (Get-Content $log -Raw -ErrorAction Ignore)
    Write-Host "::$kind title=Installer::$($text -replace '%', '%25' -replace "`r" -replace "`n", '%0A')"
}

try {
    # The machine has no graphics card, so the app gets an OpenGL that does without.
    gh release download 26.2.4 -R pal1000/mesa-dist-win -p 'mesa3d-*-release-msvc.7z' -O mesa.7z
    Write-Host "::notice title=Mesa::$((Get-FileHash mesa.7z).Hash)"
    7z e mesa.7z "-o$app" x64\opengl32.dll x64\libgallium_wgl.dll | Out-Null
    $env:GALLIUM_DRIVER = 'llvmpipe'

    gh release download -R H3katonkheir/thermal-eye -p 'ThermalEyeSetup-*.exe' -D released
    Invoke-Setup (Get-Item released\ThermalEyeSetup-*.exe) '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    Start-Process "$app\thermal-eye.exe"
    Wait-Log 'admin=true' 60

    # The same arguments as in src/update.rs. Setup closes the app, and opens the new one.
    Invoke-Setup (Get-Item dist\ThermalEyeSetup-*.exe) '/SILENT /SUPPRESSMSGBOXES /NORESTART /update=1'
    Wait-Log 'Starting sensor helper: scheduled task' 30
    Wait-Log 'admin=true' 60

    # The helper crashes.
    Stop-Process -Name thermal-eye-sensors -Force
    Wait-Log 'admin=true' 60

    # The helper hangs.
    Add-Type -Namespace Windows -Name Native -MemberDefinition `
        '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);'
    $helper = Get-Process thermal-eye-sensors
    [void][Windows.Native]::NtSuspendProcess($helper.Handle)
    Wait-Log 'stopped responding' 180
    Wait-Log 'admin=true' 60
    if (-not $helper.HasExited) { throw 'The helper that hung is still there' }
    Show-Log notice 'The readings arrive, also after a crash and after a hang.'

    Get-Process thermal-eye | Where-Object MainWindowHandle | ForEach-Object { [void]$_.CloseMainWindow() }
    Wait-Until { -not (Get-Process thermal-eye*) } 'Something still runs after closing the app'

    Remove-Item $app\opengl32.dll, $app\libgallium_wgl.dll
    Invoke-Setup $app\unins000.exe '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    Wait-Until { -not (Test-Path $app) } 'The app folder is still there after uninstalling'
    if (Get-ScheduledTask 'Thermal Eye Sensors' -ErrorAction Ignore) { throw 'The task is still there after uninstalling' }
    $startup = Get-Item HKCU:\Software\Microsoft\Windows\CurrentVersion\Run
    if ($startup.GetValue('Thermal Eye')) { throw 'The startup entry is still there after uninstalling' }
} catch {
    Show-Log error $_
    exit 1
}
