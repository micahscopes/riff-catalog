//! `derive` over a corpus on disk: units admitted into two worlds, derived
//! with call edges as dependencies, stored, and compared node by node.

use std::collections::BTreeSet;
use std::path::PathBuf;

use riff_catalog_core::{Dimension, EdgeRole, EntityKey, Graph, GraphKey, Name, NodeKey, RecipeDecl, Status, Unit};
use riff_catalog_store::admit_units;
use riff_catalog_store::corpus::Corpus;
use riff_catalog_store::derive::{DeriveArgs, Standing, output_recipe, run};
use riff_catalog_store::node_diff::build;

const RECIPE: &str = "toy-prog/1";
const POPULATION: &str = "toy-prog";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("riffcat-derive-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn corpus(&self) -> Corpus {
        let mut corpus = Corpus::open(&self.0.join("corpus")).unwrap();
        corpus.declare(declaration()).unwrap();
        corpus
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A program named `name` of three functions, a, b and c, with constants
/// `values`. Function a calls b, b calls c, and a refers to c. Node keys do
/// not name the world, so the same program in two worlds pairs node by node.
fn program(name: &str, values: [u64; 3]) -> Graph {
    let key = |local: &str| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(GraphKey::new(EntityKey::new("toy.prog", "program", name).unwrap(), "prog").unwrap());
    let root = key("prog");
    graph.add_node(root.clone(), "toy.prog").unwrap();
    for (index, (local, value)) in ["a", "b", "c"].into_iter().zip(values).enumerate() {
        graph.add_node(key(local), "toy.fn").unwrap();
        graph.add_field(&key(local), Dimension::Names, "name", local).unwrap();
        graph.add_field(&key(local), Dimension::Constants, "value", value).unwrap();
        graph.add_child(&root, "fn", index as u32, &key(local)).unwrap();
    }
    graph.add_edge(&key("a"), "calls", &key("b"), EdgeRole::Call).unwrap();
    graph.add_edge(&key("b"), "calls", &key("c"), EdgeRole::Call).unwrap();
    graph.add_edge(&key("a"), "uses", &key("c"), EdgeRole::Reference).unwrap();
    graph
}

fn unit(name: &str, values: [u64; 3]) -> Unit {
    unit_in(POPULATION, name, values)
}

fn unit_in(population: &str, name: &str, values: [u64; 3]) -> Unit {
    Unit {
        recipe: Name::new(RECIPE, "recipe").unwrap(),
        population: Name::new(population, "population").unwrap(),
        name: name.to_string(),
        status: Status::Final,
        graph: program(name, values),
    }
}

fn declaration() -> RecipeDecl {
    RecipeDecl::infer(RECIPE, [program("sample", [0, 0, 0])].iter()).unwrap()
}

/// The same program in two worlds, differing in the constant of function c.
fn two_worlds(corpus: &Corpus) {
    admit_units(corpus, "left", "batch", &[unit("p", [1, 1, 1])]).unwrap();
    admit_units(corpus, "right", "batch", &[unit("p", [1, 1, 2])]).unwrap();
}

fn derive(corpus: &mut Corpus, roles: &[&str]) -> anyhow::Result<()> {
    let args = DeriveArgs {
        rule: "dependency-structure/1".to_string(),
        selector: "batch".to_string(),
        level: RECIPE.to_string(),
        roles: roles.iter().map(|role| role.to_string()).collect(),
        unit: None,
        name: None,
        check: false,
    };
    run(corpus, &args, false)
}

/// The population the derivation stores its units under.
fn derived(roles: &str) -> String {
    format!("derive:dependency-structure/1[{roles}]")
}

/// The changed nodes between the two worlds, as (function, change).
fn changed(corpus: &Corpus, unit: &str) -> BTreeSet<(String, String)> {
    let outcome = build(corpus, unit, "left", "right", None, None, false).unwrap();
    outcome
        .table
        .to_json()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let node = row["node"].as_str().unwrap();
            (node.rsplit('\u{1f}').next().unwrap().to_string(), row["change"].as_str().unwrap().to_string())
        })
        .collect()
}

fn pair(node: &str, change: &str) -> (String, String) {
    (node.to_string(), change.to_string())
}

