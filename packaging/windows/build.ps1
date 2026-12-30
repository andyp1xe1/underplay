# Builds the Windows installer. Requires Rust, Visual Studio with C++, Inno Setup 6.7 and Qt 6, with
# QMAKE set to the path of its qmake.exe. The result is in `installer` of the target directory.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$PSNativeCommandUseErrorActionPreference = $false

$Root = Split-Path (Split-Path $PSScriptRoot)
$App = "$Root\apps\desktop"
$Target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$App\target" }
$Work = "$Target\installer"
$Stage = "$Work\app"
$Qt = Split-Path $env:QMAKE

$Speaker = @{
    Url  = 'https://github.com/eiz/SynchronousAudioRouter/releases/download/v0.14.0/SynchronousAudioRouter-0.14.0.433-x64.msi'
    Hash = 'CC3A22C972927CE7C0773118D79EF2E0369B700D12607AEBC77959C552255DE6'
    File = "$Work\downloads\speaker.msi"
}
$Tool = @{
    Url  = 'https://github.com/nefarius/nefcon/releases/download/v1.12.0/nefcon_v1.12.0.zip'
    Hash = '0A1597ACAA54991918016523A598F1D820A098CEF633E4A2DC2E49B1CB3DF5AA'
    File = "$Work\downloads\nefcon.zip"
}
$Runtime = 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'
$UnusedKinds = 'qmltooling,tls,networkinformation,generic,iconengines'
$Unused = 'qgif,qico,qjpeg'

function Invoke-Step([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with $LASTEXITCODE" }
}

function Get-Download($Download) {
    $isThere = (Test-Path $Download.File) -and (Get-FileHash $Download.File).Hash -eq $Download.Hash
    if (-not $isThere) { Invoke-WebRequest -UseBasicParsing $Download.Url -OutFile $Download.File }
    $hash = (Get-FileHash $Download.File).Hash
    if ($hash -ne $Download.Hash) { throw "$($Download.Url) has the hash $hash" }
}

function Find-Newest([string[]]$Paths, [string]$What) {
    $found = Get-Item $Paths -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
    if (-not $found) { throw "$What was not found" }
    $found.FullName
}

$Compiler = Find-Newest "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" 'Inno Setup'
$Crt = Find-Newest "$env:ProgramFiles\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" 'The Visual C++ runtime'

if (Test-Path $Stage) { Remove-Item -Recurse $Stage }
New-Item -ItemType Directory -Force "$Work\downloads", "$Stage\drivers\screen", "$Stage\licenses" | Out-Null
Get-Download $Speaker
Get-Download $Tool

$env:PATH = "$Qt;$env:PATH"
Push-Location $App
try {
    Invoke-Step cargo 'build', '--release', '--locked'
    $package = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0]
} finally {
    Pop-Location
}

Copy-Item "$Target\release\cordless.exe" $Stage
Invoke-Step "$Qt\windeployqt.exe" '--release', '--verbose', '0', '--no-translations', '--no-opengl-sw', '--no-compiler-runtime', '--no-system-d3d-compiler', '--no-system-dxc-compiler', '--skip-plugin-types', $UnusedKinds, '--exclude-plugins', $Unused, '--qmldir', "$App\qml", "$Stage\cordless.exe"
Copy-Item ($Runtime | ForEach-Object { "$Crt\$_" }) $Stage

Copy-Item $Speaker.File "$Stage\drivers\speaker.msi"
Copy-Item "$PSScriptRoot\sudovda\*" "$Stage\drivers\screen"
Expand-Archive -Force $Tool.File "$Work\downloads\nefcon"
Copy-Item "$Work\downloads\nefcon\x64\nefconc.exe" "$Stage\drivers\screen"
Copy-Item "$Root\LICENSE", "$Root\THIRD_PARTY_NOTICES.md" "$Stage\licenses"
Copy-Item "$Root\LICENSES\*" "$Stage\licenses"

Invoke-Step $Compiler '/Qp', "/DVersion=$($package.version)", "/DStage=$Stage", "/DOutput=$Work", "$PSScriptRoot\cordless.iss"
Get-Item "$Work\*-setup.exe"
