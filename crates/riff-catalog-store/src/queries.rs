//! `bucket`, `overlap`, `diff`, `root` — the corpus query commands.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use riff_catalog_claims::{
    Acceptance, AttestationSet, Basis, ClaimSet, DomainKind, FacetClosure, Gate, PredicateMatch,
    RefutedTargets, Subject,
};
use riff_catalog_core::{Digest, Dimension, Facet};

use crate::corpus::{Corpus, DigestRow, matches_selector};
use crate::facet::{
    address_of, facet_address_of, facet_exact_of, facet_for_row, parse_facet_dimensions,
};
use crate::table::Table;

pub struct QueryArgs {
    pub unit: String,
    pub mode: String,
    pub facet: String,
    pub use_claims: bool,
    /// Assumption roots (hex) the querier accepts: a conditional claim merges
    /// (with `use_claims`), and a conditional attestation counts (with
    /// `require`), only when its root is listed here. Accepting a root does not
    /// turn either on; naming roots with neither is an error.
    pub assume: Vec<String>,
    pub require: Option<String>,
    /// With `require`: the digest (hex) of the one definition of the property
    /// to rely on. `None` matches every definition of the name.
    pub definition: Option<String>,
    /// The kinds of input set the gate counts; empty means records about every
    /// input only.
    pub domains: Vec<DomainKind>,
    /// The bases the gate counts; empty means every basis.
    pub bases: Vec<Basis>,
    /// With `require`: also count proof-basis attestations about addresses
    /// that are not exact. By default a proof counts only for an exact address.
    pub allow_inexact_proof: bool,
}

impl QueryArgs {
    /// Refuse roots that nothing reads: they would have no effect, and the
    /// output would look as if they had.
    fn check(&self) -> Result<()> {
        if !self.assume.is_empty() && !self.use_claims && self.require.is_none() {
            bail!("--assume applies to --claims or --require, and neither was given");
        }
        Ok(())
    }
}

/// The assumption roots a querier accepts, from their hex.
fn assumed_roots(assume: &[String]) -> Result<BTreeSet<Digest>> {
    assume
        .iter()
        .map(|hex| Ok(Digest::from_hex(hex)?))
        .collect()
}

/// Build the claims closure for one facet, honoring `--assume` roots. A claim
/// that a refuting check points at does not merge.
fn claims_closure(corpus: &Corpus, facet: &Facet, assume: &[String]) -> Result<FacetClosure> {
    let assumed_roots = assumed_roots(assume)?;
    let mut set = ClaimSet::new();
    for claim in corpus.claims()? {
        set.insert(claim);
    }
    let refuted = RefutedTargets::from_checks(&corpus.checks()?);
    Ok(set.closure_for_facet_assuming(facet, &assumed_roots, &refuted))
}

/// `; 2 claims left out (refuted by a check)` for the claims the closure did
/// not merge because a refuting check points at them, or nothing.
fn refuted_claims_note(closure: Option<&FacetClosure>) -> String {
    match closure.map_or(0, |closure| closure.refuted_claims().len()) {
        0 => String::new(),
        1 => "; 1 claim left out (refuted by a check)".to_string(),
        n => format!("; {n} claims left out (refuted by a check)"),
    }
}

fn class_key(
    row: &DigestRow,
    dimensions: &BTreeSet<Dimension>,
    closure: Option<&mut FacetClosure>,
) -> Result<Digest> {
    let address = address_of(row, dimensions)?;
    Ok(match closure {
        Some(closure) => closure.representative(&address),
        None => address,
    })
}

