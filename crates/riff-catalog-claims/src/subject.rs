use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use riff_catalog_core::meta::MetaRecord;
use riff_catalog_core::{Digest, Facet, FacetAddress, Name};

use crate::ClaimsError;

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

/// Which digest names a fragment subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FragmentKind {
    /// The node address of `riff_catalog_core::node_addresses`: the node, its
    /// subtree and its dependencies, with the facet's facts.
    Reached,
    /// The scoped digest of `riff_catalog_core::scoped_digests`: the open
    /// fragment under the node, outgoing references up to renaming of outside
    /// targets. Scoped digests exist per dimension, so the facet has exactly
    /// one.
    Scoped,
}

impl FragmentKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reached => "reached",
            Self::Scoped => "scoped",
        }
    }
}

/// What a record is about.
///
/// An address names a graph at a facet: two equal subjects are graphs that
/// agree at that facet. A content subject names the exact bytes of a file or
/// bundle, so evidence about exact bytes (a bytecode, an export) is not
/// widened to "any graph that lowers the same way". A fragment names a node of
/// some graph up to the equivalence its digest decides, at a facet. The three
/// kinds are domain-separated: a content digest, an address and a fragment
/// digest never collide, and a `reached` fragment never equals a `scoped` one.
///
/// Two cautions about fragments. A node digest covers the node's children and
/// dependencies, not the nodes that call it. Under bound keys the node's own
/// key is part of the digest, so a fragment subject then names an occurrence;
/// under free keys it names content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SubjectWire", rename_all = "snake_case")]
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
    /// A node of a graph at a facet, named by `digest` as `kind` says.
    /// Build one with [`Subject::reached`] or [`Subject::scoped`]; a `scoped`
    /// fragment with a facet of more than one dimension is refused there and
    /// when a record is read.
    Fragment {
        facet: Facet,
        kind: FragmentKind,
        digest: Digest,
    },
}

/// The wire form of [`Subject`], so that reading a record applies the same
/// rule as [`Subject::scoped`] instead of accepting a subject that no digest
/// can name.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum SubjectWire {
    Address(FacetAddress),
    Content {
        algorithm: ContentAlgorithm,
        media: Name,
        digest: Digest,
    },
    Fragment {
        facet: Facet,
        kind: FragmentKind,
        digest: Digest,
    },
}

impl TryFrom<SubjectWire> for Subject {
    type Error = ClaimsError;

    fn try_from(wire: SubjectWire) -> Result<Self, ClaimsError> {
        match wire {
            SubjectWire::Address(address) => Ok(Self::Address(address)),
            SubjectWire::Content {
                algorithm,
                media,
                digest,
            } => Ok(Self::Content {
                algorithm,
                media,
                digest,
            }),
            SubjectWire::Fragment {
                facet,
                kind: FragmentKind::Reached,
                digest,
            } => Ok(Self::reached(facet, digest)),
            SubjectWire::Fragment {
                facet,
                kind: FragmentKind::Scoped,
                digest,
            } => Self::scoped(facet, digest),
        }
    }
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

    /// A fragment named by a node address at `facet`: the digest of the node,
    /// what it reaches along child links and dependencies, and the facet's
    /// facts (`riff_catalog_core::node_addresses`).
    pub fn reached(facet: Facet, digest: Digest) -> Self {
        Self::Fragment {
            facet,
            kind: FragmentKind::Reached,
            digest,
        }
    }

    /// A fragment named by a scoped digest (`riff_catalog_core::scoped_digests`).
    /// Scoped digests exist per dimension, so the facet must have exactly one;
    /// any other facet is refused.
    pub fn scoped(facet: Facet, digest: Digest) -> Result<Self, ClaimsError> {
        if facet.dimensions.len() != 1 {
            return Err(ClaimsError::ScopedFragmentFacet {
                dimensions: facet.dimensions.len(),
            });
        }
        Ok(Self::Fragment {
            facet,
            kind: FragmentKind::Scoped,
            digest,
        })
    }

    /// Whether this subject is exact: a content subject always is (exact
    /// bytes), and an address or a fragment is when its subject id is in
    /// `exact`, the ids of the subjects the caller knows to be exact. A subject
    /// the caller does not list claims nothing.
    ///
    /// Where the caller gets the bit for a fragment: for `reached`, from
    /// `NodeAddress::exact`; for `scoped`, from a digest whose `residual` flag
    /// is clear.
    pub fn is_exact_given(&self, exact: &BTreeSet<Digest>) -> bool {
        match self {
            Self::Content { .. } => true,
            Self::Address(_) | Self::Fragment { .. } => exact.contains(&self.subject_id()),
        }
    }

    /// The digest records use to refer to this subject.
    ///
    /// Address: `meta("riffcat.subject.address", facet_id, address_digest)`.
    /// Content: `meta("riffcat.subject.content", algorithm, media, digest)`.
    /// Fragment: `meta("riffcat.subject.fragment", facet_id, kind, digest)`.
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
            Self::Fragment {
                facet,
                kind,
                digest,
            } => {
                let mut record = MetaRecord::new("riffcat.subject.fragment");
                record
                    .push_digest(&facet.facet_id())
                    .push_str(kind.as_str())
                    .push_digest(digest);
                record.finish()
            }
        }
    }
}
