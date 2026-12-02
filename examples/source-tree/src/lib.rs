//! One address for a package's sources and its dependencies.
//!
//! A package is a directory with a `package.toml` manifest. Its graph (recipe
//! `source-tree/1`, declared in `source-tree-1.json`) has one node for the
//! package, one for each source file and one for each dependency. A file node
//! holds the file's path and the hash of its normalized content. A dependency
//! node holds the dependency's name and the address of the dependency's own
//! graph, so a change anywhere below a package changes the package's address.
//!
//! Only the manifest's package name, package version and dependency list enter
//! the graph. Comments, key order, whitespace and every other field are ignored.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use riff_catalog_core::{
    Digest, DigestRequest, Dimension, EntityKey, Facet, Graph, GraphKey, HashPolicy, Keys, Node,
    NodeKey, RecipeDecl, Value, check_recipe, digest_graph, facet_address,
};

const MANIFEST: &str = "package.toml";
const RECIPE: &str = "source-tree/1";
const DECLARATION: &str = include_str!("../source-tree-1.json");

/// The rules for what a file's content is, before it is hashed.
///
/// This is the place for a project's own rules: strip trailing whitespace,
/// ignore a generated header, treat some files by their parsed form, and so
/// on. The example only makes `\r\n` and `\n` line endings count as equal.
pub fn normalize(_path: &str, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            continue;
        }
        out.push(byte);
    }
    out
}

/// The graph of the package in `dir`, with its dependencies folded in as
/// addresses. Every graph, a dependency's included, is checked against the
/// recipe's declaration. A dependency cycle is an error.
pub fn package_graph(dir: &Path) -> Result<Graph> {
    build(dir, &mut Vec::new())
}

/// The address of the package: equal for two packages exactly when their name,
/// version, files (path and normalized content) and dependencies agree.
pub fn address(dir: &Path) -> Result<Digest> {
    let graph = package_graph(dir)?;
    graph_address(&graph, Facet::full)
}

/// Like [`address`], but names (the package name, file paths and dependency
/// names) do not count: renaming a file does not change it. A dependency's own
/// full address is part of the dependency's content, so renaming a file inside
/// a dependency does change this address.
pub fn address_ignoring_names(dir: &Path) -> Result<Digest> {
    let graph = package_graph(dir)?;
    graph_address(&graph, Facet::names_blind)
}

/// What differs between two packages, in plain words. Empty when their
/// addresses are equal.
pub fn changed(dir_a: &Path, dir_b: &Path) -> Result<Vec<String>> {
    let a = Summary::of(&package_graph(dir_a)?)?;
    let b = Summary::of(&package_graph(dir_b)?)?;
    let mut out = Vec::new();
    if a.name != b.name {
        out.push(format!("package name changed: {} to {}", a.name, b.name));
    }
    if a.version != b.version {
        out.push(format!("package version changed: {} to {}", a.version, b.version));
    }
    compare("file", &a.files, &b.files, &mut out);
    compare("dependency", &a.dependencies, &b.dependencies, &mut out);
    Ok(out)
}

/// Report what was added, removed or changed between two maps from a name to a
/// content hash.
fn compare(what: &str, a: &BTreeMap<String, Vec<u8>>, b: &BTreeMap<String, Vec<u8>>, out: &mut Vec<String>) {
    for (name, content) in a {
        match b.get(name) {
            None => out.push(format!("{what} removed: {name}")),
            Some(other) if other != content => out.push(format!("{what} changed: {name}")),
            Some(_) => {}
        }
    }
    for name in b.keys().filter(|name| !a.contains_key(*name)) {
        out.push(format!("{what} added: {name}"));
    }
}

fn policy() -> HashPolicy {
    // Free keys: the node keys below never enter an address.
    HashPolicy::new(RECIPE, Keys::Free).expect("a valid recipe name")
}

fn graph_address(graph: &Graph, facet: fn(riff_catalog_core::PolicyId) -> Facet) -> Result<Digest> {
    let policy = policy();
    let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy.clone());
    let hashes = digest_graph(&request, graph)?.hashes;
    let address = facet_address(&policy, graph, &hashes, &facet(policy.policy_id()))?;
    Ok(address.address_digest())
}

