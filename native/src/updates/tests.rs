use super::*;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;

#[test]
fn published_index_is_signed_and_covers_all_clients() {
    let key = B64.decode(PUBLIC_KEY.trim()).unwrap();
    let index = include_bytes!("../../../updates/agent.json");
    for target in [
        "windows-x64-setup.exe",
        "linux-x64.tar.xz",
        "arm64-v8a.apk",
        "armeabi-v7a.apk",
        "iOS-unsigned.ipa",
    ] {
        let release = inspect(index, &key, "2.0.0-alpha.1", target)
            .unwrap()
            .unwrap();
        assert!(release.size() > 0 && allowed(&Url::parse(&release.url()).unwrap()));
    }
}
fn fixture(version: &str, suffix: &str, data: &[u8]) -> serde_json::Value {
    json!({"version":version, "notes":"修复与改进", "files":[
        {"name":format!("OKX-Native-{version}-{suffix}"),"size":data.len(),"sha256":format!("{:x}",Sha256::digest(data))}
    ]})
}
pub(super) fn signed(doc: &serde_json::Value) -> (Vec<u8>, Vec<u8>) {
    let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let key = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
    let raw = serde_json::to_vec(doc).unwrap();
    let output = json!({"payload":B64.encode(&raw),"signature":B64.encode(key.sign(&raw))});
    (
        output.to_string().into_bytes(),
        key.public_key().as_ref().to_vec(),
    )
}
#[test]
fn only_newer_signed_native_builds_for_this_platform() {
    for suffix in [
        "windows-x64-setup.exe",
        "linux-x64.tar.xz",
        "arm64-v8a.apk",
        "armeabi-v7a.apk",
        "iOS-unsigned.ipa",
    ] {
        let (index, key) = signed(&fixture("2.0.0-alpha.10", suffix, b"apk"));
        let found = inspect(&index, &key, "2.0.0-alpha.9", suffix)
            .unwrap()
            .unwrap();
        assert_eq!(found.size(), 3);
        assert_eq!(found.url(),format!("https://github.com/450326/okx/releases/download/v2.0.0-alpha.10/OKX-Native-2.0.0-alpha.10-{suffix}"));
        for installed in ["2.0.0-alpha.10", "2.0.0-alpha.11", "2.0.0", "1.9.1"] {
            assert!(inspect(&index, &key, installed, suffix).unwrap().is_none());
        }
        assert!(inspect(&index, &key, "2.0.0-alpha.6", "wrong").is_err());
        assert!(inspect(&index, &[0u8; 32], "2.0.0-alpha.6", suffix).is_err());
        let mut bad: serde_json::Value = serde_json::from_slice(&index).unwrap();
        bad["payload"] = json!(B64.encode(b"{}"));
        assert!(inspect(bad.to_string().as_bytes(), &key, "2.0.0-alpha.9", suffix).is_err());
    }
    let suffix = platform().unwrap();
    let (index, key) = signed(&fixture("2.0.0", suffix, b"abc"));
    assert!(inspect(&index, &key, "2.0.0-alpha.7", suffix)
        .unwrap()
        .is_some());
}
#[test]
fn agent_names_are_unambiguous_even_during_migration() {
    for suffix in [
        "windows-x64-setup.exe",
        "linux-x64.tar.xz",
        "arm64-v8a.apk",
        "armeabi-v7a.apk",
        "iOS-unsigned.ipa",
    ] {
        let mut doc = fixture("2.1.0", suffix, b"sample");
        let mut branded = doc["files"][0].clone();
        branded["name"] = json!(format!("OKX-AI-Agent-2.1.0-{suffix}"));
        doc["files"].as_array_mut().unwrap().push(branded);
        let (bytes, key) = signed(&doc);
        let found = inspect(&bytes, &key, "2.0.0-alpha.8", suffix)
            .unwrap()
            .unwrap();
        assert!(found
            .url()
            .ends_with(&format!("v2.1.0/OKX-AI-Agent-2.1.0-{suffix}")));
        assert!(inspect(&bytes, &key, "2.1.0", suffix).unwrap().is_none());
        let (bytes, key) = signed(&fixture("2.1.0", suffix, b"old-only"));
        assert!(inspect(&bytes, &key, "2.0.0-alpha.8", suffix).is_err());
    }
}
#[test]
fn malformed_packages_and_untrusted_redirects_fail_closed() {
    let suffix = "arm64-v8a.apk";
    let original = fixture("2.0.1", suffix, b"abc");
    for (field, value) in [
        ("size", json!(MAX_SIZE + 1)),
        ("size", json!(0)),
        ("sha256", json!("no")),
        ("name", json!("../update.apk")),
        ("url", json!("https://example.com/file")),
    ] {
        let mut doc = original.clone();
        doc["files"][0][field] = value;
        let (index, key) = signed(&doc);
        assert!(inspect(&index, &key, "2.0.0", suffix).is_err());
    }
    let mut doc = original.clone();
    doc["files"]
        .as_array_mut()
        .unwrap()
        .push(original["files"][0].clone());
    let (index, key) = signed(&doc);
    assert!(inspect(&index, &key, "2.0.0", suffix).is_err());
    for url in [
        "http://github.com/x",
        "https://github.com.invalid/x",
        "https://github.com@evil.example/x",
        "https://github.com:8443/x",
        "https://127.0.0.1/x",
    ] {
        assert!(!allowed(&Url::parse(url).unwrap()))
    }
    assert!(allowed(
        &Url::parse("https://release-assets.githubusercontent.com/asset?x=1").unwrap()
    ))
}
#[test]
fn download_checks_length_digest_cancellation_and_rechecks_before_launch() {
    let dir = std::env::temp_dir().join(format!(
        "okx-check-download-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let data = b"good";
    let suffix = platform().unwrap();
    let (index, key) = signed(&fixture("2.0.1", suffix, data));
    let v = inspect(&index, &key, "2.0.0", suffix).unwrap().unwrap();
    let cancel = AtomicBool::new(false);
    for bad in [b"bad".as_slice(), b"evil", b"extra"] {
        assert!(save(bad, &dir, &v, &cancel, |_| {}).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
    assert!(save(&data[..], &dir, &v, &cancel, |_| cancel
        .store(true, Ordering::Relaxed))
    .is_err());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    cancel.store(false, Ordering::Relaxed);
    let mut percent = 0;
    save(&data[..], &dir, &v, &cancel, |p| percent = p).unwrap();
    assert_eq!(percent, 100);
    let path = v.path(&dir);
    assert_eq!(fs::read(&path).unwrap(), data);
    fs::write(path, b"fake").unwrap();
    assert_eq!(v.install(&dir).unwrap_err().to_string(), CORRUPT);
    fs::remove_dir_all(dir).unwrap();
}
#[test]
#[ignore = "requires the public signed update index"]
fn verify_live_release_without_installing() {
    let key = B64.decode(PUBLIC_KEY.trim()).unwrap();
    let mut data = Vec::new();
    request(INDEX, MAX_INDEX)
        .unwrap()
        .into_reader()
        .take(MAX_INDEX + 1)
        .read_to_end(&mut data)
        .unwrap();
    let release = inspect(&data, &key, "2.0.0-alpha.1", platform().unwrap())
        .unwrap()
        .unwrap();
    let r = request(&release.url(), release.size()).unwrap();
    let dir = std::env::temp_dir().join(format!("okx-update-live-{}", std::process::id()));
    save(
        r.into_reader(),
        &dir,
        &release,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    println!("Verified {} ({} bytes)", release.file.name, release.size());
    fs::remove_file(release.path(&dir)).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
#[ignore = "requires the public signed feature channel"]
fn verify_live_features() {
    let bytes = fetch_index(
        [
            "https://raw.githubusercontent.com/450326/okx/main/updates/features.json",
            "https://api.github.com/repos/450326/okx/contents/updates/features.json?ref=main",
        ],
        &AtomicBool::new(false),
    )
    .unwrap();
    let doc = features::Features::inspect(&bytes).unwrap();
    println!(
        "Verified live feature revision {} with {} market views",
        doc.revision,
        doc.views.len()
    );
    assert!(
        doc.revision
            >= features::Features::inspect(include_bytes!("../../../updates/features.json"))
                .unwrap()
                .revision
    );
}
