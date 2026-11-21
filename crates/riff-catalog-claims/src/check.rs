use serde::{Deserialize, Serialize};

use riff_catalog_core::meta::MetaRecord;
use riff_catalog_core::{Digest, Name};

use crate::CLAIMS_SCHEMA_VERSION;
use crate::claim::Witness;
use crate::error::ClaimsError;
use crate::scope::Verdict;

/// The kind of record a [`Check`] points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckTarget {
    Claim,
    Attestation,
    Link,
}

impl CheckTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claim => "claim",
            Self::Attestation => "attestation",
            Self::Link => "link",
        }
    }
}

/// A later check of an earlier record: confirmed (`Holds`) or contradicted
/// (`Refuted`). Records are append-only and identified by their id, so a
/// rerun adds a check that points at the old id instead of rewriting it
/// (invariant L7). `note` is display-only and excluded from the id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub schema_version: u32,
    pub target_kind: CheckTarget,
    pub target: Digest,
    pub checker: Name,
    pub verdict: Verdict,
    pub witness: Witness,
    /// Display only; excluded from the id.
    pub note: Option<String>,
}

impl Check {
    pub fn new(
        target_kind: CheckTarget,
        target: Digest,
        checker: impl Into<String>,
        verdict: Verdict,
        witness: Witness,
    ) -> Result<Self, ClaimsError> {
        Ok(Self {
            schema_version: CLAIMS_SCHEMA_VERSION,
            target_kind,
            target,
            checker: Name::new(checker, "checker").map_err(ClaimsError::Core)?,
            verdict,
            witness,
            note: None,
        })
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// `meta("riffcat.check") u32(version) str(target_kind) digest(target)
    /// str(checker) verdict witness`
    pub fn check_id(&self) -> Digest {
        let mut record = MetaRecord::new("riffcat.check");
        record
            .push_u32(self.schema_version)
            .push_str(self.target_kind.as_str())
            .push_digest(&self.target)
            .push_str(self.checker.as_str())
            .push_str(self.verdict.as_str());
        self.witness.push_into(&mut record);
        record.finish()
    }
}
