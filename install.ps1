# In a checkout, install a local debug build with bundled AI: .\install.ps1 --dev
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
$destination = Join-Path $installDir 'zfr.exe'
$workDir = Join-Path $env:USERPROFILE (".zfr-install-{0}" -f [guid]::NewGuid())
$fresh = Join-Path $workDir 'new'
$old = Join-Path $workDir 'old'
$stage = Join-Path $fresh 'self\zfr.exe'
try {
    foreach ($name in 'self', 'workspace', 'cache', 'ai') {
        [IO.Directory]::CreateDirectory((Join-Path $fresh $name)) | Out-Null
    }
    if ($dev) {
        $buildRoot = Join-Path $workDir 'build'
        Push-Location -LiteralPath $PSScriptRoot
        try {
            $rustcInfo = & rustc -vV
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            $target = $rustcInfo -match '^host: ' -replace '^host: ', '' | Select-Object -First 1
            if (!$target) { throw 'Could not determine the Rust host target.' }
            $prepareAi = Join-Path $PSScriptRoot 'scripts\prepare_ai.py'
            if (Get-Command py -CommandType Application -ErrorAction SilentlyContinue) {
                & py -3 $prepareAi $target
            } elseif (Get-Command python -CommandType Application -ErrorAction SilentlyContinue) {
                & python $prepareAi $target
            } else {
                throw 'Python 3 is required for --dev.'
            }
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            & cargo install --debug --locked --no-track --path . --root $buildRoot --bin zfr --target $target --features bundled-ai
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            [IO.File]::Move((Join-Path $buildRoot 'bin\zfr.exe'), $stage)
        } finally {
            Pop-Location
            if (Test-Path -LiteralPath $buildRoot) { Remove-Item -LiteralPath $buildRoot -Recurse -Force }
        }
    } elseif ($binary) {
        Copy-Item -LiteralPath $binary -Destination $stage
        $assetDir = Join-Path (Split-Path -Parent (Resolve-Path -LiteralPath $binary).Path) 'assets'
        if (Test-Path -LiteralPath $assetDir -PathType Container) {
            Copy-Item -LiteralPath $assetDir -Destination (Join-Path $fresh 'self\assets') -Recurse
        }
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

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $installDir) {
        $newPath = (@($installDir, $userPath) -ne '') -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }
    if (($env:Path -split ';') -notcontains $installDir) {
        $env:Path = "$installDir;$env:Path"
    }

    if ([IO.Directory]::Exists($rootDir)) {
        [IO.Directory]::Move($rootDir, $old)
    }
    try {
        [IO.Directory]::Move($fresh, $rootDir)
    } catch {
        if ([IO.Directory]::Exists($old) -and ![IO.Directory]::Exists($rootDir)) {
            [IO.Directory]::Move($old, $rootDir)
        }
        throw
    }
    if ([IO.Directory]::Exists($old)) {
        # rmdir handles read-only Git objects and unlinks directory junctions.
        Push-Location -LiteralPath $workDir
        try {
            & cmd.exe /d /c 'rmdir /s /q old'
            if ($LASTEXITCODE -ne 0) { throw "Cannot remove previous installation at $old" }
        } finally {
            Pop-Location
        }
    }
} finally {
    if ([IO.Directory]::Exists($workDir) -and ![IO.Directory]::Exists($old)) {
        Remove-Item -LiteralPath $workDir -Recurse -Force
    }
}
Write-Output "Installed $destination. Run zfr -h."
