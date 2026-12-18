//! `diff --nodes`: where two units differ, node by node.
//!
//! Units are paired by name. The whole-graph digests are recomputed from the
//! stored graphs under bound keys (the corpus keeps whole-graph digests only)
//! and checked against the stored ones. The nodes are then paired by
//! `riff-catalog-align` with [`KeyUse::Anchor`]: nodes with equal keys pair
//! first, and the rest pair by content, so a node whose key changed, or that
//! sits at another position, is still paired with its counterpart. What a
//! comparison says about keys therefore depends on the recipe: where keys are
//! positions, equal keys can pair nodes that are not counterparts.
//!
//! Both hashes are kept in the corpus directory, under `node-digests`, so
//! that a repeated diff hashes nothing. The check against the stored digests is
//! made again every time, against the kept hash.
//!
//! The result is one value, [`Outcome`], which serializes as it is and from which
//! the table is made. A node present on both sides is listed in the table when
//! one of these holds:
//!
//! - its own facts differ in a compared dimension (`own facts`);
//! - its child or dependency links, taken through the pairing, differ
//!   (`own links`);
//! - neither, but something it reaches differs in a compared dimension
//!   (`reached content`);
//! - it moved: it is under another parent or group than its counterpart is
//!   (`reparented`), or it kept its parent but is outside the longest run of
//!   siblings that kept their order (`reordered`). A shifted index alone is not
//!   a move;
//! - its key differs from its counterpart's and nothing else does (`key differs`).
//!
//! A node with an own change may also have changed below; the report cannot
//! say. Edges that are not part of the recursive fold (call, reference, data,
//! control, graph) are compared as counts between paired ends; edges at a node
//! that has no counterpart belong to that node's insertion or removal.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use riff_catalog_align::{
    self as matcher, AlignOptions, Differences, Hashed, KeyUse, MatchedBy, Move, NodeChange, NodeDiff,
};
use riff_catalog_core::{Digest, DigestRequest, Dimension, Graph, HashPolicy, Keys, digest_graph};
use serde::{Deserialize, Serialize};

use crate::corpus::{Corpus, DigestRow, GraphRow, matches_selector};
use crate::facet::{dimensions_for_row, parse_facet_dimensions};
use crate::node_cache::{NodeCache, Stored};
use crate::table::Table;

thread_local! {
    static HASH_CALLS: Cell<u64> = const { Cell::new(0) };
}

/// How many graphs the calling thread has hashed for a node diff so far, under
/// bound keys or for matching. The cache is there to keep this from growing on a
/// repeated diff, and the tests read it to see that it does not. A counter of
/// the thread, not of the process, so that tests running side by side do not
/// count each other's work.
#[doc(hidden)]
pub fn hash_calls() -> u64 {
    HASH_CALLS.with(Cell::get)
}

fn count_hash_call() {
    HASH_CALLS.with(|calls| calls.set(calls.get() + 1));
}

/// Two units of one name, compared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compared {
    /// Dimensions in which the whole-graph digests differ.
    pub graph: BTreeSet<Dimension>,
    pub differences: Differences,
}

impl Compared {
    /// Whether no node, no edge and no whole-graph digest differs.
    pub fn is_same(&self) -> bool {
        self.differences.is_same() && self.graph.is_empty()
    }

    /// Whole-graph digests differ although no node or edge was found to.
    pub fn is_unlocalized(&self) -> bool {
        !self.graph.is_empty() && self.differences.is_same()
    }
}

/// What became of one unit name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UnitState {
    /// Only the left selection has the unit.
    OnlyLeft,
    /// Only the right selection has the unit.
    OnlyRight,
    Compared(Compared),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitDiff {
    pub name: String,
    pub level: String,
    #[serde(flatten)]
    pub state: UnitState,
}

/// The result of comparing two selections, as `diff --nodes --json` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// The units found on both sides.
    pub compared: usize,
    /// Of those, the units with no difference at all.
    pub identical: usize,
    /// Every unit name, by level and name.
    pub units: Vec<UnitDiff>,
}

