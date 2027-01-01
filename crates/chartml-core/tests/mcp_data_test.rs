//! CHA-60: `mcp` sources, `result` blocks, validation, cache keys, HTTP
//! provider use and an MCP provider end to end.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chartml_core::data::DataTable;
use chartml_core::resolver::{
    DataSourceProvider, FetchError, FetchRequest, FetchResult, Resolver,
};
use chartml_core::spec::{parse, ChartMLSpec, Component, DataRef, InlineData};
use chartml_core::{
    decode_result, ChartError, ChartML, RenderOptions, ResultFormat, ResultSpec,
};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn chart_yaml(data: &str) -> String {
    format!(
        "type: chart\nversion: 1\ndata:\n{data}visualize:\n  type: bar\n  columns: x\n  rows: y\n"
    )
}

fn parse_inline(yaml: &str) -> InlineData {
    let parsed = parse(yaml).expect("chart parses");
    let component = match parsed {
        ChartMLSpec::Single(component) => *component,
        other => panic!("expected single component, got {other:?}"),
    };
    let chart = match component {
        Component::Chart(chart) => chart,
        other => panic!("expected chart, got {other:?}"),
    };
    match chart.data {
        DataRef::Inline(inline) => inline,
        other => panic!("expected inline data, got {other:?}"),
    }
}

fn records_at(path: &str) -> ResultSpec {
    ResultSpec { format: ResultFormat::Records, path: Some(path.into()) }
}

fn columns_rows() -> ResultSpec {
    ResultSpec { format: ResultFormat::ColumnsRows, path: None }
}

fn csv() -> ResultSpec {
    ResultSpec { format: ResultFormat::Csv, path: None }
}

// ── Spec parsing and validation ──────────────────────────────────────────

#[test]
fn parses_mcp_and_url_descriptors_with_result_blocks() {
    let mcp = parse_inline(&chart_yaml(
        "  mcp: trakkt\n  tool: list_issues\n  arguments: { team_key: KYO }\n  result: { format: records, path: results }\n",
    ));
    assert_eq!(mcp.mcp.as_deref(), Some("trakkt"));
    assert_eq!(mcp.tool.as_deref(), Some("list_issues"));
    assert_eq!(mcp.arguments, Some(json!({"team_key": "KYO"})));
    assert_eq!(mcp.result.as_deref(), Some(&records_at("results")));

    let columns = parse_inline(&chart_yaml(
        "  mcp: clickhouse\n  tool: run_query\n  result: { format: columns_rows }\n",
    ));
    assert_eq!(columns.result.as_deref(), Some(&columns_rows()));

    let csv_mcp = parse_inline(&chart_yaml(
        "  mcp: ci\n  tool: report\n  result: { format: csv }\n",
    ));
    assert_eq!(csv_mcp.result.as_deref(), Some(&csv()));

    let url = parse_inline(&chart_yaml(
        "  url: https://api.example.com/export\n  result: { format: records, path: items }\n",
    ));
    assert_eq!(url.result.as_deref(), Some(&records_at("items")));
}

#[test]
fn a_chart_with_a_result_block_reads_and_writes_the_same_yaml() {
    let data = "  mcp: trakkt\n  tool: list_issues\n  result: { format: records, path: results }\n";
    let written = serde_yaml::to_string(&parse_inline(&chart_yaml(data))).expect("write data");
    assert_eq!(
        written,
        "mcp: trakkt\ntool: list_issues\nresult:\n  format: records\n  path: results\n"
    );
}

