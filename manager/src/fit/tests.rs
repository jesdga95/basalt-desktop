use super::plans::{Gate, Plans, PLAN_TTL};
use super::stub::{gguf_head_len, planned, ENTRY, MAGIC};
use super::*;
use basalt_common::fetch;
use sha2::{Digest, Sha256};

#[test]
fn requested_pack_must_match_inventory_and_catalog_id() {
    let file = |name: &str| models::LocalPack {
        file: name.into(),
        path: name.into(),
        dir: PathBuf::new(),
        size: 42,
        writable: true,
        model: Some("m".into()),
        name: None,
    };
    let files = || vec![file("first"), file("second")];
    assert_eq!(local_choice(files(), "m", Some(Path::new("second"))).unwrap(), Some("second".into()));
    assert!(local_choice(files(), "other", Some(Path::new("second"))).is_err());
    assert!(local_choice(files(), "m", Some(Path::new("gone"))).is_err());
    assert_eq!(local_choice(files(), "m", None).unwrap(), Some("first".into()));
}

#[cfg(windows)]
#[test]
fn windows_fit_stubs_are_sparse_before_writing_distant_sections() {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::windows::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.basalt");
    let size = 64 * 1024 * 1024;
    write_sparse(&path, size, &[(0, &[1]), (size - 1, &[2])]).unwrap();
    let mut file = std::fs::File::open(&path).unwrap();
    let meta = file.metadata().unwrap();
    assert_eq!(meta.len(), size);
    const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
    assert_ne!(meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE, 0);
    for (offset, value) in [(0, 1), (size / 2, 0), (size - 1, 2)] {
        file.seek(SeekFrom::Start(offset)).unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        assert_eq!(byte[0], value);
    }
}

/// A pack of `size` bytes with these sections, each `(name, offset, bytes)` holding `fill` bytes of its first letter.
pub(crate) fn pack(secs: &[(&str, u64, u64)], size: u64) -> Vec<u8> {
    let mut f = vec![0u8; size as usize];
    f[..8].copy_from_slice(MAGIC);
    f[8..12].copy_from_slice(&2u32.to_le_bytes());
    f[12..16].copy_from_slice(&(secs.len() as u32).to_le_bytes());
    for (i, (name, off, n)) in secs.iter().enumerate() {
        let body = vec![name.as_bytes()[0]; *n as usize];
        f[*off as usize..(*off + *n) as usize].copy_from_slice(&body);
        let e = 64 + i * ENTRY;
        f[e..e + name.len()].copy_from_slice(name.as_bytes());
        f[e + 64..e + 72].copy_from_slice(&off.to_le_bytes());
        f[e + 72..e + 80].copy_from_slice(&n.to_le_bytes());
        f[e + 80..e + 112].copy_from_slice(&Sha256::digest(&body));
    }
    f
}

use axum::http::HeaderMap;
use axum::response::IntoResponse;

