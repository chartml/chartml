//! Resolver: caching + dedup + dispatch layer between `ChartML::fetch` and
//! the registered `DataSourceProvider` implementations (chartml 5.0 phase 3).
//!
//! The resolver owns:
//! - **Tier-1 cache** — a `MemoryBackend` always present.
//! - **Tier-2 cache** — a [`PersistentSlot`] that is either `None` (no
//!   persistent cache), `Ready` (backend constructed), or `Deferred`
//!   (lazy factory awaiting first `fetch()` to initialize — used for
//!   `IndexedDbBackend` whose async constructor can't run at setup time).
//! - **In-flight tracker** — a `HashMap<u64, Shared<BoxFuture<...>>>` so two
//!   concurrent fetches for the same key share one provider invocation.
//! - **Provider registry** — `HashMap<String, Arc<dyn DataSourceProvider>>`,
//!   keyed by dispatch slug (`"inline"`, `"http"`, `"datasource"`, …).
//!
//! Phase 3 leaves `ResolverHooks` integration as a no-op stub; phase 3c will
//! add hook dispatch without further changes to this file's structure.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::datatypes::SchemaRef;
// `web_time::SystemTime` works on `wasm32-unknown-unknown` (where the std
// version panics). On native it's a transparent alias for `std::time`.
use std::time::Duration;
use web_time::SystemTime;

use async_trait::async_trait;
use futures::future::{FutureExt, Shared};
use thiserror::Error;
use xxhash_rust::xxh3::Xxh3;

// `?Send` on WASM means the futures we shove into `Shared` cannot promise
// `Send`. Use `LocalBoxFuture` on WASM and `BoxFuture` (which IS `Send`) on
// native so the resolver can stay multi-threaded on tokio while compiling
// cleanly under `wasm32-unknown-unknown`.
#[cfg(not(target_arch = "wasm32"))]
type ResolverFuture<T> = futures::future::BoxFuture<'static, T>;
#[cfg(target_arch = "wasm32")]
type ResolverFuture<T> = futures::future::LocalBoxFuture<'static, T>;

// Cfg-gated shared-ownership + interior-mutability primitives. On native we
// use `Arc<Mutex<T>>` so the resolver stays multi-threaded for tokio. On
// WASM the resolver's inflight `Shared<LocalBoxFuture<...>>` map is
// inherently `?Send`, so wrapping it in `Arc<Mutex<...>>` would trip
// `clippy::arc_with_non_send_sync`. Single-threaded `Rc<RefCell<...>>` is
// the correct primitive for the wasm32-unknown-unknown target.
/// Cfg-gated shared-ownership pointer. `Arc<T>` on native (so handles can
/// move across `tokio::spawn` task boundaries), `Rc<T>` on WASM (where
/// `wasm32-unknown-unknown` is single-threaded and the resolver's
/// internals are `?Send`, so an `Arc` would be both incorrect and
/// rejected by `clippy::arc_with_non_send_sync`).
///
/// Public so consumers wiring [`CacheBackend`] / [`DataSourceProvider`]
/// trait objects through the resolver can use the same alias as the
/// resolver's internal storage — their wasm32-unknown-unknown builds get
/// the right primitive without a manual `cfg_attr` dance at every site.
#[cfg(not(target_arch = "wasm32"))]
pub type SharedRef<T> = Arc<T>;
#[cfg(target_arch = "wasm32")]
pub type SharedRef<T> = std::rc::Rc<T>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Lock<T> = std::sync::Mutex<T>;
#[cfg(target_arch = "wasm32")]
pub(crate) type Lock<T> = std::cell::RefCell<T>;