#[test]
fn inline_data_serialization_round_trips_and_omits_absent_new_fields() {
    let default_json = serde_json::to_value(InlineData::default()).expect("serialize default");
    assert_eq!(default_json, json!({}));
    let default_round: InlineData =
        serde_json::from_value(default_json.clone()).expect("round-trip default");
    assert_eq!(
        serde_json::to_value(&default_round).expect("re-serialize default"),
        default_json
    );

    let mcp_yaml = format!(
        "type: chart\nversion: 1\ndata:\n  mcp: trakkt\n  tool: list_issues\n  arguments: {{ team_key: KYO }}\n  result: {{ format: records, path: results }}\n{}",
        "visualize:\n  type: bar\n  columns: x\n  rows: y\n"
    );
    let parsed = parse(&mcp_yaml).expect("MCP chart parses");
    let json = serde_json::to_value(&parsed).expect("serialize MCP spec");
    assert_eq!(json["data"]["mcp"], "trakkt");
    assert_eq!(json["data"]["tool"], "list_issues");
    assert_eq!(json["data"]["arguments"], json!({"team_key": "KYO"}));
    assert_eq!(json["data"]["result"], json!({"format": "records", "path": "results"}));
    let round: ChartMLSpec = serde_json::from_value(json.clone()).expect("round-trip MCP spec");
    assert_eq!(serde_json::to_value(&round).expect("re-serialize MCP spec"), json);

    let url_spec = parse(&chart_yaml("  url: https://api.example.com/x\n"))
        .expect("url chart parses");
    let url_json = serde_json::to_value(&url_spec).expect("serialize url spec");
    for key in ["mcp", "tool", "arguments", "result"] {
        assert!(
            url_json["data"].get(key).is_none(),
            "absent `{key}` must be omitted, got {url_json}"
        );
    }
    let url_round: ChartMLSpec =
        serde_json::from_value(url_json.clone()).expect("round-trip url spec");
    assert_eq!(
        serde_json::to_value(&url_round).expect("re-serialize url spec"),
        url_json
    );
}

#[test]
fn named_params_can_supply_the_mcp_arguments_object() {
    let yaml = r#"type: params
version: 1
name: filters
params:
  - id: args
    type: text
    label: Args
    default:
      team_key: KYO
---
type: chart
version: 1
data:
  mcp: trakkt
  tool: list_issues
  arguments: "$filters.args"
  result: { format: records }
visualize:
  type: bar
  columns: x
  rows: y
"#;
    let chartml = ChartML::new();
    let chart = chartml
        .resolve_chart_from_yaml(yaml, None)
        .expect("a named params object resolves for arguments before validation");
    match chart.data {
        DataRef::Inline(inline) => {
            assert_eq!(inline.arguments, Some(json!({"team_key": "KYO"})));
        }
        other => panic!("expected inline data, got {other:?}"),
    }
}

#[test]
fn every_validation_rule_rejects_its_violation() {
    let cases = [
        (
            "mcp without tool",
            "  mcp: trakkt\n  result: { format: records }\n",
            "`tool` is required with `mcp`",
        ),
        (
            "mcp without result",
            "  mcp: trakkt\n  tool: list_issues\n",
            "`result` is required with `mcp`",
        ),
        (
            "tool without mcp",
            "  url: https://api.example.com/x\n  tool: list_issues\n",
            "`tool` is only allowed with `mcp`",
        ),
        (
            "arguments without mcp",
            "  url: https://api.example.com/x\n  arguments: { team_key: KYO }\n",
            "`arguments` is only allowed with `mcp`",
        ),
        (
            "arguments not an object",
            "  mcp: trakkt\n  tool: list_issues\n  arguments: [1, 2]\n  result: { format: records }\n",
            "`arguments` must be a JSON object",
        ),
        (
            "mcp with datasource",
            "  datasource: warehouse\n  query: SELECT 1\n  mcp: trakkt\n  tool: list_issues\n  result: { format: records }\n",
            "`mcp` cannot be combined with `datasource`",
        ),
        (
            "mcp with query",
            "  query: SELECT 1\n  mcp: trakkt\n  tool: list_issues\n  result: { format: records }\n",
            "`mcp` cannot be combined with `query`",
        ),
        (
            "mcp with url",
            "  url: https://api.example.com/x\n  mcp: trakkt\n  tool: list_issues\n  result: { format: records }\n",
            "`mcp` cannot be combined with `url`",
        ),
        (
            "mcp with rows",
            "  rows: [{ x: A, y: 1 }]\n  mcp: trakkt\n  tool: list_issues\n  result: { format: records }\n",
            "`mcp` cannot be combined with `rows`",
        ),
        (
            "result with rows",
            "  rows: [{ x: A, y: 1 }]\n  result: { format: records }\n",
            "`result` is only allowed with `mcp` or `url`",
        ),
        (
            "result with datasource",
            "  datasource: warehouse\n  query: SELECT 1\n  result: { format: columns_rows }\n",
            "`result` is only allowed with `mcp` or `url`",
        ),
        (
            "result with no source",
            "  result: { format: records }\n",
            "`result` is only allowed with `mcp` or `url`",
        ),
        (
            "csv with path",
            "  url: https://api.example.com/export\n  result: { format: csv, path: results }\n",
            "`result.path` is not allowed with `result.format` `csv`",
        ),
    ];

    for (name, data, needle) in cases {
        let yaml = chart_yaml(data);
        let err = parse(&yaml).expect_err(name);
        assert!(
            matches!(err, ChartError::InvalidSpec(_)),
            "{name}: expected InvalidSpec, got {err:?}"
        );
        let message = err.to_string();
        assert!(
            message.contains(needle),
            "{name}: error {message:?} should mention {needle:?}"
        );
    }

    // A valid url + result and mcp + all fields parse.
    parse(&chart_yaml(
        "  url: https://api.example.com/x\n  result: { format: columns_rows }\n",
    ))
    .expect("url + result is valid");
    parse(&chart_yaml(
        "  mcp: trakkt\n  tool: list_issues\n  arguments: { team_key: KYO }\n  result: { format: records, path: results }\n",
    ))
    .expect("valid mcp source parses");
}

