use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::source::{CacheConfig, DeclaredColumns};
use super::style::{FontsSpec, GridSpec, LegendSpec};
use super::transform::TransformSpec;
use crate::error::ChartError;
use crate::result::ResultSpec;

// --- Top-level ChartSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartSpec {
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub data: DataRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<TransformSpec>,
    pub visualize: VisualizeSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<StyleRefOrInline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<super::params::ParamDef>>,
}

// --- DataRef: string reference, inline/single data source, or a named-source map ---
//
// The JS chartml accepts three shapes for `data`:
//   data: sales                     # registered-source reference (Named)
//   data: { provider: ..., rows: ... }   # single inline/plugin source (Inline)
//   data:                           # multi-source map, keyed by user-chosen names (NamedMap)
//     visitors:  { datasource: ..., query: ... }
//     revenue:   { datasource: ..., query: ... }
//
// The NamedMap variant is tried before Inline so a map of named sources
// whose names happen to be data-descriptor keys (including `mcp`, `tool`,
// `arguments` and `result`) stays a NamedMap. A single inline source carries
// at least one identifying key (`rows`, `url`, `provider`, `datasource`, or
// `mcp`) with a non-map value, so NamedMap parsing fails and Inline tries it
// next. Order here matters: Named first (plain string), NamedMap next
// (map-of-maps), Inline last (flat map with the reserved keys).

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum DataRef {
    Named(String),
    NamedMap(IndexMap<String, InlineData>),
    Inline(InlineData),
}

/// Inline / single-source data descriptor. Every field is optional so the struct
/// matches all of JS chartml's reserved-key shapes: `rows`-based inline data,
/// `url`-based HTTP, `provider`-based plugin, `datasource`+`query`-based slug
/// references, and `mcp`-based MCP tool calls.
///
/// `deny_unknown_fields` is critical: without the deny-unknown guard a
/// named-source map could silently deserialize into `InlineData` with every
/// field set to `None`, masking the real shape.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InlineData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheConfig>,
    /// Slug-based datasource reference (resolved at runtime by the host app).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub datasource: Option<String>,
    /// SQL query string for slug-based datasources.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// MCP connection slug (resolved at runtime by the host app); routes to
    /// the provider registered as `"mcp"`. Boxed to keep `InlineData`
    /// compact inside `DataRef` without boxing the existing `Inline` variant.
    #[serde(default, deserialize_with = "deserialize_present_string", skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Box<str>>,
    /// Remote MCP tool name; required with `mcp`.
    #[serde(default, deserialize_with = "deserialize_present_string", skip_serializing_if = "Option::is_none")]
    pub tool: Option<Box<str>>,
    /// JSON object passed as the MCP tool's arguments; only with `mcp`.
    #[serde(default, deserialize_with = "deserialize_present_value", skip_serializing_if = "Option::is_none")]
    pub arguments: Option<serde_json::Value>,
    /// How to read a response payload as a table; allowed with `mcp` or
    /// `url` only, and required with `mcp`. Boxed for the same reason as `mcp`.
    #[serde(default, deserialize_with = "deserialize_present_result", skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<ResultSpec>>,
    /// The source's columns and their types. They are applied to the rows after
    /// the source is fetched, so they are no part of its cache identity.
    /// Boxed for the same reason as `mcp`.
    #[serde(default, deserialize_with = "deserialize_present_columns", skip_serializing_if = "Option::is_none")]
    pub columns: Option<Box<DeclaredColumns>>,
}

/// A missing field is `None`; a present value (including `null`, which then
/// fails type-checking) is `Some`. This matches the schema's types for the
/// new fields instead of silently treating explicit `null` as absent.
fn deserialize_present_string<'de, D>(deserializer: D) -> Result<Option<Box<str>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Box::<str>::deserialize(deserializer).map(Some)
}

fn deserialize_present_value<'de, D>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(deserializer).map(Some)
}

fn deserialize_present_columns<'de, D>(
    deserializer: D,
) -> Result<Option<Box<DeclaredColumns>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Box::<DeclaredColumns>::deserialize(deserializer).map(Some)
}

