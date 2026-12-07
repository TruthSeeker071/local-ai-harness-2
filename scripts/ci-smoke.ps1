<#
.SYNOPSIS
End-to-end smoke test of the command line app and the brain tool on one small GGUF chat model.
For CI (Windows) and for local use. scripts/ci-smoke.sh is the same for macOS and Linux.

.DESCRIPTION
Needs the staged sidecars (scripts\fetch-llama-server.ps1, which also runs build-brain.ps1) and the
command line app (cargo build -p harness-cli; this script builds it when target\debug\harness2.exe
is missing). Overrides: $env:HARNESS2, $env:LAH_LLAMA_SERVER, $env:LAH_BRAIN.

Everything runs in a fresh temporary data folder (LAH_DATA_DIR), deleted at the end, with
llama-server.exe, lah-brain.exe and every DLL copied into one folder, as the installer lays them out.
Every step prints PASS or FAIL; the exit code is 1 when any step failed.

.PARAMETER ModelPath
A small GGUF chat model file.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\ci-smoke.ps1 C:\models\qwen-small.gguf
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$ModelPath
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath $ModelPath -PathType Leaf)) {
    Write-Host 'usage: scripts\ci-smoke.ps1 C:\path\to\small-model.gguf'
    exit 2
}
$Model = (Resolve-Path -LiteralPath $ModelPath).ProviderPath

$Work = Join-Path ([IO.Path]::GetTempPath()) ("lah-smoke-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Work | Out-Null
$Failed = $false

# Runs a program, waits, and returns its exit code and stdout plus stderr (CR removed). The
# optional $StdinFile is sent to its standard input as raw bytes. Never opens a console window.
function Invoke-Capture([string]$Exe, [string[]]$Arguments, [string]$StdinFile) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    # Quote every argument: model paths and messages hold spaces.
    $psi.Arguments = (($Arguments | ForEach-Object { '"' + ($_ -replace '"', '\"') + '"' }) -join ' ')
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = [bool]$StdinFile
    $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [System.Diagnostics.Process]::Start($psi)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if ($StdinFile) {
        $bytes = [IO.File]::ReadAllBytes($StdinFile)
        $process.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
        $process.StandardInput.BaseStream.Close()
    }
    $process.WaitForExit()
    [pscustomobject]@{ ExitCode = $process.ExitCode; Text = (($stdout.Result + $stderr.Result) -replace "`r", '') }
}

function Write-Pass([string]$Name) { Write-Host "PASS  $Name" }
function Write-Fail([string]$Name, [string]$Output) {
    Write-Host "FAIL  $Name"
    if ($Output) {
        @($Output -split "`n" | Where-Object { $_.Trim() } | Select-Object -Last 12) | ForEach-Object { Write-Host "        $_" }
    }
    $script:Failed = $true
}

