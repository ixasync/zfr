"""Exercise the shipped archive with an empty cache and a local proxy that denies and counts requests."""
import json
import os
import shutil
import socketserver
import subprocess
import sys
import tarfile
import tempfile
import threading
import zipfile
from pathlib import Path


def check(package, directory, proxy):
    name = "zfr.exe" if os.name == "nt" else "zfr"
    binary = directory / name
    if package.suffix == ".zip":
        with zipfile.ZipFile(package) as archive, archive.open(name) as src, binary.open("wb") as dst:
            shutil.copyfileobj(src, dst)
    else:
        with tarfile.open(package) as archive, archive.extractfile(name) as src, binary.open("wb") as dst:
            shutil.copyfileobj(src, dst)
    binary.chmod(0o755)
    root = directory / ".zfr"
    workspace = root / "workspace"
    author = workspace / "git/author/run.py"
    author.parent.mkdir(parents=True)
    author.write_text(
        "import argparse, subprocess\n"
        "parser = argparse.ArgumentParser(description='Change the Git author on the latest commit')\n"
        "parser.add_argument('--author', required=True, help='New name and email')\n"
        "args = parser.parse_args()\n"
        "subprocess.run(['git', 'commit', '--amend', '--no-edit', '--author', args.author], check=True)\n",
        encoding="utf-8",
    )
    disk = workspace / "system/disk/run.py"
    disk.parent.mkdir(parents=True)
    disk.write_text("import shutil\nprint(shutil.disk_usage('.').free)\n", encoding="utf-8")
    subprocess.run(["git", "init", "-q", str(workspace)], check=True)
    (root / "config.toml").write_text('[workspace]\nrepo = "local-fixture"\n', encoding="utf-8")
    env = {**os.environ, "HOME": str(directory), "USERPROFILE": str(directory),
           "NO_PROXY": "", "no_proxy": "", "ZFR_MIRROR_URL": proxy}
    for key in ("http_proxy", "https_proxy", "all_proxy"):
        env[key] = env[key.upper()] = proxy

    def run(*args: str) -> str:
        return subprocess.run([str(binary), *args], env=env, capture_output=True,
                              encoding="utf-8", timeout=600, check=True).stdout

    ai = root / "ai"
    index = ai / "index.json"
    assert "git/author" in run("author")
    assert "git/author" in run("author 参数")
    assert not (ai / "assets.lock").exists() and not index.exists()

    run("update", "index-worker")
    data = json.loads(index.read_text(encoding="utf-8"))
    assert data["model_name"] == "Qwen/Qwen2.5-Coder-1.5B-Instruct"
    assert len(data["tools"]) == 2
    for record in data["tools"]:
        assert set(record["assets"]) == {"zh", "en"}
        for asset in record["assets"].values():
            assert asset["summary"] and asset["keywords"]
            assert asset["purpose"] and isinstance(asset["effects"], str)
            assert isinstance(asset["parameters"], list)
            assert isinstance(asset["help"], str)
    assert "git/author" in run("作者")
    assert "git/author" in run("author 参数")
    assert "git/author" in run("我想改一下提交记录里的名字")
    assert not (ai / "assets.lock").exists() and not (ai / "models").exists()


def main():
    requests = []

    class Deny(socketserver.BaseRequestHandler):
        def handle(self):
            requests.append(self.client_address)
            self.request.sendall(b"HTTP/1.0 503 Offline\r\n\r\n")

    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Deny) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as tmp:
                check(Path(sys.argv[1]), Path(tmp), f"http://127.0.0.1:{server.server_address[1]}")
        finally:
            server.shutdown()
            thread.join()
    assert not requests, "Release attempted to access the network"
    print(
        "Verified packaged CLI: bilingual indexing, literal and semantic search, zero proxy requests."
    )


if __name__ == "__main__":
    main()