/// Serves `body` with Range; each ranged request's `(start, end)` goes to `asked`. `tamper` flips a byte at that offset.
async fn serve(body: Vec<u8>, asked: Arc<Mutex<Vec<(u64, u64)>>>, tamper: Option<usize>) -> String {
    let body = Arc::new(body);
    let app = axum::Router::new().route(
        "/p",
        axum::routing::get(move |h: HeaderMap| {
            let (body, asked) = (body.clone(), asked.clone());
            async move {
                let spec = h.get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes="));
                let Some((a, b)) = spec.and_then(|v| v.split_once('-')) else {
                    return (StatusCode::OK, body.to_vec()).into_response();
                };
                let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                asked.lock().unwrap().push((a as u64, b as u64 + 1));
                let mut slice = body[a..=b].to_vec();
                if let Some(t) = tamper.filter(|t| (a..=b).contains(t)) {
                    slice[t - a] ^= 1;
                }
                let cr = format!("bytes {a}-{b}/{}", body.len());
                (StatusCode::PARTIAL_CONTENT, [("content-range", cr)], slice).into_response()
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}/p")
}

const SIZE: u64 = 8 << 20;
fn secs() -> Vec<(&'static str, u64, u64)> {
    vec![
        ("tokenizer/vocab.json", 2 << 20, 3000),
        ("dense", 3 << 20, 1 << 20),
        ("dense.index", 4 << 20, 500),
        ("experts", 5 << 20, 2 << 20),
        ("experts.layout", 7 << 20, 100),
        ("meta", (7 << 20) + 65536, 4000),
    ]
}
fn remote(body: &[u8]) -> RemoteFile {
    RemoteFile {
        file: "Q-NVFP4.basalt".into(),
        size: body.len() as u64,
        sha256: hex::encode(Sha256::digest(body)),
        revision: "r".into(),
    }
}

#[tokio::test]
async fn a_stub_holds_the_planned_sections_and_holes_for_the_weights_and_is_made_once() {
    // APFS can allocate all of a small file on the first few writes. Leave a
    // realistic gap between the experts and their layout, even on a Mac.
    let mut sections = secs();
    let gap = 32 << 20;
    for (name, at, len) in &mut sections {
        match *name {
            "experts" => *len += gap,
            "experts.layout" | "meta" => *at += gap,
            _ => {}
        }
    }
    let size = SIZE + gap;
    let body = pack(&sections, size);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let url = serve(body.clone(), asked.clone(), None).await;
    let cache = tempfile::tempdir().unwrap();
    let path = stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap();
    assert!(path.starts_with(cache.path()));
    assert!(std::fs::metadata(&path).unwrap().len() < 1 << 20, "no more than what is planned from");
    let whole = Whole::of(&path).unwrap();
    let got = std::fs::read(&whole.path).unwrap();
    assert_eq!(got.len() as u64, size, "the engine sees the pack's size");
    let mut want = vec![(0u64, 65536u64)];
    for (name, off, n) in sections {
        let (a, b) = (off as usize, (off + n) as usize);
        if name == "dense" || name == "experts" {
            assert!(got[a..b].iter().all(|&x| x == 0), "{name} is a hole");
        } else {
            assert_eq!(got[a..b], body[a..b], "{name} is the pack's bytes");
            want.push((off, off + n));
        }
    }
    asked.lock().unwrap().sort_unstable();
    assert_eq!(*asked.lock().unwrap(), want, "only the header and the planned sections are fetched");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(std::fs::metadata(&whole.path).unwrap().blocks() * 512 < size / 2, "the weights take no disk");
    }
    let full = whole.path.clone();
    drop(whole);
    assert!(!full.exists(), "gone with the plan");
    // asked again: the stub is there, nothing is fetched
    let again = stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap();
    assert_eq!(again, path);
    assert_eq!(asked.lock().unwrap().len(), want.len());
}

#[tokio::test]
async fn refreshes_a_cached_stub_missing_the_stq_layout_without_fetching_weights() {
    let offset = 2 << 20;
    let body = pack(&[("dense", 1 << 20, 1 << 20), ("stq.layout", offset, 128)], SIZE);
    let file = remote(&body);
    let cache = tempfile::tempdir().unwrap();
    let path = cache.path().join(format!("{}.stub1", file.sha256));
    super::stub::write_stub(&path, SIZE, &[(0, &body[..HEADER as usize])]).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let url = serve(body, asked.clone(), None).await;
    let http = fetch::client();
    for _ in 0..2 {
        assert_eq!(stub(&http, &url, &file, cache.path(), Urgency::Now).await.unwrap(), path);
        assert_eq!(super::stub::bytes_of(&path, offset, 128), Some(vec![b's'; 128]));
    }
    assert_eq!(*asked.lock().unwrap(), [(0, HEADER), (offset, offset + 128)]);
}

#[tokio::test]
async fn rebuilds_a_cached_stub_missing_the_mtp_index_without_fetching_draft_weights() {
    let parts =
        [("mtp/dense", 1 << 20, 1 << 20), ("mtp/dense.index", 2 << 20, 1851), ("mtp/experts", 3 << 20, 1 << 20)];
    let body = pack(&parts, SIZE);
    let file = remote(&body);
    let cache = tempfile::tempdir().unwrap();
    let path = cache.path().join(format!("{}.stub1", file.sha256));
    let old = path.with_extension("basalt");
    write_sparse(&old, SIZE, &[(0, &body[..HEADER as usize])]).unwrap();
    std::fs::write(path.with_extension("ready3"), b"").unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let url = serve(body.clone(), asked.clone(), None).await;
    let http = fetch::client();
    assert_eq!(stub(&http, &url, &file, cache.path(), Urgency::Now).await.unwrap(), path);
    let got = std::fs::read(&Whole::of(&path).unwrap().path).unwrap();
    let (_, off, len) = parts[1];
    let index = off as usize..(off + len) as usize;
    assert_eq!(got[index.clone()], body[index]);
    assert_eq!(stub(&http, &url, &file, cache.path(), Urgency::Now).await.unwrap(), path);
    assert_eq!(*asked.lock().unwrap(), [(0, HEADER), (off, off + len)]);
}

/// Two versions with the same tokenizer, asked for at once and one after the other: its bytes come in once. A pack asked
/// for twice at once is fetched once.
#[tokio::test]
async fn versions_share_the_sections_they_have_in_common() {
    let version = |meta: u64| {
        let mut s = secs();
        s.last_mut().unwrap().2 = meta;
        pack(&s, SIZE)
    };
    let http = fetch::client();
    let cache = tempfile::tempdir().unwrap();
    let (mut asked, mut stubs) = (Vec::new(), Vec::new());
    for meta in [4000, 4001, 4002] {
        let body = version(meta);
        let log = Arc::new(Mutex::new(Vec::new()));
        stubs.push((serve(body.clone(), log.clone(), None).await, remote(&body), body));
        asked.push(log);
    }
    let get = |i: usize| stub(&http, &stubs[i].0, &stubs[i].1, cache.path(), Urgency::Row);
    let (a, b, again) = tokio::join!(get(0), get(1), get(0));
    assert_eq!(a.unwrap(), again.unwrap());
    let c = get(2).await.unwrap();
    let vocab = (2 << 20, (2 << 20) + 3000);
    let times = asked.iter().flat_map(|l| l.lock().unwrap().clone()).filter(|r| *r == vocab).count();
    assert_eq!(times, 1, "the tokenizer is fetched once");
    assert_eq!(asked[0].lock().unwrap().len() + asked[1].lock().unwrap().len(), 2 + 2 + 3, "headers, metas, the rest");
    assert_eq!(asked[2].lock().unwrap().len(), 2, "the header and its own metadata");
    for (path, (_, _, body)) in [(b.unwrap(), &stubs[1]), (c, &stubs[2])] {
        let got = std::fs::read(&Whole::of(&path).unwrap().path).unwrap();
        for (name, off, n) in sections(body).unwrap().into_iter().filter(planned).map(|s| (s.name, s.offset, s.bytes)) {
            let at = off as usize..(off + n) as usize;
            assert_eq!(got[at.clone()], body[at], "{name}");
        }
    }
}

/// What an earlier Basalt kept at the pack's size becomes a stub without a request, and nothing of that size stays.
#[tokio::test]
async fn files_of_a_packs_size_from_before_are_made_small_and_deleted() {
    let mut secs = secs();
    secs.push(("dspark/gguf", 6 << 20, 1 << 20));
    let mut body = pack(&secs, SIZE);
    let g = gguf(3);
    body[6 << 20..(6 << 20) + g.len()].copy_from_slice(&g);
    let file = remote(&body);
    let cache = tempfile::tempdir().unwrap();
    let at = |name: &str| cache.path().join(name);
    let parts = secs.iter().filter(|s| s.0 != "dense" && s.0 != "experts").map(|&(name, off, n)| {
        let n = if name == "dspark/gguf" { g.len() as u64 } else { n };
        (off, &body[off as usize..(off + n) as usize])
    });
    let parts = std::iter::once((0, &body[..HEADER as usize])).chain(parts).collect::<Vec<_>>();
    write_sparse(&at(&format!("{}.basalt", file.sha256)), SIZE, &parts).unwrap();
    std::fs::write(at(&format!("{}.ready3", file.sha256)), b"").unwrap();
    // a plan that was killed, a download that was, and one of an older kind
    for left in ["a.basalt", "b.basalt.tmp", "c.basalt"] {
        write_sparse(&at(left), SIZE, &[]).unwrap();
    }
    std::fs::write(at("c.ready2"), b"").unwrap();
    clean(cache.path()).await;
    let names = || std::fs::read_dir(cache.path()).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    let stubbed = format!("{}.stub1", file.sha256);
    assert_eq!(names(), [stubbed.as_str()]);
    let path = stub(&fetch::client(), "http://127.0.0.1:9/none", &file, cache.path(), Urgency::Now).await.unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() < 1 << 20);
    {
        let whole = Whole::of(&path).unwrap();
        let got = std::fs::read(&whole.path).unwrap();
        assert_eq!(got.len(), body.len());
        for (off, bytes) in &parts {
            assert_eq!(got[*off as usize..][..bytes.len()], **bytes);
        }
        // the one a killed plan left makes room for the next
        std::mem::forget(whole);
    }
    write_sparse(&at("left.basalt"), SIZE, &[]).unwrap();
    drop(Whole::of(&path).unwrap());
    assert_eq!(names(), [stubbed.as_str()]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_file_of_a_packs_size_is_there_only_while_the_engine_plans() {
    use std::os::unix::fs::PermissionsExt;
    let body = pack(&secs(), SIZE);
    let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), None).await;
    let d = tempfile::tempdir().unwrap();
    let (bin, cache, log) = (d.path().join("bin/basalt"), d.path().join("fit"), d.path().join("seen"));
    let path = stub(&fetch::client(), &url, &remote(&body), &cache, Urgency::Now).await.unwrap();
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let script = format!("#!/bin/sh\nwc -c < \"$2\" >> {}\necho '{{\"memory\": {{}}}}'\n", log.display());
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cards = Cards::default();
    for kv in ["int8", "fp8"] {
        let entry = json!({"kv": kv});
        plan(&bin, None, &path, &entry, &cards, Urgency::Now, |_| async { Ok(Cards::default()) }).await.unwrap();
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1, "only the stub");
    }
    let seen = std::fs::read_to_string(&log).unwrap();
    assert_eq!(seen.split_whitespace().collect::<Vec<_>>(), [SIZE.to_string(), SIZE.to_string()]);
}

/// Only a pack's first range goes through the repository's redirect.
#[tokio::test]
async fn a_stub_asks_the_repository_once() {
    let body = pack(&secs(), SIZE);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let cdn = serve(body.clone(), asked.clone(), None).await;
    let hops = Arc::new(Mutex::new(0));
    let seen = hops.clone();
    let app = axum::Router::new().route(
        "/p",
        axum::routing::get(move || {
            *seen.lock().unwrap() += 1;
            async move { axum::response::Redirect::temporary(&cdn) }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/p", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let cache = tempfile::tempdir().unwrap();
    stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap();
    assert_eq!((*hops.lock().unwrap(), asked.lock().unwrap().len()), (1, 5));
}

#[tokio::test]
async fn a_bad_mtp_index_is_not_cached() {
    let body = pack(&[("mtp/dense.index", HEADER, 100)], HEADER + 100);
    let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), Some(HEADER as usize)).await;
    let cache = tempfile::tempdir().unwrap();
    let e = stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap_err();
    assert!(e.contains("mtp/dense.index does not match its hash"), "{e}");
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_section_that_does_not_match_its_hash_leaves_no_stub() {
    let body = pack(&secs(), SIZE);
    let meta = secs().iter().find(|s| s.0 == "meta").unwrap().1 as usize;
    let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), Some(meta + 7)).await;
    let cache = tempfile::tempdir().unwrap();
    let e = stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap_err();
    assert!(e.contains("meta does not match its hash"), "{e}");
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0, "nothing is kept");
}

