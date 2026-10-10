<#
.SYNOPSIS
Stage the official llama.cpp llama-server for Windows x64 (CUDA 12 or Vulkan build) and its DLLs
for the Tauri bundle.

.DESCRIPTION
Output (git-ignored):
  app/src-tauri/binaries/llama-server-x86_64-pc-windows-msvc.exe   externalBin, installed as llama-server.exe
  app/src-tauri/binaries/windows/*.dll                            bundle.resources in tauri.windows.conf.json
  app/src-tauri/binaries/.llama-build-windows                     stamp: pinned build, variant, sha256, staged DLLs

On Windows, Tauri installs the sidecar and the resources next to the app's exe (and `tauri dev`
copies them next to target\debug\local-ai-harness-app.exe), so llama-server.exe finds its DLLs in
its own folder, and ggml finds its backends (ggml-cpu-*.dll, ggml-cuda.dll or ggml-vulkan.dll)
there too: it loads them from the executable's folder at run time.

The CUDA variant also stages NVIDIA's CUDA 12.4 runtime (cudart64_12.dll, cublas64_12.dll,
cublasLt64_12.dll, about 575 MB, redistributable under the CUDA EULA). It needs an NVIDIA driver
for CUDA 12.4 (551.61 or newer). The Vulkan variant is about 60 MB and runs on NVIDIA, AMD and
Intel GPUs with a Vulkan driver.

UNTESTED on a real Windows PC so far. See docs/WINDOWS.md.

.PARAMETER Variant
cuda (default) or vulkan.

.PARAMETER Force
Download and stage again even if the pinned build is already staged.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\fetch-llama-server.ps1
powershell -ExecutionPolicy Bypass -File scripts\fetch-llama-server.ps1 -Variant vulkan
#>
[CmdletBinding()]
param(
    [ValidateSet('cuda', 'vulkan')]
    [string]$Variant = 'cuda',
    [switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
# Windows PowerShell 5.1 downloads many times slower while it draws a progress bar.
$ProgressPreference = 'SilentlyContinue'

# Pinned official release (the same build as scripts/fetch-llama-server.sh). Change the build and
# every hash together; each hash is the sha256 of the asset (the GitHub release API lists it as
# the asset's "digest"). The cudart zip has no build number in its name but is attached to the
# same release.
$LlamaBuild = 'b11476'
$Assets = @{
    cuda   = @(
        @{ Name = "llama-$LlamaBuild-bin-win-cuda-12.4-x64.zip"; Sha256 = 'b30289b92274bb7e89200832f4bcfd9e731b716a4056d00b61440f623d4cc8e8' },
        @{ Name = 'cudart-llama-bin-win-cuda-12.4-x64.zip'; Sha256 = '8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6' }
    )
    vulkan = @(
        @{ Name = "llama-$LlamaBuild-bin-win-vulkan-x64.zip"; Sha256 = '5c71e7b749697da4a8d46e9ee55486845cbba27c9dfbecb4007f31ba6610d523' }
    )
}
$Triple = 'x86_64-pc-windows-msvc'
# Flags the engine passes (crates/harness-core/src/engine/mod.rs). The staged build must accept every one.
$RequiredFlags = @('-m', '--host', '--port', '-c', '-np', '-ngl', '--no-webui', '--mmproj', '--reasoning-format', '--cache-ram')
# DLLs llama-server.exe cannot run without; ggml-cpu-*.dll is checked separately.
$RequiredDlls = @('ggml.dll', 'ggml-base.dll', 'llama.dll', 'llama-common.dll', 'llama-server-impl.dll', 'mtmd.dll')
if ($Variant -eq 'cuda') {
    $RequiredDlls += @('ggml-cuda.dll', 'cudart64_12.dll', 'cublas64_12.dll', 'cublasLt64_12.dll')
} else {
    $RequiredDlls += @('ggml-vulkan.dll')
}

$Root = Split-Path -Parent $PSScriptRoot
$TauriDir = Join-Path $Root 'app\src-tauri'
$Conf = Join-Path $TauriDir 'tauri.windows.conf.json'
$Out = Join-Path $TauriDir 'binaries'
$Lib = Join-Path $Out 'windows'
$Bin = Join-Path $Out "llama-server-$Triple.exe"
$Stamp = Join-Path $Out '.llama-build-windows'

function Write-Log([string]$Message) { Write-Host "[fetch-llama-server] $Message" }
function Fail([string]$Message) { throw "[fetch-llama-server] error: $Message" }

# Runs a program with only the Windows folders on PATH, so a DLL the bundle lacks cannot be found
# elsewhere on this machine (the application folder is searched first anyway). Returns the exit
# code and stdout plus stderr, with CR removed so regex line anchors work.
function Invoke-Tool([string]$Exe, [string[]]$Arguments) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = ($Arguments -join ' ')
    $psi.WorkingDirectory = Split-Path -Parent $Exe
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.EnvironmentVariables['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $process = [System.Diagnostics.Process]::Start($psi)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEnd()
    $process.WaitForExit()
    [pscustomobject]@{ ExitCode = $process.ExitCode; Text = ($stdout.Result + $stderr) -replace "`r", '' }
}

function Get-Asset([string]$Name, [string]$Sha256, [string]$Dir) {
    $url = "https://github.com/ggml-org/llama.cpp/releases/download/$LlamaBuild/$Name"
    $file = Join-Path $Dir $Name
    Write-Log "downloading $Name"
    Write-Log "  $url"
    for ($attempt = 1; ; $attempt++) {
        try {
            Invoke-WebRequest -Uri $url -OutFile $file -UseBasicParsing
            break
        } catch {
            if ($attempt -ge 3) { Fail "download failed: $url ($($_.Exception.Message))" }
            Write-Log "download failed ($($_.Exception.Message)), retrying"
            Start-Sleep -Seconds (5 * $attempt)
        }
    }
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash.ToLowerInvariant()
    if ($got -ne $Sha256) { Fail "sha256 mismatch for ${url}: expected $Sha256, got $got" }
    Write-Log "sha256 verified: $got"
    $file
}

if ($env:OS -ne 'Windows_NT') { Fail 'Windows only' }
$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
if ($arch -ne 'AMD64') { Fail "x64 Windows only (this is $arch; the pinned assets are win x64)" }
if (-not (Test-Path -LiteralPath $Conf -PathType Leaf)) { Fail "missing $Conf" }
if (-not (Select-String -LiteralPath $Conf -SimpleMatch '"binaries/windows/*.dll"' -Quiet)) {
    Fail "bundle.resources in $Conf must map ""binaries/windows/*.dll"" to """" (next to the exe)"
}
# TLS 1.2 for Windows PowerShell 5.1 on older .NET defaults.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$pins = $Assets[$Variant]
$stampHead = "$LlamaBuild $Variant " + (($pins | ForEach-Object { $_.Sha256 }) -join ',')

# Fast path: the pinned build and variant are staged and every file is present.
if (-not $Force -and (Test-Path -LiteralPath $Stamp) -and (Test-Path -LiteralPath $Bin)) {
    $lines = @(Get-Content -LiteralPath $Stamp)
    if ($lines.Count -gt 1 -and $lines[0] -eq $stampHead) {
        $missing = @($lines | Select-Object -Skip 1 | Where-Object { $_ -and -not (Test-Path -LiteralPath (Join-Path $Lib $_)) })
        if ($missing.Count -eq 0) {
            Write-Log "llama.cpp $LlamaBuild ($Variant) already staged in $Out, nothing to do (-Force to redo)"
            exit 0
        }
    }
    Write-Log 'staged files are incomplete or from another build, staging again'
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("lah-llama-" + [Guid]::NewGuid().ToString('N'))
$check = Join-Path $Out '.check-windows'
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $extracted = Join-Path $work 'x'
    foreach ($pin in $pins) {
        $zip = Get-Asset $pin.Name $pin.Sha256 $work
        Expand-Archive -LiteralPath $zip -DestinationPath $extracted -Force
        Remove-Item -LiteralPath $zip
    }
    $serverExe = Join-Path $extracted 'llama-server.exe'
    if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) { Fail 'llama-server.exe is not in the zip' }

    # Every DLL except those only other llama.cpp tools load (llama-cli-impl.dll and friends).
    $dlls = @(Get-ChildItem -LiteralPath $extracted -Filter '*.dll' -File |
        Where-Object { $_.Name -notlike 'llama-*-impl.dll' -or $_.Name -eq 'llama-server-impl.dll' } |
        Sort-Object Name)
    $names = @($dlls | ForEach-Object { $_.Name })
    foreach ($required in $RequiredDlls) {
        if ($names -notcontains $required) { Fail "$required is not in the $Variant build" }
    }
    if (@($names | Where-Object { $_ -like 'ggml-cpu-*.dll' }).Count -eq 0) { Fail 'no CPU backend (ggml-cpu-*.dll) in the zip' }

    foreach ($path in @($Bin, $Lib, $Stamp)) {
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
    }
    New-Item -ItemType Directory -Path $Lib | Out-Null
    Copy-Item -LiteralPath $serverExe -Destination $Bin
    foreach ($dll in $dlls) { Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $Lib $dll.Name) }
    $mb = [math]::Round((($dlls | Measure-Object -Property Length -Sum).Sum) / 1MB)
    Write-Log "staged $($names.Count) DLLs ($mb MB): $($names -join ' ')"

    # Self-check in the installed layout: llama-server.exe and the DLLs in one folder, PATH limited
    # to Windows itself. Hard links where possible (the CUDA DLLs are over 1 GB).
    if (Test-Path -LiteralPath $check) { Remove-Item -LiteralPath $check -Recurse -Force }
    New-Item -ItemType Directory -Path $check | Out-Null
    $pairs = @(@{ From = $Bin; To = (Join-Path $check 'llama-server.exe') }) +
        @($names | ForEach-Object { @{ From = (Join-Path $Lib $_); To = (Join-Path $check $_) } })
    foreach ($pair in $pairs) {
        try {
            New-Item -ItemType HardLink -Path $pair.To -Value $pair.From | Out-Null
        } catch {
            Copy-Item -LiteralPath $pair.From -Destination $pair.To
        }
    }
    $checkExe = Join-Path $check 'llama-server.exe'

    $result = Invoke-Tool $checkExe @('--version')
    if ($result.ExitCode -ne 0) { Fail "staged llama-server does not start (exit $($result.ExitCode)): $($result.Text)" }
    $version = [regex]::Match($result.Text, '(?m)^version:.*$').Value.Trim()
    if (-not $version) { Fail "llama-server --version printed no version line: $($result.Text)" }
    Write-Log "layout check: $version"

    $help = (Invoke-Tool $checkExe @('--help')).Text
    foreach ($flag in $RequiredFlags) {
        if (-not [regex]::IsMatch($help, "(?m)(^|[ ,])$([regex]::Escape($flag))([ ,]|$)")) {
            Fail "llama.cpp $LlamaBuild does not accept $flag, which the engine passes"
        }
    }
    if ($help -notmatch '- deepseek:') { Fail "llama.cpp $LlamaBuild has no 'deepseek' reasoning format" }
    Write-Log "engine flags accepted: $($RequiredFlags -join ' ') (reasoning format deepseek)"

    # Informational: the devices this build sees here (CUDA0 or Vulkan0 on a PC with a GPU driver).
    $devices = (Invoke-Tool $checkExe @('--list-devices')).Text.Trim()
    Write-Log 'devices llama.cpp sees on this machine:'
    $devices -split "`r?`n" | ForEach-Object { Write-Host "    $_" }

    Set-Content -LiteralPath $Stamp -Encoding ASCII -Value (@($stampHead) + $names)
    Write-Log "done: $Bin and $Lib"
} finally {
    if (Test-Path -LiteralPath $check) { Remove-Item -LiteralPath $check -Recurse -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
