//! Six arithmetic expressions, hashed and grouped.
//!
//! Run with `cargo run -p riff-catalog-core --example expressions`.
//!
//! Each expression becomes a graph. Every fact in the graph is filed under a
//! "dimension": operators under `structure`, variable names under `names`,
//! numbers under `constants`. A graph's address at a "facet" (a chosen set of
//! dimensions) is equal for two graphs exactly when they agree on those
//! dimensions, so one set of hashes answers three different questions.

use riff_catalog_core::{
    CatalogError, Digest, DigestRequest, Dimension, EntityKey, Facet, Graph, GraphKey, HashPolicy,
    Keys, NodeKey, RecipeDecl, check_recipe, digest_graph, facet_address,
};

/// The recipe's declaration: which node kinds and fields a graph may have.
const DECLARATION: &str = include_str!("../../../examples/outside-producer/calc-1.json");

/// A binary operation, a variable or a number.
enum Expr {
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Var(&'static str),
    Num(u64),
}
use Expr::{Num, Var};

fn bin(op: &'static str, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Bin(op, Box::new(lhs), Box::new(rhs))
}

/// Add `expr` to `graph` as a node keyed by `path`, and return the key.
fn add(graph: &mut Graph, owner: &str, path: &str, expr: &Expr) -> Result<NodeKey, CatalogError> {
    let key = NodeKey::entity(EntityKey::new("calc.node", owner, path)?);
    match expr {
        Expr::Bin(op, lhs, rhs) => {
            graph.add_node(key.clone(), "calc.bin")?;
            graph.add_field(&key, Dimension::Structure, "op", *op)?;
            for (label, operand) in [("lhs", lhs), ("rhs", rhs)] {
                let child = add(graph, owner, &format!("{path}/{label}"), operand)?;
                graph.add_child(&key, label, 0, &child)?;
            }
        }
        Var(name) => {
            graph.add_node(key.clone(), "calc.var")?;
            graph.add_field(&key, Dimension::Names, "name", *name)?;
        }
        Num(value) => {
            graph.add_node(key.clone(), "calc.num")?;
            graph.add_field(&key, Dimension::Constants, "value", *value)?;
        }
    }
    Ok(key)
}

fn main() {
    let declaration = RecipeDecl::from_json(DECLARATION).expect("a valid declaration");
    // Free keys: node keys never enter a digest, so only content is compared.
    let policy = HashPolicy::new("calc/1", Keys::Free).unwrap();
    let id = policy.policy_id();

    // The three questions, each a facet: which dimensions are compared.
    let facets = [
        ("identical", Facet::full(id)),
        ("identical once variable names are ignored", Facet::names_blind(id)),
        ("same structure", Facet::structure_only(id)),
    ];

    let expressions = [
        ("left.area", bin("*", Var("width"), Var("height"))),
        ("left.scale", bin("*", bin("+", Var("x"), Num(1)), Var("factor"))),
        ("left.offset", bin("+", Var("base"), Num(32))),
        ("right.area", bin("*", Var("width"), Var("height"))),
        ("right.scale", bin("*", bin("+", Var("input"), Num(1)), Var("k"))),
        ("right.offset", bin("+", Var("base"), Num(64))),
    ];

    // addresses[f] lists (expression name, address at facet f).
    let mut addresses: Vec<Vec<(&str, Digest)>> = vec![Vec::new(); facets.len()];
    for (name, expr) in &expressions {
        let owner = EntityKey::new("calc.expr", *name, "expr").unwrap();
        let mut graph = Graph::new(GraphKey::new(owner, "expr").unwrap());
        add(&mut graph, name, "root", expr).unwrap();

        // Every graph must fit the declaration the recipe publishes.
        check_recipe(&declaration, &graph).expect("the graph fits calc/1");

        let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy.clone());
        let hashes = digest_graph(&request, &graph).unwrap().hashes;
        for (list, (_, facet)) in addresses.iter_mut().zip(&facets) {
            let address = facet_address(&policy, &graph, &hashes, facet).unwrap();
            list.push((name, address.address_digest()));
        }
    }

    // Print each set of two or more expressions that share an address.
    for ((title, _), list) in facets.iter().zip(&addresses) {
        println!("{title}:");
        for (i, (_, digest)) in list.iter().enumerate() {
            if list[..i].iter().any(|(_, earlier)| earlier == digest) {
                continue; // already printed with its first member
            }
            let same: Vec<_> = list.iter().filter(|(_, d)| d == digest).map(|(n, _)| *n).collect();
            if same.len() > 1 {
                println!("  {}", same.join(", "));
            }
        }
    }
}
