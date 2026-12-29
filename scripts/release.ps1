# Makes a release of Halong: raises the version, tests, builds the setup and
# signs it for the updater. Installed copies find it within an hour.
#
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 2.0.1 -Notes "What is new"
#   ... the same with -Publish: puts the code and the release on GitHub
#
# Needs the private key made by make-keys.ps1 (outside the repository), and for
# -Publish the GitHub CLI (gh) with the account in $Owner signed in.
#
# What goes to GitHub is the code as it is, as one commit for each release: the
# history on this PC stays here.
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [string]$Notes = '',
    [string]$Keys,
    # Where Cargo builds.
    [string]$Target,
    [switch]$SkipTests,
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$Owner = 'tam21032007'; $OwnerId = '294550630'; $Repo = "$Owner/halong"
$root = Split-Path $PSScriptRoot
if (-not $Keys) { $Keys = Join-Path (Split-Path $root) 'Halong-Keys' }
if (-not $Target) { $Target = Join-Path $root 'target' }
$env:CARGO_TARGET_DIR = $Target
function Step([string]$what, [scriptblock]$do) {
    Write-Host "== $what"
    & $do
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}
# A test feed must never end up in a release.
Remove-Item Env:HALONG_FEED -ErrorAction SilentlyContinue
Push-Location $root
try {
    if ($Publish -and (git status --porcelain)) { throw 'There are changes that are not committed' }
    $utf8 = New-Object Text.UTF8Encoding($false)
    # Only the package's own version, the first in the file.
    $toml = [IO.File]::ReadAllText("$root\Cargo.toml")
    $new = ([regex]'(?m)^version = "[^"]*"').Replace($toml, "version = `"$Version`"", 1)
    if ($new -ne $toml) { [IO.File]::WriteAllText("$root\Cargo.toml", $new, $utf8) }
    # The notes go on top of res\whats-new.md, which the app shows in Settings,
    # Data & about, What's new (src\settings\notes.rs).
    $log = Join-Path $root 'res\whats-new.md'
    $changes = ([IO.File]::ReadAllText($log)) -replace "`r`n", "`n"
    if ($changes -notmatch "(?m)^# $([regex]::Escape($Version)) \(") {
        $words = if ($Notes) { $Notes } else { "Halong $Version" }
        $first = ([regex]'(?m)^# \d').Match($changes)
        if (-not $first.Success) { throw 'res\whats-new.md has no version in it' }
        $entry = "# $Version ($(Get-Date -Format 'yyyy-MM-dd'))`n`n$(($words -replace "`r`n", "`n").Trim())`n`n"
        [IO.File]::WriteAllText($log, $changes.Insert($first.Index, $entry), $utf8)
    }
    if (-not $SkipTests) { Step 'Tests' { cargo test --workspace --quiet } }
    # The compiler writes the paths of the sources into the program, and with them the
    # name of whoever is signed in to Windows. These flags join those of .cargo\config.toml.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $flags = "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=$cargoHome=cargo','--remap-path-prefix=$root=halong']"
    Step 'Build' { cargo build --release --config $flags }

    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $setup = Join-Path $dist 'Halong-Setup.exe'
    $offer = Join-Path $dist 'update.json'
    Copy-Item (Join-Path $Target 'release\halong.exe') $setup -Force
    # As built it is a setup; the copy it installs gets the app's name (src\setup\identity.rs).
    $program = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($setup))
    if ([regex]::Matches($program, 'packageName="Halong\.SetupApp"').Count -ne 1) { throw 'The program names its package more or less than once' }
    if ($program.IndexOf("\Users\$env:USERNAME", [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'The program has a path with your name in it' }
    & (Join-Path $PSScriptRoot 'sign-update.ps1') -File $setup -Version $Version -Out $offer -Keys $Keys | Out-Null
    Write-Host "Ready: $setup, $offer"
    if (-not $Publish) { return }

    if (git status --porcelain) { Step 'Commit' { git commit -q -m "chore: release $Version" -- Cargo.toml Cargo.lock res/whats-new.md } }
    # For these commands only; whoever is signed in otherwise stays that.
    $env:GH_TOKEN = gh auth token -u $Owner
    if (-not $env:GH_TOKEN) { throw "$Owner isn't signed in to gh" }
    $url = "https://github.com/$Repo.git"
    $as = '-c', 'credential.helper=', '-c', 'credential.helper=!gh auth git-credential'
    $before = (git @as ls-remote $url refs/heads/main) -split '\s' | Select-Object -First 1
    if ($before) { Step 'What is there' { git @as fetch -q $url refs/heads/main } }
    $env:GIT_AUTHOR_NAME = $env:GIT_COMMITTER_NAME = $Owner
    $env:GIT_AUTHOR_EMAIL = $env:GIT_COMMITTER_EMAIL = "$OwnerId+$Owner@users.noreply.github.com"
    $parent = if ($before) { '-p', $before } else { @() }
    $commit = git commit-tree 'HEAD^{tree}' @parent -m "Halong $Version"
    if ($LASTEXITCODE -ne 0) { throw 'no commit' }
    Step 'Push' { git @as push -q $url "${commit}:refs/heads/main" "${commit}:refs/tags/v$Version" }
    # Both files at once: "latest" must never have one without the other.
    $text = Join-Path $dist 'notes.md'
    [IO.File]::WriteAllText($text, $(if ($Notes) { $Notes } else { "Halong $Version" }), $utf8)
    Step 'Release' { gh release create "v$Version" $setup $offer --repo $Repo --verify-tag --title "Halong $Version" --notes-file $text --latest }
} finally {
    Remove-Item Env:GH_TOKEN, Env:GIT_AUTHOR_NAME, Env:GIT_COMMITTER_NAME, Env:GIT_AUTHOR_EMAIL, Env:GIT_COMMITTER_EMAIL -ErrorAction SilentlyContinue
    Pop-Location
}