pub fn bucket(
    corpus: &Corpus,
    args: &QueryArgs,
    min_size: usize,
    top: usize,
    json: bool,
) -> Result<()> {
    args.check()?;
    let rows = corpus.digest_rows(&args.unit, &args.mode)?;
    if rows.is_empty() {
        bail!(
            "no digest rows for unit `{}` mode `{}` — ingest something first",
            args.unit,
            args.mode
        );
    }
    let dimensions = parse_facet_dimensions(&args.facet)?;

    let mut closure = if args.use_claims {
        let facet = facet_for_row(&rows[0], &dimensions)?;
        Some(claims_closure(corpus, &facet, &args.assume)?)
    } else {
        None
    };

    let gate = attestation_gate(corpus, args, &rows, &dimensions)?;

    let mut classes: BTreeMap<Digest, Vec<&DigestRow>> = BTreeMap::new();
    let mut excluded = Excluded::default();
    let mut considered = 0usize;
    for row in &rows {
        let address = address_of(row, &dimensions)?;
        if let Some(gate) = &gate
            && !excluded.admits(gate, row_subject_id(row, &dimensions)?)
        {
            continue;
        }
        considered += 1;
        let key = match closure.as_mut() {
            Some(closure) => closure.representative(&address),
            None => address,
        };
        classes.entry(key).or_default().push(row);
    }

    let mut sorted: Vec<(&Digest, &Vec<&DigestRow>)> = classes.iter().collect();
    sorted.sort_by_key(|(_, members)| std::cmp::Reverse(members.len()));

    let mut table = Table::new(&["class", "size", "artifacts", "members"]);
    for (digest, members) in sorted.iter().filter(|(_, m)| m.len() >= min_size).take(top) {
        let artifacts: BTreeSet<&str> =
            members.iter().map(|row| row.artifact_id.as_str()).collect();
        let mut names: Vec<&str> = members.iter().map(|row| row.name.as_str()).collect();
        names.sort();
        names.dedup();
        let sample = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let suffix = if names.len() > 4 {
            format!(" (+{})", names.len() - 4)
        } else {
            String::new()
        };
        table.row(vec![
            digest.display_short(),
            members.len().to_string(),
            artifacts.len().to_string(),
            format!("{sample}{suffix}"),
        ]);
    }

    // Denominator counts only gated-in rows: one attested row in a large
    // corpus is 0% dedup, not ~100% (external review pass 2, P2).
    let dedup_classes = classes.len();
    let percent = if considered == 0 {
        0.0
    } else {
        100.0 * (1.0 - dedup_classes as f64 / considered as f64)
    };
    if json {
        println!("{}", table.to_json());
    } else {
        table.print();
        println!(
            "\n{considered} {unit} graphs -> {dedup_classes} classes at facet {facet} ({mode}); \
             dedup {percent:.1}%{gate}{claims}",
            unit = args.unit,
            facet = args.facet,
            mode = args.mode,
            gate = match &args.require {
                Some(property) => format!(
                    "; {} rows excluded (lack `{property}`{}{})",
                    excluded.rows,
                    excluded.blocked_note(),
                    excluded.inexact_note()
                ),
                None => String::new(),
            },
            claims = refuted_claims_note(closure.as_ref()),
        );
    }
    Ok(())
}

/// One line per stored row of `unit` in `mode`: the full digest of the row's
/// address at `facet`, whether that address is exact (see
/// [`facet_exact_of`]), the batch the row came from and the unit name. Rows
/// are sorted by name, then batch. `name` keeps only the rows with exactly
/// that name. Unlike [`bucket`], each row keeps its own address: no claims are
/// applied, no row is gated out, and nothing is cut by size.
pub fn addresses(
    corpus: &Corpus,
    unit: &str,
    mode: &str,
    facet: &str,
    name: Option<&str>,
    json: bool,
) -> Result<()> {
    let rows = corpus.digest_rows(unit, mode)?;
    if rows.is_empty() {
        bail!("no digest rows for unit `{unit}` mode `{mode}`; ingest something first");
    }
    let dimensions = parse_facet_dimensions(facet)?;
    let mut rows: Vec<&DigestRow> = rows
        .iter()
        .filter(|row| name.is_none_or(|name| row.name == name))
        .collect();
    if rows.is_empty() {
        bail!(
            "no digest rows for unit `{unit}` mode `{mode}` named `{}`",
            name.unwrap_or_default()
        );
    }
    rows.sort_by(|a, b| (&a.name, &a.artifact_id).cmp(&(&b.name, &b.artifact_id)));

    let mut table = Table::new(&["address", "exact", "artifact", "name"]);
    let mut objects = Vec::new();
    for row in rows {
        let address = facet_address_of(row, &dimensions)?.address_digest().to_hex();
        let exact = facet_exact_of(row, &dimensions)?;
        objects.push(serde_json::json!({
            "address": address,
            "exact": exact,
            "artifact": row.artifact_id,
            "name": row.name,
        }));
        table.row(vec![
            address,
            if exact { "yes" } else { "no" }.to_string(),
            row.artifact_id.clone(),
            row.name.clone(),
        ]);
    }
    if json {
        println!("{}", serde_json::Value::Array(objects));
    } else {
        table.print();
    }
    Ok(())
}

