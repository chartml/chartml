pub mod chart;
pub mod config;
pub mod params;
pub mod source;
pub mod style;
pub mod transform;

use serde::{Deserialize, Serialize};

use crate::error::ChartError;

pub use crate::result::{decode_result, ResultFormat, ResultSpec};

pub use chart::{
    validate_chart_data, AnnotationSpec, AutoWidth, AxesSpec, AxisSpec, ChartMode, ChartSpec,
    ChartStyleSpec, ColumnAlign, ColumnWidth, DataLabelsSpec, DataRef, FieldRef, FieldRefItem,
    FieldSpec, InlineData, LayoutSpec, MarkEncoding, MarkEncodingSpec, MarksSpec, Orientation,
    StyleRefOrInline, VisualizeSpec,
};
pub use config::{ConfigSpec, StyleRef};
pub use params::{ParamDef, ParamsSpec};
pub use source::{CacheConfig, ColumnType, DeclaredColumns, SourceSpec};
pub use style::{FontSpec, FontWeight, FontsSpec, GridSpec, LegendSpec, StyleSpec};
pub use transform::{
    AggregateSpec, Dimension, DimensionSpec, FilterGroup, FilterRule, ForecastSpec, Measure,
    SortSpec, SqlSpec, TransformSpec,
};

/// A parsed ChartML specification: either a single component or multiple components.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ChartMLSpec {
    Single(Box<Component>),
    Array(Vec<Component>),
}

/// A component within a ChartML document, discriminated by the `type` field.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum Component {
    #[serde(rename = "chart")]
    Chart(Box<ChartSpec>),
    #[serde(rename = "source")]
    Source(SourceSpec),
    #[serde(rename = "style")]
    Style(Box<StyleSpec>),
    #[serde(rename = "config")]
    Config(ConfigSpec),
    #[serde(rename = "params")]
    Params(ParamsSpec),
}

/// Parse a ChartML YAML string into a `ChartMLSpec`.
///
/// Handles both single-document and multi-document YAML (separated by `---`).
/// For multi-document YAML, each document is parsed as a separate `Component`
/// and returned as `ChartMLSpec::Array`.
pub fn parse(input: &str) -> Result<ChartMLSpec, ChartError> {
    let parsed = parse_unvalidated(input)?;
    validate_parsed(&parsed)?;
    Ok(parsed)
}

/// Parse without running data-source validation. Used for the provisional
/// pass before document-level parameter defaults are substituted, so a
/// `$params.args` reference can become a JSON object before validation runs.
pub(crate) fn parse_unvalidated(input: &str) -> Result<ChartMLSpec, ChartError> {
    // Check if the input contains multiple YAML documents by looking for
    // document separators. We split on "---" that appears at the start of a line.
    let documents: Vec<&str> = split_yaml_documents(input);

    if documents.len() <= 1 {
        // Single document: try to parse as a single component first,
        // then fall back to an array of components.
        let yaml_str = documents.first().copied().unwrap_or(input);
        match serde_yaml::from_str::<ChartMLSpec>(yaml_str) {
            Ok(spec) => Ok(spec),
            // A single component that fails: report the component's own error
            // (which names the bad field) rather than the untagged enum's
            // "did not match any variant".
            Err(untagged) => match serde_yaml::from_str::<serde_yaml::Value>(yaml_str) {
                Ok(serde_yaml::Value::Mapping(_)) => match serde_yaml::from_str::<Component>(yaml_str) {
                    Err(component) => Err(component.into()),
                    Ok(_) => Err(untagged.into()),
                },
                _ => Err(untagged.into()),
            },
        }
    } else {
        // Multiple documents: parse each as a Component or array of Components.
        let mut components = Vec::with_capacity(documents.len());
        for doc in documents {
            let trimmed = doc.trim();
            if trimmed.is_empty() {
                continue;
            }
            // A sequence is several components (e.g. multiple charts in one
            // document), a document with no content (only comments) none, and
            // anything else one component. Parsing by shape keeps a
            // component's own error, which names the bad field.
            match serde_yaml::from_str::<serde_yaml::Value>(trimmed) {
                Ok(serde_yaml::Value::Null) => {}
                Ok(serde_yaml::Value::Sequence(_)) => {
                    let array: Vec<Component> = serde_yaml::from_str(trimmed)?;
                    components.extend(array);
                }
                _ => components.push(serde_yaml::from_str::<Component>(trimmed)?),
            }
        }
        Ok(ChartMLSpec::Array(components))
    }
}

