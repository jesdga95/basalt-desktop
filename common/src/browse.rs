//! The file picker's two answers, the same from the Manager (the server's files) and from the agent (this computer's):
//! one folder's entries, and the places to start from (home, Downloads, the mounted disks). Only the folder asked
//! for is read, one level, and only when the picker asks: nothing here walks a tree or looks anywhere on its own.
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct Entry {
    pub name: String,
    /// "dir" or "file"; a link counts as what it points to.
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// A `.basalt` pack's model name, from its header.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Crumb {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct Listing {
    /// The folder, with its links resolved.
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    /// The folders from the root down to this one.
    pub crumbs: Vec<Crumb>,
    pub writable: bool,
    pub free_bytes: Option<u64>,
    pub entries: Vec<Entry>,
}

/// Why a folder could not be listed, with the HTTP status that says it.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub message: String,
}

fn refusal(path: &Path, e: std::io::Error) -> Refusal {
    let (status, why) = match e.kind() {
        ErrorKind::NotFound => (404, "does not exist".to_string()),
        ErrorKind::PermissionDenied => (403, "permission denied".to_string()),
        _ => (400, e.to_string()),
    };
    Refusal { status, message: format!("{}: {why}", path.display()) }
}

/// One folder's entries: folders first, then files, each by name; names starting with a dot are left out. The
/// folder's links are resolved first, so the answer names where the files really are.
pub fn list(path: &Path) -> Result<Listing, Refusal> {
    if !path.is_absolute() {
        return Err(Refusal { status: 400, message: format!("{} is not an absolute path", path.display()) });
    }
    let dir = std::fs::canonicalize(path).map_err(|e| refusal(path, e))?;
    let dir = plain(dir);
    if !dir.is_dir() {
        return Err(Refusal { status: 400, message: format!("{} is not a folder", dir.display()) });
    }
    let mut entries = Vec::new();
    for e in std::fs::read_dir(&dir).map_err(|e| refusal(&dir, e))?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // follows a link; a broken one has nothing to show
        let Ok(meta) = std::fs::metadata(e.path()) else { continue };
        if meta.is_dir() {
            entries.push(Entry { name, kind: "dir", size: None, model: None });
        } else {
            let model = if name.ends_with(".basalt") { pack_name(&e.path()) } else { None };
            entries.push(Entry { name, kind: "file", size: Some(meta.len()), model });
        }
    }
    entries.sort_by_key(|e| (e.kind != "dir", e.name.to_lowercase()));
    let crumbs = dir
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|p| Crumb { name: crumb_name(p), path: p.to_path_buf() })
        .collect();
    let free_bytes = free_at(&disks_raw(), &dir);
    Ok(Listing {
        parent: dir.parent().map(Path::to_path_buf),
        crumbs,
        writable: writable(&dir),
        free_bytes,
        entries,
        path: dir,
    })
}

/// Windows answers canonical paths as `\\?\C:\...`; the picker shows and saves the usual form.
fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

fn crumb_name(p: &Path) -> String {
    match p.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => p.display().to_string().trim_end_matches(['\\', '/']).to_string(),
    }
}

#[cfg(unix)]
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: a NUL-terminated path that lives across the call
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn writable(dir: &Path) -> bool {
    std::fs::metadata(dir).is_ok_and(|m| !m.permissions().readonly())
}

const MAGIC: &[u8; 8] = b"BASALTMF";
const HEADER_BYTES: usize = 64 << 10;
/// How much of the meta section is read for the name: it sits near the start, before the tensor table.
const META_READ: u64 = 1 << 20;

/// A pack's model name: the `name` of its `meta` section, else the source's `general.name`. Reads the 64 KiB header
/// and the start of the meta section, nothing else.
pub fn pack_name(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; HEADER_BYTES];
    let n = read_full(&mut f, &mut head);
    let head = &head[..n];
    if head.len() < 64 || &head[..8] != MAGIC {
        return None;
    }
    let sections = u32::from_le_bytes(head[12..16].try_into().ok()?) as usize;
    let (offset, bytes) = (0..sections).find_map(|i| {
        let e = head.get(64 + i * 128..64 + (i + 1) * 128)?;
        let name = e[..64].split(|&b| b == 0).next()?;
        (name == b"meta").then(|| {
            (u64::from_le_bytes(e[64..72].try_into().unwrap()), u64::from_le_bytes(e[72..80].try_into().unwrap()))
        })
    })?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut meta = vec![0u8; bytes.min(META_READ) as usize];
    let n = read_full(&mut f, &mut meta);
    meta_name(&meta[..n])
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    n
}

