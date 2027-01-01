//! Phase 4 browser integration tests for [`chartml_leptos::ChartMLChart`].
//!
//! Each test mounts a `ChartMLChart` against a freshly-created `<div>`,
//! exercises the resolver-side wiring against a `RecordingProvider` that
//! counts inbound calls, and asserts on either the rendered DOM or the
//! provider's recorded state.
//!
//! These tests are browser-only — they use `web_sys::Document`, real
//! `setTimeout`-based sleeps, and the live browser visibility API. Native
//! `cargo test` runs compile this file as an empty module via the
//! top-level `cfg(target_arch = "wasm32")` gate.
//!
//! Drive with: `wasm-pack test --firefox --headless -p chartml-leptos`.
//! (Chrome / Safari work too if their headless drivers are available.)
//!
//! ## Why imperative DOM polling instead of `<Suspense>` assertions
//!
//! `ChartMLChart` drives its loading / error state through plain
//! `RwSignal`s rather than a `<Suspense>` boundary because Leptos 0.8's
//! `Resource` requires `Send` futures and the chartml resolver is `?Send`
//! on `wasm32-unknown-unknown` (its inflight `Shared<LocalBoxFuture<...>>`
//! map is single-threaded). We assert on the same DOM nodes either path
//! produces — `.chartml-loading`, `.chartml-error`, and `.chartml-svg-host`
//! — so the tests don't depend on which control-flow primitive renders
//! them.

#![cfg(target_arch = "wasm32")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chartml_chart_cartesian::CartesianRenderer;
use chartml_chart_metric::MetricRenderer;
use chartml_core::data::DataTable;
use chartml_core::resolver::{DataSourceProvider, FetchError, FetchRequest, FetchResult};
use chartml_core::ChartML;
use chartml_leptos::{ChartError, ChartMLChart, ChartMLRef, ErrorRenderer, ProviderRef};
use leptos::prelude::*;
use serde_json::json;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

// ── Test fixtures ────────────────────────────────────────────────────────

/// `DataSourceProvider` impl that records every inbound `fetch` call so
/// tests can assert "this fired N times" without scraping logs. Returns a
/// fixed table cloned from the constructor; the `fail_first` knob makes
/// the first N calls fail with `FetchError::QueryFailed`, used by
/// `test_chart_shows_error_state` to inject a transient failure that the
/// retry button can clear.
///
/// State lives behind `Arc<Mutex<...>>` because `DataSourceProvider` is
/// declared `Send + Sync` on every target — the trait bound holds even on
/// `wasm32-unknown-unknown`. `std::sync::Mutex` works fine on
/// single-threaded WASM (lock acquisition is a no-op when no contention is
/// possible).
#[derive(Clone)]
struct RecordingProvider {
    table: DataTable,
    calls: Arc<Mutex<u32>>,
    fail_first: Option<u32>,
    /// Artificial latency before the fetch resolves. Real providers always
    /// take at least a network round trip; a non-zero delay lets a test
    /// observe the in-flight `.chartml-loading` marker instead of racing an
    /// already-resolved fetch.
    delay_ms: u32,
}

impl RecordingProvider {
    fn new(table: DataTable) -> Self {
        Self {
            table,
            calls: Arc::new(Mutex::new(0)),
            fail_first: None,
            delay_ms: 0,
        }
    }

    fn fail_first(mut self, n: u32) -> Self {
        self.fail_first = Some(n);
        self
    }

    fn with_delay(mut self, ms: u32) -> Self {
        self.delay_ms = ms;
        self
    }

    fn calls_handle(&self) -> Arc<Mutex<u32>> {
        self.calls.clone()
    }
}

#[async_trait(?Send)]
impl DataSourceProvider for RecordingProvider {
    async fn fetch(&self, _request: FetchRequest) -> Result<FetchResult, FetchError> {
        if self.delay_ms > 0 {
            gloo_timers::future::TimeoutFuture::new(self.delay_ms).await;
        }
        let prev = {
            let mut c = self
                .calls
                .lock()
                .expect("provider call counter mutex should not be poisoned");
            let prev = *c;
            *c = c.checked_add(1).unwrap_or(u32::MAX);
            prev
        };
        if let Some(threshold) = self.fail_first {
            if prev < threshold {
                return Err(FetchError::QueryFailed(format!(
                    "synthetic transient failure {} (provider 'recording')",
                    prev + 1,
                )));
            }
        }
        Ok(FetchResult {
            data: self.table.clone(),
            metadata: HashMap::new(),
        })
    }
}