pub(crate) fn validate_parsed(parsed: &ChartMLSpec) -> Result<(), ChartError> {
    let components: &[Component] = match parsed {
        ChartMLSpec::Single(component) => std::slice::from_ref(component.as_ref()),
        ChartMLSpec::Array(components) => components.as_slice(),
    };
    for component in components {
        if let Component::Chart(chart) = component {
            validate_chart_data(&chart.data)?;
        }
    }
    Ok(())
}

/// Split a YAML string into individual documents by `---` separators.
fn split_yaml_documents(input: &str) -> Vec<&str> {
    let mut documents = Vec::new();
    let mut start = 0;

    // Walk through the input looking for lines that are exactly "---" (possibly with trailing whitespace)
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        // Find end of current line
        let line_start = i;
        while i < len && bytes[i] != b'\n' {
            i += 1;
        }
        let line_end = i;
        if i < len {
            i += 1; // skip newline
        }

        // Check if this line is a document separator
        let line = input[line_start..line_end].trim_end();
        if line == "---" {
            // Everything before this separator is a document (if non-empty)
            let doc = &input[start..line_start];
            if !doc.trim().is_empty() {
                documents.push(doc);
            }
            start = if i < len { i } else { line_end };
        }
    }

    // Remaining content after the last separator
    let remaining = &input[start..];
    if !remaining.trim().is_empty() {
        documents.push(remaining);
    }

    // If no separators were found, return the whole input as one document
    if documents.is_empty() && !input.trim().is_empty() {
        documents.push(input);
    }

    documents
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// Helper: unwrap a ChartMLSpec::Single into its inner Component.
    fn unwrap_single(spec: ChartMLSpec) -> Component {
        match spec {
            ChartMLSpec::Single(component) => *component,
            other => panic!("Expected Single, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_single_source() {
        let yaml = r#"
type: source
version: 1
name: sales
provider: inline
rows:
  - { month: "Jan", revenue: 100 }
  - { month: "Feb", revenue: 200 }
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Source(source) => {
                assert_eq!(source.name, "sales");
                assert_eq!(source.provider, "inline");
                assert!(source.rows.is_some());
                assert_eq!(source.rows.unwrap().len(), 2);
            }
            other => panic!("Expected Source, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_single_chart() {
        let yaml = r#"
type: chart
version: 1
title: Revenue by Month
data: sales
visualize:
  type: bar
  columns: month
  rows: revenue
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                assert_eq!(chart.title, Some("Revenue by Month".to_string()));
                assert_eq!(chart.visualize.chart_type, "bar");
                match &chart.data {
                    DataRef::Named(name) => assert_eq!(name, "sales"),
                    other => panic!("Expected Named data ref, got {:?}", other),
                }
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_multi_document() {
        let yaml = r#"---
type: source
version: 1
name: sales
provider: inline
rows:
  - { month: "Jan", revenue: 100 }
---
type: chart
version: 1
title: Revenue
data: sales
visualize:
  type: bar
  columns: month
  rows: revenue
"#;
        let result = parse(yaml).unwrap();
        match result {
            ChartMLSpec::Array(components) => {
                assert_eq!(components.len(), 2);
                assert!(matches!(&components[0], Component::Source(_)));
                assert!(matches!(&components[1], Component::Chart(_)));
            }
            other => panic!("Expected Array, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_inline_data() {
        let yaml = r#"
type: chart
version: 1
data:
  provider: inline
  rows:
    - { x: 1, y: 2 }
visualize:
  type: line
  columns: x
  rows: y
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                match &chart.data {
                    DataRef::Inline(data) => {
                        assert_eq!(data.provider.as_deref(), Some("inline"));
                        assert!(data.rows.is_some());
                    }
                    other => panic!("Expected Inline data ref, got {:?}", other),
                }
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_field_ref_variants() {
        // Simple string field ref
        let yaml = r#"
type: chart
version: 1
data: test
visualize:
  type: bar
  columns: month
  rows:
    field: revenue
    label: "Revenue ($)"
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                match &chart.visualize.columns {
                    Some(FieldRef::Simple(s)) => assert_eq!(s, "month"),
                    other => panic!("Expected Simple field ref, got {:?}", other),
                }
                match &chart.visualize.rows {
                    Some(FieldRef::Detailed(spec)) => {
                        assert_eq!(spec.field.as_deref(), Some("revenue"));
                        assert_eq!(spec.label, Some("Revenue ($)".to_string()));
                    }
                    other => panic!("Expected Detailed field ref, got {:?}", other),
                }
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_metric_chart() {
        let yaml = r#"
type: chart
version: 1
data: kpis
visualize:
  type: metric
  value: totalRevenue
  label: Total Revenue
  format: "$,.0f"
  compareWith: previousRevenue
  invertTrend: false
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                assert_eq!(chart.visualize.chart_type, "metric");
                assert_eq!(chart.visualize.value, Some("totalRevenue".to_string()));
                assert_eq!(chart.visualize.compare_with, Some("previousRevenue".to_string()));
                assert_eq!(chart.visualize.invert_trend, Some(false));
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_style_component() {
        let yaml = r##"
type: style
version: 1
name: custom_theme
colors: ["#4285f4", "#ea4335", "#34a853"]
grid:
  x: true
  y: true
  color: "#e0e0e0"
  opacity: 0.5
height: 400
showDots: true
strokeWidth: 2
fonts:
  title:
    family: "Inter"
    size: 16
    weight: "bold"
    color: "#333"
  axis:
    size: 12
legend:
  position: top
  orientation: horizontal
"##;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Style(style) => {
                assert_eq!(style.name, "custom_theme");
                assert_eq!(style.colors.unwrap().len(), 3);
                assert_eq!(style.height, Some(400.0));
                assert_eq!(style.show_dots, Some(true));
                assert_eq!(style.stroke_width, Some(2.0));
                let fonts = style.fonts.unwrap();
                assert_eq!(fonts.title.unwrap().family, Some("Inter".to_string()));
                let legend = style.legend.unwrap();
                assert_eq!(legend.position, Some("top".to_string()));
            }
            other => panic!("Expected Style, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_style_component_font_weights() {
        let yaml = r#"
type: style
version: 1
name: weights
fonts:
  title:
    weight: 600
  axis:
    weight: bold
  dataLabel:
    weight: "500"
"#;
        match unwrap_single(parse(yaml).unwrap()) {
            Component::Style(style) => {
                let fonts = style.fonts.unwrap();
                assert_eq!(fonts.title.unwrap().weight, Some(FontWeight::Number(600.0)));
                assert_eq!(fonts.axis.unwrap().weight, Some(FontWeight::Text("bold".into())));
                assert_eq!(fonts.data_label.unwrap().weight, Some(FontWeight::Text("500".into())));
            }
            other => panic!("Expected Style, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_config_component() {
        let yaml = r#"
type: config
version: 1
style: custom_theme
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Config(config) => {
                assert_eq!(config.version, 1);
                match &config.style {
                    StyleRef::Named(name) => assert_eq!(name, "custom_theme"),
                    other => panic!("Expected Named style ref, got {:?}", other),
                }
            }
            other => panic!("Expected Config, got {:?}", other),
        }
    }

    #[test]
    fn a_comment_only_document_before_a_separator_adds_nothing() {
        let yaml = "# Revenue dashboard\n---\ntype: chart\nversion: 1\ndata: sales\nvisualize:\n  type: bar\n  columns: month\n  rows: revenue\n";
        let ChartMLSpec::Array(components) = parse(yaml).expect("parses") else {
            panic!("multi-document input parses as an array");
        };
        assert_eq!(components.len(), 1);
        assert!(matches!(components[0], Component::Chart(_)));
    }

    #[test]
    fn test_parse_params_component() {
        let yaml = r#"
type: params
version: 1
name: dashboard_filters
params:
  - id: date_range
    type: daterange
    label: "Date Range"
    default:
      start: "2024-01-01"
      end: "2024-12-31"
  - id: regions
    type: multiselect
    label: "Regions"
    options: ["US", "EU", "APAC"]
    default: ["US", "EU"]
  - id: top_n
    type: number
    label: "Top N"
    default: 10
    placeholder: "Enter number"
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Params(params) => {
                assert_eq!(params.name, Some("dashboard_filters".to_string()));
                assert_eq!(params.params.len(), 3);
                assert_eq!(params.params[0].id, "date_range");
                assert_eq!(params.params[0].param_type, "daterange");
                assert_eq!(params.params[1].options.as_ref().unwrap().len(), 3);
                assert_eq!(params.params[2].placeholder, Some("Enter number".to_string()));
            }
            other => panic!("Expected Params, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_field_ref_multiple_with_strings() {
        let yaml = r##"
type: chart
version: 1
data: test
visualize:
  type: bar
  columns: month
  rows:
    - field: actual
      mark: bar
      color: "#4285f4"
      label: "Actual Revenue"
    - field: target
      mark: line
      color: "#ea4335"
      label: "Target"
"##;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                match &chart.visualize.rows {
                    Some(FieldRef::Multiple(items)) => {
                        assert_eq!(items.len(), 2);
                    }
                    other => panic!("Expected Multiple field ref, got {:?}", other),
                }
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_named_source_map() {
        // Prod YAML shape: `data:` is a map of user-chosen source names to
        // per-source specs. This shape is what the Kyomi AI agent and dashboard
        // authors use when a chart needs to fan out SQL across multiple
        // datasources or when the host app pre-fetches each one independently.
        let yaml = r#"
type: chart
version: 1
data:
  visitors:
    datasource: plausible-analytics
    query: |
      SELECT toDate(start) AS date, COUNT(DISTINCT user_id) FROM sessions
    cache:
      ttl: 6h
      autoRefresh: true
  revenue:
    datasource: billing-postgres
    query: |
      SELECT date, sum(amount) FROM charges GROUP BY 1
visualize:
  type: line
  columns: date
  rows: value
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => match &chart.data {
                DataRef::NamedMap(sources) => {
                    assert_eq!(sources.len(), 2);
                    // IndexMap preserves declaration order — visitors first.
                    let (first_name, first_source) = sources.iter().next().unwrap();
                    assert_eq!(first_name, "visitors");
                    assert_eq!(first_source.datasource.as_deref(), Some("plausible-analytics"));
                    assert!(first_source.query.as_ref().unwrap().contains("sessions"));
                    let cache = first_source.cache.as_ref().expect("Expected cache config");
                    assert_eq!(cache.ttl.as_deref(), Some("6h"));
                    assert_eq!(cache.auto_refresh, Some(true));

                    let revenue = sources.get("revenue").unwrap();
                    assert_eq!(revenue.datasource.as_deref(), Some("billing-postgres"));
                }
                other => panic!("Expected NamedMap data ref, got {:?}", other),
            },
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_datasource_query_inline() {
        // Unnamed shape with `datasource` + `query` — commonly emitted when a
        // chart reads from exactly one slug-resolved datasource. Before this
        // fix InlineData required `provider`, so this shape failed to parse.
        let yaml = r#"
type: chart
version: 1
data:
  datasource: production-postgres
  query: SELECT month, revenue FROM monthly_sales
visualize:
  type: bar
  columns: month
  rows: revenue
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => match &chart.data {
                DataRef::Inline(data) => {
                    assert_eq!(data.datasource.as_deref(), Some("production-postgres"));
                    assert!(data.query.is_some());
                    assert!(data.provider.is_none(), "No explicit provider → should be None");
                }
                other => panic!("Expected Inline data ref, got {:?}", other),
            },
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_range_mark_without_field() {
        // Range marks on line charts shade a confidence band between upper
        // and lower bound columns — there's no single `field` name, just
        // `upper` and `lower`. JS chartml accepts this shape; Rust must too.
        let yaml = r##"
type: chart
version: 1
data: sales_forecast
visualize:
  type: line
  columns: date
  rows:
    - field: visitor_count
    - field: forecast
    - mark: range
      upper: upper_bound
      lower: lower_bound
      color: "#4285f4"
      opacity: 0.15
"##;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => match &chart.visualize.rows {
                Some(FieldRef::Multiple(items)) => {
                    assert_eq!(items.len(), 3);
                    match &items[2] {
                        FieldRefItem::Detailed(spec) => {
                            assert!(spec.field.is_none(), "Range-mark spec has no `field`");
                            assert_eq!(spec.mark.as_deref(), Some("range"));
                            assert_eq!(spec.upper.as_deref(), Some("upper_bound"));
                            assert_eq!(spec.lower.as_deref(), Some("lower_bound"));
                            assert_eq!(spec.opacity, Some(0.15));
                        }
                        other => panic!("Expected Detailed range-mark, got {:?}", other),
                    }
                }
                other => panic!("Expected Multiple field ref, got {:?}", other),
            },
            other => panic!("Expected Chart, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_transform() {
        let yaml = r#"
type: chart
version: 1
data: raw_data
transform:
  aggregate:
    dimensions:
      - region
      - column: category
        name: Category
    measures:
      - column: amount
        aggregation: sum
        name: totalAmount
    sort:
      - field: totalAmount
        direction: desc
    limit: 10
visualize:
  type: bar
  columns: region
  rows: totalAmount
"#;
        let result = parse(yaml).unwrap();
        match unwrap_single(result) {
            Component::Chart(chart) => {
                let transform = chart.transform.unwrap();
                let agg = transform.aggregate.unwrap();
                assert_eq!(agg.dimensions.len(), 2);
                assert_eq!(agg.measures.len(), 1);
                assert_eq!(agg.measures[0].name, "totalAmount");
                assert_eq!(agg.limit, Some(10));
            }
            other => panic!("Expected Chart, got {:?}", other),
        }
    }
}
