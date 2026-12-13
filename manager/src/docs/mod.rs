//! Basalt's docs for Salty: a section index with search and read over a docs folder, either the installed engine's
//! `docs/` or, before any install, the newest release's docs fetched as data (`book`). Both go through this one path;
//! nothing here runs a program.
pub mod book;
mod index;

pub use index::{read, search, DocsError};