fn deserialize_present_result<'de, D>(
    deserializer: D,
) -> Result<Option<Box<ResultSpec>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Box::<ResultSpec>::deserialize(deserializer).map(Some)
}

impl InlineData {
    /// Validate the data-descriptor combinations the format requires:
    ///
    /// - `tool` is required with `mcp` (and not allowed without it);
    /// - `arguments` is a JSON object and only allowed with `mcp`;
    /// - `mcp` cannot be combined with `datasource`, `query`, `url` or `rows`;
    /// - `result` is allowed with `mcp` or `url` only, and required with `mcp`;
    /// - `result.path` is not allowed with `result.format: csv`.
    pub fn validate(&self) -> Result<(), ChartError> {
        self.validate_message().map_err(ChartError::InvalidSpec)
    }

    fn validate_message(&self) -> Result<(), String> {
        if self.arguments.is_some() && self.mcp.is_none() {
            return Err("`arguments` is only allowed with `mcp`".to_string());
        }
        if let Some(arguments) = &self.arguments {
            if !arguments.is_object() {
                return Err("`arguments` must be a JSON object".to_string());
            }
        }
        if self.mcp.is_some() {
            let conflicts: Vec<&str> = [
                ("datasource", self.datasource.is_some()),
                ("query", self.query.is_some()),
                ("url", self.url.is_some()),
                ("rows", self.rows.is_some()),
            ]
            .into_iter()
            .filter_map(|(name, present)| present.then_some(name))
            .collect();
            if !conflicts.is_empty() {
                let list = conflicts
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!("`mcp` cannot be combined with {list}"));
            }
            if self.tool.is_none() {
                return Err("`tool` is required with `mcp`".to_string());
            }
            if self.result.is_none() {
                return Err("`result` is required with `mcp`".to_string());
            }
        } else {
            if self.tool.is_some() {
                return Err("`tool` is only allowed with `mcp`".to_string());
            }
            if self.result.is_some() && self.url.is_none() {
                return Err("`result` is only allowed with `mcp` or `url`".to_string());
            }
        }
        if let Some(result) = &self.result {
            result
                .validate()
                .map_err(|err| match err {
                    ChartError::InvalidSpec(message) => message,
                    other => other.to_string(),
                })?;
        }
        Ok(())
    }
}

/// Validate every declared data source in a `ChartSpec`'s `data:` block.
pub fn validate_chart_data(data: &DataRef) -> Result<(), ChartError> {
    match data {
        DataRef::Named(_) => Ok(()),
        DataRef::Inline(inline) => inline
            .validate_message()
            .map_err(|message| ChartError::InvalidSpec(format!("data: {message}"))),
        DataRef::NamedMap(map) => {
            for (name, inline) in map {
                inline.validate_message().map_err(|message| {
                    ChartError::InvalidSpec(format!("data source '{name}': {message}"))
                })?;
            }
            Ok(())
        }
    }
}

// --- StyleRef for chart-level: string or inline style ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum StyleRefOrInline {
    Named(String),
    Inline(Box<ChartStyleSpec>),
}

// --- VisualizeSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualizeSpec {
    #[serde(rename = "type")]
    pub chart_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChartMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<FieldRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<FieldRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<MarksSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axes: Option<AxesSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<AnnotationSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<ChartStyleSpec>,
    // Metric-specific fields
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compare_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert_trend: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_labels: Option<DataLabelsSpec>,
}

// --- ChartMode ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChartMode {
    Stacked,
    Grouped,
    Normalized,
}

// --- Orientation ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Vertical,
    Horizontal,
}

// --- FieldRef ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FieldRef {
    Simple(String),
    Detailed(Box<FieldSpec>),
    Multiple(Vec<FieldRefItem>),
}

/// Items within a FieldRef::Multiple array — each can be a string or a detailed spec.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FieldRefItem {
    Simple(String),
    Detailed(Box<FieldSpec>),
}

/// Table-only: a column's width. A number is a fixed width in CSS pixels;
/// `auto` sizes the column from its header label and values, which is also
/// the behaviour when the width is omitted.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ColumnWidth {
    Pixels(f64),
    Auto(AutoWidth),
}

