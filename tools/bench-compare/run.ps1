#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('all', 'codec', 'nethernet')][string]$Area = 'all',
    [ValidateRange(3, 99)][int]$Rounds = 5,
    [ValidateRange(1, 100000)][int]$Count = 100,
    [ValidateRange(1, 100000)][int]$SplitCount = 10,
    [ValidateRange(1, 256)][int]$GoCpu = 4,
    [string]$Output = (Join-Path $PSScriptRoot 'results'),
    [switch]$SkipBuild,
    [ValidateRange(0, 63)][int]$Processor = 2
)
$ErrorActionPreference = 'Stop'
if ($Area -ne 'codec') {
    & (Join-Path $PSScriptRoot 'nethernet-run.ps1') -Rounds $Rounds -Count $Count -SplitCount $SplitCount -Output $Output -SkipBuild:$SkipBuild
    if ($Area -eq 'nethernet') { return }
}
Set-StrictMode -Version Latest
$Repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$Cache = [IO.Path]::GetFullPath($Output)
New-Item -ItemType Directory -Force $Cache | Out-Null
$Output = Join-Path $Cache ('run-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $Output | Out-Null
Write-Host "Raw evidence: $Output"
if (!(Get-Command go -ErrorAction SilentlyContinue) -and (Test-Path 'C:/Program Files/Go/bin/go.exe')) {
    $env:PATH = 'C:\Program Files\Go\bin;' + $env:PATH
}
$env:GOMAXPROCS = "$GoCpu"
$env:TOKIO_WORKER_THREADS = "$GoCpu"
. (Join-Path $PSScriptRoot 'build.ps1')
$Executables = Get-BenchmarkExecutables $Repo $Cache
# Pin the parent before spawning: child processes inherit the mask, with no
# unpinned startup window. Logical CPU 2 is a P-core on the measured i9-14900HX.
$ParentProcess = [Diagnostics.Process]::GetCurrentProcess()
$OldAffinity = $ParentProcess.ProcessorAffinity
$Affinity = [IntPtr]([long]1 -shl $Processor)
function Start-Runner([string]$Exe, [string[]]$Arguments, [string]$Cwd) {
    $ParentProcess.ProcessorAffinity = $Affinity
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Exe
    $info.WorkingDirectory = $Cwd
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($a in $Arguments) { $info.ArgumentList.Add($a) }
    $p = [Diagnostics.Process]::new()
    $p.StartInfo = $info
    if (!$p.Start()) { throw "Cannot start $Exe" }
    $stdout = $p.StandardOutput.ReadToEndAsync()
    return @{ Process = $p; Out = $stdout; Err = $p.StandardError.ReadToEndAsync() }
}
function Finish-Runner($Job, [string]$Log, [int]$Seconds = 600) {
    if (!$Job.Process.WaitForExit($Seconds * 1000)) {
        $Job.Process.Kill($true)
        $Job.Process.WaitForExit()
        throw "Timeout: $Log"
    }
    $stdout = $Job.Out.GetAwaiter().GetResult()
    $stderr = $Job.Err.GetAwaiter().GetResult()
    [IO.File]::WriteAllText($Log + '.jsonl', $stdout)
    [IO.File]::WriteAllText($Log + '.stderr.log', $stderr)
    if ($Job.Process.ExitCode -ne 0) { throw "Exit $($Job.Process.ExitCode): $Log`n$stderr" }
    return $stdout
}
Push-Location $Repo
try {
    # Reserve this workstation's logical CPUs 16..31 for compilation.
    # Children inherit affinity before startup; Cargo also caps parallel jobs.
    $ParentProcess.ProcessorAffinity = [IntPtr]4294901760
    if ($Area -eq 'codec' -and !$SkipBuild) { Build-BenchmarkExecutables $Executables }
    $ParentProcess.ProcessorAffinity = $Affinity
    # Turbo boost changes absolute timings; a maximum processor state below 100% disables it.
    $maxProcessorState = 'not recorded (non-Windows)'
    if ($IsWindows) {
        $powercfg = (& powercfg /query SCHEME_CURRENT SUB_PROCESSOR PROCTHROTTLEMAX | Out-String)
        if ($powercfg -notmatch 'Current AC Power Setting Index:\s*0x([0-9a-fA-F]+)') { throw 'Could not read the maximum processor state from powercfg' }
        $maxProcessorState = "$([Convert]::ToInt32($Matches[1], 16))%"
    }
    $meta = @{
        max_processor_state_ac = $maxProcessorState
        utc = [DateTime]::UtcNow.ToString('o'); rounds = $Rounds; count = $Count; go_cpu = $GoCpu
        os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
        architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        processors = [Environment]::ProcessorCount
        cpu = $env:PROCESSOR_IDENTIFIER
        rust_workers = $GoCpu
        rust_release_profile = 'opt-level=3; lto=thin; codegen-units=16; strip=true (both Rust executables)'
        build_affinity_logical_cpus = if ($Area -eq 'all') { @(24..31) } else { @(16..31) }
        build_jobs = 8
        rust = (& rustc --version | Out-String).Trim(); go = (& go version | Out-String).Trim()
        commit = (& git rev-parse HEAD | Out-String).Trim()
        corpus_commit = (& git -C crates/valentine_gen/protocolgen rev-parse HEAD | Out-String).Trim()
        affinity_logical_cpu = $Processor
        cinnabar_bedrock_net_commit = '0eaf6d4cb38ac1b52328815302c0964645150d17'
        conditions = "Shared Windows workstation. Codec and batch jobs inherit affinity to logical CPU $Processor."
    }
    $meta | ConvertTo-Json | Set-Content (Join-Path $Output 'metadata.json')
    foreach ($round in 1..$Rounds) {
        $order = switch (($round - 1) % 3) {
            0 { @('rust','cinnabar','go') }
            1 { @('go','cinnabar','rust') }
            2 { @('cinnabar','rust','go') }
        }
        foreach ($side in $order) {
            $exe = $Executables[$side]
            foreach ($workload in @('codec', 'batch')) {
                Write-Host "Round $round/$Rounds $side $workload"
                $job = Start-Runner $exe @($workload) $Repo
                Finish-Runner $job (Join-Path $Output "$round-$side-$workload") | Out-Null
            }
        }
    }
    & python (Join-Path $PSScriptRoot 'report.py') $Output (Join-Path $PSScriptRoot 'report.md')
    if ($LASTEXITCODE) { throw 'Report generation failed' }
} finally {
    Pop-Location
    $ParentProcess.ProcessorAffinity = $OldAffinity
}