/// Build the graph of `dir`; `stack` holds the packages being built, outermost
/// first, to find cycles.
fn build(dir: &Path, stack: &mut Vec<PathBuf>) -> Result<Graph> {
    let dir = dir.canonicalize().with_context(|| format!("cannot open package {}", dir.display()))?;
    if let Some(start) = stack.iter().position(|seen| *seen == dir) {
        let cycle: Vec<_> = stack[start..].iter().chain([&dir]).map(|p| p.display().to_string()).collect();
        bail!("dependency cycle: {}", cycle.join(" -> "));
    }
    stack.push(dir.clone());

    let (name, version, dependencies) = read_manifest(&dir)?;
    let owner = EntityKey::new("tree.package", &name, "package")?;
    let root = NodeKey::entity(owner.clone());
    let mut graph = Graph::new(GraphKey::new(owner.clone(), "package")?);
    graph.add_node(root.clone(), "tree.package")?;
    graph.add_field(&root, Dimension::Names, "name", name.as_str())?;
    graph.add_field(&root, Dimension::Constants, "version", version)?;

    let mut paths = Vec::new();
    list_files(&dir, &dir, &mut paths)?;
    for path in paths {
        let bytes = fs::read(dir.join(&path)).with_context(|| format!("cannot read {path}"))?;
        let hash = blake3::hash(&normalize(&path, &bytes));
        let key = NodeKey::derived(owner.clone(), format!("file:{path}"))?;
        graph.add_node(key.clone(), "tree.file")?;
        graph.add_field(&key, Dimension::Names, "path", path)?;
        graph.add_field(&key, Dimension::Constants, "content", hash.as_bytes().to_vec())?;
        graph.add_child(&root, "file", 0, &key)?;
    }

    for (dependency, relative) in dependencies {
        let target = build(&dir.join(relative), stack)?;
        let address = graph_address(&target, Facet::full)?;
        let key = NodeKey::derived(owner.clone(), format!("dependency:{dependency}"))?;
        graph.add_node(key.clone(), "tree.dependency")?;
        graph.add_field(&key, Dimension::Names, "name", dependency)?;
        graph.add_field(&key, Dimension::Constants, "address", address.as_bytes().to_vec())?;
        graph.add_child(&root, "dependency", 0, &key)?;
    }

    // The graph must fit the declaration the recipe publishes.
    let declaration = RecipeDecl::from_json(DECLARATION).map_err(|e| anyhow!("source-tree-1.json: {e}"))?;
    check_recipe(&declaration, &graph).map_err(|violations| {
        let problems: Vec<_> = violations.iter().map(|v| v.problem.as_str()).collect();
        anyhow!("{} does not fit {RECIPE}: {}", dir.display(), problems.join("; "))
    })?;

    stack.pop();
    Ok(graph)
}

/// The package name, version and dependencies (name and relative path) read
/// from the manifest. Nothing else in the manifest is looked at.
fn read_manifest(dir: &Path) -> Result<(String, String, Vec<(String, String)>)> {
    let file = dir.join(MANIFEST);
    let text = fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
    let manifest: toml::Table = text.parse().with_context(|| format!("cannot parse {}", file.display()))?;
    let text_at = |table: &toml::Table, key: &str, what: &str| -> Result<String> {
        match table.get(key) {
            Some(toml::Value::String(value)) => Ok(value.clone()),
            _ => bail!("{}: {what} must be a string", file.display()),
        }
    };
    let package = manifest
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| anyhow!("{}: missing [package] table", file.display()))?;
    let name = text_at(package, "name", "package.name")?;
    let version = text_at(package, "version", "package.version")?;

    let mut dependencies = Vec::new();
    if let Some(table) = manifest.get("dependencies") {
        let table = table.as_table().ok_or_else(|| anyhow!("{}: [dependencies] must be a table", file.display()))?;
        for (dependency, spec) in table {
            let spec = spec
                .as_table()
                .ok_or_else(|| anyhow!("{}: dependency {dependency} must be written {{ path = \"...\" }}", file.display()))?;
            dependencies.push((dependency.clone(), text_at(spec, "path", &format!("{dependency}.path"))?));
        }
    }
    Ok((name, version, dependencies))
}

/// Collect the source files below `dir` as `/`-separated paths relative to
/// `root`, sorted. Skipped: the manifest at the root, hidden files and
/// directories, and directories named `target`. A symbolic link is an error,
/// since it could point outside the package.
fn list_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_name = entry.file_name();
        let file_name = file_name.to_str().ok_or_else(|| anyhow!("{} is not valid UTF-8", path.display()))?;
        let kind = entry.file_type()?;
        if file_name.starts_with('.') || (kind.is_dir() && file_name == "target") {
            continue;
        }
        if kind.is_symlink() {
            bail!("{} is a symbolic link, which is not supported", path.display());
        }
        if kind.is_dir() {
            list_files(root, &path, out)?;
        } else if path != root.join(MANIFEST) {
            let relative = path.strip_prefix(root)?;
            let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
            out.push(parts.join("/"));
        }
    }
    Ok(())
}

/// The facts of a package graph that `changed` compares.
struct Summary {
    name: String,
    version: String,
    /// File path to content hash.
    files: BTreeMap<String, Vec<u8>>,
    /// Dependency name to the dependency's address.
    dependencies: BTreeMap<String, Vec<u8>>,
}

impl Summary {
    fn of(graph: &Graph) -> Result<Self> {
        let mut summary = Summary {
            name: String::new(),
            version: String::new(),
            files: BTreeMap::new(),
            dependencies: BTreeMap::new(),
        };
        for node in graph.nodes.values() {
            match node.kind.as_str() {
                "tree.package" => {
                    summary.name = text(node, "name")?;
                    summary.version = text(node, "version")?;
                }
                "tree.file" => {
                    summary.files.insert(text(node, "path")?, bytes(node, "content")?);
                }
                _ => {
                    summary.dependencies.insert(text(node, "name")?, bytes(node, "address")?);
                }
            }
        }
        Ok(summary)
    }
}

fn field<'a>(node: &'a Node, name: &str) -> Result<&'a Value> {
    node.fields
        .iter()
        .find(|field| field.name.as_str() == name)
        .map(|field| &field.value)
        .ok_or_else(|| anyhow!("node {} has no field {name}", node.key.canonical_key()))
}

fn text(node: &Node, name: &str) -> Result<String> {
    match field(node, name)? {
        Value::Text(value) => Ok(value.clone()),
        other => bail!("field {name} holds {other:?}, not text"),
    }
}

fn bytes(node: &Node, name: &str) -> Result<Vec<u8>> {
    match field(node, name)? {
        Value::Bytes(value) => Ok(value.clone()),
        other => bail!("field {name} holds {other:?}, not bytes"),
    }
}
