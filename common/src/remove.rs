//! Removing Basalt's own folders: what they take on disk, and deleting them without ever leaving the roots they were
//! given. Links are removed, never followed; a path whose real location falls outside every root is refused.
use crate::realpath::real_path;
use std::path::{Path, PathBuf};

/// Where deletes may happen: folders Basalt owns, single files it made elsewhere (a downloaded model in a folder the
/// person picked), and folders it must leave alone even when they sit inside a root.
#[derive(Debug, Default, Clone)]
pub struct Roots {
    roots: Vec<PathBuf>,
    files: Vec<PathBuf>,
    keep: Vec<PathBuf>,
}

/// The real location of `path`: its parent with every link resolved, joined with its own name (which may be a link).
fn real(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Some(real_path(parent).ok()?.join(name))
}

impl Roots {
    /// A folder Basalt owns. A folder that does not exist adds nothing.
    pub fn root(mut self, dir: &Path) -> Self {
        self.roots.extend(real_path(dir));
        self
    }
    /// One file Basalt made outside its folders.
    pub fn file(mut self, file: &Path) -> Self {
        self.files.extend(real(file));
        self
    }
    /// A folder that stays, with everything in it, even inside a root. One whose real path cannot be read is kept by
    /// its plain absolute path rather than forgotten.
    pub fn keep(mut self, dir: &Path) -> Self {
        let plain = || dir.symlink_metadata().ok().and(std::path::absolute(dir).ok());
        self.keep.extend(real_path(dir).ok().or_else(plain));
        self
    }

    /// Whether `path` may be deleted: a listed file, or inside a root with no kept folder nearer, and never a folder
    /// that holds a kept one.
    pub fn allows(&self, path: &Path) -> Result<(), String> {
        match self.judge(path) {
            Judge::Free => Ok(()),
            Judge::Outside(e) => Err(e),
            Judge::Kept | Judge::Holds => Err(format!("{} stays", path.display())),
        }
    }

    fn judge(&self, path: &Path) -> Judge {
        let outside = || Judge::Outside(format!("{} is outside Basalt's folders", path.display()));
        let Some(full) = real(path) else { return outside() };
        if self.files.contains(&full) {
            let file = std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file());
            return if file { Judge::Free } else { Judge::Outside(format!("{} is not a file", path.display())) };
        }
        let nearest = |list: &[PathBuf]| list.iter().filter(|r| full.starts_with(r)).map(|r| r.as_os_str().len()).max();
        match (nearest(&self.roots), nearest(&self.keep)) {
            (Some(root), keep) if keep.is_none_or(|k| root > k) => {
                if self.keep.iter().any(|k| k.starts_with(&full)) {
                    Judge::Holds
                } else {
                    Judge::Free
                }
            }
            (_, Some(_)) => Judge::Kept,
            _ => outside(),
        }
    }
}

/// What may happen to one path.
enum Judge {
    /// Outside every root: refused.
    Outside(String),
    /// In a kept folder: left alone.
    Kept,
    /// A folder holding a kept one: what is beside the kept folder goes, the folder stays.
    Holds,
    Free,
}

/// What could not be deleted: the path, the bytes it holds and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Left {
    pub path: PathBuf,
    pub bytes: u64,
    pub error: String,
    /// Another program has the file open (Windows refuses to delete it).
    pub in_use: bool,
}

/// What a delete did: bytes freed and what stayed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    pub freed: u64,
    pub left: Vec<Left>,
}

impl Outcome {
    pub fn add(&mut self, other: Outcome) {
        self.freed += other.freed;
        self.left.extend(other.left);
    }
}

/// Bytes a file takes on the disk: the blocks it was given, so a sparse file counts what it really uses.
pub fn file_use(path: &Path, meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        meta.blocks() * 512
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut high = 0u32;
        // SAFETY: `wide` is a NUL-terminated path that outlives the call; `high` receives the upper half.
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        if low == u32::MAX && std::io::Error::last_os_error().raw_os_error() != Some(0) {
            return meta.len();
        }
        (u64::from(high) << 32) | u64::from(low)
    }
}

