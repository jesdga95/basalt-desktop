use super::*;
use crate::{engine::install, settings::Paths};
use axum::{routing::get, Router};
use minisign::{KeyAlgorithm, KeyPair};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const TAG: &str = "v0.8.0";
fn archive(tag: &str) -> (Asset, Vec<u8>) {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o755);
    header.set_cksum();
    b.append_data(&mut header, crate::engine::source::engine_binary(Path::new("engine")), &b"test"[..]).unwrap();
    let bytes = b.into_inner().unwrap().finish().unwrap();
    (
        Asset {
            name: format!("basalt-{tag}-linux-x64.tar.gz"),
            os: "linux".into(),
            arch: "x64".into(),
            url: String::new(),
            size: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(&bytes)),
        },
        bytes,
    )
}

#[derive(Default)]
struct Case {
    legacy: bool,
    bad_signature: bool,
    missing: bool,
    corrupt: bool,
    wrong_tag: bool,
    unknown_schema: bool,
    wrong_size: bool,
    newer_driver: bool,
}
async fn run(case: Case) -> (Result<bool, String>, usize) {
    basalt_common::fetch::install_tls_provider();
    let tag = if case.legacy { "v0.7.3" } else { TAG };
    let (mut asset, mut bytes) = archive(tag);
    let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let mut manifest=serde_json::to_vec(&json!({
        "schema":if case.unknown_schema{2}else{1},"version":"0.8.0","tag":if case.wrong_tag{"v0.8.1"}else{tag},
        "commit":"a".repeat(40),"min_driver":if case.newer_driver{610}else{580},
        "assets":[{"name":asset.name,"platform":"linux-x64","size":asset.size+u64::from(case.wrong_size),"sha256":asset.sha256,"cuda_version":"13.0.2"}]
    })).unwrap();
    let sig = minisign::sign(None, &keys.sk, Cursor::new(&manifest), Some("test"), None).unwrap().to_string();
    if case.bad_signature {
        manifest.push(b' ');
    }
    if case.corrupt {
        bytes[8] ^= 1;
        asset.sha256 = hex::encode(Sha256::digest(&bytes));
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut router = Router::new().route(
        &format!("/{}", asset.name),
        get(move || async move {
            count.fetch_add(1, Ordering::SeqCst);
            bytes
        }),
    );
    if !case.legacy && !case.missing {
        router = router
            .route("/release.json", get(move || async move { manifest }))
            .route("/release.json.minisig", get(move || async move { sig }));
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    asset.url = format!("http://{}/{}", listener.local_addr().unwrap(), asset.name);
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths::new(temp.path().to_owned());
    let dest = paths.engines().join(tag);
    let path = paths.engines().join(&asset.name);
    let http = fetch::client();
    let result = async {
        let archive = resolve(&http, tag, &asset, &paths.engines(), Some("580.95.05"), &keys.pk, case.legacy).await?;
        archive.download(&http, &asset.url, &path, |_, _| {}).await?;
        install::unpack_engine(&paths, tag, &asset, &dest, archive.verified).await?;
        let installed = install::installed(&paths);
        assert_eq!(installed.len(), 1);
        Ok(installed[0].verified)
    }
    .await;
    server.abort();
    assert!(!path.exists());
    assert!(!fetch::part_path(&path).exists());
    if result.is_err() {
        assert!(!dest.exists());
        assert!(!paths.engines().join(format!("{tag}.unpack")).exists());
    }
    (result, calls.load(Ordering::SeqCst))
}
#[tokio::test]
async fn a_signed_archive_installs_and_a_legacy_archive_installs_as_unverified() {
    assert_eq!(run(Case::default()).await, (Ok(true), 1));
    assert_eq!(run(Case { legacy: true, ..Default::default() }).await, (Ok(false), 1));
    assert!(!legacy("v0.8.0-rc.1"));
    assert!(!legacy("nightly"));
    assert!(!legacy("v1.0.0"));
}
#[tokio::test]
async fn flipped_byte_or_wrong_length_is_deleted_before_unpack() {
    for case in [Case { corrupt: true, ..Default::default() }, Case { wrong_size: true, ..Default::default() }] {
        let (result, count) = run(case).await;
        assert!(result.is_err());
        assert_eq!(count, 1);
    }
}
#[tokio::test]
async fn bad_signature_wrong_tag_and_unknown_schema_prevent_archive_requests() {
    for (case, reason) in [
        (Case { bad_signature: true, ..Default::default() }, "signature"),
        (Case { missing: true, ..Default::default() }, "manifest"),
        (Case { wrong_tag: true, ..Default::default() }, "requested version"),
        (Case { unknown_schema: true, ..Default::default() }, "schema"),
    ] {
        let (result, count) = run(case).await;
        assert!(result.unwrap_err().contains(reason));
        assert_eq!(count, 0);
    }
}
#[tokio::test]
async fn insufficient_driver_stops_before_the_archive_request() {
    let (result, count) = run(Case { newer_driver: true, ..Default::default() }).await;
    let message = result.unwrap_err();
    assert!(message.contains("R610") && message.contains("580.95.05"));
    assert_eq!(count, 0);
}
#[test]
fn published_manifest_verifies_with_the_pinned_key() {
    let key = PublicKey::from_base64(PUBLIC_KEY).unwrap();
    let (asset, _) = archive(TAG);
    let signed = verify(
        &key,
        include_bytes!("v0.8.0.json"),
        include_bytes!("v0.8.0.json.minisig"),
        TAG,
        &asset,
        Some("580.95.05"),
    )
    .unwrap();
    assert_eq!(signed.size, 95759592);
    assert_eq!(signed.sha256, "f398fc998b1d54136c400684607c6e0ee2bb2c4169f179c700976c7da0da85bd");
}
