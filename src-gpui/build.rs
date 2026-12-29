fn main() {
    println!("cargo::rerun-if-changed=xserial.rc");
    println!("cargo::rerun-if-changed=../resources/icons/xserial.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        shaders();
        embed_resource::compile_for(
            "xserial.rc",
            ["xserial", "xserial-lab", "xserial-trice"],
            embed_resource::NONE,
        )
        .manifest_required()
        .expect("Windows application icon compilation failed");
    }
}

#[cfg(windows)]
fn shaders() {
    use std::{env, path::PathBuf, process::Command};
    let src = "../crates/prism/src/ripple.hlsl";
    println!("cargo:rerun-if-changed={src}");
    println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let fxc = env::var_os("GPUI_FXC_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let sdk =
                find_msvc_tools::find_windows_sdk(&env::var("CARGO_CFG_TARGET_ARCH").unwrap())
                    .expect("Windows SDK");
            sdk.path()
                .map(|p| p.join("fxc.exe"))
                .find(|p| p.is_file())
                .expect("Windows SDK fxc.exe")
        });
    for (entry, profile) in [
        ("vertex", "vs_4_1"),
        ("advance", "ps_4_1"),
        ("aboveRest", "ps_4_1"),
        ("glyph", "ps_4_1"),
    ] {
        let result = Command::new(&fxc)
            .arg("/I")
            .arg(&out)
            .args(["/nologo", "/O3", "/T", profile, "/E", entry, "/Fo"])
            .arg(out.join(format!("{entry}.cso")))
            .arg(src)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "Prism {entry}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
