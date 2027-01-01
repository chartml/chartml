# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [6.3.0] - 2027-01-02

### Added

- A chart with nothing to show draws a plain "No data" at its usual size, under
  its title, instead of an error or an empty frame. It takes the theme's
  secondary text colour and has the class `chartml-no-data`. When there is
  nothing to show and the data's columns are known, a column that `visualize`
  names and the data does not have is an error, including one that is ignored
  while there is data (`compareWith`, `marks`). Data with no rows and no known
  columns cannot be checked.
- **`data.columns`** on inline, `url` and `mcp` sources and on `type: source`
  components names a source's columns and their types. An older release refuses
  it on a data descriptor and ignores it on a source component.
- **`chartml-core`**: `ChartRenderer::nothing_to_show` (with a default),
  `ChartML::nothing_to_show`, the `no_data` module (`check_columns`, `element`,
  `unplottable`, `Plotted`, `NO_DATA_TEXT`, `NO_DATA_CLASS`),
  `DataTable::has_value`, `data::apply_declared_columns`, and
  `spec::ColumnType` and `spec::DeclaredColumns`.
- **`chartml-core`**: `StackLayout::layout_present` stacks only the pairs of
  category and series given to it.

### Changed

- **Rust callers of `chartml-core` must change the following**; YAML is read and
  written as before.
  - `InlineData` has a new public field, `columns`. Add `..Default::default()`
    to struct literals.
  - `SourceSpec` has a new public field, `columns`. Add `columns: None` to
    struct literals.
  - `InlineData::result` is now `Option<Box<ResultSpec>>`. Write
    `result: Some(Box::new(spec))`, and take the value out with
    `result.map(|boxed| *boxed)`. Read it with `as_deref()`
    to get `Option<&ResultSpec>`, or `as_deref().cloned()` for an owned copy.
  - `MarginConfig` has new public fields, `top_padding_given`,
    `bottom_padding_given` and `labels_above_marks`. Add `..Default::default()`
    to struct literals.

- A metric card with an empty value shows "No data" instead of "—".

### Fixed

- **`chartml-chart-cartesian`**: every bar starts at zero. Horizontal bars with
  negative values were drawn from the left edge, so a negative one looked
  positive; negative grouped and stacked vertical bars hung below their own
  value. In a stack with both signs the positive values now run up from zero and
  the negative ones down, where they covered each other and could leave the
  chart, and only the far end of each side is rounded. A negative horizontal
  bar's value label sits past its left end, or just across zero when there is
  no room. Charts with no negative values draw as before.
- **Crowded charts** (bar, line, area, combined, scatter, pie): the marks keep
  at least half the chart's height, which does not change. Room is taken from
  the padding, then from legend rows (down to one), then from x labels (cut to
  four letters), then the last legend row, then the labels altogether: a name
  that cannot show one letter is not drawn. An x axis title stays. A pie gives
  up its padding and extra legend rows before it shrinks. Charts that are not
  crowded draw as before. `chartml-core` gains `LegendBlock::fitted`,
  `margins::X_AXIS_TITLE_ROW` and the `MarginConfig` fields
  `top_padding_given`, `bottom_padding_given` and `labels_above_marks`, with
  which data labels keep the padding they sit in.
- **`chartml-chart-cartesian`**: the category names of horizontal bars take at
  most half the width; a longer name is cut with an ellipsis and shown in full
  on hover. Names that fit draw as before.
- **`chartml-chart-cartesian`** and **`chartml-chart-scatter`**: the numbers
  under horizontal bars, scatter and bubble charts no longer draw over each
  other on a narrow chart: fewer are drawn, always with the first. Axes whose
  numbers fit draw as before. `chartml-core` gains
  `layout::labels::value_tick_stride`.
- **`chartml-chart-cartesian`**: a value axis whose format writes SI prefixes
  (type `s`) no longer gets a second suffix (`1kK`). The axis still writes `K`
  and `B`, and its zero tick reads `0` where it read `0K`. `chartml-core` gains
  `NumberFormatter::writes_si_prefix`.
- **`chartml-core`**: an SI format with a precision chooses its prefix after
  rounding, everywhere it is used: 999,999 with `.3~s` reads `1M`, not `1000k`.
  A precision smaller than the digits before the prefix now rounds them too, as
  d3 does: 123,456 with `.2s` reads `120k`, not `123k`.
- **`chartml-chart-scatter`**: scatter and bubble charts use an axis `format`
  on that axis, as the other value axes do, where they ignored it. With a y
  format the left margin is sized to the labels, up to half the width. With no
  format the chart is unchanged. `chartml-core` gains
  `layout::labels::format_axis_value`.
- **`chartml-chart-metric`**: a number too long for its card is drawn smaller,
  down to 14px, instead of being cut off; a card too narrow for that breaks it.
  A number that fits with room to spare draws as before; one within a few
  pixels of the padding may be a little smaller, so that it is not split in a
  wide host font such as DejaVu Sans or Verdana. The card keeps its width in a
  parent sized by its content, such as a flex row. A card with a value is now a
  CSS size container that sets `width` and `min-width` inline, so a host that
  restyles either needs `!important`. It reads `--chartml-metric-value-size` and
  `--chartml-metric-card-padding` with the previous sizes as defaults: a host
  that restyled either property with `!important` should set the variable
  instead. With `chartml.css` loaded, the label of a card with no value moves
  with the padding variable too.