#[test]
fn named_sources_named_mcp_tool_arguments_result_stay_named_sources() {
    let yaml = r#"type: chart
version: 1
data:
  mcp:
    rows:
      - { k: "a", v: 1 }
  tool:
    rows:
      - { k: "b", v: 2 }
  arguments:
    rows:
      - { k: "c", v: 3 }
  result:
    rows:
      - { k: "d", v: 4 }
visualize:
  type: bar
  columns: k
  rows: v
"#;
    let parsed = parse(yaml).expect("named map parses");
    let component = match parsed {
        ChartMLSpec::Single(component) => *component,
        other => panic!("expected single component, got {other:?}"),
    };
    let chart = match component {
        Component::Chart(chart) => chart,
        other => panic!("expected chart, got {other:?}"),
    };
    let DataRef::NamedMap(map) = chart.data else {
        panic!("expected named map, got {:?}", chart.data);
    };
    assert_eq!(map.keys().cloned().collect::<Vec<_>>(), vec!["mcp", "tool", "arguments", "result"]);
    for (name, source) in &map {
        assert_eq!(source.rows.as_ref().map(Vec::len), Some(1), "{name}");
        assert!(source.mcp.is_none(), "{name} must not be an mcp source");
    }
}

// ── Cache key ────────────────────────────────────────────────────────────

fn mcp_inline(arguments: &str, result: &str) -> InlineData {
    parse_inline(&chart_yaml(&format!(
        "  mcp: trakkt\n  tool: list_issues\n  arguments: {arguments}\n  result: {result}\n"
    )))
}