/// Cfg-gated extension trait so `self.field.write_lock("…").something()` and
/// `self.field.read_lock("…").something()` work uniformly across the native
/// `Mutex` and the WASM `RefCell`. Eliminates per-call-site `cfg` blocks
/// without losing the panic message that distinguishes which lock failed.
trait LockExt<T> {
    type Read<'a>: std::ops::Deref<Target = T>
    where
        Self: 'a;
    type Write<'a>: std::ops::DerefMut<Target = T>
    where
        Self: 'a;
    fn read_lock(&self, label: &'static str) -> Self::Read<'_>;
    fn write_lock(&self, label: &'static str) -> Self::Write<'_>;
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> LockExt<T> for std::sync::Mutex<T> {
    type Read<'a>
        = std::sync::MutexGuard<'a, T>
    where
        Self: 'a;
    type Write<'a>
        = std::sync::MutexGuard<'a, T>
    where
        Self: 'a;
    fn read_lock(&self, label: &'static str) -> Self::Read<'_> {
        self.lock()
            .unwrap_or_else(|_| panic!("resolver {label} lock poisoned"))
    }
    fn write_lock(&self, label: &'static str) -> Self::Write<'_> {
        self.lock()
            .unwrap_or_else(|_| panic!("resolver {label} lock poisoned"))
    }
}

#[cfg(target_arch = "wasm32")]
impl<T> LockExt<T> for std::cell::RefCell<T> {
    type Read<'a>
        = std::cell::Ref<'a, T>
    where
        Self: 'a;
    type Write<'a>
        = std::cell::RefMut<'a, T>
    where
        Self: 'a;
    fn read_lock(&self, label: &'static str) -> Self::Read<'_> {
        self.try_borrow()
            .unwrap_or_else(|_| panic!("resolver {label} cell already borrowed mutably"))
    }
    fn write_lock(&self, label: &'static str) -> Self::Write<'_> {
        self.try_borrow_mut()
            .unwrap_or_else(|_| panic!("resolver {label} cell already borrowed"))
    }
}

use crate::data::DataTable;
use crate::error::ChartError;
use crate::spec::source::CacheConfig as SpecCacheConfig;
use crate::spec::InlineData;

pub mod builtin;
pub mod cache;
pub mod cancel;
pub mod hooks;

// Phase 3b: persistent cache backends. The container module is unconditional
// because it hosts the pure-Rust `codec` submodule (shared blob framing) that
// needs to compile + test on every target. Backend implementations themselves
// (`indexeddb`, future `sqlite`/`fs`/…) carry their own `#[cfg(...)]` gates
// inside `backends/mod.rs`, so non-browser builds and browser builds without
// the `wasm-indexeddb` feature don't compile any of the IndexedDB-specific
// code (which depends on the `idb` crate, brought in only by that feature).
pub mod backends;

pub use builtin::{HttpProvider, InlineProvider};
pub use cache::{CacheBackend, CacheError, CachedEntry, MemoryBackend};
pub use cancel::CancellationToken;
pub use hooks::{
    CacheHitEvent, CacheMissEvent, CacheTier, ErrorEvent, HooksRef, MissReason, NullHooks, Phase,
    ProgressEvent, ResolverHooks,
};

/// Default TTL applied when a spec doesn't declare one. Five minutes matches
/// the JS middleware's `CACHE_TTL_DEFAULT_MS`.
pub const DEFAULT_TTL: Duration = Duration::from_secs(5 * 60);

/// Sentinel byte mixed into the hash for `None` fields. Distinct from any
/// UTF-8 byte (0xFE is invalid as a UTF-8 start byte) so `None` can never
/// collide with a real string value (e.g., a literal `"None"` datasource).
const HASH_NONE_SENTINEL: u8 = 0xFE;
const HASH_FIELD_SEP: u8 = 0xFF;

/// Provider dispatch + fetch trait. Host apps implement this for their
/// custom data sources (BigQuery, Snowflake, internal REST APIs, …) and
/// register them via `ChartML::register_provider(kind, provider)`.
///
/// `?Send` on WASM matches `TransformMiddleware` so single-threaded
/// browser environments can hold non-`Send` state inside provider impls.
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait DataSourceProvider: Send + Sync {
    /// Fetch one source. The resolver handles caching + dedup + parallelism;
    /// providers only see this single call per actual upstream invocation.
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResult, FetchError>;

    /// Batch-oriented fetch. Returns multiple RecordBatches with a shared
    /// schema, allowing the transform layer to register them into MemTable
    /// without concatenation.
    ///
    /// Default wraps `fetch()` into a single-batch result. Override to
    /// stream batches from an HTTP endpoint (e.g. Arrow IPC stream).
    async fn fetch_batches(&self, request: FetchRequest) -> Result<FetchBatchResult, FetchError> {
        let result = self.fetch(request).await?;
        let schema = result.data.schema();
        let batch = result.data.into_record_batch();
        Ok(FetchBatchResult {
            schema,
            batches: vec![batch],
            metadata: result.metadata,
        })
    }

    /// Optional graceful shutdown hook. Called by `ChartML::shutdown()` on
    /// SSR request end / tab close. Default no-op so providers that hold no
    /// pooled resources don't have to implement it.
    async fn shutdown(&self) {}
}

/// Per-source request context. Carries the resolved spec (params already
/// substituted) plus cache + header + namespace + cancellation hints.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// User-chosen name for this source within the chart spec. `None` for
    /// unnamed (flat) `data:` forms.
    pub source_name: Option<String>,
    /// Fully resolved flat-form source spec — `datasource`, `query`, `url`,
    /// `rows`, etc. with `$param.name` references already substituted.
    pub spec: InlineData,
    /// Parsed cache config from `spec.cache.ttl` (and `auto_refresh`).
    pub cache: Option<CacheConfig>,
    /// Request-level HTTP headers (merged with `HttpProvider` defaults).
    /// Ignored by non-HTTP providers unless they explicitly read this field.
    pub headers: HashMap<String, String>,
    /// Tenant / workspace namespace folded into the cache key. `None` for
    /// single-tenant deployments.
    pub namespace: Option<String>,
    /// Optional cancellation token. Phase 3 always passes `None` from the
    /// resolver; providers that opt into honoring it stay forward-compatible
    /// with future tab-close / cancel-on-route-change wiring.
    pub cancel_token: Option<CancellationToken>,
}

/// Provider response. `Clone` is required because `futures::future::Shared`
/// (used for in-flight dedup) takes a `Future<Output: Clone>`. `DataTable`
/// is `Arc`-backed so cloning is cheap.
#[derive(Debug, Clone)]
pub struct FetchResult {
    pub data: DataTable,
    /// Free-form per-provider metadata — `bytes_billed`, `rows_returned`,
    /// `server_refreshed_at`, `upstream_cache_hit`, `warnings`, etc.
    pub metadata: HashMap<String, serde_json::Value>,
}

/// Batch-oriented provider response. Carries multiple RecordBatches with a
/// shared schema, allowing the transform layer to register them into
/// MemTable without concatenation.
#[derive(Debug, Clone)]
pub struct FetchBatchResult {
    pub schema: SchemaRef,
    pub batches: Vec<RecordBatch>,
    pub metadata: HashMap<String, serde_json::Value>,
}

/// Provider failures. `Clone` matches `FetchResult` so `Shared` can clone
/// the error when multiple in-flight callers receive the same outcome.
#[derive(Debug, Error, Clone)]
pub enum FetchError {
    #[error("datasource '{slug}' not found")]
    SlugNotFound { slug: String },

    #[error("query failed: {0}")]
    QueryFailed(String),

    #[error("decode failed: {0}")]
    DecodeFailed(String),

    #[error("cancelled")]
    Cancelled,

    #[error("no provider registered for kind '{kind}'")]
    ProviderNotFound { kind: String },

    #[error("cache backend error: {0}")]
    Cache(String),

    #[error("{0}")]
    Other(String),
}

impl From<FetchError> for ChartError {
    fn from(err: FetchError) -> Self {
        match err {
            FetchError::SlugNotFound { slug } => {
                ChartError::DataError(format!("datasource '{slug}' not found"))
            }
            FetchError::QueryFailed(msg) => ChartError::DataError(format!("query failed: {msg}")),
            FetchError::DecodeFailed(msg) => ChartError::DataError(format!("decode failed: {msg}")),
            FetchError::Cancelled => ChartError::DataError("fetch cancelled".to_string()),
            FetchError::ProviderNotFound { kind } => ChartError::PluginError(format!(
                "no provider registered for kind '{kind}'"
            )),
            FetchError::Cache(msg) => ChartError::DataError(format!("cache error: {msg}")),
            FetchError::Other(msg) => ChartError::DataError(msg),
        }
    }
}

impl From<CacheError> for FetchError {
    fn from(err: CacheError) -> Self {
        FetchError::Cache(err.to_string())
    }
}

/// Parsed cache config. Built from `spec::source::CacheConfig` (which carries
/// the raw YAML strings) so the resolver doesn't have to re-parse `humantime`
/// formats on every fetch.
#[derive(Debug, Clone, Default)]
pub struct CacheConfig {
    /// TTL parsed via `humantime` (`"30s"`, `"5m"`, `"6h"`, `"1d"`, `"7d"`).
    /// `None` → default TTL applies.
    pub ttl: Option<Duration>,
    /// Component-layer hint — the resolver doesn't auto-refresh, but the
    /// flag is preserved end-to-end so consumers (Leptos, React) can read it.
    pub auto_refresh: bool,
}

impl CacheConfig {
    /// Parse a `spec::source::CacheConfig` (the raw YAML form) into the
    /// resolver-friendly shape. Returns `Ok(None)` when the input is `None`
    /// so the upstream `Option` plumbing stays clean. Returns `Err` when the
    /// declared TTL string is present but unparseable — silent fallback to
    /// `DEFAULT_TTL` would let an operator's typo (`"5 minutes"` instead of
    /// `"5m"`) ship to production unnoticed, so the parser's complaint is
    /// surfaced to the caller verbatim.
    pub fn from_spec(spec: Option<&SpecCacheConfig>) -> Result<Option<Self>, ChartError> {
        let Some(spec) = spec else {
            return Ok(None);
        };
        let ttl = match spec.ttl.as_deref() {
            Some(s) => Some(humantime::parse_duration(s).map_err(|e| {
                ChartError::InvalidSpec(format!(
                    "invalid cache.ttl value {s:?}: {e} (expected humantime format like \"30s\", \"5m\", \"6h\", \"1d\")"
                ))
            })?),
            None => None,
        };
        Ok(Some(Self {
            ttl,
            auto_refresh: spec.auto_refresh.unwrap_or(false),
        }))
    }

    /// Convenience accessor matching the design doc's `ttl_duration()` name.
    pub fn ttl_duration(&self) -> Option<Duration> {
        self.ttl
    }
}

/// Outcome of a `Resolver::fetch` call: the provider's result PLUS whether
/// the value came from a cache tier or a fresh provider invocation.
///
/// `ChartML::fetch` uses this to populate `FetchMetadata.cache_hits` /
/// `cache_misses` per source name without needing the resolver to know about
/// source names itself (which it doesn't — it works in keys, not names).
#[derive(Debug, Clone)]
pub struct ResolveOutcome {
    pub result: FetchResult,
    pub cache_hit: bool,
    /// Original provider batches. `Some` on cache miss (when the provider
    /// returned via `fetch_batches`), `None` on cache hit. Allows the
    /// transform layer to register batches into MemTable without concat.
    pub batches: Option<FetchBatchResult>,
}

/// Tag prefix for source-slug-based bulk invalidation. Public so consumers
/// computing tags out-of-band (e.g., a custom CacheBackend that wants to
/// pre-populate entries) match the resolver's wire format exactly.
pub const TAG_SLUG_PREFIX: &str = "slug:";
/// Tag prefix for namespace-based bulk invalidation.
pub const TAG_NAMESPACE_PREFIX: &str = "namespace:";

/// Public alias for the shared-ownership wrapper around `Resolver`. `Arc` on
/// native (so consumers using `tokio::spawn` can move resolver handles across
/// task boundaries) and `Rc` on WASM (where the resolver's inflight map is
/// inherently `?Send`, so an `Arc` would be both incorrect and rejected by
/// `clippy::arc_with_non_send_sync`). Returned by `ChartML::resolver()` and
/// accepted by every host that wants a long-lived handle for the bulk
/// `invalidate*` API.
pub type ResolverRef = SharedRef<Resolver>;

/// Public alias for the shared-ownership wrapper around a [`CacheBackend`]
/// trait object. `Arc<dyn CacheBackend>` on native, `Rc<dyn CacheBackend>`
/// on WASM — mirrors the [`SharedRef`] story so wasm32 consumers can hand
/// off `!Send` backends (e.g. [`backends::indexeddb::IndexedDbBackend`])
/// without tripping `clippy::arc_with_non_send_sync`.
pub type CacheBackendRef = SharedRef<dyn CacheBackend>;

/// State of the optional tier-2 (persistent) cache slot. Supports both
/// eagerly-constructed backends (`Ready`) and lazy factories (`Deferred`)
/// whose async construction is deferred to the first `fetch()`.
enum PersistentSlot {
    /// No persistent cache configured.
    None,
    /// Backend already constructed and ready to use.
    Ready(CacheBackendRef),
    /// Lazy factory — run by the first `fetch()`. Every caller that arrives
    /// before it finishes awaits the same future, and whichever is still
    /// there drives it, so a dropped caller does not lose it.
    Deferred(PersistentOpen),
}

/// The one construction of a lazy persistent cache backend. On native the
/// factory and its future must be `Send` so the resolver stays compatible with
/// `tokio::spawn`; on WASM `?Send` is fine.
type PersistentOpen = Shared<ResolverFuture<Option<CacheBackendRef>>>;

/// Provider dispatch + cache + dedup orchestration.
///
/// One `Resolver` per `ChartML` instance. The resolver is held inside
/// `ChartML` as `SharedRef<Resolver>` (`Arc` on native, `Rc` on WASM) so
/// consumers can grab a handle for the `invalidate*` API while the chart
/// instance keeps using it.
pub struct Resolver {
    /// Default in-process cache (always present, never replaced — kept for
    /// the rare case a consumer wants to introspect the in-memory tier
    /// directly even after swapping `primary`). Held as `SharedRef` so the
    /// `MemoryBackend` clone the resolver hands itself the very first time
    /// is the same single-threaded type the wasm32 backends need (clippy
    /// rejects `Arc<MemoryBackend>` when other tier swaps land on
    /// non-`Send` types in the same `Lock`).
    memory: SharedRef<MemoryBackend>,
    /// Tier-1 cache. Defaults to the always-present in-memory backend; can
    /// be replaced via `ChartML::set_cache(...)` (e.g., a host's custom
    /// process-wide LRU). Behind a `Lock<CacheBackendRef>` so swaps are
    /// atomic and don't require `&mut self` (the resolver is held inside a
    /// `SharedRef`). The `CacheBackendRef` alias is `Arc` on native and
    /// `Rc` on WASM — wasm32 backends like `IndexedDbBackend` are `!Send`
    /// and would trip `clippy::arc_with_non_send_sync` if forced into
    /// `std::sync::Arc`.
    primary: Lock<CacheBackendRef>,
    /// Tier-2 (persistent) cache. Starts as `PersistentSlot::None`; populated
    /// eagerly via `set_persistent_cache` (`Ready`) or lazily via
    /// `set_persistent_cache_factory` (`Deferred` — resolved on first fetch).
    persistent: Lock<PersistentSlot>,
    inflight: InflightMap,
    providers: Lock<HashMap<String, Arc<dyn DataSourceProvider>>>,
    /// Optional hook impl. Wrapped in `Lock<Option<...>>` so `set_hooks`
    /// works without `&mut self` (the resolver lives behind a `SharedRef`).
    /// Snapshotted into a local clone before each instrumentation site so
    /// the hook lock is never held across an `await`.
    hooks: Lock<Option<HooksRef>>,
    /// Tracker for which keys have been explicitly invalidated since their
    /// last fetch, so the next cache-miss for that key can be reported as
    /// [`hooks::MissReason::Invalidated`] instead of `NotFound`.
    ///
    /// **Per-key invalidation** (`invalidate(key)`) inserts into
    /// [`InvalidationTracker::keys`] — the next miss for that exact key
    /// reports `Invalidated` and removes the entry (so subsequent misses on
    /// the same key without re-invalidating fall back to the regular
    /// `NotFound` / `Expired` reasoning).
    ///
    /// **Bulk invalidation** (`invalidate_all` / `invalidate_by_slug` /
    /// `invalidate_by_namespace`) sets [`InvalidationTracker::bulk_pending`]
    /// to `true`. Enumerating every just-evicted key is impractical — the
    /// `CacheBackend` trait doesn't expose iteration (and adding it would
    /// be expensive on `IndexedDbBackend`, which would need a cursor sweep
    /// per call) — so the resolver instead reports the *first* post-bulk
    /// miss as `Invalidated` and clears the flag. Subsequent misses fall
    /// back to `NotFound` / `Expired` until another invalidation happens.
    /// This is a deliberate trade-off: documented below, mirrored in the
    /// integration test `test_invalidate_emits_invalidated_miss_reason`.
    recently_invalidated: SharedRef<Lock<InvalidationTracker>>,
}

/// Per-resolver tracker for invalidation events. Held inside a
/// `Lock<...>` on the resolver so it survives across `&self` borrows
/// (the resolver lives behind a `SharedRef` and uses interior mutability
/// for every other piece of state too).
#[derive(Debug, Default)]
struct InvalidationTracker {
    /// Specific keys invalidated via `Resolver::invalidate(key)`. Drained
    /// on first observation by `consume_invalidation_reason`.
    keys: HashSet<u64>,
    /// Whether ANY bulk invalidate (`invalidate_all` /
    /// `invalidate_by_slug` / `invalidate_by_namespace`) has fired since
    /// the last bulk-pending consumption. Cleared the first time a miss
    /// observes it — at most one post-bulk miss is reported as
    /// `Invalidated`.
    bulk_pending: bool,
}

/// Shared in-flight future type. Boxed for dyn-trait erasure; `Shared` lets
/// multiple awaiters poll the same future without cloning the work. The
/// inner `ResolverFuture` is `BoxFuture` (Send) on native and
/// `LocalBoxFuture` (?Send) on WASM so we don't conflict with the
/// `?Send` async traits the providers and cache backends use.
///
/// Provider invocation result carried inside the in-flight dedup future.
/// Holds the DataTable (for caching) plus optional original batches.
#[derive(Debug, Clone)]
struct FetchWithBatches {
    result: FetchResult,
    batches: Option<FetchBatchResult>,
}

type SharedFetch = Shared<ResolverFuture<Result<FetchWithBatches, FetchError>>>;

type InflightMap = SharedRef<Lock<HashMap<u64, Inflight>>>;

/// One request in flight, and how many `fetch` calls are waiting on it.
struct Inflight {
    fetch: SharedFetch,
    waiters: usize,
}

/// One `fetch` call's wait on an in-flight request. Dropping it gives the wait
/// up. The entry goes once an answer has arrived, so later calls dispatch again
/// rather than replay it (errors are retried, not stuck), and also when the
/// last waiter leaves without one: left behind, the next call would be answered
/// with what the abandoned request had been told before.
struct InflightWait {
    inflight: InflightMap,
    key: u64,
    /// Never polled, so `ptr_eq` can compare it. Waiters await a clone.
    fetch: SharedFetch,
    answered: bool,
}

impl Drop for InflightWait {
    fn drop(&mut self) {
        // Bound outside the lock's scope: dropping the request may run a
        // provider's destructors, which must not find the map locked.
        let _removed = {
            let mut inflight = self.inflight.write_lock("inflight");
            match inflight.get_mut(&self.key) {
                // A newer request under the same key is not this wait's.
                Some(entry) if entry.fetch.ptr_eq(&self.fetch) => {
                    entry.waiters -= 1;
                    if self.answered || entry.waiters == 0 {
                        inflight.remove(&self.key)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
    }
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let persistent_state = {
            let guard = self.persistent.read_lock("persistent cache");
            match &*guard {
                PersistentSlot::None => "none",
                PersistentSlot::Ready(_) => "ready",
                PersistentSlot::Deferred(_) => "deferred",
            }
        };
        let provider_keys: Vec<String> = self
            .providers
            .read_lock("providers")
            .keys()
            .cloned()
            .collect();
        f.debug_struct("Resolver")
            .field("memory", &self.memory)
            .field("persistent", &persistent_state)
            .field("providers", &provider_keys)
            .finish_non_exhaustive()
    }
}

impl Resolver {
    /// New resolver with the default `MemoryBackend` as tier-1, no tier-2,
    /// and no providers registered. `ChartML::new()` registers the built-in
    /// `inline` + `http` providers immediately after construction.
    pub fn new() -> Self {
        let memory = SharedRef::new(MemoryBackend::new());
        let primary: CacheBackendRef = memory.clone();
        Self {
            memory,
            primary: Lock::new(primary),
            persistent: Lock::new(PersistentSlot::None),
            inflight: SharedRef::new(Lock::new(HashMap::new())),
            providers: Lock::new(HashMap::new()),
            hooks: Lock::new(None),
            recently_invalidated: SharedRef::new(Lock::new(InvalidationTracker::default())),
        }
    }

    /// Replace the tier-1 cache backend. Used by `ChartML::set_cache`.
    /// The fresh backend starts empty — entries in the old backend are not
    /// migrated (caller's responsibility if they want to).
    pub fn set_primary_cache(&self, backend: CacheBackendRef) {
        let mut guard = self.primary.write_lock("primary cache");
        *guard = backend;
    }

    /// Set the tier-2 (persistent) cache to an already-constructed backend.
    /// Immediately marks the slot as `Ready` — no lazy resolution needed.
    pub fn set_persistent_cache(&self, backend: CacheBackendRef) {
        let mut guard = self.persistent.write_lock("persistent cache");
        *guard = PersistentSlot::Ready(backend);
    }

    /// Set the tier-2 (persistent) cache to a lazy factory. The factory is
    /// invoked on the first `fetch()` call; until then the slot stays
    /// `Deferred` and sync invalidation/shutdown paths skip tier-2 (the
    /// backend doesn't exist yet, so there is nothing to invalidate).
    ///
    /// This exists because on WASM `IndexedDbBackend::new()` is async — it
    /// can't be ready at `ChartML` construction time. The factory defers the
    /// database open until the first fetch needs it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_persistent_cache_factory<F, Fut>(&self, factory: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Option<CacheBackendRef>> + Send + 'static,
    {
        let open = async move { factory().await }.boxed().shared();
        let mut guard = self.persistent.write_lock("persistent cache");
        *guard = PersistentSlot::Deferred(open);
    }

    /// Set the tier-2 (persistent) cache to a lazy factory. The factory is
    /// invoked on the first `fetch()` call; until then the slot stays
    /// `Deferred` and sync invalidation/shutdown paths skip tier-2 (the
    /// backend doesn't exist yet, so there is nothing to invalidate).
    ///
    /// WASM variant — no `Send` bound on the closure or its returned future,
    /// matching the single-threaded `wasm32-unknown-unknown` runtime.
    #[cfg(target_arch = "wasm32")]
    pub fn set_persistent_cache_factory<F, Fut>(&self, factory: F)
    where
        F: FnOnce() -> Fut + 'static,
        Fut: std::future::Future<Output = Option<CacheBackendRef>> + 'static,
    {
        let open = async move { factory().await }.boxed_local().shared();
        let mut guard = self.persistent.write_lock("persistent cache");
        *guard = PersistentSlot::Deferred(open);
    }

    /// Enable IndexedDB-backed persistent caching. The database is opened
    /// lazily on the first fetch. `db_name` is the IDB database name,
    /// `namespace` isolates entries (e.g. per-workspace).
    ///
    /// This is a convenience wrapper around `set_persistent_cache_factory`
    /// using the built-in `IndexedDbBackend`.
    #[cfg(all(target_arch = "wasm32", feature = "wasm-indexeddb"))]
    pub fn enable_indexeddb_cache(&self, db_name: &str, namespace: &str) {
        let db = db_name.to_string();
        let ns = namespace.to_string();
        self.set_persistent_cache_factory(move || async move {
            use crate::resolver::backends::indexeddb::IndexedDbBackend;
            match IndexedDbBackend::new(&db, &ns).await {
                Ok(backend) => Some(SharedRef::new(backend) as CacheBackendRef),
                Err(e) => {
                    tracing::warn!(error = %e, "IndexedDB cache unavailable");
                    None
                }
            }
        });
    }

    /// Register a [`ResolverHooks`] impl. Replaces any previously registered
    /// hooks; passes the new impl in as a `HooksRef` (`Arc` on native, `Rc`
    /// on WASM). After this call every `Resolver::fetch` invocation emits
    /// progress / cache / error events through the new impl.
    pub fn set_hooks(&self, hooks: HooksRef) {
        let mut guard = self.hooks.write_lock("hooks");
        *guard = Some(hooks);
    }

    /// Clear any previously registered hooks. Subsequent `fetch` calls
    /// behave as if `set_hooks` had never been called (no-op emission).
    pub fn clear_hooks(&self) {
        let mut guard = self.hooks.write_lock("hooks");
        *guard = None;
    }

    /// Snapshot the current hooks `HooksRef` (or `None`) so the resolver
    /// can release the lock before entering any cache walk or `.await`.
    /// Must be called once at the top of `fetch`; downstream sites use the
    /// snapshot rather than re-acquiring the lock to keep the hook lock
    /// off the hot path. Also called by `ChartML::transform` (one crate up)
    /// at the top of the transform stage for the same reason.
    pub(crate) fn hooks_snapshot(&self) -> Option<HooksRef> {
        self.hooks.read_lock("hooks").clone()
    }

    /// Snapshot the tier-1 cache handle so we can drop the lock before the
    /// async cache call. Always returns a backend (the field starts as
    /// `MemoryBackend` and `set_primary_cache` only replaces, never clears).
    fn primary_snapshot(&self) -> CacheBackendRef {
        self.primary.read_lock("primary cache").clone()
    }

    /// Resolve the tier-2 cache, lazily initializing the factory if needed.
    /// Returns the backend handle (or `None`). Used by `fetch()` — the only
    /// path that should trigger lazy init. Callers that arrive while it is
    /// being constructed wait for it.
    ///
    /// Lock discipline: the sync lock is NEVER held across an `.await`.
    async fn resolve_persistent(&self) -> Option<CacheBackendRef> {
        let open = {
            let guard = self.persistent.read_lock("persistent cache");
            match &*guard {
                PersistentSlot::None => return None,
                PersistentSlot::Ready(b) => return Some(b.clone()),
                PersistentSlot::Deferred(open) => open.clone(),
            }
        };

        // Await a clone: `open` stays unpolled, so `ptr_eq` can still compare it.
        let result = open.clone().await;

        // Settle the slot only if it still holds the factory awaited here; a
        // `set_persistent_cache*` call may have replaced it meanwhile.
        let mut guard = self.persistent.write_lock("persistent cache");
        if matches!(&*guard, PersistentSlot::Deferred(current) if current.ptr_eq(&open)) {
            *guard = match &result {
                Some(backend) => PersistentSlot::Ready(backend.clone()),
                None => PersistentSlot::None,
            };
        }
        result
    }

    /// Sync snapshot of the tier-2 cache — returns `Some` only if the slot
    /// is already `Ready`. Does NOT trigger lazy initialization. Used by
    /// invalidation and shutdown paths where we must not start an async
    /// factory (the backend doesn't exist yet, so there is nothing to
    /// invalidate or shut down).
    fn persistent_snapshot_if_ready(&self) -> Option<CacheBackendRef> {
        let guard = self.persistent.read_lock("persistent cache");
        match &*guard {
            PersistentSlot::Ready(b) => Some(b.clone()),
            _ => None,
        }
    }

    /// Register a provider under a dispatch key (`"inline"`, `"http"`,
    /// `"datasource"`, or any custom slug). Re-registration replaces the
    /// previously registered provider for that key.
    pub fn register_provider(&self, kind: &str, provider: Arc<dyn DataSourceProvider>) {
        let mut providers = self.providers.write_lock("providers");
        providers.insert(kind.to_string(), provider);
    }

    /// Snapshot the registered provider kinds. Useful for tests and
    /// host-app diagnostics.
    pub fn provider_kinds(&self) -> Vec<String> {
        self.providers
            .read_lock("providers")
            .keys()
            .cloned()
            .collect()
    }

    /// Compute the cache key the resolver would use for a given spec.
    ///
    /// Public so phase 4 (Leptos refresh button) and phase 6 (Kyomi
    /// invalidate-on-change) can compute the exact key the resolver caches
    /// under without re-implementing the hash.
    ///
    /// Hashes `(namespace, datasource, query, url, provider, mcp, tool)`
    /// strings, `rows` as canonical JSON, and `arguments` and `result` as
    /// canonical JSON (object keys sorted recursively), in that order. `None`
    /// fields contribute a sentinel byte (`0xFE`, an invalid UTF-8 start byte)
    /// so they cannot collide with a real string value of `"None"`. Field
    /// separator is `0xFF` (also invalid UTF-8) so adjacent fields can't
    /// bleed into each other ("a|b" vs "ab|").
    pub fn key_for(spec: &InlineData, namespace: Option<&str>) -> u64 {
        let mut hasher = Xxh3::new();

        let fields: [Option<&str>; 7] = [
            namespace,
            spec.datasource.as_deref(),
            spec.query.as_deref(),
            spec.url.as_deref(),
            spec.provider.as_deref(),
            spec.mcp.as_deref(),
            spec.tool.as_deref(),
        ];
        for field in fields {
            hash_string_field(&mut hasher, field);
        }

        // Inline `rows` is hashed via its canonical JSON serialization so
        // two specs with the same row data hash identically regardless of
        // hashmap iteration order. `None` rows contribute the sentinel.
        match spec.rows.as_ref() {
            Some(rows) => match canonical_json_bytes(rows) {
                Ok(bytes) => hasher.update(&bytes),
                Err(_) => hasher.update(&[HASH_NONE_SENTINEL]),
            },
            None => hasher.update(&[HASH_NONE_SENTINEL]),
        }
        hasher.update(&[HASH_FIELD_SEP]);

        // MCP tool arguments and the result block are part of the cache
        // identity: two calls with different arguments or response shapes
        // must not share a cached table. Canonical JSON makes key order in
        // `arguments` irrelevant.
        hash_json_field(&mut hasher, spec.arguments.as_ref());
        hash_json_field(&mut hasher, spec.result.as_ref());

        hasher.digest()
    }

    /// The core orchestration: tier-1 → tier-2 → in-flight dedup → provider.
    ///
    /// Returns `ResolveOutcome` (result + cache-hit flag) so the caller can
    /// classify the source under `cache_hits` vs `cache_misses` in
    /// `FetchMetadata`. Tier-1 hits hydrate from memory only; tier-2 hits
    /// also re-populate tier-1 so subsequent reads in the same session
    /// short-circuit.
    pub async fn fetch(
        &self,
        key: u64,
        request: FetchRequest,
    ) -> Result<ResolveOutcome, FetchError> {
        let primary = self.primary_snapshot();
        let persistent = self.resolve_persistent().await;
        // Snapshot the hooks `HooksRef` ONCE up front so the hooks lock is
        // never held across an `.await` and downstream sites can share the
        // same clone without re-acquiring.
        let hooks = self.hooks_snapshot();
        let source_name = request.source_name.clone();

        // ── Tier 1: in-process cache ──
        let mut tier1_expired = false;
        if let Some(entry) = primary.get(key).await {
            if !entry.is_expired() {
                let age = entry.age();
                emit_cache_hit(&hooks, key, &source_name, hooks::CacheTier::Memory, age);
                let mut metadata = entry.metadata;
                inject_fetched_at(&mut metadata, &entry.fetched_at);
                return Ok(ResolveOutcome {
                    result: FetchResult {
                        data: entry.data,
                        metadata,
                    },
                    cache_hit: true,
                    batches: None,
                });
            }
            // Expired — let it fall through; we'll overwrite on success.
            tier1_expired = true;
        }

        // ── Tier 2: persistent cache (phase 3b populates this) ──
        let mut tier2_expired = false;
        if let Some(p) = &persistent {
            if let Some(entry) = p.get(key).await {
                if !entry.is_expired() {
                    let age = entry.age();
                    // Hydrate tier-1 so subsequent reads stay in-process.
                    // Memory hydration is silent (no event) — only the
                    // logical tier-2 hit fires.
                    let _ = primary.put(key, entry.clone()).await;
                    emit_cache_hit(
                        &hooks,
                        key,
                        &source_name,
                        hooks::CacheTier::Persistent,
                        age,
                    );
                    let mut metadata = entry.metadata;
                    inject_fetched_at(&mut metadata, &entry.fetched_at);
                    return Ok(ResolveOutcome {
                        result: FetchResult {
                            data: entry.data,
                            metadata,
                        },
                        cache_hit: true,
                        batches: None,
                    });
                }
                // Expired — evict from tier-2 too.
                let _ = p.invalidate(key).await;
                tier2_expired = true;
            }
        }

        // Both tiers missed — emit one cache-miss with the most specific
        // reason we can prove. Precedence: `Invalidated` (most specific —
        // an operator explicitly cleared this key or fired a bulk
        // invalidate) wins over `Expired` (TTL elapsed naturally), which
        // wins over `NotFound` (key was never cached or was evicted by
        // some path the resolver doesn't track).
        let miss_reason = if self.consume_invalidation_reason(key) {
            hooks::MissReason::Invalidated
        } else if tier1_expired || tier2_expired {
            hooks::MissReason::Expired
        } else {
            hooks::MissReason::NotFound
        };
        emit_cache_miss(&hooks, key, &source_name, miss_reason);

        // Provider call start — fire BEFORE the dedup wait so consumers
        // see a "fetching" event for every distinct cache miss, not just
        // the first concurrent one.
        emit_progress(
            &hooks,
            hooks::Phase::Fetch,
            &source_name,
            None,
            None,
            format!(
                "Fetching {}",
                source_name.as_deref().unwrap_or("source"),
            ),
        );

        // ── In-flight dedup ──
        // If another fetch for the same key is already in flight, await its
        // shared future. Otherwise install a new shared future and run it.
        let mut wait = self.join_inflight(key, request, primary, persistent);
        let result = wait.fetch.clone().await;
        wait.answered = true;
        drop(wait);

        match result {
            Ok(fetched) => {
                let row_count = fetched.result.data.num_rows();
                emit_progress(
                    &hooks,
                    hooks::Phase::Fetch,
                    &source_name,
                    Some(row_count as u64),
                    None,
                    format!(
                        "Fetched {} ({} rows)",
                        source_name.as_deref().unwrap_or("source"),
                        row_count,
                    ),
                );
                Ok(ResolveOutcome {
                    result: fetched.result,
                    cache_hit: false,
                    batches: fetched.batches,
                })
            }
            Err(err) => {
                emit_error(&hooks, hooks::Phase::Fetch, &source_name, err.to_string());
                Err(err)
            }
        }
    }

    /// Start waiting on the in-flight request for a key, starting the request
    /// if there is none.
    fn join_inflight(
        &self,
        key: u64,
        request: FetchRequest,
        primary: CacheBackendRef,
        persistent: Option<CacheBackendRef>,
    ) -> InflightWait {
        let wait = |fetch: SharedFetch| InflightWait {
            inflight: self.inflight.clone(),
            key,
            fetch,
            answered: false,
        };
        let mut inflight = self.inflight.write_lock("inflight");
        if let Some(existing) = inflight.get_mut(&key) {
            existing.waiters += 1;
            return wait(existing.fetch.clone());
        }

        // Build the work future: dispatch to the right provider, write to
        // both cache tiers on success. The future is `'static` because it
        // owns everything it touches via `Arc` clones.
        let providers = self.snapshot_providers();
        let cache_cfg = request.cache.clone();
        let namespace = request.namespace.clone();
        let slug = request.spec.datasource.clone();

        let work = async move {
            let provider = dispatch_provider(&providers, &request.spec)?;
            let batch_result = provider.fetch_batches(request).await?;

            // Concat batches → DataTable for caching.
            let data = if batch_result.batches.is_empty() {
                DataTable::from_record_batch(RecordBatch::new_empty(
                    Arc::clone(&batch_result.schema),
                ))
            } else {
                let concat = arrow::compute::concat_batches(
                    &batch_result.schema,
                    &batch_result.batches,
                )
                .map_err(|e| FetchError::DecodeFailed(format!("concat batches: {e}")))?;
                DataTable::from_record_batch(concat)
            };

            let fetch_result = FetchResult {
                data: data.clone(),
                metadata: batch_result.metadata.clone(),
            };

            // Write-through: tier-1 always; tier-2 if configured.
            let entry = CachedEntry {
                data,
                fetched_at: SystemTime::now(),
                ttl: cache_cfg
                    .as_ref()
                    .and_then(|c| c.ttl_duration())
                    .unwrap_or(DEFAULT_TTL),
                tags: build_tags(slug.as_deref(), namespace.as_deref()),
                metadata: batch_result.metadata.clone(),
            };
            let _ = primary.put(key, entry.clone()).await;
            if let Some(p) = &persistent {
                let _ = p.put(key, entry).await;
            }
            Ok(FetchWithBatches {
                result: fetch_result,
                batches: Some(batch_result),
            })
        };

        #[cfg(not(target_arch = "wasm32"))]
        let boxed: ResolverFuture<Result<FetchWithBatches, FetchError>> = work.boxed();
        #[cfg(target_arch = "wasm32")]
        let boxed: ResolverFuture<Result<FetchWithBatches, FetchError>> = work.boxed_local();

        let future = boxed.shared();
        inflight.insert(
            key,
            Inflight {
                fetch: future.clone(),
                waiters: 1,
            },
        );
        wait(future)
    }

    /// Snapshot the provider map for use inside the inflight future. We
    /// snapshot rather than holding the lock so the future stays `'static`.
    fn snapshot_providers(&self) -> HashMap<String, Arc<dyn DataSourceProvider>> {
        self.providers.read_lock("providers").clone()
    }

    // ── Bulk invalidation API ──

    /// Drop a single entry from every cache tier. The next miss on `key`
    /// will be reported via [`hooks::ResolverHooks::on_cache_miss`] with
    /// [`hooks::MissReason::Invalidated`] rather than `NotFound`.
    pub async fn invalidate(&self, key: u64) {
        let primary = self.primary_snapshot();
        let persistent = self.persistent_snapshot_if_ready();
        let _ = primary.invalidate(key).await;
        if let Some(p) = &persistent {
            let _ = p.invalidate(key).await;
        }
        self.recently_invalidated
            .write_lock("recently_invalidated")
            .keys
            .insert(key);
    }

    /// Drop every cached entry across all tiers. The very next miss on any
    /// key will be reported as `Invalidated`; subsequent misses fall back
    /// to the regular `NotFound` / `Expired` reasoning. See the field-level
    /// docs on [`Resolver::recently_invalidated`] for why per-key tracking
    /// isn't done here (would require a `keys()` method on every backend).
    pub async fn invalidate_all(&self) {
        let primary = self.primary_snapshot();
        let persistent = self.persistent_snapshot_if_ready();
        let _ = primary.clear().await;
        if let Some(p) = &persistent {
            let _ = p.clear().await;
        }
        self.mark_bulk_invalidated();
    }

    /// Drop every entry whose source spec carried the given `datasource`
    /// slug. Useful for "datasource X was edited; invalidate all queries
    /// against it" workflows. Subject to the same single-shot
    /// `Invalidated` reporting as [`Resolver::invalidate_all`].
    pub async fn invalidate_by_slug(&self, slug: &str) {
        let tag = format!("{TAG_SLUG_PREFIX}{slug}");
        let primary = self.primary_snapshot();
        let persistent = self.persistent_snapshot_if_ready();
        let _ = primary.invalidate_by_tag(&tag).await;
        if let Some(p) = &persistent {
            let _ = p.invalidate_by_tag(&tag).await;
        }
        self.mark_bulk_invalidated();
    }

    /// Drop every entry tagged with the given namespace. Used for tenant
    /// isolation flows ("user logged out; clear their cached data").
    /// Subject to the same single-shot `Invalidated` reporting as
    /// [`Resolver::invalidate_all`].
    pub async fn invalidate_by_namespace(&self, namespace: &str) {
        let tag = format!("{TAG_NAMESPACE_PREFIX}{namespace}");
        let primary = self.primary_snapshot();
        let persistent = self.persistent_snapshot_if_ready();
        let _ = primary.invalidate_by_tag(&tag).await;
        if let Some(p) = &persistent {
            let _ = p.invalidate_by_tag(&tag).await;
        }
        self.mark_bulk_invalidated();
    }

    /// Set the bulk-pending flag so the next post-bulk miss surfaces as
    /// [`hooks::MissReason::Invalidated`]. Synchronous; the lock is never
    /// held across an `.await`.
    fn mark_bulk_invalidated(&self) {
        self.recently_invalidated
            .write_lock("recently_invalidated")
            .bulk_pending = true;
    }

    /// Check whether a miss for `key` should be reported as
    /// [`hooks::MissReason::Invalidated`]. Drains the per-key entry on
    /// first observation and consumes the bulk-pending flag at most once
    /// per bulk invalidation, so this returns `true` for at most one miss
    /// per `invalidate*` call. Called from the hot fetch path so the lock
    /// is taken briefly and never held across an `.await`.
    fn consume_invalidation_reason(&self, key: u64) -> bool {
        let mut tracker = self
            .recently_invalidated
            .write_lock("recently_invalidated");
        if tracker.keys.remove(&key) {
            return true;
        }
        if tracker.bulk_pending {
            tracker.bulk_pending = false;
            return true;
        }
        false
    }

    /// Iterate every registered provider AND cache backend, awaiting their
    /// `shutdown` hook in turn. Wired up by `ChartML::shutdown()`.
    pub async fn shutdown(&self) {
        let providers = self.snapshot_providers();
        for (_, provider) in providers {
            provider.shutdown().await;
        }
        let primary = self.primary_snapshot();
        primary.shutdown().await;
        if let Some(p) = self.persistent_snapshot_if_ready() {
            p.shutdown().await;
        }
    }
}

/// Emit a [`hooks::CacheHitEvent`] through the registered hook impl, if
/// any. Fire-and-forget via `spawn_hook`; never blocks the resolver.
fn emit_cache_hit(
    hooks: &Option<HooksRef>,
    key: u64,
    source_name: &Option<String>,
    tier: hooks::CacheTier,
    age: Duration,
) {
    let Some(h) = hooks.as_ref() else { return };
    let h = h.clone();
    let event = hooks::CacheHitEvent {
        key,
        source_name: source_name.clone(),
        tier,
        age,
    };
    hooks::spawn_hook(async move {
        h.on_cache_hit(event).await;
    });
}

/// Emit a [`hooks::CacheMissEvent`] through the registered hook impl.
fn emit_cache_miss(
    hooks: &Option<HooksRef>,
    key: u64,
    source_name: &Option<String>,
    reason: hooks::MissReason,
) {
    let Some(h) = hooks.as_ref() else { return };
    let h = h.clone();
    let event = hooks::CacheMissEvent {
        key,
        source_name: source_name.clone(),
        reason,
    };
    hooks::spawn_hook(async move {
        h.on_cache_miss(event).await;
    });
}

/// Emit a [`hooks::ProgressEvent`] through the registered hook impl.
/// `pub(crate)` so `ChartML::transform` / `render_prepared_to_svg` can
/// emit transform/render-phase progress without re-implementing the
/// snapshot dance.
pub(crate) fn emit_progress(
    hooks: &Option<HooksRef>,
    phase: hooks::Phase,
    source_name: &Option<String>,
    loaded: Option<u64>,
    total: Option<u64>,
    message: String,
) {
    let Some(h) = hooks.as_ref() else { return };
    let h = h.clone();
    let event = hooks::ProgressEvent {
        phase,
        source_name: source_name.clone(),
        loaded,
        total,
        message,
    };
    hooks::spawn_hook(async move {
        h.on_progress(event).await;
    });
}

/// Emit a [`hooks::ErrorEvent`] through the registered hook impl.
/// `pub(crate)` so `ChartML::transform` can emit transform-phase errors.
pub(crate) fn emit_error(
    hooks: &Option<HooksRef>,
    phase: hooks::Phase,
    source_name: &Option<String>,
    error: String,
) {
    let Some(h) = hooks.as_ref() else { return };
    let h = h.clone();
    let event = hooks::ErrorEvent {
        phase,
        source_name: source_name.clone(),
        error,
    };
    hooks::spawn_hook(async move {
        h.on_error(event).await;
    });
}

/// Inject `fetched_at_ms` into provider metadata on cache hits so consumers
/// can display the actual data age rather than "just now."
fn inject_fetched_at(metadata: &mut HashMap<String, serde_json::Value>, fetched_at: &SystemTime) {
    if let Ok(d) = fetched_at.duration_since(SystemTime::UNIX_EPOCH) {
        metadata.insert(
            "fetched_at_ms".to_string(),
            serde_json::Value::from(d.as_millis() as f64),
        );
    }
}

/// Build the tag list applied to `CachedEntry` on write. `slug` and
/// `namespace` are optional — entries without one of them simply skip the
/// corresponding tag (no empty-string tag pollution).
fn build_tags(slug: Option<&str>, namespace: Option<&str>) -> Vec<String> {
    let mut tags = Vec::new();
    if let Some(slug) = slug {
        tags.push(format!("{TAG_SLUG_PREFIX}{slug}"));
    }
    if let Some(ns) = namespace {
        tags.push(format!("{TAG_NAMESPACE_PREFIX}{ns}"));
    }
    tags
}

/// Hash one optional string field with the sentinel/separator framing used
/// by [`Resolver::key_for`].
fn hash_string_field(hasher: &mut Xxh3, field: Option<&str>) {
    match field {
        Some(s) => hasher.update(s.as_bytes()),
        None => hasher.update(&[HASH_NONE_SENTINEL]),
    }
    hasher.update(&[HASH_FIELD_SEP]);
}

/// Hash one optional JSON-valued field (canonical JSON with sentinel/sep).
fn hash_json_field<T: serde::Serialize>(hasher: &mut Xxh3, field: Option<&T>) {
    match field {
        Some(value) => match canonical_json_bytes(value) {
            Ok(bytes) => hasher.update(&bytes),
            Err(_) => hasher.update(&[HASH_NONE_SENTINEL]),
        },
        None => hasher.update(&[HASH_NONE_SENTINEL]),
    }
    hasher.update(&[HASH_FIELD_SEP]);
}

/// Serialize a value as canonical JSON: object keys sorted recursively so
/// equal values in a different key order produce identical bytes.
fn canonical_json_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let value = serde_json::to_value(value)?;
    let mut out = Vec::new();
    write_canonical_json(&value, &mut out)?;
    Ok(out)
}

fn write_canonical_json(
    value: &serde_json::Value,
    out: &mut Vec<u8>,
) -> Result<(), serde_json::Error> {
    match value {
        serde_json::Value::Object(map) => {
            out.push(b'{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, key)?;
                out.push(b':');
                write_canonical_json(&map[key], out)?;
            }
            out.push(b'}');
        }
        serde_json::Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out)?;
            }
            out.push(b']');
        }
        other => serde_json::to_writer(out, other)?,
    }
    Ok(())
}

/// Apply the design-doc dispatch routing. A block with `mcp` always routes to
/// the provider registered as `"mcp"` (an explicit `provider` does not
/// override `mcp`). Otherwise an explicit `provider` key wins over the
/// inferred shape (rows → inline, url → http, datasource → datasource).
/// Returns the `Arc` so the caller can `await` the trait method without
/// holding any lock.
fn dispatch_provider(
    providers: &HashMap<String, Arc<dyn DataSourceProvider>>,
    spec: &InlineData,
) -> Result<Arc<dyn DataSourceProvider>, FetchError> {
    let kind = if spec.mcp.is_some() {
        "mcp"
    } else if let Some(kind) = spec.provider.as_deref() {
        kind
    } else if spec.rows.is_some() {
        "inline"
    } else if spec.url.is_some() {
        "http"
    } else if spec.datasource.is_some() {
        "datasource"
    } else {
        return Err(FetchError::Other(
            "no dispatch match for spec — needs one of `provider`, `mcp`, `rows`, `url`, or `datasource`"
                .to_string(),
        ));
    };

    providers
        .get(kind)
        .cloned()
        .ok_or_else(|| FetchError::ProviderNotFound {
            kind: kind.to_string(),
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn empty_inline() -> InlineData {
        InlineData {
            provider: None,
            rows: None,
            url: None,
            endpoint: None,
            cache: None,
            datasource: None,
            query: None,
            ..Default::default()
        }
    }

    #[test]
    fn key_for_is_deterministic() {
        let spec = InlineData {
            datasource: Some("warehouse".into()),
            query: Some("SELECT 1".into()),
            ..empty_inline()
        };
        let k1 = Resolver::key_for(&spec, Some("ns"));
        let k2 = Resolver::key_for(&spec, Some("ns"));
        assert_eq!(k1, k2);
    }

    #[test]
    fn key_for_namespace_changes_key() {
        let spec = InlineData {
            datasource: Some("warehouse".into()),
            ..empty_inline()
        };
        let k1 = Resolver::key_for(&spec, Some("tenant-a"));
        let k2 = Resolver::key_for(&spec, Some("tenant-b"));
        assert_ne!(k1, k2);
    }

    #[test]
    fn key_for_none_distinguishes_from_literal_none_string() {
        let spec_none = InlineData {
            datasource: None,
            url: Some("https://x".into()),
            ..empty_inline()
        };
        let spec_literal = InlineData {
            datasource: Some("None".into()),
            url: Some("https://x".into()),
            ..empty_inline()
        };
        // Sentinel byte must NOT collide with the literal "None" string.
        assert_ne!(
            Resolver::key_for(&spec_none, None),
            Resolver::key_for(&spec_literal, None),
        );
    }

    #[test]
    fn key_for_field_separator_prevents_bleed() {
        // `(datasource="ab", query=None)` must hash differently from
        // `(datasource="a", query="b")` — without a separator they'd both
        // serialize to "ab".
        let merged = InlineData {
            datasource: Some("ab".into()),
            ..empty_inline()
        };
        let split = InlineData {
            datasource: Some("a".into()),
            query: Some("b".into()),
            ..empty_inline()
        };
        assert_ne!(
            Resolver::key_for(&merged, None),
            Resolver::key_for(&split, None),
        );
    }

    #[test]
    fn key_for_arguments_and_result_change_key() {
        let base = InlineData {
            mcp: Some("trakkt".into()),
            tool: Some("list_issues".into()),
            arguments: Some(json!({"team_key": "KYO", "limit": 10})),
            result: Some(Box::new(crate::result::ResultSpec {
                format: crate::result::ResultFormat::Records,
                path: Some("results".into()),
            })),
            ..empty_inline()
        };
        let reordered = InlineData {
            arguments: Some(json!({"limit": 10, "team_key": "KYO"})),
            ..base.clone()
        };
        assert_eq!(
            Resolver::key_for(&base, None),
            Resolver::key_for(&reordered, None),
            "arguments key order must not affect the cache key"
        );

        let other_arguments = InlineData {
            arguments: Some(json!({"team_key": "KYO", "limit": 11})),
            ..base.clone()
        };
        assert_ne!(
            Resolver::key_for(&base, None),
            Resolver::key_for(&other_arguments, None),
            "different arguments need different keys"
        );

        let other_result = InlineData {
            result: Some(Box::new(crate::result::ResultSpec {
                format: crate::result::ResultFormat::Records,
                path: Some("items".into()),
            })),
            ..base.clone()
        };
        assert_ne!(
            Resolver::key_for(&base, None),
            Resolver::key_for(&other_result, None),
            "different result blocks need different keys"
        );

        let other_mcp = InlineData {
            mcp: Some("other".into()),
            ..base.clone()
        };
        assert_ne!(
            Resolver::key_for(&base, None),
            Resolver::key_for(&other_mcp, None),
            "different mcp connections need different keys"
        );

        let other_tool = InlineData {
            tool: Some("other_tool".into()),
            ..base.clone()
        };
        assert_ne!(
            Resolver::key_for(&base, None),
            Resolver::key_for(&other_tool, None),
            "different mcp tools need different keys"
        );
    }

    #[test]
    fn dispatch_provider_mcp_routes_to_mcp_or_reports_not_found() {
        let spec = InlineData {
            mcp: Some("trakkt".into()),
            tool: Some("list_issues".into()),
            result: Some(Box::new(crate::result::ResultSpec {
                format: crate::result::ResultFormat::Records,
                path: None,
            })),
            ..empty_inline()
        };
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = [(
            "mcp".to_string(),
            Arc::new(InlineProvider::new()) as Arc<dyn DataSourceProvider>,
        )]
        .into_iter()
        .collect();
        assert!(dispatch_provider(&providers, &spec).is_ok());

        let err = dispatch_provider(&HashMap::new(), &spec)
            .err()
            .expect("missing mcp provider must error");
        assert!(matches!(err, FetchError::ProviderNotFound { ref kind } if kind == "mcp"));
    }

    #[test]
    fn dispatch_provider_mcp_wins_over_explicit_provider() {
        let spec = InlineData {
            provider: Some("custom".into()),
            mcp: Some("trakkt".into()),
            tool: Some("list_issues".into()),
            result: Some(Box::new(crate::result::ResultSpec {
                format: crate::result::ResultFormat::Records,
                path: None,
            })),
            ..empty_inline()
        };
        // Only "mcp" is registered: reaching Ok proves the mcp identifier
        // routed to it instead of the explicit "custom" provider.
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = [(
            "mcp".to_string(),
            Arc::new(InlineProvider::new()) as Arc<dyn DataSourceProvider>,
        )]
        .into_iter()
        .collect();
        assert!(dispatch_provider(&providers, &spec).is_ok());
    }

    #[test]
    fn dispatch_provider_precedence_explicit_wins() {
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = [(
            "custom".to_string(),
            Arc::new(InlineProvider::new()) as Arc<dyn DataSourceProvider>,
        )]
        .into_iter()
        .collect();
        let spec = InlineData {
            provider: Some("custom".into()),
            // rows would normally route to "inline", but explicit wins.
            rows: Some(vec![]),
            ..empty_inline()
        };
        // We can't compare trait objects, but `is_ok()` is sufficient: the
        // ONLY registered provider key is "custom", so reaching `Ok` means
        // dispatch picked it. Routing rows alone (no `provider`) would
        // search for "inline", which is unregistered → would return
        // `ProviderNotFound`.
        assert!(dispatch_provider(&providers, &spec).is_ok());
    }

    #[test]
    fn dispatch_provider_inferred_inline() {
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = [(
            "inline".to_string(),
            Arc::new(InlineProvider::new()) as Arc<dyn DataSourceProvider>,
        )]
        .into_iter()
        .collect();
        let spec = InlineData {
            rows: Some(vec![]),
            ..empty_inline()
        };
        assert!(dispatch_provider(&providers, &spec).is_ok());
    }

    #[test]
    fn dispatch_provider_missing_kind_errors() {
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = HashMap::new();
        let spec = InlineData {
            datasource: Some("warehouse".into()),
            ..empty_inline()
        };
        let err = dispatch_provider(&providers, &spec).err().expect("dispatch must error");
        assert!(matches!(err, FetchError::ProviderNotFound { ref kind } if kind == "datasource"));
    }

    #[test]
    fn dispatch_provider_unmatched_spec_errors() {
        let providers: HashMap<String, Arc<dyn DataSourceProvider>> = HashMap::new();
        let spec = empty_inline();
        let err = dispatch_provider(&providers, &spec).err().expect("dispatch must error");
        assert!(matches!(err, FetchError::Other(_)));
    }

    // ── PersistentSlot / factory tests ──────────────────────────────────

    /// Minimal `CacheBackend` impl for testing the persistent slot plumbing.
    struct MockBackend;

    #[cfg_attr(not(target_arch = "wasm32"), async_trait)]
    #[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
    impl CacheBackend for MockBackend {
        async fn get(&self, _key: u64) -> Option<CachedEntry> {
            None
        }
        async fn put(&self, _key: u64, _entry: CachedEntry) -> Result<(), CacheError> {
            Ok(())
        }
        async fn invalidate(&self, _key: u64) -> Result<(), CacheError> {
            Ok(())
        }
        async fn invalidate_by_tag(&self, _tag: &str) -> Result<(), CacheError> {
            Ok(())
        }
        async fn clear(&self) -> Result<(), CacheError> {
            Ok(())
        }
        async fn shutdown(&self) {}
    }

    #[test]
    fn test_persistent_slot_default_is_none() {
        let resolver = Resolver::new();
        assert!(resolver.persistent_snapshot_if_ready().is_none());
    }

    #[test]
    fn test_set_persistent_cache_still_works() {
        let resolver = Resolver::new();
        let backend: CacheBackendRef = SharedRef::new(MockBackend);
        resolver.set_persistent_cache(backend);
        assert!(resolver.persistent_snapshot_if_ready().is_some());
    }

    #[test]
    fn test_persistent_cache_factory_stores_deferred() {
        let resolver = Resolver::new();
        resolver.set_persistent_cache_factory(|| async {
            Some(SharedRef::new(MockBackend) as CacheBackendRef)
        });
        // Factory hasn't fired yet — sync snapshot must be None
        assert!(resolver.persistent_snapshot_if_ready().is_none());
    }

    #[tokio::test]
    async fn test_persistent_cache_factory_resolves_on_fetch() {
        let resolver = Resolver::new();
        resolver.set_persistent_cache_factory(|| async {
            Some(SharedRef::new(MockBackend) as CacheBackendRef)
        });
        // resolve_persistent triggers the factory
        let result = resolver.resolve_persistent().await;
        assert!(result.is_some());
        // After resolution the slot is Ready — sync snapshot works now
        assert!(resolver.persistent_snapshot_if_ready().is_some());
    }

    #[tokio::test]
    async fn test_persistent_cache_set_while_factory_runs_is_kept() {
        let resolver = Resolver::new();
        let (opened, open) = tokio::sync::oneshot::channel::<()>();
        resolver.set_persistent_cache_factory(move || async move {
            open.await.expect("sender lives until sent");
            None
        });
        let replace = async {
            resolver.set_persistent_cache(SharedRef::new(MockBackend));
            opened.send(()).expect("the factory is waiting");
        };
        let (first, ()) = futures::join!(resolver.resolve_persistent(), replace);
        assert!(first.is_none());
        assert!(resolver.persistent_snapshot_if_ready().is_some());
    }

    #[tokio::test]
    async fn test_persistent_cache_factory_none_result() {
        let resolver = Resolver::new();
        resolver.set_persistent_cache_factory(|| async { None });
        let result = resolver.resolve_persistent().await;
        assert!(result.is_none());
        // After a None factory result the slot becomes None — subsequent
        // resolve_persistent calls return None without re-running the factory
        let result2 = resolver.resolve_persistent().await;
        assert!(result2.is_none());
        assert!(resolver.persistent_snapshot_if_ready().is_none());
    }

    #[test]
    fn test_persistent_cache_factory_replaces_previous() {
        let resolver = Resolver::new();
        // Set a ready backend
        let backend: CacheBackendRef = SharedRef::new(MockBackend);
        resolver.set_persistent_cache(backend);
        assert!(resolver.persistent_snapshot_if_ready().is_some());

        // Now set a factory — it replaces the ready backend
        resolver.set_persistent_cache_factory(|| async {
            Some(SharedRef::new(MockBackend) as CacheBackendRef)
        });
        // Sync snapshot returns None because the slot is now Deferred
        assert!(resolver.persistent_snapshot_if_ready().is_none());
    }
}
