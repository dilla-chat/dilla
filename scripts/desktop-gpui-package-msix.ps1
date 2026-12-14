# The Microsoft Store package of the native Dilla desktop app (Windows Store plan, Task 1), from one release binary:
#   dilla-<v>-win-x64.msix   MSIX, UNSIGNED: the Store signs it on ingestion
# and nothing else: the out-dir must be empty, and the script fails unless exactly one .msix is there at the end.
#
# Order: the same release-binary checks as the installer (desktop-gpui-win-checks.ps1: no test-only code, icon, static
# CRT, GUI subsystem, --version names the release), then stage the exe, the committed logos (clients/desktop/packaging/windows/Assets),
# the licence bundle and the manifest filled from store-identity.json and the Store version of the release
# (scripts/store-identity.mjs), build resources.pri with makepri and pack with makeappx.
#
# Usage: desktop-gpui-package-msix.ps1 -Version <x.y.z-alpha.N> -Binary <dilla-desktop.exe> -OutDir <dir>
# Environment:
#   DILLA_WEBRTC_LICENSE   libwebrtc's LICENSE.md (default: $env:LK_CUSTOM_WEBRTC\LICENSE.md, from fetch-libwebrtc.sh)
#   DILLA_DUMPBIN          dumpbin.exe (default: found through vswhere)
# makeappx.exe, makepri.exe and signtool.exe come from the newest Windows 10/11 SDK that has all three.
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$Binary,
  [Parameter(Mandatory = $true)][string]$OutDir
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Fail([string]$Message) { throw "desktop-gpui-package-msix: $Message" }
function Invoke-Native([string]$What, [scriptblock]$Command) {
  & $Command
  if ($LASTEXITCODE -ne 0) { Fail "$What failed (exit $LASTEXITCODE)" }
}

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$windows = Join-Path $root 'clients/desktop/packaging/windows'

# Only X.Y.Z-alpha.N releases (the same rule as desktop-gpui-package-win.ps1).
if ($Version -notmatch '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)-alpha\.(0|[1-9]\d*)$') { Fail "unsupported release version: $Version" }
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) { Fail "$Binary does not exist" }
$Binary = (Resolve-Path -LiteralPath $Binary).Path

$webrtcLicense = $env:DILLA_WEBRTC_LICENSE
if (-not $webrtcLicense -and $env:LK_CUSTOM_WEBRTC) { $webrtcLicense = Join-Path $env:LK_CUSTOM_WEBRTC 'LICENSE.md' }
if (-not $webrtcLicense -or -not (Test-Path -LiteralPath $webrtcLicense -PathType Leaf)) {
  Fail "libwebrtc's LICENSE.md not found (set DILLA_WEBRTC_LICENSE or LK_CUSTOM_WEBRTC)"
}

# The SDK tools: the newest Windows Kits 10 bin folder with makeappx, makepri and signtool in its x64 folder.
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
$sdk = $null
if (Test-Path -LiteralPath $kits) {
  $sdk = Get-ChildItem -LiteralPath $kits -Directory -Filter '10.*' |
    Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
    Where-Object { foreach ($t in 'makeappx.exe', 'makepri.exe', 'signtool.exe') { if (-not (Test-Path -LiteralPath (Join-Path $_.FullName "x64/$t") -PathType Leaf)) { return $false } }; $true } |
    Select-Object -First 1
}
if (-not $sdk) { Fail 'no Windows 10/11 SDK with makeappx, makepri and signtool found under Windows Kits\10\bin' }
$makeappx = Join-Path $sdk.FullName 'x64/makeappx.exe'
$makepri = Join-Path $sdk.FullName 'x64/makepri.exe'

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
if (@(Get-ChildItem -Force -LiteralPath $OutDir).Count -ne 0) { Fail "$OutDir is not empty" }
$msixName = "dilla-$Version-win-x64.msix"

# 1: the release-binary checks, shared with the installer package.
. (Join-Path $PSScriptRoot 'desktop-gpui-win-checks.ps1')
Assert-DillaReleaseBinary -Root $root -Binary $Binary -Version $Version

# 2: identity values and the Store version, through node (store-identity.mjs validates the file and refuses versions it cannot map).
$node = Get-Command node -ErrorAction SilentlyContinue
if (-not $node) { Fail 'node not found; scripts/store-identity.mjs needs it' }
function Get-Identity([string[]]$NodeArgs) {
  $out = & $node.Source (Join-Path $root 'scripts/store-identity.mjs') @NodeArgs
  if ($LASTEXITCODE -ne 0) { Fail "store-identity.mjs $($NodeArgs[0]) failed (exit $LASTEXITCODE)" }
  "$out".Trim()
}
$storeVersion = Get-Identity @('version', $Version)
$tokens = [ordered]@{
  '@NAME@'                   = Get-Identity @('field', 'name')
  '@PUBLISHER@'              = Get-Identity @('field', 'publisher')
  '@PUBLISHER_DISPLAY_NAME@' = Get-Identity @('field', 'publisherDisplayName')
  '@APP_ID@'                 = Get-Identity @('field', 'appId')
  '@VERSION@'                = $storeVersion
}

# 3: the stage folder makeappx packs, and a scratch folder for priconfig.xml (generated, never packed or committed).
$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("dilla-msix-" + [guid]::NewGuid().ToString('N'))
$stage = Join-Path $scratch 'stage'
New-Item -ItemType Directory -Path $stage | Out-Null
try {
  Copy-Item -LiteralPath $Binary -Destination (Join-Path $stage 'dilla-desktop.exe')
  Copy-Item -LiteralPath (Join-Path $windows 'Assets') -Destination (Join-Path $stage 'Assets') -Recurse
  $licenses = Join-Path $stage 'licenses'
  Invoke-Native 'desktop-third-party.mjs' { & $node.Source (Join-Path $root 'scripts/desktop-third-party.mjs') $licenses --webrtc-license $webrtcLicense --target x86_64-pc-windows-msvc }

  $manifest = [System.IO.File]::ReadAllText((Join-Path $windows 'AppxManifest.xml.in'))
  foreach ($token in $tokens.Keys) { $manifest = $manifest.Replace($token, [System.Security.SecurityElement]::Escape($tokens[$token])) }
  if ($manifest -match '@[A-Z_]+@') { Fail "an unfilled token is left in the manifest: $($Matches[0])" }
  [System.IO.File]::WriteAllText((Join-Path $stage 'AppxManifest.xml'), $manifest, (New-Object System.Text.UTF8Encoding($false)))

  # 4: resources.pri (the logos' scale and targetsize variants are resolved through it).
  $priconfig = Join-Path $scratch 'priconfig.xml'
  Invoke-Native 'makepri createconfig' { & $makepri createconfig /cf $priconfig /dq en-US /o }
  Invoke-Native 'makepri new' { & $makepri new /pr $stage /cf $priconfig /of (Join-Path $stage 'resources.pri') /o }

  # 5: the package, unsigned.
  Invoke-Native 'makeappx pack' { & $makeappx pack /d $stage /p (Join-Path $OutDir $msixName) /o }
} finally {
  Remove-Item -Recurse -Force -LiteralPath $scratch -ErrorAction SilentlyContinue
}

# 6: exactly one .msix, and nothing else.
$found = @(Get-ChildItem -Force -LiteralPath $OutDir)
if ($found.Count -ne 1 -or $found[0].Name -ne $msixName) { Fail "expected exactly $msixName in ${OutDir}, found: $($found.Name -join ', ')" }
Write-Host "desktop-gpui-package-msix: $($found[0].FullName) ($($found[0].Length) bytes, Store version $storeVersion)"
