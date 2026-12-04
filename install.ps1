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

function Test-Asset($Path, $Spec) {
    (Test-Path -LiteralPath $Path -PathType Leaf) -and
        ((Get-Item -LiteralPath $Path).Length -eq $Spec.size) -and
        ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $Spec.sha256)
}

function Save-VerifiedAsset($Path, $Spec, [string[]]$Urls, $TemporaryPath) {
    if (Test-Asset $Path $Spec) { return }

    $name = [IO.Path]::GetFileName($Path)
    if ($env:ZFR_MIRROR_URL) {
        $Urls = @("$($env:ZFR_MIRROR_URL.TrimEnd('/'))/$name") + $Urls
    }
    $lastError = ''
    foreach ($url in $Urls) {
        try {
            Invoke-WebRequest -Uri $url -UseBasicParsing -OutFile $TemporaryPath -TimeoutSec 120
            if (Test-Asset $TemporaryPath $Spec) {
                Move-Item -LiteralPath $TemporaryPath -Destination $Path -Force
                return
            }
            $lastError = 'File size or SHA-256 did not match the manifest.'
        } catch {
            $lastError = $_.Exception.Message
        } finally {
            if (Test-Path -LiteralPath $TemporaryPath) {
                Remove-Item -LiteralPath $TemporaryPath -Force
            }
        }
    }
    throw "Could not obtain verified $name from any configured source. $lastError"
}

function Initialize-AiAssets([string]$Target, [string]$ProjectRoot) {
    $ProgressPreference = 'SilentlyContinue'
    if ($Target -notmatch '^(x86_64|aarch64)-[^-]+-windows-') {
        throw "Unsupported Windows target $Target"
    }
    $platform = "windows-$(($Target -split '-')[0])"
    $manifest = Get-Content -LiteralPath (Join-Path $ProjectRoot 'resources\ai-manifest.json') -Raw | ConvertFrom-Json
    $runtime = $manifest.runtimes.$platform
    $destination = Join-Path (Join-Path $ProjectRoot 'release-assets') $platform
    $workDir = Join-Path $destination ('.prepare-' + [guid]::NewGuid())
    $payload = Join-Path $workDir 'payload'
    [IO.Directory]::CreateDirectory($payload) | Out-Null

    try {
        $download = Join-Path $workDir 'download'
        foreach ($spec in @($manifest.tokenizer, $manifest.weights)) {
            $path = Join-Path $destination ([IO.Path]::GetFileName($spec.path))
            $urls = @(
                "https://hf-mirror.com/$($manifest.model_root)/$($spec.path)"
                "https://huggingface.co/$($manifest.model_root)/$($spec.path)"
            )
            Save-VerifiedAsset $path $spec $urls $download
        }

        $wheel = Join-Path $destination (($runtime.url -split '/')[-1])
        $mirror = $runtime.url.Replace('https://files.pythonhosted.org/', 'https://mirrors.tuna.tsinghua.edu.cn/pypi/web/')
        Save-VerifiedAsset $wheel $runtime @($mirror, $runtime.url) $download

        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
        }
        $archive = [IO.Compression.ZipFile]::OpenRead($wheel)
        try {
            $library = $archive.GetEntry($runtime.member)
            if (!$library) { throw "ONNX Runtime archive is missing $($runtime.member)." }
            $libraryPath = Join-Path $payload 'runtime.bin'
            [IO.Compression.ZipFileExtensions]::ExtractToFile($library, $libraryPath)
            if ((Get-FileHash -LiteralPath $libraryPath -Algorithm SHA256).Hash -ne $runtime.library_sha256) {
                throw 'Extracted ONNX Runtime has an unexpected SHA-256.'
            }

            $modelName = ($manifest.model_root -split '/')[1]
            $notices = @("BAAI/$modelName (Xenova quantized ONNX export)")
            $notices += [IO.File]::ReadAllText((Join-Path $ProjectRoot 'resources\BGE-LICENSE'))
            foreach ($name in @('onnxruntime/LICENSE', 'onnxruntime/ThirdPartyNotices.txt')) {
                $entry = $archive.GetEntry($name)
                if (!$entry) { throw "ONNX Runtime archive is missing $name." }
                $reader = [IO.StreamReader]::new($entry.Open())
                try {
                    $notices += $name, $reader.ReadToEnd()
                } finally {
                    $reader.Dispose()
                }
            }
        } finally {
            $archive.Dispose()
        }

        $noticePath = Join-Path $payload 'AI-NOTICES.txt'
        [IO.File]::WriteAllText($noticePath, ($notices -join "`n`n"))
        $bundle = Join-Path $workDir 'runtime.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($payload, $bundle)
        Move-Item -LiteralPath $bundle -Destination (Join-Path $destination 'runtime.zip') -Force
        Move-Item -LiteralPath $noticePath -Destination (Join-Path $destination 'AI-NOTICES.txt') -Force
        Write-Output "Verified $platform release inputs in $destination"
    } finally {
        Remove-Item -LiteralPath $workDir -Recurse -Force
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
            Initialize-AiAssets -Target $target -ProjectRoot $PSScriptRoot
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
