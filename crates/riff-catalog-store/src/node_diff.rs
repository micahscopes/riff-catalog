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
//! A node present on both sides is reported when one of these holds:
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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use riff_catalog_align::{self as matcher, AlignOptions, KeyUse, MatchedBy, Move};
use riff_catalog_core::{DigestRequest, DigestResult, Dimension, Graph, HashPolicy, Keys, NodeKey, digest_graph};

use crate::corpus::{Corpus, DigestRow, GraphRow, matches_selector};
use crate::facet::{dimensions_for_row, parse_facet_dimensions};
use crate::table::Table;

/// How one node differs between the two sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeChange {
    OnlyLeft,
    OnlyRight,
    Changed {
        /// Dimensions in which the node's own facts differ.
        facts: BTreeSet<Dimension>,
        /// Whether the node's child or dependency links, taken through the
        /// pairing, differ.
        links: bool,
        /// Dimensions in which something the node reaches differs. Empty when
        /// `facts` or `links` already explain the difference.
        reached: BTreeSet<Dimension>,
        /// How the node moved, if it did.
        moved: Option<Move>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeEntry {
    /// The node's key on the left, or on the right for a node only there.
    pub node: NodeKey,
    pub change: NodeChange,
    /// Members of the largest cycle group the node is in on either side
    /// (0 when it is in none). A cycle group's digest cannot say which member
    /// changed; the node's own facts can.
    pub cycle: usize,
    /// The key of the node's counterpart on the right, when it differs from `node`.
    pub partner: Option<NodeKey>,
    /// How the node was paired with its counterpart; `None` for a node on one side only.
    pub matched_by: Option<MatchedBy>,
}

/// An edge outside the recursive fold whose count differs between the sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeEntry {
    pub edge: String,
    pub left: usize,
    pub right: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    pub nodes: Vec<NodeEntry>,
    pub edges: Vec<EdgeEntry>,
    /// Dimensions in which the whole-graph digests differ.
    pub graph: BTreeSet<Dimension>,
    /// Gaps of a common subsequence that were too large to solve and had nothing
    /// to anchor on; zero unless a group of siblings is very long and made of
    /// repeats. Nodes in such a gap may be listed as only on one side although a
    /// counterpart exists.
    pub gave_up_gaps: u32,
}

impl Comparison {
    /// Whether no node, no edge and no whole-graph digest differs.
    pub fn is_same(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty() && self.graph.is_empty()
    }

    /// Whole-graph digests differ although no node or edge was found to.
    pub fn is_unlocalized(&self) -> bool {
        !self.graph.is_empty() && self.nodes.is_empty() && self.edges.is_empty()
    }
}

/// Hash a graph under bound keys, the policy the corpus's "identity" records use.
pub fn hash_graph(level: &str, graph: &Graph, dimensions: &[Dimension]) -> Result<DigestResult> {
    let policy = HashPolicy::new(level, Keys::Bound)?;
    let request = DigestRequest::new(graph.graph_key.clone(), policy, dimensions.iter().copied())?;
    Ok(digest_graph(&request, graph)?)
}