/// The `auto` keyword of [`ColumnWidth`].
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoWidth {
    Auto,
}

/// Table-only: a column's text alignment. Overrides the type-based default
/// (numeric columns right-aligned, everything else left-aligned).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnAlign {
    Left,
    Center,
    Right,
}

/// A row/column field specification.
///
/// `field` is `Option<String>` rather than `String` because range marks —
/// used for shading forecast confidence bands on line charts — have no single
/// field name, only `upper`/`lower` bound field names. A range-mark item
/// looks like `{ mark: range, upper: upper_bound, lower: lower_bound }`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSpec {
    pub field: Option<String>,
    pub mark: Option<String>,
    pub axis: Option<String>,
    pub label: Option<String>,
    pub color: Option<String>,
    pub format: Option<String>,
    pub data_labels: Option<DataLabelsSpec>,
    /// Line style: "solid" (default), "dashed", "dotted"
    pub line_style: Option<String>,
    /// For range marks: upper bound field name
    pub upper: Option<String>,
    /// For range marks: lower bound field name
    pub lower: Option<String>,
    /// Fill opacity for range marks (default 0.15)
    pub opacity: Option<f64>,
    /// Table-only: fixed pixel width, or `auto` to size from content.
    pub width: Option<ColumnWidth>,
    /// Table-only: text alignment, overriding the type-based default.
    pub align: Option<ColumnAlign>,
}


// --- DataLabelsSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataLabelsSpec {
    pub show: Option<bool>,
    pub position: Option<String>,
    pub format: Option<String>,
    pub color: Option<String>,
    pub font_size: Option<f64>,
}

// --- MarksSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarksSpec {
    pub color: Option<MarkEncoding>,
    pub size: Option<MarkEncoding>,
    pub shape: Option<MarkEncoding>,
    pub text: Option<MarkEncoding>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum MarkEncoding {
    Simple(String),
    Detailed(MarkEncodingSpec),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkEncodingSpec {
    pub field: String,
    pub label: Option<String>,
    pub format: Option<String>,
}

// --- AxesSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxesSpec {
    #[serde(alias = "columns", alias = "bottom")]
    pub x: Option<AxisSpec>,
    #[serde(alias = "rows")]
    pub left: Option<AxisSpec>,
    pub right: Option<AxisSpec>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisSpec {
    pub label: Option<String>,
    pub format: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub nice: Option<bool>,
}

// --- AnnotationSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationSpec {
    #[serde(rename = "type")]
    pub annotation_type: String,
    pub axis: Option<String>,
    pub value: Option<serde_json::Value>,
    pub from: Option<serde_json::Value>,
    pub to: Option<serde_json::Value>,
    pub orientation: Option<String>,
    pub label: Option<String>,
    pub label_position: Option<String>,
    pub color: Option<String>,
    pub stroke_width: Option<f64>,
    pub dash_array: Option<String>,
    pub opacity: Option<f64>,
    pub stroke_color: Option<String>,
    /// Line style shorthand: "solid" (default), "dashed", "dotted"
    pub style: Option<String>,
}

// --- ChartStyleSpec ---

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartStyleSpec {
    pub height: Option<f64>,
    pub width: Option<f64>,
    /// Color palette for chart series.
    ///
    /// Colors are assigned **per series**, not per category/bar:
    /// - Single-series chart (no `marks.color`): ALL bars/points use `colors[0]`
    /// - Multi-series chart (`marks.color` or multiple `rows`): each series gets
    ///   `colors[series_index]`, cycling if more series than colors
    ///
    /// This matches the JS chartml behavior (d3ChartMapper.js lines 139-146).
    pub colors: Option<Vec<String>>,
    pub grid: Option<GridSpec>,
    pub show_dots: Option<bool>,
    pub stroke_width: Option<f64>,
    pub curve_type: Option<String>,
    pub fill_opacity: Option<f64>,
    pub fonts: Option<FontsSpec>,
    pub legend: Option<LegendSpec>,
    /// Table-only: rows per page (default 50). Ignored by non-table chart types.
    pub page_size: Option<usize>,
}

// --- LayoutSpec ---

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSpec {
    pub col_span: Option<u32>,
}
