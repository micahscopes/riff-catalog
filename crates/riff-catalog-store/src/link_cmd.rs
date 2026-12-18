//! `link add`, `link list`, `support --subject` and `path`: links between
//! subjects, the support rule read for one subject over the corpus's records,
//! and the chains of links that fit a pattern.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use riff_catalog_claims::{
    Basis, ContentAlgorithm, Direction, DomainKind, LeftOut, Link, LinkSet, Path, Predicate,
    PredicateMatch, RefutedTargets, Scope, Step, Subject, Support, Verdict, Witness, diamond,
    left_out, paths, support,
};
use riff_catalog_core::Digest;
use serde::Serialize;

use crate::claims_cmd::link_line;
use crate::corpus::{Corpus, Record};
use crate::queries::acceptance;
use crate::subject_spec::{SubjectArgs, SubjectResolver};

/// The right end of a link: a subject written out, or a file to store.
pub enum LinkEnd {
    Subject(String),
    /// The file is stored as a blob (blake3) and the link's right end is the
    /// content subject of its bytes, read as `media`.
    Blob { file: PathBuf, media: String },
}

pub struct LinkAddArgs {
    pub relation: String,
    pub definition: Digest,
    pub left: String,
    pub right: LinkEnd,
    pub scope: Scope,
    pub verdict: Verdict,
    pub basis: Basis,
    pub witness_kind: String,
    pub witness: Vec<(String, String)>,
    pub note: Option<String>,
}

/// Write one link and print its id.
pub fn link_add(corpus: &Corpus, subjects: &SubjectArgs, args: &LinkAddArgs) -> Result<()> {
    let mut resolver = SubjectResolver::new(corpus, subjects);
    let left = resolver.resolve(&args.left)?;
    let (right, subject, label) = match &args.right {
        LinkEnd::Subject(text) => {
            let right = resolver.resolve(text)?;
            (None, right.subject, right.label)
        }
        LinkEnd::Blob { file, media } => {
            let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
            let digest = corpus.put_blob(ContentAlgorithm::Blake3, &bytes)?;
            let subject = Subject::content(ContentAlgorithm::Blake3, media.as_str(), digest)?;
            let label = format!("{} ({media})", file.display());
            (Some(digest), subject, label)
        }
    };
    let witness = Witness::new(args.witness_kind.as_str(), args.witness.clone())?;
    let mut link = Link::new(
        Predicate::new(args.relation.as_str(), args.definition)?,
        left.subject,
        subject,
        args.scope.clone(),
        args.verdict,
        args.basis,
        witness,
    );
    link.note = args.note.clone();
    let id = link.link_id();
    let line = format!(
        "linked: {} -> {} [{}] {} {} {}; link {}",
        left.label,
        label,
        link.relation.name,
        link.verdict,
        link.basis,
        link.scope,
        id.to_hex()
    );
    corpus.append(
        "links",
        &[Record::Link { link, left_display: left.label, right_display: label }],
    )?;
    println!("{line}");
    if let Some(digest) = right {
        println!("stored blob blake3:{}", digest.to_hex());
    }
    Ok(())
}

/// A stored link as `link list --json` prints it.
#[derive(Serialize)]
pub struct LinkEntry<'a> {
    pub link_id: Digest,
    pub left_subject_id: Digest,
    pub right_subject_id: Digest,
    pub left: &'a str,
    pub right: &'a str,
    pub link: &'a Link,
}

pub struct LinkFilter {
    pub from: Option<String>,
    pub to: Option<String>,
    /// The relation's name, and optionally the digest of its definition.
    pub relation: Option<PredicateMatch>,
}

