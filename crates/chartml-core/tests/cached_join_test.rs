//! A transform over several named sources gets every source's table,
//! whether the resolver fetched it or served it from a cache, and callers that
//! arrive while the persistent cache is still being opened wait for it.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chartml_core::data::{DataTable, Row};
use chartml_core::element::{ChartElement, ViewBox};
use chartml_core::error::ChartError;
use chartml_core::plugin::{ChartConfig, ChartRenderer};
use chartml_core::resolver::{
    CacheBackend, CacheBackendRef, DataSourceProvider, FetchError, FetchRequest, FetchResult,
    MemoryBackend,
};
use chartml_core::{ChartML, RenderOptions, ResultFormat, ResultSpec};
use chartml_datafusion::DataFusionTransform;
use serde_json::json;
use tokio::sync::Semaphore;

/// What the last render received.
type Captured = Arc<Mutex<Option<DataTable>>>;

struct CapturingRenderer(Captured);

impl ChartRenderer for CapturingRenderer {
    fn render(&self, data: &DataTable, _config: &ChartConfig) -> Result<ChartElement, ChartError> {
        *self.0.lock().expect("captured") = Some(data.clone());
        Ok(ChartElement::Svg {
            viewbox: ViewBox::new(0.0, 0.0, 800.0, 400.0),
            width: Some(800.0),
            height: Some(400.0),
            class: "captured".to_string(),
            children: vec![],
        })
    }
}

/// `{team, <column>}` rows.
fn team_rows(column: &str) -> DataTable {
    let rows: Vec<Row> = [("red", 1.0), ("blue", 2.0)]
        .iter()
        .map(|(team, n)| {
            [("team".to_string(), json!(team)), (column.to_string(), json!(n))]
                .into_iter()
                .collect()
        })
        .collect();
    DataTable::from_rows(&rows).expect("rows build a table")
}

/// Answers for whichever column the query or tool names, and counts the calls.
struct ByRequest {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl DataSourceProvider for ByRequest {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let asked = request.spec.query.as_deref().or(request.spec.tool.as_deref());
        let column = if asked.is_some_and(|a| a.contains("lead")) { "leads" } else { "size" };
        Ok(FetchResult {
            data: team_rows(column),
            metadata: HashMap::new(),
        })
    }
}

const DATABASE_LEADS: &str = "{ datasource: warehouse, query: \"SELECT team, leads\" }";
const DATABASE_SIZES: &str = "{ datasource: warehouse, query: \"SELECT team, size\" }";
const MCP_SIZES: &str = "{ mcp: trakkt, tool: sizes, result: { format: records } }";
const MCP_LEADS: &str = "{ mcp: trakkt, tool: leads, result: { format: records } }";

/// The pairs of sources every case runs with.
const PAIRS: [(&str, &str); 3] = [
    (DATABASE_LEADS, DATABASE_SIZES),
    (DATABASE_LEADS, MCP_SIZES),
    (MCP_LEADS, MCP_SIZES),
];

struct Page {
    chartml: ChartML,
    captured: Captured,
    calls: Arc<AtomicUsize>,
}

/// A `ChartML` as a freshly opened page has it: an empty memory cache.
/// Provider calls for `leads` and `size` are counted together.
fn page() -> Page {
    let captured: Captured = Arc::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CapturingRenderer(captured.clone()));
    chartml.register_transform(DataFusionTransform);
    chartml.register_provider("datasource", ByRequest { calls: calls.clone() });
    chartml.register_provider("mcp", ByRequest { calls: calls.clone() });
    Page { chartml, captured, calls }
}

fn join_chart(leads: &str, sizes: &str) -> String {
    format!(
        "type: chart\nversion: 1\ndata:\n  leads: {leads}\n  sizes: {sizes}\ntransform:\n  sql: |\n    SELECT l.team, l.leads, s.size FROM leads l JOIN sizes s USING (team) ORDER BY l.team\nvisualize:\n  type: bar\n  columns: team\n  rows: leads\n"
    )
}

/// One visit: render the chart and check the joined table reached the renderer.
async fn visit(page: &Page, yaml: &str) {
    *page.captured.lock().expect("captured") = None;
    page.chartml
        .render_to_svg_async(yaml, &RenderOptions::default())
        .await
        .unwrap_or_else(|e| panic!("render failed: {e}\n{yaml}"));
    let captured = page.captured.lock().expect("captured");
    let table = captured.as_ref().expect("the renderer received data");
    assert_eq!(table.num_rows(), 2, "{yaml}");
    for column in ["team", "leads", "size"] {
        assert!(table.to_rows()[0].contains_key(column), "no {column}: {yaml}");
    }
}

#[tokio::test]
async fn a_join_is_served_from_the_memory_cache() {
    for (leads, sizes) in PAIRS {
        let yaml = join_chart(leads, sizes);
        let page = page();
        visit(&page, &yaml).await;
        visit(&page, &yaml).await;
        assert_eq!(page.calls.load(Ordering::SeqCst), 2, "one call per source: {yaml}");
    }
}

