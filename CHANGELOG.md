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

### Changed

- A metric card with an empty value shows "No data" instead of "—".

### Fixed

- Every bar starts at zero. Horizontal bars with negative values were drawn from
  the left edge, so a negative one looked positive; negative grouped and stacked
  vertical bars hung below their own value. In a stack with both signs the
  positive values now run up from zero and the negative ones down, where they
  covered each other and could leave the chart, and only the far end of each
  side is rounded. A negative horizontal bar's value label sits past its left
  end, or just across zero when there is no room. Charts with no negative values
  draw as before.
- **Crowded charts** (bar, line, area, combined, scatter, pie): the marks keep
  at least half the chart's height, which does not change. Room is taken from
  the padding, then from legend rows (down to one), then from x labels (cut to
  four letters), then the last legend row, then the labels altogether: a name
  that cannot show one letter is not drawn. An x axis title stays. A pie gives
  up its padding and extra legend rows before it shrinks. Charts that are not
  crowded draw as before.
- The category names of horizontal bars take at most half the width; a longer
  name is cut with an ellipsis and shown in full on hover. Names that fit draw
  as before.
- The numbers under horizontal bars, scatter and bubble charts no longer draw
  over each other on a narrow chart: fewer are drawn, always with the first.
  Axes whose numbers fit draw as before.
- A value axis whose format writes SI prefixes (type `s`) no longer gets a
  second suffix (`1kK`). The axis still writes `K` and `B`, and its zero tick
  reads `0` where it read `0K`.
- An SI format with a precision chooses its prefix after rounding, everywhere it
  is used: 999,999 with `.3~s` reads `1M`, not `1000k`. A precision smaller than
  the digits before the prefix now rounds them too, as d3 does: 123,456 with
  `.2s` reads `120k`, not `123k`.
- Scatter and bubble charts use an axis `format` on that axis, as the other
  value axes do, where they ignored it. With a y format the left margin is sized
  to the labels, up to half the width. With no format the chart is unchanged.
- A number too long for its metric card is drawn smaller, down to 14px, instead
  of being cut off; a card too narrow for that breaks it. A number that fits with
  room to spare draws as before; one within a few pixels of the padding may be a
  little smaller, so that it is not split in a wide font such as DejaVu Sans or
  Verdana. The card keeps its width in a parent sized by its content, such as a
  flex row. A card with a value is now a CSS size container that sets `width` and
  `min-width` inline, so CSS that restyles either needs `!important`. It reads
  `--chartml-metric-value-size` and `--chartml-metric-card-padding` with the
  previous sizes as defaults: CSS that restyled either property with
  `!important` should set the variable instead. With `chartml.css` loaded, the
  label of a card with no value moves with the padding variable too.
- The first rotated labels of an x axis are no longer cut off at the chart's left
  edge. When they would be, the left margin is widened to hold them and the plot
  is narrower by that much, but never by more than a quarter of its width: past
  that, a long label is still cut, later than before. Charts whose labels were
  already whole draw as before.
- A combined chart with rotated x labels now keeps the room below the axis that
  bar, line and area charts keep, so its labels are no longer cut to a few
  letters. Its plot is shorter by that much, but never by more than a quarter,
  unless four letters of each label need more: in a short chart the labels are
  cut to the room that leaves. A chart whose labels were not cut draws as before.
- The built-in aggregate's `=`, `!=` and `in` filters compare numbers by value,
  so `2.0` in the data equals a written `2`. A chart filtered on a number may
  now show rows it wrongly left out, or leave out rows it wrongly showed.
- The built-in aggregate applies a filter on an input column to the rows before
  aggregating them, as DataFusion does, instead of to the results, where it
  dropped every row. It also refuses a measure, dimension or filter column that
  the data does not have, which read as empty or zero. Charts can show
  different, correct numbers.
- The built-in aggregate's filters follow SQL: `between`, `notIn`, `startsWith`
  and `endsWith` apply instead of being ignored, `<`, `>`, `<=` and `>=` order
  text and dates too, and an empty value passes only `isNull`. A number compared
  with text is read as text, so `"2"` equals 2, and a date compared with a
  timestamp is its midnight. As in DataFusion, rules on measures and rules on
  other columns are two groups, and with the `or` combinator a row must still
  pass each group.
- DataFusion divides whole numbers in a measure's expression into decimals, as
  the built-in engine does, so 1 of 4 is 0.25 and no longer 0; dividing them by
  0 gives no value instead of failing. Charts can show different, correct
  numbers.
