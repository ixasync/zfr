use anyhow::{Result, bail};

// The official CPU wheels package the standalone C library. Python is not needed.
// Both the published wheel and its extracted native library are pinned.
pub(super) struct Runtime {
    pub url: &'static str,
    pub archive_sha: &'static str,
    pub member: &'static str,
    pub library_sha: &'static str,
}

pub(super) fn platform_runtime() -> Result<Runtime> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Runtime {
            url: "https://files.pythonhosted.org/packages/1b/9e/f748cd64161213adeef83d0cb16cb8ace1e62fa501033acdd9f9341fff57/onnxruntime-1.23.2-cp312-cp312-macosx_13_0_arm64.whl",
            archive_sha: "b8f029a6b98d3cf5be564d52802bb50a8489ab73409fa9db0bf583eabb7c2321",
            member: "onnxruntime/capi/libonnxruntime.1.23.2.dylib",
            library_sha: "92500010659b052368797e30c1841956b0efd699a8061ef8b3b25f27449c86e7",
        },
        ("macos", "x86_64") => Runtime {
            url: "https://files.pythonhosted.org/packages/91/9d/a81aafd899b900101988ead7fb14974c8a58695338ab6a0f3d6b0100f30b/onnxruntime-1.23.2-cp312-cp312-macosx_13_0_x86_64.whl",
            archive_sha: "218295a8acae83905f6f1aed8cacb8e3eb3bd7513a13fe4ba3b2664a19fc4a6b",
            member: "onnxruntime/capi/libonnxruntime.1.23.2.dylib",
            library_sha: "41e7960eccef34f60ca21d091d37bc97d0e70a0b4ce902babf5f795a76e1af74",
        },
        ("linux", "aarch64") => Runtime {
            url: "https://files.pythonhosted.org/packages/3c/35/4e40f2fba272a6698d62be2cd21ddc3675edfc1a4b9ddefcc4648f115315/onnxruntime-1.23.2-cp312-cp312-manylinux_2_27_aarch64.manylinux_2_28_aarch64.whl",
            archive_sha: "76ff670550dc23e58ea9bc53b5149b99a44e63b34b524f7b8547469aaa0dcb8c",
            member: "onnxruntime/capi/libonnxruntime.so.1.23.2",
            library_sha: "ab8c4363e06ac80b3d1279ea55ebea44e906c5b131ba783ff684a067540c0e94",
        },
        ("linux", "x86_64") => Runtime {
            url: "https://files.pythonhosted.org/packages/ef/88/9cc25d2bafe6bc0d4d3c1db3ade98196d5b355c0b273e6a5dc09c5d5d0d5/onnxruntime-1.23.2-cp312-cp312-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
            archive_sha: "0f9b4ae77f8e3c9bee50c27bc1beede83f786fe1d52e99ac85aa8d65a01e9b77",
            member: "onnxruntime/capi/libonnxruntime.so.1.23.2",
            library_sha: "718c3fb0785d5ea06061b92c32ce4ad35be1bd4c71ae6192efe06f1ab21f0f8a",
        },
        ("windows", "x86_64") => Runtime {
            url: "https://files.pythonhosted.org/packages/c0/b4/569d298f9fc4d286c11c45e85d9ffa9e877af12ace98af8cab52396e8f46/onnxruntime-1.23.2-cp312-cp312-win_amd64.whl",
            archive_sha: "25de5214923ce941a3523739d34a520aac30f21e631de53bba9174dc9c004435",
            member: "onnxruntime/capi/onnxruntime.dll",
            library_sha: "462ea8e85b881b26388c595f96b1b9b39e57565aa4725fe29136695c1ead179f",
        },
        ("windows", "aarch64") => Runtime {
            url: "https://files.pythonhosted.org/packages/43/06/8b8ec6e9e6a474fcd5d772453f627ad4549dfe3ab8c0bf70af5afcde551b/onnxruntime-1.24.4-cp312-cp312-win_arm64.whl",
            archive_sha: "e6214096e14b7b52e3bee1903dc12dc7ca09cb65e26664668a4620cc5e6f9a90",
            member: "onnxruntime/capi/onnxruntime.dll",
            library_sha: "8074abb34bee85312d49c39f1cde276d97aa5c27f5fe370727c8a46192086a0f",
        },
        (os, arch) => bail!("unsupported ONNX Runtime platform: {os}/{arch}"),
    })
}