/// Compare two graphs of one recipe over `dimensions`, which both hashes cover.
///
/// The nodes are paired on `dimensions` and structure, with equal keys first.
/// The bound-key hashes give the whole-graph digests and the cycle groups.
pub fn compare(
    level: &str,
    left: &Graph,
    left_hashes: &DigestResult,
    right: &Graph,
    right_hashes: &DigestResult,
    dimensions: &[Dimension],
) -> Result<Comparison> {
    let cycles = |hashes: &DigestResult| -> BTreeMap<NodeKey, usize> {
        let mut sizes = BTreeMap::new();
        for component in hashes.hashes.components.iter().filter(|c| c.members.len() > 1) {
            for member in &component.members {
                sizes.insert(member.clone(), component.members.len());
            }
        }
        sizes
    };
    let (left_cycles, right_cycles) = (cycles(left_hashes), cycles(right_hashes));

    // Pairing reads structure for node kinds whatever is compared.
    let mut options = AlignOptions::new(level, dimensions.iter().copied().chain([Dimension::Structure]));
    options.keys = KeyUse::Anchor;
    let (l, r) = (Arc::new(left.clone()), Arc::new(right.clone()));
    let (l, r) = (matcher::prepare(l, &options)?, matcher::prepare(r, &options)?);
    let alignment = matcher::align(&l, &r)?;
    let compared: BTreeSet<Dimension> = dimensions.iter().copied().collect();
    let differences = matcher::classify(&l, &r, &alignment, &compared);
    // What lies below a node, one dimension at a time: the pairing is the same.
    let below: Vec<(Dimension, matcher::Differences)> =
        dimensions.iter().map(|&d| (d, matcher::classify(&l, &r, &alignment, &BTreeSet::from([d])))).collect();

    let lone = |node: &NodeKey, change: NodeChange, cycles: &BTreeMap<NodeKey, usize>| NodeEntry {
        node: node.clone(),
        change,
        cycle: cycles.get(node).copied().unwrap_or(0),
        partner: None,
        matched_by: None,
    };
    let mut nodes = Vec::new();
    for (x, change) in differences.left.iter().enumerate() {
        let key = l.key(matcher::NodeId(x as u32));
        let matcher::NodeChange::Matched(y, how, diff) = change else {
            nodes.push(lone(key, NodeChange::OnlyLeft, &left_cycles));
            continue;
        };
        let other = r.key(*y);
        let facts = diff.own.clone();
        // Something below the node, in each compared dimension on its own.
        let reached: BTreeSet<Dimension> = if facts.is_empty() && !diff.links {
            below
                .iter()
                .filter(|(_, d)| matches!(&d.left[x], matcher::NodeChange::Matched(_, _, p) if p.below))
                .map(|(dimension, _)| *dimension)
                .collect()
        } else {
            BTreeSet::new()
        };
        let key_differs = key != other;
        if facts.is_empty() && !diff.links && reached.is_empty() && diff.moved.is_none() && !key_differs {
            continue;
        }
        nodes.push(NodeEntry {
            node: key.clone(),
            change: NodeChange::Changed { facts, links: diff.links, reached, moved: diff.moved },
            cycle: left_cycles.get(key).copied().unwrap_or(0).max(right_cycles.get(other).copied().unwrap_or(0)),
            partner: key_differs.then(|| other.clone()),
            matched_by: Some(*how),
        });
    }
    for (y, change) in differences.right.iter().enumerate() {
        if *change == matcher::NodeChange::OnlyRight {
            nodes.push(lone(r.key(matcher::NodeId(y as u32)), NodeChange::OnlyRight, &right_cycles));
        }
    }
    nodes.sort_by(|a, b| a.node.cmp(&b.node));

    let mut edges: Vec<EdgeEntry> = differences
        .edges
        .iter()
        .map(|edge| EdgeEntry {
            edge: format!(
                "{} -{} ({})-> {}",
                l.key(edge.source).canonical_key(),
                edge.label,
                edge.role.as_str(),
                l.key(edge.target).canonical_key()
            ),
            left: edge.left as usize,
            right: edge.right as usize,
        })
        .collect();
    edges.sort_by(|a, b| a.edge.cmp(&b.edge));

    let graph = dimensions
        .iter()
        .copied()
        .filter(|d| left_hashes.hashes.graph.get(*d) != right_hashes.hashes.graph.get(*d))
        .collect();
    Ok(Comparison { nodes, edges, graph, gave_up_gaps: alignment.gave_up_gaps })
}

/// Hash both graphs and compare them. The hashes are not checked against a
/// corpus here; [`build`] does that.
pub fn compare_graphs(level: &str, left: &Graph, right: &Graph, dimensions: &[Dimension]) -> Result<Comparison> {
    let (l, r) = (hash_graph(level, left, dimensions)?, hash_graph(level, right, dimensions)?);
    compare(level, left, &l, right, &r, dimensions)
}

fn names(dimensions: &BTreeSet<Dimension>) -> String {
    dimensions.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
}

