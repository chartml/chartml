//! A chart with nothing to show draws "No data", for every chart type, and a
//! column it names that the data does not have is still an error.

use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::datatypes::{DataType, Field, Schema};
use chartml_chart_cartesian::CartesianRenderer;
use chartml_chart_metric::MetricRenderer;
use chartml_chart_pie::PieRenderer;
use chartml_chart_scatter::ScatterRenderer;
use chartml_chart_table::TableRenderer;
use chartml_core::data::DataTable;
use chartml_core::theme::Theme;
use chartml_core::{ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use chartml_render::{element_to_svg, render_to_png};

/// The chart types that plot one field against another.
const PLOTTED: [&str; 7] = ["bar", "line", "area", "pie", "doughnut", "scatter", "bubble"];

fn chartml() -> ChartML {
    let mut c = ChartML::new();
    for kind in ["bar", "line", "area"] {
        c.register_renderer(kind, CartesianRenderer::new());
    }
    c.register_renderer("pie", PieRenderer::new());
    c.register_renderer("doughnut", PieRenderer::new());
    c.register_renderer("scatter", ScatterRenderer::new());
    c.register_renderer("bubble", ScatterRenderer::new());
    c.register_renderer("metric", MetricRenderer::new());
    c.register_renderer("table", TableRenderer::new());
    c.register_transform(DataFusionTransform);
    c
}

/// The fields a chart of `kind` shows: `team` against `value`.
fn fields(kind: &str) -> &'static str {
    match kind {
        "metric" => "  value: value\n",
        "table" => "",
        _ => "  columns: team\n  rows: value\n",
    }
}

fn all_types() -> impl Iterator<Item = &'static str> {
    PLOTTED.into_iter().chain(["metric", "table"])
}

/// A chart of `kind` over inline `rows`, with an optional SQL transform.
fn spec(kind: &str, rows: &str, sql: Option<&str>, visualize: &str) -> String {
    let transform = sql.map_or(String::new(), |sql| format!("transform:\n  sql: \"{sql}\"\n"));
    format!(
        "type: chart\nversion: 1\ntitle: Sales\ndata:\n  provider: inline\n  rows: {rows}\n{transform}visualize:\n  type: {kind}\n{visualize}"
    )
}

/// The SVG of `yaml` through the synchronous path.
fn render(yaml: &str) -> Result<String, String> {
    let element = chartml().render_from_yaml(yaml).map_err(|e| e.to_string())?;
    Ok(element_to_svg(&element, 800.0, 400.0))
}

/// The SVG of `yaml` through fetch, transform and render.
async fn render_async(yaml: &str) -> Result<String, String> {
    let chartml = chartml();
    let opts = RenderOptions::default();
    let fetched = chartml.fetch(yaml, &opts).await.map_err(|e| e.to_string())?;
    let prepared = chartml.transform(fetched, &opts).await.map_err(|e| e.to_string())?;
    chartml.render_prepared_to_svg(&prepared, &opts).map_err(|e| e.to_string())
}

fn count(svg: &str, text: &str) -> usize {
    svg.matches(&format!(">{text}<")).count()
}

#[track_caller]
fn assert_no_data(svg: &str, context: &str) {
    assert_eq!(count(svg, "No data"), 1, "{context}: {svg}");
    assert!(svg.contains("chartml-no-data"), "{context}: {svg}");
    assert_eq!(count(svg, "Sales"), 1, "{context}: {svg}");
}

#[test]
fn every_chart_type_with_no_rows_shows_no_data() {
    for kind in all_types() {
        let yaml = spec(kind, "[]", None, fields(kind));
        let svg = render(&yaml).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_no_data(&svg, kind);
    }
}

#[tokio::test]
async fn every_chart_type_over_a_query_with_no_rows_shows_no_data() {
    for kind in all_types() {
        let yaml = spec(
            kind,
            "[{ team: a, value: 1 }]",
            Some("SELECT team, value FROM source WHERE value > 5"),
            fields(kind),
        );
        let svg = render_async(&yaml).await.unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_no_data(&svg, kind);
    }
}

