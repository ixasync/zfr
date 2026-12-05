# In a checkout, install a local debug build with bundled AI and MKL: .\install.ps1 --dev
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
        $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
        if ($machine -ne 'AMD64') { throw "Development builds require x86_64 Windows for MKL; detected $machine" }
        $buildRoot = Join-Path $workDir 'build'
        Push-Location -LiteralPath $PSScriptRoot
        try {
            & cargo install -vv --debug --locked --no-track --path . --root $buildRoot --bin zfr --features bundled-ai,mkl
            if ($LASTEXITCODE -ne 0) { throw 'MKL development build failed; the existing zfr installation was not replaced.' }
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
        $variant = ''
        if ($arch -eq 'x86_64') {
            $detector = Join-Path $workDir 'zfr-cpu-check.exe'
            $detectorUrl = 'https://github.com/ixasync/zfr/releases/latest/download/zfr-cpu-check-windows-x86_64.exe'
            $checksum = Join-Path $workDir 'zfr-cpu-check.sha256'
            $checksumUrl = 'https://github.com/ixasync/zfr/releases/latest/download/zfr-cpu-check-windows-x86_64.sha256'
            & curl.exe --fail --location --silent --show-error --retry 3 --output $detector $detectorUrl
            $detectorDownloaded = $LASTEXITCODE -eq 0
            & curl.exe --fail --location --silent --show-error --retry 3 --output $checksum $checksumUrl
            if ($detectorDownloaded -and $LASTEXITCODE -eq 0) {
                $expected = (Get-Content -LiteralPath $checksum -Raw).Trim().Split(' ')[0]
                $actual = (Get-FileHash -LiteralPath $detector -Algorithm SHA256).Hash
            } else {
                $expected = ''
                $actual = ''
            }
            if ($expected -match '^[0-9a-fA-F]{64}$' -and $expected -eq $actual) {
                try {
                    $detected = & $detector
                    if ($LASTEXITCODE -eq 0 -and $detected -eq 'avx2') { $variant = '-avx2' }
                } catch {
                    $variant = ''
                }
            }
        }
        $url = "https://github.com/ixasync/zfr/releases/latest/download/zfr-windows-$arch$variant.exe"
        & curl.exe --fail --location --silent --show-error --retry 3 --output $stage $url
        if ($LASTEXITCODE -ne 0 -and $variant) {
            $variant = ''
            $url = "https://github.com/ixasync/zfr/releases/latest/download/zfr-windows-$arch.exe"
            Remove-Item -LiteralPath $stage -ErrorAction SilentlyContinue
            & curl.exe --fail --location --silent --show-error --retry 3 --output $stage $url
        }
        if ($LASTEXITCODE -ne 0) { throw "Cannot download $url" }
        Write-Output "Selected $(if ($variant) { $variant.TrimStart('-') } else { 'generic' }) binary for Windows $arch."
    }
    if ((Get-Item -LiteralPath $stage).Length -eq 0) { throw 'The binary is empty.' }

    $settings = Join-Path $fresh 'ai\settings.toml'
    $existingSettings = Join-Path $rootDir 'ai\settings.toml'
    if (Test-Path -LiteralPath $existingSettings -PathType Leaf) {
        Copy-Item -LiteralPath $existingSettings -Destination $settings
    } else {
        $physical = 0
        try {
            $physical = [int]((Get-CimInstance -ClassName Win32_Processor | Measure-Object -Property NumberOfCores -Sum).Sum)
        } catch { }
        $available = [Environment]::ProcessorCount
        if ($physical -lt 1) { $physical = $available }
        $threads = [Math]::Max(1, [Math]::Min($physical, $available))
        [IO.File]::WriteAllText($settings, "threads = $threads`n", [Text.UTF8Encoding]::new($false))
        Write-Output "AI threads: $threads (edit $existingSettings to change)."
    }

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
