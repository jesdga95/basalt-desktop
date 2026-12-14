//! Basalt's docs for Salty: a section index with search and read over the installed engine's `docs/` pages, which the
//! app's cache holds as data (see `App::docs_dir`). Nothing here runs a program.
mod index;

pub use index::{read, search};