- A `variance` aggregation run by DataFusion computes the sample variance
  instead of failing.
- The built-in aggregate gives one row for measures with no dimensions over no
  rows, as SQL does: `count` and `countDistinct` are 0, every other aggregation
  is empty, and so is a ratio of them. A ratio of counts that a DataFusion
  aggregate filtered down to no rows is empty too, where it failed.
- A SQL, aggregate or forecast step whose result has no rows now succeeds and
  keeps its columns, instead of failing.
- A chart drawn without first fetching a source that has to be fetched now shows
  an error that says so, and an inline source with no `rows` is an error; write
  `rows: []` for a source with no rows.
- Line, area, stacked, grouped and combined charts with a lot of data took
  minutes to draw and are now much faster. This alone changes no drawing.
- Stacked and normalized bar charts no longer do work for category and series
  pairs that have no row, so sparse data draws faster. This alone changes no
  drawing.

## [6.2.0] - 2026-12-26

### Added

- An application showing charts can put its own view, with a retry, in place of
  the `.chartml-error` block (including its `role="alert"`). Otherwise the block
  is as before.

### Fixed

- A transform over several named sources failed with "table not found" when some
  were served from a cache and others were fetched or supplied by the
  application. Every source now reaches the transform.
- A chart that loaded while the persistent cache was still opening neither read
  nor wrote that cache. It now waits for the cache to open, and an abandoned
  first load no longer leaves the cache unopened.
- A load that was abandoned before it was answered could leave a later load of
  the same source with the old answer, so a retry after putting the cause right
  (signing in) could fail once more. Abandoned requests are now discarded.

## [6.1.0] - 2026-12-22

### Added

- (CHA-60) MCP data sources and `result` response decoding. A data source takes
  `mcp` (connection slug), `tool`, `arguments` (JSON object) and `result`
  (`format`: `records`, `columns_rows` or `csv`; optional dot-separated `path`).
  The application showing the chart provides the MCP connection; ChartML ships
  none, and without one the chart fails with a "provider not found" error. `url`
  sources with `result` use it and without it keep the existing wrapper-key
  guessing. Decoding is strict: a mismatch is an error naming what was expected
  and what was found, with no fallback between formats. Cached results are kept
  apart when `mcp`, `tool`, `arguments` or `result` differ. Rules on combining
  source fields are checked when the chart is read, and named-source maps whose
  names happen to be `mcp`, `tool`, `arguments` or `result` still read as named
  sources. The published JSON schema, specification, quick reference and
  examples describe the new source and `result` block.

## [6.0.0] - 2026-11-28

### Added

- A chart's `title` now shows exactly once on every output (CHA-59). Where no
  heading is drawn above the chart (SVG, PNG and markdown output, for example)
  the title is drawn at the top of the SVG in the chart's title font, inside the
  requested size: the SVG's width and height are unchanged and the chart takes
  the space the title leaves, so every titled chart's SVG has a title band and a
  plot that is shorter by that band. A title too long for the width is cut with
  an ellipsis and keeps its full text as the SVG `<title>`. Where a heading is
  drawn above the chart, the SVG holds no title; a metric card keeps its title
  in the card (CHA-49).
- A rotated (45 degree) x axis label too long to stay inside the SVG is cut with
  an ellipsis and keeps its full text as its SVG `<title>`; no rotated label
  leaves the SVG.
- Named styles and config defaults now apply to charts (CHA-48). `type: style`
  and `type: config` components were accepted and discarded. Each chart now
  takes the configs' styles in the order they were added, then a config in its
  own document, then its own `style:` (a name or an inline object), then
  `visualize.style`, each deep-merged field by field over the last (spec.md
  "Resolution Order"). Style and config components in the same document as a
  chart apply to it too. A chart or config naming a style that does not exist is
  an error naming the style; it never falls back to the defaults. A later style
  replaces an earlier one of the same name. When several components are added
  together and one fails, none is added.
- Style fields that were read but never drawn now take effect, inline or from a
  named style: `fonts.title` / `fonts.axis` / `fonts.dataLabel` (family, size,
  weight, colour), `showDots: false`, `strokeWidth`, `grid.opacity`, and
  `legend.position` (`top`, `right`, `bottom`, `left`, `none`) with
  `legend.orientation` (`horizontal`, `vertical`) on bar, line, area, combo,
  scatter, bubble, pie and doughnut charts. Font weights must be a whole number
  from 1 to 1000 or `normal`, `bold`, `bolder` or `lighter` (a number written as
  a string, such as `"600"`, stays accepted) (CHA-47); any other weight, a font
  size of 0 or less, a negative `strokeWidth`, a `grid.opacity` or `fillOpacity`
  outside 0 to 1, or an unknown legend value is an error naming the field. Named
  and config styles pass the same colour check as inline styles.
