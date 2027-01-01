//! `data.columns` names the columns of a source that cannot name them itself,
//! and their types where the rows do not give one.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chartml_core::data::DataTable;
use chartml_core::resolver::{DataSourceProvider, FetchError, FetchRequest, FetchResult};
use chartml_core::{decode_result, ChartError, ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// An `mcp` provider that answers every call with `payload`, decoded as the
/// source's `result` block says, and counts its calls.
struct Answering {
    payload: Value,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl DataSourceProvider for Answering {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let result = request.spec.result.expect("an mcp source has a result block");
        Ok(FetchResult {
            data: decode_result(&self.payload, &result)?,
            metadata: Default::default(),
        })
    }
}

fn chartml() -> ChartML {
    let mut c = ChartML::new();
    c.register_transform(DataFusionTransform);
    c
}

fn answering(payload: Value) -> (ChartML, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut c = chartml();
    c.register_provider("mcp", Answering { payload, calls: calls.clone() });
    (c, calls)
}

/// A chart over the data block `data` (indented two spaces).
fn chart(data: &str, sql: Option<&str>) -> String {
    let transform = sql.map_or(String::new(), |sql| format!("transform:\n  sql: \"{sql}\"\n"));
    format!(
        "type: chart\nversion: 1\ndata:\n{data}{transform}visualize:\n  type: bar\n  columns: team\n  rows: total\n"
    )
}

fn mcp(format: &str, columns: &str) -> String {
    format!("  mcp: sales\n  tool: list\n  result: {{ format: {format} }}\n{columns}")
}

const COLUMNS: &str = "  columns: { team: string, total: number }\n";

async fn source(chartml: &ChartML, yaml: &str) -> Result<DataTable, ChartError> {
    let fetched = chartml.fetch(yaml, &RenderOptions::default()).await?;
    Ok(fetched.sources.get("source").expect("a source named `source`").clone())
}

async fn transformed(chartml: &ChartML, yaml: &str) -> Result<DataTable, ChartError> {
    let opts = RenderOptions::default();
    let fetched = chartml.fetch(yaml, &opts).await?;
    Ok(chartml.transform(fetched, &opts).await?.data)
}

#[track_caller]
fn assert_shape(table: &DataTable, rows: usize, columns: &[(&str, &str)]) {
    let got: Vec<(String, String)> = table
        .schema()
        .fields()
        .iter()
        .map(|f| (f.name().clone(), f.data_type().to_string()))
        .collect();
    let want: Vec<(String, String)> = columns
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect();
    assert_eq!(got, want);
    assert_eq!(table.num_rows(), rows);
}

const TEAM_TOTAL: [(&str, &str); 2] = [("team", "Utf8"), ("total", "Float64")];

#[tokio::test]
async fn an_empty_answer_in_any_format_gets_the_declared_columns() {
    for (format, payload) in [
        ("records", json!([])),
        ("columns_rows", json!({ "columns": ["team", "total"], "rows": [] })),
        ("csv", json!("team,total\n")),
    ] {
        let (c, _) = answering(payload);
        let table = source(&c, &chart(&mcp(format, COLUMNS), None))
            .await
            .unwrap_or_else(|e| panic!("{format}: {e}"));
        assert_shape(&table, 0, &TEAM_TOTAL);
    }
}

#[tokio::test]
async fn a_declared_column_the_rows_leave_out_is_added_as_nulls() {
    let (c, _) = answering(json!([{ "team": "a" }]));
    let table = source(&c, &chart(&mcp("records", COLUMNS), None)).await.expect("fetch");
    assert_shape(&table, 1, &TEAM_TOTAL);
    assert!(!table.has_value(0, "total"));
    assert_eq!(table.get_string(0, "team").as_deref(), Some("a"));
}

#[tokio::test]
async fn a_column_with_no_value_takes_the_declared_type_and_one_with_values_keeps_its_own() {
    let (c, _) = answering(json!([{ "team": 7, "total": null }]));
    let table = source(&c, &chart(&mcp("records", COLUMNS), None)).await.expect("fetch");
    assert_shape(&table, 1, &[("team", "Float64"), ("total", "Float64")]);
}

#[tokio::test]
async fn a_sum_over_no_rows_runs_and_a_count_is_zero() {
    let (c, _) = answering(json!([]));
    let yaml = chart(
        &mcp("records", COLUMNS),
        Some("SELECT SUM(total) AS total, COUNT(team) AS team FROM source"),
    );
    let data = transformed(&c, &yaml).await.expect("transform");
    assert_eq!(data.num_rows(), 1);
    assert!(!data.has_value(0, "total"));
    assert_eq!(data.get_f64(0, "team"), Some(0.0));
}

#[tokio::test]
async fn a_join_with_an_empty_side_keeps_the_other_sides_rows() {
    let data = "  teams:\n    rows: [{ team: a }]\n  sales:\n    rows: []\n    columns: { team: string, total: number }\n";
    let yaml = chart(
        data,
        Some("SELECT teams.team, sales.total FROM teams LEFT JOIN sales ON teams.team = sales.team"),
    );
    let table = transformed(&chartml(), &yaml).await.expect("transform");
    assert_eq!(table.num_rows(), 1);
    assert!(!table.has_value(0, "total"));
}

#[tokio::test]
async fn csv_fetched_by_url_gets_the_declared_types() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/sales.csv"))
        .respond_with(ResponseTemplate::new(200).set_body_string("team,total\n"))
        .mount(&server)
        .await;
    let data = format!(
        "  url: {}/sales.csv\n  result: {{ format: csv }}\n{COLUMNS}",
        server.uri()
    );
    let table = source(&chartml(), &chart(&data, None)).await.expect("fetch");
    assert_shape(&table, 0, &TEAM_TOTAL);
}

#[tokio::test]
async fn charts_sharing_one_call_do_not_see_each_others_columns() {
    let (c, calls) = answering(json!([{ "team": "a" }]));
    let declared = chart(&mcp("records", COLUMNS), None);
    let bare = chart(&mcp("records", ""), None);
    assert_shape(&source(&c, &declared).await.expect("declared"), 1, &TEAM_TOTAL);
    assert_shape(&source(&c, &bare).await.expect("bare"), 1, &[("team", "Utf8")]);
    assert_shape(&source(&c, &declared).await.expect("declared again"), 1, &TEAM_TOTAL);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_source_component_declares_columns() {
    let chart = "type: chart\nversion: 1\ndata: sales\nvisualize:\n  type: bar\n  columns: team\n  rows: total\n";
    let component = "type: source\nversion: 1\nname: sales\nprovider: inline\nrows: []\ncolumns: { team: string, total: number }\n";

    let mut registered = chartml();
    registered.register_component(component).expect("register");
    let fetched = registered.fetch(chart, &RenderOptions::default()).await.expect("fetch");
    assert_shape(&fetched.sources["sales"], 0, &TEAM_TOTAL);

    let document = format!("{component}---\n{chart}");
    let fetched = chartml().fetch(&document, &RenderOptions::default()).await.expect("fetch");
    assert_shape(&fetched.sources["sales"], 0, &TEAM_TOTAL);
}

#[test]
fn an_unknown_column_type_is_refused() {
    let yaml = chart("  rows: []\n  columns: { total: decimal }\n", None);
    assert!(chartml().render_from_yaml(&yaml).is_err());
}
