# ZFR — Zero Friction & Recall

Keep the scripts you write once and need again months later. zfr gives each script a short command, lets you find it by keyword, and syncs your tools across machines through your own Git repository.

## Quick start

### Install

The installer downloads the binary for your platform from the latest GitHub Release and adds `zfr` to your PATH. Installation requires a published release with a matching binary.

**Windows · PowerShell**

```powershell
irm https://raw.githubusercontent.com/ixasync/zfr/main/install.ps1 | iex
```

**macOS and Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/ixasync/zfr/main/install.sh | sh
```

Open a new terminal and run `zfr config`. Enter the SSH or HTTPS URL of your personal tools repository and follow the authentication prompts. An empty repository works for your first setup.

### Add and run a script

For example, to give an existing script the command `zfr test showme`, import it under the name `test/showme`. Run the line for your platform.

**Windows (PowerShell)**

```powershell
zfr add .\showme.ps1 test/showme
```

**macOS and Linux**

```sh
zfr add ./showme.sh test/showme
```

Run `zfr test showme` from any directory. You can add both scripts under the same name. Windows uses the PowerShell script and macOS and Linux use the shell script. After editing a script, repeat its `zfr add` command to replace that entry and commit the change locally.

To find it later, run `zfr` to list your tools, `zfr test` to browse the category, or `zfr showme` to search.

### Publish and update

Run `zfr publish` to fetch changes from your personal repository, merge them locally, and push your commits. If both sides changed the same script, the local committed version wins for the whole file. Changes to other scripts from the remote are preserved.

On another machine, install zfr and run `zfr config` with the same repository. For subsequent updates, use these commands.

| Command | What it updates |
| --- | --- |
| `zfr update` | Scripts in your personal repository and cached copies of configured external script repositories. |
| `zfr update self` | The zfr executable, using the latest GitHub Release for your platform. |
