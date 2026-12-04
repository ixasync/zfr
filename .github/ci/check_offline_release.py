"""Exercise the shipped archive with an empty cache and a local proxy that denies and counts requests."""
import json
import math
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
    entry = workspace / "git/encoding/run.py"
    entry.parent.mkdir(parents=True)
    entry.write_text("# @desc 解释 Git 文件名乱码的显示设置\nimport subprocess\n"
                     "subprocess.run(['git', 'config', '--get', 'core.quotepath'])\n", encoding="utf-8")
    subprocess.run(["git", "init", "-q", str(workspace)], check=True)
    (root / "config.toml").write_text('[workspace]\nrepo = "local-fixture"\n', encoding="utf-8")
    env = {**os.environ, "HOME": str(directory), "USERPROFILE": str(directory),
           "NO_PROXY": "", "no_proxy": "", "ZFR_MIRROR_URL": proxy}
    for key in ("http_proxy", "https_proxy", "all_proxy"):
        env[key] = env[key.upper()] = proxy

    def query(text):
        return subprocess.run([str(binary), text], env=env, capture_output=True,
                              encoding="utf-8", timeout=90, check=True).stdout

    ai = root / "ai"
    index = ai / "index.json"
    assert "git/encoding" in query("encoding")
    assert not (ai / "assets.lock").exists() and not index.exists()
    assert "git/encoding" in query("Git 文件名乱码的显示设置")
    data = json.loads(index.read_text(encoding="utf-8"))
    assert data["model_name"] == "BAAI/bge-base-zh-v1.5"
    records = data["tools"]
    assert len(records) == 1
    embeddings = records[0]["embeddings"]
    assert set(embeddings) == {"summary", "comments", "keywords", "pinyin"}
    for v in embeddings.values():
        assert len(v) == 768 and abs(math.sqrt(sum(x * x for x in v)) - 1) < 1e-5
    libs = [p for p in (ai / "runtime").rglob("*") if p.is_file()]
    assert len(libs) == 1 and not (ai / "models").exists()
    stamp = libs[0].stat().st_mtime_ns
    query("如何查看路径的字符编码")
    assert libs[0].stat().st_mtime_ns == stamp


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
        "Verified packaged CLI: exact match, offline 768-dimensional inference, cached runtime, zero proxy requests."
    )


if __name__ == "__main__":
    main()