#[test]
fn a_caller_is_reported_changed_only_in_the_derived_comparison() {
    let scratch = Scratch::new("callers");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);

    // Call edges stay out of a node's digest, so only c and the root above it
    // (which holds c as a child) differ between the worlds.
    assert_eq!(changed(&corpus, POPULATION), BTreeSet::from([pair("c", "own facts"), pair("prog", "reached content")]));

    // With calls as dependencies, b (which calls c) and a (which calls b) differ
    // as well, for what they reach.
    derive(&mut corpus, &["call"]).unwrap();
    assert_eq!(
        changed(&corpus, &derived("call")),
        BTreeSet::from([
            pair("c", "own facts"),
            pair("b", "reached content"),
            pair("a", "reached content"),
            pair("prog", "reached content"),
        ])
    );
}

#[test]
fn derived_units_are_stored_beside_their_inputs_and_replaced_on_a_second_run() {
    let scratch = Scratch::new("stored");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);

    derive(&mut corpus, &["call"]).unwrap();
    let recipe = output_recipe(RECIPE);
    let rows = corpus.graph_rows(&recipe, "batch", None, None).unwrap();
    assert_eq!(rows.len(), 2, "one derived unit per world");
    assert!(rows.iter().all(|row| row.unit == derived("call")));
    let dependencies = |row: &riff_catalog_store::corpus::GraphRow| {
        row.graph.edges.iter().filter(|edge| edge.role == EdgeRole::Dependency).count()
    };
    assert!(rows.iter().all(|row| dependencies(row) == 2), "the two call edges became dependencies");
    assert_eq!(corpus.graph_rows(RECIPE, "batch", None, None).unwrap().len(), 2, "the inputs are untouched");

    // Deriving again replaces the units; it does not add a second copy.
    let files = |corpus: &Corpus| std::fs::read_dir(&corpus.dir).unwrap().count();
    let before = files(&corpus);
    derive(&mut corpus, &["call"]).unwrap();
    assert_eq!(files(&corpus), before);
    assert_eq!(corpus.graph_rows(&recipe, "batch", None, None).unwrap().len(), 2);

    // A corpus opened again holds the generated declaration, so the derived
    // units can be read and compared without deriving again.
    let reopened = Corpus::open(&scratch.0.join("corpus")).unwrap();
    assert!(reopened.declarations().get(&recipe).is_some());
    assert_eq!(changed(&reopened, &derived("call")).len(), 4);
}

#[test]
fn different_role_choices_are_different_units_that_live_together() {
    let scratch = Scratch::new("roles");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);

    derive(&mut corpus, &["call"]).unwrap();
    derive(&mut corpus, &["call", "reference"]).unwrap();
    let recipe = output_recipe(RECIPE);
    let units: BTreeSet<String> =
        corpus.graph_rows(&recipe, "batch", None, None).unwrap().into_iter().map(|row| row.unit).collect();
    assert_eq!(units, BTreeSet::from([derived("call"), derived("call+reference")]));

    // The reference from a to c is one more dependency of a, so the two
    // derived units have different digests for the same function.
    let rows = corpus.graph_rows(&recipe, "batch", None, None).unwrap();
    let count = |unit: &str| {
        rows.iter()
            .find(|row| row.unit == unit)
            .unwrap()
            .graph
            .edges
            .iter()
            .filter(|e| e.role == EdgeRole::Dependency)
            .count()
    };
    assert_eq!((count(&derived("call")), count(&derived("call+reference"))), (2, 3));
}

#[test]
fn a_derivation_that_cannot_be_carried_out_is_refused_and_writes_nothing() {
    let scratch = Scratch::new("refused");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);
    let files = |corpus: &Corpus| std::fs::read_dir(&corpus.dir).unwrap().count();
    let before = files(&corpus);

    let message = |result: anyhow::Result<()>| result.expect_err("refused").to_string();
    assert!(message(derive(&mut corpus, &["origin"])).contains("cannot become dependencies"));
    assert!(message(derive(&mut corpus, &["dependency"])).contains("cannot become dependencies"));
    assert!(message(derive(&mut corpus, &["calls"])).contains("is not an edge role"));
    assert!(message(derive(&mut corpus, &[])).contains("at least one edge role"));

    let mut args = DeriveArgs {
        rule: "closure/1".to_string(),
        selector: "batch".to_string(),
        level: RECIPE.to_string(),
        roles: vec!["call".to_string()],
        unit: None,
        name: None,
        check: false,
    };
    assert!(message(run(&mut corpus, &args, false)).contains("unknown derivation"));
    args.rule = "dependency-structure/1".to_string();
    args.level = "no-such-recipe/1".to_string();
    assert!(message(run(&mut corpus, &args, false)).contains("no declaration for recipe"));
    args.level = RECIPE.to_string();
    args.selector = "nowhere".to_string();
    assert!(message(run(&mut corpus, &args, false)).contains("matched `nowhere`"));

    assert_eq!(files(&corpus), before, "no refused run wrote anything");
}

