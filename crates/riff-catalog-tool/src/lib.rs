//! riff-catalog-tool: the commands of the recipe-free `riffcat-core`
//! executable, for embedding in another tool, and the executable itself.
//!
//! An application adds the generic commands ([`commands`]) to its own, over a
//! [`Corpus`] from `riff-catalog-store`. A producer in another language writes
//! units as JSON lines and uses `riffcat-core` directly. The storage modules
//! are re-exported here under their old paths.

pub mod commands;

pub use riff_catalog_store::{
    admission, claims_cmd, corpus, declarations, derive, facet, link_cmd, node_diff, queries, subject_spec, table, view_cmd,
};

pub use commands::CoreCommand;
pub use riff_catalog_store::{admit_files, admit_unit, admit_units, emit_unit};
pub use riff_catalog_store::{Corpus, Declarations};