fn sample_table() -> DataTable {
    DataTable::from_rows(&[
        [
            ("month".to_string(), json!("Jan")),
            ("revenue".to_string(), json!(100.0)),
        ]
        .into_iter()
        .collect(),
        [
            ("month".to_string(), json!("Feb")),
            ("revenue".to_string(), json!(200.0)),
        ]
        .into_iter()
        .collect(),
        [
            ("month".to_string(), json!("Mar")),
            ("revenue".to_string(), json!(300.0)),
        ]
        .into_iter()
        .collect(),
    ])
    .expect("build sample table")
}

/// Spec that routes through the registered `"datasource"` provider. The
/// resolver short-circuits via the inline provider when `rows:` is set, so
/// the spec MUST omit `rows` and use the `datasource` shape so our recorder
/// fires.
fn datasource_spec() -> &'static str {
    r#"
type: chart
version: 1
data:
  datasource: recording
  query: SELECT month, revenue FROM sales
visualize:
  type: bar
  columns: month
  rows: revenue
"#
}

/// Variant with `cache.autoRefresh: true` and a sub-second TTL. Tests that
/// poke the auto-refresh loop assert against this spec.
fn datasource_spec_auto_refresh() -> &'static str {
    r#"
type: chart
version: 1
data:
  datasource: recording
  query: SELECT month, revenue FROM sales
  cache:
    ttl: 1s
    autoRefresh: true
visualize:
  type: bar
  columns: month
  rows: revenue
"#
}

/// Build a `ChartMLRef` with the cartesian renderer registered (`bar` /
/// `line` route through it) so the SVG render stage doesn't fail with
/// `UnknownChartType`.
fn build_chartml() -> ChartMLRef {
    let mut c = ChartML::new();
    c.register_renderer("bar", CartesianRenderer::new());
    c.register_renderer("metric", MetricRenderer::new());
    ChartMLRef::new(c)
}

/// Browser test document; panics with a clear message when the harness has
/// no DOM (these tests must run under `wasm-bindgen-test` in a browser).
fn browser_document() -> web_sys::Document {
    web_sys::window()
        .expect("browser tests require a window")
        .document()
        .expect("browser tests require a document")
}

/// Build a fresh `<div>` appended to `document.body`, sized so the
/// container's `client_width` resolves to a non-zero value (the chart
/// pipeline gates rendering on `width > 0`).
fn fresh_mount_root() -> web_sys::HtmlDivElement {
    let document = browser_document();
    let div = document
        .create_element("div")
        .expect("create the mount-root div");
    div.set_attribute("style", "width: 800px; height: 400px;")
        .expect("size the mount root so it has a non-zero client width");
    document
        .body()
        .expect("browser tests require a document body")
        .append_child(&div)
        .expect("append the mount root to the document body");
    div.dyn_into::<web_sys::HtmlDivElement>()
        .expect("created element is an HtmlDivElement")
}

/// Sleep that yields back to the JS event loop so `spawn_local` futures
/// scheduled on the microtask queue actually run between assertions. 50ms
/// is empirically enough for the fetch + transform + render pipeline to
/// settle on every browser the workspace exercises (firefox / chromium).
async fn yield_to_event_loop(ms: u32) {
    gloo_timers::future::TimeoutFuture::new(ms).await;
}

