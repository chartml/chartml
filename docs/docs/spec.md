<style scoped>
.vp-doc {
  max-width: 800px;
}
</style>

# ChartML v1.0 Specification

**Version:** 1.0
**Date:** 2025-10-25

**Related Documents:**
- **JSON Schema**: [chartml_schema.json](./chartml_schema.json) - Machine-readable validation rules
- **Examples**: [Examples](./examples) - Real-world usage patterns
- **Quick Reference**: [Quick Reference](./quick-reference) - Syntax cheatsheet

---

## Overview

ChartML is a declarative YAML-based language for creating data visualizations. All ChartML components use the `````chartml``` markdown code block and are distinguished by their `type:` field.

### Component Types

ChartML has five component types:

1. **Source** - Reusable data source definitions
2. **Params** - Dashboard parameter definitions (interactive controls)
3. **Style** - Visual theming and default styling
4. **Config** - Scope-level configuration and defaults
5. **Chart** - Visualization specifications

All components use:
- `````chartml``` markdown code block
- `type:` field to identify component type
- `version: 1` field for versioning

### Block Format

A `````chartml``` block can contain:
- **Single component**: One Source, Params, Style, Config, or Chart object
- **Component array**: An array of any ChartML components (useful for grid layouts)

```yaml
# Single component
type: chart
version: 1
title: "My Chart"
# ...
```

```yaml
# Component array
- type: style
  version: 1
  name: corporate_theme
  # ...

- type: source
  version: 1
  name: sales_data
  # ...

- type: chart
  version: 1
  title: "Chart 1"
  # ...

- type: chart
  version: 1
  title: "Chart 2"
  # ...
```

---

## Component 1: Source

Reusable data source definitions that can be referenced by multiple charts.

### Structure

```yaml
type: source
version: 1
name: source_name           # Required - unique identifier
provider: inline | http     # Required - data provider type
rows: [...]                 # Required for provider: inline
url: "https://..."          # Required for provider: http
cache:                      # Optional - cache configuration
  ttl: 6h                   # Time-to-live: <number><unit> where unit is s/m/h/d
  autoRefresh: true         # Optional - fetch again when the TTL ends
```

**Cache TTL Format:**
- Format: `<number><unit>`
- Units: `s` (seconds), `m` (minutes), `h` (hours), `d` (days)
- Examples: `"30s"`, `"5m"`, `"6h"`, `"24h"`, `"1d"`, `"7d"`
```

### Examples

**Inline Source:**
```chartml
type: source
version: 1
name: sample_data
provider: inline
rows:
  - region: "US"
    revenue: 15000
    customers: 120
  - region: "EU"
    revenue: 12000
    customers: 95
  - region: "APAC"
    revenue: 8000
    customers: 67
```

---

## Component 2: Params

Dashboard parameter definitions that create interactive controls.

### Structure

```yaml
type: params
version: 1
name: dashboard_filters       # Optional - names the block, referenced as $dashboard_filters.param_id
params:
  - id: param_id              # Required - unique parameter identifier
    type: multiselect | select | daterange | number | text
    label: "Display Label"    # Required - shown in UI
    options: [...]            # Required for select/multiselect
    default: value            # Required - initial value
    placeholder: "text"       # Optional - for text inputs
    layout:                   # Optional - grid layout
      colSpan: 3              # Grid columns (1-12), defaults by type
```

### Grid Layout

Parameters use a 12-column grid system (same as charts). Each parameter can specify `layout.colSpan` to control width.

**Auto-Calculated Column Span (when `layout.colSpan` not specified):**
- **1 parameter**: 12 columns (full width)
- **2 parameters**: 6 columns each (half width)
- **3 parameters**: 4 columns each (third width)
- **4+ parameters**: 3 columns each (quarter width)

This ensures parameters automatically fill the available space intelligently based on how many you have.

**Custom Column Span Example:**
```yaml
- id: long_search
  type: text
  label: "Search Everything"
  layout:
    colSpan: 8            # Override default (4) to be wider
  placeholder: "Enter search terms..."
  default: ""
```

### Parameter Types

**1. Multiselect** - Checkbox group for multiple selections
```yaml
- id: selected_regions
  type: multiselect
  label: "Regions"
  options: ["US", "EU", "APAC", "LATAM"]
  default: ["US", "EU"]
```

**2. Select** - Dropdown for single selection
```yaml
- id: product_category
  type: select
  label: "Category"
  options: ["All", "Electronics", "Clothing", "Home & Garden"]
  default: "All"
```

**3. Date Range** - Start and end date inputs
```yaml
- id: date_range
  type: daterange
  label: "Date Range"
  default:
    start: "2024-01-01"
    end: "2024-12-31"
```

**4. Number** - Numeric input
```yaml
- id: minimum_revenue
  type: number
  label: "Minimum Revenue ($)"
  default: 1000
```

**5. Text** - Text search input
```yaml
- id: search_term
  type: text
  label: "Search Products"
  placeholder: "Enter product name..."
  default: ""
```

### Dashboard-Level vs Chart-Level Parameters

**Dashboard-Level Named Params** (shared across charts):
```yaml
type: params
version: 1
name: dashboard_filters      # Required - unique block name
params:
  - id: date_range
    type: daterange
    label: "Date Range"
    default:
      start: "2024-01-01"
      end: "2024-12-31"
  - id: selected_regions
    type: multiselect
    label: "Regions"
    options: ["US", "EU", "APAC"]
    default: ["US", "EU"]
```
Referenced as: `$dashboard_filters.date_range` or `$dashboard_filters.selected_regions`

**Chart-Level Inline Params** (private to chart):
```yaml
type: chart
version: 1
title: "Top Revenue Products"

