# chartml-leptos

Leptos components, hooks, and tooltip context for rendering ChartML charts in reactive Leptos apps.

Part of [ChartML](https://chartml.org) — declarative chart markup powered by Rust.

## Usage

```toml
[dependencies]
chartml-leptos = "6"
```

Provides:
- `ChartMLChart` — reactive chart component that re-renders on spec/data changes and resizes via `ResizeObserver`.
- `use_chartml` / `use_chartml_configured` — hooks for accessing the `ChartML` instance from context.
- `ParamsControls` — UI controls bound to a chart's interactive parameters.
- `TooltipState` + `provide_tooltip_context` / `use_tooltip` — shared tooltip state across charts on a page.
- `CHARTML_CSS` — chart stylesheet as a `&'static str` for SSR or non-Leptos embedding. The `ChartMLChart` component injects this automatically on mount.

## Your own view for a failed chart

`ChartMLChart` shows the error message with a Retry button. Pass `error_view` to draw your own view for some or all failures:

```rust
use std::sync::Arc;
use chartml_leptos::{ChartError, ChartMLChart, ErrorRenderer};
use leptos::prelude::*;

let error_view: ErrorRenderer = Arc::new(|error: ChartError| {
    if !error.message.contains("sign in") {
        return None; // ChartML's own block
    }
    let retry = error.retry;
    Some(view! {
        <div role="alert">
            <p>{error.message}</p>
            <button type="button" on:click=move |_| retry.run(())>"Retry"</button>
        </div>
    }.into_any())
});

view! { <ChartMLChart spec chartml error_view=error_view /> }
```

`error.message` is the text ChartML's own block shows, and `error.retry` fetches the chart again. A returned view replaces the whole block, including its `role="alert"`, so it must announce the error itself. `None` keeps ChartML's block.

See [chartml.org](https://chartml.org) for full documentation.