/// The model name in the start of a meta JSON object, which may be cut short.
pub fn meta_name(json: &[u8]) -> Option<String> {
    let mut s = Skim { b: json, i: 0 };
    let named = |n: String| Some(n.trim().to_string()).filter(|n| !n.is_empty());
    s.object(|s, key| match key.as_str() {
        "name" if s.at_string() => s.string_value().and_then(named),
        "gguf_kv" => s.object(|s, k| {
            if k == "general.name" && s.at_string() {
                return s.string_value().and_then(named);
            }
            s.skip()?;
            None
        }),
        _ => {
            s.skip()?;
            None
        }
    })
}

/// Just enough of a JSON reader to find a few keys without reading the rest into memory: values are skipped.
struct Skim<'a> {
    b: &'a [u8],
    i: usize,
}

impl Skim<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.b.get(self.i) == Some(&c)).then(|| self.i += 1)
    }
    /// Walks an object's members; `member` reads or skips each value and may stop the walk with an answer.
    fn object(&mut self, mut member: impl FnMut(&mut Self, String) -> Option<String>) -> Option<String> {
        self.eat(b'{')?;
        self.ws();
        if self.eat(b'}').is_some() {
            return None;
        }
        loop {
            self.ws();
            let key = self.string_value()?;
            self.eat(b':')?;
            let at = self.i;
            if let Some(found) = member(self, key) {
                return Some(found);
            }
            if self.i == at {
                return None; // the value was neither read nor skipped: cut short
            }
            self.ws();
            match self.b.get(self.i)? {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    return None;
                }
                _ => return None,
            }
        }
    }
    fn at_string(&mut self) -> bool {
        self.ws();
        self.b.get(self.i) == Some(&b'"')
    }
    fn string_value(&mut self) -> Option<String> {
        self.ws();
        let start = self.i;
        self.skip_string()?;
        serde_json::from_slice::<String>(&self.b[start..self.i]).ok()
    }
    fn skip_string(&mut self) -> Option<()> {
        self.eat(b'"')?;
        loop {
            match *self.b.get(self.i)? {
                b'\\' => self.i += 2,
                b'"' => {
                    self.i += 1;
                    return Some(());
                }
                _ => self.i += 1,
            }
        }
    }
    fn skip(&mut self) -> Option<()> {
        self.ws();
        match *self.b.get(self.i)? {
            b'"' => self.skip_string(),
            b'{' | b'[' => {
                let mut depth = 0usize;
                loop {
                    match *self.b.get(self.i)? {
                        b'"' => {
                            self.skip_string()?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                self.i += 1;
                                return Some(());
                            }
                        }
                        _ => {}
                    }
                    self.i += 1;
                }
            }
            _ => {
                let start = self.i;
                while self.b.get(self.i).is_some_and(|c| !matches!(c, b',' | b'}' | b']') && !c.is_ascii_whitespace()) {
                    self.i += 1;
                }
                // a number or literal that runs to the end may be cut short
                (self.i > start && self.i < self.b.len()).then_some(())
            }
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct Disk {
    pub label: String,
    pub mount: PathBuf,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// File systems that are not disks a person keeps files on: memory, kernel views, containers' layers, snaps.
const PSEUDO: &[&str] = &[
    "tmpfs",
    "devtmpfs",
    "ramfs",
    "overlay",
    "overlayfs",
    "squashfs",
    "proc",
    "sysfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "debugfs",
    "tracefs",
    "pstore",
    "bpf",
    "configfs",
    "fusectl",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "efivarfs",
    "binfmt_misc",
    "nsfs",
    "rpc_pipefs",
    "nfsd",
    "fuse.portal",
    "fuse.gvfsd-fuse",
    "fuse.snapfuse",
    "devfs",
];

/// Whether a mount is a real disk: not a pseudo file system, not a system-only mount, and not empty.
pub fn real_mount(fs: &str, mount: &Path, total_bytes: u64) -> bool {
    let m = mount.to_string_lossy();
    let system = ["/snap", "/boot", "/proc", "/sys", "/dev", "/run", "/var/lib/docker", "/System/Volumes"];
    let under = |s: &str| m == s || m.starts_with(&format!("{s}/"));
    total_bytes > 0
        && !PSEUDO.contains(&fs.to_ascii_lowercase().as_str())
        && (under("/run/media") || !system.iter().any(|s| under(s)))
}

fn disks_raw() -> Vec<(String, PathBuf, u64, u64)> {
    sysinfo::Disks::new_with_refreshed_list()
        .ok()
        .iter()
        .flat_map(|d| d.iter())
        .map(|d| {
            (
                d.file_system().to_string_lossy().into_owned(),
                d.mount_point().to_path_buf(),
                d.available_space(),
                d.total_space(),
            )
        })
        .collect()
}

/// The free bytes of the disk holding `path`: the longest mount point it sits under.
fn free_at(disks: &[(String, PathBuf, u64, u64)], path: &Path) -> Option<u64> {
    disks.iter().filter(|d| path.starts_with(&d.1)).max_by_key(|d| d.1.as_os_str().len()).map(|d| d.2)
}

/// The mounted disks, real ones only, each mount once; the root is "System".
pub fn disks() -> Vec<Disk> {
    disks_from(disks_raw())
}

pub fn disks_from(raw: Vec<(String, PathBuf, u64, u64)>) -> Vec<Disk> {
    let mut out: Vec<Disk> = Vec::new();
    for (fs, mount, free, total) in raw {
        if !real_mount(&fs, &mount, total) || out.iter().any(|d| d.mount == mount) {
            continue;
        }
        let label = match mount.file_name() {
            _ if mount == Path::new("/") => "System".to_string(),
            Some(n) => n.to_string_lossy().into_owned(),
            None => mount.display().to_string().trim_end_matches('\\').to_string(),
        };
        out.push(Disk { label, mount, free_bytes: free, total_bytes: total });
    }
    out
}

/// The home folder and its Downloads, when they exist.
pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_dir())
}

