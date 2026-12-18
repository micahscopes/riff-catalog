use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ClaimsError {
    #[error("claim subjects must share the claim's facet")]
    FacetMismatch,
    #[error("lookup facet does not match the index/closure facet")]
    LookupFacetMismatch,
    #[error("a listed or generated domain must cover at least one input (count is 0)")]
    EmptyDomain,
    #[error(
        "a scoped fragment is named at one dimension, but the facet has {dimensions}"
    )]
    ScopedFragmentFacet { dimensions: usize },
    #[error("more than {limit} paths fit the pattern: narrow the pattern or raise the limit")]
    PathLimit { limit: usize },
    #[error(transparent)]
    Core(#[from] riff_catalog_core::CatalogError),
}
