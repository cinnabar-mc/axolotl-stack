#requires -Version 7.0

function Get-BenchmarkExecutables([string]$Repo, [string]$Cache) {
    $Suffix = if ($IsWindows) { '.exe' } else { '' }
    # CARGO_TARGET_DIR is honoured so executables can be kept at paths that already
    # carry host-firewall rules (every server here binds 127.0.0.1 only).
    $TargetDir = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $Repo) } else { Join-Path $Repo 'target' }
    return @{
        rust = Join-Path $TargetDir "release/bench-compare$Suffix"
        cinnabar = Join-Path $(if ($env:CARGO_TARGET_DIR) { $TargetDir } else { Join-Path $PSScriptRoot 'cinnabar/target' }) "release/cinnabar-bench$Suffix"
        go = Join-Path $Cache "go-bench$Suffix"
    }
}

function Build-BenchmarkExecutables([hashtable]$Executables) {
    $CinnabarManifest = Join-Path $PSScriptRoot 'cinnabar/Cargo.toml'
    & git submodule update --init crates/valentine_gen/protocolgen
    if ($LASTEXITCODE) { throw 'Submodule initialization failed' }
    & cargo build --release -j 8 -p bench-compare
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    & cargo build --release -j 8 --manifest-path $CinnabarManifest --locked
    if ($LASTEXITCODE) { throw 'Cinnabar build failed' }
    Push-Location (Join-Path $PSScriptRoot 'go')
    try {
        & go build -p 8 -o $Executables.go .
        if ($LASTEXITCODE) { throw 'Go build failed' }
    } finally { Pop-Location }
}