#[test]
fn cache_key_covers_mcp_tool_arguments_and_result() {
    let base = mcp_inline("{ team_key: KYO, limit: 10 }", "{ format: records, path: results }");
    let same = mcp_inline("{ team_key: KYO, limit: 10 }", "{ format: records, path: results }");
    assert_eq!(Resolver::key_for(&base, None), Resolver::key_for(&same, None));

    let reordered = mcp_inline("{ limit: 10, team_key: KYO }", "{ format: records, path: results }");
    assert_eq!(
        Resolver::key_for(&base, None),
        Resolver::key_for(&reordered, None),
        "arguments key order must not affect the cache key"
    );

    let nested_a = mcp_inline("{ filter: { b: 2, a: 1 }, z: 3 }", "{ format: records, path: results }");
    let nested_b = mcp_inline("{ z: 3, filter: { a: 1, b: 2 } }", "{ format: records, path: results }");
    assert_eq!(
        Resolver::key_for(&nested_a, None),
        Resolver::key_for(&nested_b, None),
        "nested arguments key order must not affect the cache key"
    );

    let different_arguments = mcp_inline("{ team_key: KYO, limit: 11 }", "{ format: records, path: results }");
    assert_ne!(
        Resolver::key_for(&base, None),
        Resolver::key_for(&different_arguments, None),
        "arguments differ -> key differs"
    );

    let different_result = mcp_inline("{ team_key: KYO, limit: 10 }", "{ format: records, path: items }");
    assert_ne!(
        Resolver::key_for(&base, None),
        Resolver::key_for(&different_result, None),
        "result differs -> key differs"
    );

    let different_mcp = parse_inline(&chart_yaml(
        "  mcp: other\n  tool: list_issues\n  arguments: { team_key: KYO, limit: 10 }\n  result: { format: records, path: results }\n",
    ));
    assert_ne!(Resolver::key_for(&base, None), Resolver::key_for(&different_mcp, None));

    let different_tool = parse_inline(&chart_yaml(
        "  mcp: trakkt\n  tool: other_tool\n  arguments: { team_key: KYO, limit: 10 }\n  result: { format: records, path: results }\n",
    ));
    assert_ne!(Resolver::key_for(&base, None), Resolver::key_for(&different_tool, None));
}

// ── HTTP provider with result ────────────────────────────────────────────

async fn fetch_source(chartml: &ChartML, yaml: &str) -> Result<DataTable, ChartError> {
    let opts = RenderOptions::default();
    let fetched = chartml.fetch(yaml, &opts).await?;
    Ok(fetched.sources.get("source").expect("single source keyed source").clone())
}

#[tokio::test]
async fn http_url_without_result_keeps_guessing_wrapper_keys() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"results":[{"x":"A","y":10}]}"#)
                .insert_header("Content-Type", "application/json"),
        )
        .mount(&server)
        .await;

    let yaml = chart_yaml(&format!("  url: {}/data\n", server.uri()));
    let table = fetch_source(&ChartML::new(), &yaml).await.expect("fetch");
    assert_eq!(table.num_rows(), 1);
    assert_eq!(table.get_string(0, "x").as_deref(), Some("A"));
}

#[tokio::test]
async fn http_url_with_records_result_uses_explicit_path() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"payload":{"items":[{"x":"A","y":10},{"x":"B","y":20}]}}"#)
                .insert_header("Content-Type", "application/json"),
        )
        .mount(&server)
        .await;

    let with_result = chart_yaml(&format!(
        "  url: {}/data\n  result: {{ format: records, path: payload.items }}\n",
        server.uri()
    ));
    let table = fetch_source(&ChartML::new(), &with_result).await.expect("fetch");
    assert_eq!(table.num_rows(), 2);
    assert_eq!(table.get_string(1, "x").as_deref(), Some("B"));

    // The same response without `result` is not one of the guessed shapes,
    // so the HTTP provider's old behavior fails; `result` is what made it work.
    let without_result = chart_yaml(&format!("  url: {}/data\n", server.uri()));
    let err = fetch_source(&ChartML::new(), &without_result)
        .await
        .expect_err("wrapper payload is not guessed");
    assert!(err.to_string().contains("decode failed"), "{err}");
}

#[tokio::test]
async fn http_url_with_columns_rows_result() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"columns":[{"name":"x"},{"name":"y"}],"rows":[["A",10],["B",20]]}"#)
                .insert_header("Content-Type", "application/json"),
        )
        .mount(&server)
        .await;

    let yaml = chart_yaml(&format!(
        "  url: {}/data\n  result: {{ format: columns_rows }}\n",
        server.uri()
    ));
    let table = fetch_source(&ChartML::new(), &yaml).await.expect("fetch");
    assert_eq!(table.num_rows(), 2);
    assert_eq!(table.get_f64(1, "y"), Some(20.0));
}