params:  # Chart-specific parameters (no name field)
  - id: top_n
    type: number
    label: "Top N Products"
    default: 10

data: sales_data
transform:
  aggregate:
    limit: "$top_n"  # Reference chart-level param (no prefix)
```
Referenced as: `$top_n` (no block name prefix)

**Variable Reference Syntax:**
- **Named params**: `$blockname.param_id` (e.g., `$dashboard_filters.selected_regions`)
- **Chart-level params**: `$param_id` (e.g., `$top_n`)

**Resolution Logic:**
- Variable has dot (e.g., `$dashboard_filters.region`) → Look up named params block in registry
- Variable has no dot (e.g., `$top_n`) → Look in current chart's inline params array
- If not found: warning and keep variable as-is

---

## Component 3: Chart

Complete visualization specification using Data → Transform → Visualize pipeline.

### Title

A chart's `title` is shown exactly once, above the chart, on every output path. Where the host draws the title as a heading above the SVG (the Leptos component, and the legacy `@chartml/core` DOM renderer) the SVG holds no title. Where the SVG is shown on its own (`renderToSvg` and `renderToSvgAsync` in `@chartml/core`, the React and markdown components, `render_to_png`) the engine draws the title at the top of the SVG, inside the size that was asked for: the SVG's width and height are the same with and without a title, and the chart takes the space the title leaves. A title too long for the width is cut with an ellipsis and keeps its full text as the SVG `<title>`. A metric card keeps its title inside the card.

### Rotated axis labels

A category label rotated 45 degrees keeps its full text while it fits inside the SVG. A longer one is cut with an ellipsis, measured in the axis font, so no label leaves the SVG; its full text is the label's SVG `<title>`.

### Structure

```yaml
type: chart
version: 1
title: "Chart Title"         # Optional - shown once, above the chart, on every output path

params:                       # Optional - chart-level parameters
  - id: param_id
    type: multiselect
    # ...

data: source_name             # Reference named Source (string)
# OR
data:                         # One data descriptor (object); every key is optional
  provider: inline | http     # Built-in providers (or custom plugin); omit to infer from the keys
  rows: [...]                 # Inline rows (provider: inline)
  url: "https://..."          # For provider: http
  datasource: slug            # A datasource the host resolves
  query: "SELECT ..."         # The query to run against the datasource
  mcp: connection_slug        # An MCP connection the host resolves
  tool: tool_name             # Remote MCP tool (required with mcp)
  arguments: { key: value }   # Optional JSON object passed to the tool (mcp only)
  result:                     # How to read the response as a table (mcp or url only; required with mcp)
    format: records | columns_rows | csv
    path: results             # Optional dot-separated keys (not allowed with csv)
  cache:                      # Optional
    ttl: 6h
    autoRefresh: true
# OR
data:                         # Named sources: names you choose, each a descriptor
  visitors: { datasource: web, query: "SELECT ..." }
  revenue:  { datasource: billing, query: "SELECT ..." }

transform:                    # Optional - data transformation pipeline
  aggregate:                  # Declarative aggregation stage
    dimensions: [...]
    measures: [...]
    filters: {...}
    sort: [...]
    limit: 100

visualize:                    # Required - chart rendering
  type: bar | line | area | scatter | bubble | pie | doughnut | table | metric
  columns: field_name
  rows: field_name
  # ... chart-specific options

layout:                       # Optional - grid layout
  colSpan: 12                 # Grid columns (1-12)

style:                        # Optional - visual styling: an inline object ...
  height: 400
# OR
style: corporate_theme        # ... or the name of a Style component
```

### Data Layer

Specifies the data source. The `data` attribute can be a Source reference, one data descriptor, or a map of named sources:

**Option 1: Reference Source (string)**
```yaml
data: quarterly_sales         # References a named Source
```

**Option 2: Inline Data (object)**
```yaml
data:
  provider: inline
  rows:
    - month: "Jan"
      sales: 1200
    - month: "Feb"
      sales: 1350
```

**Option 3: HTTP Data Source (object)**
```yaml
data:
  provider: http
  url: "https://api.example.com/sales"
  cache:
    ttl: 6h
```

**Option 4: Datasource and query (object)**

`provider` is optional. A descriptor with a `datasource` and a `query` is resolved by the host app's datasource provider, and one with only `rows` is inline data.
```yaml
data:
  datasource: production-postgres
  query: SELECT month, revenue FROM monthly_sales
```

**Option 5: Named sources (map)**

A map from names you choose to data descriptors. Each entry takes the keys of a data descriptor (`provider`, `rows`, `url`, `endpoint`, `datasource`, `query`, `mcp`, `tool`, `arguments`, `result`, `cache`, `columns`) and no others. A transform joins the sources. To load data an entry needs `rows`, a `url`, a `datasource`, an `mcp` call, or a `provider` the host registered. A map is a single source only when it carries a key that identifies one (`rows`, `url`, `provider`, `datasource`, `mcp`); otherwise it is a map of named sources, even when its names happen to be `mcp`, `tool`, `arguments` or `result`.
```yaml
data:
  visitors:
    datasource: plausible-analytics
    query: SELECT date, COUNT(*) AS visitors FROM sessions GROUP BY 1
    cache:
      ttl: 6h
  revenue:
    datasource: billing-postgres
    query: SELECT date, sum(amount) AS revenue FROM charges GROUP BY 1