/// Hash a graph under bound keys, the policy the corpus's "identity" records
/// use: the whole-graph digest of each dimension.
fn bound_digests(
    cache: &NodeCache<'_>,
    level: &str,
    graph: &Stored<'_>,
    dimensions: &BTreeSet<Dimension>,
) -> Result<BTreeMap<Dimension, Digest>> {
    let policy = HashPolicy::new(level, Keys::Bound)?;
    cache.fetch(
        "bound",
        policy.policy_id(),
        graph,
        dimensions,
        |digests: &BTreeMap<Dimension, Digest>| digests.keys().eq(dimensions),
        || {
            count_hash_call();
            let request = DigestRequest::new(graph.graph.graph_key.clone(), policy, dimensions.iter().copied())?;
            let result = digest_graph(&request, graph.graph)?;
            Ok(result.hashes.graph.iter().map(|(dimension, digest)| (*dimension, *digest)).collect())
        },
    )
}

/// What matching reads from hashing a graph under free keys.
fn match_digests(cache: &NodeCache<'_>, graph: &Stored<'_>, options: &AlignOptions) -> Result<Hashed> {
    let policy = HashPolicy::new(options.level.as_str(), Keys::Free)?;
    cache.fetch(
        "match",
        policy.policy_id(),
        graph,
        &options.matching,
        |hashed: &Hashed| hashed.fits(graph.graph),
        || {
            count_hash_call();
            Ok(matcher::hash(graph.graph, options)?)
        },
    )
}

/// Compare two graphs of one recipe over `dimensions`, which both hashes cover.
///
/// The nodes are paired on `dimensions` and structure, with equal keys first.
fn compare(
    cache: &NodeCache<'_>,
    level: &str,
    left: &Stored<'_>,
    right: &Stored<'_>,
    dimensions: &[Dimension],
) -> Result<Differences> {
    // Pairing reads structure for node kinds whatever is compared.
    let mut options = AlignOptions::new(level, dimensions.iter().copied().chain([Dimension::Structure]));
    options.keys = KeyUse::Anchor;
    let prepare = |stored: &Stored<'_>| -> Result<matcher::Prepared> {
        let hashed = match_digests(cache, stored, &options)?;
        Ok(matcher::prepare_hashed(Arc::new(stored.graph.clone()), &options, &hashed)?)
    };
    let (l, r) = (prepare(left)?, prepare(right)?);
    let alignment = matcher::align(&l, &r)?;
    let compared: BTreeSet<Dimension> = dimensions.iter().copied().collect();
    Ok(matcher::classify(&l, &r, &alignment, &compared))
}

/// Hash both graphs and compare them, with nothing kept. The hashes are not
/// checked against a corpus here; [`build`] does that.
pub fn compare_graphs(level: &str, left: &Graph, right: &Graph, dimensions: &[Dimension]) -> Result<Compared> {
    let cache = NodeCache::off();
    let (l, r) = (Stored::new(left), Stored::new(right));
    let wanted: BTreeSet<Dimension> = dimensions.iter().copied().collect();
    let (a, b) = (bound_digests(&cache, level, &l, &wanted)?, bound_digests(&cache, level, &r, &wanted)?);
    let graph = dimensions.iter().copied().filter(|d| a.get(d) != b.get(d)).collect();
    Ok(Compared { graph, differences: compare(&cache, level, &l, &r, dimensions)? })
}

fn names(dimensions: &BTreeSet<Dimension>) -> String {
    dimensions.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
}

/// One side of the comparison at one level: for each unit name, its stored
/// graph and its identity digest record.
type Side<'a> = BTreeMap<String, (&'a GraphRow, &'a DigestRow)>;

/// The stored graphs of the selected digest records of one level, keyed by the
/// batch and unit name that tie a graph record to its digest records.
type Graphs<'a> = BTreeMap<(&'a str, &'a str), &'a GraphRow>;

