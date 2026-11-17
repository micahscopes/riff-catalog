//! Where colour refinement is exact: a report derived from the final colours
//! and the condensation DAG. Nothing here is hashed, so nothing here can move
//! a digest.
//!
//! Colour refinement (1-WL, see `wl.rs`) never separates graphs that are the
//! same, but it can fail to separate graphs that differ. Inside one component
//! the failure needs two members that refinement cannot tell apart. When every
//! member ends with its own colour at a dimension, the colours name the
//! members, the component digest covers the multiset of colours and the edge
//! records between them, and so two components with equal digests at that
//! dimension are the same component (assuming no BLAKE3 collision). The
//! report therefore calls a component *residual* at a dimension when two of
//! its members share a final colour, and *tainted* when it is residual or
//! reaches, through the edges between components, a residual component.

use std::collections::{BTreeMap, BTreeSet};

use crate::dimension::Dimension;
use crate::hash::ComponentEdge;
use crate::text::Digest;

/// The dimensions at which two members of a component share a final colour.
///
/// `colours` holds the final colour of every member, per computed dimension.
/// A component of one member is never residual.
pub(crate) fn residual_dimensions(
    colours: &BTreeMap<Dimension, BTreeMap<u32, Digest>>,
) -> BTreeSet<Dimension> {
    colours
        .iter()
        .filter(|(_, per_member)| {
            per_member.values().collect::<BTreeSet<_>>().len() < per_member.len()
        })
        .map(|(dimension, _)| *dimension)
        .collect()
}

/// The dimensions at which each component is tainted: residual there, or
/// reaching a component that is tainted there.
///
/// Every edge goes to a lower component index, so one pass in ascending index
/// order sees the taint of everything a component reaches before the
/// component itself.
pub(crate) fn tainted_dimensions(
    residual: &[BTreeSet<Dimension>],
    edges: &[ComponentEdge],
) -> Vec<BTreeSet<Dimension>> {
    let mut reaches: Vec<Vec<u32>> = vec![Vec::new(); residual.len()];
    for edge in edges {
        reaches[edge.from as usize].push(edge.to);
    }
    let mut tainted: Vec<BTreeSet<Dimension>> = Vec::with_capacity(residual.len());
    for (index, own) in residual.iter().enumerate() {
        let mut dimensions = own.clone();
        for &target in &reaches[index] {
            assert!(
                (target as usize) < index,
                "every edge between components goes to a lower index"
            );
            dimensions.extend(tainted[target as usize].iter().copied());
        }
        tainted.push(dimensions);
    }
    tainted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::LinkRole;
    use crate::key::{EntityKey, NodeKey};

    fn digest(byte: u8) -> Digest {
        Digest::from_bytes([byte; 32])
    }

    fn colours(rows: &[(Dimension, &[u8])]) -> BTreeMap<Dimension, BTreeMap<u32, Digest>> {
        rows.iter()
            .map(|(dimension, bytes)| {
                let per_member = bytes
                    .iter()
                    .enumerate()
                    .map(|(member, byte)| (member as u32, digest(*byte)))
                    .collect();
                (*dimension, per_member)
            })
            .collect()
    }

    fn edge(from: u32, to: u32) -> ComponentEdge {
        let key = |name: &str| NodeKey::entity(EntityKey::new("t.node", "o", name).unwrap());
        ComponentEdge {
            role: LinkRole::Child,
            label: "c".to_string(),
            ordinal: 0,
            source: key(&format!("n{from}")),
            target: key(&format!("n{to}")),
            from,
            to,
        }
    }

    fn only(dimension: Dimension) -> BTreeSet<Dimension> {
        BTreeSet::from([dimension])
    }

    #[test]
    fn residual_names_the_dimensions_with_a_shared_colour() {
        // Structure: all three members apart. Names: two share a colour.
        let report = residual_dimensions(&colours(&[
            (Dimension::Structure, &[1, 2, 3]),
            (Dimension::Names, &[1, 1, 3]),
        ]));
        assert_eq!(report, only(Dimension::Names));
    }

    #[test]
    fn a_single_member_and_distinct_colours_are_never_residual() {
        assert!(residual_dimensions(&colours(&[(Dimension::Structure, &[7])])).is_empty());
        assert!(residual_dimensions(&colours(&[(Dimension::Types, &[1, 2, 3, 4])])).is_empty());
        assert!(residual_dimensions(&BTreeMap::new()).is_empty());
    }

    #[test]
    fn taint_reaches_every_component_above_a_residual_one() {
        // 0 is residual at Names; 1 -> 0, 2 -> 1, 3 -> 2; 4 is apart from them.
        let residual = vec![
            only(Dimension::Names),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        ];
        let edges = vec![edge(1, 0), edge(2, 1), edge(3, 2)];
        let tainted = tainted_dimensions(&residual, &edges);
        for (index, dimensions) in tainted.iter().take(4).enumerate() {
            assert_eq!(*dimensions, only(Dimension::Names), "component {index}");
        }
        assert!(tainted[4].is_empty());
    }

    #[test]
    fn taint_does_not_flow_down_and_joins_over_all_edges() {
        // 2 reaches 0 (residual at Names) and 1 (residual at Types); 0 and 1
        // reach nothing, so neither is tainted at the other's dimension.
        let residual = vec![only(Dimension::Names), only(Dimension::Types), BTreeSet::new()];
        let edges = vec![edge(2, 0), edge(2, 1)];
        let tainted = tainted_dimensions(&residual, &edges);
        assert_eq!(tainted[0], only(Dimension::Names));
        assert_eq!(tainted[1], only(Dimension::Types));
        assert_eq!(tainted[2], BTreeSet::from([Dimension::Names, Dimension::Types]));
    }

    #[test]
    fn taint_follows_a_diamond_once_and_ignores_repeated_edges() {
        // 3 -> 1 -> 0, 3 -> 2 -> 0, and a repeated edge 3 -> 1.
        let residual = vec![only(Dimension::Structure), BTreeSet::new(), BTreeSet::new(), BTreeSet::new()];
        let edges = vec![edge(1, 0), edge(2, 0), edge(3, 1), edge(3, 1), edge(3, 2)];
        let tainted = tainted_dimensions(&residual, &edges);
        assert!(tainted.iter().all(|dimensions| *dimensions == only(Dimension::Structure)));
    }

    #[test]
    #[should_panic(expected = "lower index")]
    fn an_edge_to_a_higher_index_is_refused() {
        let residual = vec![BTreeSet::new(), BTreeSet::new()];
        tainted_dimensions(&residual, &[edge(0, 1)]);
    }
}
