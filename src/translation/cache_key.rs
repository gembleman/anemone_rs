#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CacheKey {
    pub engine_id: String,
    pub source_lang: &'static str,
    pub target_lang: &'static str,
    pub original: String,
}
