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
    if ((Get-FileHash mesa.7z).Hash -ne '351FC8C8B695878FFB3EAA044B3EAD08672A48B1A045E3C3E3975811DF0F6695') {
        throw 'Mesa is not the file it was'
    }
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

    # Windows says here by itself which drive has which letter.
    $letters = (Get-Partition | Where-Object DriveLetter | Sort-Object DriveLetter |
        ForEach-Object { "$($_.DriveLetter): on $($_.DiskNumber)" }) -join ', '
    Wait-Until {
        $lines = @(Get-Content $log | Select-String -SimpleMatch 'Drive letters: ')
        $letters -and $lines -and $lines[-1].Line.EndsWith("Drive letters: $letters")
    } "The app does not have the drive letters that Windows has: $letters"

    # The helper crashes, while another program keeps the lock on the memory's bus to itself.
    # The memory only comes in once that is free, and nothing else waits for it.
    $lock = [Threading.Mutex]::new($false, 'Global\Access_SMBUS.HTP.Method')
    [void]$lock.WaitOne()
    Stop-Process -Name thermal-eye-sensors -Force
    Wait-Log 'Looking for memory sensors takes more than 30 seconds' 60
    Wait-Log 'admin=true' 10
    $lock.ReleaseMutex()
    Wait-Log 'admin=true' 10

    # The helper hangs.
    Add-Type -Namespace Windows -Name Native -MemberDefinition `
        '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);'
    $helper = Get-Process thermal-eye-sensors
    [void][Windows.Native]::NtSuspendProcess($helper.Handle)
    Wait-Log 'stopped responding' 180
    Wait-Log 'admin=true' 60
    # The scheduler gives the old one a second to end by itself.
    Wait-Until { $helper.HasExited } 'The helper that hung is still there'
    Show-Log notice "The readings arrive, also after a crash and after a hang. The helper that hung ended at $($helper.ExitTime)."

    Get-Process thermal-eye | Where-Object MainWindowHandle | ForEach-Object { [void]$_.CloseMainWindow() }
    Wait-Until { -not (Get-Process thermal-eye*) } 'Something still runs after closing the app'

    Remove-Item $app\opengl32.dll, $app\libgallium_wgl.dll
    Invoke-Setup $app\unins000.exe '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    foreach ($folder in $app, "$env:LOCALAPPDATA\ThermalEye", "$env:APPDATA\ThermalEye") {
        Wait-Until { -not (Test-Path $folder) } "$folder is still there after uninstalling"
    }
    if (Get-ScheduledTask 'Thermal Eye Sensors' -ErrorAction Ignore) { throw 'The task is still there after uninstalling' }
    $startup = Get-Item HKCU:\Software\Microsoft\Windows\CurrentVersion\Run
    if ($startup.GetValue('Thermal Eye')) { throw 'The startup entry is still there after uninstalling' }
} catch {
    $problem = @($_)
    $running = Get-CimInstance Win32_Process -Filter "Name LIKE 'thermal-eye%'" |
        ForEach-Object { "Still running: $($_.ProcessId), from $($_.ParentProcessId), since $($_.CreationDate): $($_.CommandLine)" }
    Show-Log error ($problem + $running -join "`n")
    exit 1
}
