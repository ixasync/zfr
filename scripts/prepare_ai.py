"""Stage verified inputs for cargo build --features bundled-ai --target TRIPLE."""
import argparse
import hashlib
import json
import os
import shutil
import tempfile
from http.client import IncompleteRead
from pathlib import Path
from urllib.error import URLError
from urllib.request import urlopen
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(block)
    return sha.hexdigest()


def fetch(dest, sha, size, urls):
    if dest.is_file() and dest.stat().st_size == size and digest(dest) == sha:
        return
    mirror = os.environ.get("ZFR_MIRROR_URL", "").rstrip("/")
    if mirror:
        urls = [f"{mirror}/{dest.name}", *urls]
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        stage = Path(tmp) / "download"
        for url in urls:
            try:
                with urlopen(url, timeout=15) as response, stage.open("wb") as out:
                    shutil.copyfileobj(response, out)
                if stage.stat().st_size == size and digest(stage) == sha:
                    stage.replace(dest)
                    return
            except (URLError, OSError, EOFError, IncompleteRead):
                continue
    raise SystemExit(f"Could not obtain verified {dest.name} from any configured source")


def prepare(target):
    manifest = json.loads((ROOT / "resources/ai-manifest.json").read_text())
    arch = target.split("-")[0]
    system = next((name for word, name in (("darwin", "macos"), ("windows", "windows"), ("linux", "linux"))
                   if word in target.split("-")), None)
    platform = f"{system}-{arch}"
    if platform not in manifest["runtimes"]:
        raise SystemExit(f"Unsupported target {target}")
    dest = ROOT / "release-assets" / platform
    dest.mkdir(parents=True, exist_ok=True)
    for key in ("tokenizer", "weights"):
        spec = manifest[key]
        urls = [f"{host}/{manifest['model_root']}/{spec['path']}"
                for host in ("https://hf-mirror.com", "https://huggingface.co")]
        fetch(dest / Path(spec["path"]).name, spec["sha256"], spec["size"], urls)

    spec = manifest["runtimes"][platform]
    wheel = dest / spec["url"].rsplit("/", 1)[1]
    fetch(wheel, spec["sha256"], spec["size"], [
        spec["url"].replace("https://files.pythonhosted.org/", "https://mirrors.tuna.tsinghua.edu.cn/pypi/web/"),
        spec["url"],
    ])
    with ZipFile(wheel) as archive, tempfile.TemporaryDirectory(dir=dest) as tmp:
        lib = Path(tmp) / "runtime.bin"
        with archive.open(spec["member"]) as src, lib.open("wb") as out:
            shutil.copyfileobj(src, out)
        if digest(lib) != spec["library_sha256"]:
            raise SystemExit("Extracted ONNX Runtime has an unexpected SHA256")
        notices = [
            b"BAAI/bge-base-zh-v1.5 (Xenova quantized ONNX export)",
            (ROOT / "resources/BGE-LICENSE").read_bytes(),
        ]
        for name in ("onnxruntime/LICENSE", "onnxruntime/ThirdPartyNotices.txt"):
            notices.extend([name.encode(), archive.read(name)])
        notice = b"\n\n".join(notices)
        (dest / "AI-NOTICES.txt").write_bytes(notice)
        # Only ship the native library and notices. Fixed ZIP timestamps make the resource reproducible.
        bundle = Path(tmp) / "runtime.zip"
        with ZipFile(bundle, "w") as zipped:
            info = ZipInfo("runtime.bin")
            info.compress_type = ZIP_DEFLATED
            with lib.open("rb") as src, zipped.open(info, "w") as out:
                shutil.copyfileobj(src, out)
            zipped.writestr(ZipInfo("AI-NOTICES.txt"), notice, compress_type=ZIP_DEFLATED)
        bundle.replace(dest / bundle.name)
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8") as out:
            print(f"notices=release-assets/{platform}/AI-NOTICES.txt", file=out)
    print(f"Verified {platform} release inputs in {dest}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", help="Rust target triple, e.g. x86_64-unknown-linux-gnu")
    prepare(parser.parse_args().target)
