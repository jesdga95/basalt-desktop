//! A pack's header, and the stub a pack that is not here is planned from.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use sha2::{Digest, Sha256};

use super::plans::{Gate, Urgency};
use crate::models::RemoteFile;
use basalt_common::fetch;

/// A `.basalt` pack's header: the magic, the section count at byte 12, then a 128-byte entry per section.
pub const HEADER: u64 = 65536;
pub(super) const MAGIC: &[u8] = b"BASALTMF";
pub(super) const ENTRY: usize = 128;
/// The extension of a stub: the pack's size and the parts of it a plan reads, one after the other. The engine wants a
/// file of the pack's size, so `Whole` writes one for the length of a plan. Check the sections against the plan before reuse.
const STUB: &str = "stub1";

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub offset: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// The sections of a pack header; an error for anything that is not one.
pub fn sections(head: &[u8]) -> Result<Vec<Section>, String> {
    if head.len() < 16 || &head[..8] != MAGIC {
        return Err("not a .basalt pack".into());
    }
    let n = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    if 64 + n * ENTRY > head.len() {
        return Err(format!("the header lists {n} sections, more than it holds"));
    }
    (0..n)
        .map(|i| {
            let e = &head[64 + i * ENTRY..64 + (i + 1) * ENTRY];
            let name = String::from_utf8(e[..64].iter().take_while(|&&b| b != 0).copied().collect())
                .map_err(|_| format!("section {i} has no name"))?;
            Ok(Section {
                name,
                offset: u64::from_le_bytes(e[64..72].try_into().unwrap()),
                bytes: u64::from_le_bytes(e[72..80].try_into().unwrap()),
                sha256: hex::encode(&e[80..112]),
            })
        })
        .collect()
}

/// The sections the engine's plan reads: the metadata, both dense indexes, the expert and STQ layouts and the tokenizer.
pub fn planned(s: &Section) -> bool {
    matches!(s.name.as_str(), "meta" | "dense.index" | "mtp/dense.index" | "experts.layout" | "stq.layout")
        || s.name.starts_with("tokenizer/")
}

/// The GGUF files a pack carries (`<part>/gguf`, a drafter's weights) whose tensor list the plan reads: only their head is
/// fetched, which their hash, of the whole section, cannot check.
pub fn gguf_head(s: &Section) -> bool {
    s.name.ends_with("/gguf")
}

/// The length of a GGUF file's head (the header, its key-values and its tensor list) in `b`; None while `b` holds less.
pub fn gguf_head_len(b: &[u8]) -> Option<usize> {
    struct R<'a>(&'a [u8], usize);
    impl R<'_> {
        fn take(&mut self, n: usize) -> Option<&[u8]> {
            let s = self.0.get(self.1..self.1.checked_add(n)?)?;
            self.1 += n;
            Some(s)
        }
        fn u32(&mut self) -> Option<u32> {
            self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        }
        fn u64(&mut self) -> Option<u64> {
            self.take(8).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        }
        fn string(&mut self) -> Option<()> {
            let n = usize::try_from(self.u64()?).ok()?;
            self.take(n).map(|_| ())
        }
        fn value(&mut self, t: u32) -> Option<()> {
            match t {
                0 | 1 | 7 => self.take(1).map(|_| ()),
                2 | 3 => self.take(2).map(|_| ()),
                4..=6 => self.take(4).map(|_| ()),
                10..=12 => self.take(8).map(|_| ()),
                8 => self.string(),
                9 => {
                    let (et, n) = (self.u32()?, self.u64()?);
                    (0..n).try_for_each(|_| self.value(et))
                }
                _ => None,
            }
        }
    }
    let mut r = R(b, 0);
    if r.take(4)? != b"GGUF" {
        return None;
    }
    r.u32()?;
    let (tensors, kvs) = (r.u64()?, r.u64()?);
    for _ in 0..kvs {
        r.string()?;
        let t = r.u32()?;
        r.value(t)?;
    }
    for _ in 0..tensors {
        r.string()?;
        let dims = usize::try_from(r.u32()?).ok()?;
        r.take(dims.checked_mul(8)?.checked_add(12)?)?;
    }
    Some(r.1)
}

