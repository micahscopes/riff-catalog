//! Chains of links that fit a pattern, and how well each chain is supported.
//!
//! Links are never closed under composition (invariant L3), and nothing here
//! changes that: [`paths`] reads links, infers nothing and stores nothing. A
//! reader declares a pattern of relations, a list of [`Step`]s; [`paths`] finds
//! the chains of stored links that fit it from a start subject. Two links that
//! share a subject do not make a third link between the ends; a reader that
//! wants "lowers then emits is a build" says so by asking for that pattern.
//!
//! A chain is made of legs. A [`Leg`] groups every link between one pair of
//! subjects that matches a step, and its support is the support rule
//! ([`crate::support()`]) over those links, so a leg is read exactly as the
//! links about one subject are read elsewhere. A link is about two subjects,
//! and a proof of it is relied on only when both are exact, as a proof about an
//! address is relied on only when the address is. The support of a chain is
//! the conjunction ([`Support::and`]) of its legs: one refuted leg refutes it,
//! otherwise one unsupported leg leaves it unsupported.

use std::collections::{BTreeMap, BTreeSet};

use riff_catalog_core::Digest;

use crate::error::ClaimsError;
use crate::link::{Link, LinkSet};
use crate::scope::Acceptance;
use crate::support::{Evidence, PredicateMatch, RefutedTargets, Support, left_out, support};

/// Which way along a link a step goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    /// From a link's left subject to its right subject.
    Forward,
    /// From a link's right subject to its left subject.
    Backward,
}

/// One step of a pattern: follow links of this relation in this direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub relation: PredicateMatch,
    pub direction: Direction,
}

impl Step {
    /// Follow links of `relation` from left to right.
    pub fn forward(relation: PredicateMatch) -> Self {
        Self {
            relation,
            direction: Direction::Forward,
        }
    }

    /// Follow links of `relation` from right to left.
    pub fn backward(relation: PredicateMatch) -> Self {
        Self {
            relation,
            direction: Direction::Backward,
        }
    }
}

/// Every link between one pair of subjects that matches a step.
///
/// `from` and `to` are subject ids in the direction of travel: for a backward
/// step the stored links go from `to` to `from`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leg {
    pub from: Digest,
    pub to: Digest,
    /// The support rule over the links, whether or not each counts.
    pub support: Support,
    /// The ids of all of those links, in id order.
    pub links: Vec<Digest>,
}

/// A chain of legs, one for each step of a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// The subject id the last leg reaches, or the start for an empty pattern.
    pub end: Digest,
    pub legs: Vec<Leg>,
    /// The conjunction of the legs' supports.
    pub support: Support,
    /// The assumption roots of the links that were counted as holding in the
    /// legs: what the reader assumed that this chain actually leans on.
    pub assumptions: BTreeSet<Digest>,
}

impl Path {
    /// The subject id the chain starts at.
    pub fn start(&self) -> Digest {
        self.legs.first().map_or(self.end, |leg| leg.from)
    }
}

/// What a leg is read under: the reader's acceptance, the records a refuting
/// check points at, and the subjects the caller knows to be exact.
struct Reading<'a> {
    accept: &'a Acceptance,
    refuted: &'a RefutedTargets,
    exact: &'a BTreeSet<Digest>,
}

impl Reading<'_> {
    /// The leg over `found` (links between one pair, in id order), and the
    /// assumption roots of those of its links that counted.
    fn leg(
        &self,
        from: Digest,
        to: Digest,
        found: &[(Digest, &Link)],
        step: &Step,
    ) -> (Leg, BTreeSet<Digest>) {
        let evidence: Vec<Evidence<'_>> = found
            .iter()
            .map(|(_, link)| {
                let exact =
                    link.left.is_exact_given(self.exact) && link.right.is_exact_given(self.exact);
                link.evidence(exact)
            })
            .collect();
        let verdict = support(
            evidence.iter().copied(),
            &step.relation,
            self.accept,
            self.refuted,
        );
        let roots = evidence
            .iter()
            .filter(|record| left_out(record, self.accept, self.refuted).is_none())
            .filter_map(|record| record.scope.assumptions)
            .collect();
        let leg = Leg {
            from,
            to,
            support: verdict,
            links: found.iter().map(|(id, _)| *id).collect(),
        };
        (leg, roots)
    }
}

