//! riff-catalog-store: storage for the catalog's units, as a library.
//!
//! An application (a tool for one kind of artifact) opens a [`Corpus`],
//! declares its recipes to it, and admits the units its producers make
//! ([`admission`]). The generic commands over a corpus are in
//! `riff-catalog-tool`.

pub mod admission;
mod blobs;
pub mod claims_cmd;
pub mod corpus;
pub mod declarations;
pub mod derive;
pub mod facet;
pub mod link_cmd;
mod node_cache;
pub mod node_diff;
pub mod queries;
mod subject_index;
pub mod subject_spec;
pub mod table;
pub mod view_cmd;

pub use admission::{admit_files, admit_unit, admit_units, emit_unit};
pub use corpus::Corpus;
pub use declarations::Declarations;