/// Bytes `path` takes on the disk, without following links.
pub fn disk_use(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.is_dir() && !link_like(&meta) {
        return std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| disk_use(&e.path())).sum();
    }
    if meta.is_file() {
        file_use(path, &meta)
    } else {
        0
    }
}

/// A link, or on Windows any reparse point (a junction looks like a folder).
fn link_like(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn in_use(e: &std::io::Error) -> bool {
    // Windows: sharing violation, lock violation, or access denied on a running program's file.
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33 | 5))
}

/// Delete `path` (a file, a link or a folder with everything in it) when `roots` allow it. `freed` hears the bytes
/// of each file as it goes. Files that cannot go are listed; the rest still goes.
pub fn delete(roots: &Roots, path: &Path, freed: &mut dyn FnMut(u64)) -> Outcome {
    let mut out = Outcome::default();
    let Ok(meta) = std::fs::symlink_metadata(path) else { return out };
    let holds = match roots.judge(path) {
        Judge::Outside(error) => {
            out.left.push(Left { path: path.into(), bytes: disk_use(path), error, in_use: false });
            return out;
        }
        Judge::Kept => return out,
        Judge::Holds => true,
        Judge::Free => false,
    };
    if link_like(&meta) && !holds {
        // the link goes, what it points at stays
        if let Err(e) = std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path)) {
            out.left.push(Left { path: path.into(), bytes: 0, error: e.to_string(), in_use: in_use(&e) });
        }
        return out;
    }
    if meta.is_dir() {
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            out.add(delete(roots, &e.path(), freed));
        }
        if out.left.is_empty() && !holds {
            if let Err(e) = std::fs::remove_dir(path) {
                out.left.push(Left { path: path.into(), bytes: 0, error: e.to_string(), in_use: in_use(&e) });
            }
        }
        return out;
    }
    let bytes = file_use(path, &meta);
    match std::fs::remove_file(path) {
        Ok(()) => {
            out.freed += bytes;
            freed(bytes);
        }
        Err(e) => out.left.push(Left { path: path.into(), bytes, error: e.to_string(), in_use: in_use(&e) }),
    }
    out
}

