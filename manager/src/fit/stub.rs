//! A pack's header, and the stub a pack that is not here is planned from.
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::models::RemoteFile;
use basalt_common::fetch;

/// A `.basalt` pack's header: the magic, the section count at byte 12, then a 128-byte entry per section.
pub const HEADER: u64 = 65536;
pub(super) const MAGIC: &[u8] = b"BASALTMF";
pub(super) const ENTRY: usize = 128;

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

/// The sections the engine's plan reads: the metadata, both dense indexes, the experts layout and the tokenizer.
pub fn planned(s: &Section) -> bool {
    matches!(s.name.as_str(), "meta" | "dense.index" | "mtp/dense.index" | "experts.layout")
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
async fn fetch_gguf_head(http: &reqwest::Client, url: &str, s: &Section) -> Result<Vec<u8>, String> {
    let mut n = (1u64 << 20).min(s.bytes);
    loop {
        let b = fetch::range(http, url, s.offset, n).await?;
        if let Some(len) = gguf_head_len(&b) {
            return Ok(b[..len].to_vec());
        }
        if n == s.bytes || n >= fetch::RANGE_MAX {
            return Err(format!("section {}: no GGUF tensor list in its first {n} bytes", s.name));
        }
        n = (n * 4).min(s.bytes).min(fetch::RANGE_MAX);
    }
}

/// The stub of `remote` in `cache`: made once per pack hash, each section's bytes checked before they are kept.
pub async fn stub(http: &reqwest::Client, url: &str, remote: &RemoteFile, cache: &Path) -> Result<PathBuf, String> {
    let hash = remote.sha256.to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{}: no sha256 to name its stub by", remote.file));
    }
    let path = cache.join(format!("{hash}.basalt"));
    let done = cache.join(format!("{hash}.ready3")); // Includes GGUF heads and the MTP dense index.
    if done.exists() && reusable_stub(&path, remote.size) {
        return Ok(path);
    }
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let head = fetch::range(http, url, 0, HEADER.min(remote.size)).await?;
    let entries = sections(&head)?;
    let mut parts = vec![(0u64, head)];
    // Fetch independent sections concurrently. Keep writes ordered and verify before publishing.
    use futures_util::{stream, StreamExt, TryStreamExt};
    let ranges = entries.into_iter().filter(|s| planned(s) || gguf_head(s)).map(|s| async move {
        if s.offset.checked_add(s.bytes).is_none_or(|end| end > remote.size) {
            return Err(format!("{}: section {} lies past the end of the pack", remote.file, s.name));
        }
        let bytes = if s.bytes == 0 {
            Vec::new()
        } else if planned(&s) {
            fetch::range(http, url, s.offset, s.bytes).await?
        } else {
            fetch_gguf_head(http, url, &s).await.map_err(|e| format!("{}: {e}", remote.file))?
        };
        if planned(&s) && hex::encode(Sha256::digest(&bytes)) != s.sha256 {
            return Err(format!("{}: section {} does not match its hash", remote.file, s.name));
        }
        Ok((s.offset, bytes))
    });
    parts.extend(stream::iter(ranges).buffered(3).try_collect::<Vec<_>>().await?);
    let tmp = cache.join(format!("{hash}.basalt.tmp"));
    write_sparse(&tmp, remote.size, &parts)?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(&done, b"").map_err(|e| format!("{}: {e}", done.display()))?;
    Ok(path)
}

fn reusable_stub(path: &Path, size: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Rebuild older fully allocated stubs on use, preserving them until replacement succeeds.
        const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
        if meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE == 0 {
            return false;
        }
    }
    meta.is_file() && meta.len() == size
}

/// A file of `size` bytes that holds `parts` at their offsets and holes everywhere else.
pub(crate) fn write_sparse(path: &Path, size: u64, parts: &[(u64, Vec<u8>)]) -> Result<(), String> {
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
    f.sync_all().map_err(err)
}