/// Find the `<div class="chartml-svg-host">` descendant of `root` and
/// return it once `inner_html` is non-empty. Returns `None` while the
/// chart is still in its loading state OR before the host node has been
/// rendered. Used by every test that needs to assert "the chart actually
/// rendered something".
fn rendered_svg_host(root: &web_sys::Element) -> Option<web_sys::Element> {
    let host = root.query_selector(".chartml-svg-host").ok().flatten()?;
    if host.inner_html().is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Mount `ChartMLChart` into `root` with the supplied provider and YAML.
/// Returns the `UnmountHandle` so the caller can dispose the component on
/// test teardown (preventing reactive owners from leaking across tests).
fn mount_chart_with_provider(
    root: &web_sys::HtmlDivElement,
    chartml: ChartMLRef,
    provider: ProviderRef,
    yaml: &'static str,
) -> leptos::mount::UnmountHandle<
    <leptos::tachys::view::any_view::AnyView as leptos::tachys::view::Render>::State,
> {
    let parent: web_sys::HtmlElement = root.clone().into();
    let spec = RwSignal::new(yaml.to_string());
    leptos::mount::mount_to(parent, move || {
        let chartml = chartml.clone();
        let provider = provider.clone();
        view! {
            <ChartMLChart
                spec=Signal::derive(move || spec.get())
                chartml=chartml
                provider=provider
            />
        }
        .into_any()
    })
}

/// Variant of `mount_chart_with_provider` that also threads a
/// `refresh_trigger` signal through the new prop. Returns the
/// `UnmountHandle` AND the `RwSignal<u32>` the test can bump to drive
/// imperative refreshes.
fn mount_chart_with_refresh_trigger(
    root: &web_sys::HtmlDivElement,
    chartml: ChartMLRef,
    provider: ProviderRef,
    yaml: &'static str,
) -> (
    leptos::mount::UnmountHandle<
        <leptos::tachys::view::any_view::AnyView as leptos::tachys::view::Render>::State,
    >,
    RwSignal<u32>,
) {
    let parent: web_sys::HtmlElement = root.clone().into();
    let spec = RwSignal::new(yaml.to_string());
    let refresh = RwSignal::new(0_u32);
    let handle = leptos::mount::mount_to(parent, move || {
        let chartml = chartml.clone();
        let provider = provider.clone();
        view! {
            <ChartMLChart
                spec=Signal::derive(move || spec.get())
                chartml=chartml
                provider=provider
                refresh_trigger=Signal::derive(move || refresh.get())
            />
        }
        .into_any()
    });
    (handle, refresh)
}

// ── Tests ─────────────────────────────────────────────────────────────────

/// Provider receives the fetch + the rendered SVG appears under
/// `.chartml-svg-host`. Smoke test for the entire wiring.
#[wasm_bindgen_test]
async fn test_chart_fetches_via_provider() {
    let root = fresh_mount_root();
    let provider = RecordingProvider::new(sample_table());
    let calls = provider.calls_handle();
    let provider_ref: ProviderRef = Arc::new(provider);

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec(),
    );

    // Allow the resize observer + spawn_local fetch + transform + render
    // to settle. 200ms is well above the 200ms resize debounce ChartMLChart
    // applies after the initial measurement (the initial measurement is
    // un-debounced, so 200ms is comfortable headroom).
    yield_to_event_loop(250).await;

    let host = rendered_svg_host(&root).expect("svg host should be populated");
    assert!(
        host.inner_html().contains("<svg"),
        "rendered host must contain SVG markup, got: {}",
        host.inner_html().chars().take(120).collect::<String>(),
    );
    assert_eq!(
        *calls.lock().expect("provider call counter mutex should not be poisoned"),
        1,
        "provider must be called exactly once for the initial fetch",
    );
}

/// Loading state mounts a `.chartml-loading` indicator before the async
/// fetch resolves. We snapshot the DOM immediately after mount and assert
/// the loading marker is present, then wait for resolution and assert it's
/// gone.
#[wasm_bindgen_test]
async fn test_chart_shows_loading_state() {
    let root = fresh_mount_root();
    // Hold the fetch open long enough that the initial observation happens
    // while the request is genuinely in flight.
    let provider = RecordingProvider::new(sample_table()).with_delay(100);
    let provider_ref: ProviderRef = Arc::new(provider);

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec(),
    );

    // The async fetch hasn't completed yet — we should see the loading
    // marker. Yield only one microtask tick so the resize observer has
    // measured but the spawn_local fetch hasn't resolved.
    yield_to_event_loop(0).await;
    let loading_present = root
        .query_selector(".chartml-loading")
        .expect("query_selector accepts a static selector")
        .is_some();
    assert!(
        loading_present,
        "loading marker must be present immediately after mount",
    );

    // Wait for the 100ms fetch + transform + render. Loading marker should
    // clear; 500ms leaves headroom for a slow shared CI runner.
    yield_to_event_loop(500).await;
    assert!(
        root
            .query_selector(".chartml-loading")
            .expect("query_selector accepts a static selector")
            .is_none(),
        "loading marker must clear after the async pipeline resolves",
    );
}

