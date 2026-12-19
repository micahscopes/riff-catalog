//! The generic commands: everything that works on units and a corpus without
//! knowing where the units came from. An application adds them to its own
//! commands with `#[command(flatten)]`; `riffcat-core` has only these.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};
use riff_catalog_claims::{Basis, Domain, DomainKind, PredicateMatch, Scope, Step, Verdict};
use riff_catalog_core::{Digest, RecipeDecl, check_recipe, read_units};

use crate::corpus::Corpus;
use crate::link_cmd::{DEFAULT_PATH_LIMIT, LinkAddArgs, LinkEnd, LinkFilter, PathArgs, SupportArgs, parse_step};
use crate::queries::QueryArgs;
use crate::subject_spec::SubjectArgs;
use crate::{admission, claims_cmd, derive, link_cmd, node_diff, queries, view_cmd};

#[derive(Subcommand)]
pub enum CoreCommand {
    /// Admit units written as JSON lines (one unit per line) into the corpus.
    Add {
        /// Unit files. Each file is one replacement scope: adding it again
        /// replaces what it added before.
        units: Vec<PathBuf>,
        /// Recipe declaration files (JSON) for the units' recipes.
        #[arg(long = "declaration")]
        declarations: Vec<PathBuf>,
        /// The world the units come from, e.g. a compiler and its commit.
        #[arg(long)]
        world: String,
    },
    /// Check unit files against a recipe declaration without admitting them.
    Check {
        units: Vec<PathBuf>,
        #[arg(long = "declaration")]
        declarations: Vec<PathBuf>,
    },
    /// List the recipes this tool has declarations for.
    Recipes,
    /// Print a recipe's declaration, or the narrowest one some units satisfy.
    Declaration {
        #[command(subcommand)]
        action: DeclarationAction,
    },
    /// Materialize a declarative graph view and persist its facet addresses.
    View {
        /// Path to a riffcat-view/1 specification.
        spec: PathBuf,
        /// Substring over artifact id, owner, or graph name.
        selector: String,
        /// Restrict the input graph unit.
        #[arg(long)]
        unit: Option<String>,
        /// Restrict to an exact graph name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Store, beside units of one recipe, units of a recipe derived from it.
    Derive {
        /// The derivation: `dependency-structure/1` copies each graph with the
        /// chosen edge roles made dependencies.
        rule: String,
        /// Substring over artifact id, owner, or graph name.
        selector: String,
        /// The recipe of the units to derive from.
        #[arg(long)]
        level: String,
        /// An edge role to treat as a dependency (repeatable), e.g. `call`.
        #[arg(long = "role", required = true)]
        roles: Vec<String>,
        /// Restrict the input graph unit.
        #[arg(long)]
        unit: Option<String>,
        /// Restrict to an exact graph name.
        #[arg(long)]
        name: Option<String>,
        /// Change nothing; say whether the derived units still match the units they come from, and fail if any does not.
        #[arg(long)]
        check: bool,
    },
    /// Group corpus units into equivalence classes at a facet.
    Bucket {
        #[command(flatten)]
        query: QueryFlags,
        #[arg(long, default_value_t = 2)]
        min_size: usize,
        #[arg(long, default_value_t = 25)]
        top: usize,
    },
    /// Print each stored row's full address digest at a facet, and whether
    /// that address is exact.
    Addresses {
        /// The population to list, e.g. `yul-fn`.
        #[arg(long)]
        unit: String,
        /// identity | shape
        #[arg(long, default_value = "shape")]
        mode: String,
        /// all | names-blind | structure | structure+constants | ...
        #[arg(long, default_value = "all")]
        facet: String,
        /// Only the rows with exactly this unit name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Structural-twin report between two selections.
    Overlap {
        left: String,
        right: String,
        #[command(flatten)]
        query: QueryFlags,
    },
    /// Per-dimension comparison between two selections; with `--nodes`, node
    /// by node.
    Diff {
        left: String,
        right: String,
        #[arg(long)]
        unit: String,
        /// Restrict to one unit name (e.g. a function).
        #[arg(long)]
        name: Option<String>,
        /// Say which nodes differ, moved, were added or were removed. Pairs
        /// nodes with equal keys first and the rest by content.
        #[arg(long)]
        nodes: bool,
        /// With `--nodes`: the dimensions to compare, such as `names-blind`
        /// or `structure+types` (default: every dimension the units have).
        #[arg(long, requires = "nodes")]
        facet: Option<String>,
    },
    /// The corpus root: a canonical, order-independent merkle root over the
    /// corpus's distinct facet addresses, the commitment conditional claims
    /// reference.
    Root {
        /// Restrict to one unit (default: every unit).
        #[arg(long)]
        unit: Option<String>,
        /// Restrict to one mode (default: every mode).
        #[arg(long)]
        mode: Option<String>,
        /// Recompute and compare against a published root (hex); mismatch
        /// fails loudly with exit 1.
        #[arg(long)]
        check: Option<String>,
    },
    /// Witnessed equivalence claims.
    Claim {
        #[command(subcommand)]
        action: ClaimAction,
    },
    /// Witnessed property attestations.
    Attest {
        #[command(subcommand)]
        action: AttestAction,
    },
    /// Directed links between subjects: graph addresses, files and fragments.
    Link {
        #[command(subcommand)]
        action: LinkAction,
    },
    /// What the attestations about one subject say about a property, and which
    /// of them count.
    Support(Box<SupportFlags>),
    /// The chains of links that fit a pattern of relations from one subject, and
    /// how well each is supported. Reads links and infers none.
    Path(Box<PathFlags>),
}

#[derive(Subcommand)]
pub enum DeclarationAction {
    /// Print the declaration of a registered recipe as JSON.
    Print { recipe: String },
    /// Print the narrowest declaration the given units satisfy: a draft to
    /// check by hand, since it cannot know what the producer may also emit.
    Infer {
        recipe: String,
        units: Vec<PathBuf>,
    },
}

#[derive(Args)]
pub struct QueryFlags {
    /// The population to query, e.g. `yul-fn`.
    #[arg(long)]
    pub unit: String,
    /// identity | shape
    #[arg(long, default_value = "shape")]
    pub mode: String,
    /// all | names-blind | structure | structure+constants | ...
    #[arg(long, default_value = "all")]
    pub facet: String,
    /// Apply recorded claims (union-find merge of classes).
    #[arg(long)]
    pub claims: bool,
    /// Accept conditional claims (with --claims) and conditional attestations
    /// (with --require) whose assumptions root matches (hex, repeatable). It
    /// does not turn either on, and is an error with neither. Unlisted roots
    /// never merge and never count.
    #[arg(long)]
    pub assume: Vec<String>,
    /// Only include rows attested with this property (gating).
    #[arg(long)]
    pub require: Option<String>,
    /// With --require: rely only on records under this definition of the
    /// property (the digest, hex), as `attest add --definition` wrote it. A
    /// record under another definition then neither supports nor refutes.
    /// Default: every definition of the name.
    #[arg(long, requires = "require")]
    pub definition: Option<String>,
    /// With --require: count only attestations about these kinds of input set,
    /// comma separated (all, listed, generated). Exactly these: `listed` alone
    /// leaves out attestations about every input. Default: all.
    #[arg(long, value_delimiter = ',', value_parser = parse_domain_kind, requires = "require")]
    pub domains: Vec<DomainKind>,
    /// With --require: count only attestations on these bases, comma
    /// separated (proof, proof_with_evaluation, test, run). Default: every basis.
    #[arg(long, value_delimiter = ',', value_parser = parse_basis, requires = "require")]
    pub basis: Vec<Basis>,
    /// With --require: also count proof-basis attestations about addresses that are not exact.
    #[arg(long, requires = "require")]
    pub allow_inexact_proof: bool,
}

fn parse_basis(text: &str) -> Result<Basis, String> {
    Basis::parse(text).ok_or_else(|| {
        format!("unknown basis `{text}` (expected proof, proof_with_evaluation, test or run)")
    })
}

fn parse_domain_kind(text: &str) -> Result<DomainKind, String> {
    DomainKind::parse(text)
        .ok_or_else(|| format!("unknown domain `{text}` (expected all, listed or generated)"))
}

impl QueryFlags {
    pub fn into_query_args(self) -> QueryArgs {
        QueryArgs {
            unit: self.unit,
            mode: self.mode,
            facet: self.facet,
            use_claims: self.claims,
            assume: self.assume,
            require: self.require,
            definition: self.definition,
            domains: self.domains,
            bases: self.basis,
            allow_inexact_proof: self.allow_inexact_proof,
        }
    }
}

#[derive(Subcommand)]
pub enum ClaimAction {
    Add {
        #[arg(long)]
        left: String,
        #[arg(long)]
        right: String,
        /// Merkle root (hex) of the assumption set this claim is conditional
        /// on (see `root`). Conditional claims merge only under
        /// `--assume <root>`.
        #[arg(long)]
        assumptions: Option<String>,
        #[command(flatten)]
        assert: AssertFlags,
    },
    List,
}

#[derive(Subcommand)]
pub enum AttestAction {
    /// Record that a row's graph address has a property: unconditional, about
    /// every input, and holding.
    Add {
        #[arg(long)]
        subject: String,
        #[arg(long)]
        property: String,
        /// Digest (hex) of the property's definition. A changed definition makes
        /// different records; `--require` matches by name, or by name and
        /// definition with `--definition`.
        #[arg(long)]
        definition: String,
        /// How it was established: proof, proof_with_evaluation, test or run.
        #[arg(long, value_parser = parse_basis)]
        basis: Basis,
        #[command(flatten)]
        assert: Box<AssertFlags>,
    },
    List,
}

/// Where the stored rows behind `row:` and fragment subjects are read from.
/// A subject is written `row:SELECTOR`, `content:ALGORITHM:MEDIA:HEX`,
/// `reached:FACET:HEX` or `scoped:DIMENSION:HEX`; see `docs/claims.md`.
#[derive(Args)]
pub struct SubjectFlags {
    /// The population a `row:` or fragment subject is read from, e.g. `yul-fn`.
    #[arg(long)]
    pub unit: Option<String>,
    /// identity | shape
    #[arg(long, default_value = "shape")]
    pub mode: String,
    /// The facet of a `row:` subject.
    #[arg(long, default_value = "structure")]
    pub facet: String,
    /// Read the hash policy of a fragment's facet from the rows of this recipe
    /// only. Needed when the unit holds rows of more than one.
    #[arg(long)]
    pub recipe: Option<String>,
}

impl SubjectFlags {
    fn into_args(self) -> SubjectArgs {
        SubjectArgs { unit: self.unit, mode: self.mode, facet: self.facet, recipe: self.recipe }
    }
}

#[derive(Subcommand)]
pub enum LinkAction {
    /// Record that the left subject is related to the right one. Prints the link id.
    Add {
        /// A subject, as `row:SELECTOR`, `content:ALGORITHM:MEDIA:HEX`,
        /// `reached:FACET:HEX` or `scoped:DIMENSION:HEX`.
        #[arg(long)]
        left: String,
        /// The right subject, written as `--left` is.
        #[arg(long, required_unless_present = "right_blob", conflicts_with = "right_blob")]
        right: Option<String>,
        /// Store this file in the corpus and use its bytes (a content subject
        /// under blake3, read as `--media`) as the right subject.
        #[arg(long, requires = "media")]
        right_blob: Option<PathBuf>,
        /// The media name of `--right-blob`, e.g. `evm-runtime/1`.
        #[arg(long, requires = "right_blob")]
        media: Option<String>,
        /// The relation's name.
        #[arg(long)]
        relation: String,
        /// Digest (hex) of the relation's definition. A changed definition
        /// makes different links.
        #[arg(long)]
        definition: String,
        /// Root (hex) of the assumption set the link is conditional on.
        #[arg(long)]
        assumptions: Option<String>,
        /// The link covers exactly a listed set of inputs: ROOT:COUNT (root in hex).
        #[arg(long, conflicts_with = "generated")]
        listed: Option<String>,
        /// The link covers inputs drawn by a generator: GENERATOR:SEED:COUNT (generator in hex).
        #[arg(long)]
        generated: Option<String>,
        /// holds | refuted
        #[arg(long, default_value = "holds", value_parser = parse_verdict)]
        verdict: Verdict,
        /// How it was established: proof, proof_with_evaluation, test or run.
        #[arg(long, value_parser = parse_basis)]
        basis: Basis,
        #[arg(long, default_value = "note")]
        witness_kind: String,
        /// Witness payload entries, ordered: key=value (repeatable).
        #[arg(long = "witness")]
        witness: Vec<String>,
        #[arg(long)]
        note: Option<String>,
        #[command(flatten)]
        at: SubjectFlags,
    },
    /// List stored links, in link id order.
    List {
        /// Only links whose left subject is this one (written as `link add --left`).
        #[arg(long)]
        from: Option<String>,
        /// Only links whose right subject is this one.
        #[arg(long)]
        to: Option<String>,
        /// Only links of this relation name.
        #[arg(long)]
        relation: Option<String>,
        /// With --relation: only links under this definition of the relation (hex).
        #[arg(long, requires = "relation")]
        definition: Option<String>,
        #[command(flatten)]
        at: SubjectFlags,
    },
}

#[derive(Args)]
pub struct SupportFlags {
    /// The subject, as `row:SELECTOR`, `content:ALGORITHM:MEDIA:HEX`,
    /// `reached:FACET:HEX` or `scoped:DIMENSION:HEX`.
    #[arg(long)]
    pub subject: String,
    /// The property to ask about.
    #[arg(long)]
    pub require: String,
    /// Rely only on records under this definition of the property (hex).
    #[arg(long)]
    pub definition: Option<String>,
    /// Assumption roots (hex, repeatable) the reader accepts.
    #[arg(long)]
    pub assume: Vec<String>,
    /// Count only attestations about these kinds of input set, comma separated
    /// (all, listed, generated). Exactly these. Default: all.
    #[arg(long, value_delimiter = ',', value_parser = parse_domain_kind)]
    pub domains: Vec<DomainKind>,
    /// Count only attestations on these bases, comma separated. Default: every basis.
    #[arg(long, value_delimiter = ',', value_parser = parse_basis)]
    pub basis: Vec<Basis>,
    /// Also count proof-basis attestations about subjects that are not exact.
    #[arg(long)]
    pub allow_inexact_proof: bool,
    /// The caller's statement that the subject is exact (an address or fragment
    /// it has checked). Without it only a content subject is.
    #[arg(long)]
    pub exact: bool,
    #[command(flatten)]
    pub at: SubjectFlags,
}

/// `path`: follow a pattern of relations over the stored links. A step is
/// written `RELATION[@DEFINITION][:back]` (`:back` goes from a link's right
/// subject to its left one), a subject as `link add --left` is.
#[derive(Args)]
pub struct PathFlags {
    /// The subject to start from, as `row:SELECTOR`, `content:ALGORITHM:MEDIA:HEX`,
    /// `reached:FACET:HEX` or `scoped:DIMENSION:HEX`.
    #[arg(long)]
    pub from: String,
    /// One step of the pattern: `RELATION[@DEFINITION][:back]`. Repeat it for
    /// each step, in order; `@DEFINITION` (64 hex digits) pins one definition of
    /// the relation, and `:back` follows the links from right to left.
    #[arg(long = "step", required = true, value_parser = parse_step)]
    pub steps: Vec<Step>,
    /// Assumption roots (hex, repeatable) the reader accepts.
    #[arg(long)]
    pub assume: Vec<String>,
    /// Count only links about these kinds of input set, comma separated
    /// (all, listed, generated). Exactly these. Default: all.
    #[arg(long, value_delimiter = ',', value_parser = parse_domain_kind)]
    pub domains: Vec<DomainKind>,
    /// Count only links on these bases, comma separated. Default: every basis.
    #[arg(long, value_delimiter = ',', value_parser = parse_basis)]
    pub basis: Vec<Basis>,
    /// Also count proof-basis links whose ends are not both exact.
    #[arg(long)]
    pub allow_inexact_proof: bool,
    /// A subject the caller states to be exact (an address or fragment it has
    /// checked), written as `--from` is; repeatable. A proof-basis link counts
    /// only when both its ends are exact. Content subjects are exact without
    /// being listed.
    #[arg(long = "exact")]
    pub exact: Vec<String>,
    /// The most paths to find. More than this is an error, never a cut list.
    #[arg(long, default_value_t = DEFAULT_PATH_LIMIT)]
    pub limit: usize,
    #[command(flatten)]
    pub at: SubjectFlags,
}

fn parse_verdict(text: &str) -> Result<Verdict, String> {
    Verdict::parse(text).ok_or_else(|| format!("unknown verdict `{text}` (expected holds or refuted)"))
}

fn parse_digest(what: &str, hex: &str) -> Result<Digest> {
    Digest::from_hex(hex)
        .map_err(|_| anyhow::anyhow!("{what} `{hex}` is not a digest: expected 64 lowercase hex digits"))
}

fn parse_count(what: &str, text: &str) -> Result<u64> {
    match text.parse::<u64>() {
        Ok(count) if count > 0 => Ok(count),
        _ => anyhow::bail!("{what} `{text}` is not a count of at least 1"),
    }
}

/// The scope a link is written under, from `--assumptions`, `--listed` and
/// `--generated`; none of them is every input, unconditionally.
fn link_scope(assumptions: Option<&str>, listed: Option<&str>, generated: Option<&str>) -> Result<Scope> {
    let assumptions = assumptions.map(|hex| parse_digest("--assumptions", hex)).transpose()?;
    let domain = match (listed, generated) {
        (Some(listed), _) => {
            let Some((root, count)) = listed.split_once(':') else {
                anyhow::bail!("--listed expects ROOT:COUNT, got `{listed}`");
            };
            Domain::Listed { root: parse_digest("--listed root", root)?, count: parse_count("--listed count", count)? }
        }
        (None, Some(generated)) => {
            let parts: Vec<&str> = generated.split(':').collect();
            let [generator, seed, count] = parts[..] else {
                anyhow::bail!("--generated expects GENERATOR:SEED:COUNT, got `{generated}`");
            };
            Domain::Generated {
                generator: parse_digest("--generated generator", generator)?,
                seed: seed.parse().map_err(|_| anyhow::anyhow!("--generated seed `{seed}` is not a number"))?,
                count: parse_count("--generated count", count)?,
            }
        }
        (None, None) => Domain::All,
    };
    Ok(Scope { assumptions, domain })
}

#[derive(Args)]
pub struct AssertFlags {
    #[arg(long)]
    pub unit: String,
    #[arg(long, default_value = "shape")]
    pub mode: String,
    #[arg(long, default_value = "structure")]
    pub facet: String,
    #[arg(long, default_value = "note")]
    pub witness_kind: String,
    /// Witness payload entries, ordered: key=value (repeatable).
    #[arg(long = "witness")]
    pub witness: Vec<String>,
    #[arg(long)]
    pub note: Option<String>,
}

fn parse_witness(entries: &[String]) -> Result<Vec<(String, String)>> {
    entries
        .iter()
        .map(|entry| match entry.split_once('=') {
            Some((key, value)) => Ok((key.to_string(), value.to_string())),
            None => anyhow::bail!("--witness expects key=value, got `{entry}`"),
        })
        .collect()
}

impl AssertFlags {
    fn into_args(self) -> Result<claims_cmd::AssertArgs> {
        Ok(claims_cmd::AssertArgs {
            unit: self.unit,
            mode: self.mode,
            facet: self.facet,
            witness_kind: self.witness_kind,
            witness: parse_witness(&self.witness)?,
            note: self.note,
        })
    }
}

fn units_of(files: &[PathBuf]) -> Result<Vec<riff_catalog_core::Unit>> {
    let mut units = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(file)?;
        units.extend(read_units(&text).map_err(|error| anyhow::anyhow!("{}: {error}", file.display()))?);
    }
    Ok(units)
}

/// Run one generic command against a corpus. `diff` pairs units by their
/// exact names.
pub fn run(corpus: &mut Corpus, json: bool, command: CoreCommand) -> Result<()> {
    run_with_pairing(corpus, json, &queries::exact_name, command)
}

/// Like [`run`], with `pairing` as the function from a unit name to the key
/// `diff` pairs it by; see [`queries::diff`].
pub fn run_with_pairing(
    corpus: &mut Corpus,
    json: bool,
    pairing: &dyn Fn(&str) -> String,
    command: CoreCommand,
) -> Result<()> {
    match command {
        CoreCommand::Add { units, declarations: files, world } => {
            for file in &files {
                corpus.declare(admission::read_declaration(file)?)?;
            }
            let admitted = admission::admit_files(corpus, &world, &units)?;
            println!("admitted {admitted} units into world {world}");
            Ok(())
        }
        CoreCommand::Check { units, declarations: files } => {
            let mut declarations = corpus.declarations().clone();
            for file in &files {
                declarations.declare(admission::read_declaration(file)?)?;
            }
            let units = units_of(&units)?;
            let mut broken = 0;
            for unit in &units {
                let Some(decl) = declarations.get(unit.recipe.as_str()) else {
                    anyhow::bail!("no declaration for recipe {}", unit.recipe.as_str());
                };
                if let Err(violations) = check_recipe(decl, &unit.graph) {
                    broken += 1;
                    for violation in violations.iter().take(5) {
                        println!(
                            "{}: {}{}",
                            unit.name,
                            violation.at.as_deref().map(|at| format!("{at}: ")).unwrap_or_default(),
                            violation.problem
                        );
                    }
                }
            }
            println!("{} units checked, {broken} break their declaration", units.len());
            if broken > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
        CoreCommand::Recipes => {
            for recipe in corpus.declarations().recipes() {
                println!("{recipe}");
            }
            Ok(())
        }
        CoreCommand::Declaration { action } => match action {
            DeclarationAction::Print { recipe } => {
                let Some(decl) = corpus.declarations().get(&recipe) else {
                    anyhow::bail!("no declaration for recipe {recipe}");
                };
                println!("{}", serde_json::to_string_pretty(decl)?);
                Ok(())
            }
            DeclarationAction::Infer { recipe, units } => {
                let units = units_of(&units)?;
                let graphs = units.iter().filter(|unit| unit.recipe.as_str() == recipe).map(|unit| &unit.graph);
                match RecipeDecl::infer(&recipe, graphs) {
                    Ok(decl) => {
                        println!("{}", serde_json::to_string_pretty(&decl)?);
                        Ok(())
                    }
                    Err(problems) => anyhow::bail!("no single declaration fits:\n{}", problems.join("\n")),
                }
            }
        },
        CoreCommand::View { spec, selector, unit, name } => {
            view_cmd::run(corpus, &view_cmd::ViewArgs { spec, selector, unit, name }, json)
        }
        CoreCommand::Derive { rule, selector, level, roles, unit, name, check } => {
            derive::run(corpus, &derive::DeriveArgs { rule, selector, level, roles, unit, name, check }, json)
        }
        CoreCommand::Bucket { query, min_size, top } => {
            queries::bucket(corpus, &query.into_query_args(), min_size, top, json)
        }
        CoreCommand::Addresses { unit, mode, facet, name } => {
            queries::addresses(corpus, &unit, &mode, &facet, name.as_deref(), json)
        }
        CoreCommand::Overlap { left, right, query } => {
            queries::overlap(corpus, &query.into_query_args(), &left, &right, json)
        }
        CoreCommand::Diff { left, right, unit, name, nodes, facet } => {
            if nodes {
                node_diff::run(corpus, &unit, &left, &right, name.as_deref(), facet.as_deref(), json)
            } else {
                queries::diff(corpus, &unit, &left, &right, name.as_deref(), pairing, json)
            }
        }
        CoreCommand::Root { unit, mode, check } => {
            queries::root(corpus, unit.as_deref(), mode.as_deref(), check.as_deref(), json)
        }
        CoreCommand::Claim { action } => match action {
            ClaimAction::Add { left, right, assumptions, assert } => {
                let assumptions = assumptions.as_deref().map(riff_catalog_core::Digest::from_hex).transpose()?;
                claims_cmd::claim_add(corpus, &assert.into_args()?, &left, &right, assumptions)
            }
            ClaimAction::List => claims_cmd::list(corpus, json),
        },
        CoreCommand::Attest { action } => match action {
            AttestAction::Add { subject, property, definition, basis, assert } => {
                let definition = Digest::from_hex(&definition)?;
                claims_cmd::attest_add(corpus, &assert.into_args()?, &subject, &property, definition, basis)
            }
            AttestAction::List => claims_cmd::list(corpus, json),
        },
        CoreCommand::Link { action } => match action {
            LinkAction::Add {
                left,
                right,
                right_blob,
                media,
                relation,
                definition,
                assumptions,
                listed,
                generated,
                verdict,
                basis,
                witness_kind,
                witness,
                note,
                at,
            } => {
                let right = match (right, right_blob, media) {
                    (_, Some(file), Some(media)) => LinkEnd::Blob { file, media },
                    (Some(right), _, _) => LinkEnd::Subject(right),
                    _ => anyhow::bail!("link add needs --right, or --right-blob with --media"),
                };
                let args = LinkAddArgs {
                    relation,
                    definition: parse_digest("--definition", &definition)?,
                    left,
                    right,
                    scope: link_scope(assumptions.as_deref(), listed.as_deref(), generated.as_deref())?,
                    verdict,
                    basis,
                    witness_kind,
                    witness: parse_witness(&witness)?,
                    note,
                };
                link_cmd::link_add(corpus, &at.into_args(), &args)
            }
            LinkAction::List { from, to, relation, definition, at } => {
                let relation = match (relation, definition) {
                    (Some(name), Some(definition)) => {
                        Some(PredicateMatch::named(name).defined_as(parse_digest("--definition", &definition)?))
                    }
                    (Some(name), None) => Some(PredicateMatch::named(name)),
                    (None, _) => None,
                };
                link_cmd::link_list(corpus, &at.into_args(), &LinkFilter { from, to, relation }, json)
            }
        },
        CoreCommand::Support(flags) => {
            let flags = *flags;
            let args = SupportArgs {
                subject: flags.subject,
                property: flags.require,
                definition: flags.definition.as_deref().map(|hex| parse_digest("--definition", hex)).transpose()?,
                assume: flags.assume,
                domains: flags.domains,
                bases: flags.basis,
                allow_inexact_proof: flags.allow_inexact_proof,
                exact: flags.exact,
            };
            link_cmd::support_subject(corpus, &flags.at.into_args(), &args, json)
        }
        CoreCommand::Path(flags) => {
            let flags = *flags;
            let args = PathArgs {
                from: flags.from,
                steps: flags.steps,
                assume: flags.assume,
                domains: flags.domains,
                bases: flags.basis,
                allow_inexact_proof: flags.allow_inexact_proof,
                exact: flags.exact,
                limit: flags.limit,
            };
            link_cmd::path_command(corpus, &flags.at.into_args(), &args, json)
        }
    }
}
