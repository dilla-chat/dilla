# The pre-checks every Windows package runs on the release binary, shared by desktop-gpui-package-win.ps1 (the installer)
# and desktop-gpui-package-msix.ps1 (the Store package). Dot-sourced: it needs the caller's Fail and Invoke-Native.
#
# Assert-DillaReleaseBinary -Root <repo root> -Binary <resolved exe path> -Version <x.y.z-alpha.N>
#   1 no test-only code in the binary, 1b the exe carries its icon, 2 the static CRT, 2b the GUI subsystem,
#   3 --version names the release.
function Assert-DillaReleaseBinary {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Binary,
    [Parameter(Mandatory = $true)][string]$Version
  )
  $root = $Root
  # 1: no test-only code (the same byte check the Linux packages run), through the bash Git for Windows ships.
  $bash = Get-Command bash -ErrorAction SilentlyContinue
  if (-not $bash) { Fail 'bash (Git for Windows) not found; scripts/check-desktop-release-binary.sh needs it' }
  Invoke-Native 'check-desktop-release-binary.sh' { & $bash.Source (Join-Path $root 'scripts/check-desktop-release-binary.sh') ($Binary -replace '\\', '/') }

  # 1b: the exe carries its own icon (RT_GROUP_ICON id 1, embedded by dilla-desktop's build.rs). GPUI's window, the Start-menu
  # shortcut and Add/Remove Programs all read it from the exe, so a build without it ships a blank icon.
  $node = Get-Command node -ErrorAction SilentlyContinue
  if (-not $node) { Fail 'node not found; scripts/check-exe-icon.mjs needs it' }
  Invoke-Native 'check-exe-icon.mjs' { & $node.Source (Join-Path $root 'scripts/check-exe-icon.mjs') $Binary }

  # 2: the static CRT. LiveKit's libwebrtc links /MT, so a dynamic-CRT build would not link at all; the check is that the
  # result needs no Visual C++ redistributable on a clean machine.
  $dumpbin = $env:DILLA_DUMPBIN
  if (-not $dumpbin) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { Fail 'vswhere not found; set DILLA_DUMPBIN to dumpbin.exe' }
    $dumpbin = & $vswhere -latest -products '*' -find 'VC/Tools/MSVC/**/bin/Hostx64/x64/dumpbin.exe' | Select-Object -First 1
  }
  if (-not $dumpbin -or -not (Test-Path -LiteralPath $dumpbin)) { Fail 'dumpbin.exe not found' }
  $dependents = & $dumpbin /dependents $Binary
  if ($LASTEXITCODE -ne 0) { Fail "dumpbin /dependents failed (exit $LASTEXITCODE)" }
  $dependents | ForEach-Object { Write-Host $_ }
  if ($dependents -match '(?i)VCRUNTIME|MSVCP|api-ms-win-crt') { Fail "$Binary depends on the dynamic C runtime; build with RUSTFLAGS='-C target-feature=+crt-static'" }

  # 2b: a GUI program (main.rs's windows_subsystem): a console-subsystem binary opens a console window beside Dilla, and
  # closing it closes the app. The PE optional header's Subsystem field (offset 68, the same in PE32 and PE32+) must be
  # 2, IMAGE_SUBSYSTEM_WINDOWS_GUI; 3 is the console.
  $pe = [System.IO.File]::ReadAllBytes($Binary)
  $peOffset = [System.BitConverter]::ToInt32($pe, 0x3C)
  if ($pe[0] -ne 0x4D -or $pe[1] -ne 0x5A -or [System.BitConverter]::ToUInt32($pe, $peOffset) -ne 0x00004550) { Fail "$Binary is not a PE image" }
  $subsystem = [System.BitConverter]::ToUInt16($pe, $peOffset + 24 + 68)
  if ($subsystem -ne 2) { Fail "$Binary has PE subsystem $subsystem, not 2 (GUI): a console window would open beside Dilla" }
  Write-Host "desktop-gpui-package-win: PE subsystem $subsystem (GUI)"

  # 3: --version names this release ("Dilla <version> (<commit>)").
  # Through Start-Process -Wait and files: PowerShell's `& $Binary` does not wait for a GUI program, closes the pipe
  # early and leaves $LASTEXITCODE stale.
  $versionOut = [System.IO.Path]::GetTempFileName()
  $versionErr = [System.IO.Path]::GetTempFileName()
  try {
    $run = Start-Process -FilePath $Binary -ArgumentList '--version' -Wait -NoNewWindow -PassThru -RedirectStandardOutput $versionOut -RedirectStandardError $versionErr
    if ($run.ExitCode -ne 0) { Fail "$Binary --version failed (exit $($run.ExitCode)): $(Get-Content -Raw -LiteralPath $versionErr)" }
    $reported = "$(Get-Content -Raw -LiteralPath $versionOut)".Trim()
  } finally {
    Remove-Item -Force -LiteralPath $versionOut, $versionErr -ErrorAction SilentlyContinue
  }
  if ($reported -notmatch "^Dilla $([regex]::Escape($Version)) ") { Fail "--version says '$reported', not Dilla $Version" }
}
