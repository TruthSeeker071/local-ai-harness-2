<#
.SYNOPSIS
Build the brain scan and brain dial tool (native/lah-brain) for Windows x64.

.DESCRIPTION
Output (git-ignored):
  app/src-tauri/binaries/lah-brain-x86_64-pc-windows-msvc.exe  externalBin, installed as lah-brain.exe
  app/src-tauri/binaries/.lah-brain-build-windows              stamp: hash of the sources and the staged llama.cpp build

Run scripts\fetch-llama-server.ps1 first (it calls this script at its end). The official llama.cpp
Windows zips ship the DLLs (llama.dll, ggml.dll, ggml-base.dll, ggml-cpu-*.dll) but no import
libraries (.lib), so this script makes them: for each DLL it lists the exported names with
dumpbin /exports, writes a .def file and turns it into an import library with lib /def.
Then it compiles native/lah-brain/lah-brain.cpp (headers for the pinned build are in
native/lah-brain/include) with the MSVC compiler (cl) and links the four import libraries:

  llama.dll          the model and the engine
  ggml.dll           loads the backends at run time (ggml_backend_load_all)
  ggml-base.dll      tensors, GGUF files, type conversion
  ggml-cpu-x64.dll   the CPU number routines (ggml_cpu_init, ggml_get_type_traits_cpu); every
                     ggml-cpu-*.dll exports the same names, the plain x64 one is on every PC

The tool looks for the backend DLLs in its own folder at run time, so lah-brain.exe sits next to
llama-server.exe and the DLLs (the install folder). The self-check at the end runs the built tool
from such a folder with a PATH that holds only the Windows folders.

MSVC is found with vswhere (Visual Studio or Build Tools with the "Desktop development with C++"
workload, component Microsoft.VisualStudio.Component.VC.Tools.x86.x64). If cl is already on the
PATH (a Developer PowerShell), that one is used.

UNTESTED on a real Windows PC so far; CI (.github/workflows/ci.yml) runs it. See docs/WINDOWS.md.