/// The head of a GGUF section, fetched in growing ranges until its tensor list ends.
async fn gguf_head_bytes(http: &reqwest::Client, url: &str, s: &Section) -> Result<Vec<u8>, String> {
    let mut n = (1u64 << 20).min(s.bytes);
    loop {
        let (b, _) = fetch::range(http, url, s.offset, n).await?;
        if let Some(len) = gguf_head_len(&b) {
            return Ok(b[..len].to_vec());
        }
        if n == s.bytes || n >= fetch::RANGE_MAX {
            return Err(format!("section {}: no GGUF tensor list in its first {n} bytes", s.name));
        }
        n = (n * 4).min(s.bytes).min(fetch::RANGE_MAX);
    }
}

/// Stubs fetched at a time, over every request.
const AT_ONCE: usize = 4;
/// Ranges of one stub fetched at a time.
const RANGES: usize = 3;

/// One at a time per `key`: whoever comes second waits, then finds the first one's result.
pub(super) async fn alone(key: String) -> tokio::sync::OwnedMutexGuard<()> {
    static BUSY: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let lock = BUSY.get_or_init(Default::default).lock().unwrap().entry(key).or_default().clone();
    lock.lock_owned().await
}

/// What a stub holds, by offset in the pack: `(offset, bytes, where in the stub)`, and the pack's size.
type Index = (u64, Vec<(u64, u64, u64)>);

fn index(f: &mut std::fs::File) -> std::io::Result<Index> {
    use std::io::Read;
    let mut word = || -> std::io::Result<u64> {
        let mut b = [0; 8];
        f.read_exact(&mut b)?;
        Ok(u64::from_le_bytes(b))
    };
    let (size, n) = (word()?, word()?);
    let mut at = 16 + n * 16;
    let mut parts = Vec::new();
    for _ in 0..n {
        let (offset, bytes) = (word()?, word()?);
        parts.push((offset, bytes, at));
        at += bytes;
    }
    Ok((size, parts))
}

