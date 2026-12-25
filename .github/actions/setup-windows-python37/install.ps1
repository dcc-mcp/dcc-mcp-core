param(
    [string]$Version = "",
    [string]$ManifestPath = (Join-Path $PSScriptRoot "archives.json"),
    [string]$VxExe = "vx",
    [string]$VxHome = "",
    [string]$BaseUrl = "",
    [string]$GithubPathFile = "",
    [switch]$CleanStore,
    [switch]$SkipPipUpgrade,
    [switch]$AllowTestOrigin
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if (-not (Test-Path -LiteralPath $ManifestPath -PathType Leaf)) {
    throw "Windows Python 3.7 archive manifest not found: $ManifestPath"
}

$manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding utf8 | ConvertFrom-Json
if ($manifest.schema_version -ne 1) {
    throw "Unsupported Windows Python 3.7 archive manifest schema_version: $($manifest.schema_version)"
}
if ([string]$manifest.repository -cne "vx-org/python") {
    throw "Windows Python 3.7 archives must be sourced from vx-org/python, got '$($manifest.repository)'"
}
$runtimeName = [string]$manifest.runtime_name
if ($runtimeName -notmatch '^[a-z0-9][a-z0-9-]*$') {
    throw "Invalid vx runtime_name in archive manifest: '$runtimeName'"
}

$resolvedVersion = if ($Version) { $Version } else { [string]$manifest.default_version }
if (-not $resolvedVersion) {
    throw "No Windows Python 3.7 archive version requested and default_version is empty"
}

$archiveProperty = $manifest.archives.PSObject.Properties[$resolvedVersion]
if ($null -eq $archiveProperty) {
    throw "No reviewed vx-org/python Windows archive entry for version '$resolvedVersion'"
}
$entry = $archiveProperty.Value

$pythonVersion = [string]$entry.python_version
if ($pythonVersion -notmatch '^3\.7\.[0-9]+$') {
    throw "Archive '$resolvedVersion' must declare a Python 3.7.x interpreter, got '$pythonVersion'"
}
$triple = [string]$entry.triple
if ($triple -cne "x86_64-pc-windows-msvc") {
    throw "Archive '$resolvedVersion' must target x86_64-pc-windows-msvc, got '$triple'"
}
$releaseTag = [string]$entry.release_tag
if ($releaseTag -notmatch '^[A-Za-z0-9._+-]+$') {
    throw "Invalid release_tag '$releaseTag' for archive '$resolvedVersion'"
}
$assetName = [string]$entry.asset
if ($assetName -notmatch '^[A-Za-z0-9._+-]+\.(tar\.zst|zip)$' -or -not $assetName.Contains("x86_64-pc-windows-msvc")) {
    throw "Invalid Windows archive asset name '$assetName' for '$resolvedVersion'"
}
$expectedSha256 = [string]$entry.sha256
if ($expectedSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "Archive '$resolvedVersion' must declare a lowercase 64-hex SHA-256 digest, got '$expectedSha256'"
}
$stripPrefix = [string]$entry.strip_prefix
if (-not $stripPrefix -or $stripPrefix.StartsWith("/") -or $stripPrefix.Contains("..")) {
    throw "Archive '$resolvedVersion' has an unsafe strip_prefix '$stripPrefix'"
}

$requiredPaths = @($entry.required_paths | ForEach-Object { [string]$_ })
foreach ($mandatory in @("python.exe", "Lib/venv/__init__.py", "include/Python.h", "libs/python37.lib")) {
    if ($requiredPaths -notcontains $mandatory) {
        throw "Archive '$resolvedVersion' required_paths must include '$mandatory'"
    }
}

$canonicalBaseUrl = "https://github.com/$($manifest.repository)/releases/download"
$resolvedBaseUrl = if ($BaseUrl) { $BaseUrl.TrimEnd("/") } else { $canonicalBaseUrl }
$extraHostsLiteral = "[]"
if (-not $AllowTestOrigin) {
    if ($resolvedBaseUrl -cne $canonicalBaseUrl) {
        throw "Refusing untrusted Windows Python 3.7 archive origin '$resolvedBaseUrl' (expected '$canonicalBaseUrl')"
    }
} else {
    if ($resolvedBaseUrl -notmatch '^https?://(127\.0\.0\.1|localhost)(:[0-9]+)?(/.*)?$') {
        throw "AllowTestOrigin only permits loopback test servers, got '$resolvedBaseUrl'"
    }
    $extraHostsLiteral = '["127.0.0.1", "localhost"]'
}

$downloadUrl = "$resolvedBaseUrl/$releaseTag/$assetName"

$resolvedVxHome = if ($VxHome) {
    [System.IO.Path]::GetFullPath($VxHome)
} elseif ($env:RUNNER_TEMP) {
    Join-Path $env:RUNNER_TEMP "vx-windows-python37"
} else {
    Join-Path ([System.IO.Path]::GetTempPath()) "vx-windows-python37"
}
New-Item -ItemType Directory -Force -Path $resolvedVxHome | Out-Null

$installDir = Join-Path (Join-Path (Join-Path $resolvedVxHome "store") $runtimeName) $resolvedVersion
$receiptPath = Join-Path $installDir ".vx-artifact.json"

if ($CleanStore -and (Test-Path -LiteralPath $installDir)) {
    Remove-Item -LiteralPath $installDir -Recurse -Force
} elseif (Test-Path -LiteralPath $installDir) {
    $validExisting = $false
    if (Test-Path -LiteralPath $receiptPath -PathType Leaf) {
        try {
            $existingReceipt = Get-Content -LiteralPath $receiptPath -Raw -Encoding utf8 | ConvertFrom-Json
            if ([string]$existingReceipt.sha256 -ceq $expectedSha256 -and [string]$existingReceipt.source -ceq $downloadUrl) {
                $validExisting = $true
            }
        } catch {
            $validExisting = $false
        }
    }
    if (-not $validExisting) {
        Remove-Item -LiteralPath $installDir -Recurse -Force
    }
}

$requiredPathsStar = ($requiredPaths | ForEach-Object { '"' + $_.Replace('\', '/').Replace('"', '\"') + '"' }) -join ", "
$providerStagingDir = Join-Path $resolvedVxHome "provider-staging"
New-Item -ItemType Directory -Force -Path $providerStagingDir | Out-Null
$providerStarPath = Join-Path $providerStagingDir "provider.star"
$providerVxTomlPath = Join-Path $providerStagingDir "vx.toml"
# Anchor an empty vx.toml inside provider-staging so `vx install` never walks
# up to or mutates a caller repository's tracked vx.lock.
[System.IO.File]::WriteAllText($providerVxTomlPath, "[tools]`n", [System.Text.UTF8Encoding]::new($false))

$providerStar = @"
load("@vx//stdlib:provider.star", "runtime_def", "github_permissions")
load("@vx//stdlib:env.star", "env_prepend")

name = "$runtimeName"
description = "SHA-256 verified Windows Python 3.7 portable archive from vx-org/python"
ecosystem = "python"

runtimes = [
    runtime_def("$runtimeName",
        test_commands = [
            {"command": "{executable} --version", "name": "version_check", "expected_output": "Python 3\\.7\\."},
        ],
    ),
]

permissions = github_permissions(extra_hosts = $extraHostsLiteral)

def fetch_versions(_ctx):
    return [{"version": "$resolvedVersion", "lts": True, "prerelease": False}]

def download_url(_ctx, version):
    if version != "$resolvedVersion":
        return None
    return "$downloadUrl"

def install_layout(_ctx, version):
    if version != "$resolvedVersion":
        return None
    return {
        "type": "archive",
        "strip_prefix": "$stripPrefix",
        "executable_paths": ["python.exe"],
        "required_paths": [$requiredPathsStar],
        "sha256": "$expectedSha256",
        "mirror_urls": [],
    }

def store_root(ctx):
    return ctx.vx_home + "/store/$runtimeName"

def get_execute_path(ctx, _version):
    return ctx.install_dir + "/python.exe"

def environment(ctx, _version):
    return [env_prepend("PATH", ctx.install_dir)]
"@

[System.IO.File]::WriteAllText($providerStarPath, ($providerStar -replace "`r`n", "`n"), [System.Text.UTF8Encoding]::new($false))

$resolvedVxExe = if (Test-Path -LiteralPath $VxExe -PathType Leaf) {
    [System.IO.Path]::GetFullPath($VxExe)
} else {
    $VxExe
}
$previousVxHome = $env:VX_HOME
$previousNotifier = $env:VX_NO_UPDATE_NOTIFIER
Push-Location -LiteralPath $providerStagingDir
try {
    $env:VX_HOME = $resolvedVxHome
    $env:VX_NO_UPDATE_NOTIFIER = "1"

    & $resolvedVxExe provider add $providerStarPath --force
    if ($LASTEXITCODE -ne 0) {
        throw "vx provider registration failed with exit code $LASTEXITCODE"
    }

    & $resolvedVxExe install "$runtimeName@$resolvedVersion"
    if ($LASTEXITCODE -ne 0) {
        throw "vx install $runtimeName@$resolvedVersion failed closed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
    $env:VX_HOME = $previousVxHome
    $env:VX_NO_UPDATE_NOTIFIER = $previousNotifier
}

if (-not (Test-Path -LiteralPath $receiptPath -PathType Leaf)) {
    throw "Missing vx verification receipt after installation: $receiptPath"
}
$receipt = Get-Content -LiteralPath $receiptPath -Raw -Encoding utf8 | ConvertFrom-Json
if ([string]$receipt.sha256 -cne $expectedSha256) {
    throw "Verified receipt SHA-256 mismatch: expected '$expectedSha256', got '$($receipt.sha256)'"
}
if ([string]$receipt.source -cne $downloadUrl) {
    throw "Verified receipt source mismatch: expected '$downloadUrl', got '$($receipt.source)'"
}

foreach ($relPath in $requiredPaths) {
    $fullRequiredPath = Join-Path $installDir ($relPath -replace '/', [System.IO.Path]::DirectorySeparatorChar)
    if (-not (Test-Path -LiteralPath $fullRequiredPath -PathType Leaf)) {
        throw "Required file missing from verified Python 3.7 archive: $relPath"
    }
}

$pythonExe = Join-Path $installDir "python.exe"
$python37Exe = Join-Path $installDir "python3.7.exe"
Copy-Item -LiteralPath $pythonExe -Destination $python37Exe -Force

$versionOutput = (& $pythonExe --version 2>&1 | Out-String).Trim()
if ($LASTEXITCODE -ne 0) {
    throw "Installed Python 3.7 interpreter failed '--version' probe with exit code $LASTEXITCODE"
}
if ($versionOutput -notmatch "^Python $([regex]::Escape($pythonVersion))(\s|$)") {
    throw "Expected 'Python $pythonVersion' from verified archive, got '$versionOutput'"
}

if (-not $SkipPipUpgrade) {
    # The portable 3.7.9 archive ships pip and setuptools as legacy .egg
    # distributions referenced by .pth files. Self-uninstalling pip from a
    # running .egg invalidates pkg_resources' distlib launcher lookup (t64.exe)
    # mid-install on Windows, so install modern wheel-backed packages first and
    # then retire the legacy .egg bootstrap entries.
    & $pythonExe -m pip install --ignore-installed --no-warn-script-location "pip<24.1" "setuptools<69" "wheel<0.43"
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to upgrade Python 3.7 packaging tools (exit code $LASTEXITCODE)"
    }
    $sitePackages = Join-Path (Join-Path $installDir "Lib") "site-packages"
    foreach ($legacyPattern in @("pip-*.egg", "setuptools-*.egg", "easy-install.pth", "setuptools.pth")) {
        Get-ChildItem -Path $sitePackages -Filter $legacyPattern -Force -ErrorAction SilentlyContinue |
            Remove-Item -Recurse -Force
    }
    $pipVersionOutput = (& $pythonExe -m pip --version 2>&1 | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "Installed Python 3.7 pip probe failed with exit code $LASTEXITCODE"
    }
    Write-Output $pipVersionOutput
}

$pathOut = if ($GithubPathFile) { $GithubPathFile } else { $env:GITHUB_PATH }
if ($pathOut) {
    Add-Content -LiteralPath $pathOut -Value $installDir -Encoding utf8
    Add-Content -LiteralPath $pathOut -Value (Join-Path $installDir "Scripts") -Encoding utf8
}

# Git Bash resolves `python` ahead of GITHUB_PATH entries on Windows hosted
# runners (to the runner's Python 3.12), which would install a cp37 wheel into
# the wrong interpreter. Export the verified absolute interpreter so subsequent
# steps pin venv creation, pip and runtime smokes without PATH ambiguity.
if ($env:GITHUB_ENV) {
    # PowerShell 5.1's -Encoding utf8 writes a UTF-8 BOM, which GitHub Actions
    # would prepend to the variable name on the first GITHUB_ENV line.
    [System.IO.File]::AppendAllText($env:GITHUB_ENV, "PYTHON37_EXE=$pythonExe`n", [System.Text.UTF8Encoding]::new($false))
}

Write-Output $versionOutput