/// List the stored links that match every filter given, in link id order.
pub fn link_list(corpus: &Corpus, subjects: &SubjectArgs, filter: &LinkFilter, json: bool) -> Result<()> {
    let mut resolver = SubjectResolver::new(corpus, subjects);
    let from = filter.from.as_deref().map(|text| resolver.resolve(text)).transpose()?;
    let to = filter.to.as_deref().map(|text| resolver.resolve(text)).transpose()?;
    let from = from.map(|from| from.subject.subject_id());
    let to = to.map(|to| to.subject.subject_id());

    // Keyed by link id: a link written twice is one link.
    let mut found: BTreeMap<Digest, (Link, String, String)> = BTreeMap::new();
    for record in corpus.load_non_graph_records()? {
        let Record::Link { link, left_display, right_display } = record else { continue };
        if from.is_some_and(|from| link.left.subject_id() != from)
            || to.is_some_and(|to| link.right.subject_id() != to)
            || filter.relation.as_ref().is_some_and(|wanted| !wanted.matches(&link.relation))
        {
            continue;
        }
        found.insert(link.link_id(), (link, left_display, right_display));
    }

    if json {
        let entries: Vec<LinkEntry<'_>> = found
            .iter()
            .map(|(id, (link, left, right))| LinkEntry {
                link_id: *id,
                left_subject_id: link.left.subject_id(),
                right_subject_id: link.right.subject_id(),
                left,
                right,
                link,
            })
            .collect();
        println!("{}", serde_json::to_string(&entries)?);
    } else if found.is_empty() {
        println!("no links match");
    } else {
        for (link, left, right) in found.values() {
            println!("{}", link_line(link, left, right));
        }
    }
    Ok(())
}

pub struct SupportArgs {
    pub subject: String,
    pub property: String,
    pub definition: Option<Digest>,
    pub assume: Vec<String>,
    pub domains: Vec<DomainKind>,
    pub bases: Vec<Basis>,
    pub allow_inexact_proof: bool,
    /// The caller's statement that the subject is exact. Without it only a
    /// content subject is.
    pub exact: bool,
}

/// What `support --subject --json` prints.
#[derive(Serialize)]
pub struct SupportReport {
    pub subject_id: Digest,
    pub property: String,
    pub support: SupportOutcome,
    /// Attestations that held and that the reader counts.
    pub counted: Vec<Digest>,
    /// Attestations about the subject under this property that did not count.
    pub left_out: Vec<LeftOutRecord>,
}

/// [`Support`] as JSON: `"supported"`, `"unsupported"` or `{"refuted": id}`.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportOutcome {
    Supported,
    Unsupported,
    Refuted(Digest),
}

#[derive(Serialize)]
pub struct LeftOutRecord {
    pub id: Digest,
    pub reason: LeftOut,
}

impl From<Support> for SupportOutcome {
    fn from(support: Support) -> Self {
        match support {
            Support::Supported => Self::Supported,
            Support::Unsupported => Self::Unsupported,
            Support::Refuted(id) => Self::Refuted(id),
        }
    }
}

/// The support rule for one subject over the attestations about it and the
/// checks. The verdict is `riff_catalog_claims::support`; the lists say which
/// records counted and why each of the others did not.
pub fn support_subject(corpus: &Corpus, subjects: &SubjectArgs, args: &SupportArgs, json: bool) -> Result<()> {
    let resolved = SubjectResolver::new(corpus, subjects).resolve(&args.subject)?;
    let subject_id = resolved.subject.subject_id();
    let mut wanted = PredicateMatch::named(args.property.as_str());
    if let Some(definition) = args.definition {
        wanted = wanted.defined_as(definition);
    }
    let accept = acceptance(&args.assume, &args.domains, &args.bases, args.allow_inexact_proof)?;
    let refuted = RefutedTargets::from_checks(&corpus.checks()?);
    let exact = if args.exact { BTreeSet::from([subject_id]) } else { BTreeSet::new() };

    let attestations = corpus.attestations_about(&subject_id)?;
    let evidence: Vec<_> = attestations
        .iter()
        .map(|attestation| attestation.evidence(attestation.subject.is_exact_given(&exact)))
        .collect();
    let verdict = support(evidence.iter().copied(), &wanted, &accept, &refuted);

    let mut counted = Vec::new();
    let mut left = Vec::new();
    for record in evidence.iter().filter(|record| wanted.matches(record.predicate)) {
        match left_out(record, &accept, &refuted) {
            None => counted.push(record.id),
            Some(reason) => left.push(LeftOutRecord { id: record.id, reason }),
        }
    }
    let report = SupportReport {
        subject_id,
        property: args.property.clone(),
        support: verdict.into(),
        counted,
        left_out: left,
    };

    if json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }
    let outcome = match verdict {
        Support::Supported => "supported".to_string(),
        Support::Unsupported => "unsupported".to_string(),
        Support::Refuted(id) => format!("refuted by {}", id.display_short()),
    };
    let mut reasons: BTreeMap<LeftOut, usize> = BTreeMap::new();
    for record in &report.left_out {
        *reasons.entry(record.reason).or_default() += 1;
    }
    let reasons: Vec<String> =
        reasons.iter().map(|(reason, count)| format!("{count} {}", reason.as_str())).collect();
    let left_note = if reasons.is_empty() { String::new() } else { format!(" ({})", reasons.join(", ")) };
    println!(
        "{}: `{}` {outcome}; {} counted, {} left out{left_note}",
        resolved.label,
        args.property,
        report.counted.len(),
        report.left_out.len(),
    );
    Ok(())
}