fn side<'a>(label: &str, selector: &str, rows: &[&'a DigestRow], graphs: &Graphs<'a>) -> Result<Side<'a>> {
    let mut out: Side<'a> = BTreeMap::new();
    for row in rows {
        let Some(graph) = graphs.get(&(row.artifact_id.as_str(), row.name.as_str())) else {
            bail!("the digest record of `{}` has no stored graph, so its nodes cannot be compared", row.name);
        };
        if out.insert(row.name.clone(), (*graph, *row)).is_some() {
            bail!("`{}` appears more than once on side {label} at `{selector}`; narrow the selector", row.name);
        }
    }
    Ok(out)
}

/// Hash a stored unit's graph under bound keys and check the result against its
/// stored digests. Done on every diff: a kept hash stands in for the hashing,
/// not for the check.
fn verify(
    cache: &NodeCache<'_>,
    level: &str,
    graph: &Stored<'_>,
    name: &str,
    row: &DigestRow,
) -> Result<Vec<Dimension>> {
    let dimensions: BTreeSet<Dimension> = row.digests.keys().copied().collect();
    let computed = bound_digests(cache, level, graph, &dimensions)
        .with_context(|| format!("hashing the stored graph `{name}`"))?;
    for (dimension, stored) in &row.digests {
        if computed.get(dimension) != Some(stored) {
            bail!(
                "the digest recomputed for `{name}` at {} differs from the stored one; the unit was admitted by \
                 another engine version or policy, so admit it again",
                dimension.as_str()
            );
        }
    }
    Ok(dimensions.into_iter().collect())
}

/// Compare the units two selections pick, as `diff` picks them.
pub fn build(
    corpus: &Corpus,
    unit: &str,
    left: &str,
    right: &str,
    name: Option<&str>,
    facet: Option<&str>,
) -> Result<Outcome> {
    let rows = corpus.digest_rows(unit, "identity")?;
    let wanted = |selector: &str| -> Vec<&DigestRow> {
        rows.iter()
            .filter(|row| matches_selector(row, selector))
            .filter(|row| name.is_none_or(|n| row.name.contains(n)))
            .collect()
    };
    let (left_rows, right_rows) = (wanted(left), wanted(right));
    if left_rows.is_empty() && right_rows.is_empty() {
        bail!("no matching rows for `{left}` / `{right}` at unit `{unit}`");
    }
    let facet_dimensions = facet.map(parse_facet_dimensions).transpose()?;
    let levels: BTreeSet<&str> = left_rows.iter().chain(&right_rows).map(|row| row.level.as_str()).collect();

    let cache = NodeCache::in_corpus(&corpus.dir);
    let mut units = Vec::new();
    for level in levels {
        // The same digest records `diff` selects decide which graphs are read.
        let left_here: Vec<&DigestRow> = left_rows.iter().copied().filter(|row| row.level == level).collect();
        let right_here: Vec<&DigestRow> = right_rows.iter().copied().filter(|row| row.level == level).collect();
        let wanted: BTreeSet<(&str, &str)> =
            left_here.iter().chain(&right_here).map(|row| (row.artifact_id.as_str(), row.name.as_str())).collect();
        let stored = corpus.graph_rows_where(level, Some(unit), None, |graph| {
            wanted.contains(&(graph.artifact_id.as_str(), graph.name.as_str()))
        })?;
        let mut graphs: Graphs<'_> = BTreeMap::new();
        for graph in &stored {
            if graphs.insert((graph.artifact_id.as_str(), graph.name.as_str()), graph).is_some() {
                bail!("two stored graphs named `{}` in batch `{}`", graph.name, graph.artifact_id);
            }
        }
        let a = side("A", left, &left_here, &graphs)?;
        let b = side("B", right, &right_here, &graphs)?;
        let unit_names: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        for unit_name in unit_names {
            let state = match (a.get(unit_name), b.get(unit_name)) {
                (Some(_), None) => UnitState::OnlyLeft,
                (None, Some(_)) => UnitState::OnlyRight,
                (None, None) => unreachable!("name came from one of the maps"),
                (Some((graph_a, row_a)), Some((graph_b, row_b))) => {
                    let (stored_a, stored_b) = (Stored::new(&graph_a.graph), Stored::new(&graph_b.graph));
                    let dims_a = verify(&cache, level, &stored_a, &graph_a.name, row_a)?;
                    let dims_b = verify(&cache, level, &stored_b, &graph_b.name, row_b)?;
                    let shared: Vec<Dimension> = dims_a.iter().copied().filter(|d| dims_b.contains(d)).collect();
                    let dimensions: Vec<Dimension> = match &facet_dimensions {
                        Some(wanted) => {
                            let (on_a, on_b) = (dimensions_for_row(row_a, wanted)?, dimensions_for_row(row_b, wanted)?);
                            on_a.intersection(&on_b).copied().collect()
                        }
                        None => shared,
                    };
                    let differences = compare(&cache, level, &stored_a, &stored_b, &dimensions)
                        .with_context(|| format!("comparing the nodes of `{unit_name}`"))?;
                    // Both rows were checked against their graphs, so the stored
                    // digests are the whole-graph digests.
                    let graph = dimensions
                        .iter()
                        .copied()
                        .filter(|d| row_a.digests.get(d) != row_b.digests.get(d))
                        .collect();
                    UnitState::Compared(Compared { graph, differences })
                }
            };
            units.push(UnitDiff { name: unit_name.clone(), level: level.to_string(), state });
        }
    }
    let compared: Vec<&Compared> = units
        .iter()
        .filter_map(|unit| match &unit.state {
            UnitState::Compared(compared) => Some(compared),
            _ => None,
        })
        .collect();
    let identical = compared.iter().filter(|compared| compared.is_same()).count();
    Ok(Outcome { compared: compared.len(), identical, units })
}