#[tokio::test]
async fn a_server_without_ranges_is_refused() {
    let app = axum::Router::new().route("/p", axum::routing::get(|| async { vec![0u8; 100] }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let e = fetch::range(&fetch::client(), &format!("http://{addr}/p"), 0, 16).await.unwrap_err();
    assert!(e.contains("HTTP 200 OK for a range"), "{e}");
}

/// A GGUF head: one string key-value and one tensor of `dims` dimensions.
fn gguf(dims: u32) -> Vec<u8> {
    let mut g = b"GGUF".to_vec();
    g.extend(3u32.to_le_bytes());
    g.extend(1u64.to_le_bytes());
    g.extend(1u64.to_le_bytes());
    g.extend(1u64.to_le_bytes());
    g.push(b'a');
    g.extend(8u32.to_le_bytes());
    g.extend(2u64.to_le_bytes());
    g.extend(b"bc");
    g.extend(1u64.to_le_bytes());
    g.push(b't');
    g.extend(dims.to_le_bytes());
    for _ in 0..dims {
        g.extend(4u64.to_le_bytes());
    }
    g.extend(0u32.to_le_bytes());
    g.extend(0u64.to_le_bytes());
    g
}

#[test]
fn a_model_with_no_context_is_planned_at_the_one_its_row_shows() {
    // nothing worth offering stays on the cards: the longest that starts with the plan's KV, at most 256K
    let short = json!({"memory": {"kv": "fp8", "context": 8192, "verdict": "ram",
                       "largest_context": {"fp8": {"starts": 1048576, "fits": 0}, "fp16": {"starts": 524288, "fits": 0}}}});
    let e = at_longest(&json!({"gpu": "0"}), &short).unwrap();
    assert_eq!(e, json!({"gpu": "0", "max-context": 262144}), "the row's context, with the plan's KV");
    assert_eq!(flags(&e), ["--gpu", "0", "--max-context", "262144"]);
    assert_eq!(at_longest(&json!({}), &short).unwrap()["max-context"], 262144);
    // the model's limit caps it
    let mut limited = short.clone();
    limited["max_context"] = json!(131072);
    assert_eq!(at_longest(&json!({}), &limited).unwrap()["max-context"], 131072);
    // a context that keeps the model on the cards: that one, not the longer one that puts experts in RAM
    let odd = json!({"memory": {"kv": "fp16", "context": 8192, "verdict": "fits",
                     "largest_context": {"fp16": {"starts": 1048576, "fits": 95000}, "fp8": {"starts": 1048576, "fits": 589824}}}});
    assert_eq!(at_longest(&json!({}), &odd).unwrap()["max-context"], 65536, "the plan's KV format's");
    // the plan at that context: the row's words and the planned context are one number
    let at =
        json!({"memory": {"kv": "fp8", "context": 262144, "largest_context": {"fp8": {"starts": 1048576, "fits": 0}}}});
    assert_eq!(at_longest(&e, &at), None, "a context named is kept");
    assert_eq!(at_longest(&json!({}), &at), None, "planned there already");
    assert_eq!(at_longest(&json!({"max-context": 65536}), &short), None, "a recommended setup's context is kept");
    let none = json!({"memory": {"kv": "fp8", "context": 8192, "largest_context": {"fp8": {"starts": 0, "fits": 0}}}});
    assert_eq!(at_longest(&json!({}), &none), None, "nothing starts: the plan says why");
    assert_eq!(at_longest(&json!({}), &json!({"update": UPDATE})), None);
}

#[test]
fn measures_a_gguf_head_and_waits_for_all_of_it() {
    let g = gguf(2);
    assert_eq!(gguf_head_len(&g), Some(g.len()));
    let mut more = g.clone();
    more.extend([7u8; 100]);
    assert_eq!(gguf_head_len(&more), Some(g.len()), "the tensor data is not the head");
    assert_eq!(gguf_head_len(&g[..g.len() - 1]), None, "a cut tensor list");
    assert_eq!(gguf_head_len(b"GGUX"), None);
}

#[tokio::test]
async fn a_stub_holds_a_drafters_gguf_head_and_not_its_weights() {
    let mut secs = secs();
    secs.push(("dspark/gguf", 6 << 20, 1 << 20));
    let mut body = pack(&secs, SIZE);
    let g = gguf(3);
    body[6 << 20..(6 << 20) + g.len()].copy_from_slice(&g);
    let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), None).await;
    let cache = tempfile::tempdir().unwrap();
    let path = stub(&fetch::client(), &url, &remote(&body), cache.path(), Urgency::Now).await.unwrap();
    let got = std::fs::read(&Whole::of(&path).unwrap().path).unwrap();
    let at = 6usize << 20;
    assert_eq!(got[at..at + g.len()], g[..], "the head is the pack's bytes");
    assert!(got[at + g.len()..at + (1 << 20)].iter().all(|&x| x == 0), "the weights are a hole");
}

#[test]
fn reads_a_header_and_picks_the_sections_the_plan_reads() {
    let f = pack(&[("tokenizer/vocab.json", 65536, 10), ("dense", 131072, 64), ("meta", 196608, 20)], 262144);
    let s = sections(&f[..65536]).unwrap();
    assert_eq!(s.len(), 3);
    assert_eq!((s[1].name.as_str(), s[1].offset, s[1].bytes), ("dense", 131072, 64));
    assert_eq!(s[2].sha256, hex::encode(Sha256::digest(vec![b'm'; 20])));
    let names: Vec<&str> = s.iter().filter(|x| planned(x)).map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["tokenizer/vocab.json", "meta"]);
    assert!(sections(b"GGUF....").is_err());
    let mut bad = f[..65536].to_vec();
    bad[12..16].copy_from_slice(&10_000u32.to_le_bytes());
    assert!(sections(&bad).is_err(), "more sections than the header holds");
}

#[test]
fn turns_an_entry_into_the_engines_flags() {
    let e = json!({"alias": "q", "model": "/m/q.basalt", "gpu": "0,1", "gpu-mode": "peer", "kv": "int8",
                   "max-context": 262144, "vision": 1, "ple-io": "ram", "kv-pool": "full", "gpu-share": ""});
    assert_eq!(
        flags(&e),
        [
            "--gpu",
            "0,1",
            "--gpu-mode",
            "peer",
            "--kv",
            "int8",
            "--kv-pool",
            "full",
            "--max-context",
            "262144",
            "--ple-io",
            "ram"
        ]
    );
    assert!(flags(&json!({})).is_empty());
}