/// Failed fetch surfaces `.chartml-error` containing a Retry button. Click
/// the button → provider gets called again → after the second call the
/// error clears and the chart renders.
#[wasm_bindgen_test]
async fn test_chart_shows_error_state_with_retry() {
    let root = fresh_mount_root();
    // Fail the first call, succeed on the second.
    let provider = RecordingProvider::new(sample_table()).fail_first(1);
    let calls = provider.calls_handle();
    let provider_ref: ProviderRef = Arc::new(provider);

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec(),
    );

    yield_to_event_loop(250).await;

    // First-attempt failure: error region must be present, retry button
    // must exist, no SVG host yet.
    let error_div = root
        .query_selector(".chartml-error")
        .expect("query_selector accepts a static selector")
        .expect("error region must be present after the first failed fetch");
    assert!(
        rendered_svg_host(&root).is_none(),
        "no SVG host should be populated while the chart is in the error state",
    );
    assert_eq!(
        *calls
            .lock()
            .expect("provider call counter mutex should not be poisoned"),
        1,
        "provider was called once before retry"
    );

    let retry_button = error_div
        .query_selector(".chartml-retry-button")
        .expect("query_selector accepts a static selector")
        .expect("retry button must exist inside the error region");
    let html_button: web_sys::HtmlElement = retry_button
        .dyn_into::<web_sys::HtmlElement>()
        .expect("button is an HTMLElement");
    html_button.click();

    yield_to_event_loop(250).await;

    assert_eq!(
        *calls.lock().expect("provider call counter mutex should not be poisoned"),
        2,
        "retry button click must trigger a second provider fetch",
    );
    assert!(
        root
            .query_selector(".chartml-error")
            .expect("query_selector accepts a static selector")
            .is_none(),
        "error region must clear after a successful retry",
    );
    assert!(
        rendered_svg_host(&root).is_some(),
        "SVG host must be populated after the retry succeeds",
    );
}

/// Mount a chart that has an `error_view`.
fn mount_chart_with_error_view(
    root: &web_sys::HtmlDivElement,
    provider: ProviderRef,
    error_view: ErrorRenderer,
) -> leptos::mount::UnmountHandle<
    <leptos::tachys::view::any_view::AnyView as leptos::tachys::view::Render>::State,
> {
    let chartml = build_chartml();
    leptos::mount::mount_to(root.clone().into(), move || {
        view! {
            <ChartMLChart
                spec=Signal::derive(|| datasource_spec().to_string())
                chartml=chartml.clone()
                provider=provider.clone()
                error_view=error_view.clone()
            />
        }
        .into_any()
    })
}

fn always_failing_provider() -> ProviderRef {
    Arc::new(RecordingProvider::new(sample_table()).fail_first(u32::MAX))
}

fn find(root: &web_sys::Element, selector: &str) -> Option<web_sys::Element> {
    root.query_selector(selector).expect("a static selector")
}

/// An `error_view` returning `None` leaves ChartML's error block exactly as a
/// chart without the prop draws it, and is told the text that block shows.
#[wasm_bindgen_test]
async fn test_error_view_returning_none_keeps_the_error_block() {
    let plain = fresh_mount_root();
    let _plain = mount_chart_with_provider(
        &plain,
        build_chartml(),
        always_failing_provider(),
        datasource_spec(),
    );

    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let messages = told.clone();
    let declined = fresh_mount_root();
    let _declined = mount_chart_with_error_view(
        &declined,
        always_failing_provider(),
        Arc::new(move |error: ChartError| {
            messages.lock().expect("messages").push(error.message);
            None
        }),
    );

    yield_to_event_loop(250).await;

    let expected = find(&plain, ".chartml-error").expect("the plain chart failed");
    let actual = find(&declined, ".chartml-error").expect("the error block is kept");
    assert_eq!(actual.outer_html(), expected.outer_html());
    let shown = find(&actual, "p").and_then(|p| p.text_content()).expect("a message");
    assert_eq!(*told.lock().expect("messages"), vec![shown]);
}

/// A view from `error_view` replaces the whole error block; its retry fetches
/// again, and the success that follows removes it.
#[wasm_bindgen_test]
async fn test_error_view_replaces_the_error_block_and_retries() {
    let root = fresh_mount_root();
    let provider = RecordingProvider::new(sample_table()).fail_first(1);
    let calls = provider.calls_handle();
    let _handle = mount_chart_with_error_view(
        &root,
        Arc::new(provider),
        Arc::new(|error: ChartError| {
            let retry = error.retry;
            Some(
                view! {
                    <div class="host-error" role="alert">
                        <p>{error.message}</p>
                        <button type="button" on:click=move |_| retry.run(())>"Again"</button>
                    </div>
                }
                .into_any(),
            )
        }),
    );

    yield_to_event_loop(250).await;

    let host = find(&root, ".host-error").expect("the host's view");
    assert!(host
        .text_content()
        .expect("text")
        .contains("synthetic transient failure 1"));
    assert!(find(&root, ".chartml-error").is_none(), "ChartML's block is replaced");
    assert!(find(&root, ".chartml-retry-button").is_none());

    find(&host, "button")
        .expect("the host's button")
        .dyn_into::<web_sys::HtmlElement>()
        .expect("a button is an HTMLElement")
        .click();
    yield_to_event_loop(250).await;

    assert_eq!(*calls.lock().expect("calls"), 2);
    assert!(find(&root, ".host-error").is_none(), "removed after the success");
    assert!(rendered_svg_host(&root).is_some());
}

