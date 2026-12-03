# In a checkout, install a local debug build: .\install.ps1 --dev
$ErrorActionPreference = 'Stop'
$binary = $null
$dev = $false
if ($args.Count -gt 0) {
    switch -Regex ($args[0]) {
        '^--?dev$' {
            if ($args.Count -ne 1) { throw 'Usage: install.ps1 --dev' }
            $dev = $true
        }
        '^--?binary$' {
            if ($args.Count -ne 2 -or !(Test-Path -LiteralPath $args[1] -PathType Leaf)) {
                throw 'Usage: install.ps1 --binary FILE'
            }
            $binary = $args[1]
        }
        default { throw 'Usage: install.ps1 [--binary FILE | --dev]' }
    }
}

$rootDir = Join-Path $env:USERPROFILE '.zfr'
$installDir = Join-Path $rootDir 'self'
foreach ($name in 'self', 'workspace', 'cache', 'ai') {
    [IO.Directory]::CreateDirectory((Join-Path $rootDir $name)) | Out-Null
}
$destination = Join-Path $installDir 'zfr.exe'
$stage = Join-Path $installDir ("zfr-{0}.tmp" -f [guid]::NewGuid())
try {
    if ($dev) {
        $buildRoot = "$stage.build"
        try {
            & cargo install --debug --locked --no-track --path $PSScriptRoot --root $buildRoot --bin zfr
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            [IO.File]::Move((Join-Path $buildRoot 'bin\zfr.exe'), $stage)
        } finally {
            if (Test-Path -LiteralPath $buildRoot) { Remove-Item -LiteralPath $buildRoot -Recurse -Force }
        }
    } elseif ($binary) {
        Copy-Item -LiteralPath $binary -Destination $stage
    } else {
        $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
        $arch = switch ($machine) {
            'AMD64' { 'x86_64' }
            'ARM64' { 'arm64' }
            default { throw "Unsupported CPU architecture: $machine" }
        }
        $url = "https://github.com/ixasync/zfr/releases/latest/download/zfr-windows-$arch.exe"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $stage
    }
    if ((Get-Item -LiteralPath $stage).Length -eq 0) { throw 'The binary is empty.' }
    if ([IO.File]::Exists($destination)) {
        $backup = "$stage.old"
        [IO.File]::Replace($stage, $destination, $backup)
        Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
    } else {
        [IO.File]::Move($stage, $destination)
    }
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage }
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $installDir) {
    $newPath = (@($installDir, $userPath) -ne '') -join ';'
    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
}
if (($env:Path -split ';') -notcontains $installDir) {
    $env:Path = "$installDir;$env:Path"
}
Write-Output "Installed $destination. Run zfr -h."