/// Running programs whose executable lies inside `dir`: what holds files there open. Names and process ids.
pub fn programs_in(dir: &Path) -> Vec<(String, u32)> {
    let Ok(dir) = real_path(dir) else { return Vec::new() };
    let Ok(mut sys) = sysinfo::System::new() else { return Vec::new() };
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let me = std::process::id();
    let mut found: Vec<(String, u32)> = sys
        .processes()
        .values()
        .filter(|p| p.pid().as_u32() != me)
        .filter(|p| p.exe().and_then(|e| real_path(e).ok()).is_some_and(|e| e.starts_with(&dir)))
        .map(|p| (p.name().to_string_lossy().into_owned(), p.pid().as_u32()))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree(base: &Path) -> PathBuf {
        let root = base.join("basalt");
        fs::create_dir_all(root.join("engines/v1")).unwrap();
        fs::create_dir_all(root.join("models")).unwrap();
        fs::write(root.join("engines/v1/basalt"), vec![1u8; 10_000]).unwrap();
        fs::write(root.join("models/a.basalt"), vec![1u8; 5_000]).unwrap();
        fs::write(root.join("manager.json"), b"{}").unwrap();
        root
    }

    #[test]
    fn a_folder_goes_with_everything_in_it_and_counts_what_it_freed() {
        let t = tempfile::tempdir().unwrap();
        let root = tree(t.path());
        let before = disk_use(&root);
        assert!(before >= 15_000);
        let mut heard = 0;
        let out = delete(&Roots::default().root(&root), &root, &mut |b| heard += b);
        assert_eq!(out, Outcome { freed: before, left: vec![] });
        assert_eq!(heard, before);
        assert!(!root.exists());
    }

    #[test]
    fn nothing_outside_the_roots_is_deleted() {
        let t = tempfile::tempdir().unwrap();
        let root = tree(t.path());
        let other = t.path().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("x"), b"mine").unwrap();
        let roots = Roots::default().root(&root);
        let out = delete(&roots, &other, &mut |_| {});
        assert_eq!(out.freed, 0);
        assert_eq!(out.left.len(), 1);
        assert!(other.join("x").exists());
        assert!(roots.allows(&root.join("../other/x")).is_err());
        assert!(roots.allows(t.path()).is_err());
        assert!(roots.allows(Path::new("/")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_removed_and_never_followed_out_of_a_root() {
        let t = tempfile::tempdir().unwrap();
        let root = tree(t.path());
        let models = t.path().join("mnt-models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("big.basalt"), vec![1u8; 4096]).unwrap();
        std::os::unix::fs::symlink(&models, root.join("engines/linked")).unwrap();
        std::os::unix::fs::symlink(models.join("big.basalt"), root.join("models/b.basalt")).unwrap();
        let roots = Roots::default().root(&root);
        // through the link the real place is outside the root
        assert!(roots.allows(&root.join("engines/linked/big.basalt")).is_err());
        let out = delete(&roots, &root.join("engines/linked/big.basalt"), &mut |_| {});
        assert_eq!(out.freed, 0);
        let out = delete(&roots, &root, &mut |_| {});
        assert!(out.left.is_empty(), "{out:?}");
        assert!(!root.exists());
        assert!(models.join("big.basalt").exists());
    }

    #[test]
    fn a_kept_folder_stays_and_so_does_the_folder_holding_it() {
        let t = tempfile::tempdir().unwrap();
        let root = tree(t.path());
        let roots = Roots::default().root(&root).keep(&root.join("models"));
        let out = delete(&roots, &root, &mut |_| {});
        assert!(root.join("models/a.basalt").exists());
        assert!(!root.join("engines").exists() && !root.join("manager.json").exists());
        assert!(out.left.is_empty(), "{out:?}");
        assert!(roots.allows(&root).is_err());
    }

    #[test]
    fn a_root_inside_a_kept_folder_still_goes() {
        let t = tempfile::tempdir().unwrap();
        let root = tree(t.path());
        // the person picked a parent of the data folder as their models folder
        let roots = Roots::default().root(&root).keep(t.path());
        assert!(roots.allows(&root.join("manager.json")).is_ok());
        assert!(roots.allows(&t.path().join("x.basalt")).is_err());
        // and one inside the data folder stays
        let roots = Roots::default().root(&root).keep(&root.join("engines"));
        assert!(roots.allows(&root.join("engines/v1/basalt")).is_err());
        assert!(roots.allows(&root.join("manager.json")).is_ok());
    }

    #[test]
    fn a_listed_file_may_go_but_nothing_beside_it() {
        let t = tempfile::tempdir().unwrap();
        let picked = t.path().join("models");
        fs::create_dir_all(&picked).unwrap();
        fs::write(picked.join("got.basalt"), b"downloaded").unwrap();
        fs::write(picked.join("own.basalt"), b"the person's").unwrap();
        let roots = Roots::default().file(&picked.join("got.basalt")).keep(&picked);
        assert_eq!(delete(&roots, &picked.join("own.basalt"), &mut |_| {}), Outcome::default());
        assert!(delete(&roots, &picked.join("got.basalt"), &mut |_| {}).left.is_empty());
        assert!(!picked.join("got.basalt").exists() && picked.join("own.basalt").exists());
        assert!(delete(&roots, &picked, &mut |_| {}).freed == 0 && picked.exists());
    }

    #[cfg(unix)]
    #[test]
    fn sparse_files_count_the_blocks_they_use() {
        let t = tempfile::tempdir().unwrap();
        let f = fs::File::create(t.path().join("fit")).unwrap();
        f.set_len(1 << 30).unwrap();
        assert!(disk_use(&t.path().join("fit")) < 1 << 20);
    }
}
