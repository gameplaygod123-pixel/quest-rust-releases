param(
    [switch]$SkipBuild,
    [switch]$Publish,
    [string]$NotesFile,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot 'dist')
)

$ErrorActionPreference = 'Stop'
$repo = 'gameplaygod123-pixel/quest-rust-releases'
$root = $PSScriptRoot
if (-not $SkipBuild) {
    & (Join-Path $root 'BUILD.bat')
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
}
$exe = Join-Path $root 'target\release\QuestRust.exe'
$version = (& $exe --version).Trim()
if ($LASTEXITCODE -ne 0 -or $version -notmatch '^\d+\.\d+\.\d+$') {
    throw 'Cannot determine release version from the compiled executable'
}
if ($Publish -and (-not $NotesFile -or -not (Test-Path -LiteralPath $NotesFile -PathType Leaf))) {
    throw 'Publishing requires -NotesFile with release notes'
}

New-Item -Path $OutputDirectory -ItemType Directory -Force | Out-Null
$archive = Join-Path (Resolve-Path -LiteralPath $OutputDirectory).Path "Quest-Rust-v$version.zip"
if (Test-Path -LiteralPath $archive) { throw "Package already exists: $archive" }
$tempRoot = [IO.Path]::GetTempPath()
$stage = Join-Path $tempRoot ('QuestRust-package-' + [Guid]::NewGuid().ToString('N'))
New-Item -Path $stage -ItemType Directory | Out-Null
try {
    Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'QuestRust.exe')
    $files = @(
        'Read-QuestAuto.ps1',
        'Cargo.toml','Cargo.lock','config.json','README.md','README-PORTABLE.txt',
        'START.vbs','BUILD.bat','BUILD_VISION.bat','CROP.bat','CROP.vbs','crop.tcl',
        'crop_icon.ico','gui.tcl','SETUP.bat','RUN.bat','SELL.bat','SHOT.bat','RELEASE.ps1',
        'concrt140.dll','msvcp140.dll','vcruntime140.dll','vcruntime140_1.dll'
    )
    foreach ($file in $files) {
        Copy-Item -LiteralPath (Join-Path $root $file) -Destination $stage
    }
    foreach ($directory in @('src','native','runtime','templates')) {
        $source = Join-Path $root $directory
        foreach ($item in Get-ChildItem -LiteralPath $source -File -Recurse) {
            $relative = $item.FullName.Substring($root.Length + 1)
            # Some earlier Windows ZIP extraction tools corrupted Thai filenames.
            if ($directory -eq 'templates' -and $relative -match '[¦ß]') { continue }
            $destination = Join-Path $stage $relative
            New-Item -Path (Split-Path -Parent $destination) -ItemType Directory -Force | Out-Null
            Copy-Item -LiteralPath $item.FullName -Destination $destination
        }
    }
    # Older clients only install files from known subdirectories.
    Copy-Item -LiteralPath (Join-Path $root 'Read-QuestAuto.ps1') -Destination (Join-Path $stage 'runtime\Read-QuestAuto.ps1') -Force
    foreach ($required in @('pwsh.exe','pwsh.dll','pwsh.runtimeconfig.json','coreclr.dll','System.Management.Automation.dll','Modules\CimCmdlets\CimCmdlets.psd1','LICENSE.txt','ThirdPartyNotices.txt')) {
        if (-not (Test-Path -LiteralPath (Join-Path $stage "runtime\pwsh-7.4.22\$required") -PathType Leaf)) {
            throw "Missing portable PowerShell file: $required"
        }
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory(
        $stage, $archive, [IO.Compression.CompressionLevel]::Optimal, $false, [Text.Encoding]::UTF8
    )
    Write-Output $archive
    Get-FileHash -LiteralPath $archive -Algorithm SHA256
} finally {
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ($resolved.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -and
        (Split-Path -Leaf $resolved).StartsWith('QuestRust-package-')) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}

if ($Publish) {
    & gh release create "v$version" $archive --repo $repo --title "Quest Rust v$version" --notes-file $NotesFile --latest
    if ($LASTEXITCODE -ne 0) { throw 'GitHub release publication failed' }
}