#[test]
fn rows_without_a_category_or_without_a_value_show_no_data() {
    let rows = "[{ team: a, value: null }, { team: null, value: 3 }]";
    for kind in PLOTTED {
        let svg = render(&spec(kind, rows, None, fields(kind)))
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_no_data(&svg, kind);
    }
}

#[test]
fn a_range_with_no_bounds_shows_no_data_and_one_bound_is_enough_to_draw() {
    let visualize = "  columns: team\n  rows:\n    - { mark: range, upper: high, lower: low }\n";
    let empty = spec("line", "[{ team: a, high: null, low: null }]", None, visualize);
    assert_no_data(&render(&empty).expect("empty range"), "range");
    for rows in ["[{ team: a, high: 4, low: 1 }]", "[{ team: a, high: 4, low: null }]"] {
        let drawn = spec("line", rows, None, visualize);
        assert_eq!(count(&render(&drawn).expect("range"), "No data"), 0, "{rows}");
    }
}

#[test]
fn one_row_with_both_among_empty_ones_draws_the_chart() {
    let rows = "[{ team: a, value: null }, { team: b, value: 3 }]";
    for kind in PLOTTED {
        let svg = render(&spec(kind, rows, None, fields(kind)))
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(count(&svg, "No data"), 0, "{kind}: {svg}");
        assert!(!svg.contains("chartml-no-data"), "{kind}: {svg}");
    }
}

#[test]
fn a_second_series_with_values_draws_the_chart() {
    let visualize = "  columns: team\n  rows: [value, target]\n";
    let yaml = spec("bar", "[{ team: a, value: null, target: 3 }]", None, visualize);
    assert_eq!(count(&render(&yaml).expect("bar"), "No data"), 0);
}

#[test]
fn a_metric_with_no_value_keeps_its_label_and_shows_no_data() {
    let visualize = "  value: value\n  label: Revenue\n  compareWith: previous\n";
    let yaml = spec("metric", "[{ value: null, previous: 4 }]", None, visualize);
    let svg = render(&yaml).expect("metric");
    assert_eq!(count(&svg, "Revenue"), 1, "{svg}");
    assert_eq!(count(&svg, "No data"), 1, "{svg}");
    assert_eq!(count(&svg, "\u{2014}"), 0, "{svg}");
    assert!(!svg.contains("chartml-metric-trend"), "{svg}");
    assert!(svg.contains("chartml-no-data"), "{svg}");
}

#[test]
fn a_real_zero_is_shown_as_zero() {
    let yaml = spec("metric", "[{ value: 0 }]", None, "  value: value\n");
    let svg = render(&yaml).expect("metric");
    assert_eq!(count(&svg, "0"), 1, "{svg}");
    assert_eq!(count(&svg, "No data"), 0, "{svg}");
    let bar = spec("bar", "[{ team: a, value: 0 }]", None, fields("bar"));
    assert_eq!(count(&render(&bar).expect("bar"), "No data"), 0);
}

#[tokio::test]
async fn a_wrong_column_over_a_query_with_no_rows_is_an_error() {
    let cases = [
        ("bar", "  columns: tem\n  rows: value\n", "tem"),
        ("line", "  columns: team\n  rows: [value, valu]\n", "valu"),
        ("line", "  columns: team\n  rows:\n    - { mark: range, upper: hgh, lower: value }\n", "hgh"),
        ("pie", "  columns: team\n  rows: valu\n", "valu"),
        ("scatter", "  columns: team\n  rows: value\n  marks:\n    color: regon\n", "regon"),
        ("metric", "  value: valu\n", "valu"),
        ("metric", "  value: value\n  compareWith: prior\n", "prior"),
        ("table", "  columns: [team, valu]\n", "valu"),
    ];
    for (kind, visualize, missing) in cases {
        let yaml = spec(
            kind,
            "[{ team: a, value: 1 }]",
            Some("SELECT team, value FROM source WHERE value > 5"),
            visualize,
        );
        let error = render_async(&yaml).await.expect_err(&format!("{kind} {visualize} drew"));
        assert!(
            error.contains(&format!("column `{missing}` not found; columns are `team`, `value`")),
            "{kind}: {error}"
        );
    }
}