- **`chartml-chart-cartesian`**: the first rotated labels of an x axis are no
  longer cut off at the chart's left edge. When they would be, the left margin
  is widened to hold them and the plot is narrower by that much, but never by
  more than a quarter of its width: past that, a long label is still cut, later
  than before. Charts whose labels were already whole draw as before.
- **`chartml-chart-cartesian`**: a combined chart with rotated x labels now
  keeps the room below the axis that bar, line and area charts keep, so its
  labels are no longer cut to a few letters. Its plot is shorter by that much,
  but never by more than a quarter, unless four letters of each label need
  more: in a short chart the labels are cut to the room that leaves. A chart whose labels were not cut draws as before.

- The built-in aggregate's `=`, `!=` and `in` filters compare numbers by value,
  so `2.0` in the data equals a written `2`. A chart filtered on a number may
  now show rows it wrongly left out, or leave out rows it wrongly showed.
- The built-in aggregate applies a filter on an input column to the rows before
  aggregating them, as DataFusion does, instead of to the results, where it
  dropped every row. It also refuses a measure, dimension or filter column that
  the data does not have, which read as empty or zero. Charts can show
  different, correct numbers.
- The built-in aggregate's filters follow SQL: `between`, `notIn`,
  `startsWith` and `endsWith` apply instead of being ignored, `<`, `>`, `<=`
  and `>=` order text and dates too, and an empty value passes only `isNull`.
  A number compared with text is read as text, so `"2"` equals 2, and a date
  compared with a timestamp is its midnight.
  As in DataFusion, rules on measures and rules on other columns are two
  groups, and with the `or` combinator a row must still pass each group.
- DataFusion divides whole numbers in a measure's expression into decimals, as
  the built-in engine does, so 1 of 4 is 0.25 and no longer 0; dividing them by
  0 gives no value instead of failing. Charts can show different, correct
  numbers.
- A `variance` aggregation run by DataFusion computes the sample variance
  instead of failing.
- The built-in aggregate gives one row for measures with no dimensions over no
  rows, as SQL does: `count` and `countDistinct` are 0, every other
  aggregation is empty, and so is a ratio of them. A ratio of counts that a
  DataFusion aggregate filtered down to no rows is empty too, where it failed.
- A SQL, aggregate or forecast step whose result has no rows now succeeds and
  keeps its columns, instead of failing.
- A synchronous render of a source that has to be fetched now says so, and an
  inline source with no `rows` is an error (`InlineProvider` included); write
  `rows: []` for a source with no rows.
- **`chartml-chart-cartesian`**, **`chartml-core`**: line, area, stacked,
  grouped and combined charts searched their rows or categories again for every
  point, so large charts took minutes to draw. Each category is now looked up
  once, and a line or unstacked area series walks only its own
  points. This alone changes no drawing.
- **`chartml-chart-cartesian`**, **`chartml-core`**: a stacked or normalized bar
  chart built an empty segment for every pair of category and series that had no
  row. Only pairs with a row are built now. This alone changes no drawing.

## [6.2.0] - 2026-12-26

### Added

- **`chartml-leptos`**: `ChartMLChart` takes an optional `error_view`
  (`ErrorRenderer`), the host's own view for a failed chart. It receives a
  `ChartError` with the message ChartML would show and a `retry` callback. A
  returned view replaces the whole `.chartml-error` block, including its
  `role="alert"`; `None`, or no `error_view`, keeps ChartML's block. The new
  public field on `ChartMLChartProps` breaks code that builds that struct with
  a literal; 6.2.0 ships this as a minor release, and `view!` and the props
  builder are unaffected.

### Fixed

- **`chartml-core`**, **`@chartml/core`**: a transform over several named
  sources failed with "table not found" when some were served from a cache and
  others were fetched or registered by the host. Every source now reaches the
  transform. `FetchedChart::batch_sources` from `fetch` now always holds every
  source.
- **`chartml-core`**, **`@chartml/core`**: a fetch that arrived while the
  persistent cache was still opening skipped it, so it neither read nor wrote
  that cache. Such callers now wait for it to open. A first fetch that is
  dropped while the cache is opening no longer leaves it unopened.
- **`chartml-core`**, **`@chartml/core`**: a fetch that was dropped before it
  was answered stayed in flight, so a later fetch of the same source could be
  answered with what it had been told before. One source failing drops the
  others of its chart, so a retry after putting the cause right (signing in)
  could fail once more. A request that nobody is waiting for is now discarded.

## [6.1.0] - 2026-12-22

### Added

