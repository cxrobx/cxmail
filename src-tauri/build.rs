fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Keep Vision and native PDF rasterization out of the app and MCP.
        // Only the existing sandboxed extraction binary links this object.
        let source = "native/ocr.m";
        println!("cargo:rerun-if-changed={source}");
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("ocr.o");
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let arch = if arch == "aarch64" { "arm64" } else { &arch };
        let status = std::process::Command::new("/usr/bin/xcrun")
            .args([
                "clang",
                "-fobjc-arc",
                "-arch",
                arch,
                "-mmacosx-version-min=12.0",
                "-c",
                source,
                "-o",
            ])
            .arg(&output)
            .status()
            .expect("run clang for local OCR");
        assert!(status.success(), "could not build local OCR");
        println!(
            "cargo:rustc-link-arg-bin=cxmail-extract={}",
            output.display()
        );
        for framework in ["Vision", "CoreGraphics", "Foundation", "ImageIO"] {
            println!("cargo:rustc-link-arg-bin=cxmail-extract=-Wl,-framework,{framework}");
        }
    }
    tauri_build::build()
}