/// The links of a set by subject, so that a walk reads each link once.
struct Index<'a> {
    by_left: BTreeMap<Digest, Vec<(Digest, &'a Link)>>,
    by_right: BTreeMap<Digest, Vec<(Digest, &'a Link)>>,
}

impl<'a> Index<'a> {
    fn new(links: &'a LinkSet) -> Self {
        let mut index = Self {
            by_left: BTreeMap::new(),
            by_right: BTreeMap::new(),
        };
        // Link id order, so every list below is in link id order.
        for (id, link) in links.iter() {
            index
                .by_left
                .entry(link.left.subject_id())
                .or_default()
                .push((*id, link));
            index
                .by_right
                .entry(link.right.subject_id())
                .or_default()
                .push((*id, link));
        }
        index
    }

    /// The links a step follows from `at`, grouped by the subject they reach,
    /// in subject id order.
    fn next(&self, at: &Digest, step: &Step) -> BTreeMap<Digest, Vec<(Digest, &'a Link)>> {
        let here = match step.direction {
            Direction::Forward => &self.by_left,
            Direction::Backward => &self.by_right,
        };
        let mut grouped: BTreeMap<Digest, Vec<(Digest, &'a Link)>> = BTreeMap::new();
        for (id, link) in here.get(at).into_iter().flatten() {
            if step.relation.matches(&link.relation) {
                let reached = match step.direction {
                    Direction::Forward => link.right.subject_id(),
                    Direction::Backward => link.left.subject_id(),
                };
                grouped.entry(reached).or_default().push((*id, *link));
            }
        }
        grouped
    }
}

/// The chains of links from `start` that fit `pattern`, one step after the
/// other. Nothing is inferred: a chain exists only where a stored link matches
/// each step.
///
/// - Each leg groups all links between one pair of subjects that match its
///   step. A subject may appear twice on one chain when the links lead back to
///   it; the pattern bounds the length.
/// - The support of a leg is the support rule over its links under `accept` and
///   `refuted`. A link's subject is exact when both its ends are
///   ([`crate::Subject::is_exact_given`] with `exact`), so a proof-basis link
///   needs both ends exact unless `accept` says otherwise. A content subject is
///   exact without being listed.
/// - The support of a path is the conjunction of its legs
///   ([`Support::and`]). The empty pattern gives one path, supported, that ends
///   at `start`. A path whose legs are unsupported or refuted is still listed.
/// - `assumptions` collects the assumption roots of the links that counted.
/// - The results are ordered by end subject id, then by the link ids of the
///   legs. More than `limit` paths is an error ([`ClaimsError::PathLimit`]):
///   nothing is cut silently, and the walk stops as soon as the limit is passed.
pub fn paths(
    links: &LinkSet,
    start: &Digest,
    pattern: &[Step],
    accept: &Acceptance,
    refuted: &RefutedTargets,
    exact: &BTreeSet<Digest>,
    limit: usize,
) -> Result<Vec<Path>, ClaimsError> {
    let index = Index::new(links);
    let reading = Reading {
        accept,
        refuted,
        exact,
    };
    let mut found = Vec::new();
    let mut so_far = Vec::new();
    walk(
        &index,
        &reading,
        *start,
        pattern,
        &mut so_far,
        &mut found,
        limit,
    )?;
    found.sort_by(|a, b| {
        a.end.cmp(&b.end).then_with(|| {
            a.legs
                .iter()
                .map(|leg| &leg.links)
                .cmp(b.legs.iter().map(|leg| &leg.links))
        })
    });
    Ok(found)
}

fn walk(
    index: &Index<'_>,
    reading: &Reading<'_>,
    at: Digest,
    pattern: &[Step],
    so_far: &mut Vec<(Leg, BTreeSet<Digest>)>,
    found: &mut Vec<Path>,
    limit: usize,
) -> Result<(), ClaimsError> {
    let Some((step, rest)) = pattern.split_first() else {
        if found.len() >= limit {
            return Err(ClaimsError::PathLimit { limit });
        }
        found.push(Path {
            end: at,
            legs: so_far.iter().map(|(leg, _)| leg.clone()).collect(),
            support: so_far
                .iter()
                .fold(Support::Supported, |all, (leg, _)| all.and(leg.support)),
            assumptions: so_far
                .iter()
                .flat_map(|(_, roots)| roots.iter().copied())
                .collect(),
        });
        return Ok(());
    };
    for (next, links) in index.next(&at, step) {
        so_far.push(reading.leg(at, next, &links, step));
        walk(index, reading, next, rest, so_far, found, limit)?;
        so_far.pop();
    }
    Ok(())
}

/// The leg from `from` to `to` for one step, read as a leg of [`paths`] is, or
/// `None` when no stored link between the two matches the step. This builds the
/// third leg of a [`diamond`] from the two ends of the sides: for a forward
/// step the links go from `from` to `to`, for a backward step from `to` to
/// `from`.
pub fn closing_leg(
    links: &LinkSet,
    from: &Digest,
    to: &Digest,
    step: &Step,
    accept: &Acceptance,
    refuted: &RefutedTargets,
    exact: &BTreeSet<Digest>,
) -> Option<Leg> {
    let (left, right) = match step.direction {
        Direction::Forward => (from, to),
        Direction::Backward => (to, from),
    };
    let found: Vec<(Digest, &Link)> = links
        .iter()
        .filter(|(_, link)| {
            step.relation.matches(&link.relation)
                && link.left.subject_id() == *left
                && link.right.subject_id() == *right
        })
        .map(|(id, link)| (*id, link))
        .collect();
    if found.is_empty() {
        return None;
    }
    let reading = Reading {
        accept,
        refuted,
        exact,
    };
    Some(reading.leg(*from, *to, &found, step).0)
}

/// Whether two paths from one start close a diamond, and how well.
///
/// - The paths must start at the same subject (`Path::start`); otherwise there
///   is no diamond and the result is `Unsupported`.
/// - When their ends are equal the diamond closes by itself: the result is the
///   conjunction of the two supports. A `closing` leg is not needed and is
///   ignored.
/// - When the ends differ, `closing` must be a leg that joins them, from one
///   end to the other in either order (a leg is built from a [`Step`] with
///   [`closing_leg`], and the step chooses the direction); the result is then
///   the conjunction of all three supports.
/// - A diamond with unequal ends and no closing leg, or a closing leg that does
///   not join the two ends, is `Unsupported`. Nothing about the missing leg is
///   inferred.
pub fn diamond(a: &Path, b: &Path, closing: Option<&Leg>) -> Support {
    if a.start() != b.start() {
        return Support::Unsupported;
    }
    let sides = a.support.and(b.support);
    if a.end == b.end {
        return sides;
    }
    match closing {
        Some(leg)
            if (leg.from == a.end && leg.to == b.end) || (leg.from == b.end && leg.to == a.end) =>
        {
            sides.and(leg.support)
        }
        _ => Support::Unsupported,
    }
}