- **`chartml-core`**, **`@chartml/core`** (CHA-60): MCP data sources and
  `result` response decoding. `InlineData` gains `mcp` (connection slug),
  `tool`, `arguments` (JSON object) and `result` (`format`: `records`,
  `columns_rows` or `csv`; optional dot-separated `path`). `mcp` blocks route
  to the provider registered as `"mcp"` (ChartML ships none; without one the
  fetch fails with `FetchError::ProviderNotFound`); `url` blocks with
  `result` use it and without it keep the existing wrapper-key guessing.
  Decoding is strict: a mismatch is `FetchError::DecodeFailed` naming what was
  expected and what was found, with no fallback between formats. The public
  `chartml_core::decode_result(payload, result)` lets a host decode a payload
  it fetched itself with the same code. Cache keys also hash `mcp`, `tool`
  and the canonical JSON of `arguments` and `result`. The source-combination
  validation rules are enforced at parse time, and named-source maps whose
  names happen to be `mcp`, `tool`, `arguments` or `result` still parse as
  named sources. The published JSON schema, specification, quick reference
  and examples describe the new source and `result` block; the npm
  TypeScript definitions and JS provider request shape include the new
  fields. Serialization of `ChartSpec`, `InlineData` and `VisualizeSpec` omits
  absent optional fields, so parsed specs round-trip and these structs no
  longer emit schema-rejected nulls. New public fields on `InlineData` break
  Rust struct-literal construction; 6.1.0 ships this as a minor release, and
  callers should add `..Default::default()` to struct literals.

## [6.0.0] - 2026-11-28

### Added

- **`chartml-core`**: a chart's `title` now shows exactly once on every output
  path (CHA-59). Where no host draws a heading (`renderToSvg` and
  `renderToSvgAsync` in `@chartml/core`, the React and markdown components,
  `render_to_png`, `renderToElement`) the engine draws the title at the top of
  the SVG in the chart's resolved title font, inside the requested size: the
  SVG's width and height are unchanged and the chart takes the space the title
  leaves, so every titled chart's SVG has a title band and a plot that is
  shorter by that band. A title too long for the width is cut with an ellipsis
  and keeps its full text as the SVG `<title>`. A host that draws its own
  heading (the Leptos component) passes `title_heading` and gets none from the
  engine; a metric card keeps its title in the card (CHA-49). New
  `ChartElement::Title` (type `title`) carries an SVG `<title>`.
- **`chartml-chart-cartesian`**: a rotated (45 degree) x axis label too long to
  stay inside the SVG is cut with an ellipsis, measured in the axis font, and
  keeps its full text as its SVG `<title>`; no rotated label leaves the SVG.

- **`chartml-core`**: named styles and config defaults now apply to charts
  (CHA-48). `register_component` stores a `type: style` component by name and
  each `type: config` as a default; until now both were accepted and
  discarded. Each chart renders with the registered configs' styles in
  registration order, then a config in its own document, then its own
  `style:` (a name or an inline object), then `visualize.style`, each
  deep-merged field by field over the last (spec.md "Resolution Order").
  Style and config components in the same document as a chart apply to it
  too. A chart or config naming a style that is not registered fails with
  `ChartError::InvalidSpec` naming the style; it never falls back to the
  defaults. A re-registered style replaces the earlier one of that name.
  `ChartML::clear_configs` (`clearConfigs()` in `@chartml/core`) removes the
  registered configs so a host can register its current defaults again.
  `register_component` with several components registers all of them or,
  when one fails, none.
- **`chartml-core`**: style fields that were parsed but never drawn now take
  effect, inline or from a named style: `fonts.title` / `fonts.axis` /
  `fonts.dataLabel` (family, size, weight, colour), `showDots: false`,
  `strokeWidth`, `grid.opacity`, and `legend.position` (`top`, `right`,
  `bottom`, `left`, `none`) with `legend.orientation` (`horizontal`,
  `vertical`) on bar, line, area, combo, scatter, bubble, pie and doughnut
  charts. Font weights must be a whole number from 1 to 1000 or `normal`,
  `bold`, `bolder` or `lighter` (a number written as a string, such as
  `"600"`, stays accepted); any other weight, a font size of 0 or less, a
  negative `strokeWidth`, a `grid.opacity` or `fillOpacity` outside 0 to 1,
  or an unknown legend value fails with
  `ChartError::InvalidSpec` naming the field. Named and config styles pass the
  same colour check as inline styles.
- **`chartml-core`**: `ChartML::resolve_chart_style`,
  `ChartML::resolve_chart_from_yaml` and `ChartML::chart_theme`, for hosts that
  lay out around a chart (its height, its title font) before its data
  arrives.
- **`chartml-core`**: new `Theme` fields `title_color`, `axis_label_color`,
  `data_label_font_family`, `data_label_font_size`, `data_label_font_weight`
  and `data_label_color`, with `Theme::axis_text_color()` and
  `Theme::data_label_text_color()`; `TextStyle::data_label`. Defaults leave
  output unchanged.
- **`chartml-core`**: legend placement in `layout::legend`
  (`LegendPlacement`, `LegendPosition`, `LegendOrientation`, `LegendBlock`,
  `LegendReserve`, `LEGEND_GAP`, `SIDE_LEGEND_MAX_WIDTH_FRACTION`,
  `calculate_vertical_legend_layout`, `legend_item_elements`,
  `LegendConfig::for_theme`, `LegendBlock::for_chart` / `for_series` /
  `group`) and `layout::GridConfig`, shared by the chart crates. `ChartStyleSpec`,
  `GridSpec`, `FontsSpec`, `FontSpec` and `LegendSpec` implement `Default`;
  `LegendConfig` implements `Debug` and `Clone`.
