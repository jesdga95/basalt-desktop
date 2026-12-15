//! Repository paths stay intact for downloads. The local inventory and transfer IDs use only the file name.

/// A pack's local name, independent of the host's path separator.
pub fn local_name(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    (name.ends_with(".basalt") && !name.starts_with('.') && !name.contains(['\\', ':'])).then_some(name)
}

/// Prefer the requested model, then NVFP4, then repository order. Single-model repositories
/// sometimes use a different naming convention, so keep their first preferred pack as a fallback.
pub fn pick<'a, T>(files: &'a [T], model: &str, path: impl Fn(&T) -> &str) -> Option<&'a T> {
    let model = model.to_ascii_lowercase();
    files
        .iter()
        .filter_map(|file| {
            let name = local_name(path(file))?.to_ascii_lowercase();
            Some((file, (!name.starts_with(&model), !name.contains("nvfp4"))))
        })
        .min_by_key(|(_, rank)| *rank)
        .map(|(file, _)| file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_names_never_affect_pack_selection() {
        let files = ["q/nvfp4/other.basalt", "nvfp4/q-F8.basalt", "v/Q-NVFP4.basalt", "v/q-nvfp4-2.basalt"];
        assert_eq!(pick(&files, "q", |p| p), Some(&files[2]));
        assert_eq!(pick(&files[..2], "q", |p| p), Some(&files[1]));
        assert_eq!(pick(&files, "unknown", |p| p), Some(&files[2]));
        assert_eq!(local_name(files[2]), Some("Q-NVFP4.basalt"));
        assert!(pick(&[".hidden.basalt", "notes.txt", "folder/"], "q", |p| p).is_none());
    }
}