```

**Option 6: MCP tool call (object)**

An `mcp` descriptor names an MCP connection the host resolves and a remote tool to call. ChartML ships no `mcp` provider: the host registers one under `"mcp"` (see `register_provider`), or the chart fails with `ProviderNotFound`. An `mcp` block always routes to that `"mcp"` provider (an explicit `provider` does not override it). The host returns the tool's response payload, and the chart's `result:` block turns it into a table. `tool` and `result` are required with `mcp`; `arguments` is an optional JSON object and is only allowed with `mcp`; `mcp` cannot be combined with `datasource`, `query`, `url` or `rows`.

```yaml
data:
  mcp: trakkt
  tool: list_issues
  arguments:
    team_key: KYO
  result:
    format: records
    path: results
```

```yaml
data:
  mcp: clickhouse
  tool: run_query
  arguments:
    query: "SELECT day, count() AS events FROM hits GROUP BY day"
  result:
    format: columns_rows
```

#### The `result` block

A `result:` block says how to read a response payload as a table instead of guessing its shape. It is allowed with `mcp` or `url` only, and is required with `mcp`. `result:` is structural only: casts, renames, filters and aggregation stay in `transform:`.

| `format` | Payload it reads | `path` |
|---|---|---|
| `records` | An array of objects | Optional dot-separated keys to the array; without it the payload itself is the array |
| `columns_rows` | An object with `columns` (an array of names, or of objects with a `name`) and `rows` (an array of arrays) | Optional dot-separated keys to that object |
| `csv` | Text with a header row | Not allowed |

Decoding is strict: a payload that does not match its declared format fails with `FetchError::DecodeFailed` saying what was expected and what was found, and there is no fallback to another format.

```yaml
data:
  url: "https://api.example.com/export"
  result:
    format: csv
```

A host that fetches a payload on its own server uses the same decoder from `chartml-core`: `chartml_core::decode_result(payload, result)` (`payload` is a JSON `serde_json::Value`; for `csv` pass the text as a JSON string).

#### Declared columns

A source whose result has no rows may not be able to say what its columns are, and some tools leave empty fields out of their answer. `columns:` names the columns and their types (`string`, `number` or `boolean`). It works on inline `rows`, `url` (CSV included) and `mcp` sources, on any entry of a named-source map, and on a `type: source` component.

```yaml
data:
  mcp: tracker
  tool: team_totals
  result: { format: records }
  columns: { team: string, points: number }
```

A declared column the rows do not have is added, empty. A column with no value in any row takes the declared type. A column with values keeps the type they give it. The columns are applied after the source is fetched, so two charts that share one cached call do not see each other's. A host that decodes payloads itself applies them with `chartml_core::data::apply_declared_columns(table, columns)`.

#### Charts with nothing to show

A chart with no rows draws "No data" at its usual size, under its title. Bar, line, area, pie, doughnut and combination charts do the same when no row has both a category and a value in a plotted field; a scatter chart when no row has both `x` and `y`; a metric card when its value is empty (it keeps its label; a zero is shown as zero). When there is nothing to show and the data's columns are known, a column that `visualize` names and the data does not have is an error; with no rows and no known columns it cannot be checked. The text takes the theme's secondary text colour and has the class `chartml-no-data`.

#### HTTP response decoding

`HttpProvider` issues a `GET` against `url` and decodes the response body
according to the `Content-Type` header.

**Arrow IPC** — when `Content-Type` starts with
`application/vnd.apache.arrow` (e.g. `application/vnd.apache.arrow.stream`),
the body is parsed as Arrow IPC bytes via `DataTable::from_ipc_bytes`.

**JSON** — every other content type is parsed as JSON. The provider accepts
three top-level shapes so common API conventions work without a
server-side adapter:

1. **Bare array of objects** — used directly as rows.

   ```json
   [
     {"month": "Jan", "revenue": 125000},
     {"month": "Feb", "revenue": 138000}
   ]
   ```

2. **Object with a wrapper key** — when the parsed value is an object, the
   provider unwraps the first key it finds from this list, in this order:
   `rows`, `data`, `results`. The unwrapped value must itself be an array
   of objects.

   ```json
   { "rows": [ {"month": "Jan", "revenue": 125000} ] }
   ```

   ```json
   { "data": [ {"month": "Jan", "revenue": 125000} ] }
   ```

   ```json
   { "results": [ {"month": "Jan", "revenue": 125000} ] }
   ```

3. **Anything else** — the provider returns `FetchError::DecodeFailed`
   with the discovered shape in the message. JSON arrays whose entries
   are not objects are also rejected.

The wrapper-key list is fixed (no configuration knob): if your API
returns a different shape, state the shape with a `result:` block (shown
above) or wrap or transform the response server-side or register a custom
provider via `register_provider("http", ...)`. When a `url` source has a
`result:` block, the provider uses that block instead of these guesses; without
`result`, the behavior above is unchanged.

### Transform Layer (Optional)

The transform layer contains data transformation stages. Currently the built-in stage is `aggregate`, which groups, filters, and calculates data.

**Dimensions and Measures:**
```yaml
transform:
  aggregate:
    dimensions:
      - product
      - region
      - column: "DATE_TRUNC(sale_date, 'MONTH')"
        name: year_month
        type: date

    measures:
      - column: revenue
        aggregation: sum
        name: total_revenue

      - column: units
        aggregation: count
        name: total_units

      # Post-aggregation calculation
      - expression: "total_revenue / total_units"
        name: avg_price
        type: number
```

**Aggregation Functions:**
`sum`, `avg`, `min`, `max`, `count`, `countDistinct`, `median`, `stddev`, `variance`, `percentile25`, `percentile50`, `percentile75`, `percentile90`, `percentile95`, `percentile99`

**Filters with Parameter References:**
```yaml
transform:
  aggregate:
    filters:
      combinator: and  # or "or"
      rules:
        - field: region
          operator: in
          value: "$dashboard_filters.selected_regions"  # Named param reference

        - field: total_revenue
          operator: ">="
          value: "$revenue_filter.minimum_revenue"  # Different named block

        - field: date
          operator: between
          value: ["$time_filter.date_range.start", "$time_filter.date_range.end"]  # Nested access