fn standings(corpus: &Corpus, roles: &[&str]) -> Vec<(String, Standing)> {
    let args = DeriveArgs {
        rule: "dependency-structure/1".to_string(),
        selector: "batch".to_string(),
        level: RECIPE.to_string(),
        roles: roles.iter().map(|role| role.to_string()).collect(),
        unit: None,
        name: None,
        check: true,
    };
    let mut out: Vec<_> = riff_catalog_store::derive::standings(corpus, &args)
        .unwrap()
        .into_iter()
        .map(|unit| (unit.artifact_id.split(':').next().unwrap().to_string(), unit.standing))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn left_and_right(left: Standing, right: Standing) -> Vec<(String, Standing)> {
    vec![("left".to_string(), left), ("right".to_string(), right)]
}

#[test]
fn a_check_finds_the_derived_units_that_no_longer_match_their_inputs() {
    let scratch = Scratch::new("check");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);

    // Nothing derived yet.
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::NotDerived, Standing::NotDerived));

    derive(&mut corpus, &["call"]).unwrap();
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::Fresh, Standing::Fresh));
    // Another choice of roles is another unit, and it has not been derived.
    assert_eq!(standings(&corpus, &["call", "reference"]), left_and_right(Standing::NotDerived, Standing::NotDerived));

    // The right world is added again with a different constant: only its
    // derived unit is out of date.
    admit_units(&corpus, "right", "batch", &[unit("p", [1, 1, 3])]).unwrap();
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::Fresh, Standing::Stale));

    // A check changes nothing, and fails while a unit is out of date.
    let files = |corpus: &Corpus| std::fs::read_dir(&corpus.dir).unwrap().count();
    let before = files(&corpus);
    let args = DeriveArgs {
        rule: "dependency-structure/1".to_string(),
        selector: "batch".to_string(),
        level: RECIPE.to_string(),
        roles: vec!["call".to_string()],
        unit: None,
        name: None,
        check: true,
    };
    let error = run(&mut corpus, &args, false).expect_err("one unit is stale");
    assert!(error.to_string().contains("1 of 2 derived units are not up to date"), "{error}");
    assert_eq!(files(&corpus), before);
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::Fresh, Standing::Stale), "still stale");

    // Deriving again brings it up to date, and then the check passes.
    derive(&mut corpus, &["call"]).unwrap();
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::Fresh, Standing::Fresh));
    run(&mut corpus, &args, false).unwrap();
}

#[test]
fn a_derived_unit_whose_input_was_removed_is_reported() {
    let scratch = Scratch::new("gone");
    let mut corpus = scratch.corpus();
    two_worlds(&corpus);
    derive(&mut corpus, &["call"]).unwrap();

    // Adding the right world again with no units replaces what it held.
    admit_units(&corpus, "right", "batch", &[]).unwrap();
    assert_eq!(standings(&corpus, &["call"]), left_and_right(Standing::Fresh, Standing::InputGone));
}

#[test]
fn a_unit_filter_limits_a_check_without_turning_the_rest_into_orphans() {
    let scratch = Scratch::new("filter");
    let mut corpus = scratch.corpus();
    admit_units(&corpus, "left", "batch", &[unit("p", [1, 1, 1]), unit_in("toy-other", "q", [1, 1, 1])]).unwrap();
    admit_units(&corpus, "right", "batch", &[unit("p", [1, 1, 2])]).unwrap();
    derive(&mut corpus, &["call"]).unwrap();

    let mut args = DeriveArgs {
        rule: "dependency-structure/1".to_string(),
        selector: "batch".to_string(),
        level: RECIPE.to_string(),
        roles: vec!["call".to_string()],
        unit: Some(POPULATION.to_string()),
        name: None,
        check: true,
    };
    // Three units are derived. The filter keeps the two of population toy-prog,
    // and the third is not reported as having lost its input.
    let found = riff_catalog_store::derive::standings(&corpus, &args).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|unit| unit.name == "p" && unit.standing == Standing::Fresh));
    run(&mut corpus, &args, false).unwrap();

    // A filter that matches no input is an error, not a pass.
    args.unit = Some("no-such-population".to_string());
    let error = run(&mut corpus, &args, false).expect_err("nothing matches");
    assert!(error.to_string().contains("matched `batch` with unit `no-such-population`"), "{error}");
}