- **`chartml-core`**: `element::EXPLICIT_PAINT_CLASS` (`explicit-paint`)
  and `element::paint_class`. Axis labels, data labels and grid lines whose
  colour the chart chose (a style's axis, data label or grid colour, a
  field's `dataLabels.color`, a line's series-coloured labels) carry the
  class, and the stylesheet `chartml-leptos` injects no longer replaces their
  colour with the page theme's (`--chartml-text-secondary`,
  `--chartml-grid`), nor a style's `grid.opacity` with its default 0.5. Charts
  coloured by the theme render unchanged.
- **`chartml-chart-cartesian`**: area charts read `style.fillOpacity` (0 to
  1, default 0.6), as spec.md documented; they always drew 0.6. A value
  outside 0 to 1 fails with `ChartError::InvalidSpec`.
- **`chartml-chart-cartesian`**: single-field line charts
  (`rows: { field, dataLabels: { show: true } }`) and horizontal bar charts
  draw their data labels; both drew none. Horizontal labels sit just past the
  bar end (`top`, the default, with room kept on the right for the widest
  label in the data label font), in its middle (`center`) or inside its start
  (`bottom`). Combo charts draw their line fields' labels with the same
  helper as line charts, so `position: bottom` now puts them below the point.
- **`chartml-chart-scatter`**: scatter and bubble charts read `style.grid`
  (visibility, colour, opacity, dash pattern), which they ignored.
- **`chartml-leptos`**: the title heading uses the chart's resolved title
  font and colour, and the loading placeholder reserves the resolved style's
  height, including a height from a named or config style.
- **Schema**: `fonts.axis.weight` and `fonts.dataLabel.color`, which the
  engine applies, are documented. Every font `weight` is the new `FontWeight`
  definition: a whole number from 1 to 1000, or `normal`, `bold`, `bolder` or
  `lighter`, as the renderer accepts (keywords are lowercase). The renderer
  also keeps accepting a number written as a string (`"600"`) for stored
  specs; the schema does not list that form.
- **`chartml-chart-table`** (CHA-22): per-column `align` (`left`, `center`,
  `right`) and `width` (pixels, or `auto`) are drawn, and the cell padding
  reads `--chartml-table-cell-padding` with the theme's value as the default;
  all three were in the schema and ignored. `style.pageSize` is in the schema
  (an integer of 1 or more, default 50). A non-positive pixel width fails with
  an error.
- **`chartml-chart-table`**, **`chartml-core`**, **`chartml-leptos`**,
  **`@chartml/core`**, **`@chartml/react`**, **`@chartml/markdown-react`**
  (CHA-30): a table with more rows than `style.pageSize` renders one page at a
  time, with Previous and Next buttons and a status line. The page is chosen
  by `RenderOptions.table_page` / `ChartConfig.table_page` (`tablePage` in
  JS, counted from 0; a page past the last is an error) and
  `ChartML::render_from_yaml_with_params_page`. A host controller moves
  between pages: `chartml_leptos::TablePager` (used by the Leptos component),
  `attachTablePager(container, onPageChange)` in `@chartml/core` (used by the
  React and markdown-react components). Static output (an SVG file, PNG,
  markdown) shows page 1 with disabled buttons. New in `chartml-core`:
  `ChartElement::Html` and `HtmlTag`, and the `table_pager` module that holds
  the `data-chartml-*` names the controllers read.
- **`chartml-core`**: new public `paint` module (`is_safe_paint`,
  `validate_chart_spec`, `validate_palette`), the colour and font family
  check described under Security, and a `title` module (`TitleBand`,
  `TITLE_CLASS`) that draws the SVG title (CHA-59). New `Theme` methods
  `table_header_letter_spacing_em`, `validate_table_header_letter_spacing`
  and `validate_table_cell_padding`.
- **`chartml-core`**: `ChartRenderer::draws_own_title` (a default method, `false`;
  a renderer that draws the title itself, such as the metric card, returns
  `true` so the engine adds none), `svg::is_attr_name`, `HtmlTag::name`,
  `layout::labels::TEXT_ASCENT_FRACTION`, `TextMetrics::from_theme_data_label`,
  `GridConfig::from_config_with_defaults`,
  `MarginConfig::bottom_legend_extent`; and `ColumnAlign`, `ColumnWidth` and
  `AutoWidth` in `spec`.
- **`chartml-chart-metric`** (CHA-14): a metric card shorter than 150px uses a
  compact layout (smaller padding and type) and keeps its trend inside the
  card; cards with and without a trend keep the same value band. Taller cards
  are unchanged.
- **Schema** (CHA-51): the published JSON Schema accepts what the renderer
  accepts. Data is a name, one descriptor or a map of names to descriptors;
  sources may be inline, http or host-registered; a chart's `style` is a name
  or an inline object (with `width`, `curveType` and `fillOpacity`); range-mark
  rows take `mark`, `upper` and `lower` instead of `field`; the `bubble` chart
  type, a named `params` block and the axis `nice` flag are accepted. A
  `type: config` must name a style, as the parser already required.

### Changed