#[test]
fn a_wrong_column_in_rows_that_show_nothing_is_an_error() {
    let yaml = spec("bar", "[{ team: a, value: 1 }]", None, "  columns: team\n  rows: valu\n");
    let error = render(&yaml).expect_err("a misspelled field drew");
    assert!(error.contains("column `valu` not found"), "{error}");
}

#[test]
fn no_data_takes_the_theme_text_colour() {
    let mut chartml = chartml();
    let mut theme = Theme::default();
    theme.text_secondary = "#123456".into();
    chartml.set_theme(theme);
    let element = chartml
        .render_from_yaml(&spec("bar", "[]", None, fields("bar")))
        .expect("render");
    let svg = element_to_svg(&element, 800.0, 400.0);
    assert!(svg.contains("#123456"), "{svg}");
}

#[test]
fn no_data_keeps_the_chart_height() {
    let svg = render(&spec("bar", "[]", None, "  columns: team\n  rows: value\n  style:\n    height: 260\n"))
        .expect("render");
    assert!(svg.contains("height=\"260\""), "{svg}");
}

/// A theme whose fonts are installed wherever these tests run. A picture paints
/// no text in a font the machine does not have.
fn installed_fonts() -> Theme {
    let fonts = "Arial, Helvetica, 'Liberation Sans', 'DejaVu Sans'".to_string();
    // `Theme` is `#[non_exhaustive]`, so its fields are set one at a time.
    let mut theme = Theme::default();
    theme.title_font_family = fonts.clone();
    theme.label_font_family = fonts.clone();
    theme.data_label_font_family = fonts.clone();
    theme.numeric_font_family = fonts.clone();
    theme.legend_font_family = fonts;
    theme
}

/// The server's pictures are drawn by a rasterizer that paints SVG only, so
/// the words must be SVG: a change of their colour has to change the picture.
#[test]
fn no_data_is_painted_in_the_png_of_every_chart_type() {
    let png = |kind: &str, colour: &str| {
        let mut chartml = chartml();
        let mut theme = installed_fonts();
        theme.text_secondary = colour.into();
        chartml.set_theme(theme);
        render_to_png(&chartml, &spec(kind, "[]", None, fields(kind)), 400, 200, 72)
            .unwrap_or_else(|e| panic!("{kind}: {e}"))
    };
    for kind in all_types() {
        assert!(png(kind, "#ff0000") != png(kind, "#0000ff"), "{kind}: nothing painted");
    }
}

#[test]
fn the_label_of_a_metric_with_no_value_is_painted_in_its_png() {
    let png = |label: &str| {
        let visualize = format!("  value: value\n  label: {label}\n");
        let mut chartml = chartml();
        chartml.set_theme(installed_fonts());
        render_to_png(&chartml, &spec("metric", "[]", None, &visualize), 400, 150, 72)
            .expect("png")
    };
    assert!(png("Revenue") != png("Signups"), "the label is not painted");
}

#[tokio::test]
async fn joins_that_leave_no_row_with_both_show_no_data() {
    for join in ["LEFT", "RIGHT", "FULL OUTER"] {
        let sql = format!(
            "SELECT a.team AS team, b.value AS value FROM (SELECT team FROM source WHERE value = 1) a \
             {join} JOIN (SELECT team, value FROM source WHERE value = 2) b ON a.team = b.team"
        );
        let yaml = spec(
            "bar",
            "[{ team: a, value: 1 }, { team: b, value: 2 }]",
            Some(&sql),
            fields("bar"),
        );
        let svg = render_async(&yaml).await.unwrap_or_else(|e| panic!("{join}: {e}"));
        assert_no_data(&svg, join);
    }
}

