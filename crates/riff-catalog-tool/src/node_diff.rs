//! `diff --nodes`: where two units differ, node by node.
//!
//! Units are paired by name. The per-node digests are recomputed from the
//! stored graphs under bound keys (the corpus keeps whole-graph digests only),
//! after checking that the recomputed whole-graph digests equal the stored
//! ones. Nodes are paired by key, so the comparison means something only when
//! the recipe's keys do not depend on the world a unit came from.
//!
//! A node present on both sides is reported when one of these holds:
//!
//! - its own facts differ in a compared dimension (`own facts`);
//! - its outgoing child or dependency links differ (`own links`);
//! - neither, but the digest of everything it reaches differs in a compared
//!   dimension (`reached content`): something below it changed.
//!
//! A node with an own change may also have changed below; the digests cannot
//! say. Edges that are not part of the recursive fold (call, reference, data,
//! control, graph) have no per-node digest, so they are compared as sets.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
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
        /// Whether the node's outgoing child or dependency links differ.
        links: bool,
        /// Dimensions in which only the reached-content digest differs. Empty
        /// when `facts` or `links` already explain the difference.
        reached: BTreeSet<Dimension>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeEntry {
    pub node: NodeKey,
    pub change: NodeChange,
    /// Members of the largest cycle group the node is in on either side
    /// (0 when it is in none). A digest cannot say which member of a group
    /// changed.
    pub cycle: usize,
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
pub fn compare(
    left: &Graph,
    left_hashes: &DigestResult,
    right: &Graph,
    right_hashes: &DigestResult,
    dimensions: &[Dimension],
) -> Comparison {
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
    let (left_links, right_links) = (links(left), links(right));
    let no_links = Vec::new();

    let differing = |a: &riff_catalog_core::DimensionDigests, b: &riff_catalog_core::DimensionDigests| {
        dimensions.iter().copied().filter(|d| a.get(*d) != b.get(*d)).collect::<BTreeSet<_>>()
    };

    let keys: BTreeSet<&NodeKey> = left.nodes.keys().chain(right.nodes.keys()).collect();
    let mut nodes = Vec::new();
    for key in keys {
        let cycle = left_cycles.get(key).copied().unwrap_or(0).max(right_cycles.get(key).copied().unwrap_or(0));
        let change = match (left_hashes.hashes.nodes.get(key), right_hashes.hashes.nodes.get(key)) {
            (Some(_), None) => NodeChange::OnlyLeft,
            (None, Some(_)) => NodeChange::OnlyRight,
            (Some(a), Some(b)) => {
                let facts = differing(&a.local, &b.local);
                let links = left_links.get(key).unwrap_or(&no_links) != right_links.get(key).unwrap_or(&no_links);
                let reached = if facts.is_empty() && !links { differing(&a.tree, &b.tree) } else { BTreeSet::new() };
                if facts.is_empty() && !links && reached.is_empty() {
                    continue;
                }
                NodeChange::Changed { facts, links, reached }
            }
            (None, None) => continue,
        };
        nodes.push(NodeEntry { node: key.clone(), change, cycle });
    }

    let (left_edges, right_edges) = (loose_edges(left), loose_edges(right));
    let edge_names: BTreeSet<&String> = left_edges.keys().chain(right_edges.keys()).collect();
    let edges = edge_names
        .into_iter()
        .filter_map(|edge| {
            let (l, r) = (left_edges.get(edge).copied().unwrap_or(0), right_edges.get(edge).copied().unwrap_or(0));
            (l != r).then(|| EdgeEntry { edge: edge.clone(), left: l, right: r })
        })
        .collect();

    let graph = differing(&left_hashes.hashes.graph, &right_hashes.hashes.graph);
    Comparison { nodes, edges, graph }
}

/// Hash both graphs and compare them. The hashes are not checked against a
/// corpus here; [`build`] does that.
pub fn compare_graphs(level: &str, left: &Graph, right: &Graph, dimensions: &[Dimension]) -> Result<Comparison> {
    let (l, r) = (hash_graph(level, left, dimensions)?, hash_graph(level, right, dimensions)?);
    Ok(compare(left, &l, right, &r, dimensions))
}

/// Each node's outgoing links in the recursive fold: children with their label
/// and ordinal, and dependency edges, as sorted text.
fn links(graph: &Graph) -> BTreeMap<&NodeKey, Vec<String>> {
    let mut out: BTreeMap<&NodeKey, Vec<String>> = BTreeMap::new();
    for child in &graph.children {
        out.entry(&child.parent).or_default().push(format!(
            "child {} {} {}",
            child.label.as_str(),
            child.ordinal,
            child.child.canonical_key()
        ));
    }
    for edge in graph.edges.iter().filter(|edge| edge.role.is_recursive()) {
        out.entry(&edge.source).or_default().push(format!(
            "{} {} {}",
            edge.role.as_str(),
            edge.label.as_str(),
            edge.target.canonical_key()
        ));
    }
    for list in out.values_mut() {
        list.sort();
    }
    out
}

/// Edges that have no per-node digest, counted by source, label, role and
/// target. Origin edges are provenance and never hashed.
fn loose_edges(graph: &Graph) -> BTreeMap<String, usize> {
    use riff_catalog_core::EdgeRole;
    let mut out = BTreeMap::new();
    for edge in graph.edges.iter().filter(|e| !e.role.is_recursive() && e.role != EdgeRole::Origin) {
        *out.entry(format!(
            "{} -{} ({})-> {}",
            edge.source.canonical_key(),
            edge.label.as_str(),
            edge.role.as_str(),
            edge.target.canonical_key()
        ))
        .or_default() += 1;
    }
    out
}

fn names(dimensions: &BTreeSet<Dimension>) -> String {
    dimensions.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
}

/// The result of comparing two selections, ready to print.
pub struct Outcome {
    pub table: Table,
    pub compared: usize,
    pub identical: usize,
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

    let mut table = Table::new(&["name", "node", "change", "dimensions", "cycle"]);
    let (mut compared, mut identical) = (0, 0);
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
            let row = |node: &str, change: &str, dims: &str, cycle: &str| {
                vec![unit_name.clone(), node.into(), change.into(), dims.into(), cycle.into()]
            };
            let ((graph_a, row_a), (graph_b, row_b)) = match (a.get(unit_name), b.get(unit_name)) {
                (Some(x), Some(y)) => (x, y),
                (Some(_), None) => {
                    table.row(row("-", "unit only in A", "", ""));
                    continue;
                }
                (None, Some(_)) => {
                    table.row(row("-", "unit only in B", "", ""));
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
            let comparison = compare(&graph_a.graph, &hashes_a, &graph_b.graph, &hashes_b, &dimensions);
            compared += 1;
            if comparison.is_same() {
                identical += 1;
                continue;
            }
            for entry in &comparison.nodes {
                let cycle = if entry.cycle > 0 { entry.cycle.to_string() } else { String::new() };
                let (change, dims) = match &entry.change {
                    NodeChange::OnlyLeft => ("node only in A".to_string(), String::new()),
                    NodeChange::OnlyRight => ("node only in B".to_string(), String::new()),
                    NodeChange::Changed { facts, links, reached } => {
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
                        let shown = if facts.is_empty() { reached } else { facts };
                        (parts.join(" and "), names(shown))
                    }
                };
                table.row(row(&shown(entry.node.canonical_key()), &change, &dims, &cycle));
            }
            for edge in &comparison.edges {
                let change = match (edge.left, edge.right) {
                    (_, 0) => "edge only in A".to_string(),
                    (0, _) => "edge only in B".to_string(),
                    (l, r) => format!("edge count {l} in A, {r} in B"),
                };
                table.row(row(&shown(edge.edge.clone()), &change, "", ""));
            }
            if comparison.is_unlocalized() {
                table.row(row(
                    "-",
                    "whole-graph digest differs; no node or edge difference found",
                    &names(&comparison.graph),
                    "",
                ));
            }
        }
    }
    Ok(Outcome { table, compared, identical })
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
            "\n{} compared, {} identical (bound keys; nodes paired by key)",
            units(outcome.compared),
            outcome.identical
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

    /// A root with one `body` child per op, in order; each op carries its text
    /// as a structure fact.
    fn body(ops: &[&str]) -> Graph {
        let mut g = graph();
        g.add_node(key("root"), "t.fn").unwrap();
        g.add_field(&key("root"), Dimension::Names, "name", "f").unwrap();
        for (index, op) in ops.iter().enumerate() {
            let node = key(&format!("op{index}"));
            g.add_node(node.clone(), "t.op").unwrap();
            g.add_field(&node, Dimension::Structure, "op", *op).unwrap();
            g.add_child(&key("root"), "body", index as u32, &node).unwrap();
        }
        g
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
            Some(&NodeChange::Changed { facts: set(&[Dimension::Structure]), links: false, reached: set(&[]) })
        );
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: false, reached: set(&[Dimension::Structure]) }),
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

    #[test]
    fn swapped_child_ordinals_change_the_parents_links_and_nothing_else() {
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
            Some(&NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]) })
        );
        assert_eq!(comparison.nodes.len(), 1, "the leaves are unchanged: {comparison:?}");
    }

    #[test]
    fn added_and_removed_nodes_are_reported_with_their_parent() {
        let comparison = compare_all(&body(&["add", "mul"]), &body(&["add", "mul", "sub"]));
        assert_eq!(change_of(&comparison, "op2"), Some(&NodeChange::OnlyRight));
        assert_eq!(
            change_of(&comparison, "root"),
            Some(&NodeChange::Changed { facts: set(&[]), links: true, reached: set(&[]) })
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
            NodeChange::Changed { facts: set(&[Dimension::Structure]), links: false, reached: set(&[]) }
        );
        assert_eq!(
            b.change,
            NodeChange::Changed { facts: set(&[]), links: false, reached: set(&[Dimension::Structure]) },
            "b's own facts are unchanged; its group's digest is not"
        );
        assert_eq!((a.cycle, b.cycle), (2, 2));
    }

    #[test]
    fn equal_cyclic_graphs_have_no_differences() {
        assert!(compare_all(&pair("x"), &pair("x")).is_same());
    }
}
