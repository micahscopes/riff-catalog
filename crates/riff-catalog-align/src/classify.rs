//! What differs between two paired graphs. Reads the pairing and the stored
//! facts; hashes nothing and never recurses.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use riff_catalog_core::{Dimension, EdgeRole, Node, NodeKey, Value};

use crate::lcs::lcs;
use crate::prepare::{Child, NONE, Prepared, is_set};
use crate::{Alignment, Differences, EdgeDiff, Move, NodeChange, NodeDiff, PairDiff, Summary};

/// Report what differs between the paired nodes of two graphs, looking only at
/// the `compared` dimensions. The pairing does not depend on `compared`, so one
/// [`Alignment`] serves any number of choices.
///
/// - `own`: the compared dimensions in which the nodes' facts differ; the kind
///   counts as a structure fact.
/// - `links`: a node's children, taken through the pairing, differ: a child has
///   no partner, or the partners are not the other node's children under the
///   same labels, in the same order for a sequence. Dependency targets count
///   the same way.
/// - `moved`: the node is not under the partner of its parent with the same
///   label ([`Move::Reparented`]), or it is but is outside the longest run of
///   siblings that kept their order ([`Move::Reordered`]). A shifted index alone
///   is not a move, and unordered groups never reorder.
/// - `below`: nothing in the node or its links differs, but something in what it
///   reaches does; the dimensions of `compared` in which it does, each judged on
///   its own. A cycle is judged as a whole.
///
/// Edges that are neither children, dependencies nor provenance are compared as
/// counts between paired ends; edges at an unpaired node belong to its insertion
/// or deletion.
///
/// Nodes are named by key, so the result does not depend on how the graphs were
/// numbered. Two entries with one key, a left node and an unrelated right node,
/// are listed left first.
pub fn classify(
    l: &Prepared,
    r: &Prepared,
    a: &Alignment,
    compared: &BTreeSet<Dimension>,
) -> Differences {
    debug_assert_eq!((a.left.len(), a.right.len()), (l.len(), r.len()));
    let n = l.len();
    let partner = |x: usize| a.left[x].map(|(partner, _)| partner.0);

    let (left_nodes, right_nodes) = (l.node_refs(), r.node_refs());
    let own: Vec<BTreeSet<Dimension>> = (0..n)
        .map(|x| match partner(x) {
            Some(y) => own_dimensions(left_nodes[x], right_nodes[y as usize], compared),
            None => BTreeSet::new(),
        })
        .collect();
    let links: Vec<bool> = (0..n)
        .map(|x| match partner(x) {
            Some(y) => links_differ(l, r, a, x as u32, y),
            None => false,
        })
        .collect();
    let moved = moves(l, r, a);

    // In one dimension, a component is the same when each member is paired
    // without an own or link difference and everything it reaches is the same.
    // Edges go to lower indices.
    let mut below: Vec<BTreeSet<Dimension>> = vec![BTreeSet::new(); n];
    for &dimension in compared {
        let mut same = vec![false; l.components.len()];
        for (index, members) in l.components.iter().enumerate() {
            same[index] = members.iter().all(|&m| {
                partner(m as usize).is_some()
                    && !own[m as usize].contains(&dimension)
                    && !links[m as usize]
            }) && l.comp_out[index]
                .iter()
                .all(|&target| same[target as usize]);
        }
        for x in 0..n {
            if partner(x).is_some()
                && own[x].is_empty()
                && !links[x]
                && !same[l.comp_of[x] as usize]
            {
                below[x].insert(dimension);
            }
        }
    }

    let diff = |x: usize| PairDiff {
        moved: moved[x],
        own: own[x].clone(),
        links: links[x],
        below: below[x].clone(),
    };
    let cycle = |p: &Prepared, x: u32| match p.components[p.comp_of[x as usize] as usize].len() {
        1 => 0,
        size => size as u32,
    };
    let mut nodes: Vec<NodeDiff> = Vec::with_capacity(n.max(r.len()));
    for x in 0..n {
        let key: NodeKey = l.keys[x].clone();
        nodes.push(match a.left[x] {
            Some((y, how)) => NodeDiff {
                node: key,
                change: NodeChange::Matched {
                    partner: r.keys[y.0 as usize].clone(),
                    by: how,
                    diff: diff(x),
                },
                cycle: cycle(l, x as u32).max(cycle(r, y.0)),
            },
            None => NodeDiff {
                node: key,
                change: NodeChange::OnlyLeft,
                cycle: cycle(l, x as u32),
            },
        });
    }
    for y in 0..r.len() {
        if a.right[y].is_none() {
            nodes.push(NodeDiff {
                node: r.keys[y].clone(),
                change: NodeChange::OnlyRight,
                cycle: cycle(r, y as u32),
            });
        }
    }
    // Stable, so that a left node comes before an unrelated right node of its key.
    nodes.sort_by(|a, b| a.node.cmp(&b.node));

    let edges = edge_diffs(l, r, a);
    let mut summary = Summary {
        edges: edges.len() as u32,
        gave_up_gaps: a.gave_up_gaps,
        ..Summary::default()
    };
    for x in 0..n {
        if partner(x).is_some() {
            summary.moved += moved[x].is_some() as u32;
            summary.own += !own[x].is_empty() as u32;
            summary.links += links[x] as u32;
            summary.below += !below[x].is_empty() as u32;
        } else {
            summary.only_left += 1;
            summary.only_left_blocks +=
                is_block_head(&l.span_parent, x, |p| a.left[p].is_none()) as u32;
        }
    }
    for y in 0..r.len() {
        if a.right[y].is_none() {
            summary.only_right += 1;
            summary.only_right_blocks +=
                is_block_head(&r.span_parent, y, |p| a.right[p].is_none()) as u32;
        }
    }
    Differences {
        nodes,
        edges,
        summary,
    }
}

