//! A crowded chart keeps at least half its height for its marks: the names on
//! the x axis and the legend give up room, the chart's height does not change.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::ChartElement;
use chartml_core::layout::labels::{measure_text, TextMetrics};
use chartml_core::theme::Theme;
use chartml_core::ChartML;

const CATEGORIES: [&str; 6] = [
    "Enterprise accounts", "Mid-market accounts", "Small business plans",
    "Education customers", "Government contracts", "Partner resellers",
];
const SERIES: [&str; 7] = [
    "Organic search", "Paid search ads", "Partner referrals", "Email campaigns",
    "Social media posts", "Direct traffic", "Affiliate network",
];

/// Six long category names by seven series, for one of the four renderers.
fn spec(kind: &str, height: f64) -> String {
    let rows: String = CATEGORIES
        .iter()
        .enumerate()
        .flat_map(|(j, name)| {
            SERIES.iter().enumerate().map(move |(i, series)| {
                format!("    - {{name: \"{name}\", s: \"{series}\", a: {}, b: {}}}\n", 20 + j * i, 10 + j)
            })
        })
        .collect();
    let visualize = match kind {
        "combo" => "  type: bar\n  columns: name\n  rows:\n    - {field: a, mark: bar}\n    - {field: b, mark: line}\n  marks:\n    color: s\n".to_string(),
        "stacked" => "  type: bar\n  mode: stacked\n  columns: name\n  rows: a\n  marks:\n    color: s\n".to_string(),
        kind => format!("  type: {kind}\n  columns: name\n  rows: a\n  marks:\n    color: s\n"),
    };
    format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n{visualize}  style:\n    height: {height}\n")
}

fn draw(yaml: &str, width: f64) -> ChartElement {
    let mut chartml = ChartML::new();
    for kind in ["bar", "line", "area"] {
        chartml.register_renderer(kind, CartesianRenderer::new());
    }
    chartml.render_from_yaml_with_size(yaml, Some(width), None).expect("the spec renders")
}

fn walk<'a>(element: &'a ChartElement, into: &mut Vec<&'a ChartElement>) {
    into.push(element);
    if let ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } = element {
        children.iter().for_each(|child| walk(child, into))
    }
}

/// The length of the upright (`true`) or level (`false`) axis line.
fn axis_length(element: &ChartElement, upright: bool) -> f64 {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter_map(|e| match e {
            ChartElement::Line { x1, x2, y1, y2, class, .. } if class == "axis-line" => {
                if upright && x1 == x2 {
                    Some((y2 - y1).abs())
                } else if !upright && y1 == y2 {
                    Some((x2 - x1).abs())
                } else {
                    None
                }
            }
            _ => None,
        })
        .fold(0.0_f64, f64::max)
}

fn legend_symbols(element: &ChartElement) -> usize {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter(|e| match e {
            ChartElement::Rect { class, .. }
            | ChartElement::Line { class, .. }
            | ChartElement::Circle { class, .. } => class.contains("legend-symbol"),
            _ => false,
        })
        .count()
}

/// Every kind, at the default heights of the three screen settings and at a
/// height an author set, in third, half and full width cards.
#[test]
fn a_crowded_chart_keeps_half_its_height_for_its_marks() {
    let mut short = Vec::new();
    for kind in ["bar", "stacked", "line", "area", "combo"] {
        for height in [190.0, 260.0, 360.0, 400.0] {
            for width in [293.0, 453.0, 934.0] {
                let drawn = draw(&spec(kind, height), width);
                let plot = axis_length(&drawn, true);
                if plot < height / 2.0 - 1e-6 {
                    short.push(format!("{kind} {height}px at {width}: plot {plot}"));
                }
                assert!(legend_symbols(&drawn) > 0, "{kind} {height}px at {width}: no legend");
            }
        }
    }
    assert!(short.is_empty(), "{} short:\n{}", short.len(), short.join("\n"));
}

/// The marks keep half the height however short the chart: the legend's last
/// row goes too, and then the names get shorter.
#[test]
fn a_very_short_chart_keeps_half_its_height_for_its_marks() {
    for kind in ["bar", "stacked", "line", "area", "combo"] {
        let drawn = draw(&spec(kind, 120.0), 453.0);
        let plot = axis_length(&drawn, true);
        assert!(plot >= 60.0 - 1e-6, "{kind}: plot {plot} of 120");
        assert_eq!(legend_symbols(&drawn), 0, "{kind}: a legend with no room for it");
    }
}

/// The same chart with an x axis title.
fn titled(kind: &str, height: f64) -> String {
    spec(kind, height).replace("  style:\n", "  axes:\n    x:\n      label: \"Customer segment\"\n  style:\n")
}