/// What the querier is willing to rely on: the `--assume` roots, `--domains`,
/// `--basis` and `--allow-inexact-proof`. Nothing is accepted by default beyond
/// unconditional records about every input, with a proof counted only for an
/// exact address.
pub fn acceptance(
    assume: &[String],
    domains: &[DomainKind],
    bases: &[Basis],
    allow_inexact_proof: bool,
) -> Result<Acceptance> {
    let bases = if bases.is_empty() {
        Acceptance::default().bases
    } else {
        bases.iter().copied().collect()
    };
    let domains = if domains.is_empty() {
        Acceptance::default().domains
    } else {
        domains.iter().copied().collect()
    };
    let exact_bases = if allow_inexact_proof {
        BTreeSet::new()
    } else {
        Acceptance::default().exact_bases
    };
    Ok(Acceptance {
        assumed_roots: assumed_roots(assume)?,
        domains,
        bases,
        exact_bases,
    })
}

/// The attestation gate: the subjects carrying `--require`'s property on
/// evidence the querier accepts, and the subjects a refuting record or check
/// blocks, as subject ids. The rule is `riff_catalog_claims::support`, the one
/// a status that reads the same records uses. Shared by bucket AND overlap:
/// overlap silently bypassing the gate was external review pass 2's P1.
///
/// `rows` are the rows the query considers. An address subject is exact only
/// when every one of those rows with that address says so at the query's facet
/// (`facet_exact_of`); a row stored without exactness bits claims nothing.
/// Rows that share an address should agree about it. Where they do not, the
/// query does not rely on the claim: one row that does not say exact is enough
/// to leave the address out of the exact set.
fn attestation_gate(
    corpus: &Corpus,
    args: &QueryArgs,
    rows: &[DigestRow],
    dimensions: &BTreeSet<Dimension>,
) -> Result<Option<Gate>> {
    let Some(property) = &args.require else {
        return Ok(None);
    };
    let mut set = AttestationSet::new();
    for attestation in corpus.attestations()? {
        set.insert(attestation);
    }
    let refuted = RefutedTargets::from_checks(&corpus.checks()?);
    let mut wanted = PredicateMatch::named(property.as_str());
    if let Some(definition) = &args.definition {
        wanted = wanted.defined_as(Digest::from_hex(definition)?);
    }
    let mut claimed = BTreeSet::new();
    let mut disclaimed = BTreeSet::new();
    for row in rows {
        let subject = row_subject_id(row, dimensions)?;
        if facet_exact_of(row, dimensions)? {
            claimed.insert(subject);
        } else {
            disclaimed.insert(subject);
        }
    }
    let exact: BTreeSet<Digest> = claimed.difference(&disclaimed).copied().collect();
    Ok(Some(set.gate(
        &wanted,
        &acceptance(&args.assume, &args.domains, &args.bases, args.allow_inexact_proof)?,
        &refuted,
        &exact,
    )))
}

/// The rows the attestation gate left out, how many of those it left out
/// because a refuting record or check blocks them, and how many because only a
/// proof about an address that is not exact stands in the way.
#[derive(Default)]
struct Excluded {
    rows: usize,
    blocked: usize,
    inexact: usize,
}

impl Excluded {
    /// Whether the gate lets this subject through, counting it when not.
    fn admits(&mut self, gate: &Gate, subject: Digest) -> bool {
        if gate.permitted.contains(&subject) {
            return true;
        }
        self.rows += 1;
        if gate.blocked.contains(&subject) {
            self.blocked += 1;
        } else if gate.inexact.contains(&subject) {
            self.inexact += 1;
        }
        false
    }

    /// `; 2 of them blocked by a refuting record or check`, or nothing.
    fn blocked_note(&self) -> String {
        match self.blocked {
            0 => String::new(),
            n => format!("; {n} of them blocked by a refuting record or check"),
        }
    }

    /// `; 1 of them have only proof-basis records about an inexact address`,
    /// or nothing.
    fn inexact_note(&self) -> String {
        match self.inexact {
            0 => String::new(),
            n => format!("; {n} of them have only proof-basis records about an inexact address"),
        }
    }
}

/// The id of the subject a row is, at the query's facet: its graph address.
fn row_subject_id(row: &DigestRow, dimensions: &BTreeSet<Dimension>) -> Result<Digest> {
    Ok(Subject::Address(facet_address_of(row, dimensions)?).subject_id())
}