impl Outcome {
    /// The sum of the units' [`Summary::gave_up_gaps`](matcher::Summary::gave_up_gaps).
    pub fn gave_up_gaps(&self) -> u32 {
        self.units
            .iter()
            .filter_map(|unit| match &unit.state {
                UnitState::Compared(compared) => Some(compared.differences.summary.gave_up_gaps),
                _ => None,
            })
            .sum()
    }

    /// The differences as a table, one row for each unit on one side only, node,
    /// edge or unlocalized whole-graph difference. With `readable`, the separator
    /// inside a node key prints as a space; the exact key is kept otherwise.
    pub fn table(&self, readable: bool) -> Table {
        let shown = |key: String| if readable { key.replace('\u{1f}', " ") } else { key };
        let mut table = Table::new(&["name", "node", "change", "dimensions", "cycle", "partner", "matched by"]);
        for unit in &self.units {
            let row = |node: &str, change: &str, dims: &str, cycle: &str, partner: &str, matched_by: &str| {
                vec![
                    unit.name.clone(),
                    node.into(),
                    change.into(),
                    dims.into(),
                    cycle.into(),
                    partner.into(),
                    matched_by.into(),
                ]
            };
            let compared = match &unit.state {
                UnitState::OnlyLeft => {
                    table.row(row("-", "unit only in A", "", "", "", ""));
                    continue;
                }
                UnitState::OnlyRight => {
                    table.row(row("-", "unit only in B", "", "", "", ""));
                    continue;
                }
                UnitState::Compared(compared) => compared,
            };
            if compared.is_same() {
                continue;
            }
            for entry in compared.differences.differing() {
                let cycle = if entry.cycle > 0 { entry.cycle.to_string() } else { String::new() };
                let (change, dims, partner, matched_by) = node_cells(entry);
                table.row(row(&shown(entry.node.canonical_key()), &change, &dims, &cycle, &partner.map(&shown).unwrap_or_default(), matched_by));
            }
            let mut edges: Vec<(String, String)> = compared
                .differences
                .edges
                .iter()
                .map(|edge| {
                    let text = format!(
                        "{} -{} ({})-> {}",
                        edge.source.canonical_key(),
                        edge.label,
                        edge.role.as_str(),
                        edge.target.canonical_key()
                    );
                    let change = match (edge.left, edge.right) {
                        (_, 0) => "edge only in A".to_string(),
                        (0, _) => "edge only in B".to_string(),
                        (l, r) => format!("edge count {l} in A, {r} in B"),
                    };
                    (text, change)
                })
                .collect();
            edges.sort();
            for (text, change) in &edges {
                table.row(row(&shown(text.clone()), change, "", "", "", ""));
            }
            if compared.is_unlocalized() {
                table.row(row(
                    "-",
                    "whole-graph digest differs; no node or edge difference found",
                    &names(&compared.graph),
                    "",
                    "",
                    "",
                ));
            }
        }
        table
    }
}

