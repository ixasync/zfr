# zfr

ZFR - Zero Friction &amp; Recall

Keep your scripts in a personal Git repository and run them from any directory with `zfr <category> <action>`.

## Quick start

### 1. Install zfr

Clone the zfr CLI repository and enter the project directory. If you already have a checkout, start in that directory.

```sh
git clone https://github.com/ixasync/zfr.git
cd zfr
```

Choose your platform below. The source install requires Rust and Cargo. If the latest GitHub Release includes a binary for your platform, you can skip the build and run the installer without arguments.

**Windows (PowerShell)**

```powershell
cargo build --release --locked
.\install.ps1 --binary .\target\release\zfr.exe
```

To install the published binary, run `.\install.ps1`.

**macOS and Linux**

```sh
cargo build --release --locked
./install.sh --binary ./target/release/zfr
```

To install the published binary, run `./install.sh`.

Both installers place zfr in `.zfr/self` under your home directory and add it to your user PATH. Open a new terminal to pick up the change.

### 2. Connect your personal tool repository

Create an empty Git repository for your own tools, or use one you already manage. Run the setup wizard and enter that repository’s SSH or HTTPS clone URL, your Git commit email, and the requested authentication details.

```sh
zfr config
```

Once you see `Workspace ready at ...`, your tools are available under `~/.zfr/workspace`. Run `zfr` to list them. An empty repository will show `No tools found` until you add your first tool.

### 3. Add and run your first tool

In a scratch directory, create a greeting script and import it as `demo/hello`.

**Windows (PowerShell)**

```powershell
'Write-Output "Hello, $($args[0])!"' | Set-Content -Encoding ASCII hello.ps1
zfr add .\hello.ps1 demo/hello
```

**macOS and Linux**

```sh
printf '%s\n' 'echo "Hello, $1!"' > hello.sh
zfr add ./hello.sh demo/hello
```

On either platform, list the category and run the tool with an argument. The second command prints `Hello, Ada!`.

```sh
zfr demo
zfr demo hello Ada
```

`zfr add` copies the script into the workspace. Edit the copy under `~/.zfr/workspace/demo/hello/` to change what runs. Use `zfr push` to commit and upload workspace changes. On another machine, connect the same repository with `zfr config`, then use `zfr pull` for subsequent updates.
