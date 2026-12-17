# The MSIX smoke test (Windows Store plan, Task 4), run by desktop-gpui.yml's gpui-win-package job on a clean
# windows-latest runner, after desktop-gpui-package-msix.ps1. The package is unsigned (the Store signs it), so the smoke
# signs a copy with a throwaway certificate made here, whose subject is the identity's publisher:
#
#    1 the certificate, in CurrentUser\My            6 --version through the dilla.exe alias names the release
#    2 its PFX, under a random password (never shown)  7 --self-check through the alias: all five true
#    3 its public part trusted in LocalMachine\TrustedPeople
#    4 a copy of the MSIX signed with it              8 the installed manifest's protocol and startup task, the Start
#    5 Add-AppxPackage; the Store version installed     entry (the HKCU dilla: key logged as booleans)
#                                                     9 a launch through shell:AppsFolder lives 10 s, then is stopped,
#                                                       and leaves the HKCU dilla: key as the install left it
#   10 always (finally): the package removed, both certificates removed, the work folder deleted.
#
# It stops at the first failed check and exits non-zero. Messages name the check, never a value (no family, AUMID, id or
# path; the identity is read from store-identity.json). The certificate is never committed or uploaded.
#
# Usage (Windows PowerShell 5.1, an elevated runner):
#   desktop-gpui-msix-smoke.ps1 -Msix <dilla-<v>-win-x64.msix> -Version <release version> [-OnThisMachine]
# Outside GitHub Actions it refuses unless -OnThisMachine is given: it trusts a certificate machine-wide while it runs.
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$Msix,
  [Parameter(Mandatory = $true)][string]$Version,
  [switch]$OnThisMachine
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$script:check = 'start'
function Step([string]$Name) { $script:check = $Name; Write-Host "msix-smoke: $Name" }
function Fail([string]$Message) { throw "msix-smoke: $($script:check): $Message" }

# A native tool's output, never shown on success. On failure only its lines with paths replaced (F11) and the exit code.
# EAP Continue inside: Windows PowerShell turns a native program's redirected stderr into errors, which Stop would throw.
function Invoke-Tool([string]$What, [string]$Exe, [string[]]$Arguments, [string[]]$Hide = @()) {
  $ErrorActionPreference = 'Continue'
  $out = @(& $Exe @Arguments 2>&1 | ForEach-Object { "$_" })
  $code = $LASTEXITCODE
  if ($code -ne 0) {
    foreach ($line in $out) {
      foreach ($h in $Hide) { if ($h) { $line = $line.Replace($h, '***') } }
      Write-Host (Hide-Values $line)
    }
    Fail "$What failed (exit $code)"
  }
  ($out -join "`n").Trim()
}

# F11: a text with its paths (file: URLs, drive paths with either slash, UNC paths) and the identity's values (filled in
# once they are read: name, family, publisher, publisher id, AUMID) replaced, so tool output and event messages can be shown.
$script:hiddenValues = @()
function Hide-Values([string]$Text) {
  foreach ($v in $script:hiddenValues) { if ($v) { $Text = $Text.Replace($v, '<id>') } }
  $Text = $Text -replace 'file:/{2,3}[^\s"'']*', '<path>'
  $Text = $Text -replace '[A-Za-z]:[\\/][^\s"'']*', '<path>'
  $Text -replace '\\\\[^\s"'']+', '<path>'
}

# An exception's codes: every exception in its InnerException chain as "<type> 0x<HRESULT>", with "win32=<n>" where it
# carries a Win32 error (Win32Exception.NativeErrorCode: 1920 for an alias refused outside a desktop session, ...), and
# the HRESULTs its messages quote. Never a message (it can name a path).
function Get-Codes([System.Exception]$Exception) {
  $parts = @()
  $quoted = @()
  $e = $Exception
  for ($depth = 0; $e -and $depth -lt 8; $depth++) {
    $part = '{0} 0x{1:X8}' -f $e.GetType().Name, $e.HResult
    if ($e -is [System.ComponentModel.Win32Exception]) { $part += " win32=$($e.NativeErrorCode)" }
    $parts += $part
    $quoted += @([regex]::Matches("$($e.Message)", '0x[0-9A-Fa-f]{8}') | ForEach-Object { '0x' + $_.Value.Substring(2).ToUpperInvariant() })
    $e = $e.InnerException
  }
  $quoted = @($quoted | Select-Object -Unique)
  $text = $parts -join ' <- '
  if ($quoted.Count -ne 0) { $text += "; quoted: $($quoted -join ', ')" }
  $text
}