#[tokio::test]
async fn a_plan_someone_waits_for_goes_before_the_lists() {
    let g: &'static Gate = Box::leak(Box::new(Gate::new(1)));
    let first = g.turn(Urgency::Row).await;
    let order = Arc::new(Mutex::new(Vec::new()));
    let wait = |name: &'static str, u: Urgency| {
        let order = order.clone();
        tokio::spawn(async move {
            let _t = g.turn(u).await;
            order.lock().unwrap().push(name);
            tokio::time::sleep(Duration::from_millis(5)).await;
        })
    };
    let queued = |n: usize| async move {
        let all = async {
            while g.waiting() < n {
                tokio::task::yield_now().await;
            }
        };
        let what = || format!("{} of {n} waiters are in the queue", g.waiting());
        tokio::time::timeout(Duration::from_secs(10), all).await.unwrap_or_else(|_| panic!("{}", what()));
    };
    let a = wait("list a", Urgency::Row);
    queued(1).await;
    let b = wait("list b", Urgency::Row);
    queued(2).await;
    let all = wait("whole catalog", Urgency::Sweep);
    queued(3).await;
    let c = wait("list c", Urgency::Row);
    queued(4).await;
    // a request that ends before its turn comes is skipped
    let gone = tokio::spawn(async move { g.turn(Urgency::Now).await });
    queued(5).await;
    gone.abort();
    assert!(gone.await.is_err());
    let dialog = wait("dialog", Urgency::Now);
    queued(6).await;
    assert!(order.lock().unwrap().is_empty(), "one plan at a time");
    drop(first);
    for t in [a, b, c, all, dialog] {
        t.await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["dialog", "list a", "list b", "list c", "whole catalog"]);
    let _again = tokio::time::timeout(Duration::from_secs(1), g.turn(Urgency::Row)).await.expect("the gate is free");
}

fn gpu(index: u32, vram: u64, used: u64, engine: Option<u64>) -> crate::sample::GpuNow {
    crate::sample::GpuNow {
        index,
        name: "RTX".into(),
        vram_mib: vram,
        used_mib: used,
        util: None,
        power_w: None,
        temp_c: None,
        engine_mib: engine,
        engine_usage_unknown: false,
    }
}

fn hw(gpus: Vec<crate::sample::GpuNow>) -> crate::sample::Hardware {
    crate::sample::Hardware {
        gpus,
        cpu: String::new(),
        cores: 1,
        cpu_load: 0.0,
        ram_total_mib: 0,
        ram_used_mib: 0,
        engine_ram_mib: None,
        disk: None,
        problems: vec![],
    }
}

#[test]
fn the_running_engines_memory_counts_as_free_and_is_passed_to_the_plan() {
    let running = hw(vec![gpu(0, 32607, 22000, Some(21504)), gpu(1, 16311, 3500, Some(3100))]);
    let c = Cards::of(Some(&running), true);
    assert_eq!(c.free, [(0, 32111), (1, 15911)]);
    assert_eq!(c.reclaim_flag().as_deref(), Some("0:21504,1:3100"));
    // stopped: the same cards free, nothing to reclaim; a sample from before the stop counts nothing either
    let stopped = hw(vec![gpu(0, 32607, 496, None), gpu(1, 16311, 400, None)]);
    let s = Cards::of(Some(&stopped), false);
    assert_eq!(s.reclaim_flag(), None);
    assert_eq!(s.free, c.free);
    assert_ne!(s, c, "restart assumptions changed");
    assert_eq!(Cards::of(Some(&running), false).reclaim_flag(), None);
    assert_eq!(Cards::of(None, false), Cards::default());
}

#[test]
fn missing_card_samples_are_unknown_even_when_cuda_lists_the_card() {
    for samples in [vec![], vec![gpu(3, 8192, 3000, None)]] {
        let cards = Cards::of(Some(&hw(samples.clone())), true);
        let mut a = json!({"memory":{"verdict":"no"},"cards":[{"smi":3},{"smi":5}]});
        cards.describe_restart(&mut a);
        assert_eq!(a["restart"]["unknown_vram"], if samples.is_empty() { json!([3, 5]) } else { json!([5]) });
    }
}

#[test]
fn changing_ram_engine_or_telemetry_invalidates_even_a_recent_plan() {
    let mut h = hw(vec![gpu(0, 8192, 500, Some(7200))]);
    h.ram_total_mib = 32768;
    h.ram_used_mib = 16000;
    let c = Cards::of(Some(&h), true);
    assert_eq!(c.reclaim_flag(), None);
    let mut answer = json!({"memory":{"verdict":"no"}});
    c.describe_restart(&mut answer);
    assert_eq!(answer["restart"]["unknown_vram"], json!([0]));
    assert_eq!(answer["memory"]["verdict"], "no");
    let p = Plans::default();
    p.put("p".into(), c.clone(), answer);
    for used in [15999, 16001] {
        h.ram_used_mib = used;
        assert!(p.get("p", &Cards::of(Some(&h), true), Urgency::Now).is_none());
    }
    assert!(p.get("p", &Cards { pid: Some(44), ..c.clone() }, Urgency::Now).is_none());
    assert!(p.get("p", &Cards { unknown: vec![], ..c.clone() }, Urgency::Now).is_none());
    p.0.lock().unwrap().get_mut("p").unwrap().0 -= PLAN_TTL;
    assert!(p.get("p", &c, Urgency::Now).is_none());
}

#[test]
fn a_plan_is_kept_until_the_engine_the_pack_or_the_cards_change() {
    let d = tempfile::tempdir().unwrap();
    let (bin, other_bin, pack) = (d.path().join("v1/basalt"), d.path().join("v2/basalt"), d.path().join("q.basalt"));
    for f in [&bin, &other_bin, &pack] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"x").unwrap();
    }
    let args = vec!["--kv".to_string(), "int8".to_string()];
    let k = key(&bin, &pack, &args);
    let cards = Cards { free: vec![(0, 30000)], ..Default::default() };
    let p = Plans::default();
    p.put(k.clone(), cards.clone(), json!({"memory": 1}));
    assert_eq!(p.get(&k, &cards, Urgency::Now), Some(json!({"memory": 1})));
    assert_eq!(p.get(&key(&bin, &pack, &args), &cards, Urgency::Now), Some(json!({"memory": 1})), "the same inputs");
    assert!(
        p.get(&k, &Cards { free: vec![(0, 30000 - 1)], ..Default::default() }, Urgency::Now).is_none(),
        "the cards moved"
    );
    assert_ne!(key(&other_bin, &pack, &args), k, "another engine version");
    assert_ne!(key(&bin, &pack, &["--kv".into(), "fp16".into()]), k, "other flags");
    // the pack downloaded over (another size), or deleted
    std::fs::write(&pack, b"xyz").unwrap();
    assert_ne!(key(&bin, &pack, &args), k);
    let now = key(&bin, &pack, &args);
    std::fs::remove_file(&pack).unwrap();
    assert_ne!(key(&bin, &pack, &args), now);
}

#[tokio::test]
async fn engine_switch_while_waiting_aborts_before_invoking_the_engine() {
    let before = Cards { engine: true, pid: Some(1), ..Default::default() };
    let result = plan(Path::new("unused"), None, Path::new("unused"), &json!({}), &before, Urgency::Now, |_| async {
        Ok(Cards { engine: true, pid: Some(2), ..Default::default() })
    })
    .await;
    assert!(result.unwrap_err().contains("engine changed"));
}

