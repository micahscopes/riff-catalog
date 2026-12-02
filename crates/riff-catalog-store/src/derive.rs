//! Derive: read stored units of one recipe and store, beside them, units of a
//! recipe derived from it.
//!
//! The one rule, `dependency-structure/1`, copies each graph and gives chosen
//! edge roles the Dependency role. A node's digest in the copy then covers
//! everything it reaches through those edges as well as through its children,
//! cycles included, which the input's digests do not: they leave call,
//! reference and data edges out of the per-node fold.
//!
//! A derived unit is a snapshot of one run. Adding the input's world again does
//! not update it; `derive` again replaces it, and `derive --check` says which
//! derived units no longer match their inputs.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use riff_catalog_core::{Acyclic, Edge, EdgeDecl, EdgeRole, Graph, Name, NodeKey, RecipeDecl};
use serde_json::json;

use crate::admission::admit_unit;
use crate::corpus::{Corpus, GraphRow, Record, file_safe};

/// The name of the one derivation.
pub const DEPENDENCY_STRUCTURE: &str = "dependency-structure/1";

pub struct DeriveArgs {
    pub rule: String,
    pub selector: String,
    /// The recipe of the units to derive from.
    pub level: String,
    /// Edge roles to treat as dependencies.
    pub roles: Vec<String>,
    pub unit: Option<String>,
    pub name: Option<String>,
    /// Change nothing; report whether the derived units match their inputs.
    pub check: bool,
}

/// The recipe of the units derived from units of `input`. It names the input,
/// so that the declaration, which is made from the input's, is the same
/// whichever roles a run promotes and never clashes with another input's.
pub fn output_recipe(input: &str) -> String {
    format!("{DEPENDENCY_STRUCTURE}({input})")
}

/// Whether an edge of this role can become a dependency. A Dependency edge
/// already is one; an Origin edge says where a node came from, not what it
/// needs.
fn promotable(role: EdgeRole) -> bool {
    !matches!(role, EdgeRole::Dependency | EdgeRole::Origin)
}

fn parse_role(text: &str) -> Result<EdgeRole> {
    let role: EdgeRole = serde_json::from_value(serde_json::Value::String(text.to_string()))
        .map_err(|_| anyhow::anyhow!("`{text}` is not an edge role"))?;
    if !promotable(role) {
        bail!("edges with role `{text}` cannot become dependencies");
    }
    Ok(role)
}

/// The declaration of the derived recipe: the input's, with every edge it
/// allows in a role that can be promoted also allowed as a dependency, and
/// cycles allowed.
pub fn derived_declaration(input: &RecipeDecl) -> Result<RecipeDecl> {
    let mut decl = input.clone();
    decl.recipe = Name::new(output_recipe(input.recipe.as_str()), "recipe")?;
    decl.acyclic = Acyclic::No;
    let mut promoted: Vec<EdgeDecl> = Vec::new();
    for edge in input.edges.iter().filter(|edge| promotable(edge.role)) {
        let dependency = EdgeDecl { role: EdgeRole::Dependency, ..edge.clone() };
        if !input.edges.contains(&dependency) && !promoted.contains(&dependency) {
            promoted.push(dependency);
        }
    }
    decl.edges.extend(promoted);
    Ok(decl)
}

/// A copy of the graph in which every edge with one of `roles` is a Dependency
/// edge. A promoted edge that repeats a Dependency edge between the same nodes
/// under the same label is dropped, so that one reason for a dependency is not
/// counted twice. Edges that were Dependency edges already are all kept.
pub fn promote(graph: &Graph, roles: &BTreeSet<EdgeRole>) -> Graph {
    let triple = |edge: &Edge| (edge.source.clone(), edge.label.as_str().to_string(), edge.target.clone());
    let mut seen: BTreeSet<(NodeKey, String, NodeKey)> =
        graph.edges.iter().filter(|edge| edge.role == EdgeRole::Dependency).map(triple).collect();
    let mut out = graph.clone();
    out.edges = Vec::with_capacity(graph.edges.len());
    for edge in &graph.edges {
        if !roles.contains(&edge.role) {
            out.edges.push(edge.clone());
        } else if seen.insert(triple(edge)) {
            out.edges.push(Edge { role: EdgeRole::Dependency, ..edge.clone() });
        }
    }
    out
}

