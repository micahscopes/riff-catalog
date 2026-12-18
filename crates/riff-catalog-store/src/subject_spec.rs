//! The text form of a subject, for the commands that take one (`link`,
//! `support`). A leading keyword says which kind:
//!
//! - `row:SELECTOR`: the address, at `--facet`, of the one stored row the
//!   selector names, resolved as `attest add --subject` resolves it;
//! - `content:ALGORITHM:MEDIA:HEX`: the exact bytes whose digest is `HEX`;
//! - `reached:FACET:HEX` and `scoped:DIMENSION:HEX`: a fragment named by a node
//!   address or by a scoped digest. `FACET` is spelled as `--facet` is
//!   (`structure+types`, `names-blind`). The policy of the facet comes from the
//!   stored rows of `--unit` (and `--recipe`), the policy their addresses were
//!   made under.
//!
//! Anything else is refused with the list of forms.

use anyhow::{Result, anyhow, bail};
use riff_catalog_claims::{ContentAlgorithm, FragmentKind, Subject};
use riff_catalog_core::{Digest, Dimension, Facet};

use crate::claims_cmd::resolve_one;
use crate::corpus::{Corpus, DigestRow, subject_label};
use crate::facet::{facet_address_of, facet_for_row, parse_facet_dimensions};

/// The forms of a subject, for an error message.
pub const SUBJECT_FORMS: &str =
    "row:SELECTOR, content:ALGORITHM:MEDIA:HEX, reached:FACET:HEX or scoped:DIMENSION:HEX";

/// Where the stored rows behind `row:` and fragment subjects come from.
pub struct SubjectArgs {
    /// The population the rows belong to. Needed by `row:` and fragments only.
    pub unit: Option<String>,
    pub mode: String,
    /// The facet of a `row:` subject.
    pub facet: String,
    /// Restrict the rows a fragment's policy is read from to one recipe.
    pub recipe: Option<String>,
}

/// A subject and a short name for printing it.
pub struct ResolvedSubject {
    pub subject: Subject,
    pub label: String,
}

/// Reads subjects from their text, loading the stored rows once and only when
/// a subject needs them.
pub struct SubjectResolver<'a> {
    corpus: &'a Corpus,
    args: &'a SubjectArgs,
    rows: Option<Vec<DigestRow>>,
}

impl<'a> SubjectResolver<'a> {
    pub fn new(corpus: &'a Corpus, args: &'a SubjectArgs) -> Self {
        Self { corpus, args, rows: None }
    }

    pub fn resolve(&mut self, text: &str) -> Result<ResolvedSubject> {
        let (keyword, rest) = text.split_once(':').unwrap_or((text, ""));
        match keyword {
            "row" | "content" | "reached" | "scoped" if rest.is_empty() => {
                bail!("subject `{text}` has nothing after `{keyword}:`; expected {SUBJECT_FORMS}")
            }
            "row" => self.row(rest),
            "content" => content(rest),
            "reached" => self.fragment(FragmentKind::Reached, rest),
            "scoped" => self.fragment(FragmentKind::Scoped, rest),
            _ => bail!("`{text}` is not a subject: expected {SUBJECT_FORMS}"),
        }
    }

    fn rows(&mut self, keyword: &str) -> Result<&[DigestRow]> {
        if self.rows.is_none() {
            let Some(unit) = &self.args.unit else {
                bail!("a `{keyword}:` subject is read from stored rows; give --unit");
            };
            let rows = self.corpus.digest_rows(unit, &self.args.mode)?;
            if rows.is_empty() {
                bail!("no digest rows for unit `{unit}` mode `{}`", self.args.mode);
            }
            self.rows = Some(rows);
        }
        Ok(self.rows.as_deref().unwrap_or_default())
    }

    fn row(&mut self, selector: &str) -> Result<ResolvedSubject> {
        let dimensions = parse_facet_dimensions(&self.args.facet)?;
        let rows = self.rows("row")?;
        let row = resolve_one(rows, selector, "subject")?;
        let address = facet_address_of(row, &dimensions)?;
        Ok(ResolvedSubject {
            subject: Subject::Address(address),
            label: format!("{} ({})", row.name, row.owner),
        })
    }

    fn fragment(&mut self, kind: FragmentKind, rest: &str) -> Result<ResolvedSubject> {
        let keyword = kind.as_str();
        let Some((spec, hex)) = rest.rsplit_once(':') else {
            bail!("a fragment subject is `{keyword}:FACET:HEX`, got `{keyword}:{rest}`");
        };
        let digest = parse_digest(hex)?;
        let facet = self.fragment_facet(keyword, &parse_facet_dimensions(spec)?)?;
        let subject = match kind {
            FragmentKind::Reached => Subject::reached(facet, digest),
            FragmentKind::Scoped => Subject::scoped(facet, digest)?,
        };
        let label = subject_label(&subject);
        Ok(ResolvedSubject { subject, label })
    }

    /// The facet of these dimensions under the policy of the stored rows: the
    /// one every row of the unit (and recipe) agrees on.
    fn fragment_facet(
        &mut self,
        keyword: &str,
        dimensions: &std::collections::BTreeSet<Dimension>,
    ) -> Result<Facet> {
        let recipe = self.args.recipe.clone();
        let rows = self.rows(keyword)?;
        let mut facets: Vec<Facet> = Vec::new();
        for row in rows.iter().filter(|row| recipe.as_deref().is_none_or(|recipe| row.level == recipe)) {
            let facet = facet_for_row(row, dimensions)?;
            if !facets.contains(&facet) {
                facets.push(facet);
            }
        }
        match facets.len() {
            1 => Ok(facets.remove(0)),
            0 => bail!("no digest rows of recipe `{}` for the unit", recipe.unwrap_or_default()),
            n => bail!(
                "the rows of the unit are under {n} hash policies, so the facet of a `{keyword}:` \
                 subject is ambiguous; name one recipe with --recipe"
            ),
        }
    }
}

fn parse_digest(hex: &str) -> Result<Digest> {
    Digest::from_hex(hex)
        .map_err(|_| anyhow!("`{hex}` is not a digest: expected 64 lowercase hex digits"))
}

fn content(rest: &str) -> Result<ResolvedSubject> {
    let form = "a content subject is `content:ALGORITHM:MEDIA:HEX`";
    let Some((algorithm, rest)) = rest.split_once(':') else {
        bail!("{form}, got `content:{rest}`");
    };
    let Some((media, hex)) = rest.rsplit_once(':') else {
        bail!("{form}, got `content:{algorithm}:{rest}`");
    };
    let algorithm = match algorithm {
        "sha256" => ContentAlgorithm::Sha256,
        "blake3" => ContentAlgorithm::Blake3,
        other => bail!("unknown content algorithm `{other}` (expected sha256 or blake3)"),
    };
    let subject = Subject::content(algorithm, media, parse_digest(hex)?)?;
    let label = subject_label(&subject);
    Ok(ResolvedSubject { subject, label })
}
