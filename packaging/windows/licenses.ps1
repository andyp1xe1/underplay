# Collects the licenses of everything in the Windows installer into the folder Out. Fails if a text is
# missing. Qt records the libraries that it contains in its folder `sbom`. The texts of standard
# licenses are in `licenses\standard`, named like in the SPDX license list.

param([string]$App, [string]$Qt, [string]$Out)

$ErrorActionPreference = 'Stop'

$Root = Split-Path (Split-Path $PSScriptRoot)
$Standard = "$PSScriptRoot\licenses\standard"
$Line = '-' * 40
# Parts of Qt that the installer does not contain.
$UnusedInQt = '^(Bootstrap|Test|DBus|Platform|QSQLite|QuickControls2Material|qtquickcontrols2material)|jpeg|xserverhelper|^CMake'

function Get-Standard([string]$License) {
    $file = "$Standard\$License.txt"
    if (-not (Test-Path $file)) { throw "The text of $License is missing" }
    ((Get-Content $file) -notmatch '^Copyright \(c\) <' -join "`n").Trim()
}

function Get-Copyright([string]$Folder) {
    $lines = Get-ChildItem $Folder -Recurse -Filter *.rs | Select-String 'SPDX-FileCopyrightText: (.*)'
    if (-not $lines) { throw "$Folder names no copyright holder" }
    ($lines | ForEach-Object { "Copyright $($_.Matches[0].Groups[1].Value)" } | Sort-Object -Unique) -join "`n"
}

# The first choice of a license such as `MIT OR Apache-2.0`, and all parts of `Apache-2.0 AND ISC`.
function Split-License([string]$License) {
    ($License -split '\s+OR\s+|/')[0].Trim('(', ')', ' ') -split '\s+AND\s+'
}

function Get-RustNotices {
    Push-Location $App
    try {
        $used = cargo tree --locked -e 'normal,no-proc-macro' --target x86_64-pc-windows-msvc --prefix none --format '{p}'
        if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed' }
        $packages = (cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json).packages
        if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    } finally {
        Pop-Location
    }
    $used = $used | ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
    $texts = foreach ($package in $packages | Where-Object { $_.source -and "$($_.name) v$($_.version)" -in $used }) {
        $files = Get-ChildItem (Split-Path $package.manifest_path) -File | Where-Object Name -Match '^(licen[sc]e|copying|copyright|notice|unlicense)'
        $found = if ($files) { $files | ForEach-Object { (Get-Content -Raw $_).Replace("`r", '').Trim() } }
        else { Split-License $package.license | ForEach-Object { "$(Get-Copyright (Split-Path $package.manifest_path))`n`n$(Get-Standard $_)" } }
        foreach ($text in $found) { [pscustomobject]@{ Name = "$($package.name) $($package.version)"; Text = $text } }
    }
    foreach ($group in $texts | Group-Object -CaseSensitive Text | Sort-Object { $_.Group[0].Name }) {
        "$Line`n$(($group.Group.Name | Sort-Object -Unique) -join "`n")`n`n$($group.Name)`n"
    }
}

function Get-QtNotices {
    $records = Get-ChildItem "$Qt\sbom\*.spdx" -Exclude '*.source.spdx'
    if (-not $records) { throw "$Qt\sbom has no records" }
    $own = @{}
    $parts = foreach ($record in $records) {
        $text = (Get-Content -Raw $record).Replace("`r", '')
        foreach ($match in [regex]::Matches($text, '(?s)LicenseID: (LicenseRef-\S+)\nExtractedText: <text>(.*?)</text>')) {
            $own[$match.Groups[1].Value] = $match.Groups[2].Value.Trim()
        }
        foreach ($block in $text -split '\n(?=PackageName: )' | Select-Object -Skip 1) {
            $name = [regex]::Match($block, '^PackageName: (.*)').Groups[1].Value
            $license = [regex]::Match($block, '(?m)^PackageLicenseConcluded: (.*)$').Groups[1].Value
            $copyright = [regex]::Match($block, '(?s)PackageCopyrightText: <text>(.*?)</text>').Groups[1].Value.Trim()
            if ($name -match $UnusedInQt -or $license -match 'NOASSERTION|LicenseRef-Qt' -or -not $copyright) { continue }
            [pscustomobject]@{
                Name = $name -replace '^.*_Attribution_|^Bundled|Private$'
                License = $license
                Copyright = $copyright
            }
        }
    }
    if (-not $parts) { throw 'The records of Qt have an unknown format' }
    $parts = $parts | Sort-Object Name, License -Unique
    foreach ($part in $parts) { "$Line`n$($part.Name)`nLicense: $($part.License)`n`n$($part.Copyright)`n" }
    foreach ($license in $parts | ForEach-Object { Split-License $_.License } | Sort-Object -Unique) {
        $text = if ($own.ContainsKey($license)) { $own[$license] } else { Get-Standard $license }
        "$Line`n$license`n`n$text`n"
    }
}

New-Item -ItemType Directory -Force $Out | Out-Null
Copy-Item "$Root\LICENSE" "$Out\LICENSE.txt"
Copy-Item "$Root\THIRD_PARTY_NOTICES.md", "$Root\LICENSES\*", "$PSScriptRoot\licenses\*.txt" $Out
Copy-Item "$(rustc --print sysroot)\share\doc\rust\COPYRIGHT-library.html" "$Out\rust-standard-library.html"
"Libraries in underplay.exe, from https://crates.io`n`n$((Get-RustNotices) -join "`n")" | Set-Content "$Out\rust-libraries.txt"
"Qt is under the GNU Lesser General Public License, version 3, in LGPL-3.0.txt.`nSource: https://download.qt.io/official_releases/qt/`n`nIt contains the following parts.`n`n$((Get-QtNotices) -join "`n")" | Set-Content "$Out\qt.txt"
