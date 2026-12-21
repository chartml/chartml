//! CHA-60 end-to-end: an MCP source with a host-registered test provider
//! renders through the real renderer, joins an inline source in
//! `transform.sql`, and named sources named after descriptor keys render
//! exactly like any other named sources.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::resolver::{
    DataSourceProvider, FetchError, FetchRequest, FetchResult,
};
use chartml_core::{decode_result, ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use serde_json::{json, Value};

struct TestMcpProvider {
    payload: Value,
    calls: Arc<AtomicUsize>,
}

impl TestMcpProvider {
    fn new(payload: Value) -> (Self, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Self {
                payload,
                calls: calls.clone(),
            },
            calls,
        )
    }
}

#[async_trait]
impl DataSourceProvider for TestMcpProvider {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let result = request.spec.result.as_ref().ok_or_else(|| {
            FetchError::DecodeFailed("mcp source needs a result block".into())
        })?;
        let data = decode_result(&self.payload, result)?;
        Ok(FetchResult {
            data,
            metadata: HashMap::new(),
        })
    }
}

fn chartml_with_mcp(payload: Value) -> (ChartML, Arc<AtomicUsize>) {
    let mut chartml = ChartML::new();
    for chart_type in ["bar", "line", "area"] {
        chartml.register_renderer(chart_type, CartesianRenderer::new());
    }
    chartml.register_transform(DataFusionTransform);
    let (provider, calls) = TestMcpProvider::new(payload);
    chartml.register_provider("mcp", provider);
    (chartml, calls)
}

#[tokio::test]
async fn mcp_chart_renders_end_to_end() {
    let (chartml, calls) = chartml_with_mcp(json!({
        "results": [
            {"month": "Jan", "revenue": 10},
            {"month": "Feb", "revenue": 20}
        ]
    }));
    let yaml = r#"
type: chart
version: 1
title: Revenue by month
data:
  mcp: trakkt
  tool: list_issues
  arguments: { team_key: KYO }
  result: { format: records, path: results }
visualize:
  type: bar
  columns: month
  rows: revenue
"#;
    let opts = RenderOptions::default();
    let svg = chartml
        .render_to_svg_async(yaml, &opts)
        .await
        .expect("mcp chart renders");
    assert!(svg.contains("<svg"), "rendered SVG root: {svg}");
    assert!(svg.contains(r#"class="bar bar-rect""#), "rendered bars: {svg}");
    assert!(svg.contains("Jan"), "rendered category labels: {svg}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn mcp_source_joins_inline_source_in_transform_sql() {
    let (chartml, _calls) = chartml_with_mcp(json!({
        "results": [
            {"team": "KYO", "status": "open"},
            {"team": "KYO", "status": "open"},
            {"team": "KYO", "status": "done"}
        ]
    }));
    let yaml = r#"
type: chart
version: 1
title: Open issues against target
data:
  issues:
    mcp: trakkt
    tool: list_issues
    arguments: { team_key: KYO }
    result: { format: records, path: results }
  targets:
    rows:
      - { team: KYO, target: 2 }
transform:
  sql: "SELECT i.team, COUNT(*) AS open_count, t.target FROM issues i JOIN targets t ON i.team = t.team GROUP BY i.team, t.target"
visualize:
  type: bar
  columns: team
  rows: open_count
"#;
    let opts = RenderOptions::default();
    let fetched = chartml.fetch(yaml, &opts).await.expect("fetch");
    let prepared = chartml.transform(fetched, &opts).await.expect("sql join transforms");
    assert_eq!(prepared.data.num_rows(), 1);
    assert_eq!(prepared.data.get_f64(0, "open_count"), Some(3.0));
    assert_eq!(prepared.data.get_f64(0, "target"), Some(2.0));
    let svg = chartml
        .render_prepared_to_svg(&prepared, &opts)
        .expect("render prepared join");
    assert!(svg.contains(r#"class="bar bar-rect""#), "rendered bars: {svg}");
}

#[tokio::test]
async fn mcp_chart_without_provider_fails_with_provider_not_found() {
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CartesianRenderer::new());
    let yaml = r#"
type: chart
version: 1
data:
  mcp: trakkt
  tool: list_issues
  result: { format: records, path: results }
visualize:
  type: bar
  columns: month
  rows: revenue
"#;
    let opts = RenderOptions::default();
    let err = chartml
        .fetch(yaml, &opts)
        .await
        .expect_err("no mcp provider is registered");
    assert!(
        err.to_string().contains("no provider registered for kind 'mcp'"),
        "expected ProviderNotFound for mcp, got: {err}"
    );
}

#[tokio::test]
async fn named_sources_named_after_descriptor_keys_render_like_ordinary_sources() {
    fn chart_yaml(names: [&str; 4]) -> String {
        let [mcp, tool, arguments, result] = names;
        format!(
"type: chart
version: 1
title: Named keys
data:
  {mcp}:
    rows:
      - {{ k: A, v: 1 }}
  {tool}:
    rows:
      - {{ k: A, v: 2 }}
  {arguments}:
    rows:
      - {{ k: A, v: 3 }}
  {result}:
    rows:
      - {{ k: A, v: 4 }}
transform:
  sql: \"SELECT a.k AS k, a.v + b.v + c.v + d.v AS total FROM {mcp} a JOIN {tool} b ON a.k = b.k JOIN {arguments} c ON a.k = c.k JOIN {result} d ON a.k = d.k\"
visualize:
  type: bar
  columns: k
  rows: total
"
        )
    }

    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CartesianRenderer::new());
    chartml.register_transform(DataFusionTransform);
    let opts = RenderOptions::default();

    let reserved = chartml
        .render_to_svg_async(&chart_yaml(["mcp", "tool", "arguments", "result"]), &opts)
        .await
        .expect("named sources named after descriptor keys render");
    let ordinary = chartml
        .render_to_svg_async(&chart_yaml(["s1", "s2", "s3", "s4"]), &opts)
        .await
        .expect("ordinary named sources render");
    assert_eq!(reserved, ordinary, "named-source rendering must be unchanged");
}