try {
    # Install layout: sidecars and DLLs in one folder.
    $bin = Join-Path $Root 'app\src-tauri\binaries'
    $layout = Join-Path $Work 'layout'
    New-Item -ItemType Directory -Path $layout | Out-Null
    $triple = 'x86_64-pc-windows-msvc'
    foreach ($pair in @(@("llama-server-$triple.exe", 'llama-server.exe'), @("lah-brain-$triple.exe", 'lah-brain.exe'))) {
        $from = Join-Path $bin $pair[0]
        if (-not (Test-Path -LiteralPath $from)) { throw "missing $from; run scripts\fetch-llama-server.ps1 first" }
        Copy-Item -LiteralPath $from -Destination (Join-Path $layout $pair[1])
    }
    foreach ($dll in (Get-ChildItem -LiteralPath (Join-Path $bin 'windows') -Filter '*.dll' -File)) {
        Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $layout $dll.Name)
    }
    if (-not $env:LAH_LLAMA_SERVER) { $env:LAH_LLAMA_SERVER = Join-Path $layout 'llama-server.exe' }
    if (-not $env:LAH_BRAIN) { $env:LAH_BRAIN = Join-Path $layout 'lah-brain.exe' }
    $env:LAH_DATA_DIR = Join-Path $Work 'data'
    New-Item -ItemType Directory -Path $env:LAH_DATA_DIR | Out-Null

    $harness2 = $env:HARNESS2
    if (-not $harness2) { $harness2 = Join-Path $Root 'target\debug\harness2.exe' }
    if (-not (Test-Path -LiteralPath $harness2)) {
        Write-Host 'building harness2 ...'
        Push-Location $Root
        try {
            & cargo build -q -p harness-cli
            if ($LASTEXITCODE -ne 0) { throw 'cargo build -p harness-cli failed' }
        } finally { Pop-Location }
    }

    Write-Host "== smoke test on $(Split-Path -Leaf $Model) =="
    Write-Host "   llama-server: $env:LAH_LLAMA_SERVER"
    Write-Host "   lah-brain:    $env:LAH_BRAIN"
    # The processor decides which ggml-cpu DLL llama.cpp loads; a crash that depends on it
    # (the AMX one on some Intel Xeon machines) can only be traced with this line in the log.
    Write-Host "   processor:    $((Get-CimInstance Win32_Processor | Select-Object -First 1).Name)"

    # 1. scan
    $r = Invoke-Capture $harness2 @('scan') $null
    if ($r.ExitCode -eq 0 -and $r.Text.Trim()) { Write-Pass 'scan' } else { Write-Fail 'scan' $r.Text }

    # 2. add the model the user brings
    $r = Invoke-Capture $harness2 @('add-model', $Model, '--name', 'CI model', '--yes') $null
    if ($r.ExitCode -eq 0) { Write-Pass 'add-model' } else { Write-Fail 'add-model' $r.Text }

    # 3. it is listed, with an id that starts with my-
    $modelId = ''
    $r = Invoke-Capture $harness2 @('models') $null
    if ($r.ExitCode -eq 0) {
        $m = [regex]::Match($r.Text, '\bmy-[A-Za-z0-9._-]+')
        if ($m.Success) { $modelId = $m.Value }
    }
    if ($modelId) { Write-Pass "models lists the new model ($modelId)" } else { Write-Fail 'models lists the new model (no id starting with my-)' $r.Text }

    # 4. test-model
    $r = if ($modelId) { Invoke-Capture $harness2 @('test-model', $modelId) $null } else { [pscustomobject]@{ ExitCode = 1; Text = 'no model id' } }
    if ($r.ExitCode -eq 0) { Write-Pass "test-model $modelId" } else { Write-Fail "test-model $modelId" $r.Text }

    # 5. run: a non-empty answer
    $r = Invoke-Capture $harness2 @('run', 'Reply with the single word: ready', '--solo') $null
    if ($r.ExitCode -eq 0 -and $r.Text.Trim()) { Write-Pass 'run prints an answer' } else { Write-Fail 'run prints an answer' $r.Text }

    # 6. xray lists the nine steps
    $r = Invoke-Capture $harness2 @('xray', 'What is the capital of France?', '--solo') $null
    $steps = @($r.Text -split "`n" | Where-Object { $_.StartsWith('> ') }).Count
    if ($r.ExitCode -eq 0 -and $steps -ge 9 -and $r.Text.Contains('X-RAY OF THIS ANSWER') -and $r.Text.Contains('1. How it decided')) {
        Write-Pass "xray lists the nine steps ($steps step lines)"
    } else {
        Write-Fail "xray lists the nine steps (found $steps step lines)" $r.Text
    }

    # 7 and 8. the brain tool directly, with the request shapes of docs\brain-evidence
    $evidence = Join-Path $Root 'docs\brain-evidence'
    $scanReq = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $evidence 'scan-france.request.json') | ConvertFrom-Json
    $scanReq.model_path = $Model
    $scanFile = Join-Path $Work 'scan.request.json'
    [IO.File]::WriteAllText($scanFile, ($scanReq | ConvertTo-Json -Depth 20), (New-Object Text.UTF8Encoding($false)))
    $r = Invoke-Capture $env:LAH_BRAIN @('scan') $scanFile
    if ($r.ExitCode -eq 0 -and $r.Text.Contains('"layers"')) { Write-Pass 'brain scan returns layers' } else { Write-Fail "brain scan returns layers (exit code $($r.ExitCode))" $r.Text }

    $dialReq = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $evidence 'dial-cheerful-gloomy.request.json') | ConvertFrom-Json
    $dialOut = Join-Path $Work 'dial.gguf'
    $dialReq.model_path = $Model
    $dialReq.out_path = $dialOut
    $dialFile = Join-Path $Work 'dial.request.json'
    [IO.File]::WriteAllText($dialFile, ($dialReq | ConvertTo-Json -Depth 20), (New-Object Text.UTF8Encoding($false)))
    $r = Invoke-Capture $env:LAH_BRAIN @('steer') $dialFile
    if ($r.ExitCode -eq 0 -and $r.Text.Contains('"layer_strength"') -and (Test-Path -LiteralPath $dialOut) -and (Get-Item -LiteralPath $dialOut).Length -gt 0) {
        Write-Pass 'brain dial build returns layers and saves the dial file'
    } else {
        Write-Fail "brain dial build returns layers and saves the dial file (exit code $($r.ExitCode))" $r.Text
    }

    # 9. The app trusts the brain tool's exit code, so a crash while the tool shuts down would turn
    # a finished scan into an error. Run the scan ten more times and look only at how each ends.
    $bad = @()
    for ($i = 1; $i -le 10; $i++) {
        $r = Invoke-Capture $env:LAH_BRAIN @('scan') $scanFile
        $whole = $r.Text.Contains('"layers"')
        if ($r.ExitCode -ne 0 -or -not $whole) {
            $bad += ('run {0}: exit code {1} (0x{1:X8}), result {2}' -f $i, $r.ExitCode, $(if ($whole) { 'complete' } else { 'missing' }))
        }
    }
    if ($bad.Count -eq 0) {
        Write-Pass 'brain scan ends cleanly 10 times in a row'
    } else {
        Write-Fail "brain scan ends cleanly 10 times in a row ($($bad.Count) of 10 did not)" ($bad -join "`n")
    }
} catch {
    Write-Fail 'smoke test setup' ($_.Exception.Message)
} finally {
    # Nothing of ours may keep a file in the folder open; stop any engine still running from it.
    Get-Process -Name 'llama-server' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($Work, [StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $Work -Recurse -Force -ErrorAction SilentlyContinue
}

if ($Failed) {
    Write-Host 'SMOKE TEST FAILED'
    exit 1
}
Write-Host 'SMOKE TEST PASSED'