```

**Filter Operators:**
`=`, `!=`, `<`, `>`, `<=`, `>=`, `in`, `notIn`, `contains`, `startsWith`, `endsWith`, `between`, `isNull`, `isNotNull`

**Smart Filtering:**
- Dimension fields → WHERE clause (pre-aggregation)
- Measure fields → HAVING clause (post-aggregation)

**Sort and Limit:**
```yaml
transform:
  aggregate:
    sort:
      - field: total_revenue
        direction: desc
      - field: region
        direction: asc

    limit: 100
```

### Visualize Layer

Describes how to render data as visual marks.

**Core Concept:**
- **Columns**: Categories / X-axis (the independent variable - what you're grouping or organizing by)
- **Rows**: Values / Y-axis (the dependent variable - the measurements or quantities)
- **Marks**: Additional encoding channels (color, size, text)

**Important: Understanding columns vs rows**

The most common mistake is reversing `columns` and `rows`. Remember:
- **`columns:`** = Categories (region, month, product name, etc.)
- **`rows:`** = Numbers (revenue, count, score, etc.)

**Correct:**
```yaml
columns: region      # Categories on x-axis
rows: revenue        # Values on y-axis
```

**Incorrect:**
```yaml
columns: revenue     # Wrong - revenue is a value, not a category
rows: region         # Wrong - region is a category, not a value
```

**Basic Structure:**
```yaml
visualize:
  type: bar | line | area | scatter | bubble | pie | doughnut | table | metric
  mode: stacked | grouped | normalized  # Optional, for bar/area
  orientation: vertical | horizontal   # Optional, for bar charts

  columns: field_name
  rows: field_name

  marks:              # Optional
    color: field_name
    size: field_name
    text: field_name

  axes:               # Optional — use semantic keys (recommended)
    columns:            # Category axis (follows orientation)
      label: "Label"
    rows:               # Measure axis (follows orientation)
      label: "Label"
      format: "$,.0f"
      min: 0
      max: 100
      nice: true        # Round the ends to nice values (the default when neither min nor max is set; false draws the data's own extent)
    right:              # Secondary measure axis (dual-axis charts)
      label: "Label"
      format: ",.0f"
      min: 0            # Optional - as for the left axis (min, max, nice)
      max: 100

  annotations:        # Optional - reference lines, bands, markers
    - type: line | band
      axis: left | right | x
      value: number     # For line
      from: number      # For band start
      to: number        # For band end
      label: "text"
      color: "#color"

  style:              # Optional
    height: 400
```

**Chart Types:**

1. **Bar Chart**
```yaml
visualize:
  type: bar
  mode: grouped        # or stacked
  orientation: vertical
  columns: region
  rows: revenue
  marks:
    color: product     # Group by product
  axes:
    rows:
      label: "Revenue ($)"
      format: "$,.0f"
  style:
    height: 400
```

2. **Line Chart**
```yaml
visualize:
  type: line
  columns: month
  rows: revenue
  marks:
    color: region     # Separate line per region
  axes:
    rows:
      format: "$,.0f"
  style:
    height: 400
```

**Range marks** shade the band between two fields, such as a forecast confidence band. A range mark has no `field`; it names an `upper` and a `lower` field:
```yaml
visualize:
  type: line
  columns: date
  rows:
    - field: visitors
    - field: forecast
      lineStyle: dashed       # solid (default) | dashed | dotted
    - mark: range
      upper: upper_bound
      lower: lower_bound
      color: "#4285f4"
      opacity: 0.15           # Optional (default 0.15)
```

3. **Pie/Doughnut Chart**
```yaml
visualize:
  type: pie           # or doughnut
  columns: category   # Slice labels
  rows: revenue       # Slice sizes
  style:
    height: 400
```

4. **Metric Card**
```yaml
visualize:
  type: metric
  value: current_value
  label: "Revenue"             # Optional - label shown inside card
  format: "$,.0f"              # Optional - omit to show the raw number (1234567)
  compareWith: previous_value  # Optional - show trend
  invertTrend: false           # Optional - invert trend colors (true = red for increase, green for decrease)
```

**Metric Labeling:**
- `chart.title` (optional) → Title shown **above** the card by the Leptos component and the legacy `@chartml/core` DOM renderer, as for all chart types; it is not part of the rendered SVG. When `visualize.label` is not set, a title-only card shows the title once, as that heading, with no label inside the card (the label row stays, empty, so cards side by side keep their values lined up). Where the SVG is shown on its own, with no heading (`renderToSvg` in the npm components and markdown plugins, `render_to_png`), the title is shown inside the card instead, still once
- `visualize.label` (optional) → Label shown **inside** card (metric-specific); the title never appears beside it
- If neither a title nor a label is specified → the in-card label is the name of the `value` field (e.g. `total_revenue`), so a card always shows a label

**Metric Value Formatting:**

`visualize.format` is optional. When set, it is a
[d3-format](https://d3js.org/d3-format) string applied to the value, e.g.
`"$,.0f"` shows `1234567` as `$1,234,567`.

With **no** `visualize.format`, the card shows the **raw number**: no thousands
separators, no currency or unit symbol, and no fixed decimal precision.

| Data value | Card shows |
|------------|------------|
| `1234567` | `1234567` |
| `1234567.89` | `1234567.89` |
| `0.125` | `0.125` |
| `-1234567` | `-1234567` |
| `1e21` | `1000000000000000000000` |

Whole numbers print without a decimal point (`100`, not `100.0`). Fractional
values print the shortest run of significant digits that round-trips to the
same `f64`, so `0.1` shows `0.1` and `0.30000000000000004` stays in full rather
than becoming `0.3`. No value is ever printed in scientific notation.

```yaml
visualize:
  type: metric
  value: current_value
  # No format: the card shows 1234567, not 1,234,567