/// Whether an unpaired node is the top of a maximal unpaired subtree: nothing
/// above it in the walk is unpaired.
fn is_block_head(span_parent: &[u32], node: usize, unpaired: impl Fn(usize) -> bool) -> bool {
    match span_parent[node] {
        NONE => true,
        parent => !unpaired(parent as usize),
    }
}

fn facts(node: &Node, dimension: Dimension) -> Vec<(&str, &Value)> {
    let mut facts: Vec<(&str, &Value)> = node
        .fields
        .iter()
        .filter(|field| field.dimension == dimension)
        .map(|field| (field.name.as_str(), &field.value))
        .collect();
    facts.sort_unstable();
    facts
}

fn own_dimensions(x: &Node, y: &Node, compared: &BTreeSet<Dimension>) -> BTreeSet<Dimension> {
    compared
        .iter()
        .copied()
        .filter(|&dimension| {
            (dimension == Dimension::Structure && x.kind != y.kind)
                || facts(x, dimension) != facts(y, dimension)
        })
        .collect()
}

/// Whether two paired nodes differ in their children or dependency targets,
/// taken through the pairing.
fn links_differ(l: &Prepared, r: &Prepared, a: &Alignment, x: u32, y: u32) -> bool {
    let lgs: Vec<&[Child]> = l.groups(x).collect();
    let rgs: Vec<&[Child]> = r.groups(y).collect();
    let (mut i, mut j) = (0, 0);
    while i < lgs.len() && j < rgs.len() {
        match lgs[i][0].label.cmp(&rgs[j][0].label) {
            Ordering::Less | Ordering::Greater => return true,
            Ordering::Equal => {
                let (gl, gr) = (lgs[i], rgs[j]);
                if gl.len() != gr.len() {
                    return true;
                }
                let mut partners: Vec<u32> = Vec::with_capacity(gl.len());
                for child in gl {
                    match a.left[child.id as usize] {
                        Some((partner, _)) => partners.push(partner.0),
                        None => return true,
                    }
                }
                if gr.iter().any(|child| a.right[child.id as usize].is_none()) {
                    return true;
                }
                if is_set(gl, gr) {
                    partners.sort_unstable();
                    let mut ids: Vec<u32> = gr.iter().map(|child| child.id).collect();
                    ids.sort_unstable();
                    if partners != ids {
                        return true;
                    }
                } else if partners
                    .iter()
                    .zip(gr)
                    .any(|(&partner, child)| partner != child.id)
                {
                    return true;
                }
                i += 1;
                j += 1;
            }
        }
    }
    if i < lgs.len() || j < rgs.len() {
        return true;
    }

    let (ld, rd) = (&l.deps[x as usize], &r.deps[y as usize]);
    if ld.len() != rd.len() {
        return true;
    }
    let mut mapped: Vec<(&str, u32)> = Vec::with_capacity(ld.len());
    for dep in ld {
        match a.left[dep.target as usize] {
            Some((partner, _)) => mapped.push((&dep.label, partner.0)),
            None => return true,
        }
    }
    mapped.sort_unstable();
    let mut native: Vec<(&str, u32)> = rd.iter().map(|dep| (&*dep.label, dep.target)).collect();
    native.sort_unstable();
    mapped != native
}