/// One step of a `path` pattern, written `RELATION[@DEFINITION][:back]`:
/// `RELATION` is the relation's name, `@DEFINITION` pins one definition of it
/// (64 lowercase hex digits), and `:back` follows the links from their right
/// subject to their left one (the default is left to right). A relation name
/// that itself ends in `:back` or contains `@` cannot be written this way.
pub fn parse_step(text: &str) -> std::result::Result<Step, String> {
    let (rest, direction) = match text.strip_suffix(":back") {
        Some(rest) => (rest, Direction::Backward),
        None => (text, Direction::Forward),
    };
    let (name, definition) = match rest.rsplit_once('@') {
        Some((name, hex)) => {
            let definition = Digest::from_hex(hex).map_err(|_| {
                format!("`{hex}` in step `{text}` is not a definition: expected 64 lowercase hex digits after `@`")
            })?;
            (name, Some(definition))
        }
        None => (rest, None),
    };
    if name.is_empty() {
        return Err(format!("step `{text}` has no relation name; expected RELATION[@DEFINITION][:back]"));
    }
    let mut relation = PredicateMatch::named(name);
    if let Some(definition) = definition {
        relation = relation.defined_as(definition);
    }
    Ok(Step { relation, direction })
}

/// The paths printed when `path --limit` is not given.
pub const DEFAULT_PATH_LIMIT: usize = 1000;

pub struct PathArgs {
    /// The start subject, written as `link add --left` is.
    pub from: String,
    pub steps: Vec<Step>,
    pub assume: Vec<String>,
    pub domains: Vec<DomainKind>,
    pub bases: Vec<Basis>,
    pub allow_inexact_proof: bool,
    /// Subjects the caller states to be exact (written as `--from` is). Content
    /// subjects are exact without being listed.
    pub exact: Vec<String>,
    pub limit: usize,
}

/// What `path --json` prints.
#[derive(Serialize)]
pub struct PathReport {
    pub start: Digest,
    pub start_label: String,
    pub paths: Vec<PathEntry>,
    /// For each end reached by more than one path, how well the paths taken
    /// together close a diamond there.
    pub diamonds: Vec<DiamondEntry>,
}

#[derive(Serialize)]
pub struct PathEntry {
    pub end: Digest,
    pub end_label: String,
    pub support: SupportOutcome,
    /// The assumption roots of the links that counted along the path.
    pub assumptions: Vec<Digest>,
    pub legs: Vec<LegEntry>,
}

#[derive(Serialize)]
pub struct LegEntry {
    /// The relation of the step this leg answers.
    pub relation: String,
    /// `forward` or `backward`.
    pub direction: &'static str,
    /// The subjects in the direction of travel.
    pub from: Digest,
    pub to: Digest,
    pub support: SupportOutcome,
    /// Every link between the two subjects that matches the step.
    pub links: Vec<Digest>,
}

#[derive(Serialize)]
pub struct DiamondEntry {
    pub end: Digest,
    pub end_label: String,
    pub paths: usize,
    pub support: SupportOutcome,
}

impl SupportOutcome {
    /// How the text output says it: `supported`, `unsupported` or `refuted by link ID`.
    fn text(&self) -> String {
        match self {
            Self::Supported => "supported".to_string(),
            Self::Unsupported => "unsupported".to_string(),
            Self::Refuted(id) => format!("refuted by link {}", id.display_short()),
        }
    }
}