pub fn overlap(
    corpus: &Corpus,
    args: &QueryArgs,
    left: &str,
    right: &str,
    json: bool,
) -> Result<()> {
    args.check()?;
    let rows = corpus.digest_rows(&args.unit, &args.mode)?;
    let dimensions = parse_facet_dimensions(&args.facet)?;

    let mut closure = if args.use_claims {
        let Some(first) = rows.first() else {
            bail!("empty corpus");
        };
        let facet = facet_for_row(first, &dimensions)?;
        Some(claims_closure(corpus, &facet, &args.assume)?)
    } else {
        None
    };

    let gate = attestation_gate(corpus, args, &rows, &dimensions)?;

    let mut left_classes: BTreeMap<Digest, Vec<&DigestRow>> = BTreeMap::new();
    let mut right_classes: BTreeMap<Digest, Vec<&DigestRow>> = BTreeMap::new();
    let mut excluded = Excluded::default();
    for row in &rows {
        let on_left = matches_selector(row, left);
        let on_right = matches_selector(row, right);
        if !on_left && !on_right {
            continue;
        }
        if let Some(gate) = &gate
            && !excluded.admits(gate, row_subject_id(row, &dimensions)?)
        {
            continue;
        }
        let key = class_key(row, &dimensions, closure.as_mut())?;
        if on_left {
            left_classes.entry(key).or_default().push(row);
        }
        if on_right {
            right_classes.entry(key).or_default().push(row);
        }
    }
    if excluded.rows > 0 {
        eprintln!(
            "note: {} rows excluded by --require {}{}{}",
            excluded.rows,
            args.require.as_deref().unwrap_or_default(),
            excluded.blocked_note(),
            excluded.inexact_note()
        );
    }

    let left_keys: BTreeSet<&Digest> = left_classes.keys().collect();
    let right_keys: BTreeSet<&Digest> = right_classes.keys().collect();
    let shared: Vec<&&Digest> = left_keys.intersection(&right_keys).collect();

    let mut table = Table::new(&["class", &format!("A: {left}"), &format!("B: {right}")]);
    for digest in &shared {
        // Projector-friendly: cap member lists, count the rest.
        let names = |classes: &BTreeMap<Digest, Vec<&DigestRow>>| {
            let mut names: Vec<&str> = classes[**digest].iter().map(|r| r.name.as_str()).collect();
            names.sort();
            names.dedup();
            let total = names.len();
            let mut joined = String::new();
            for (index, name) in names.iter().enumerate() {
                let next_len = joined.len() + name.len() + 2;
                if index > 0 && next_len > 56 {
                    joined.push_str(&format!(" (+{})", total - index));
                    break;
                }
                if index > 0 {
                    joined.push_str(", ");
                }
                joined.push_str(name);
            }
            joined
        };
        table.row(vec![
            digest.display_short(),
            names(&left_classes),
            names(&right_classes),
        ]);
    }

    if json {
        println!("{}", table.to_json());
    } else {
        table.print();
        let union = left_keys.union(&right_keys).count();
        println!(
            "\nA: {} classes, B: {} classes, shared: {}, Jaccard {:.3}{}",
            left_keys.len(),
            right_keys.len(),
            shared.len(),
            if union == 0 {
                0.0
            } else {
                shared.len() as f64 / union as f64
            },
            refuted_claims_note(closure.as_ref()),
        );
    }
    Ok(())
}

/// The pairing key of a unit name that pairs units by the exact name: the
/// default for [`diff`].
pub fn exact_name(name: &str) -> String {
    name.to_string()
}