/// Up to `n` bytes at `offset` of the pack at `path`, or of the pack a stub at `path` is of; None when the stub has no
/// part from there.
pub(super) fn bytes_of(path: &Path, offset: u64, n: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let (mut at, mut n) = (offset, n);
    if path.extension().is_some_and(|e| e == STUB) {
        let (_, len, held) = index(&mut f).ok()?.1.into_iter().find(|p| p.0 == offset)?;
        (at, n) = (held, n.min(len));
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    f.take(n).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The sections of the pack at `path`, or of the pack a stub at `path` is of.
pub(super) fn sections_of(path: &Path) -> Option<Vec<Section>> {
    sections(&bytes_of(path, 0, HEADER)?).ok()
}

/// The bytes of section `s` in a stub already in `cache`: the versions of a model share their tokenizer.
fn held(cache: &Path, s: &Section) -> Option<Vec<u8>> {
    let read = |stub: PathBuf| -> Option<Vec<u8>> {
        if stub.extension()? != STUB {
            return None;
        }
        let same = sections_of(&stub)?.into_iter().find(|x| x.sha256 == s.sha256 && x.bytes == s.bytes)?;
        let bytes = bytes_of(&stub, same.offset, same.bytes)?;
        (hex::encode(Sha256::digest(&bytes)) == s.sha256).then_some(bytes)
    };
    std::fs::read_dir(cache).ok()?.flatten().find_map(|e| read(e.path()))
}

/// A section's bytes while a stub that needs them is being made.
type Bytes = tokio::sync::OnceCell<Vec<u8>>;

/// The bytes of planned section `s`, checked: another stub's, the ones being fetched for another stub, or fetched.
/// The answer is kept until the caller drops it, which it does once its stub is in `cache`.
async fn section(
    http: &reqwest::Client,
    url: &str,
    file: &str,
    cache: &Path,
    s: &Section,
) -> Result<Arc<Bytes>, String> {
    static COMING: OnceLock<Mutex<HashMap<String, Weak<Bytes>>>> = OnceLock::new();
    let cell = {
        let mut coming = COMING.get_or_init(Default::default).lock().unwrap();
        coming.retain(|_, c| c.strong_count() > 0);
        let key = format!("{}\u{0}{}", cache.display(), s.sha256);
        coming.get(&key).and_then(Weak::upgrade).unwrap_or_else(|| {
            let new = Arc::<Bytes>::default();
            coming.insert(key, Arc::downgrade(&new));
            new
        })
    };
    cell.get_or_try_init(|| async {
        if s.bytes == 0 {
            return Ok(Vec::new());
        }
        if let Some(bytes) = held(cache, s) {
            return Ok(bytes);
        }
        let (bytes, _) = fetch::range(http, url, s.offset, s.bytes).await?;
        if hex::encode(Sha256::digest(&bytes)) != s.sha256 {
            return Err(format!("{file}: section {} does not match its hash", s.name));
        }
        Ok(bytes)
    })
    .await?;
    Ok(cell)
}

/// The stub of `remote` in `cache`: made once per pack hash, each section's bytes checked before they are kept. Its
/// header is asked of `url`, the rest of the address that served it.
pub async fn stub(
    http: &reqwest::Client,
    url: &str,
    remote: &RemoteFile,
    cache: &Path,
    urgency: Urgency,
) -> Result<PathBuf, String> {
    static SLOTS: Gate = Gate::new(AT_ONCE);
    let hash = remote.sha256.to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{}: no sha256 to name its stub by", remote.file));
    }
    let path = cache.join(format!("{hash}.{STUB}"));
    // The pack hash identifies the weights, but a cached stub may lack a section the plan needs.
    let ready = || {
        let Some(head) = bytes_of(&path, 0, HEADER) else { return false };
        let Ok(entries) = sections(&head) else { return false };
        let Ok((size, held)) = std::fs::File::open(&path).and_then(|mut f| index(&mut f)) else { return false };
        size == remote.size
            && entries
                .iter()
                .filter(|s| planned(s) && s.bytes != 0)
                .all(|s| held.iter().any(|&(offset, len, _)| offset == s.offset && len == s.bytes))
    };
    tidy(cache).await;
    if ready() {
        return Ok(path);
    }
    let _slot = SLOTS.turn(urgency).await;
    let _alone = alone(path.display().to_string()).await;
    if ready() {
        return Ok(path);
    }
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let (head, at) = fetch::range(http, url, 0, HEADER.min(remote.size)).await?;
    let entries = sections(&head)?;
    let at = &at;
    // Fetch independent sections concurrently. Keep writes ordered and verify before publishing.
    use futures_util::{stream, StreamExt, TryStreamExt};
    let ranges = entries.into_iter().filter(|s| planned(s) || gguf_head(s)).map(|s| async move {
        if s.offset.checked_add(s.bytes).is_none_or(|end| end > remote.size) {
            return Err(format!("{}: section {} lies past the end of the pack", remote.file, s.name));
        }
        let bytes = if planned(&s) {
            section(http, at, &remote.file, cache, &s).await?
        } else {
            let head = gguf_head_bytes(http, at, &s).await.map_err(|e| format!("{}: {e}", remote.file))?;
            Arc::new(Bytes::new_with(Some(head)))
        };
        Ok((s.offset, bytes))
    });
    let shared = stream::iter(ranges).buffered(RANGES).try_collect::<Vec<_>>().await?;
    let mut parts = vec![(0u64, head.as_slice())];
    parts.extend(shared.iter().filter_map(|(at, b)| Some((*at, b.get()?.as_slice()))));
    let tmp = cache.join(format!("{hash}.tmp"));
    write_stub(&tmp, remote.size, &parts).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub(super) fn write_stub(path: &Path, size: u64, parts: &[(u64, &[u8])]) -> std::io::Result<()> {
    use std::io::Write;
    // an empty section can share its offset with the next one
    let parts = parts.iter().filter(|(_, bytes)| !bytes.is_empty()).collect::<Vec<_>>();
    let mut head = vec![size, parts.len() as u64];
    head.extend(parts.iter().flat_map(|(offset, bytes)| [*offset, bytes.len() as u64]));
    let mut f = std::fs::File::create(path)?;
    f.write_all(&head.into_iter().flat_map(u64::to_le_bytes).collect::<Vec<_>>())?;
    for (_, bytes) in parts {
        f.write_all(bytes)?;
    }
    f.sync_all()
}

/// The file a plan is made from: a pack as it is, or for a stub a file of the pack's size with holes for the weights. That
/// one goes with this value: a virus scanner that copies it, into its quarantine say, writes out the whole size.
pub(crate) struct Whole {
    pub path: PathBuf,
    ours: bool,
}

impl Whole {
    /// For the one plan that runs (`GATE`): what a plan cut off before left in the cache is deleted first.
    pub fn of(pack: &Path) -> Result<Whole, String> {
        if pack.extension().is_none_or(|e| e != STUB) {
            return Ok(Whole { path: pack.to_path_buf(), ours: false });
        }
        if let Some(cache) = pack.parent() {
            sweep(cache);
        }
        let err = |e: std::io::Error| format!("{}: {e}", pack.display());
        let (size, held) = index(&mut std::fs::File::open(pack).map_err(err)?).map_err(err)?;
        let part = |(at, n, _): &(u64, u64, u64)| {
            let bytes = bytes_of(pack, *at, *n).filter(|b| b.len() as u64 == *n);
            bytes.map(|b| (*at, b)).ok_or(format!("{}: cut short", pack.display()))
        };
        let parts = held.iter().map(part).collect::<Result<Vec<_>, _>>()?;
        let parts = parts.iter().map(|(at, b)| (*at, b.as_slice())).collect::<Vec<_>>();
        // made first, so a file only half written is deleted too
        let whole = Whole { path: pack.with_extension("basalt"), ours: true };
        write_sparse(&whole.path, size, &parts)?;
        Ok(whole)
    }
}

impl Drop for Whole {
    fn drop(&mut self) {
        if self.ours {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The mark an earlier Basalt left beside a stub that was a file of the pack's size with holes.
const OLD: &str = "ready3";

/// Makes stubs of the ones an earlier Basalt kept at their pack's size, so nothing is fetched again, and deletes those.
pub(crate) async fn tidy(cache: &Path) {
    let _alone = alone(format!("tidy {}", cache.display())).await;
    let cache = cache.to_path_buf();
    let work = move || {
        for mark in std::fs::read_dir(&cache).into_iter().flatten().flatten().map(|e| e.path()) {
            if mark.extension().is_some_and(|e| e == OLD) {
                let old = mark.with_extension("basalt");
                // one that cannot be read is fetched again when it is needed
                let _ = keep_parts(&old);
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::remove_file(&mark);
            }
        }
    };
    let _ = tokio::task::spawn_blocking(work).await;
}

/// Writes the stub of what the file `old`, of its pack's size, holds.
fn keep_parts(old: &Path) -> Option<()> {
    let size = std::fs::metadata(old).ok()?.len();
    let mut parts = vec![(0, bytes_of(old, 0, HEADER)?)];
    for s in sections(&parts[0].1).ok()? {
        if planned(&s) {
            let bytes = bytes_of(old, s.offset, s.bytes)?;
            parts.push((s.offset, (hex::encode(Sha256::digest(&bytes)) == s.sha256).then_some(bytes)?));
        } else if gguf_head(&s) {
            let mut bytes = bytes_of(old, s.offset, s.bytes.min(fetch::RANGE_MAX))?;
            bytes.truncate(gguf_head_len(&bytes)?);
            parts.push((s.offset, bytes));
        }
    }
    let parts = parts.iter().map(|(at, b)| (*at, b.as_slice())).collect::<Vec<_>>();
    let tmp = old.with_extension("tmp");
    write_stub(&tmp, size, &parts).ok()?;
    std::fs::rename(&tmp, old.with_extension(STUB)).ok()
}

/// Deletes the files of a pack's size in the fit cache: a plan that was killed, or an earlier Basalt, left them.
pub(super) fn sweep(cache: &Path) {
    for path in std::fs::read_dir(cache).into_iter().flatten().flatten().map(|e| e.path()) {
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        if ext == "basalt" || ext.starts_with("ready") || path.to_string_lossy().ends_with(".basalt.tmp") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A file of `size` bytes that holds `parts` at their offsets and holes everywhere else.
pub(crate) fn write_sparse(path: &Path, size: u64, parts: &[(u64, &[u8])]) -> Result<(), String> {
    use std::io::{Seek, SeekFrom, Write};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = std::fs::File::create(path).map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::{Ioctl::FSCTL_SET_SPARSE, IO::DeviceIoControl};

        // NTFS reserves the full file on extension unless it is marked sparse first.
        let mut returned = 0;
        // SAFETY: the file owns this synchronous handle and the operation needs no buffers.
        let ok = unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
    }
    f.set_len(size).map_err(err)?;
    for (at, bytes) in parts {
        f.seek(SeekFrom::Start(*at)).map_err(err)?;
        f.write_all(bytes).map_err(err)?;
    }
    Ok(())
}