- **`chartml-core`: breaking Rust API changes since 5.2.0 (the latest
  crates.io release).** `cargo semver-checks` reports every item in the first
  three groups; the fourth is a field type change it does not check. A chart
  crate published before this release does not compile against this
  `chartml-core`, so every chart crate is released together with it and
  requires the new core version (CHA-58).
  - **Struct literals that need new fields** (add the field, or build from
    `Default`/`..Default::default()` where it exists): `FieldSpec` has new
    `align: Option<ColumnAlign>` and `width: Option<ColumnWidth>` (table
    column settings, CHA-22); `ChartConfig` and `RenderOptions` have new
    `table_page: Option<usize>` (CHA-30) and `title_heading: bool` (CHA-49;
    `RenderOptions` is still `Default`, `title_heading` is `false`, and on
    `ChartConfig` it is `#[serde(default)]`); `MarginConfig` has new
    `legend_top_height`, `legend_left_width` and `legend_right_width`
    (`Default` still available).
  - **Enum variants and fields that need handling**: `ChartElement::Line` has
    a new `opacity: Option<f64>` field (serialized only when set);
    `ChartElement` has new variants `Html` (with the new `HtmlTag`, CHA-30)
    and `Title` (CHA-59), so an exhaustive `match` needs arms for them, and
    the discriminant of `ChartElement::Span` changed (8 to 10), which matters
    only to code that casts it with `as`; `TextRole` has a new `DataLabel`
    variant.
  - **Type change**: `FontSpec.weight` is `Option<FontWeight>`, not
    `Option<String>` (CHA-47). `FontWeight` is `Number(f64)` or
    `Text(String)`, so a weight read as text now needs a `match`; building
    one from a string is `FontWeight::Text(..)`.
  - **Failures that used to render**: a colour or font family that is unsafe
    to copy into SVG now fails with `ChartError::InvalidSpec` (see Security),
    and a style name that is not registered, a font weight outside 1 to 1000,
    and the other style values listed under Added now fail the same way.
- **`chartml-chart-cartesian`**: bar, line, area and combo charts reserve
  legend room only when they draw a legend (two or more entries), sized from
  the entries they draw. A chart with a single colour series (or a
  single-field `rows` array) drew no legend entries before and still draws
  none; it no longer keeps an empty legend group and an empty band below the
  plot for them.