# After an Add-AppxPackage failure: the latest deployment errors from the AppXDeploymentServer log (event id and message,
# redacted). Best effort: a missing log or an empty answer prints a line saying so.
function Write-DeploymentErrors([datetime]$Since) {
  try {
    $events = @(Get-WinEvent -LogName 'Microsoft-Windows-AppXDeploymentServer/Operational' -MaxEvents 200 -ErrorAction Stop |
      Where-Object { $_.Level -le 2 -and $_.TimeCreated -ge $Since } | Select-Object -First 5)
  } catch {
    Write-Host "msix-smoke: the deployment log could not be read ($(Get-Codes $_.Exception))"
    return
  }
  if ($events.Count -eq 0) { Write-Host 'msix-smoke: the deployment log has no error since the install began'; return }
  foreach ($ev in $events) {
    $message = (Hide-Values "$($ev.Message)") -replace '\s+', ' '
    Write-Host "msix-smoke: deployment event $($ev.Id): $message"
  }
}

if ($PSVersionTable.PSEdition -ne 'Desktop') { Fail 'run it in Windows PowerShell 5.1, where the Appx, PKI and StartLayout modules load natively' }
if ($env:GITHUB_ACTIONS -ne 'true' -and -not $OnThisMachine) { Fail 'outside CI it needs -OnThisMachine: it trusts a certificate machine-wide while it runs' }
if (-not (Test-Path -LiteralPath $Msix -PathType Leaf)) { Fail 'the MSIX is not there' }
$Msix = (Resolve-Path -LiteralPath $Msix).Path

# The identity, from its one authority (scripts/store-identity.mjs validates store-identity.json).
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$node = Get-Command node -ErrorAction SilentlyContinue
if (-not $node) { Fail 'node not found; scripts/store-identity.mjs needs it' }
function Identity([string[]]$NodeArgs) {
  Invoke-Tool "store-identity.mjs $($NodeArgs[0])" $node.Source (@((Join-Path $root 'scripts/store-identity.mjs')) + $NodeArgs)
}
$name = Identity @('field', 'name')
$publisher = Identity @('field', 'publisher')
$family = Identity @('field', 'familyName')
$appId = Identity @('field', 'appId')
$storeVersion = Identity @('version', $Version)
$aumid = "$family!$appId"
# Longest first, so a family is hidden whole before its name or publisher id.
$script:hiddenValues = @($aumid, $family, $publisher, $publisher.Substring(3), $name, $family.Substring($family.LastIndexOf('_') + 1)) |
  Sort-Object { $_.Length } -Descending
# The manifest template's own names (clients/desktop/packaging/windows/AppxManifest.xml.in).
$protocolName = 'dilla'
$startupTaskId = 'DillaStartup'

# signtool from the newest Windows 10/11 SDK that has it (desktop-gpui-package-msix.ps1 finds its tools the same way).
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$signtool = $null
if (Test-Path -LiteralPath $kits) {
  $signtool = Get-ChildItem -LiteralPath $kits -Directory -Filter '10.*' |
    Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
    ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Select-Object -First 1
}
if (-not $signtool) { Fail 'no Windows SDK signtool found under Windows Kits\10\bin' }

# A fresh machine: not installed yet, and no work folder left from an earlier run.
if (@(Get-AppxPackage -Name $name).Count -ne 0) { Fail 'the package is already installed' }
$base = $env:RUNNER_TEMP
if (-not $base) { $base = [System.IO.Path]::GetTempPath() }
$work = Join-Path $base 'msix-smoke'
if (Test-Path -LiteralPath $work) { Fail 'the work folder is left from an earlier run' }

$thumb = $null
$added = $false
$location = $null
$password = $null
$failed = $false

function Get-PackageProcess {
  if (-not $location) { return }
  $prefix = $location.TrimEnd('\') + '\'
  Get-Process -Name 'dilla-desktop' -ErrorAction SilentlyContinue | Where-Object {
    $path = $null
    try { $path = $_.Path } catch { }
    $path -and $path.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)
  }
}

