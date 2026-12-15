#![cfg(windows)]

use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::{
    Foundation::FreeLibrary,
    System::LibraryLoader::{FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW},
};

#[test]
fn desktop_embeds_the_icon_group_loaded_by_gpui() {
    let exe = std::ffi::OsStr::new(env!("CARGO_BIN_EXE_basalt-desktop"));
    let path: Vec<u16> = exe.encode_wide().chain([0]).collect();
    // SAFETY: the path is terminated and the data-only mapping lives until FreeLibrary.
    unsafe {
        let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE);
        assert!(!module.is_null(), "{}", std::io::Error::last_os_error());
        // MAKEINTRESOURCE encodes numeric IDs in the low word. GPUI loads icon group 1.
        let group = FindResourceW(module, std::ptr::without_provenance(1), std::ptr::without_provenance(14));
        FreeLibrary(module);
        assert!(!group.is_null(), "Windows icon group 1 is missing");
    }
}