/// The change, dimensions, partner key and pairing text of one node's row.
fn node_cells(entry: &NodeDiff) -> (String, String, Option<String>, &'static str) {
    match &entry.change {
        NodeChange::OnlyLeft => ("node only in A".to_string(), String::new(), None, ""),
        NodeChange::OnlyRight => ("node only in B".to_string(), String::new(), None, ""),
        NodeChange::Matched { partner, by, diff } => {
            let mut parts = Vec::new();
            if !diff.own.is_empty() {
                parts.push("own facts");
            }
            if diff.links {
                parts.push("own links");
            }
            if !diff.below.is_empty() {
                parts.push("reached content");
            }
            match diff.moved {
                Some(Move::Reparented) => parts.push("reparented"),
                Some(Move::Reordered) => parts.push("reordered"),
                None => {}
            }
            let key_differs = *partner != entry.node;
            if parts.is_empty() {
                parts.push("key differs");
            }
            let listed = if diff.own.is_empty() { &diff.below } else { &diff.own };
            let partner = key_differs.then(|| partner.canonical_key());
            let matched_by = if key_differs { matched_by_text(*by) } else { "" };
            (parts.join(" and "), names(listed), partner, matched_by)
        }
    }
}

/// Why two nodes with different keys were paired, in words.
fn matched_by_text(how: MatchedBy) -> &'static str {
    match how {
        MatchedBy::Key => "key",
        MatchedBy::Root => "root",
        MatchedBy::IdenticalSubtree => "identical subtree",
        MatchedBy::InsideIdentical => "inside identical subtree",
        MatchedBy::Sequence => "sequence",
        MatchedBy::ContainerOverlap => "container overlap",
        MatchedBy::OnlyOfKind => "only of kind",
        MatchedBy::CycleColour => "cycle colour",
    }
}