/// Per-dimension comparison of the units two selections pick. Units are
/// paired by `pairing`, a function from a unit name to its pairing key: a
/// tool whose producer decorates names (for example with a numeric suffix
/// that differs between runs) passes a function that removes the decoration,
/// and [`exact_name`] pairs by the name as it is.
pub fn diff(
    corpus: &Corpus,
    unit: &str,
    left: &str,
    right: &str,
    name: Option<&str>,
    pairing: &dyn Fn(&str) -> String,
    json: bool,
) -> Result<()> {
    // Per-dimension survival matrix across both view modes.
    let mut table = Table::new(&["name", "mode", "dimension", "A", "B", "same"]);
    for mode in ["identity", "shape"] {
        let rows = corpus.digest_rows(unit, mode)?;
        // Name is a substring filter, and the comparison key is the name under
        // `pairing`. Collisions after pairing (helpers in multiple objects,
        // duplicate ingests) stay VISIBLE as distinct keyed rows instead of
        // silently keeping the last one (external review pass 2, P2).
        let pick = |selector: &str| -> BTreeMap<String, &DigestRow> {
            let mut grouped: BTreeMap<String, Vec<&DigestRow>> = BTreeMap::new();
            for row in rows
                .iter()
                .filter(|row| matches_selector(row, selector))
                .filter(|row| name.is_none_or(|n| row.name.contains(n)))
            {
                grouped.entry(pairing(&row.name)).or_default().push(row);
            }
            let mut picked = BTreeMap::new();
            for (norm, group) in grouped {
                if let [only] = group.as_slice() {
                    picked.insert(norm, *only);
                } else {
                    for (index, row) in group.into_iter().enumerate() {
                        let key = if index == 0 {
                            row.name.clone()
                        } else {
                            format!("{}#{}", row.name, index + 1)
                        };
                        picked.insert(key, row);
                    }
                }
            }
            picked
        };
        let left_rows = pick(left);
        let right_rows = pick(right);
        let names: BTreeSet<&String> = left_rows.keys().chain(right_rows.keys()).collect();
        for unit_name in names {
            match (left_rows.get(unit_name), right_rows.get(unit_name)) {
                (Some(left_row), Some(right_row)) => {
                    for dimension in Dimension::ALL {
                        let a = left_row.digests.get(&dimension);
                        let b = right_row.digests.get(&dimension);
                        let same = a == b;
                        table.row(vec![
                            unit_name.clone(),
                            mode.to_string(),
                            dimension.as_str().to_string(),
                            a.map(|d| d.display_short()).unwrap_or_default(),
                            b.map(|d| d.display_short()).unwrap_or_default(),
                            if same { "=".into() } else { "DIFF".into() },
                        ]);
                    }
                }
                (Some(_), None) => table.row(vec![
                    unit_name.clone(),
                    mode.to_string(),
                    "-".into(),
                    "present".into(),
                    "absent".into(),
                    "DIFF".into(),
                ]),
                (None, Some(_)) => table.row(vec![
                    unit_name.clone(),
                    mode.to_string(),
                    "-".into(),
                    "absent".into(),
                    "present".into(),
                    "DIFF".into(),
                ]),
                (None, None) => unreachable!("name came from one of the maps"),
            }
        }
    }
    if table.is_empty() {
        bail!("no matching rows for `{left}` / `{right}` at unit `{unit}`");
    }
    if json {
        println!("{}", table.to_json());
    } else {
        table.print();
    }
    Ok(())
}

/// The corpus root (invariant I17): a canonical, order-independent merkle
/// root over the corpus's distinct facet addresses. The leaf for each digest
/// row is its address at the row's full available dimension set — owners,
/// names, units, and ingestion order never enter (identity over logical
/// structure); twin rows collapse to one leaf. `--check` recomputes and
/// fails loudly on mismatch, in the conformance spirit: a corpus that
/// doesn't match its published root is a finding, not a footnote.
pub fn root(
    corpus: &Corpus,
    unit: Option<&str>,
    mode: Option<&str>,
    check: Option<&str>,
    json: bool,
) -> Result<()> {
    let rows = corpus.digest_rows_filtered(unit, mode)?;
    let mut addresses: BTreeSet<Digest> = BTreeSet::new();
    for row in &rows {
        let dimensions: BTreeSet<Dimension> = row.digests.keys().copied().collect();
        addresses.insert(address_of(row, &dimensions)?);
    }
    let leaf_count = addresses.len();
    let root = riff_catalog_core::set_root(addresses);

    if json {
        println!(
            "{}",
            serde_json::json!({
                "root": root.to_hex(),
                "addresses": leaf_count,
                "rows": rows.len(),
                "unit": unit,
                "mode": mode,
            })
        );
    } else {
        println!(
            "corpus root {} ({} distinct addresses over {} rows; unit: {}, mode: {})",
            root.to_hex(),
            leaf_count,
            rows.len(),
            unit.unwrap_or("all"),
            mode.unwrap_or("all"),
        );
    }

    if let Some(expected) = check {
        let expected = Digest::from_hex(expected)?;
        if expected != root {
            bail!(
                "ROOT MISMATCH: corpus is {}, expected {}",
                root.to_hex(),
                expected.to_hex()
            );
        }
        if !json {
            println!("root check OK");
        }
    }
    Ok(())
}
