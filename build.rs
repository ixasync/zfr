//! The normal Cargo build stays offline. Release inputs are staged by scripts/prepare_ai.py.
use std::{env, fs::File, io, path::Path};

use sha2::{Digest, Sha256};

fn verify(path: &Path, digest: &str, member: Option<&str>) {
    println!("cargo:rerun-if-changed={}", path.display());
    let mut file = File::open(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}. Stage the target resources with scripts/prepare_ai.py",
            path.display()
        )
    });
    let mut hash = Sha256::new();
    if let Some(member) = member {
        let mut zip = zip::ZipArchive::new(file).expect("read bundled runtime archive");
        io::copy(
            &mut zip.by_name(member).expect("find native library"),
            &mut hash,
        )
        .expect("read native library");
    } else {
        io::copy(&mut file, &mut hash).expect("read model resource");
    }
    assert_eq!(
        format!("{:x}", hash.finalize()),
        digest,
        "SHA256 mismatch for {}",
        path.display()
    );
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/ai-manifest.json");
    if env::var_os("CARGO_FEATURE_BUNDLED_AI").is_none() {
        return;
    }
    let platform = format!(
        "{}-{}",
        env::var("CARGO_CFG_TARGET_OS").unwrap(),
        env::var("CARGO_CFG_TARGET_ARCH").unwrap()
    );
    let dir = Path::new(&env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("release-assets")
        .join(&platform);
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("resources/ai-manifest.json")).unwrap();
    let runtime = &manifest["runtimes"][&platform[..]];
    let entries = [
        (
            "ZFR_AI_TOKENIZER",
            "tokenizer.json",
            &manifest["tokenizer"]["sha256"],
            None,
        ),
        (
            "ZFR_AI_WEIGHTS",
            "model_quantized.onnx",
            &manifest["weights"]["sha256"],
            None,
        ),
        (
            "ZFR_AI_LIBRARY",
            "runtime.zip",
            &runtime["library_sha256"],
            Some("runtime.bin"),
        ),
    ];
    for (var, name, hash, member) in entries {
        let path = dir.join(name);
        verify(
            &path,
            hash.as_str()
                .expect("missing target in AI resource manifest"),
            member,
        );
        println!("cargo:rustc-env={var}={}", path.display());
    }
}