/// The result of comparing two selections, ready to print.
pub struct Outcome {
    pub table: Table,
    pub compared: usize,
    pub identical: usize,
    /// The sum of [`Comparison::gave_up_gaps`] over the compared units.
    pub gave_up_gaps: u32,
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

/// Recompute a stored unit's hashes and check them against its stored digests.
fn recompute(level: &str, graph: &GraphRow, row: &DigestRow) -> Result<(DigestResult, Vec<Dimension>)> {
    let dimensions: Vec<Dimension> = row.digests.keys().copied().collect();
    let result = hash_graph(level, &graph.graph, &dimensions)
        .with_context(|| format!("hashing the stored graph `{}`", graph.name))?;
    for (dimension, stored) in &row.digests {
        if result.hashes.graph.get(*dimension) != Some(stored) {
            bail!(
                "the digest recomputed for `{}` at {} differs from the stored one; the unit was admitted by \
                 another engine version or policy, so admit it again",
                graph.name,
                dimension.as_str()
            );
        }
    }
    Ok((result, dimensions))
}

/// Compare the units two selections pick, as `diff` picks them. With
/// `readable`, the separator inside a node key prints as a space; the exact
/// key is kept otherwise.
pub fn build(
    corpus: &Corpus,
    unit: &str,
    left: &str,
    right: &str,
    name: Option<&str>,
    facet: Option<&str>,
    readable: bool,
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
    let shown = |key: String| if readable { key.replace('\u{1f}', " ") } else { key };
    let levels: BTreeSet<&str> = left_rows.iter().chain(&right_rows).map(|row| row.level.as_str()).collect();

    let mut table = Table::new(&["name", "node", "change", "dimensions", "cycle", "partner", "matched by"]);
    let (mut compared, mut identical, mut gave_up_gaps) = (0, 0, 0);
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
            let row = |node: &str, change: &str, dims: &str, cycle: &str, partner: &str, matched_by: &str| {
                vec![
                    unit_name.clone(),
                    node.into(),
                    change.into(),
                    dims.into(),
                    cycle.into(),
                    partner.into(),
                    matched_by.into(),
                ]
            };
            let ((graph_a, row_a), (graph_b, row_b)) = match (a.get(unit_name), b.get(unit_name)) {
                (Some(x), Some(y)) => (x, y),
                (Some(_), None) => {
                    table.row(row("-", "unit only in A", "", "", "", ""));
                    continue;
                }
                (None, Some(_)) => {
                    table.row(row("-", "unit only in B", "", "", "", ""));
                    continue;
                }
                (None, None) => unreachable!("name came from one of the maps"),
            };
            let (hashes_a, dims_a) = recompute(level, graph_a, row_a)?;
            let (hashes_b, dims_b) = recompute(level, graph_b, row_b)?;
            let shared: Vec<Dimension> = dims_a.iter().copied().filter(|d| dims_b.contains(d)).collect();
            let dimensions: Vec<Dimension> = match &facet_dimensions {
                Some(wanted) => {
                    let (on_a, on_b) = (dimensions_for_row(row_a, wanted)?, dimensions_for_row(row_b, wanted)?);
                    on_a.intersection(&on_b).copied().collect()
                }
                None => shared,
            };
            let comparison = compare(level, &graph_a.graph, &hashes_a, &graph_b.graph, &hashes_b, &dimensions)
                .with_context(|| format!("comparing the nodes of `{unit_name}`"))?;
            compared += 1;
            gave_up_gaps += comparison.gave_up_gaps;
            if comparison.is_same() {
                identical += 1;
                continue;
            }
            for entry in &comparison.nodes {
                let cycle = if entry.cycle > 0 { entry.cycle.to_string() } else { String::new() };
                let (change, dims) = match &entry.change {
                    NodeChange::OnlyLeft => ("node only in A".to_string(), String::new()),
                    NodeChange::OnlyRight => ("node only in B".to_string(), String::new()),
                    NodeChange::Changed { facts, links, reached, moved } => {
                        let mut parts = Vec::new();
                        if !facts.is_empty() {
                            parts.push("own facts");
                        }
                        if *links {
                            parts.push("own links");
                        }
                        if !reached.is_empty() {
                            parts.push("reached content");
                        }
                        match moved {
                            Some(Move::Reparented) => parts.push("reparented"),
                            Some(Move::Reordered) => parts.push("reordered"),
                            None => {}
                        }
                        if parts.is_empty() {
                            parts.push("key differs");
                        }
                        let listed = if facts.is_empty() { reached } else { facts };
                        (parts.join(" and "), names(listed))
                    }
                };
                let partner = entry.partner.as_ref().map(|key| shown(key.canonical_key())).unwrap_or_default();
                let matched_by = match entry.matched_by {
                    Some(how) if entry.partner.is_some() => matched_by_text(how),
                    _ => "",
                };
                table.row(row(&shown(entry.node.canonical_key()), &change, &dims, &cycle, &partner, matched_by));
            }
            for edge in &comparison.edges {
                let change = match (edge.left, edge.right) {
                    (_, 0) => "edge only in A".to_string(),
                    (0, _) => "edge only in B".to_string(),
                    (l, r) => format!("edge count {l} in A, {r} in B"),
                };
                table.row(row(&shown(edge.edge.clone()), &change, "", "", "", ""));
            }
            if comparison.is_unlocalized() {
                table.row(row(
                    "-",
                    "whole-graph digest differs; no node or edge difference found",
                    &names(&comparison.graph),
                    "",
                    "",
                    "",
                ));
            }
        }
    }
    Ok(Outcome { table, compared, identical, gave_up_gaps })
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
    let outcome = build(corpus, unit, left, right, name, facet, !json)?;
    if json {
        println!("{}", outcome.table.to_json());
        return Ok(());
    }
    let units = |n: usize| if n == 1 { "1 unit".to_string() } else { format!("{n} units") };
    if outcome.table.is_empty() {
        println!("no differences in {} compared", units(outcome.compared));
    } else {
        outcome.table.print();
        println!(
            "\n{} compared, {} identical (bound keys; nodes with equal keys paired first, the rest by content)",
            units(outcome.compared),
            outcome.identical
        );
    }
    if outcome.gave_up_gaps > 0 {
        println!(
            "{} stretches of repeated siblings were too long to pair exactly; some of their nodes may be listed as \
             only in A or only in B although they have a counterpart",
            outcome.gave_up_gaps
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use riff_catalog_core::{EdgeRole, EntityKey, GraphKey};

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

    fn compare_all(left: &Graph, right: &Graph) -> Comparison {
        compare_graphs("t/1", left, right, &DIMS).unwrap()
    }

    fn change_of<'a>(comparison: &'a Comparison, local: &str) -> Option<&'a NodeChange> {
        let wanted = key(local);
        comparison.nodes.iter().find(|entry| entry.node == wanted).map(|entry| &entry.change)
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
        assert_eq!(
            change_of(&comparison, "op1"),
            Some(&NodeChange::Changed {
                facts: set(&[Dimension::Structure]),
                links: false,
                reached: set(&[]),
                moved: None
            })
        );
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed {
                facts: set(&[]),
                links: false,
                reached: set(&[Dimension::Structure]),
                moved: None
            }),
            "the root's own facts and links are the same; the names dimension did not change below it"
        );
        assert_eq!(change_of(&comparison, "op0"), None, "an untouched sibling is not reported");
        assert_eq!(comparison.nodes.len(), 2);
        assert!(comparison.edges.is_empty());
        assert_eq!(comparison.graph, set(&[Dimension::Structure]));
    }

    #[test]
    fn a_compared_dimension_restricts_what_is_reported() {
        let (left, right) = (body(&["add", "mul"]), body(&["add", "sub"]));
        let names_only = compare_graphs("t/1", &left, &right, &[Dimension::Names]).unwrap();
        assert!(names_only.is_same(), "the change is in structure only: {names_only:?}");
    }

    fn moved_only(moved: Move) -> NodeChange {
        NodeChange::Changed { facts: set(&[]), links: false, reached: set(&[]), moved: Some(moved) }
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
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]), moved: None })
        );
        assert_eq!(change_of(&comparison, "op1"), Some(&moved_only(Move::Reordered)));
        assert_eq!(change_of(&comparison, "op0"), None, "the other leaf keeps its place in the longest ordered run");
        assert_eq!(comparison.nodes.len(), 2, "{comparison:?}");
    }

    #[test]
    fn an_insertion_between_siblings_is_not_a_move() {
        let left = body(&["add", "mul"]);
        let right = body_keyed(&[("op0", "add"), ("new", "sub"), ("op1", "mul")]);
        let comparison = compare_all(&left, &right);
        assert_eq!(change_of(&comparison, "new"), Some(&NodeChange::OnlyRight));
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]), moved: None })
        );
        assert_eq!(change_of(&comparison, "op1"), None, "its index shifted, its place among its siblings did not");
        assert_eq!(comparison.nodes.len(), 2, "{comparison:?}");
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
        assert_eq!(change_of(&comparison, "a"), Some(&moved_only(Move::Reparented)));
        let links = NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]), moved: None };
        assert_eq!(change_of(&comparison, "k1"), Some(&links));
        assert_eq!(change_of(&comparison, "k2"), Some(&links));
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: false, reached: set(&DIMS), moved: None }),
            "a link below changes what the root reaches in every dimension"
        );
        assert_eq!(comparison.nodes.len(), 4, "{comparison:?}");
    }

    #[test]
    fn nodes_with_other_keys_are_paired_by_content_and_name_their_partner() {
        let left = body(&["add", "mul"]);
        let right = body_keyed(&[("x0", "add"), ("x1", "mul")]);
        let comparison = compare_all(&left, &right);
        assert!(comparison.nodes.iter().all(|entry| entry.change != NodeChange::OnlyLeft));
        assert_eq!(comparison.nodes.len(), 2, "the root is the same and the ops differ in key only: {comparison:?}");
        for (local, partner) in [("op0", "x0"), ("op1", "x1")] {
            let entry = comparison.nodes.iter().find(|entry| entry.node == key(local)).expect("listed");
            assert_eq!(entry.partner, Some(key(partner)));
            assert_eq!(entry.matched_by, Some(MatchedBy::InsideIdentical));
            assert_eq!(
                entry.change,
                NodeChange::Changed { facts: set(&[]), links: false, reached: set(&[]), moved: None }
            );
        }
        assert!(!comparison.graph.is_empty(), "bound-key digests see the keys");
    }

    #[test]
    fn a_node_whose_key_and_content_both_changed_is_paired_by_position() {
        let left = body(&["add", "mul", "sub"]);
        let right = body_keyed(&[("op0", "add"), ("y", "div"), ("op2", "sub")]);
        let comparison = compare_all(&left, &right);
        let entry = comparison.nodes.iter().find(|entry| entry.node == key("op1")).expect("listed");
        assert_eq!(entry.partner, Some(key("y")));
        assert_eq!(entry.matched_by, Some(MatchedBy::Sequence));
        assert_eq!(
            entry.change,
            NodeChange::Changed { facts: set(&[Dimension::Structure]), links: false, reached: set(&[]), moved: None }
        );
        let one_sided = |entry: &NodeEntry| matches!(entry.change, NodeChange::OnlyLeft | NodeChange::OnlyRight);
        assert!(!comparison.nodes.iter().any(one_sided));
    }

    #[test]
    fn added_and_removed_nodes_are_reported_with_their_parent() {
        let comparison = compare_all(&body(&["add", "mul"]), &body(&["add", "mul", "sub"]));
        assert_eq!(change_of(&comparison, "op2"), Some(&NodeChange::OnlyRight));
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]), moved: None })
        );
        let reverse = compare_all(&body(&["add", "mul", "sub"]), &body(&["add", "mul"]));
        assert_eq!(change_of(&reverse, "op2"), Some(&NodeChange::OnlyLeft));
    }

    #[test]
    fn edges_outside_the_recursive_fold_are_compared_as_counts() {
        let left = body(&["add", "mul"]);
        let mut right = body(&["add", "mul"]);
        right.add_edge(&key("op0"), "uses", &key("op1"), EdgeRole::Data).unwrap();

        let comparison = compare_all(&left, &right);
        assert!(comparison.nodes.is_empty(), "no per-node digest sees a data edge: {comparison:?}");
        assert_eq!(comparison.edges.len(), 1);
        assert_eq!((comparison.edges[0].left, comparison.edges[0].right), (0, 1));
        assert!(comparison.edges[0].edge.contains("(data)"));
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
        let a = comparison.nodes.iter().find(|e| e.node == key("a")).unwrap();
        let b = comparison.nodes.iter().find(|e| e.node == key("b")).unwrap();
        assert_eq!(
            a.change,
            NodeChange::Changed { facts: set(&[Dimension::Structure]), links: false, reached: set(&[]), moved: None }
        );
        assert_eq!(
            b.change,
            NodeChange::Changed { facts: set(&[]), links: false, reached: set(&[Dimension::Structure]), moved: None },
            "b's own facts are unchanged; its group's digest is not"
        );
        assert_eq!((a.cycle, b.cycle), (2, 2));
    }

    #[test]
    fn equal_cyclic_graphs_have_no_differences() {
        assert!(compare_all(&pair("x"), &pair("x")).is_same());
    }
}