/// Find the chains of stored links that fit a pattern from one subject and say
/// how well each is supported. This reads links and infers none: see
/// `riff_catalog_claims::paths`.
pub fn path_command(corpus: &Corpus, subjects: &SubjectArgs, args: &PathArgs, json: bool) -> Result<()> {
    let mut resolver = SubjectResolver::new(corpus, subjects);
    let start = resolver.resolve(&args.from)?;
    let start_id = start.subject.subject_id();
    let mut exact = BTreeSet::new();
    for text in &args.exact {
        exact.insert(resolver.resolve(text)?.subject.subject_id());
    }
    let accept = acceptance(&args.assume, &args.domains, &args.bases, args.allow_inexact_proof)?;

    let mut links = LinkSet::new();
    let mut checks = Vec::new();
    let mut labels: BTreeMap<Digest, String> = BTreeMap::from([(start_id, start.label.clone())]);
    for record in corpus.load_non_graph_records()? {
        match record {
            Record::Link { link, left_display, right_display } => {
                labels.entry(link.left.subject_id()).or_insert(left_display);
                labels.entry(link.right.subject_id()).or_insert(right_display);
                links.insert(link);
            }
            Record::Check { check } => checks.push(check),
            _ => {}
        }
    }
    let label = |id: &Digest| labels.get(id).cloned().unwrap_or_else(|| format!("subject {}", id.display_short()));
    let refuted = RefutedTargets::from_checks(&checks);
    let found = paths(&links, &start_id, &args.steps, &accept, &refuted, &exact, args.limit)?;

    let mut by_end: BTreeMap<Digest, Vec<&Path>> = BTreeMap::new();
    for path in &found {
        by_end.entry(path.end).or_default().push(path);
    }
    let diamonds: Vec<DiamondEntry> = by_end
        .iter()
        .filter(|(_, group)| group.len() > 1)
        .map(|(end, group)| DiamondEntry {
            end: *end,
            end_label: label(end),
            paths: group.len(),
            support: group[1..]
                .iter()
                .fold(Support::Supported, |all, other| all.and(diamond(group[0], other, None)))
                .into(),
        })
        .collect();

    let entries: Vec<PathEntry> = found
        .iter()
        .map(|path| PathEntry {
            end: path.end,
            end_label: label(&path.end),
            support: path.support.into(),
            assumptions: path.assumptions.iter().copied().collect(),
            legs: path
                .legs
                .iter()
                .zip(&args.steps)
                .map(|(leg, step)| LegEntry {
                    relation: step.relation.name.clone(),
                    direction: match step.direction {
                        Direction::Forward => "forward",
                        Direction::Backward => "backward",
                    },
                    from: leg.from,
                    to: leg.to,
                    support: leg.support.into(),
                    links: leg.links.clone(),
                })
                .collect(),
        })
        .collect();

    if json {
        let report = PathReport { start: start_id, start_label: start.label, paths: entries, diamonds };
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }
    if found.is_empty() {
        println!("no path fits the pattern from {}", start.label);
        return Ok(());
    }
    let plural = if found.len() == 1 { "" } else { "s" };
    println!("{} path{plural} from {}", found.len(), start.label);
    for (number, path) in found.iter().enumerate() {
        let roots: Vec<String> = path.assumptions.iter().map(Digest::display_short).collect();
        let roots = if roots.is_empty() { String::new() } else { format!("; relies on assumptions {}", roots.join(", ")) };
        println!("path {}: to {}: {}{roots}", number + 1, label(&path.end), SupportOutcome::from(path.support).text());
        for (leg, step) in path.legs.iter().zip(&args.steps) {
            let arrow = match step.direction {
                Direction::Forward => format!("-[{}]->", step.relation.name),
                Direction::Backward => format!("<-[{}]-", step.relation.name),
            };
            println!(
                "  {} {arrow} {}: {}; {} link{}",
                label(&leg.from),
                label(&leg.to),
                SupportOutcome::from(leg.support).text(),
                leg.links.len(),
                if leg.links.len() == 1 { "" } else { "s" },
            );
        }
    }
    for entry in &diamonds {
        println!("diamond at {}: {} paths, {}", entry.end_label, entry.paths, entry.support.text());
    }
    Ok(())
}
