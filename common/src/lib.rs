//! Shared pack selection, downloads, folder browsing, config block edits, model entry contexts, removal and file helpers.
pub mod attach;
pub mod browse;
pub mod context;
pub mod docs;
pub mod entry_edit;
pub mod fetch;
pub mod packs;
pub mod realpath;
pub mod remove;
pub mod util;

/// Desktop and Manager must agree before using the paired API. Keep changes within a protocol additive.
pub const MANAGER_PROTOCOL: u32 = 1;