# The packaged binary through its execution alias, bounded by a 60 s wait. It is started through Process with a
# ProcessStartInfo (no shell, both streams redirected), so the process handle is held from creation: Start-Process
# -PassThru could hand back a process that had exited before its handle was taken, whose ExitCode is then empty
# (alpha.41's release check 6/10). Both streams are read asynchronously, so a full pipe never blocks the program; a
# GUI-subsystem program writes to an inherited handle as a console one does.
function Invoke-Alias([string]$Argument) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $script:alias
  $psi.Arguments = $Argument
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $p = [System.Diagnostics.Process]::Start($psi)
  if ($null -eq $p) { Fail "dilla.exe $Argument did not start" }
  try {
    $stdout = $p.StandardOutput.ReadToEndAsync()
    $stderr = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit(60000)) {
      try { $p.Kill() } catch { }
      Fail "dilla.exe $Argument did not exit within 60 s"
    }
    $p.WaitForExit()  # after the bounded wait: the redirected streams are drained too
    $null = $stderr.Wait(10000)
    if (-not $stdout.Wait(10000)) { Fail "dilla.exe $Argument left its output open" }
    [pscustomobject]@{ Code = $p.ExitCode; Out = "$($stdout.Result)".Trim() }
  } finally {
    $p.Dispose()
  }
}

# HKCU\Software\Classes\dilla: whether it exists, and its shell\open\command default value. The installer smokes earlier
# in the job write this key (dilla.iss), and Windows' own packaged-protocol registration changes it during
# Add-AppxPackage (CI run 2), so only the launch is judged: check 9 compares with the state taken after the install.
# The command is kept in memory only, never printed (F11): the log shows booleans.
function Get-DillaKeyState {
  $key = 'HKCU:\Software\Classes\dilla'
  $state = [pscustomobject]@{ Exists = $false; Command = $null }
  if (-not (Test-Path -LiteralPath $key)) { return $state }
  $state.Exists = $true
  $open = Join-Path $key 'shell\open\command'
  if (Test-Path -LiteralPath $open) { $state.Command = (Get-Item -LiteralPath $open).GetValue('') }
  $state
}

# What changed between two states, as a word ('appeared', 'removed', 'command changed'), or $null; never a value.
function Compare-DillaKeyState($Before, $After) {
  if (-not $Before.Exists -and $After.Exists) { return 'appeared' }
  if ($Before.Exists -and -not $After.Exists) { return 'removed' }
  if ("$($Before.Command)" -cne "$($After.Command)") { return 'command changed' }
  $null
}

function Wait-Until([int]$Seconds, [scriptblock]$Condition) {
  $deadline = (Get-Date).AddSeconds($Seconds)
  while ($true) {
    $value = & $Condition
    if ($value) { return $value }
    if ((Get-Date) -ge $deadline) { return $null }
    Start-Sleep -Milliseconds 500
  }
}