#[cfg(unix)]
#[tokio::test]
async fn plans_once_per_inputs_and_tells_the_engine_what_it_reclaims() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let (bin, pack, log) = (d.path().join("bin/basalt"), d.path().join("q.basalt"), d.path().join("args"));
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&pack, b"").unwrap();
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> {}\necho '{{\"memory\": {{\"verdict\": \"fits\"}}, \"error\": \"\"}}'\n",
        log.display()
    );
    std::fs::write(&bin, &script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let entry = json!({"kv": "int8"});
    let stopped = Cards { free: vec![(0, 30000)], ..Default::default() };
    let running = Cards { free: vec![(0, 30100)], reclaim: vec![(0, 21504)], engine: true, ..Default::default() };
    let a = plan(&bin, None, &pack, &entry, &running, Urgency::Now, |_| async { Ok(running.clone()) }).await.unwrap();
    assert_eq!(a["memory"]["verdict"], "fits");
    // An identical measurement can still be shared with a background request.
    let more = running.clone();
    plan(&bin, None, &pack, &entry, &more, Urgency::Row, |_| async { Ok(more.clone()) }).await.unwrap();
    let runs = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        runs.lines().collect::<Vec<_>>(),
        ["--model ".to_string()
            + &pack.display().to_string()
            + " --serve --kv int8 --plan-reclaim-mib 0:21504 --gpu-plan"]
    );
    // what an engine or a model refuses whatever is free is kept as well
    std::fs::write(
        &bin,
        format!("#!/bin/sh\necho x >> {}\necho '{{\"error\": \"gpu-mode peer: no\"}}'\n", log.display()),
    )
    .unwrap();
    let (peer, more) = (json!({"gpu-mode": "peer"}), Cards { available_ram_mib: Some(1), ..stopped.clone() });
    for cards in [&stopped, &more] {
        plan(&bin, None, &pack, &peer, cards, Urgency::Row, |_| async { Ok(cards.clone()) }).await.unwrap();
    }
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().filter(|l| *l == "x").count(), 1);
    std::fs::write(&bin, &script).unwrap();
    std::fs::write(&log, &runs).unwrap();
    // stopped: planned once more, without the flag, then kept too
    for _ in 0..2 {
        plan(&bin, None, &pack, &entry, &stopped, Urgency::Row, |_| async { Ok(stopped.clone()) }).await.unwrap();
    }
    let runs = std::fs::read_to_string(&log).unwrap();
    assert_eq!(runs.lines().count(), 2, "{runs}");
    assert!(runs.lines().nth(1).unwrap().ends_with("--serve --kv int8 --gpu-plan"), "{runs}");
}

#[test]
fn an_engine_without_the_memory_section_asks_for_an_update() {
    assert_eq!(answer(&json!({"cards": [], "error": ""}))["update"], UPDATE);
    // a refusal of the cards has no memory section either: it is the engine's error, not an update
    let no = answer(&json!({"cards": [], "error": "gpu-mode peer: X takes at most 4 cards; gpu names 8"}));
    assert!(no.get("update").is_none() && no["memory"].is_null());
    assert_eq!(no["error"], "gpu-mode peer: X takes at most 4 cards; gpu names 8");
    let a = answer(&json!({"memory": null, "memory_reason": "split", "cards": [{"name": "RTX 5090"}], "error": ""}));
    assert!(a["memory"].is_null() && a["reason"] == "split" && a.get("update").is_none());
}

#[test]
fn only_background_checks_tolerate_ram_noise_away_from_a_limit() {
    let old = Cards { available_ram_mib: Some(4096), ..Default::default() };
    let now = Cards { available_ram_mib: Some(4000), ..Default::default() };
    let answer = |needed: u64| json!({"memory":{"host":{"total":needed<<20,"available":4096u64<<20}}});
    assert!(old.reusable(&now, &answer(3500), Urgency::Row));
    assert!(!old.reusable(&now, &answer(3500), Urgency::Now));
    assert!(!old.reusable(&now, &answer(4020), Urgency::Row));
    assert!(!old.reusable(&Cards { pid: Some(5), ..now }, &answer(3500), Urgency::Row));
}

/// A change of 1.5 GiB (a program started and stopped) re-plans nothing while the plan's RAM need stays on one side.
#[test]
fn a_large_ram_change_that_cannot_flip_the_fit_keeps_the_plan() {
    let ram = |mib| Cards { available_ram_mib: Some(mib), ..Default::default() };
    let answer = |needed: u64| json!({"memory":{"host":{"total":needed<<20,"available":8192u64<<20}}});
    let (old, now) = (ram(8192), ram(6656));
    assert!(old.reusable(&now, &answer(3500), Urgency::Row), "fits before and after");
    assert!(ram(3000).reusable(&ram(1500), &answer(3500), Urgency::Row), "does not fit before or after");
    assert!(!old.reusable(&now, &answer(7000), Urgency::Row), "the change crosses the need");
    assert!(!old.reusable(&now, &answer(3500), Urgency::Now));
}

/// Free VRAM moves by a few MiB all the time: a row's plan outlives that, not a change that crosses what it needs.
#[test]
fn a_rows_plan_outlives_vram_drift_that_cannot_change_it() {
    let cards = |free: u64| Cards {
        free: vec![(3, free), (4, 9000)],
        available_ram_mib: Some(64000),
        ram_total_mib: Some(96000),
        ..Default::default()
    };
    let plan = |verdict: &str, used: u64, experts: u64, off: u64| {
        json!({"error": "", "cards": [{"visible": 0, "smi": 3}], "memory": {"verdict": verdict,
            "cards": [{"visible": 0, "role": "main", "free": 30000u64 << 20, "used": used << 20, "reserve": 500u64 << 20,
                       "experts": {"bytes": experts << 20}, "kv": {"bytes": 0, "full": 0}}],
            "experts": {"total": 100, "bytes": 40000u64 << 20},
            "host": {"total": 20000u64 << 20, "available": 64000u64 << 20, "experts": off, "expert_bytes": (off * 400) << 20}}})
    };
    let keeps = |a: &Value, free: u64| cards(30000).reusable(&cards(free), a, Urgency::Row);
    let roomy = plan("fits", 20000, 0, 0);
    assert!(keeps(&roomy, 29940) && keeps(&roomy, 30060));
    assert!(!keeps(&roomy, 29500) && !keeps(&roomy, 30500), "more than the margin a setup keeps");
    assert!(!cards(30000).reusable(&cards(29999), &roomy, Urgency::Now), "a dialog's plan is exact");
    // 40 MiB to spare, and 40 MiB more than the margin
    let (edge, margin) = (plan("fits", 29460, 0, 0), plan("fits", 29500 - MARGIN_MIB - 40, 0, 0));
    assert!(keeps(&edge, 29970) && !keeps(&edge, 29950));
    assert!(keeps(&margin, 29970) && !keeps(&margin, 29950));
    // caches that grow to the whole context count at their full size
    let mut pool = roomy.clone();
    pool["memory"]["cards"][0]["kv"]["full"] = json!(9460u64 << 20);
    assert!(keeps(&pool, 29970) && !keeps(&pool, 29950));
    // the experts on a full card make way, until all of them would fit or the rest would not
    let full = plan("ram", 29500, 9000, 50);
    assert!(keeps(&full, 29800) && keeps(&full, 30300));
    assert!(!keeps(&plan("ram", 29500, 9000, 0), 30010), "all of its experts are nearly on the card");
    assert!(!keeps(&plan("ram", 29500, 300, 50), 29990), "little but the experts it cannot do without");
    // whole across two cards, the main one full: its experts move to the other while the two have room together
    let across = |spare: u64| {
        let mut p = plan("fits", 29500, 9000, 0);
        p["cards"].as_array_mut().unwrap().push(json!({"visible": 1, "smi": 4}));
        p["memory"]["cards"].as_array_mut().unwrap().push(json!({"visible": 1, "role": "peer", "free": 9000u64 << 20,
            "used": (9000 - spare) << 20, "reserve": 0, "experts": {"bytes": 5000u64 << 20}}));
        p
    };
    assert!(keeps(&across(2000), 29950) && !keeps(&across(30), 29950));
    // what does not start stays so with less memory, not with what it lacks
    let no = plan("no", 29700, 0, 0);
    assert!(keeps(&no, 29900) && keeps(&no, 30100) && !keeps(&no, 30200));
    // a card the plan does not use may do what it likes
    let other = Cards { free: vec![(3, 30000), (4, 2000)], ..cards(30000) };
    assert!(cards(30000).reusable(&other, &edge, Urgency::Row));
    // a refusal of the settings does not depend on memory
    assert!(keeps(&json!({"error": "gpu-mode peer: M runs one card", "memory": null}), 9000));
}