```

5. **Table**
```yaml
visualize:
  type: table
  columns: region               # First column of the table
  rows:                         # One more column per field, in order
    - field: revenue
      label: "Revenue"          # Optional - header text (default: the field name)
      format: "$,.0f"           # Optional - number/date format
      align: right              # Optional - left | center | right
      width: 120                # Optional - pixels, or auto

  style:
    pageSize: 25                # Optional - rows per page
```

**Table Settings:**
- `columns` / `rows` → Each field becomes one table column: the `columns` field first, then each `rows` field in order. With neither set, every field in the data is shown. A field may be a name or an object with `field`, `label`, `format`, `align` and `width`
- `align` (optional) → `left`, `center` or `right`. Without it, numbers are right-aligned and everything else is left-aligned. Any other value fails to parse
- `width` (optional) → A number of pixels greater than 0, or `auto` (the default), which sizes the column from its header label and values. The cell padding is included in the width, and a column is never narrower than its padding. Any other value is rejected: a number of 0 or less with an error when the chart renders, anything else when the spec is parsed
- `style.pageSize` (optional) → Rows per page, an integer of 1 or more. Defaults to 50. A table with more rows than this shows one page at a time, with Previous and Next buttons and the current page ("Showing 1–50 of 120 · Page 1 of 3") in a footer, and every row is reachable. Only the current page's rows are rendered (the `tablePage` render option, from 0, picks the page and tells the renderer that a host drives the pager, so a host passes it even for page 0; a page past the last is an error), and the columns are sized from every row, so they keep their widths on every page. The buttons work where the host connects them: `ChartMLChart` in `chartml-leptos` does it itself, `@chartml/react` and `@chartml/markdown-react` do it, and a page that mounts the SVG from `@chartml/core` calls `attachTablePager(container, onPageChange)` and renders the page it is given. Where nothing can run (a static SVG file, a PNG, markdown rendered to HTML, server-side rendering) the table shows its first page and the buttons are disabled. A table with no more rows than `pageSize` has no footer
- `--chartml-table-cell-padding` (CSS variable) → The padding of every cell, default `8px 12px`. It takes one to four lengths in `px`, `em` or `rem` (or unitless `0`). A percentage is not supported, because the renderer measures the padding to size the columns. The Rust renderer rejects an unsupported value in the theme with an error, while a value a host sets in CSS reaches the browser as written and is not checked

```chartml
type: chart
version: 1
title: "Revenue by Region"

data:
  provider: inline
  rows:
    - { region: "US", revenue: 15000, customers: 120 }
    - { region: "EU", revenue: 12000, customers: 95 }
    - { region: "APAC", revenue: 9000, customers: 70 }
    - { region: "LATAM", revenue: 4000, customers: 31 }

visualize:
  type: table
  columns: region
  rows:
    - field: revenue
      label: "Revenue"
      format: "$,.0f"
      width: 140
    - field: customers
      label: "Customers"
      align: center
  style:
    pageSize: 3
```

6. **Dual-Axis Chart**
```yaml
visualize:
  type: bar
  columns: month
  rows:
    - field: revenue
      mark: bar
      axis: left
      color: "#4285f4"

    - field: customers
      mark: line
      axis: right
      color: "#34a853"

  axes:
    rows:
      label: "Revenue ($)"
      format: "$,.0f"
    right:
      label: "Customers"
      format: ",.0f"
```

### Annotations (Reference Lines & Bands)

Add visual markers to highlight goals, targets, or significant values.

**Reference Line (horizontal or vertical):**
```yaml
annotations:
  - type: line
    axis: left              # Which axis to attach to
    value: 150000           # Y-value for horizontal line
    orientation: horizontal
    label: "Goal"
    labelPosition: end      # start | center | end
    color: "#34a853"
    strokeWidth: 2
    dashArray: "5,5"        # Dashed line
```

**Reference Band (range):**
```yaml
annotations:
  - type: band
    axis: left
    from: 140000            # Start of band
    to: 160000              # End of band
    orientation: horizontal
    label: "Target Range"
    color: "#34a853"
    opacity: 0.15
```

**Event Marker (vertical line):**
```yaml
annotations:
  - type: line
    axis: x
    value: "2025-03-15"     # X-value for vertical line
    orientation: vertical
    label: "Product Launch"
    color: "#4285f4"
```

See the [Examples page](./examples) for complete annotation examples with goals, targets, and event markers.

### Complete Chart Examples

**Example 1: Simple Bar Chart with Source Reference**
```yaml
type: chart
version: 1
title: "Revenue by Region"

data: quarterly_sales         # Reference named Source

transform:
  aggregate:
    dimensions: [region]
    measures:
      - column: revenue
        aggregation: sum
        name: total_revenue

visualize:
  type: bar
  columns: region
  rows: total_revenue
  axes:
    left:
      label: "Revenue ($)"
      format: "$,.0f"
  style:
    height: 400
```

**Example 2: Chart with Inline Parameters and Filtering**
```yaml
type: chart
version: 1
title: "Filtered Regional Sales"

params:
  - id: selected_regions
    type: multiselect
    label: "Regions"
    options: ["US", "EU", "APAC", "LATAM"]
    default: ["US", "EU"]

data: quarterly_sales