/// Auto-refresh interval fires on its TTL cadence. With a 1s TTL, the
/// provider should be called 1 (initial) + ≥1 (auto-refresh tick) inside
/// a 2.5s observation window.
#[wasm_bindgen_test]
async fn test_chart_auto_refresh_fires() {
    let root = fresh_mount_root();
    let provider = RecordingProvider::new(sample_table());
    let calls = provider.calls_handle();
    let provider_ref: ProviderRef = Arc::new(provider);

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec_auto_refresh(),
    );

    // Initial fetch settles within ~250ms.
    yield_to_event_loop(300).await;
    let initial_calls = *calls.lock().expect("provider call counter mutex should not be poisoned");
    assert_eq!(
        initial_calls, 1,
        "provider should be called once for the initial fetch (got {initial_calls})",
    );

    // Wait long enough for at least 2 auto-refresh ticks (TTL is 1s so 2.4s
    // should produce at least 2 ticks even with timer jitter).
    yield_to_event_loop(2400).await;

    let final_calls = *calls.lock().expect("provider call counter mutex should not be poisoned");
    assert!(
        final_calls >= 3,
        "auto-refresh must fire ≥2 times in a 2.4s window with a 1s TTL (initial=1, refreshes≥2; got total={final_calls})",
    );
}

/// Visibility pause: when `document.visibilityState` flips to "hidden" and
/// a `visibilitychange` event fires, the auto-refresh interval must stop
/// firing. After the document becomes "visible" again, the interval re-arms.
///
/// Implementation note: we shadow the `visibilityState` getter with
/// `Object.defineProperty` so production code's `document.visibility_state()`
/// reads our injected value. JS `dispatchEvent(new Event("visibilitychange"))`
/// fires the listener `ChartMLChart` registered on mount.
#[wasm_bindgen_test]
async fn test_chart_auto_refresh_paused_when_hidden() {
    let root = fresh_mount_root();
    let provider = RecordingProvider::new(sample_table());
    let calls = provider.calls_handle();
    let provider_ref: ProviderRef = Arc::new(provider);

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec_auto_refresh(),
    );

    // Initial fetch settles.
    yield_to_event_loop(300).await;
    let baseline = *calls.lock().expect("provider call counter mutex should not be poisoned");
    assert_eq!(baseline, 1, "initial fetch should fire once");

    // Flip visibility to hidden + dispatch the event.
    set_document_visibility("hidden");
    dispatch_visibility_change();

    // Wait through one would-be tick window. Provider call count must NOT
    // change while the document is hidden.
    yield_to_event_loop(1500).await;
    let hidden_calls = *calls.lock().expect("provider call counter mutex should not be poisoned");
    assert_eq!(
        hidden_calls, baseline,
        "no auto-refresh fetches should fire while the document is hidden \
         (baseline={baseline}, after_hidden={hidden_calls})",
    );

    // Restore visibility + dispatch again. Interval re-arms; another tick
    // should fire within the 1s TTL window.
    set_document_visibility("visible");
    dispatch_visibility_change();

    yield_to_event_loop(1500).await;
    let resumed_calls = *calls.lock().expect("provider call counter mutex should not be poisoned");
    assert!(
        resumed_calls > hidden_calls,
        "auto-refresh must resume after visibilitychange → 'visible' \
         (after_hidden={hidden_calls}, resumed={resumed_calls})",
    );

    // Tidy up the property override so subsequent tests in the same
    // browser session see the real visibility state.
    restore_document_visibility();
}

