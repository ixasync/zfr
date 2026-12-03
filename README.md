# zfr

Keep the scripts you write once and need again months later. zfr gives each script a short command, lets you find it by keyword, and syncs your tools across machines through your own Git repository.

## Quick start

### Install

The installer downloads the binary for your platform from the latest GitHub Release and adds `zfr` to your PATH. Installation requires a published release with a matching binary.

**Windows · PowerShell**

```powershell
$installer = Join-Path $env:TEMP 'zfr-install.ps1'
Invoke-WebRequest -UseBasicParsing https://raw.githubusercontent.com/ixasync/zfr/main/install.ps1 -OutFile $installer -ErrorAction Stop
powershell.exe -NoProfile -ExecutionPolicy Bypass -File $installer
```

**macOS and Linux**

```sh
installer=$(mktemp) && curl -fsSL https://raw.githubusercontent.com/ixasync/zfr/main/install.sh -o "$installer" && sh "$installer"
```

Open a new terminal and run `zfr config`. Enter the SSH or HTTPS URL of your personal tools repository and follow the authentication prompts. An empty repository works for your first setup.

### Everyday use

| When you want to… | What to run |
| --- | --- |
| Keep a script you keep rewriting | Import your existing script with `zfr add ./author.py git/author`. |
| Find a tool whose name you forgot | Run `zfr` to list everything, `zfr git` to browse a category, or `zfr author` to search names and descriptions. |
| Run a familiar tool from any project | Type `zfr git author`. Append any arguments your script accepts, for example `zfr git author Ada`. Python tools require `uv` on your PATH. |
| Take your tools to a new machine | Run `zfr push` to save your changes. On the new machine, install zfr and run `zfr config` with the same repository. Use `zfr pull` for later updates. |