/// The baselines of the axis title and of the legend's text.
fn title_and_legend(element: &ChartElement) -> (f64, Option<f64>) {
    let mut all = Vec::new();
    walk(element, &mut all);
    let title = all.iter()
        .find_map(|e| match e {
            ChartElement::Text { content, y, .. } if content == "Customer segment" => Some(*y),
            _ => None,
        })
        .expect("the axis title is drawn");
    let legend = all.iter()
        .filter_map(|e| match e {
            ChartElement::Text { y, class, .. } if class.contains("legend") => Some(*y),
            _ => None,
        })
        .reduce(f64::min);
    (title, legend)
}

/// An axis title keeps its row, inside the chart and above the legend, and the
/// marks still keep half the height.
#[test]
fn a_crowded_chart_with_an_axis_title_keeps_half_its_height_and_the_title_inside() {
    for kind in ["bar", "stacked", "line", "area", "combo"] {
        for height in [120.0, 190.0, 260.0, 400.0] {
            for width in [293.0, 934.0] {
                let drawn = draw(&titled(kind, height), width);
                let plot = axis_length(&drawn, true);
                assert!(plot >= height / 2.0 - 1e-6, "{kind} {height}px at {width}: plot {plot}");
                let (title, legend) = title_and_legend(&drawn);
                assert!(title <= height, "{kind} {height}px at {width}: title at {title}");
                if let Some(legend) = legend {
                    assert!(title < legend, "{kind} {height}px at {width}: title {title}, legend {legend}");
                }
            }
        }
    }
}

/// A name is never drawn as a bare ellipsis.
#[test]
fn a_name_that_cannot_show_one_letter_is_not_drawn() {
    for kind in ["bar", "stacked", "line", "area", "combo"] {
        for height in [60.0, 90.0, 120.0, 150.0] {
            for yaml in [spec(kind, height), titled(kind, height)] {
                let drawn = draw(&yaml, 453.0);
                let mut all = Vec::new();
                walk(&drawn, &mut all);
                assert!(
                    !all.iter().any(|e| matches!(e, ChartElement::Text { content, .. } if content == "\u{2026}")),
                    "{kind} {height}px: a bare ellipsis"
                );
            }
        }
    }
}

/// A legend at the top gives up rows as one at the bottom does; one at a side
/// takes no height.
#[test]
fn a_crowded_chart_keeps_half_its_height_wherever_its_legend_is() {
    for position in ["top", "left", "right"] {
        for height in [190.0, 360.0] {
            let yaml = spec("bar", height).replace("  style:\n", &format!("  style:\n    legend: {{position: {position}}}\n"));
            let drawn = draw(&yaml, 453.0);
            let plot = axis_length(&drawn, true);
            assert!(plot >= height / 2.0 - 1e-6, "{position} {height}px: plot {plot}");
            assert!(legend_symbols(&drawn) > 0, "{position} {height}px: no legend");
        }
    }
}

/// Names that turn inside the padding below the axis keep it while a legend row
/// is still drawn: the last row goes before they drop under four letters.
#[test]
fn a_legend_row_is_never_kept_at_the_cost_of_four_letters_of_a_name() {
    for kind in ["bar", "line", "area", "combo"] {
        for height in [110.0, 130.0, 150.0, 170.0, 190.0] {
            for width in [293.0, 320.0, 453.0] {
                let drawn = draw(&spec(kind, height), width);
                if legend_symbols(&drawn) == 0 {
                    continue;
                }
                let mut all = Vec::new();
                walk(&drawn, &mut all);
                for element in &all {
                    let ChartElement::Text { content, class, transform, .. } = element else { continue };
                    if transform.is_some() && class.contains("axis-label") && content.ends_with('\u{2026}') {
                        assert!(content.chars().count() > 4, "{kind} {height}px at {width}: {content}");
                    }
                }
            }
        }
    }
}

/// Level names need no room to turn in, so the padding below them goes to the
/// last legend row before the row goes.
#[test]
fn level_names_give_the_legend_the_padding_below_them() {
    let rows: String = ["A", "B"]
        .iter()
        .flat_map(|name| ["x", "y"].map(|series| format!("    - {{name: \"{name}\", s: \"{series}\", a: 5}}\n")))
        .collect();
    for kind in ["bar", "line", "area"] {
        let yaml = format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: {kind}\n  columns: name\n  rows: a\n  marks:\n    color: s\n  axes:\n    x:\n      label: \"Customer segment\"\n  style:\n    height: 160\n");
        let drawn = draw(&yaml, 453.0);
        assert!(legend_symbols(&drawn) > 0, "{kind}: no legend");
        assert!(axis_length(&drawn, true) >= 80.0 - 1e-6, "{kind}: plot {}", axis_length(&drawn, true));
    }
}

/// Where the room is exactly what four letters need, four letters are drawn.
#[test]
fn a_combined_chart_gives_its_names_four_whole_letters() {
    let drawn = draw(&spec("combo", 120.0), 453.0);
    let mut all = Vec::new();
    walk(&drawn, &mut all);
    let names: Vec<&String> = all.iter()
        .filter_map(|e| match e {
            ChartElement::Text { content, class, transform, .. } if transform.is_some() && class.contains("axis-label") => Some(content),
            _ => None,
        })
        .collect();
    assert!(!names.is_empty() && names.iter().all(|name| name.chars().count() > 4), "{names:?}");
}