pub fn downloads() -> Option<PathBuf> {
    home().map(|h| h.join("Downloads")).filter(|p| p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(path: &Path, meta: &str) {
        let mut head = vec![0u8; HEADER_BYTES];
        head[..8].copy_from_slice(MAGIC);
        head[8..12].copy_from_slice(&2u32.to_le_bytes());
        head[12..16].copy_from_slice(&2u32.to_le_bytes());
        let mut entry = |i: usize, name: &str, off: u64, len: u64| {
            let e = &mut head[64 + i * 128..64 + (i + 1) * 128];
            e[..name.len()].copy_from_slice(name.as_bytes());
            e[64..72].copy_from_slice(&off.to_le_bytes());
            e[72..80].copy_from_slice(&len.to_le_bytes());
        };
        entry(0, "tokenizer/tokenizer.json", HEADER_BYTES as u64, 2);
        entry(1, "meta", HEADER_BYTES as u64 + 2, meta.len() as u64);
        let mut bytes = head;
        bytes.extend_from_slice(b"{}");
        bytes.extend_from_slice(meta.as_bytes());
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn lists_one_level_folders_first_without_hidden_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("b-folder/deep/deeper")).unwrap();
        std::fs::create_dir(d.path().join("A-folder")).unwrap();
        std::fs::create_dir(d.path().join(".cache")).unwrap();
        std::fs::write(d.path().join("b-folder/deep/inner.basalt"), b"x").unwrap();
        std::fs::write(d.path().join("notes.txt"), b"hello").unwrap();
        std::fs::write(d.path().join("Alpha.gguf"), b"xy").unwrap();
        std::fs::write(d.path().join(".hidden"), b"x").unwrap();
        let l = list(d.path()).unwrap();
        let names: Vec<(&str, &str)> = l.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            names,
            [("A-folder", "dir"), ("b-folder", "dir"), ("Alpha.gguf", "file"), ("notes.txt", "file")],
            "one level, folders first, by name, dotfiles left out"
        );
        assert_eq!(l.entries[3].size, Some(5));
        assert!(l.writable);
        assert_eq!(l.crumbs.last().unwrap().path, plain(std::fs::canonicalize(d.path()).unwrap()));
        assert_eq!(l.parent.as_deref(), plain(std::fs::canonicalize(d.path()).unwrap()).parent());
    }

    #[test]
    fn a_pack_shows_its_model_name() {
        let d = tempfile::tempdir().unwrap();
        pack(
            &d.path().join("Qwen4-35B-A3B-NVFP4.basalt"),
            r#"{"format": "basalt", "version": 2, "name": "Qwen4 35B A3B", "sources": [{"a": "}"}], "tensors": {}}"#,
        );
        pack(
            &d.path().join("Unnamed.basalt"),
            r#"{"format": "basalt", "version": 2, "name": null, "sources": [[1, 2], {"x": "\"{"}], "gguf_kv": {"general.architecture": "gemma4", "general.name": "Gemma 4 31B"}, "tensors": {"#,
        );
        std::fs::write(d.path().join("Broken.basalt"), b"not a pack").unwrap();
        let l = list(d.path()).unwrap();
        let model = |n: &str| l.entries.iter().find(|e| e.name == n).unwrap().model.clone();
        assert_eq!(model("Qwen4-35B-A3B-NVFP4.basalt").as_deref(), Some("Qwen4 35B A3B"));
        assert_eq!(model("Unnamed.basalt").as_deref(), Some("Gemma 4 31B"));
        assert_eq!(model("Broken.basalt"), None);
    }

    #[test]
    fn a_name_cut_short_is_no_name() {
        assert_eq!(meta_name(br#"{"format": "basalt", "version": 2, "name": "Qwen4 3"#), None);
        assert_eq!(meta_name(br#"{"format": "basalt", "vers"#), None);
        assert_eq!(meta_name(br#"{"name": "A \"quoted\" name"}"#).as_deref(), Some("A \"quoted\" name"));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_is_refused_plainly() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let locked = d.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = list(&locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        // root reads everything; the check only means something for a normal user
        if unsafe { libc::geteuid() } != 0 {
            let e = r.unwrap_err();
            assert_eq!(e.status, 403);
            assert!(e.message.ends_with("locked: permission denied"), "{}", e.message);
        }
        let missing = list(&d.path().join("missing")).unwrap_err();
        assert_eq!(missing.status, 404);
        assert!(list(Path::new("relative/path")).is_err());
        std::fs::write(d.path().join("f.txt"), b"x").unwrap();
        assert_eq!(list(&d.path().join("f.txt")).unwrap_err().status, 400);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_resolved() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("real")).unwrap();
        std::fs::write(d.path().join("real/a.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        std::os::unix::fs::symlink(d.path().join("gone"), d.path().join("broken")).unwrap();
        let l = list(&d.path().join("link")).unwrap();
        assert_eq!(l.path, std::fs::canonicalize(d.path().join("real")).unwrap());
        let top = list(d.path()).unwrap();
        let names: Vec<(&str, &str)> = top.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(names, [("link", "dir"), ("real", "dir")], "a link counts as its target; a broken one is left out");
    }

    #[test]
    fn only_real_disks_are_places() {
        let raw = |fs: &str, m: &str, total: u64| (fs.to_string(), PathBuf::from(m), 1u64 << 30, total);
        let disks = disks_from(vec![
            raw("ext4", "/", 500 << 30),
            raw("tmpfs", "/tmp", 16 << 30),
            raw("overlay", "/var/lib/docker/overlay2/x/merged", 500 << 30),
            raw("squashfs", "/snap/core/1", 100 << 20),
            raw("vfat", "/boot/efi", 1 << 30),
            raw("ext4", "/mnt/nvme", 2 << 40),
            raw("ext4", "/mnt/nvme", 2 << 40),
            raw("proc", "/proc", 0),
            raw("xfs", "/run/media/usb", 64 << 30),
        ]);
        let labels: Vec<(&str, &Path)> = disks.iter().map(|d| (d.label.as_str(), d.mount.as_path())).collect();
        assert_eq!(
            labels,
            [("System", Path::new("/")), ("nvme", Path::new("/mnt/nvme")), ("usb", Path::new("/run/media/usb"))]
        );
    }
}