pub fn run(
    corpus: &Corpus,
    unit: &str,
    left: &str,
    right: &str,
    name: Option<&str>,
    facet: Option<&str>,
    json: bool,
) -> Result<()> {
    let outcome = build(corpus, unit, left, right, name, facet)?;
    if json {
        println!("{}", serde_json::to_string(&outcome)?);
        return Ok(());
    }
    let table = outcome.table(true);
    let units = |n: usize| if n == 1 { "1 unit".to_string() } else { format!("{n} units") };
    if table.is_empty() {
        println!("no differences in {} compared", units(outcome.compared));
    } else {
        table.print();
        println!(
            "\n{} compared, {} identical (bound keys; nodes with equal keys paired first, the rest by content)",
            units(outcome.compared),
            outcome.identical
        );
    }
    let gave_up_gaps = outcome.gave_up_gaps();
    if gave_up_gaps > 0 {
        println!(
            "{gave_up_gaps} stretches of repeated siblings were too long to pair exactly; some of their nodes may be listed as \
             only in A or only in B although they have a counterpart"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use riff_catalog_align::PairDiff;
    use riff_catalog_core::{EdgeRole, EntityKey, GraphKey, NodeKey};

    const DIMS: [Dimension; 2] = [Dimension::Structure, Dimension::Names];

    fn key(local: &str) -> NodeKey {
        NodeKey::entity(EntityKey::new("t.node", "o", local).unwrap())
    }

    fn graph() -> Graph {
        Graph::new(GraphKey::new(EntityKey::new("t.graph", "o", "g").unwrap(), "g").unwrap())
    }

    /// A root with one `body` child per (key, op) pair, in order; each op carries
    /// its text as a structure fact.
    fn body_keyed(ops: &[(&str, &str)]) -> Graph {
        let mut g = graph();
        g.add_node(key("root"), "t.fn").unwrap();
        g.add_field(&key("root"), Dimension::Names, "name", "f").unwrap();
        for (index, (local, op)) in ops.iter().enumerate() {
            let node = key(local);
            g.add_node(node.clone(), "t.op").unwrap();
            g.add_field(&node, Dimension::Structure, "op", *op).unwrap();
            g.add_child(&key("root"), "body", index as u32, &node).unwrap();
        }
        g
    }

    /// [`body_keyed`] with the keys `op0`, `op1`, ...
    fn body(ops: &[&str]) -> Graph {
        let keyed: Vec<(String, &str)> =
            ops.iter().enumerate().map(|(index, op)| (format!("op{index}"), *op)).collect();
        body_keyed(&keyed.iter().map(|(local, op)| (local.as_str(), *op)).collect::<Vec<_>>())
    }

    fn compare_all(left: &Graph, right: &Graph) -> Compared {
        compare_graphs("t/1", left, right, &DIMS).unwrap()
    }

    /// The listed entry of the node, if it differs.
    fn entry_of<'a>(comparison: &'a Compared, local: &str) -> Option<&'a NodeDiff> {
        let wanted = key(local);
        comparison.differences.differing().find(|entry| entry.node == wanted)
    }

    fn change_of<'a>(comparison: &'a Compared, local: &str) -> Option<&'a NodeChange> {
        entry_of(comparison, local).map(|entry| &entry.change)
    }

    /// What differs in a node that is paired: its pair's difference.
    fn diff_of<'a>(comparison: &'a Compared, local: &str) -> Option<&'a PairDiff> {
        match change_of(comparison, local)? {
            NodeChange::Matched { diff, .. } => Some(diff),
            other => panic!("`{local}` is {other:?}"),
        }
    }

    fn listed(comparison: &Compared) -> usize {
        comparison.differences.differing().count()
    }

    fn pd(own: &[Dimension], links: bool, below: &[Dimension], moved: Option<Move>) -> PairDiff {
        PairDiff { moved, own: set(own), links, below: set(below) }
    }

    fn set(dimensions: &[Dimension]) -> BTreeSet<Dimension> {
        dimensions.iter().copied().collect()
    }

    #[test]
    fn equal_graphs_have_no_differences() {
        let comparison = compare_all(&body(&["add", "mul"]), &body(&["add", "mul"]));
        assert!(comparison.is_same(), "{comparison:?}");
    }

    #[test]
    fn a_changed_fact_is_found_at_the_leaf_and_ripples_to_the_root_only() {
        let comparison = compare_all(&body(&["add", "mul"]), &body(&["add", "sub"]));
        assert_eq!(diff_of(&comparison, "op1"), Some(&pd(&[Dimension::Structure], false, &[], None)));
        assert_eq!(
            diff_of(&comparison, "root"),
            Some(&pd(&[], false, &[Dimension::Structure], None)),
            "the root's own facts and links are the same; the names dimension did not change below it"
        );
        assert_eq!(change_of(&comparison, "op0"), None, "an untouched sibling is not reported");
        assert_eq!(listed(&comparison), 2);
        assert!(comparison.differences.edges.is_empty());
        assert_eq!(comparison.graph, set(&[Dimension::Structure]));
    }

    #[test]
    fn a_compared_dimension_restricts_what_is_reported() {
        let (left, right) = (body(&["add", "mul"]), body(&["add", "sub"]));
        let names_only = compare_graphs("t/1", &left, &right, &[Dimension::Names]).unwrap();
        assert!(names_only.is_same(), "the change is in structure only: {names_only:?}");
    }

    #[test]
    fn swapped_child_ordinals_reorder_the_swapped_child_and_change_the_parents_links() {
        let left = body(&["add", "mul"]);
        let mut right = graph();
        right.add_node(key("root"), "t.fn").unwrap();
        right.add_field(&key("root"), Dimension::Names, "name", "f").unwrap();
        for (index, op) in ["add", "mul"].iter().enumerate() {
            let node = key(&format!("op{index}"));
            right.add_node(node.clone(), "t.op").unwrap();
            right.add_field(&node, Dimension::Structure, "op", *op).unwrap();
        }
        right.add_child(&key("root"), "body", 0, &key("op1")).unwrap();
        right.add_child(&key("root"), "body", 1, &key("op0")).unwrap();

        let comparison = compare_all(&left, &right);
        assert_eq!(diff_of(&comparison, "root"), Some(&pd(&[], true, &[], None)));
        assert_eq!(diff_of(&comparison, "op1"), Some(&pd(&[], false, &[], Some(Move::Reordered))));
        assert_eq!(change_of(&comparison, "op0"), None, "the other leaf keeps its place in the longest ordered run");
        assert_eq!(listed(&comparison), 2, "{comparison:?}");
    }

    #[test]
    fn an_insertion_between_siblings_is_not_a_move() {
        let left = body(&["add", "mul"]);
        let right = body_keyed(&[("op0", "add"), ("new", "sub"), ("op1", "mul")]);
        let comparison = compare_all(&left, &right);
        assert_eq!(change_of(&comparison, "new"), Some(&NodeChange::OnlyRight));
        assert_eq!(diff_of(&comparison, "root"), Some(&pd(&[], true, &[], None)));
        assert_eq!(change_of(&comparison, "op1"), None, "its index shifted, its place among its siblings did not");
        assert_eq!(listed(&comparison), 2, "{comparison:?}");
    }

    /// A root with two groups under labels `k1` and `k2`; the op `a` hangs under one of them.
    fn groups(under_first: bool) -> Graph {
        let mut g = graph();
        g.add_node(key("root"), "t.fn").unwrap();
        for name in ["k1", "k2"] {
            g.add_node(key(name), "t.grp").unwrap();
            g.add_field(&key(name), Dimension::Names, "name", name).unwrap();
            g.add_child(&key("root"), name, 0, &key(name)).unwrap();
        }
        g.add_node(key("a"), "t.op").unwrap();
        g.add_field(&key("a"), Dimension::Structure, "op", "add").unwrap();
        g.add_child(&key(if under_first { "k1" } else { "k2" }), "body", 0, &key("a")).unwrap();
        g
    }

    #[test]
    fn a_node_under_another_parent_is_reparented() {
        let comparison = compare_all(&groups(true), &groups(false));
        assert_eq!(diff_of(&comparison, "a"), Some(&pd(&[], false, &[], Some(Move::Reparented))));
        let links = pd(&[], true, &[], None);
        assert_eq!(diff_of(&comparison, "k1"), Some(&links));
        assert_eq!(diff_of(&comparison, "k2"), Some(&links));
        assert_eq!(
            diff_of(&comparison, "root"),
            Some(&pd(&[], false, &DIMS, None)),
            "a link below changes what the root reaches in every dimension"
        );
        assert_eq!(listed(&comparison), 4, "{comparison:?}");
    }

    #[test]
    fn nodes_with_other_keys_are_paired_by_content_and_name_their_partner() {
        let left = body(&["add", "mul"]);
        let right = body_keyed(&[("x0", "add"), ("x1", "mul")]);
        let comparison = compare_all(&left, &right);
        assert!(comparison.differences.nodes.iter().all(|entry| entry.change != NodeChange::OnlyLeft));
        assert_eq!(listed(&comparison), 2, "the root is the same and the ops differ in key only: {comparison:?}");
        for (local, other) in [("op0", "x0"), ("op1", "x1")] {
            let entry = entry_of(&comparison, local).expect("listed");
            assert_eq!(
                entry.change,
                NodeChange::Matched { partner: key(other), by: MatchedBy::InsideIdentical, diff: pd(&[], false, &[], None) }
            );
        }
        assert!(!comparison.graph.is_empty(), "bound-key digests see the keys");
    }

    #[test]
    fn a_node_whose_key_and_content_both_changed_is_paired_by_position() {
        let left = body(&["add", "mul", "sub"]);
        let right = body_keyed(&[("op0", "add"), ("y", "div"), ("op2", "sub")]);
        let comparison = compare_all(&left, &right);
        let entry = entry_of(&comparison, "op1").expect("listed");
        assert_eq!(
            entry.change,
            NodeChange::Matched {
                partner: key("y"),
                by: MatchedBy::Sequence,
                diff: pd(&[Dimension::Structure], false, &[], None)
            }
        );
        let one_sided = |entry: &NodeDiff| matches!(entry.change, NodeChange::OnlyLeft | NodeChange::OnlyRight);
        assert!(!comparison.differences.differing().any(one_sided));
    }

    #[test]
    fn added_and_removed_nodes_are_reported_with_their_parent() {
        let comparison = compare_all(&body(&["add", "mul"]), &body(&["add", "mul", "sub"]));
        assert_eq!(change_of(&comparison, "op2"), Some(&NodeChange::OnlyRight));
        assert_eq!(diff_of(&comparison, "root"), Some(&pd(&[], true, &[], None)));
        let reverse = compare_all(&body(&["add", "mul", "sub"]), &body(&["add", "mul"]));
        assert_eq!(change_of(&reverse, "op2"), Some(&NodeChange::OnlyLeft));
    }

    #[test]
    fn edges_outside_the_recursive_fold_are_compared_as_counts() {
        let left = body(&["add", "mul"]);
        let mut right = body(&["add", "mul"]);
        right.add_edge(&key("op0"), "uses", &key("op1"), EdgeRole::Data).unwrap();

        let comparison = compare_all(&left, &right);
        assert_eq!(listed(&comparison), 0, "no per-node digest sees a data edge: {comparison:?}");
        let [edge] = &comparison.differences.edges[..] else { panic!("one edge differs") };
        assert_eq!((edge.left, edge.right), (0, 1));
        assert_eq!((&edge.source, &edge.target, edge.role), (&key("op0"), &key("op1"), EdgeRole::Data));
        assert!(!comparison.graph.is_empty(), "the whole-graph digest does see it");
        assert!(!comparison.is_unlocalized());
    }

    #[test]
    fn origin_edges_are_provenance_and_not_compared() {
        let left = body(&["add"]);
        let mut right = body(&["add"]);
        right.add_edge(&key("op0"), "from", &key("root"), EdgeRole::Origin).unwrap();
        assert!(compare_all(&left, &right).is_same());
    }

    /// Two nodes that depend on each other, `a` carrying a fact.
    fn pair(fact: &str) -> Graph {
        let mut g = graph();
        for local in ["a", "b"] {
            g.add_node(key(local), "t.op").unwrap();
        }
        g.add_field(&key("a"), Dimension::Structure, "op", fact).unwrap();
        g.add_edge(&key("a"), "needs", &key("b"), EdgeRole::Dependency).unwrap();
        g.add_edge(&key("b"), "needs", &key("a"), EdgeRole::Dependency).unwrap();
        g
    }

    #[test]
    fn nodes_in_a_cycle_group_are_flagged_with_the_group_size() {
        let comparison = compare_all(&pair("x"), &pair("y"));
        let (a, b) = (entry_of(&comparison, "a").unwrap(), entry_of(&comparison, "b").unwrap());
        assert_eq!(diff_of(&comparison, "a"), Some(&pd(&[Dimension::Structure], false, &[], None)));
        assert_eq!(
            diff_of(&comparison, "b"),
            Some(&pd(&[], false, &[Dimension::Structure], None)),
            "b's own facts are unchanged; its group's digest is not"
        );
        assert_eq!((a.cycle, b.cycle), (2, 2));
    }

    #[test]
    fn equal_cyclic_graphs_have_no_differences() {
        assert!(compare_all(&pair("x"), &pair("x")).is_same());
    }
}