.PARAMETER Force
Build again even when the stamp says the binary is current.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\build-brain.ps1
#>
[CmdletBinding()]
param(
    [switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Triple = 'x86_64-pc-windows-msvc'
# DLLs the tool links (import libraries are made from them), and the file the stamp lists.
$LinkDlls = @('llama.dll', 'ggml.dll', 'ggml-base.dll', 'ggml-cpu-x64.dll')

$Root = Split-Path -Parent $PSScriptRoot
$SrcDir = Join-Path $Root 'native\lah-brain'
$Src = Join-Path $SrcDir 'lah-brain.cpp'
$OutDir = Join-Path $Root 'app\src-tauri\binaries'
$Lib = Join-Path $OutDir 'windows'
$Out = Join-Path $OutDir "lah-brain-$Triple.exe"
$Stamp = Join-Path $OutDir '.lah-brain-build-windows'
$LlamaStamp = Join-Path $OutDir '.llama-build-windows'

function Write-Log([string]$Message) { Write-Host "[build-brain] $Message" }
function Fail([string]$Message) { throw "[build-brain] error: $Message" }

# Runs a program, returns its exit code and stdout plus stderr with CR removed. PATH can be
# replaced (the self-check limits it to the Windows folders).
function Invoke-Tool([string]$Exe, [string[]]$Arguments, [string]$WorkDir, [string]$Path) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = ($Arguments -join ' ')
    $psi.WorkingDirectory = $WorkDir
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    if ($Path) { $psi.EnvironmentVariables['PATH'] = $Path }
    $process = [System.Diagnostics.Process]::Start($psi)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEnd()
    $process.WaitForExit()
    [pscustomobject]@{ ExitCode = $process.ExitCode; Text = ($stdout.Result + $stderr) -replace "`r", '' }
}

if ($env:OS -ne 'Windows_NT') { Fail 'Windows only' }
$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
if ($arch -ne 'AMD64') { Fail "x64 Windows only (this is $arch)" }
if (-not (Test-Path -LiteralPath $Src -PathType Leaf)) { Fail "missing $Src" }
foreach ($name in $LinkDlls) {
    if (-not (Test-Path -LiteralPath (Join-Path $Lib $name) -PathType Leaf)) {
        Fail "missing $(Join-Path $Lib $name); run scripts\fetch-llama-server.ps1 first"
    }
}

# Fast path: same sources, same staged llama.cpp build, binary present.
$hashInputs = @($Src, $PSCommandPath) + @(Get-ChildItem -LiteralPath (Join-Path $SrcDir 'include') -Filter '*.h' -File | Sort-Object Name | ForEach-Object { $_.FullName })
if (Test-Path -LiteralPath $LlamaStamp) { $hashInputs += $LlamaStamp }
$sha = [System.Security.Cryptography.SHA256]::Create()
$want = ''
foreach ($file in $hashInputs) {
    $want += (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash
}
$want = ([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::ASCII.GetBytes($want))) -replace '-', '').ToLowerInvariant()
if (-not $Force -and (Test-Path -LiteralPath $Out) -and (Test-Path -LiteralPath $Stamp)) {
    if ((Get-Content -LiteralPath $Stamp -Raw).Trim() -eq $want) {
        Write-Log "$Out is current, nothing to do (-Force to rebuild)"
        exit 0
    }
}

# Finds MSVC and loads its x64 build environment (cl, link, lib, dumpbin, INCLUDE, LIB) into this
# process. Does nothing when cl is already usable.
function Enter-MsvcEnvironment {
    if ((Get-Command cl.exe -ErrorAction SilentlyContinue) -and (Get-Command dumpbin.exe -ErrorAction SilentlyContinue) -and
        (Get-Command lib.exe -ErrorAction SilentlyContinue) -and $env:INCLUDE) {
        Write-Log 'using the MSVC environment already loaded in this shell'
        return
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) {
        Fail 'vswhere.exe not found: install Visual Studio 2022 or Build Tools with the "Desktop development with C++" workload'
    }
    $install = (& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1)
    if (-not $install) {
        Fail 'no Visual Studio with the C++ x64 tools found: add the "Desktop development with C++" workload'
    }
    $devCmd = Join-Path $install 'Common7\Tools\VsDevCmd.bat'
    if (-not (Test-Path -LiteralPath $devCmd)) { Fail "missing $devCmd" }
    Write-Log "using MSVC from $install"
    # Run the batch file in cmd and copy the environment it leaves behind into this process. A
    # small .cmd file avoids the quoting rules of cmd /c with a path that holds spaces.
    $envBat = Join-Path ([IO.Path]::GetTempPath()) ("lah-vsenv-" + [Guid]::NewGuid().ToString('N') + '.cmd')
    Set-Content -LiteralPath $envBat -Encoding ASCII -Value @('@echo off', "call `"$devCmd`" -no_logo -arch=amd64 -host_arch=amd64 >nul", 'set')
    try {
        $lines = & cmd.exe /d /c $envBat
    } finally {
        Remove-Item -LiteralPath $envBat -Force -ErrorAction SilentlyContinue
    }
    foreach ($line in $lines) {
        $i = $line.IndexOf('=')
        if ($i -gt 0) {
            [Environment]::SetEnvironmentVariable($line.Substring(0, $i), $line.Substring($i + 1), 'Process')
        }
    }
    foreach ($tool in @('cl.exe', 'dumpbin.exe', 'lib.exe')) {
        if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { Fail "$tool is not on the PATH after VsDevCmd.bat" }
    }
}
Enter-MsvcEnvironment

$work = Join-Path ([IO.Path]::GetTempPath()) ("lah-brain-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    # 1. Import libraries from the DLLs (the release zips ship none).
    $libs = @()
    foreach ($name in $LinkDlls) {
        $dll = Join-Path $Lib $name
        $base = [IO.Path]::GetFileNameWithoutExtension($name)
        $dump = (& dumpbin.exe /nologo /exports $dll) -join "`n"
        if ($LASTEXITCODE -ne 0) { Fail "dumpbin /exports $name failed" }
        # Export table rows: ordinal, hint, RVA (absent for a forwarded export), name.
        $exports = @([regex]::Matches($dump, '(?m)^\s+\d+\s+[0-9A-Fa-f]+\s+(?:[0-9A-Fa-f]{8}\s+)?([A-Za-z_?@$][\w?@$]*)') |
            ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique)
        if ($exports.Count -lt 5) { Fail "found only $($exports.Count) exports in $name; dumpbin output:`n$dump" }
        $def = Join-Path $work "$base.def"
        Set-Content -LiteralPath $def -Encoding ASCII -Value (@("LIBRARY $name", 'EXPORTS') + ($exports | ForEach-Object { "  $_" }))
        $importLib = Join-Path $work "$base.lib"
        $result = Invoke-Tool (Get-Command lib.exe).Source @('/nologo', "/def:`"$def`"", '/machine:x64', "/out:`"$importLib`"") $work $null
        if ($result.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $importLib)) { Fail "lib /def for $name failed: $($result.Text)" }
        Write-Log "import library for $name ($($exports.Count) exports)"
        $libs += $importLib
    }

    # 2. Compile and link. /MD: the C++ runtime as a DLL (the Visual C++ Redistributable, the same
    # one llama.cpp's own DLLs need). /utf-8: source and messages are UTF-8.
    $exe = Join-Path $work 'lah-brain.exe'
    $cl = (Get-Command cl.exe).Source
    $clArgs = @('/nologo', '/std:c++17', '/EHsc', '/O2', '/MD', '/utf-8', '/W3', '/DNOMINMAX', '/DWIN32_LEAN_AND_MEAN',
        "/I`"$(Join-Path $SrcDir 'include')`"", "/Fo`"$(Join-Path $work 'lah-brain.obj')`"", "/Fe`"$exe`"", "`"$Src`"", '/link', '/INCREMENTAL:NO') + ($libs | ForEach-Object { "`"$_`"" })
    Write-Log 'compiling native\lah-brain\lah-brain.cpp with MSVC'
    $result = Invoke-Tool $cl $clArgs $work $null
    if ($result.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $exe)) { Fail "compiling lah-brain failed:`n$($result.Text)" }
    $warnings = @($result.Text -split "`n" | Where-Object { $_ -match 'warning' })
    if ($warnings.Count -gt 0) { Write-Log "compiler warnings:`n  $($warnings -join "`n  ")" }

    # 3. Self-check in the installed layout: lah-brain.exe and every staged DLL in one folder, PATH
    # limited to Windows itself, so a DLL the bundle lacks cannot be found elsewhere on this PC.
    $check = Join-Path $work 'check'
    New-Item -ItemType Directory -Path $check | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $check 'lah-brain.exe')
    foreach ($dll in (Get-ChildItem -LiteralPath $Lib -Filter '*.dll' -File)) {
        try {
            New-Item -ItemType HardLink -Path (Join-Path $check $dll.Name) -Value $dll.FullName | Out-Null
        } catch {
            Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $check $dll.Name)
        }
    }
    $limited = "$env:SystemRoot\System32;$env:SystemRoot"
    $checkExe = Join-Path $check 'lah-brain.exe'
    $result = Invoke-Tool $checkExe @('--version') $check $limited
    if ($result.ExitCode -ne 0) {
        Fail "lah-brain does not start in the install layout (exit $($result.ExitCode)); a missing DLL or the Visual C++ runtime is the usual cause: $($result.Text)"
    }
    $version = $result.Text.Trim()
    if ($version -notmatch '^lah-brain ') { Fail "lah-brain --version printed: $version" }
    # A bad request must come back as JSON on stdout, exit code 1 (checks binary stdin, stdout and the JSON path).
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $checkExe
    $psi.Arguments = 'scan'
    $psi.WorkingDirectory = $check
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.EnvironmentVariables['PATH'] = $limited
    $process = [System.Diagnostics.Process]::Start($psi)
    $process.StandardInput.Write('{"model_path":"C:\\no\\such\\model.gguf","text":"hi"}')
    $process.StandardInput.Close()
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $null = $process.StandardError.ReadToEnd()
    $process.WaitForExit()
    $json = $stdout.Result.Trim()
    if ($process.ExitCode -ne 1 -or $json -notmatch '"error"') {
        Fail "lah-brain did not answer a bad request with an error (exit $($process.ExitCode)): $json"
    }
    Write-Log "install layout check: $version; a bad request gives a JSON error"

    # 4. Publish.
    if (Test-Path -LiteralPath $Out) { Remove-Item -LiteralPath $Out -Force }
    Copy-Item -LiteralPath $exe -Destination $Out
    Set-Content -LiteralPath $Stamp -Encoding ASCII -Value $want
    Write-Log "built $Out ($([math]::Round((Get-Item -LiteralPath $Out).Length / 1KB)) KB)"
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