transform:
  aggregate:
    dimensions: [region]
    measures:
      - column: revenue
        aggregation: sum
        name: total_revenue

    filters:
      combinator: and
      rules:
        - field: region
          operator: in
          value: "$selected_regions"  # Chart-level param (no prefix)

visualize:
  type: bar
  columns: region
  rows: total_revenue
  axes:
    left:
      label: "Revenue ($)"
      format: "$,.0f"
  style:
    height: 400
```

**Example 3: Inline Data with Multiple Charts in Grid**
```yaml
- type: chart
  version: 1
  title: "Q1 Revenue"
  layout:
    colSpan: 6

  data:
    provider: inline
    rows:
      - region: "US"
        revenue: 25000
      - region: "EU"
        revenue: 18000

  visualize:
    type: bar
    columns: region
    rows: revenue
    style:
      height: 300

- type: chart
  version: 1
  title: "Q1 Customers"
  layout:
    colSpan: 6

  data:
    provider: inline
    rows:
      - region: "US"
        customers: 150
      - region: "EU"
        customers: 120

  visualize:
    type: bar
    columns: region
    rows: customers
    style:
      height: 300
```

---

## Component 4: Style

Reusable visual theming component that defines default appearance for charts.

### Mental Model

Styles are **default bundles** that cascade down the scope hierarchy (system → workspace → user → dashboard → chart), with more specific scopes overriding less specific ones. System defaults are defined in `system-defaults.chartml` and provide built-in themes.

### Structure

```yaml
type: style
version: 1
name: corporate_theme

# Color palette
colors: ["#4285f4", "#ea4335", "#fbbc04", "#34a853"]

# Grid defaults
grid:
  x: false
  y: true
  color: "#e0e0e0"
  opacity: 0.5
  dashArray: "2,2"

# Default height
height: 400

# Line chart defaults
showDots: false
strokeWidth: 2

# Typography (optional)
fonts:
  title:
    family: "Inter, sans-serif"
    size: 18
    weight: 600
    color: "#202124"

  axis:
    family: "Inter, sans-serif"
    size: 12
    color: "#5f6368"

  dataLabel:
    family: "Inter, sans-serif"
    size: 11
    weight: 500
