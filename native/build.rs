fn validate_messages() {
    println!("cargo:rerun-if-changed=ui/messages.tsv");
    let source = include_str!("ui/messages.tsv");
    for (index, line) in source.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let columns: Vec<_> = line.split('\t').collect();
        assert!(
            columns.len() == 4 && columns.iter().all(|column| !column.is_empty()),
            "ui/messages.tsv:{} must have 4 non-empty columns (source, English, Japanese, Korean)",
            index + 1
        );
    }
}

fn main() {
    validate_messages();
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