/// A server with two catalog models of three versions each, all on it, and a stand-in engine that logs every plan. The
/// plan of a "Held" version does not return until `go` exists.
#[cfg(unix)]
struct Bench {
    dir: tempfile::TempDir,
    app: Arc<App>,
    gpus: Vec<crate::hw::Gpu>,
}

#[cfg(unix)]
impl Bench {
    fn new(cards: usize) -> Bench {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        let paths = crate::settings::Paths::new(dir.path().to_path_buf());
        let eng = paths.engines().join("v9.0.0");
        let bin = crate::engine::source::engine_binary(&eng);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        let answer = json!({"error": "", "kv": {"supported": ["int8", "fp8"]}, "cards": [], "memory": {"verdict": "ram",
            "why": "", "kv": "int8", "context": 65536, "cards": [], "host": {"total": 1, "available": 2, "experts": 5,
            "expert_bytes": 5}, "experts": {"total": 10, "bytes": 10},
            "largest_context": {"int8": {"starts": 70000, "fits": 0}, "fp8": {"starts": 70000, "fits": 0}}}});
        let script = format!(
            "#!/bin/sh\nfor a; do [ \"$prev\" = --model ] && m=\"${{a##*/}}\"; prev=\"$a\"; done\n\
             case \"$*\" in *--gpu-mode*) r=1;; esac\nshift 3\necho \"$m $*\" >> '{log}'\n\
             case \"$m\" in Held*) while [ ! -e '{go}' ]; do sleep 0.02; done;; esac\n\
             if [ \"$r\" ]; then echo '{{\"error\":\"gpu-mode peer: it runs one card\"}}'; else echo '{answer}'; fi\n",
            log = at("plans").display(),
            go = at("go").display(),
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = |id: &str| {
            let packs: Vec<String> = ["UD-IQ1_S", "NVFP4", "Q8_0"].iter().map(|q| format!("{id}-{q}.basalt")).collect();
            json!({"id": id, "name": id, "guide": "m.md", "maxContext": 262144, "expertsInRam": true, "pack": "here",
                   "packs": packs, "recommend": {"kv": ["int8", "fp8"], "context": 262144}})
        };
        std::fs::create_dir_all(eng.join("docs/models")).unwrap();
        let catalog = json!({"models": [model("Held"), model("Free")]});
        std::fs::write(eng.join("docs/models/models.json"), catalog.to_string()).unwrap();
        install::activate(&paths, "v9.0.0").unwrap();
        std::fs::create_dir_all(at("models")).unwrap();
        for m in catalog["models"].as_array().unwrap() {
            for f in m["packs"].as_array().unwrap() {
                std::fs::write(at("models").join(f.as_str().unwrap()), f.as_str().unwrap()).unwrap();
            }
        }
        let (app, _) = crate::api::tests::app_for_test(dir.path());
        app.settings.write().unwrap().model_dirs =
            vec![crate::settings::ModelDir { path: at("models"), writable: true }];
        *app.speeds.lock().unwrap() = Some((
            Instant::now(),
            Arc::new(vec![crate::runs::Speed {
                model: "x".into(),
                quant: "x".into(),
                card: "x".into(),
                tps: 1,
                runs: 1,
            }]),
        ));
        let gpu = |index| crate::hw::Gpu { index, name: "RTX".into(), sm: "12.0".into(), vram_mib: 32000, used_mib: 0 };
        Bench { dir, app, gpus: (0..cards as u32).map(gpu).collect() }
    }

    async fn ask(&self, model: &str, file: Option<&str>) -> Value {
        let b = Ask { model: model.into(), pack: None, file: file.map(Into::into), entry: None, background: true };
        let answer = tokio::time::timeout(Duration::from_secs(60), fit(&self.app, &self.gpus, b)).await;
        answer.expect("an answer without the held plans").unwrap_or_else(|e| panic!("{}", e.1))
    }

    /// The plans made so far of the packs whose name starts with `model`.
    fn plans(&self, model: &str) -> Vec<String> {
        let log = std::fs::read_to_string(self.dir.path().join("plans")).unwrap_or_default();
        log.lines().filter(|l| l.starts_with(model)).map(str::to_string).collect()
    }

    fn go(&self) {
        std::fs::write(self.dir.path().join("go"), "").unwrap();
    }

    fn machine(&self) -> crate::hw::Machine {
        crate::hw::Machine {
            os: "linux".into(),
            os_name: String::new(),
            arch: "x64".into(),
            glibc: None,
            cpu: String::new(),
            cores: 1,
            ram_mib: 1 << 17,
            ram_free_mib: 1 << 17,
            disks: vec![],
            gpus: self.gpus.clone(),
            driver: None,
            cuda: None,
            problems: vec![],
        }
    }
}

#[cfg(unix)]
fn each_once(plans: &[String]) {
    let mut seen = std::collections::HashSet::new();
    assert!(plans.iter().all(|p| seen.insert(p)), "planned twice: {plans:#?}");
}

/// A row's answer needs the plans of its own model's versions, each made once, whoever asks: the row, asked for twice at
/// once, the version picker, and the whole catalog's setups after them.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_row_waits_for_its_own_model_and_nothing_is_planned_twice() {
    for cards in [1, 2] {
        let b = Bench::new(cards);
        let (first, second) = tokio::join!(b.ask("Free", None), b.ask("Free", None));
        assert_eq!(first["recommended"], "Free-NVFP4.basalt", "{first}");
        assert_eq!((&first["file"], &first["setup"]), (&second["file"], &second["setup"]));
        assert!(b.plans("Held").is_empty(), "no other model was planned");
        // the setup is planned at the guide's context, then at the one that starts here
        let planned = b.plans("Free");
        each_once(&planned);
        assert_eq!(planned.len(), if cards == 1 { 6 } else { 9 }, "{planned:#?}");
        assert_eq!(b.ask("Free", Some("Free-NVFP4.basalt")).await["file"], "Free-NVFP4.basalt");
        assert_eq!(b.plans("Free").len(), planned.len(), "the picker reads the same plans");
        b.go();
        let setups = crate::api::recommend_for(&b.app, &b.machine()).await;
        assert_eq!(setups.iter().map(|s| s.model.as_str()).collect::<Vec<_>>(), ["Held", "Free"]);
        assert_eq!(setups[1].file, "Free-NVFP4.basalt");
        assert_eq!(b.plans("Free").len(), planned.len(), "nor does the recommendation plan them again");
        each_once(&b.plans("Held"));
        b.ask("Held", None).await;
        assert_eq!(b.plans("Held").len(), planned.len(), "the row reads the recommendation's plans");
    }
}

#[test]
fn settings_without_a_context_plan_the_engine_default() {
    for entry in [json!({"model":"demo"}), json!({"max-context":null})] {
        let entry = configured(entry);
        assert_eq!(flags(&entry), ["--max-context", "8192"]);
        assert!(
            at_longest(&entry, &json!({"memory":{"kv":"int8","largest_context":{"int8":{"starts":524288}}}})).is_none()
        );
    }
    assert_eq!(configured(json!({"max-context":65536}))["max-context"], 65536);
}

