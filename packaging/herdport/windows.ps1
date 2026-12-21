# Run in the directory containing stage/ and dist/ with WiX 3.14 on PATH.
param([switch] $TestInstall)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$wix = if ($env:WIX) { Join-Path $env:WIX 'bin' } else { Split-Path (Get-Command candle.exe).Source }
$msi = Join-Path $PWD "dist\$env:PACKAGE_NAME-Windows-x64.msi"
$work = New-Item -ItemType Directory -Path 'package-work'
# The MSI file itself has the shell's installer icon. Use the fork mark
# inside the wizard as well as on the installed app, shortcut and Programs list.
Add-Type -AssemblyName System.Drawing
function New-HerdPortWizardImage([string] $Name, [int] $Height) {
    $canvas = [Drawing.Bitmap]::new(493, $Height, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [Drawing.Graphics]::FromImage($canvas)
    $mark = [Drawing.Image]::FromFile("$PWD\assets\icons\herdport.png")
    try {
        $g.Clear([Drawing.Color]::White)
        $g.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        if ($Height -eq 58) {
            $g.DrawImage($mark, 437, 5, 48, 48)
        } else {
            $strip = [Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(220, 246, 249))
            try { $g.FillRectangle($strip, 0, 0, 162, $Height) } finally { $strip.Dispose() }
            $g.DrawImage($mark, 33, 42, 96, 96)
        }
        $canvas.Save("$work\$Name.bmp", [Drawing.Imaging.ImageFormat]::Bmp)
    } finally {
        $mark.Dispose()
        $g.Dispose()
        $canvas.Dispose()
    }
}
New-HerdPortWizardImage 'Banner' 58
New-HerdPortWizardImage 'Dialog' 312
$license = [IO.File]::ReadAllText("$PWD\LICENSE").Replace('\', '\\').Replace('{', '\{').Replace('}', '\}')
$license = $license -replace '\r?\n', '\par '
$intro = 'HerdPort installs for this user only. WSL 2 with Ubuntu is required. Close HerdPort before upgrading.'
[IO.File]::WriteAllText("$work\License.rtf", "{\rtf1\ansi $intro\par\par $license}", [Text.Encoding]::ASCII)

& "$wix\candle.exe" -nologo -arch x64 "-dAppVersion=$env:APP_VERSION" "-dCoreVersion=$env:CORE_VERSION" `
    -out "$work\app.wixobj" "$PSScriptRoot\windows.wxs"
if ($LASTEXITCODE) { throw 'WiX compilation failed' }
& "$wix\light.exe" -nologo -ext WixUIExtension -cultures:en-us -spdb -out $msi "$work\app.wixobj"
if ($LASTEXITCODE) { throw 'WiX linking failed' }
if (!$TestInstall) { return }

if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Use a fresh GitHub-hosted runner to install the MSI' }
$dest = "$env:LOCALAPPDATA\Programs\HerdPort"
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'HerdPort.lnk'
$env:HERDPORT_HOME = Join-Path $env:RUNNER_TEMP 'herdport-smoke'
if ((Test-Path $dest) -or (Test-Path $link)) { throw 'Unexpected prior install' }

function Invoke-InstallerTest([string] $Operation) {
    $log = "$work\$Operation.log"
    $argsList = "/$Operation `"$msi`" /qn /norestart /l*v `"$log`""
    $process = Start-Process -FilePath msiexec.exe -ArgumentList $argsList -WindowStyle Hidden -PassThru -Wait
    if ($process.ExitCode -ne 0) {
        Select-String -LiteralPath $log -Pattern 'Return value 3' -Context 12,2
        throw "MSI /$Operation exited with $($process.ExitCode)"
    }
}

Invoke-InstallerTest 'i'
try {
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    if ($shortcut.TargetPath -ne "$dest\HerdPort.exe") { throw 'Invalid Start menu shortcut' }
    $source = (Resolve-Path 'stage').Path
    $files = @(Get-ChildItem -LiteralPath $source -File -Recurse)
    $installed = @(Get-ChildItem -LiteralPath $dest -File -Recurse)
    if ($installed.Count -ne $files.Count) { throw 'Unexpected installed file count' }
    foreach ($file in $files) {
        $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
        if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash "$dest\$relative").Hash) {
            throw "Installed file changed: $relative"
        }
    }
    $version = & "$dest\HerdPort.exe" --version | Out-String
    if ($LASTEXITCODE -ne 0 -or $version.Trim() -ne "herdport $env:APP_VERSION") { throw "Bad installed version $version" }
    & python -B "$dest\releases\install-releases.py" --check
    if ($LASTEXITCODE) { throw 'Invalid installed release cache' }
    Write-Output "Verified $($files.Count) payload files, shortcut and $($version.Trim())"
} finally {
    Invoke-InstallerTest 'x'
}
if ((Test-Path $dest) -or (Test-Path $link)) { throw 'Uninstall left tracked files' }
Write-Output 'Per-user uninstall passed'