- **`chartml-core`**: a named `type: style` component rejects fields it does
  not know (the schema's `StyleComponent` was already closed), so a misspelled
  theme field fails instead of silently doing nothing. Inline and config
  styles stay open. A component that fails to parse, alone or in a
  multi-document spec, now reports its own error (naming the field) instead
  of "did not match any variant of untagged enum".
- **`chartml-core`**: `fetch` (and so the async render paths, including
  `render_from_yaml_with_data_async`, and the Leptos component) resolves
  `type: params` defaults from the chart's own document,
  as the sync path did, through one shared step. Interactive param overrides
  now win over those document defaults on every path; the sync path dropped
  them when the document declared its own params. Document defaults now
  always win over registered defaults for the same key; the sync path applied
  them only when the document also declared a key that was not registered.
- **`chartml-render`**: `render_to_png` and `render_to_png_async` size the
  PNG canvas from the rendered chart (a style's height beats the requested
  height), so the image is no longer cropped or padded with blank space.
- **`chartml-chart-metric`**: a metric card with a `title` and no `label` shows
  the title once. Where the host draws the title as a heading above the card
  (the Leptos component) the card holds no label of its own; where the SVG is
  shown alone (`renderToSvg`, `render_to_png`) the title is the in-card label.
  The value field's name is the label only when there is neither a title nor a
  label.

### Security

- **`chartml-core`**: a font family in a chart spec (`fonts.title`,
  `fonts.axis`, `fonts.dataLabel`, at any style level) may hold only letters,
  digits, spaces, commas, hyphens and underscores, with each family name
  optionally in one pair of matching quotes. The check sits with the colour
  check, so every place colours are checked (including the final render
  stage) checks families too. Families
  reach SVG attributes and HTML inline `style` strings (the Leptos title
  heading, a metric card's title), so anything else, which could inject CSS
  such as a `background-image: url(...)` that makes the browser fetch a URL,
  fails with `ChartError::InvalidSpec` naming the field.
- **`chartml-core`**: every colour in a chart spec (`style.colors`, field
  `color`, `dataLabels.color`, grid, font and annotation colours, and the
  host's default palette) is checked before rendering, because paint values
  are copied into SVG `fill` / `stroke`. Allowed: hex, `rgb()`/`rgba()`,
  `hsl()`/`hsla()`, CSS colour names, and same-document `url(#id)`
  references. A value outside that (external `url(...)`, `javascript:`,
  `data:`, `var()`) now fails the render with `ChartError::InvalidSpec`
  naming the field; it is not replaced by a default colour.

## [4.1.0] - 2026-04-18

### Added

- **`chartml-core`**: the YAML parser now accepts two spec shapes the JS
  package has long accepted but the Rust port rejected. Kyomi's production
  dashboards use these shapes, and moving the Leptos frontend onto the Rust
  engine surfaced the gap as `data did not match any variant of untagged
  enum ChartMLSpec` on every dashboard.
  - **Multi-named `data:` map.** `data:` may now be a map of user-chosen
    source names to per-source specs — e.g.
    `data: { visitors: { datasource: ..., query: ..., cache: { ttl: 6h,
    autoRefresh: true } } }`. A new `DataRef::NamedMap` variant
    (`IndexMap<String, InlineData>`) preserves declaration order. The core
    renderer itself does not fetch these sources; the host app is expected
    to pre-register each by name and then rewrite `data:` to the chosen
    source — the rendering path returns a clear error if a `NamedMap` is
    left unresolved.
  - **Range-mark `rows:` items without `field`.** Forecast confidence-band
    shading uses `{ mark: range, upper: ..., lower: ... }` with no single
    `field` name. `FieldSpec.field` is now `Option<String>`, and all
    downstream cartesian/pie/scatter/table renderers handle the missing
    field safely.
  - **`InlineData` accepts `datasource` + `query`**; `provider` is now
    optional. The slug-based datasource shape
    `{ datasource: "production-postgres", query: "..." }` parses cleanly.
  - **`CacheConfig` gained `autoRefresh: bool`** and `ttl` is now optional.

### Migration

- `spec::FieldSpec.field: String` → `Option<String>`. Rust consumers that
  construct `FieldSpec` literals must wrap the name in `Some(...)`. Reads
  should either branch on `mark == Some("range")` first or use
  `field.as_deref().unwrap_or("")` for tolerant data lookups.
- `spec::InlineData.provider: String` → `Option<String>`. Comparisons
  against `"inline"` need `.as_deref() == Some("inline")`.
- `spec::source::CacheConfig.ttl: String` → `Option<String>`.

## [4.0.2] - 2026-04-17

### Added

- **`chartml-leptos` is now published to crates.io.** Previously held off
  the registry (`publish = false`) during the v3 migration while the
  public API stabilized; Kyomi consumed it via local path. It's stable
  enough now to ship on crates.io so downstream Leptos apps can depend
  on it like any other crate. No API change — just flipping the publish
  bit. First public version is `4.0.2` to align with the workspace
  release train.

## [4.0.1] - 2026-04-17

### Fixed

- **`@chartml/core`**: restore the `"./style.css"` entry in the npm
  package's `exports` map. `dist/style.css` still shipped (via
  `files: ["dist/"]`) in 4.0.0 but Node / Vite / Webpack resolvers
  couldn't reach it, so consumers doing the 2.x-era
  `import "@chartml/core/style.css"` hit `Missing "./style.css"
  specifier in "@chartml/core"`. No code change; packaging fix only.

## [4.0.0] - 2026-04-17

### BREAKING CHANGES

- **`chartml_core::theme::Theme` is now `#[non_exhaustive]`.** Downstream
  crates can no longer construct `Theme` with a struct literal
  (`Theme { axis_line: "…".into(), .. }`). Use `Theme::default()` /
  `Theme::dark()` as a base and mutate fields, or use the struct update
  syntax with `..Theme::default()`. Builder-pattern construction via the
  public setters continues to work unchanged.
- **`bar_corner_radius` is now `BarCornerRadius` (enum), not `f32`.** See
  migration note at the bottom of this entry.

### Added

- **`chartml-chart-table`** — new crate providing a native table renderer.
  Registered via `register_chart_table()` just like the other built-in
  chart types.
- **Opt-in font database registration for SSR** — `chartml-render` no
  longer loads the system font database at import time. Consumers that
  render to PNG/raster in a server context call
  `chartml_render::register_fontdb(..)` to supply their own preloaded
  `fontdb::Database`. This avoids the multi-second startup cost for
  consumers that only need SVG.

### Fixed

- **Bar entrance animation grew from the wrong anchor under top-rounded and
  square bars (third reintroduction of the same root cause).** The leptos
  renderer (`chartml-leptos/src/element.rs`) and the SVG renderer were both
  guessing orientation from a `width > height` heuristic and only computing
  `transform-origin` for `ChartElement::Rect` — so any bar emitted as a
  `ChartElement::Path` (top-rounded `BarCornerRadius::Top`, used by Kyomi)
  animated growing from its geometric center, and any square or wider-than-
  tall vertical bar animated as if horizontal. Fix moves the anchor
  computation into the emission layer: `chartml_chart_cartesian::bar::
  bar_animation_origin` now computes the correct baseline anchor per
  orientation/sign (vertical+ → bottom-center, vertical- → top-center,
  horizontal+ → left-center, horizontal- → right-center), and every bar
  emission site in `build_bar_element` populates the new
  `ChartElement::{Rect,Path}::animation_origin` field. The leptos renderer
  applies the value verbatim; its old heuristic is deleted. The static SVG
  renderer (`chartml-render/src/svg.rs`) keeps its legacy `Rect` heuristic
  for byte-identical golden compatibility — `transform-origin` has no visual
  effect in a static snapshot anyway — and honors `animation_origin` for
  `Path`. A new regression test
  (`chartml-test-runner/tests/bar_animation_origin.rs`) pins all 12
  combinations of `{Uniform(0.0), Uniform(4.0), Top(4.0)} × {vertical+,
  vertical-, horizontal+, horizontal-}`, plus six new
  `phase12_kyomi_bar_origin_*` cases under the Kyomi theme.
  `chartml-leptos/style/chartml.css` also gains a `.bar { transform-origin:
  50% 100% }` safety net for the common case if any future emission site
  forgets to populate the field.

### Theme hooks (additive, backward-compatible)

`chartml_core::theme::Theme` now exposes typography, shape, grid, zero-line,
and dot-halo hooks. Every new field has a default that produces byte-identical
output vs 3.0.0 — verified by `cargo test -p chartml-test-runner --test backward_compat`
against all 191 golden charts.

#### New `Theme` fields

**Typography — title**
- `title_font_family`, `title_font_size`, `title_font_weight`, `title_font_style`

**Typography — labels** (tick labels, axis labels, data labels)
- `label_font_family`, `label_font_size`, `label_font_weight`,
  `label_letter_spacing`, `label_text_transform`

**Typography — numeric tick labels**
- `numeric_font_family`, `numeric_font_size`

**Typography — legend**
- `legend_font_family`, `legend_font_size`, `legend_font_weight`

**Shape / stroke**
- `axis_line_weight`, `grid_line_weight`, `series_line_weight`,
  `annotation_line_weight`
- `bar_corner_radius: BarCornerRadius` — **API change** (see migration note
  below). The previous `f32` field is now an enum supporting `Uniform(r)`
  (all four corners, current behavior) and `Top(r)` (only the two corners at
  the max-value end of the bar — the top of a vertical bar, the right end of
  a horizontal bar, and for negative values the opposite end pointing away
  from the zero baseline). Default is `BarCornerRadius::Uniform(0.0)`.
- `dot_radius`, `dot_halo_color`, `dot_halo_width`

**Grid + baseline**
- `grid_style: GridStyle` — `Both` / `HorizontalOnly` / `VerticalOnly` /
  `None`. Controls which gridlines are drawn.
- `zero_line: Option<ZeroLineSpec>` — emphasized baseline on charts whose
  data crosses zero.

#### New public types
- `GridStyle`, `TextTransform`, `ZeroLineSpec`, `BarCornerRadius`

#### CSS class contract

Every themed SVG element now carries a stable CSS class: `.chart-title`,
`.axis-label`, `.tick-value`, `.legend-label`, `.series-line`, `.bar-rect`,
`.dot-marker`, `.dot-halo`, `.zero-line`.

#### Browser CSS variable overrides

`crates/chartml-leptos/style/chartml.css` now ships `--chartml-*` custom
property overrides with `revert` fallback semantics — consumers can override
any theme field from a parent container without mirroring the Rust `Theme`
in CSS. Requires Chrome 84+, Firefox 67+, Safari 9.1+.

### Self-correcting text measurement

Layout decisions (margin width, tick label strategy, legend packing, label
truncation, label rotation) now measure label text under the same theme
typography that will be applied at paint time. Previously every layout pass
called `approximate_text_width`, which was hardcoded to a 12px sans-serif
calibration and ignored `label_font_size`, `label_letter_spacing`,
`label_text_transform`, and font family. With the theme hooks exposed in this
release, that approximation became visible: consumers setting `Uppercase`,
letter-spacing, or monospace numeric ticks would see overlapping tick labels
and legend items because the layout passes thought the text was narrower
than it actually rendered.

#### New API in `chartml_core::layout::labels`
- `TextMetrics` — text shaping inputs that drive width measurement
  (`font_size_px`, `letter_spacing_px`, `text_transform`, `monospace`).
- `measure_text(text, &TextMetrics)` — theme-aware width estimator. Accounts
  for font size scaling, CSS `letter-spacing`, `text-transform: uppercase`
  (with a 1.10× width correction since uppercase glyphs are wider than the
  mixed-case calibration), and monospace face widths.
- `truncate_label_with_metrics(label, max_width, &TextMetrics)` — truncation
  that uses the same theme-aware width.
- `TextMetrics::from_theme_tick_value`, `from_theme_axis_label`,
  `from_theme_legend`, `from_theme_title` — build metrics from a `Theme` for
  the appropriate text role.

#### Layout config additions
- `LabelStrategyConfig.text_metrics`
- `LegendConfig.text_metrics`
- `MarginConfig.tick_value_metrics` / `axis_label_metrics`

All chart renderers (bar, line, area, scatter, pie) now thread theme metrics
into these configs.

#### Backward compatibility
- `TextMetrics::default()` matches the legacy 12px sans calibration exactly,
  so `measure_text(text, &TextMetrics::default()) == approximate_text_width(text)`
  for every input.
- All four `Theme::*_text_metrics()` constructors return `TextMetrics::default()`
  when the relevant fields on the theme equal `Theme::default()`'s values, so
  the legacy short-circuit fires for every un-themed render.
- Verified by the `backward_compat_goldens_byte_identical` test over all 191
  golden charts.

#### Acceptance gate
`crates/chartml-test-runner/tests/phase10_kyomi_sanity.rs` adds four
`phase11_kyomi_typography_no_overlap_*` tests that render bar, line, scatter
and pie charts under the aggressive Kyomi typography (Instrument Serif 22px
title, DM Sans 10px Uppercase 1.2px tracking, Geist Mono 11px numerics) and
walk every emitted `<text>` element to assert that no two boxes inside the
same role group intersect.

### Backward compatibility
- `Theme::default()` and `Theme::dark()` produce byte-identical SVG output
  vs 3.0.0. Verified by the `backward_compat` test over all 191 golden charts.
- No call-site changes required for existing consumers **except** the
  `bar_corner_radius` API change below.

### Migration

If you were constructing `Theme { bar_corner_radius: 4.0, .. }`, change it to:

```rust
use chartml_core::theme::{BarCornerRadius, Theme};

Theme {
    bar_corner_radius: BarCornerRadius::Uniform(4.0),
    ..Theme::default()
}
```

Along with the `#[non_exhaustive]` change above, this is the breaking
source-level change in 4.0.0. For top-only
rounding (the Kyomi visual target), use `BarCornerRadius::Top(r)` — the
renderer emits bars as `ChartElement::Path` with custom `d` geometry rather
than `ChartElement::Rect` so only the two corners at the max-value end of
the bar are rounded.

## [3.0.0] - 2026-03-28

### Changed

- Rendering engine rewritten in Rust, compiled to WASM — D3 dependency removed
- Initialization is now async: `const chartml = await ChartML.create()` (was `new ChartML()`)
- `render()` replaced by `renderToSvg()` and `renderToElement()`

### Added

- Rust/WASM rendering engine with native-speed performance
- All chart types (bar, line, area, pie, doughnut, scatter, bubble, metric) built into core
- Plugin system: `registerRenderer()`, `registerDataSource()`, `registerTransform()`, `setDatasourceResolver()`
- `@chartml/datafusion` — optional SQL transform plugin (replaces DuckDB)
- Rust crates published to crates.io for native Rust/Leptos usage
- Node.js + browser dual-target WASM builds
- Full backward compatibility with existing YAML chart specifications

### Deprecated

- `@chartml/chart-pie`, `@chartml/chart-scatter`, `@chartml/chart-metric` — all chart types bundled into `@chartml/core`
- `@chartml/markdown-common` — functionality merged into core

## [2.0.0] - 2026-02-01

### BREAKING CHANGES

This release renames the top-level `aggregate:` property to `transform:` with a nested `aggregate:` stage. This restructuring prepares ChartML for a multi-stage data transformation pipeline where aggregation is one of several possible stages.

#### ChartML Spec Property Rename

The top-level `aggregate:` block is now nested under `transform:`:

```yaml
# BEFORE (v1.x)
aggregate:
  dimensions: [category]
  measures:
    - column: revenue
      function: sum

# AFTER (v2.0)
transform:
  aggregate:
    dimensions: [category]
    measures:
      - column: revenue
        function: sum
```

#### API Method Renames

| v1.x Method | v2.0 Method |
|---|---|
| `chartml.registerAggregateMiddleware(fn)` | `chartml.registerTransformMiddleware(fn)` |
| `chartml.setAggregateMiddleware(fn)` | `chartml.setTransformMiddleware(fn)` |

Internal methods (for middleware authors):

| v1.x Internal | v2.0 Internal |
|---|---|
| `this.aggregateMiddleware` | `this.transformMiddleware` |
| `this._applyAggregate(fetchData, spec, context)` | `this._applyTransform(fetchData, spec, context)` |
| `this._registerBuiltInAggregation()` | `this._registerBuiltInTransform()` |
| Pipeline phase: `'aggregate'` | Pipeline phase: `'transform'` |

#### Schema Changes

- The `Aggregate` type definition is now `Transform`
- The top-level schema property `"aggregate"` is now `"transform"`
- The `Transform` type contains a nested `"aggregate"` object with the same dimensions/measures/filters/sort/limit properties
- `Transform` uses `additionalProperties: true` to allow consumer extensions

#### Built-in D3 Middleware

The exported function is renamed from `d3Aggregate` to `d3Transform`. The source file is renamed from `aggregate.js` to `transform.js`. The middleware now reads its configuration from `spec.transform?.aggregate` instead of `spec.aggregate`.

#### Plugin Naming Convention

Plugin naming convention changed from `aggregate-{engine}` to `transform-{engine}`.

### Migration Guide

**For spec consumers** (e.g., applications rendering ChartML):

1. Wrap all `aggregate:` blocks inside `transform:`:
   ```yaml
   # Change this:
   aggregate:
     dimensions: [...]
     measures: [...]

   # To this:
   transform:
     aggregate:
       dimensions: [...]
       measures: [...]
   ```

**For middleware authors**:

1. Rename your registration calls:
   ```javascript
   // Change this:
   chartml.registerAggregateMiddleware(myMiddleware);

   // To this:
   chartml.registerTransformMiddleware(myMiddleware);
   ```

2. Update how your middleware reads the spec:
   ```javascript
   // Change this:
   const config = spec.aggregate || {};

   // To this:
   const config = spec.transform?.aggregate || {};
   ```

**For plugin authors**:

1. Rename your plugin from `aggregate-{engine}` to `transform-{engine}`

## [1.5.0] - 2025-01-15

### Added
- Range marks for highlighting data regions
- Line style customization (dashed, dotted)
- Named data source support

## [1.4.1] - 2024-12-20

### Fixed
- Stacked bar charts with date x-axis rendering incorrectly
- Smart timestamp x-axis auto-format based on data granularity

## [1.4.0] - 2024-12-15

### Added
- Empty state rendering when chart data has zero rows
- React 19 peer dependency support