/// Imperative `refresh_trigger` prop fires a fresh provider call each
/// time the parent bumps the trigger signal. The first mount also fires
/// once (the initial fetch), so the call count progression is
/// `1 → 2 → 3` across `(initial, bump #1, bump #2)`.
#[wasm_bindgen_test]
async fn test_chart_refresh_trigger_invalidates_and_refetches() {
    let root = fresh_mount_root();
    let provider = RecordingProvider::new(sample_table());
    let calls = provider.calls_handle();
    let provider_ref: ProviderRef = Arc::new(provider);

    let (_handle, refresh) = mount_chart_with_refresh_trigger(
        &root,
        build_chartml(),
        provider_ref,
        datasource_spec(),
    );

    // Initial fetch settles within the same window the smoke test uses.
    yield_to_event_loop(300).await;
    assert_eq!(
        *calls.lock().expect("provider call counter mutex should not be poisoned"),
        1,
        "initial mount must fetch once before any trigger bump",
    );

    // Bump #1 — the chart should invalidate the resolver key, re-run the
    // fetch effect, and surface a second provider call.
    refresh.update(|c| *c = c.wrapping_add(1));
    yield_to_event_loop(300).await;
    assert_eq!(
        *calls.lock().expect("provider call counter mutex should not be poisoned"),
        2,
        "first refresh_trigger bump must fire one extra provider call",
    );

    // Bump #2 — same story.
    refresh.update(|c| *c = c.wrapping_add(1));
    yield_to_event_loop(300).await;
    assert_eq!(
        *calls.lock().expect("provider call counter mutex should not be poisoned"),
        3,
        "second refresh_trigger bump must fire one more provider call",
    );
}

// ── Visibility-state shimming helpers ────────────────────────────────────

#[wasm_bindgen]
extern "C" {
    /// Stub `Object.defineProperty(document, "visibilityState", { get, configurable: true })`.
    /// `value_getter` must be a JS function returning the string we want
    /// `document.visibilityState` to evaluate to.
    #[wasm_bindgen(js_namespace = Object, js_name = defineProperty)]
    fn define_property(target: &JsValue, prop: &str, descriptor: &JsValue) -> JsValue;
}

/// Replace `document.visibilityState` with a getter returning `value` (a
/// string like `"hidden"` or `"visible"`). Re-callable — each call
/// overrides the previous descriptor.
fn set_document_visibility(value: &str) {
    let document = browser_document();
    let descriptor = js_sys::Object::new();
    let value_owned = value.to_string();
    let getter = Closure::<dyn Fn() -> JsValue>::new(move || {
        JsValue::from_str(&value_owned)
    });
    js_sys::Reflect::set(
        &descriptor,
        &JsValue::from_str("get"),
        getter.as_ref().unchecked_ref(),
    )
    .expect("define the visibilityState getter descriptor");
    js_sys::Reflect::set(
        &descriptor,
        &JsValue::from_str("configurable"),
        &JsValue::from_bool(true),
    )
    .expect("mark the visibilityState descriptor configurable");
    let document_value: JsValue = document.into();
    define_property(&document_value, "visibilityState", &descriptor.into());
    // Leak the closure — the test process exits when wasm-bindgen-test
    // finishes, so freeing JS callbacks across many tests would only
    // matter for very long-running suites. Simpler than threading a
    // stash through every assertion.
    getter.forget();
}

/// Restore the platform default by removing our shadowing descriptor.
/// Browsers' built-in `visibilityState` lives on the `Document.prototype`
/// chain, so deleting our own-property descriptor exposes it again.
fn restore_document_visibility() {
    let document = browser_document();
    let document_value: JsValue = document.into();
    let _ = js_sys::Reflect::delete_property(
        &document_value
            .dyn_into::<js_sys::Object>()
            .expect("document converts to a JS object"),
        &JsValue::from_str("visibilityState"),
    );
}

/// Dispatch a synthetic `visibilitychange` event so the listener
/// `ChartMLChart` registered on mount sees the (already-shimmed)
/// `visibilityState` change.
fn dispatch_visibility_change() {
    let document = browser_document();
    let event = web_sys::Event::new("visibilitychange")
        .expect("create the synthetic visibilitychange event");
    document
        .dispatch_event(&event)
        .expect("dispatch the synthetic visibilitychange event");
}

