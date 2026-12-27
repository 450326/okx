fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rerun-if-changed=ios/PairScanner.m");
        println!("cargo:rerun-if-changed=ios/BackGesture.m");
        cc::Build::new()
            .file("ios/PairScanner.m")
            .file("ios/BackGesture.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("okx_pair_scanner");
        for framework in ["AVFoundation", "UIKit", "Foundation", "QuartzCore"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("compile UI");
}
