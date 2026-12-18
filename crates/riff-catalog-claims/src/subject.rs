use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use riff_catalog_core::meta::MetaRecord;
use riff_catalog_core::{Digest, FacetAddress, Name};

/// The hash function a content subject's digest was computed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentAlgorithm {
    Sha256,
    Blake3,
}

impl ContentAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Blake3 => "blake3",
        }
    }
}

/// What a record is about.
///
/// An address names a graph at a facet: two equal subjects are graphs that
/// agree at that facet. A content subject names the exact bytes of a file or
/// bundle, so evidence about exact bytes (a bytecode, an export) is not
/// widened to "any graph that lowers the same way". The two kinds are
/// domain-separated: a content digest never collides with an address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Subject {
    /// A graph at a facet.
    Address(FacetAddress),
    /// Exact bytes: a digest under `algorithm` of the bytes, read as `media`
    /// (a versioned name such as `evm-runtime/1`). Two content subjects with
    /// the same digest but another algorithm or media are different subjects.
    Content {
        algorithm: ContentAlgorithm,
        media: Name,
        digest: Digest,
    },
}

impl Subject {
    pub fn content(
        algorithm: ContentAlgorithm,
        media: impl Into<String>,
        digest: Digest,
    ) -> Result<Self, crate::ClaimsError> {
        Ok(Self::Content {
            algorithm,
            media: Name::new(media, "content media").map_err(crate::ClaimsError::Core)?,
            digest,
        })
    }

    /// Whether this subject is exact: a content subject always is (exact
    /// bytes), and an address is when its subject id is in `exact`, the ids of
    /// the address subjects the caller knows to be exact. An address the
    /// caller does not list claims nothing.
    pub fn is_exact_given(&self, exact: &BTreeSet<Digest>) -> bool {
        match self {
            Self::Content { .. } => true,
            Self::Address(_) => exact.contains(&self.subject_id()),
        }
    }

    /// The digest records use to refer to this subject.
    ///
    /// Address: `meta("riffcat.subject.address", facet_id, address_digest)`.
    /// Content: `meta("riffcat.subject.content", algorithm, media, digest)`.
    pub fn subject_id(&self) -> Digest {
        match self {
            Self::Address(address) => {
                let mut record = MetaRecord::new("riffcat.subject.address");
                record
                    .push_digest(&address.facet.facet_id())
                    .push_digest(&address.address_digest());
                record.finish()
            }
            Self::Content {
                algorithm,
                media,
                digest,
            } => {
                let mut record = MetaRecord::new("riffcat.subject.content");
                record
                    .push_str(algorithm.as_str())
                    .push_str(media.as_str())
                    .push_digest(digest);
                record.finish()
            }
        }
    }
}