/// The synchronous path fetches nothing, so a source that needs fetching is a
/// failure there, not an empty result.
#[test]
fn a_source_the_synchronous_path_cannot_load_is_an_error() {
    for data in [
        "  datasource: warehouse\n  query: SELECT 1\n",
        "  url: https://example.invalid/sales.json\n",
        "  provider: warehouse\n",
    ] {
        let yaml = format!(
            "type: chart\nversion: 1\ndata:\n{data}visualize:\n  type: bar\n  columns: team\n  rows: value\n"
        );
        let error = render(&yaml).expect_err(&format!("{data} drew"));
        assert!(error.contains("rows"), "{data}: {error}");
    }
}

#[tokio::test]
async fn a_callers_empty_table_keeps_its_columns() {
    let schema = Schema::new(vec![
        Field::new("team", DataType::Utf8, true),
        Field::new("value", DataType::Float64, true),
    ]);
    let data = DataTable::from_record_batch(RecordBatch::new_empty(Arc::new(schema)));
    let yaml = spec("bar", "[]", None, "  columns: team\n  rows: valu\n");
    let error = chartml()
        .render_from_yaml_with_data_async(&yaml, data)
        .await
        .expect_err("a misspelled field drew")
        .to_string();
    assert!(error.contains("column `valu` not found"), "{error}");
}

#[tokio::test]
async fn an_inline_source_with_no_rows_key_is_an_error() {
    let yaml = "type: chart\nversion: 1\ndata:\n  provider: inline\nvisualize:\n  type: bar\n  columns: team\n  rows: value\n";
    let error = render_async(yaml).await.expect_err("a source with no data drew");
    assert!(error.contains("no inline `rows`"), "{error}");
}

/// The built-in aggregate, with no transform engine: a metric of `n` over no rows.
fn built_in_metric(measure: &str) -> String {
    format!(
        "type: chart\nversion: 1\ntitle: Sales\ndata:\n  provider: inline\n  rows: []\ntransform:\n  aggregate:\n    measures:\n      - {{ column: value, aggregation: {measure}, name: n }}\nvisualize:\n  type: metric\n  value: n\n"
    )
}

/// The SVG of `yaml` through the synchronous and the asynchronous path of a
/// `ChartML` with no transform engine.
async fn render_without_an_engine(yaml: &str) -> [String; 2] {
    let mut chartml = ChartML::new();
    chartml.register_renderer("metric", MetricRenderer::new());
    let element = chartml.render_from_yaml(yaml).expect("sync render");
    let opts = RenderOptions::default();
    let fetched = chartml.fetch(yaml, &opts).await.expect("fetch");
    let prepared = chartml.transform(fetched, &opts).await.expect("transform");
    [
        element_to_svg(&element, 800.0, 400.0),
        chartml.render_prepared_to_svg(&prepared, &opts).expect("async render"),
    ]
}

#[tokio::test]
async fn a_metric_counting_no_rows_shows_zero() {
    for aggregation in ["count", "countDistinct"] {
        for svg in render_without_an_engine(&built_in_metric(aggregation)).await {
            assert_eq!(count(&svg, "0"), 1, "{aggregation}: {svg}");
            assert_eq!(count(&svg, "No data"), 0, "{aggregation}: {svg}");
        }
    }
}

#[tokio::test]
async fn a_metric_summing_no_rows_shows_no_data() {
    for aggregation in ["sum", "avg", "min", "max", "median"] {
        for svg in render_without_an_engine(&built_in_metric(aggregation)).await {
            assert_no_data(&svg, aggregation);
        }
    }
}
