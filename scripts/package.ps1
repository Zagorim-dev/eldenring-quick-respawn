# Builds the release DLL and assembles the player package:
#   dist/quick-respawn/                      the files that ship
#   dist/quick-respawn-<version>.zip         the same files, zipped
#   dist/quick-respawn-<version>.zip.sha256  checksum of the zip
#   dist/quick_respawn-<version>.pdb         debug symbols, published next to the zip, not inside
#   dist/release-notes.md                    this version's section of CHANGELOG.md
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
$out = Join-Path $dist 'quick-respawn'

# Build from the repository root so rust-toolchain.toml picks the compiler.
Push-Location $root
try {
    cargo build --locked --release -p quick-respawn
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
} finally {
    Pop-Location
}
$release = Join-Path $meta.target_directory 'release'
$version = ($meta.packages | Where-Object name -eq 'quick-respawn').version

# Every version ships with its changelog entry, which also becomes the release notes.
$changelog = Get-Content "$root/CHANGELOG.md"
$start = [array]::IndexOf($changelog, "## $version")
if ($start -lt 0) { throw "CHANGELOG.md has no '## $version' section" }
$notes = @($changelog | Select-Object -Skip ($start + 1))
$next = 0
while ($next -lt $notes.Count -and $notes[$next] -notmatch '^## ') { $next++ }
$notes = ($notes | Select-Object -First $next) -join "`n"
if (-not $notes.Trim()) { throw "CHANGELOG.md section '## $version' is empty" }

# Start from an empty folder so a settings file or log from a test run never ships.
if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item -Force (Join-Path $release 'quick_respawn.dll') $out
Copy-Item -Force "$root/packaging/quick-respawn.me3" $out
# Players get plain text versions of the two Markdown documents.
Copy-Item -Force "$root/packaging/README.txt", "$root/packaging/ADVANCED-SETTINGS.txt" $out
Copy-Item -Force "$root/CHANGELOG.md" $out
Copy-Item -Force "$root/LICENSE-MIT", "$root/LICENSE-APACHE" $out
Set-Content -Path (Join-Path $dist 'release-notes.md') -Value $notes.Trim()

$zip = Join-Path $dist "quick-respawn-$version.zip"
Compress-Archive -Path "$out/*" -DestinationPath $zip
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
Set-Content -NoNewline -Path "$zip.sha256" -Value "$hash  quick-respawn-$version.zip`n"
Copy-Item -Force (Join-Path $release 'quick_respawn.pdb') (Join-Path $dist "quick_respawn-$version.pdb")
Write-Host "Packaged $zip"