/// Where the upright axis line starts, counting the groups that move it.
fn plot_top(element: &ChartElement, moved: f64) -> Option<f64> {
    match element {
        ChartElement::Line { x1, x2, y1, y2, class, .. } if class == "axis-line" && x1 == x2 => Some(moved + y1.min(*y2)),
        ChartElement::Svg { children, .. } => children.iter().filter_map(|c| plot_top(c, moved)).reduce(f64::min),
        ChartElement::Group { children, transform, .. } => {
            let down = match transform {
                Some(chartml_core::element::Transform::Translate(_, y)) => *y,
                _ => 0.0,
            };
            children.iter().filter_map(|c| plot_top(c, moved + down)).reduce(f64::min)
        }
        _ => None,
    }
}

/// Data labels sit above the marks, in the top padding, so a crowded chart
/// with them keeps it: the label of the highest value stays inside the chart.
#[test]
fn a_crowded_chart_keeps_its_top_data_label_inside() {
    // One series with long names is crowded by its names alone; colour series
    // of bars and lines draw no data labels.
    let one_series = |kind: &str| {
        let rows: String = CATEGORIES.iter().map(|name| format!("    - {{name: \"{name}\", a: 40}}\n")).collect();
        format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: {kind}\n  columns: name\n  rows: {{field: a, dataLabels: {{show: true}}}}\n  style:\n    height: 190\n")
    };
    for kind in ["bar", "line", "combo"] {
        let yaml = match kind {
            "combo" => spec(kind, 260.0)
                .replace("mark: bar}", "mark: bar, dataLabels: {show: true}}")
                .replace("mark: line}", "mark: line, dataLabels: {show: true}}"),
            kind => one_series(kind),
        };
        let drawn = draw(&yaml, 453.0);
        let top = plot_top(&drawn, 0.0).expect("the plot has an upright axis");
        assert!(top >= 20.0 - 1e-6, "{kind}: the plot starts at {top}");
    }
}

/// The numbers under a horizontal bar chart's value axis, left to right, each
/// with where it is centred.
fn value_labels(element: &ChartElement) -> Vec<(f64, String)> {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter_map(|e| match e {
            ChartElement::Text { x, content, class, .. } if class.contains("tick-value") => Some((*x, content.clone())),
            _ => None,
        })
        .collect()
}

fn value_ticks(element: &ChartElement) -> usize {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter().filter(|e| matches!(e, ChartElement::Line { x1, x2, class, .. } if class == "tick" && x1 == x2)).count()
}

fn horizontal(values: [i64; 3], format: Option<&str>) -> String {
    // Long enough to take half the width, as far as names may.
    let rows: String = ["North American enterprise accounts", "Southern European resellers", "Western education customers"]
        .iter()
        .zip(values)
        .map(|(name, value)| format!("    - {{name: {name}, a: {value}}}\n"))
        .collect();
    let axes = format.map_or_else(String::new, |f| format!("  axes:\n    left:\n      format: \"{f}\"\n"));
    format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: bar\n  orientation: horizontal\n  columns: name\n  rows: a\n{axes}  style:\n    height: 300\n")
}

fn assert_apart(labels: &[(f64, String)], case: &str) {
    let metrics = TextMetrics::from_theme_tick_value(&Theme::default());
    for pair in labels.windows(2) {
        let room = pair[1].0 - pair[0].0;
        let needed = (measure_text(&pair[0].1, &metrics) + measure_text(&pair[1].1, &metrics)) / 2.0;
        assert!(room > needed, "{case}: {} and {} are {room} apart and need {needed}", pair[0].1, pair[1].1);
    }
}

#[test]
fn the_numbers_under_horizontal_bars_never_touch() {
    let millions = [1_500_000, 900_000, 400_000];
    let both_signs = [1_500_000, -1_200_000, 400_000];
    let cases = [
        ("340px", millions, None, 340.0),
        ("a very narrow tile", millions, None, 160.0),
        ("a negative range", both_signs, None, 340.0),
        ("a formatted axis", millions, Some("$,.2f"), 220.0),
    ];
    for (case, values, format, width) in cases {
        let narrow = draw(&horizontal(values, format), width);
        let wide = value_labels(&draw(&horizontal(values, format), 1200.0));
        let labels = value_labels(&narrow);
        assert_apart(&labels, case);
        assert_eq!(value_ticks(&narrow), labels.len(), "{case}: a tick mark without its number");
        assert_eq!(labels.first().map(|l| &l.1), wide.first().map(|l| &l.1), "{case}: the first tick");
        assert!(labels.len() < wide.len(), "{case}: {labels:?}");
    }
}