fn dependency_edges(graph: &Graph) -> usize {
    graph.edges.iter().filter(|edge| edge.role == EdgeRole::Dependency).count()
}

/// What a run of `derive` was asked to do, checked: the roles, and the unit the
/// results are stored under.
struct Plan {
    roles: BTreeSet<EdgeRole>,
    role_names: Vec<&'static str>,
    population: String,
}

fn plan(args: &DeriveArgs) -> Result<Plan> {
    if args.rule != DEPENDENCY_STRUCTURE {
        bail!("unknown derivation `{}`; the one known is {DEPENDENCY_STRUCTURE}", args.rule);
    }
    let roles = args.roles.iter().map(|role| parse_role(role)).collect::<Result<BTreeSet<_>>>()?;
    if roles.is_empty() {
        bail!("name at least one edge role to treat as a dependency");
    }
    // Sorted by name, so that the unit's name does not depend on the order the
    // roles are declared in.
    let mut role_names: Vec<&'static str> = roles.iter().map(|role| role.as_str()).collect();
    role_names.sort_unstable();
    let population = format!("derive:{DEPENDENCY_STRUCTURE}[{}]", role_names.join("+"));
    Ok(Plan { roles, role_names, population })
}

fn no_graphs(args: &DeriveArgs) -> anyhow::Error {
    anyhow::anyhow!(
        "no graph at level `{}` matched `{}`{}{}",
        args.level,
        args.selector,
        args.unit.as_deref().map(|unit| format!(" with unit `{unit}`")).unwrap_or_default(),
        args.name.as_deref().map(|name| format!(" and name `{name}`")).unwrap_or_default(),
    )
}

/// How a derived unit stands against the unit it was derived from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// What `derive` would store now is what is stored.
    Fresh,
    /// The input is no longer what the derived unit was made from.
    Stale,
    /// Nothing is stored for the input.
    NotDerived,
    /// A derived unit is stored, but its input is not.
    InputGone,
}

impl Standing {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
            Self::NotDerived => "not derived",
            Self::InputGone => "input gone",
        }
    }
}

pub struct UnitStanding {
    pub artifact_id: String,
    pub name: String,
    pub standing: Standing,
}

/// Where a graph sits in the corpus, apart from its level and unit.
fn place(row: &GraphRow) -> (String, String, String) {
    (row.artifact_id.clone(), row.name.clone(), row.graph_key.canonical_key())
}

/// Compare each derived unit with what `derive` would store from its input
/// now: the promoted copy of the input's graph against the stored graph. This
/// also finds a derived unit made under an earlier version of the rule. Nothing
/// is hashed and nothing is written.
pub fn standings(corpus: &Corpus, args: &DeriveArgs) -> Result<Vec<UnitStanding>> {
    let Plan { roles, population, .. } = plan(args)?;
    let recipe = output_recipe(&args.level);
    let inputs = corpus.graph_rows(&args.level, &args.selector, args.unit.as_deref(), args.name.as_deref())?;
    let derived = corpus.graph_rows(&recipe, &args.selector, Some(&population), args.name.as_deref())?;
    // A derived unit has lost its input only if the input is missing
    // altogether, not merely left out by `--unit`.
    let present: BTreeSet<_> =
        corpus.graph_rows(&args.level, &args.selector, None, args.name.as_deref())?.iter().map(place).collect();
    if inputs.is_empty() && (derived.is_empty() || !present.is_empty()) {
        return Err(no_graphs(args));
    }
    let stored: BTreeMap<_, _> = derived.iter().map(|row| (place(row), row)).collect();
    let mut out = Vec::new();
    for input in &inputs {
        let standing = match stored.get(&place(input)) {
            None => Standing::NotDerived,
            Some(row) if row.graph == promote(&input.graph, &roles) => Standing::Fresh,
            Some(_) => Standing::Stale,
        };
        out.push(UnitStanding { artifact_id: input.artifact_id.clone(), name: input.name.clone(), standing });
    }
    for row in &derived {
        if !present.contains(&place(row)) {
            out.push(UnitStanding {
                artifact_id: row.artifact_id.clone(),
                name: row.name.clone(),
                standing: Standing::InputGone,
            });
        }
    }
    Ok(out)
}