#[tokio::test]
async fn http_url_with_csv_result() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("x,y\nA,10\nB,20\n")
                .insert_header("Content-Type", "text/csv"),
        )
        .mount(&server)
        .await;

    let yaml = chart_yaml(&format!(
        "  url: {}/data\n  result: {{ format: csv }}\n",
        server.uri()
    ));
    let table = fetch_source(&ChartML::new(), &yaml).await.expect("fetch");
    assert_eq!(table.num_rows(), 2);
    assert_eq!(table.get_string(0, "x").as_deref(), Some("A"));
    assert_eq!(table.get_f64(1, "y"), Some(20.0));
}

#[tokio::test]
async fn http_url_with_result_mismatch_reports_expected_and_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/data"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"results":[{"x":"A"}]}"#)
                .insert_header("Content-Type", "application/json"),
        )
        .mount(&server)
        .await;

    let yaml = chart_yaml(&format!(
        "  url: {}/data\n  result: {{ format: records }}\n",
        server.uri()
    ));
    let err = fetch_source(&ChartML::new(), &yaml)
        .await
        .expect_err("records without path rejects wrapper object");
    let message = err.to_string();
    assert!(message.contains("decode failed"), "{message}");
    assert!(message.contains("expected an array of objects"), "{message}");
    assert!(message.contains("found object"), "{message}");
}

// ── MCP routing and end to end ───────────────────────────────────────────

struct McpTestProvider {
    calls: Arc<AtomicUsize>,
    last_request: Arc<Mutex<Option<FetchRequest>>>,
}

impl McpTestProvider {
    fn new() -> (Self, Arc<AtomicUsize>, Arc<Mutex<Option<FetchRequest>>>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let last = Arc::new(Mutex::new(None));
        (
            Self { calls: calls.clone(), last_request: last.clone() },
            calls,
            last,
        )
    }
}

#[async_trait]
impl DataSourceProvider for McpTestProvider {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.last_request.lock().expect("request mutex") = Some(request.clone());
        let result = request.spec.result.as_ref().ok_or_else(|| {
            FetchError::DecodeFailed("mcp provider needs result".to_string())
        })?;
        let payload = json!({
            "results": [
                {"x": "A", "y": 10},
                {"x": "B", "y": 20}
            ]
        });
        Ok(FetchResult {
            data: decode_result(&payload, result)?,
            metadata: HashMap::new(),
        })
    }
}

const MCP_YAML: &str = "type: chart
version: 1
data:
  mcp: trakkt
  tool: list_issues
  arguments: { team_key: KYO }
  result: { format: records, path: results }
visualize:
  type: bar
  columns: x
  rows: y
";

#[tokio::test]
async fn mcp_block_routes_to_mcp_provider_and_passes_fields() {
    let (provider, calls, last_request) = McpTestProvider::new();
    let mut chartml = ChartML::new();
    chartml.register_provider("mcp", provider);
    let opts = RenderOptions::default();

    let fetched = chartml.fetch(MCP_YAML, &opts).await.expect("mcp fetch");
    let table = fetched.sources.get("source").expect("single source");
    assert_eq!(table.num_rows(), 2);
    assert_eq!(table.get_string(0, "x").as_deref(), Some("A"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let request = last_request
        .lock()
        .expect("request mutex")
        .clone()
        .expect("provider received request");
    assert_eq!(request.spec.mcp.as_deref(), Some("trakkt"));
    assert_eq!(request.spec.tool.as_deref(), Some("list_issues"));
    assert_eq!(request.spec.arguments, Some(json!({"team_key": "KYO"})));
    assert_eq!(request.spec.result.as_deref(), Some(&records_at("results")));

    let _ = chartml.fetch(MCP_YAML, &opts).await.expect("cached fetch");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "identical source is cached");
}

#[tokio::test]
async fn mcp_block_without_provider_fails_provider_not_found() {
    let chartml = ChartML::new();
    let err = chartml
        .fetch(MCP_YAML, &RenderOptions::default())
        .await
        .expect_err("no mcp provider");
    assert!(
        err.to_string().contains("no provider registered for kind 'mcp'"),
        "{err}"
    );
}
