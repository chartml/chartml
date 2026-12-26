//! The resolver's in-flight entry lasts as long as somebody is waiting for it:
//! a dropped fetch leaves nothing behind for a later caller to be answered
//! with, and takes nothing from a caller that is still waiting.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chartml_core::data::{DataTable, Row};
use chartml_core::element::{ChartElement, ViewBox};
use chartml_core::error::ChartError;
use chartml_core::plugin::{ChartConfig, ChartRenderer};
use chartml_core::resolver::{
    DataSourceProvider, FetchError, FetchRequest, FetchResult, Resolver,
};
use chartml_core::spec::InlineData;
use chartml_core::{ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use futures::poll;
use serde_json::json;
use tokio::sync::Semaphore;

fn table() -> DataTable {
    let row: Row = [("team".to_string(), json!("red")), ("n".to_string(), json!(1))]
        .into_iter()
        .collect();
    DataTable::from_rows(&[row]).expect("a table")
}

fn ok() -> Result<FetchResult, FetchError> {
    Ok(FetchResult {
        data: table(),
        metadata: HashMap::new(),
    })
}

/// Holds every call until the test releases one, and counts them.
struct Held {
    release: Arc<Semaphore>,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl DataSourceProvider for Held {
    async fn fetch(&self, _request: FetchRequest) -> Result<FetchResult, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.release.acquire().await.expect("open").forget();
        ok()
    }
}

fn held_resolver() -> (chartml_core::resolver::ResolverRef, Arc<Semaphore>, Arc<AtomicUsize>) {
    let release = Arc::new(Semaphore::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let resolver = ChartML::new().resolver();
    resolver.register_provider(
        "mcp",
        Arc::new(Held {
            release: release.clone(),
            calls: calls.clone(),
        }),
    );
    (resolver, release, calls)
}

fn request() -> (u64, FetchRequest) {
    let spec = InlineData {
        mcp: Some("trakkt".into()),
        tool: Some("list".into()),
        ..Default::default()
    };
    let key = Resolver::key_for(&spec, None);
    let request = FetchRequest {
        source_name: None,
        spec,
        cache: None,
        headers: HashMap::new(),
        namespace: None,
        cancel_token: None,
    };
    (key, request)
}

/// Refuses until signed in. `sizes` answers after `leads`.
struct SignIn(Arc<AtomicBool>);

#[async_trait]
impl DataSourceProvider for SignIn {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError> {
        let signed_in = self.0.load(Ordering::SeqCst);
        let delay = if request.spec.tool.as_deref() == Some("sizes") { 20 } else { 5 };
        tokio::time::sleep(Duration::from_millis(delay)).await;
        if signed_in {
            ok()
        } else {
            Err(FetchError::Other("Sign in to Trakkt".to_string()))
        }
    }
}

struct Bar;

impl ChartRenderer for Bar {
    fn render(&self, _data: &DataTable, _config: &ChartConfig) -> Result<ChartElement, ChartError> {
        Ok(ChartElement::Svg {
            viewbox: ViewBox::new(0.0, 0.0, 800.0, 400.0),
            width: Some(800.0),
            height: Some(400.0),
            class: "bar".to_string(),
            children: vec![],
        })
    }
}

/// The first failure drops the other source's fetch. The retry after signing
/// in must not be answered with what that dropped fetch was told before.
#[tokio::test]
async fn a_retry_after_signing_in_succeeds_the_first_time() {
    let signed_in = Arc::new(AtomicBool::new(false));
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", Bar);
    chartml.register_transform(DataFusionTransform);
    chartml.register_provider("mcp", SignIn(signed_in.clone()));
    let yaml = "type: chart\nversion: 1\ndata:\n  leads: { mcp: trakkt, tool: leads, result: { format: records } }\n  sizes: { mcp: trakkt, tool: sizes, result: { format: records } }\ntransform:\n  sql: SELECT l.team, l.n FROM leads l JOIN sizes s USING (team)\nvisualize:\n  type: bar\n  columns: team\n  rows: n\n";

    let refused = chartml
        .render_to_svg_async(yaml, &RenderOptions::default())
        .await
        .expect_err("not signed in");
    assert!(refused.to_string().contains("'leads'"), "{refused}");

    signed_in.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(40)).await;
    chartml
        .render_to_svg_async(yaml, &RenderOptions::default())
        .await
        .expect("the first retry");
}

#[tokio::test]
async fn a_fetch_nobody_waits_for_is_not_kept() {
    let (resolver, release, calls) = held_resolver();
    {
        let (key, request) = request();
        let mut only = pin!(resolver.fetch(key, request));
        assert!(poll!(only.as_mut()).is_pending());
    }
    release.add_permits(2);
    let (key, request) = request();
    resolver.fetch(key, request).await.expect("answered");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "a new request");
}

#[tokio::test]
async fn a_dropped_waiter_leaves_the_request_to_the_others() {
    let (resolver, release, calls) = held_resolver();
    let (key, first_request) = request();
    let mut staying = pin!(resolver.fetch(key, request().1));
    {
        let mut leaving = pin!(resolver.fetch(key, first_request));
        assert!(poll!(leaving.as_mut()).is_pending());
        assert!(poll!(staying.as_mut()).is_pending());
    }
    // A later caller still joins the request that is being waited for.
    let mut later = pin!(resolver.fetch(key, request().1));
    assert!(poll!(later.as_mut()).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    release.add_permits(2);
    staying.await.expect("answered");
    later.await.expect("answered");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// A waiter that finishes late must not remove the request a newer caller
/// started under the same key.
#[tokio::test]
async fn a_late_waiter_leaves_a_newer_request_in_place() {
    let (resolver, release, calls) = held_resolver();
    let (key, first_request) = request();
    let mut early = pin!(resolver.fetch(key, first_request));
    let mut late = pin!(resolver.fetch(key, request().1));
    assert!(poll!(early.as_mut()).is_pending());
    assert!(poll!(late.as_mut()).is_pending());
    release.add_permits(1);
    early.await.expect("answered");

    resolver.invalidate(key).await;
    let mut newer = pin!(resolver.fetch(key, request().1));
    assert!(poll!(newer.as_mut()).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    late.await.expect("answered");
    let mut joining = pin!(resolver.fetch(key, request().1));
    assert!(poll!(joining.as_mut()).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 2, "the newer request is still shared");
}