try {
  Step '1/10 the throwaway certificate'
  $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature -FriendlyName 'dilla msix smoke' `
    -CertStoreLocation 'Cert:\CurrentUser\My' -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
  $thumb = $cert.Thumbprint
  if ($cert.Subject -ne $publisher) { Fail "the certificate's subject is not the identity's publisher" }

  Step '2/10 the PFX'
  New-Item -ItemType Directory -Path $work | Out-Null
  $bytes = New-Object byte[] 32
  $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
  try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
  $password = [Convert]::ToBase64String($bytes)
  $pfx = Join-Path $work 'smoke.pfx'
  Export-PfxCertificate -Cert "Cert:\CurrentUser\My\$thumb" -FilePath $pfx -Password (ConvertTo-SecureString -String $password -AsPlainText -Force) | Out-Null
  if (-not (Test-Path -LiteralPath $pfx -PathType Leaf)) { Fail 'the PFX was not written' }

  Step '3/10 trusted in LocalMachine\TrustedPeople'
  $cer = Join-Path $work 'smoke.cer'
  Export-Certificate -Cert "Cert:\CurrentUser\My\$thumb" -FilePath $cer -Type CERT | Out-Null
  Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\TrustedPeople' | Out-Null
  if (-not (Test-Path -LiteralPath "Cert:\LocalMachine\TrustedPeople\$thumb")) { Fail 'the certificate is not in TrustedPeople' }

  Step '4/10 a signed copy'
  $copy = Join-Path $work 'smoke.msix'
  Copy-Item -LiteralPath $Msix -Destination $copy
  $null = Invoke-Tool 'signtool sign' $signtool @('sign', '/fd', 'SHA256', '/f', $pfx, '/p', $password, $copy) -Hide @($password)

  Step '5/10 Add-AppxPackage'
  $keyBefore = Get-DillaKeyState
  $added = $true
  # The HRESULTs only (0x800B0109: untrusted chain, 0x80073CF3: dependency or conflict, ...): the message names paths.
  $since = (Get-Date).AddSeconds(-5)
  try { Add-AppxPackage -Path $copy } catch {
    $codes = Get-Codes $_.Exception
    Write-DeploymentErrors $since
    Fail "Add-AppxPackage failed ($codes)"
  }
  $pkg = @(Get-AppxPackage -Name $name)
  if ($pkg.Count -ne 1) { Fail "Get-AppxPackage finds $($pkg.Count) packages of the identity's name, not 1" }
  $pkg = $pkg[0]
  if ("$($pkg.Version)" -ne $storeVersion) { Fail 'the installed version is not the Store version of -Version' }
  if ($pkg.PackageFamilyName -ne $family) { Fail "the installed package family is not the identity's" }
  $location = $pkg.InstallLocation
  if (-not $location -or -not (Test-Path -LiteralPath (Join-Path $location 'dilla-desktop.exe'))) { Fail 'the install location has no dilla-desktop.exe' }

  Step '6/10 --version through the dilla.exe alias'
  $aliasDir = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps'
  # Listed, not Test-Path: an alias is an app-execution-link reparse point, which Test-Path need not follow. It can appear a
  # moment after the install.
  $found = Wait-Until 30 { @(Get-ChildItem -LiteralPath $aliasDir -Filter 'dilla.exe' -Force -ErrorAction SilentlyContinue).Count -eq 1 }
  if (-not $found) { Fail 'the dilla.exe execution alias is not in WindowsApps' }
  $script:alias = Join-Path $aliasDir 'dilla.exe'
  $v = Invoke-Alias '--version'
  if ($v.Code -ne 0) { Fail "dilla.exe --version exited with $($v.Code)" }
  if (-not $v.Out.StartsWith("Dilla $Version (", [System.StringComparison]::Ordinal)) {
    if ($v.Out -match '^Dilla [0-9A-Za-z.+-]+ \(') { Fail 'dilla.exe --version names another release' }
    Fail 'dilla.exe --version printed no version line'
  }

  Step '7/10 --self-check through the alias'
  $s = Invoke-Alias '--self-check'
  if ($s.Code -ne 0) { Fail "dilla.exe --self-check exited with $($s.Code)" }
  $want = 'packaged=true aumid=true root=true startup=true consent=true'
  if ($s.Out -ne $want) {
    # The line is names and booleans only (SelfCheck::line), so naming the false fields names no value.
    if ($s.Out -match '^packaged=(true|false) aumid=(true|false) root=(true|false) startup=(true|false) consent=(true|false)$') {
      $falseFields = @($s.Out.Split(' ') | Where-Object { $_.EndsWith('=false') } | ForEach-Object { $_.Split('=')[0] })
      Fail "false: $($falseFields -join ', ')"
    }
    Fail 'dilla.exe --self-check printed an unexpected line'
  }

  Step '8/10 the protocol, the startup task and the Start entry'
  $manifest = Get-AppxPackageManifest -Package $pkg.PackageFullName
  if (-not $manifest) { Fail 'Get-AppxPackageManifest returned nothing' }
  # local-name(): the extensions sit in the uap, desktop and uap3 namespaces.
  $app = $manifest.SelectSingleNode("/*[local-name()='Package']/*[local-name()='Applications']/*[local-name()='Application'][@Id='$appId']")
  if (-not $app) { Fail "the installed manifest has no application with the identity's app id" }
  $protocol = $app.SelectNodes("*[local-name()='Extensions']/*[local-name()='Extension'][@Category='windows.protocol']/*[local-name()='Protocol'][@Name='$protocolName']")
  if ($protocol.Count -ne 1) { Fail 'the installed manifest has no windows.protocol named dilla' }
  $task = $app.SelectNodes("*[local-name()='Extensions']/*[local-name()='Extension'][@Category='windows.startupTask']/*[local-name()='StartupTask'][@TaskId='$startupTaskId']")
  if ($task.Count -ne 1) { Fail 'the installed manifest has no windows.startupTask DillaStartup' }
  $start = Wait-Until 30 { @(Get-StartApps | Where-Object { $_.AppID -eq $aumid }).Count -ge 1 }
  if (-not $start) { Fail "Get-StartApps has no entry with the package's AppID" }
  # Not a check: Windows' packaged-protocol registration may touch the HKCU key during the install. Booleans for the log,
  # and the post-install state check 9 compares with.
  $keyAfterInstall = Get-DillaKeyState
  Write-Host ("msix-smoke: HKCU dilla: key existed before install={0} after install={1} command changed={2}" -f `
    $keyBefore.Exists.ToString().ToLowerInvariant(), $keyAfterInstall.Exists.ToString().ToLowerInvariant(),
    ("$($keyBefore.Command)" -cne "$($keyAfterInstall.Command)").ToString().ToLowerInvariant())

  Step '9/10 a launch through shell:AppsFolder'
  if (@(Get-PackageProcess).Count -ne 0) { Fail 'a packaged dilla-desktop is running before the launch' }
  Start-Process -FilePath 'explorer.exe' -ArgumentList "shell:AppsFolder\$aumid"
  $proc = Wait-Until 30 { Get-PackageProcess | Select-Object -First 1 }
  if (-not $proc) { Fail 'no dilla-desktop from the install location started within 30 s' }
  Start-Sleep -Seconds 10
  $proc.Refresh()
  if ($proc.HasExited) { Fail 'dilla-desktop exited within 10 s of its start' }
  Stop-Process -Id $proc.Id -Force
  if (-not $proc.WaitForExit(30000)) { Fail 'dilla-desktop did not stop within 30 s' }
  # The running app left it as it was, too (a weak check: a packaged process's HKCU writes may go to its private hive).
  $launchChange = Compare-DillaKeyState $keyAfterInstall (Get-DillaKeyState)
  if ($launchChange) { Fail "the launch changed the user classes' dilla: key ($launchChange): the app registered dilla: itself" }

  Write-Host 'msix-smoke: all checks passed'
} catch {
  $failed = $true
  if ("$($_.Exception.Message)".StartsWith('msix-smoke: ')) { throw }
  # A cmdlet's own error (New-SelfSignedCertificate, Import-Certificate, ...): its message can name a path, so only its type
  # and codes, under the check it broke.
  throw "msix-smoke: $($script:check): $(Get-Codes $_.Exception)"
} finally {
  $script:check = '10/10 cleanup'
  Write-Host "msix-smoke: $($script:check)"
  # Each unit in its own try/catch: one failure never skips the rest (above all the certificate removal), and a cleanup
  # error never replaces the first failure.
  $left = @()
  $password = $null
  try {
    foreach ($p in @(Get-PackageProcess)) { Stop-Process -Id $p.Id -Force; $null = $p.WaitForExit(30000) }
  } catch { $left += "stopping the packaged process failed ($(Get-Codes $_.Exception))" }
  if ($added) {
    try {
      foreach ($p in @(Get-AppxPackage -Name $name)) { Remove-AppxPackage -Package $p.PackageFullName }
    } catch { $left += "Remove-AppxPackage failed ($(Get-Codes $_.Exception))" }
    try {
      if (@(Get-AppxPackage -Name $name).Count -ne 0) { $left += 'the package is still installed' }
    } catch { $left += "Get-AppxPackage failed after the removal ($(Get-Codes $_.Exception))" }
  }
  if ($thumb) {
    foreach ($store in 'Cert:\LocalMachine\TrustedPeople', 'Cert:\CurrentUser\My') {
      $where = Split-Path $store -Leaf
      try {
        $item = Join-Path $store $thumb
        if (Test-Path -LiteralPath $item) {
          if ($where -eq 'My') { Remove-Item -LiteralPath $item -DeleteKey } else { Remove-Item -LiteralPath $item }
          if (Test-Path -LiteralPath $item) { $left += "the certificate is left in $where" }
        }
      } catch { $left += "removing the certificate from $where failed ($(Get-Codes $_.Exception))" }
    }
  }
  try {
    if (Test-Path -LiteralPath $work) {
      Remove-Item -LiteralPath $work -Recurse -Force
      if (Test-Path -LiteralPath $work) { $left += 'the work folder is left' }
    }
  } catch { $left += "deleting the work folder failed ($(Get-Codes $_.Exception))" }
  if ($left.Count -ne 0) {
    $message = "msix-smoke: 10/10 cleanup: $($left -join '; ')"
    # After a failed check the first failure stays the error; the cleanup's own failure is a warning beside it.
    if ($failed) { Write-Host "::warning::$message" } else { throw $message }
  }
}