#[tokio::test]
async fn a_join_is_served_from_the_persistent_cache() {
    for (leads, sizes) in PAIRS {
        let yaml = join_chart(leads, sizes);
        let stored: CacheBackendRef = Arc::new(MemoryBackend::new());

        let first = page();
        first.chartml.resolver().set_persistent_cache(stored.clone());
        visit(&first, &yaml).await;

        let second = page();
        second.chartml.resolver().set_persistent_cache(stored.clone());
        visit(&second, &yaml).await;
        assert_eq!(second.calls.load(Ordering::SeqCst), 0, "{yaml}");
    }
}

/// Renders a chart of `leads` alone, which puts that source in the cache.
async fn cache_leads(page: &Page, leads: &str) {
    let alone = format!(
        "type: chart\nversion: 1\ndata: {leads}\nvisualize:\n  type: bar\n  columns: team\n  rows: leads\n"
    );
    page.chartml
        .render_to_svg_async(&alone, &RenderOptions::default())
        .await
        .expect("the single-source chart renders");
}

#[tokio::test]
async fn a_join_of_a_source_in_the_memory_cache_and_a_fresh_one() {
    for (leads, sizes) in PAIRS {
        let page = page();
        cache_leads(&page, leads).await;

        visit(&page, &join_chart(leads, sizes)).await;
        assert_eq!(page.calls.load(Ordering::SeqCst), 2, "one call per source: {leads} {sizes}");
    }
}

#[tokio::test]
async fn a_join_of_a_source_in_the_persistent_cache_and_a_fresh_one() {
    for (leads, sizes) in PAIRS {
        let stored: CacheBackendRef = Arc::new(MemoryBackend::new());
        let first = page();
        first.chartml.resolver().set_persistent_cache(stored.clone());
        cache_leads(&first, leads).await;

        let second = page();
        second.chartml.resolver().set_persistent_cache(stored.clone());
        visit(&second, &join_chart(leads, sizes)).await;
        assert_eq!(second.calls.load(Ordering::SeqCst), 1, "only sizes: {leads} {sizes}");
    }
}

/// Opens `stored` as the persistent cache after a delay, as IndexedDB does,
/// and counts the opens.
fn open_slowly(page: &Page, stored: Arc<MemoryBackend>, opens: Arc<AtomicUsize>) {
    page.chartml.resolver().set_persistent_cache_factory(move || async move {
        opens.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(stored as CacheBackendRef)
    });
}

#[tokio::test]
async fn concurrent_first_callers_wait_for_the_persistent_cache() {
    for (leads, sizes) in PAIRS {
        let yaml = join_chart(leads, sizes);
        let stored = Arc::new(MemoryBackend::new());
        let opens = Arc::new(AtomicUsize::new(0));

        // The two sources of one chart are the two concurrent first callers.
        let first = page();
        open_slowly(&first, stored.clone(), opens.clone());
        visit(&first, &yaml).await;
        assert_eq!(opens.load(Ordering::SeqCst), 1, "opened once: {yaml}");

        // Both were written, so the next page reads both and calls nothing.
        let second = page();
        open_slowly(&second, stored.clone(), opens.clone());
        visit(&second, &yaml).await;
        assert_eq!(second.calls.load(Ordering::SeqCst), 0, "both written: {yaml}");

        // Both read it on a page that is still opening it.
        let third = page();
        open_slowly(&third, stored.clone(), opens.clone());
        visit(&third, &yaml).await;
        assert_eq!(third.calls.load(Ordering::SeqCst), 0, "both read: {yaml}");
    }
}

#[tokio::test]
async fn a_dropped_first_caller_leaves_the_persistent_cache_opening() {
    let yaml = join_chart(DATABASE_LEADS, MCP_SIZES);
    let stored = Arc::new(MemoryBackend::new());
    let opens = Arc::new(AtomicUsize::new(0));
    let page = page();
    // The cache stays closed until the test lets it open, so the first render
    // cannot finish however late the machine runs it.
    let gate = Arc::new(Semaphore::new(0));
    let (cache, counted, closed) = (stored.clone(), opens.clone(), gate.clone());
    page.chartml.resolver().set_persistent_cache_factory(move || async move {
        counted.fetch_add(1, Ordering::SeqCst);
        closed.acquire().await.expect("the gate stays").forget();
        Some(cache as CacheBackendRef)
    });

    // The first render is abandoned while the cache is opening.
    let abandoned = tokio::time::timeout(
        Duration::from_millis(5),
        page.chartml.render_to_svg_async(&yaml, &RenderOptions::default()),
    )
    .await;
    assert!(abandoned.is_err(), "the cache was still opening");

    gate.add_permits(1);
    visit(&page, &yaml).await;
    let entry = stored
        .get(chartml_core::resolver::Resolver::key_for(&mcp_sizes(), None))
        .await;
    assert!(entry.is_some(), "the cache was opened and written");
    assert_eq!(opens.load(Ordering::SeqCst), 1);
}

fn mcp_sizes() -> chartml_core::spec::InlineData {
    chartml_core::spec::InlineData {
        mcp: Some("trakkt".into()),
        tool: Some("sizes".into()),
        result: Some(Box::new(ResultSpec { format: ResultFormat::Records, path: None })),
        ..Default::default()
    }
}