fn report_standings(corpus: &Corpus, args: &DeriveArgs, json_output: bool) -> Result<()> {
    let standings = standings(corpus, args)?;
    let up_to_date = standings.iter().filter(|unit| unit.standing == Standing::Fresh).count();
    if json_output {
        let rows: Vec<_> = standings
            .iter()
            .map(|unit| json!({"artifact_id": unit.artifact_id, "name": unit.name, "standing": unit.standing.as_str()}))
            .collect();
        println!("{}", serde_json::Value::Array(rows));
    } else {
        println!("check {} over {}", plan(args)?.population, args.level);
        for unit in &standings {
            println!("{} {}: {}", unit.artifact_id, unit.name, unit.standing.as_str());
        }
        println!("{up_to_date} of {} derived units are up to date", standings.len());
    }
    if up_to_date < standings.len() {
        bail!("{} of {} derived units are not up to date", standings.len() - up_to_date, standings.len());
    }
    Ok(())
}

pub fn run(corpus: &mut Corpus, args: &DeriveArgs, json_output: bool) -> Result<()> {
    if args.check {
        return report_standings(corpus, args, json_output);
    }
    let Plan { roles, role_names, population } = plan(args)?;

    let input = corpus.declarations().require(&args.level)?.clone();
    let declaration = derived_declaration(&input)?;
    let recipe = declaration.recipe.as_str().to_string();

    let rows = corpus.graph_rows(&args.level, &args.selector, args.unit.as_deref(), args.name.as_deref())?;
    if rows.is_empty() {
        return Err(no_graphs(args));
    }
    corpus.declare(declaration)?;

    // Nothing is written unless every unit passes its declaration.
    let mut written: Vec<(String, Vec<Record>)> = Vec::new();
    let mut reports = Vec::new();
    for row in &rows {
        let graph = promote(&row.graph, &roles);
        let mut records = Vec::new();
        let addresses = admit_unit(
            corpus.declarations(),
            &mut records,
            &row.artifact_id,
            row.graph_key.owner.owner(),
            &recipe,
            &population,
            &row.name,
            row.status,
            &graph,
        )
        .with_context(|| format!("deriving {}:{}", row.unit, row.name))?;
        let stem = format!(
            "derive-{}",
            file_safe(&format!("{}|{population}|{}|{}", row.artifact_id, row.name, row.graph_key.canonical_key()))
        );
        written.push((stem, records));
        reports.push(json!({
            "rule": DEPENDENCY_STRUCTURE,
            "roles": role_names,
            "input_level": args.level,
            "output_level": recipe,
            "output_unit": population,
            "artifact_id": row.artifact_id,
            "name": row.name,
            "nodes": graph.nodes.len(),
            "dependency_edges_before": dependency_edges(&row.graph),
            "dependency_edges_after": dependency_edges(&graph),
            "identity_address": addresses["identity"].to_hex(),
            "shape_address": addresses["shape"].to_hex(),
        }));
    }
    for (stem, records) in &written {
        corpus.replace(stem, records)?;
    }

    if json_output {
        println!("{}", serde_json::Value::Array(reports));
    } else {
        println!("derive {DEPENDENCY_STRUCTURE} over {} -> {recipe}", args.level);
        println!("unit {population}");
        for report in &reports {
            println!(
                "{} {}: {} nodes, dependency edges {} -> {}",
                report["artifact_id"].as_str().unwrap_or_default(),
                report["name"].as_str().unwrap_or_default(),
                report["nodes"],
                report["dependency_edges_before"],
                report["dependency_edges_after"],
            );
        }
        println!("derived {} units", reports.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use riff_catalog_core::{EntityKey, GraphKey, check_recipe};

    use super::*;

    fn key(local: &str) -> NodeKey {
        NodeKey::entity(EntityKey::new("t.node", "o", local).unwrap())
    }

    /// Nodes a and b with the given edges, each (source, label, target, role).
    fn graph(edges: &[(&str, &str, &str, EdgeRole)]) -> Graph {
        let mut graph = Graph::new(GraphKey::new(EntityKey::new("t.graph", "o", "g").unwrap(), "g").unwrap());
        for local in ["a", "b"] {
            graph.add_node(key(local), "t.n").unwrap();
        }
        for &(source, label, target, role) in edges {
            graph.add_edge(&key(source), label, &key(target), role).unwrap();
        }
        graph
    }

    fn roles_of(graph: &Graph) -> Vec<(&str, EdgeRole)> {
        graph.edges.iter().map(|edge| (edge.label.as_str(), edge.role)).collect()
    }

    #[test]
    fn promotion_changes_the_chosen_roles_and_nothing_else() {
        let before = graph(&[
            ("a", "calls", "b", EdgeRole::Call),
            ("a", "reads", "b", EdgeRole::Data),
            ("a", "from", "b", EdgeRole::Origin),
        ]);
        let after = promote(&before, &BTreeSet::from([EdgeRole::Call]));
        assert_eq!(
            roles_of(&after),
            [("calls", EdgeRole::Dependency), ("reads", EdgeRole::Data), ("from", EdgeRole::Origin)]
        );
        assert_eq!(after.nodes, before.nodes);
        assert_eq!(after.children, before.children);
        assert_eq!(promote(&before, &BTreeSet::from([EdgeRole::Control])), before, "no edge has that role");
    }

    #[test]
    fn a_promoted_edge_that_repeats_a_dependency_is_dropped_and_original_repeats_are_kept() {
        let before = graph(&[
            ("a", "x", "b", EdgeRole::Call),
            ("a", "x", "b", EdgeRole::Reference),
            ("a", "x", "b", EdgeRole::Dependency),
            ("a", "y", "b", EdgeRole::Dependency),
            ("a", "y", "b", EdgeRole::Dependency),
            ("a", "z", "b", EdgeRole::Call),
            ("a", "z", "b", EdgeRole::Reference),
        ]);
        let after = promote(&before, &BTreeSet::from([EdgeRole::Call, EdgeRole::Reference]));
        assert_eq!(
            roles_of(&after),
            [
                ("x", EdgeRole::Dependency),
                ("y", EdgeRole::Dependency),
                ("y", EdgeRole::Dependency),
                ("z", EdgeRole::Dependency)
            ]
        );
    }

    #[test]
    fn the_derived_declaration_allows_the_promoted_edges_and_cycles() {
        let mut input = RecipeDecl::infer("t/1", [graph(&[("a", "calls", "b", EdgeRole::Call)])].iter()).unwrap();
        // A recipe may promise that its dependencies form no cycle.
        input.acyclic = Acyclic::ChildrenAndDependency;
        let decl = derived_declaration(&input).unwrap();
        decl.validate().unwrap();
        assert_eq!(decl.recipe.as_str(), "dependency-structure/1(t/1)");
        assert_eq!(decl.acyclic, Acyclic::No);
        assert!(input.edges.iter().all(|edge| decl.edges.contains(edge)), "everything the input allows stays");
        assert!(decl.edges.iter().any(|edge| edge.role == EdgeRole::Dependency && edge.label.matches("calls")));

        // Two functions that call each other: fine for the input, a cycle once
        // the calls are dependencies.
        let cyclic = graph(&[("a", "calls", "b", EdgeRole::Call), ("b", "calls", "a", EdgeRole::Call)]);
        check_recipe(&input, &cyclic).unwrap();
        let promoted = promote(&cyclic, &BTreeSet::from([EdgeRole::Call]));
        check_recipe(&decl, &promoted).unwrap();
        let mut strict = decl.clone();
        strict.acyclic = input.acyclic;
        assert!(check_recipe(&strict, &promoted).is_err(), "the cycle is what the relaxed promise is for");
    }
}
