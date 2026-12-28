use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSpec {
    pub version: u32,
    pub name: String,
    pub provider: String,
    pub rows: Option<Vec<serde_json::Value>>,
    pub url: Option<String>,
    pub endpoint: Option<String>,
    pub cache: Option<CacheConfig>,
    /// The source's columns and their types. See [`DeclaredColumns`].
    pub columns: Option<DeclaredColumns>,
}

/// The type of a declared column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnType {
    String,
    Number,
    Boolean,
}

/// The `columns` a source declares, by name. They name the columns of a result
/// that cannot name them itself (one with no rows, or one that leaves empty
/// fields out) and give the type of a column that has no value to show it.
pub type DeclaredColumns = IndexMap<String, ColumnType>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheConfig {
    pub ttl: Option<String>,
    pub auto_refresh: Option<bool>,
}