#[tokio::test]
async fn only_an_engine_confirmed_multi_gpu_plan_replaces_a_rejection() {
    let devices = ["0".to_owned(), "2".to_owned()];
    let entry = json!({"gpu":"0","kv":"int8"});
    let no = json!({"memory":{"verdict":"no"}});
    let split = choose_plan(entry.clone(), &devices, false, async |e| {
        if e["gpu-mode"].is_null() {
            return Ok(no.clone());
        }
        assert_eq!(e["gpu-mode"], "split");
        assert_eq!(e["gpu"], "0,2");
        assert_eq!(e["kv"], "int8");
        Ok(json!({"memory":{"verdict":"fits","cards":[{"role":"main"},{"role":"split"}],
            "context":e["max-context"],"kv":"int8","largest_context":{"int8":{"fits":65536,"starts":65536}}}}))
    })
    .await
    .unwrap();
    assert_eq!(split["entry"], json!({"gpu":"0,2","gpu-mode":"split","kv":"int8","max-context":65536}));
    assert_eq!(split["memory"]["context"], 65536);

    let peer = choose_plan(entry.clone(), &devices, false, async |e| {
        Ok(match e["gpu-mode"].as_str() {
            Some("split") => json!({"error":"split is unsupported"}),
            Some("peer") => json!({"memory":{"verdict":"ram","cards":[{},{}]}}),
            _ => no.clone(),
        })
    })
    .await
    .unwrap();
    assert_eq!(peer["entry"]["gpu-mode"], "peer");
    for cards in [&devices[..], &devices[..1], &[]] {
        let result = choose_plan(entry.clone(), cards, false, async |e| {
            if !e["gpu-mode"].is_null() {
                assert_eq!(cards.len(), 2);
                return Ok(json!({"error":"mode unsupported"}));
            }
            Ok(no.clone())
        })
        .await
        .unwrap();
        assert_eq!(result["entry"], entry);
        assert_eq!(result["memory"]["verdict"], "no");
    }
    choose_plan(entry, &devices, false, async |e| {
        assert_eq!(e["gpu"], "0");
        Ok(json!({"memory":{"verdict":"fits"}}))
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_context_increase_keeps_the_working_split() {
    for limit in [131072, 1048576] {
        let result = choose_plan(json!({}), &["0".into(), "1".into()], false, async |e| {
            if e["gpu-mode"].is_null() {
                return Ok(json!({"memory":{"verdict":"no"}}));
            }
            assert_eq!(e["gpu-mode"], "split");
            if !e["max-context"].is_null() {
                assert_eq!(e["max-context"], if limit == 131072 { 131072 } else { 524288 });
                return Ok(json!({"memory":{"verdict":"no"}}));
            }
            Ok(json!({"max_context":limit,"memory":{"cards":[{},{}],"verdict":"fits","context":8192,
                "kv":"fp16","largest_context":{"fp16":{"fits":573440,"starts":573440}}}}))
        })
        .await
        .unwrap();
        assert_eq!(result["memory"]["context"], 8192);
        assert_eq!(result["entry"]["gpu-mode"], "split");
    }
}

fn card(free: u64, used: u64, reserve: u64) -> Value {
    json!({"role":"main","free":free * 1048576,"used":used * 1048576,"reserve":reserve * 1048576})
}

#[tokio::test]
async fn a_recommended_setup_that_misses_is_planned_at_the_context_that_fits() {
    let entry = json!({"gpu":"0","kv":"fp16","max-context":65536});
    let devices = ["0".to_owned()];
    // the engine's numbers: fp16 fits 52K once the margin is kept, fp8 fits more
    let plan = |e: Value| {
        let context = e["max-context"].as_u64().unwrap();
        let reserve = e["vram-reserve-mib"].as_u64().unwrap_or(0);
        let kv = e["kv"].as_str().unwrap().to_owned();
        let needs = if kv == "fp16" { context / 16 } else { context / 40 };
        let verdict = if 8000 + needs + reserve + 1024 <= 12288 { "fits" } else { "no" };
        json!({"memory":{"verdict":verdict,"kv":kv,"context":context,"cards":[card(12288, 8000 + needs, reserve + 1024)],
            "largest_context":{"fp16":{"fits":(12288 - 9024 - reserve) * 16},"fp8":{"fits":(12288 - 9024 - reserve) * 40}}}})
    };
    let result = choose_plan(entry.clone(), &devices, true, async |e| Ok(plan(e))).await.unwrap();
    assert_eq!(result["memory"]["verdict"], "fits");
    assert!(result["entry"]["max-context"].as_u64().unwrap() < 65536);
    assert_eq!(result["entry"]["kv"], "fp16", "the same KV format first");
    assert_eq!(result["entry"]["vram-reserve-mib"], 1024 + MARGIN_MIB, "the engine's reserve and the margin");
    assert_eq!(result["reduced"]["from"], 65536);
    // not recommended: the verdict stays what the engine said
    let plain = choose_plan(entry.clone(), &devices, false, async |e| Ok(plan(e))).await.unwrap();
    assert_eq!(plain["memory"]["verdict"], "no");
    assert!(plain["reduced"].is_null());
    // a setup with room is left as it is
    let roomy = choose_plan(json!({"gpu":"0","kv":"fp16","max-context":8192}), &devices, true, async |e| Ok(plan(e)))
        .await
        .unwrap();
    assert!(roomy["reduced"].is_null());
    assert!(roomy["entry"]["vram-reserve-mib"].is_null());
    // the same KV format has no room worth offering: the smaller format takes over
    let squeezed = choose_plan(entry, &devices, true, async |e| {
        let mut p = plan(e);
        p["memory"]["largest_context"]["fp16"]["fits"] = json!(2048);
        if p["memory"]["kv"] == "fp16" {
            p["memory"]["verdict"] = json!("no");
        }
        Ok(p)
    })
    .await
    .unwrap();
    assert_eq!(squeezed["entry"]["kv"], "fp8");
    assert_eq!(squeezed["reduced"]["kv"], true);
}

#[tokio::test]
async fn an_expert_model_on_two_cards_is_planned_peer_and_kept_when_it_holds_more_experts() {
    let devices = ["0".to_owned(), "1".to_owned()];
    let entry = json!({"gpu":"0","kv":"int8","max-context":262144});
    let single = json!({"memory":{"verdict":"ram","cards":[{}],"experts":{"total":10240},"host":{"experts":4000}}});
    let peer = |in_ram: u64| json!({"memory":{"verdict":"ram","cards":[{},{}],"experts":{"total":10240},"host":{"experts":in_ram}}});
    let kept = choose_plan(entry.clone(), &devices, true, async |e| {
        Ok(if e["gpu-mode"] == "peer" {
            assert_eq!(e["gpu"], "0,1");
            assert_eq!(e["max-context"], 262144, "the layouts are compared at one context");
            peer(1000)
        } else {
            single.clone()
        })
    })
    .await
    .unwrap();
    assert_eq!(kept["entry"]["gpu-mode"], "peer");
    // peer that keeps no more experts on the cards does not replace the single card
    let same = choose_plan(entry.clone(), &devices, true, async |e| {
        Ok(if e["gpu-mode"] == "peer" { peer(4000) } else { single.clone() })
    })
    .await
    .unwrap();
    assert!(same["entry"]["gpu-mode"].is_null());
    // a dense model, and a model that fits one card whole, are not planned across the cards
    for one in [
        json!({"memory":{"verdict":"ram","cards":[{}],"experts":{"total":0},"host":{}}}),
        json!({"memory":{"verdict":"fits","cards":[{}],"experts":{"total":10240}}}),
    ] {
        let result = choose_plan(entry.clone(), &devices, true, async |e| {
            assert!(e["gpu-mode"].is_null());
            Ok(one.clone())
        })
        .await
        .unwrap();
        assert!(result["entry"]["gpu-mode"].is_null());
    }
}

/// `choose_plan` with its log dropped.
async fn choose_plan<Fut: std::future::Future<Output = Result<Value, String>>>(
    entry: Value,
    devices: &[String],
    recommended: bool,
    measure: impl Fn(Value) -> Fut,
) -> Result<Value, String> {
    super::choose_plan(entry, devices, recommended, measure, |_| {}).await
}

/// The plans of a mixture-of-experts model on two cards: the first one starts with experts in RAM, a longer context
/// starts too, and peer holds more experts. `fail` names the check that fails and why.
fn moe_with(fail: Option<(&'static str, &'static str)>) -> impl Fn(Value) -> std::future::Ready<Result<Value, String>> {
    move |e: Value| {
        let step = match (e["gpu-mode"].is_null(), e["vram-reserve-mib"].is_null(), e["max-context"].is_null()) {
            (false, _, _) => "peer",
            (_, false, _) => "margin",
            (_, _, false) => "longer",
            _ => "main",
        };
        if let Some((_, why)) = fail.filter(|(at, _)| *at == step) {
            return std::future::ready(Err(why.into()));
        }
        let context = e["max-context"].as_u64().unwrap_or(8192);
        let cards = if step == "peer" { json!([{}, {}]) } else { json!([card(16000, 15000, 900)]) };
        std::future::ready(Ok(
            json!({"memory":{"verdict":"ram","kv":"int8","context":context,"cards":cards,"experts":{"total":1000},
            "host":{"experts":if step == "peer" { 100 } else { 600 }},
            "largest_context":{"int8":{"fits":0,"starts":1048576}}}}),
        ))
    }
}

#[tokio::test]
async fn a_failed_optional_check_keeps_the_verified_plan() {
    let devices = ["0".to_owned(), "1".to_owned()];
    let entry = json!({"gpu":"0"});
    let why = "the engine gave no plan: error: out of memory";
    let good = choose_plan(entry.clone(), &devices, false, moe_with(None)).await.unwrap();
    assert_eq!(good["entry"], json!({"gpu":"0,1","gpu-mode":"peer","max-context":262144}));
    // peer fails: the single-card plan, at its longer context, and one line says so
    let lines = std::cell::RefCell::new(Vec::new());
    let log = |l: &str| lines.borrow_mut().push(l.to_owned());
    let kept = super::choose_plan(entry.clone(), &devices, false, moe_with(Some(("peer", why))), log).await.unwrap();
    assert_eq!(lines.borrow().len(), 1);
    assert!(lines.borrow()[0].contains("--gpu-mode peer") && lines.borrow()[0].ends_with(why));
    assert_eq!(kept["entry"], json!({"gpu":"0","max-context":262144}));
    assert_eq!(kept["memory"]["verdict"], "ram");
    // the longer context fails: the plan at the context that was verified
    let kept = choose_plan(entry.clone(), &devices[..1], false, moe_with(Some(("longer", why)))).await.unwrap();
    assert_eq!(kept["entry"], entry);
    assert_eq!(kept["memory"]["context"], 8192);
    // the margin of a recommended setup on the edge fails: the setup as it was planned
    let setup = json!({"gpu":"0","max-context":65536});
    let kept = choose_plan(setup.clone(), &devices[..1], true, moe_with(Some(("margin", why)))).await.unwrap();
    assert_eq!(kept["entry"], setup);
    assert!(kept["reduced"].is_null());
}

#[tokio::test]
async fn a_failed_main_plan_or_a_changed_engine_ends_the_answer() {
    let devices = ["0".to_owned(), "1".to_owned()];
    let entry = json!({"gpu":"0"});
    let main = choose_plan(entry.clone(), &devices, false, moe_with(Some(("main", "no pack")))).await;
    assert_eq!(main.unwrap_err(), "no pack");
    let old = Cards { pid: Some(1), ..Default::default() };
    let changed: &'static str = old.check_session(&Cards::default()).unwrap_err().leak();
    assert_eq!(changed, CHANGED);
    for step in ["longer", "peer"] {
        let r = choose_plan(entry.clone(), &devices, false, moe_with(Some((step, changed)))).await;
        assert_eq!(r.unwrap_err(), changed, "{step}");
    }
    let setup = json!({"gpu":"0","max-context":65536});
    let r = choose_plan(setup, &devices, true, moe_with(Some(("margin", changed)))).await;
    assert_eq!(r.unwrap_err(), changed);
}

#[test]
fn a_setup_starts_only_the_version_it_is_of() {
    use crate::recommend::Setup;
    let setup = || Setup {
        title: String::new(),
        model: "Qwen4-35B-A3B".into(),
        measured: false,
        source: String::new(),
        entry: json!({"gpu": "0", "kv": "int8", "max-context": 262144}),
        reasons: json!({}),
        fit: "vram".into(),
        fit_note: String::new(),
        in_use_gib: None,
        pack_gib: 0.,
        vram_gib: 0,
        ram_gib: 0,
        speed_tps: None,
        estimated_tps: None,
        recommended: true,
        why: String::new(),
        file: "M-NVFP4.basalt".into(),
    };
    let main = "0".to_string();
    let entry = setup().entry;
    assert_eq!(first_entry(None, Some(setup()), "M-NVFP4.basalt", Some(&main)), (entry, true));
    // another version finds its own context from its own plan
    assert_eq!(first_entry(None, Some(setup()), "M-MXFP8.basalt", Some(&main)), (json!({"gpu": "0"}), false));
    assert_eq!(first_entry(None, None, "M-NVFP4.basalt", None), (json!({}), false));
    let asked = json!({"kv": "fp8", "max-context": 4096});
    assert_eq!(first_entry(Some(asked.clone()), Some(setup()), "M-NVFP4.basalt", Some(&main)), (asked, false));
}

#[tokio::test]
async fn published_versions_use_only_the_named_repository_in_catalog_order() {
    let m = json!({"packs":["q-small.basalt","q-large.basalt"],"packSources":{"q-small.basalt":"test/small"}});
    let named = |file: &str, size: u64| RemoteFile { file: file.into(), size, ..remote(b"test") };
    {
        let mut list = LIST.get_or_init(Default::default).lock().unwrap();
        list.insert("test/main".into(), (Instant::now(), vec![named("q-small.basalt", 9), named("q-large.basalt", 4)]));
        list.insert(
            "test/small".into(),
            (Instant::now(), vec![named("dir/q-small.basalt", 2), named("q-large.basalt", 8)]),
        );
    }
    let http = reqwest::Client::new();
    let versions = published(&http, &m, "test/main", None).await.unwrap();
    assert_eq!(versions.iter().map(|v| v.size).collect::<Vec<_>>(), [2, 4]);
    let one = published(&http, &m, "test/main", Some("q-small.basalt")).await.unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].file, "dir/q-small.basalt");
}

#[tokio::test]
async fn published_versions_refuse_a_duplicate_path_in_the_declared_repository() {
    let m = json!({"packs":["q.basalt"],"packSources":{"q.basalt":"test/duplicate"}});
    let files = ["v/q.basalt", "w/q.basalt"].map(|name| RemoteFile { file: name.into(), ..remote(b"file") });
    LIST.get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert("test/duplicate".into(), (Instant::now(), files.to_vec()));
    let result = published(&reqwest::Client::new(), &m, "test/main", Some("q.basalt")).await;
    assert!(matches!(result, Err(e) if e.contains("multiple packs")));
}
