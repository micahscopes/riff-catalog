//! The smallest use of the library: are `x + 1` and `y + 1` the same?
//!
//! Run with `cargo run -p riff-catalog-core --example hello`.

use riff_catalog_core::{
    CatalogError, Dimension, EntityKey, Facet, Graph, GraphKey, HashPolicy, Keys, NodeKey,
    graph_address,
};

/// The graph of `<variable> + 1`: a sum with two children.
fn plus_one(variable: &str) -> Result<Graph, CatalogError> {
    let owner = EntityKey::new("demo.expr", variable, "expr")?;
    let key = |part: &str| NodeKey::derived(owner.clone(), part);
    let (sum, lhs, rhs) = (key("sum")?, key("lhs")?, key("rhs")?);

    let mut graph = Graph::new(GraphKey::new(owner.clone(), "expr")?);
    graph.add_node(sum.clone(), "demo.add")?;
    graph.add_node(lhs.clone(), "demo.variable")?;
    graph.add_node(rhs.clone(), "demo.number")?;
    // Each fact is filed under a dimension, so a comparison can leave it out.
    graph.add_field(&lhs, Dimension::Names, "name", variable)?;
    graph.add_field(&rhs, Dimension::Constants, "value", 1u64)?;
    graph.add_child(&sum, "lhs", 0, &lhs)?;
    graph.add_child(&sum, "rhs", 0, &rhs)?;
    Ok(graph)
}

fn main() -> Result<(), CatalogError> {
    // Free keys: only content is compared, not the keys given to the nodes.
    let policy = HashPolicy::new("demo/1", Keys::Free)?;
    let everything = Facet::full(policy.policy_id());
    let names_ignored = Facet::names_blind(policy.policy_id());

    let (x, y) = (plus_one("x")?, plus_one("y")?);
    let same = |facet| Ok::<_, CatalogError>(graph_address(&policy, &x, facet)? == graph_address(&policy, &y, facet)?);

    println!("x + 1 and y + 1, everything compared: {}", if same(&everything)? { "same" } else { "different" });
    println!("x + 1 and y + 1, names ignored:       {}", if same(&names_ignored)? { "same" } else { "different" });
    Ok(())
}