- Axis labels, data labels and grid lines whose colour the chart chose (a
  style's axis, data label or grid colour, a field's `dataLabels.color`, a
  line's series-coloured labels) carry the class `explicit-paint`, and the
  ChartML stylesheet no longer replaces their colour with the page theme's
  (`--chartml-text-secondary`, `--chartml-grid`), nor a style's `grid.opacity`
  with its default 0.5. Charts coloured by the theme look unchanged.
- Area charts read `style.fillOpacity` (0 to 1, default 0.6), as spec.md
  documented; they always drew 0.6. A value outside 0 to 1 is an error.
- Single-field line charts (`rows: { field, dataLabels: { show: true } }`) and
  horizontal bar charts draw their data labels; both drew none. Horizontal
  labels sit just past the bar end (`top`, the default, with room kept on the
  right for the widest label), in its middle (`center`) or inside its start
  (`bottom`). In combo charts, `position: bottom` on a line field now puts its
  labels below the point, as in line charts.
- Scatter and bubble charts read `style.grid` (visibility, colour, opacity, dash
  pattern), which they ignored.
- The title heading above a chart uses the chart's title font and colour, and
  the loading placeholder reserves the style's height, including a height from a
  named or config style.
- **Schema**: `fonts.axis.weight` and `fonts.dataLabel.color`, which charts
  apply, are documented. Every font `weight` is the new `FontWeight` definition:
  a whole number from 1 to 1000, or `normal`, `bold`, `bolder` or `lighter`
  (keywords are lowercase). A number written as a string (`"600"`) is still
  accepted for stored specs; the schema does not list that form.
- (CHA-22) Table per-column `align` (`left`, `center`, `right`) and `width`
  (pixels, or `auto`) are drawn, and the cell padding reads
  `--chartml-table-cell-padding` with the theme's value as the default; all three
  were in the schema and ignored. `style.pageSize` is in the schema (an integer
  of 1 or more, default 50). A non-positive pixel width is an error.
- (CHA-30) A table with more rows than `style.pageSize` shows one page at a time,
  with Previous and Next buttons and a status line. Static output (an SVG file,
  PNG, markdown) shows page 1 with disabled buttons.
- (CHA-14) A metric card shorter than 150px uses a compact layout (smaller
  padding and type) and keeps its trend inside the card; cards with and without
  a trend keep the same value band. Taller cards are unchanged.
- **Schema** (CHA-51): the published JSON Schema accepts what ChartML accepts.
  Data is a name, one descriptor or a map of names to descriptors; sources may
  be inline, http or provided by the application; a chart's `style` is a name or
  an inline object (with `width`, `curveType` and `fillOpacity`); range-mark rows
  take `mark`, `upper` and `lower` instead of `field`; the `bubble` chart type, a
  named `params` block and the axis `nice` flag are accepted. A `type: config`
  must name a style, as was already required.

### Changed

- Some charts that used to render are now errors: a colour or font family that
  is unsafe to copy into SVG (see Security), a style name that does not exist, a
  font weight outside 1 to 1000, and the other style values listed under Added.
- Bar, line, area and combo charts reserve legend room only when they draw a
  legend (two or more entries), sized from the entries they draw. A chart with a
  single colour series (or a single-field `rows` array) drew no legend entries
  before and still draws none; it no longer keeps an empty band below the plot
  for them.
- A named `type: style` component rejects fields it does not know, so a
  misspelled theme field is an error instead of silently doing nothing. Inline
  and config styles stay open. A component that cannot be read, alone or in a
  multi-document spec, now reports its own error (naming the field) instead of
  "did not match any variant of untagged enum".
- `type: params` defaults from the chart's own document apply however the chart
  is loaded. Interactive param changes win over them (they were sometimes
  dropped when the document declared its own params), and they always win over
  application-wide defaults for the same key.
- PNG images are sized from the rendered chart (a style's height beats the
  requested height), so they are no longer cropped or padded with blank space.
- A metric card with a `title` and no `label` shows the title once. Where the
  title is drawn as a heading above the card, the card holds no label of its
  own; where the SVG is shown alone the title is the in-card label. The value
  field's name is the label only when there is neither a title nor a label.

### Security

- A font family in a chart spec (`fonts.title`, `fonts.axis`, `fonts.dataLabel`,
  at any style level) may hold only letters, digits, spaces, commas, hyphens and
  underscores, with each family name optionally in one pair of matching quotes.
  Anything else, which could inject CSS such as a `background-image: url(...)`
  that makes the browser fetch a URL, is an error naming the field.
- Every colour in a chart spec (`style.colors`, field `color`,
  `dataLabels.color`, grid, font and annotation colours, and the application's
  default palette) is checked before rendering, because paint values are copied
  into SVG `fill` / `stroke`. Allowed: hex, `rgb()`/`rgba()`, `hsl()`/`hsla()`,
  CSS colour names, and same-document `url(#id)` references. A value outside
  that (external `url(...)`, `javascript:`, `data:`, `var()`) is an error naming
  the field; it is not replaced by a default colour.

## [4.1.0] - 2026-04-18

### Added

- Spec shapes that earlier JavaScript releases accepted work again; they
  failed with `data did not match any variant of untagged enum ChartMLSpec`.
  - **Multi-named `data:` map.** `data:` may be a map of your own source names
    to per-source specs, for example `data: { visitors: { datasource: ...,
    query: ..., cache: { ttl: 6h, autoRefresh: true } } }`, kept in the order
    written. The application showing the chart supplies these sources; if it
    does not, the chart shows an error saying so.
  - **Range-mark `rows:` items without `field`.** Forecast confidence-band
    shading uses `{ mark: range, upper: ..., lower: ... }` with no single
    `field` name.
  - **Data sources accept `datasource` + `query`**, as in
    `{ datasource: "production-postgres", query: "..." }`; `provider` is now
    optional.
  - **`cache` accepts `autoRefresh`**, and `ttl` is now optional.

## [4.0.2] - 2026-04-17

Internal changes only.

## [4.0.1] - 2026-04-17

Internal changes only.

## [4.0.0] - 2026-04-17

### Added

- Table charts.

### Fixed

- Bar entrance animation grows from the baseline. Top-rounded bars grew from
  their centre, and square or wider-than-tall vertical bars animated as if
  horizontal.

### Theme hooks (additive, backward-compatible)

An application's theme can now set:

- title, label (tick, axis and data labels), numeric tick and legend fonts,
  including label letter spacing and uppercase or lowercase text;
- axis, grid, series and annotation line weights;
- bar corner rounding, on all four corners or only the two at the value end;
- dot radius and dot halo;
- which grid lines are drawn (both, horizontal only, vertical only, none);
- an emphasised zero line on charts whose data crosses zero.

Without these settings, charts look exactly as in 3.0.0.

#### CSS class contract

Every themed SVG element now carries a stable CSS class: `.chart-title`,
`.axis-label`, `.tick-value`, `.legend-label`, `.series-line`, `.bar-rect`,
`.dot-marker`, `.dot-halo`, `.zero-line`.

#### Browser CSS variable overrides

`chartml.css` now has `--chartml-*` custom property overrides, so any theme setting
can be restyled from a parent container. Requires Chrome 84+, Firefox 67+,
Safari 9.1+.

### Self-correcting text measurement

Margins, tick labels, legends, label cutting and label rotation are now laid out
using the theme's fonts, so large, uppercase, letter-spaced or monospace text no
longer overlaps.

## [3.0.0] - 2026-03-28

### Changed

- New, faster rendering engine. Existing YAML chart specifications work as
  before.

### Added

- All chart types (bar, line, area, pie, doughnut, scatter, bubble, metric) are
  built in
- Optional SQL transforms (DataFusion), replacing DuckDB

## [2.0.0] - 2026-02-01

### BREAKING CHANGES

The top-level `aggregate:` property is renamed to `transform:` with a nested
`aggregate:` stage, ready for a data transformation pipeline with more than one
stage.

#### ChartML Spec Property Rename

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

#### Schema Changes

- The `Aggregate` type definition is now `Transform`
- The top-level schema property `"aggregate"` is now `"transform"`
- `Transform` contains a nested `"aggregate"` object with the same
  dimensions/measures/filters/sort/limit properties
- `transform` may also hold other keys that an application understands

### Migration Guide

Wrap all `aggregate:` blocks inside `transform:`:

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