```

### Properties

**Core Properties:**
- `colors` - Array of color values for multi-series charts (12-color system with automatic fallback)
- Colour values (in `colors` and every other `color` field) must be a hex colour, `rgb()`/`rgba()`, `hsl()`/`hsla()`, a CSS colour name, or a same-document reference such as `url(#my-gradient)`. External `url(...)`, `javascript:` and `data:` values fail the render with an error naming the field; they are never replaced by a default.
- `grid` - Grid line configuration (x/y visibility, color, opacity, dashArray)
- `height` - Default chart height in pixels. The chart is this tall whatever its labels and legend need. In a short or crowded chart the marks keep at least half the height under the title: a top or bottom legend gets fewer rows, x axis labels are cut, the legend is left out, and x labels that cannot show one letter are not drawn
- Category names of horizontal bars take at most half the width; a longer name is cut with an ellipsis and shown in full on hover
- `showDots` - Show dots on line charts (boolean, default `true`; `false` draws no point markers)
- `strokeWidth` - Line thickness in pixels for line paths and area outlines (number, 0 or more)
- `legend` - Legend configuration:
  - `position` - `top`, `right`, `bottom` (default), `left` or `none` (no legend, and no room kept for one)
  - `orientation` - `horizontal` (items side by side, wrapping onto up to three rows) or `vertical` (one item per row). Defaults to `vertical` at the left or right and `horizontal` at the top or bottom. A left or right legend takes at most 30% of the chart width; longer labels end in an ellipsis.
  - Any other value fails the render with an error naming the field.

**Inline style properties** (accepted in an inline `style` on a chart, in `visualize.style`, or in a Config; not in a Style component). The engine reads them from `visualize.style`:
- `width` - Chart width in pixels
- `curveType` - Line curve: `linear` or `step`; anything else draws the default smooth curve
- `fillOpacity` - Fill opacity, 0 to 1
- `pageSize` - Table-only rows per page (see Table)

A chart's `style` is the name of a Style component or an inline object with these properties. A Config's `style` takes the same two forms. The engine applies both as described in [Resolution Order](#resolution-order).

A Style component takes only the properties listed under Core Properties and Typography; any other key (for example `fillOpacity`, which belongs in an inline style) fails with an error naming it.

**Typography (Optional):**
- `fonts.title` - Title font configuration (family, size, weight, color)
- `fonts.axis` - Axis label font configuration
- `fonts.dataLabel` - Data label font configuration (family, size, weight, color)

Each font takes `family` (a CSS font family list of names separated by commas, using only letters, digits, spaces, hyphens, underscores and quotes around a name, such as `Inter, 'Helvetica Neue', sans-serif`; any other character fails the render), `size` (pixels, greater than 0), `weight` and `color`. `weight` is a whole number from 1 to 1000, or one of the CSS keywords `normal` (400), `bold` (700), `bolder` and `lighter` (relative to the default weight for that text, as in CSS). A number written as a string (`"600"`) is also accepted, for specs stored before numeric weights. Any other weight, or a size of 0 or less, fails the render with an error naming the field.

Where each font applies:
- `fonts.title` - the chart title wherever it is drawn: the heading a host draws above the chart (the Leptos component; hosts read it from the chart's resolved theme), the title the engine draws at the top of the SVG where no host heading exists (family, size, weight and colour), and the in-card title of a metric card shown without a heading (family, weight and colour; the card sizes its own text to fit).
- `fonts.axis` - axis titles and tick labels on bar, line, area, scatter and bubble charts. Table cells are not axis text and keep the table's own typography.
- `fonts.dataLabel` - values drawn on bars and line points. A field's own `dataLabels.fontSize` and `dataLabels.color` take precedence.

### Built-in Color Palettes

The system provides three professionally-designed 12-color palettes optimized for data visualization:

**1. autumn_forest** (Default)
- Improved BI palette with accessibility focus
- Colors: Ocean, Amber, Forest, Coral, Violet, Chartreuse, Burgundy, Indigo, Sienna, Teal, Sage, Mauve
- Best for: General purpose dashboards, mixed data types

**2. spectrum_pro**
- Inspired by Tableau with warmer tones
- Colors: Azure, Tangerine, Seafoam, Crimson, Orchid, Marigold, Steel, Jade, Burgundy, Periwinkle, Chartreuse, Slate Blue
- Best for: Professional presentations, warm color schemes

**3. horizon_suite**
- Inspired by Looker with deeper saturation
- Colors: Cobalt, Emerald, Sunset, Lavender, Gold, Teal, Berry, Moss, Peach, Indigo, Pine, Rose
- Best for: High-contrast displays, vibrant visualizations

### Automatic Fallback Colors

The system automatically handles charts with more than 12 series:

- **1-12 series**: Uses the base 12-color palette for maximum contrast
- **13-24 series**: Automatically generates 12 additional desaturated variants by:
  - Reducing saturation by 40%
  - Normalizing luminosity toward mid-range
  - Maintaining hue relationships for consistency
- **25+ series**: Cycles through the combined 24-color palette

**Recommendation**: For charts with >12 categories, consider:
- Filtering data to show top categories
- Using small multiples (separate charts)
- Grouping smaller categories into "Other"

### Usage in Charts

**Reference by name:**
```yaml
type: chart
version: 1
title: "Revenue Trend"
style: corporate_theme  # Reference style by name

data: sales_data
visualize:
  type: line
  columns: month
  rows: revenue
  # Inherits colors, grid, height, fonts from corporate_theme
```

**Inline override (deep merge):**
```yaml
type: chart
version: 1
style: corporate_theme  # Use as base

data: sales_data
visualize:
  type: bar
  style:
    height: 600           # Override just height
    grid:
      color: "#ff0000"    # Override just grid color
    # Colors, fonts, other grid props still from corporate_theme
```

### Deep Merge Behavior

Chart inline styles are **deep merged** with referenced styles. This allows surgical overrides without losing inherited values.

**Example:**
```yaml
# Referenced style has
grid:
  x: false
  y: true
  color: "#e0e0e0"
  opacity: 0.5

# Chart overrides just color
visualize:
  style:
    grid:
      color: "#ff0000"

# Effective result (deep merge)
grid:
  x: false           # From style
  y: true            # From style
  color: "#ff0000"   # From chart override
  opacity: 0.5       # From style
```

---

## Component 5: Config

Scope-level configuration that sets defaults for all charts within that scope.

### Purpose

Sets scope-level defaults (system/workspace/user/dashboard) without repeating `style:` on every chart. System defaults are defined in `system-defaults.chartml`.

### Structure

```yaml
type: config
version: 1

# Reference named style
style: corporate_theme

# OR inline style definition
style:
  colors: ["#4285f4", "#ea4335"]
  grid:
    y: true
    color: "#e0e0e0"
  height: 400
```

### Usage

**Dashboard with config:**
```yaml
type: config
version: 1
style: corporate_theme  # All charts inherit this by default
```

**Charts automatically inherit:**
```yaml
type: chart
version: 1
title: "Revenue"
data: sales_data
visualize:
  type: bar
  # corporate_theme applied automatically from config
```

**Charts can override:**
```yaml
type: chart
version: 1
style: dark_theme  # Override config default
data: sales_data
visualize:
  type: line
```

### Resolution Order

When resolving a chart's style, the system cascades through six levels of specificity:

**1. System Config** (Base)
   - Defined in `system-defaults.chartml`
   - Provides `autumn_forest` as the default palette
   - All charts inherit these unless overridden

**2. Workspace Config** (Organization Defaults)
   - Set by workspace admins in Settings → Chart Styles
   - Applies to all users in the workspace
   - Accessed via: `/api/v1/workspaces/chartml-config`
   - Example:
     ```yaml
     type: config
     version: 1
     style: spectrum_pro  # All workspace charts use this palette
     ```

**3. User Config** (Personal Defaults)
   - Set by individual users in Settings → Chart Styles
   - Overrides workspace defaults for that user only
   - Accessed via: `/api/v1/users/chartml-config`
   - Example:
     ```yaml
     type: config
     version: 1
     style: horizon_suite  # Override workspace default
     ```

**4. Dashboard Config** (Dashboard Defaults)
   - Defined in dashboard markdown with `type: config` block
   - Applies to all charts in that dashboard
   - Overrides user and workspace defaults
   - Example:
     ```yaml
     type: config
     version: 1
     style: corporate_theme  # Dashboard-specific style
     ```

**5. Chart Style Reference** (Chart-Specific)
   - Defined with `style:` field on chart
   - References a named style by name
   - Overrides all config defaults
   - Example:
     ```yaml
     type: chart
     version: 1
     style: dark_theme  # This chart uses dark_theme
     data: sales_data
     visualize:
       type: bar
     ```

**6. Inline Style** (Surgical Overrides)
   - Defined with `visualize.style` in chart spec
   - Highest specificity - overrides everything
   - Use for one-off customizations
   - Example:
     ```yaml
     type: chart
     version: 1
     data: sales_data
     visualize:
       type: bar
       style:
         height: 600           # Override just height
         colors: ["#ff0000"]   # Override just colors
     ```

**Deep Merge Behavior**: Each level is deep-merged with the previous, so you only override what you specify. All other properties are inherited. `grid`, each `fonts` role and `legend` merge field by field; a list such as `colors` is replaced whole.

**What the engine applies**: for every chart the rendering engine merges, in order: each registered Config's style, in the order the Configs were registered (a host registers its system, workspace and user defaults as Config components, in that order: levels 1 to 3), then a Config in the chart's own document (the dashboard's, level 4), then the chart's own `style:` (a style name or an inline object, level 5), then `visualize.style` (level 6). The engine's theme and default palette sit beneath every level.

- Configs cascade: a later Config overrides only the fields its style sets, so a dashboard Config that sets only `height` keeps the workspace palette and fonts.
- A host whose defaults change (for example, a user edits their chart style settings) calls `clear_configs()` (`clearConfigs()` in JavaScript) and registers the current Configs again, in order. Registered Styles stay.
- Registering a Style with a name already in use replaces the earlier one.
- A Config may be registered before the Style it names; names are looked up when a chart renders.
- A chart, or a Config, that names a Style that is not registered fails the render with an error naming the style and where it was referenced. It never falls back to the defaults.
- A resolved `height` (from any level) sets the chart's height even when the host passes a container height, as an inline `visualize.style.height` does.
- Every level's colours pass the same colour check as inline colours, and its font weights, sizes and legend values are validated; an invalid value fails with an error naming the style it came from (for example `style 'corporate_theme'.fonts.title.weight`).

---

## Variable References

Charts can reference parameters using `$params.*` syntax:

**Simple Reference:**
```yaml
value: "$params.minimum_revenue"
```

**Nested Reference:**
```yaml
value: ["$params.date_range.start", "$params.date_range.end"]
```

**Resolution:**
1. Variables are resolved before chart execution
2. `"$params.region"` → `["US", "EU"]` (from param state)
3. Resolved values flow through Data → Transform → Visualize pipeline

---

## Number and Date Formatting

ChartML uses [d3-format](https://d3js.org/d3-format) for number formatting and [d3-time-format](https://d3js.org/d3-time-format) for date formatting.

### Common Number Formats

| Format | Example Output | Description |
|--------|---------------|-------------|
| `$,.0f` | $1,234 | Currency with thousands separator, no decimals |
| `$,.2f` | $1,234.56 | Currency with thousands separator, 2 decimals |
| `,.0f` | 1,234 | Thousands separator, no decimals |
| `.1%` | 12.3% | Percentage with 1 decimal place |
| `.0%` | 12% | Percentage with no decimals |
| `~s` | 1.2K, 3.4M, 5.6B | SI-prefix notation (K, M, B, T) |
| `.2e` | 1.23e+4 | Scientific notation |
| `+,.0f` | +1,234 | Always show sign |

### Usage in ChartML

Formats can be applied to:
- **Axis labels**: `axes.rows.format`
- **Data labels**: `rows.dataLabels.format`
- **Metric values**: `visualize.format`

All of these are optional. A metric with no `visualize.format` shows the raw
number exactly as the renderer prints it: `1234567`, not `1,234,567` — see
*Metric Value Formatting* under [Visualize Layer](#visualize-layer) above.

**Example:**
```yaml
visualize:
  type: bar
  columns: month
  rows:
    field: revenue
    dataLabels:
      show: true
      format: "$,.0f"    # Format data labels
  axes:
    left:
      label: "Revenue ($)"
      format: "$,.0f"    # Format axis ticks
```

**Reference:** See [d3-format documentation](https://d3js.org/d3-format) for complete format specification.

---

## Grid Layout

Charts can be arranged in a responsive 12-column grid:

```yaml
layout:
  colSpan: 6  # Takes 6 columns (half width)
```

- Default: `colSpan: 12` (full width)
- Responsive: Automatically adjusts for mobile/tablet
- Multiple charts in one block create a grid automatically

---

## Complete Dashboard Example

```markdown
# Sales Dashboard

Dashboard-level parameters (affect all charts):

```chartml
type: params
version: 1
params:
  - id: global_date_range
    type: daterange
    label: "Date Range"
    default:
      start: "2024-01-01"
      end: "2024-12-31"

  - id: selected_regions
    type: multiselect
    label: "Regions"
    options: ["US", "EU", "APAC", "LATAM"]
    default: ["US", "EU"]
```

Reusable data source:

```yaml
type: source
version: 1
name: sales_data
provider: http
url: "https://api.example.com/sales?year=2024"
cache:
  ttl: 6h
```

Charts using source and parameters:

```yaml
- type: chart
  version: 1
  title: "Revenue by Region"
  layout:
    colSpan: 6

  data: sales_data        # Reference the Source

  transform:
    aggregate:
      dimensions: [region]
      measures:
        - column: revenue
          aggregation: sum
          name: total_revenue

      filters:
        combinator: and
        rules:
          - field: region
            operator: in
            value: "$params.selected_regions"

          - field: sale_date
            operator: between
            value: ["$params.global_date_range.start", "$params.global_date_range.end"]

  visualize:
    type: bar
    columns: region
    rows: total_revenue
    axes:
      rows:
        label: "Revenue ($)"
        format: "$,.0f"
    style:
      height: 400

- type: chart
  version: 1
  title: "Customer Count"
  layout:
    colSpan: 6

  data: sales_data

  transform:
    aggregate:
      dimensions: [region]
      measures:
        - column: customers
          aggregation: countDistinct
          name: unique_customers

      filters:
        combinator: and
        rules:
          - field: region
            operator: in
            value: "$params.selected_regions"

  visualize:
    type: bar
    columns: region
    rows: unique_customers
    style:
      height: 400
```

---

**End of Specification**
