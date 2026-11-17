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