/// CHA-49: a metric with a `title` and no `label` shows the title once in the
/// browser: as the component's heading above the card, with no copy inside the
/// card and no field-name label either.
#[wasm_bindgen_test]
async fn test_title_only_metric_shows_its_title_once() {
    const TITLE: &str = "Quarterly Signups";
    let root = fresh_mount_root();
    let provider_ref: ProviderRef = Arc::new(RecordingProvider::new(sample_table()));

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        "type: chart\nversion: 1\ntitle: \"Quarterly Signups\"\ndata:\n  provider: inline\n  rows:\n    - { new_signups: 4827 }\nvisualize:\n  type: metric\n  value: new_signups\n",
    );
    yield_to_event_loop(250).await;

    let host = rendered_svg_host(&root).expect("metric svg host should be populated");
    let card_text = host.text_content().unwrap_or_default();
    assert!(card_text.contains("4827"), "the card shows its value, got: {card_text}");
    assert!(!card_text.contains(TITLE), "the card must not repeat the title, got: {card_text}");
    assert!(!card_text.contains("new_signups"), "a titled card has no field-name label, got: {card_text}");

    let headings = root.query_selector_all(".chart-title").expect("query headings");
    assert_eq!(headings.length(), 1, "exactly one heading");
    let whole = root.text_content().unwrap_or_default();
    assert_eq!(whole.matches(TITLE).count(), 1, "the title appears once in the component, got: {whole}");
}

/// CHA-59: a bar chart with a `title` shows it once in the browser: as the
/// component's heading above the SVG, and not again inside the SVG (the engine
/// draws a title only where no host heading exists).
#[wasm_bindgen_test]
async fn test_titled_bar_chart_shows_its_title_once() {
    const TITLE: &str = "Regional Sales";
    let root = fresh_mount_root();
    let provider_ref: ProviderRef = Arc::new(RecordingProvider::new(sample_table()));

    let _handle = mount_chart_with_provider(
        &root,
        build_chartml(),
        provider_ref,
        "type: chart\nversion: 1\ntitle: \"Regional Sales\"\ndata:\n  provider: inline\n  rows:\n    - { region: North, sales: 10 }\n    - { region: South, sales: 14 }\nvisualize:\n  type: bar\n  columns: region\n  rows: sales\n",
    );
    yield_to_event_loop(250).await;

    let host = rendered_svg_host(&root).expect("bar svg host should be populated");
    let svg_text = host.text_content().unwrap_or_default();
    assert!(!svg_text.contains(TITLE), "the SVG must not repeat the heading, got: {svg_text}");
    let headings = root.query_selector_all(".chart-title").expect("query headings");
    assert_eq!(headings.length(), 1, "exactly one heading");
    let whole = root.text_content().unwrap_or_default();
    assert_eq!(whole.matches(TITLE).count(), 1, "the title appears once in the component, got: {whole}");
}

/// A host's `--chartml-metric-card-padding` moves the label of a card with no
/// value, drawn as SVG, as far as the label of a card with a value, in both
/// card layouts.
#[wasm_bindgen_test]
fn test_metric_padding_variable_moves_the_label_of_both_cards() {
    let root = fresh_mount_root();
    let style = web_sys::window().and_then(|w| w.document()).expect("document").create_element("style").expect("style");
    style.set_text_content(Some(include_str!("../style/chartml.css")));
    root.append_child(&style).expect("append style");
    let chartml = build_chartml();

    for (height, moved) in [(200, -16.0), (100, -4.0)] {
        let label_tops = ["4", "null"].map(|value| {
            let element = chartml
                .render_from_yaml(&format!(
                    "type: chart\nversion: 1\ndata:\n  provider: inline\n  rows: [{{ value: {value} }}]\nvisualize:\n  type: metric\n  value: value\n  label: Revenue\n  style:\n    height: {height}\n"
                ))
                .expect("metric renders");
            let host: web_sys::HtmlElement = fresh_mount_root().into();
            let size = format!("width: 1000px; height: {height}px");
            host.set_attribute("style", &size).expect("size the host");
            // Kept mounted for the rest of the test page.
            std::mem::forget(leptos::mount::mount_to(host.clone(), move || chartml_leptos::render_element(&element)));
            let label = find(&host, ".chartml-metric-label").expect("label");
            let top = || label.get_bounding_client_rect().top() - host.get_bounding_client_rect().top();
            let default_top = top();
            host.set_attribute("style", &format!("{size}; --chartml-metric-card-padding: 4px"))
                .expect("override the padding");
            top() - default_top
        });
        for (card, shift) in ["with a value", "with no value"].iter().zip(label_tops) {
            assert!((shift - moved).abs() < 0.5, "{height}px card {card}: label moved {shift}, not {moved}");
        }
    }
}

