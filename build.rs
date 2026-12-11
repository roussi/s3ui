fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=src/preview_pdf.c");
    println!("cargo:rerun-if-changed=src/preview_pdf_find.m");
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
    {
        cc::Build::new()
            .file("src/preview_pdf.c")
            .compile("s3ui_pdf");
        cc::Build::new()
            .file("src/preview_pdf_find.m")
            .flag("-fobjc-arc")
            .compile("s3ui_pdf_find");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=PDFKit");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
}