/// How each paired left node moved, if it did.
fn moves(l: &Prepared, r: &Prepared, a: &Alignment) -> Vec<Option<Move>> {
    let n = l.len();
    // Per left node: in how many corresponding groups it stayed, and in how many
    // of those it is inside the longest run that kept its order.
    let mut stayed = vec![0u32; n];
    let mut in_order = vec![0u32; n];
    for p in 0..n as u32 {
        let Some((q, _)) = a.left[p as usize] else {
            continue;
        };
        let q = q.0;
        let lgs: Vec<&[Child]> = l.groups(p).collect();
        let rgs: Vec<&[Child]> = r.groups(q).collect();
        let (mut i, mut j) = (0, 0);
        while i < lgs.len() && j < rgs.len() {
            match lgs[i][0].label.cmp(&rgs[j][0].label) {
                Ordering::Less => i += 1,
                Ordering::Greater => j += 1,
                Ordering::Equal => {
                    let (gl, gr) = (lgs[i], rgs[j]);
                    let label = &gl[0].label;
                    let kept: Vec<u32> = gl
                        .iter()
                        .map(|child| child.id)
                        .filter(|&c| match a.left[c as usize] {
                            Some((m, _)) => r.parents[m.0 as usize]
                                .iter()
                                .any(|e| e.parent == q && e.label == *label),
                            None => false,
                        })
                        .collect();
                    for &c in &kept {
                        stayed[c as usize] += 1;
                    }
                    if is_set(gl, gr) {
                        for &c in &kept {
                            in_order[c as usize] += 1;
                        }
                    } else {
                        let lt: Vec<u32> = kept
                            .iter()
                            .filter_map(|&c| a.left[c as usize].map(|(m, _)| m.0))
                            .collect();
                        let rt: Vec<u32> = gr
                            .iter()
                            .map(|child| child.id)
                            .filter(|&d| match a.right[d as usize] {
                                Some(c) => l.parents[c.0 as usize]
                                    .iter()
                                    .any(|e| e.parent == p && e.label == *label),
                                None => false,
                            })
                            .collect();
                        if lt == rt {
                            for &c in &kept {
                                in_order[c as usize] += 1;
                            }
                        } else {
                            // Every token is a distinct node id, unique on each side, so
                            // the subsequence never runs out of anchors.
                            for (k, _) in lcs(&lt, &rt).pairs {
                                in_order[kept[k] as usize] += 1;
                            }
                        }
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
    }
    (0..n)
        .map(|x| {
            let (y, _) = a.left[x]?;
            if stayed[x] == 0 {
                // Two roots have not moved.
                (!(l.parents[x].is_empty() && r.parents[y.0 as usize].is_empty()))
                    .then_some(Move::Reparented)
            } else if in_order[x] == 0 {
                Some(Move::Reordered)
            } else {
                None
            }
        })
        .collect()
}

/// Edges outside the recursive fold, counted by (source, target, role, label)
/// between paired ends, named by the left graph's keys.
fn edge_diffs(l: &Prepared, r: &Prepared, a: &Alignment) -> Vec<EdgeDiff> {
    // (source, target, role, label, from the right graph)
    let mut entries: Vec<(u32, u32, EdgeRole, &str, bool)> = Vec::new();
    for edge in &l.loose {
        if let (Some(_), Some(_)) = (a.left[edge.source as usize], a.left[edge.target as usize]) {
            entries.push((edge.source, edge.target, edge.role, &edge.label, false));
        }
    }
    for edge in &r.loose {
        if let (Some(source), Some(target)) =
            (a.right[edge.source as usize], a.right[edge.target as usize])
        {
            entries.push((source.0, target.0, edge.role, &edge.label, true));
        }
    }
    entries.sort_unstable();
    let mut out = Vec::new();
    let mut start = 0;
    while start < entries.len() {
        fn key<'a>(e: &(u32, u32, EdgeRole, &'a str, bool)) -> (u32, u32, EdgeRole, &'a str) {
            (e.0, e.1, e.2, e.3)
        }
        let mut end = start;
        while end < entries.len() && key(&entries[end]) == key(&entries[start]) {
            end += 1;
        }
        let from_right = entries[start..end].iter().filter(|e| e.4).count() as u32;
        let from_left = (end - start) as u32 - from_right;
        if from_left != from_right {
            let (source, target, role, label, _) = entries[start];
            out.push(EdgeDiff {
                source: l.keys[source as usize].clone(),
                target: l.keys[target as usize].clone(),
                role,
                label: label.to_string(),
                left: from_left,
                right: from_right,
            });
        }
        start = end;
    }
    out.sort_by(|a, b| {
        (&a.source, &a.target, a.role, &a.label).cmp(&(&b.source, &b.target, b.role, &b.label))
    });
    out
}