/// A metric card with no label, over one row holding `value`, mounted in a new
/// `<div>` styled `parent`.
fn mount_metric_cards(values: &[&str], format: &str, parent: &str) -> web_sys::HtmlElement {
    let chartml = build_chartml();
    let host: web_sys::HtmlElement = fresh_mount_root().into();
    host.set_attribute("style", parent).expect("style the parent");
    let elements: Vec<_> = values
        .iter()
        .map(|value| {
            chartml
                .render_from_yaml(&format!(
                    "type: chart\nversion: 1\ndata:\n  provider: inline\n  rows: [{{ value: {value} }}]\nvisualize:\n  type: metric\n  value: value\n  format: \"{format}\"\n"
                ))
                .expect("metric renders")
        })
        .collect();
    // Kept mounted for the rest of the test page.
    std::mem::forget(leptos::mount::mount_to(host.clone(), move || {
        elements.iter().map(chartml_leptos::render_element).collect_view()
    }));
    host
}

fn width_of(element: &web_sys::Element) -> f64 {
    element.get_bounding_client_rect().width()
}

fn computed(element: &web_sys::Element, property: &str) -> String {
    web_sys::window()
        .expect("window")
        .get_computed_style(element)
        .expect("style")
        .expect("style")
        .get_property_value(property)
        .expect("property")
}

fn add_stylesheet() {
    let root = fresh_mount_root();
    let style = web_sys::window().and_then(|w| w.document()).expect("document").create_element("style").expect("style");
    style.set_text_content(Some(include_str!("../style/chartml.css")));
    root.append_child(&style).expect("append style");
}

/// A metric card keeps its width in a parent sized by its content, and cards
/// with and without a value share a row.
#[wasm_bindgen_test]
fn test_metric_cards_do_not_collapse_in_a_parent_sized_by_content() {
    add_stylesheet();
    let parents = [
        "display: flex; width: 900px",
        "display: inline-block",
        "display: grid; grid-template-columns: auto auto; width: 900px",
        "display: flex; flex-direction: column; align-items: flex-start; width: 900px",
    ];
    for parent in parents {
        let host = mount_metric_cards(&["1234567"], "", parent);
        let card = find(&host, ".chartml-metric-card").expect("card");
        assert!(width_of(&card) > 400.0, "{parent}: the card is {}px wide", width_of(&card));
        let value = find(&host, ".chartml-metric-value").expect("value");
        assert_eq!(computed(&value, "font-size"), "36px", "{parent}");

        let host = mount_metric_cards(&["null"], "", parent);
        let empty = find(&host, ".chartml-metric-empty").expect("no data card");
        assert!(width_of(&empty) > 400.0, "{parent}: the empty card is {}px wide", width_of(&empty));
    }

    let host = mount_metric_cards(&["1234567", "null", "1234567", "null"], "", "display: flex; width: 900px");
    let cards = host.children();
    let widths: Vec<f64> = (0..cards.length()).filter_map(|i| cards.item(i)).map(|c| width_of(&c)).collect();
    assert_eq!(widths.len(), 4, "{widths:?}");
    assert!(widths.iter().all(|w| (150.0..300.0).contains(w)), "four cards share the row: {widths:?}");
}

/// A number is not split across lines above the smallest size in a wide host
/// font. Needs DejaVu Sans, as Linux has.
#[wasm_bindgen_test]
fn test_metric_value_is_not_split_in_a_wide_font() {
    add_stylesheet();
    for (value, format) in [("1234567.89", "$,.2f"), ("1111111", ",.0f"), ("-888888.88", "$,.2f"), ("1000000000", "$,.0f")] {
        let host = mount_metric_cards(&[value], format, "");
        let text = find(&host, ".chartml-metric-value").expect("value");
        let card = find(&host, ".chartml-metric-card").expect("card");
        for width in (70..=420).step_by(2) {
            host.set_attribute("style", &format!("width: {width}px; height: 150px; font-family: 'DejaVu Sans'"))
                .expect("size the parent");
            let size: f64 = computed(&text, "font-size").trim_end_matches("px").parse().expect("px");
            if size <= 14.0 {
                continue;
            }
            let range = web_sys::window().and_then(|w| w.document()).expect("document").create_range().expect("range");
            range.select_node_contents(&text).expect("select");
            let rects = range.get_client_rects().expect("rects");
            assert_eq!(rects.length(), 1, "{value} splits at {width}px and {size}px");
            let drawn = range.get_bounding_client_rect();
            assert!(drawn.width() <= width_of(&card) + 0.5, "{value} leaves its {width}px card at {size}px");
            // `1,111,111` is this wide only in a font with equal-width digits.
            if value == "1111111" {
                assert!(drawn.width() / size > 5.5, "DejaVu Sans is not installed");
            }
        }
    }
}
