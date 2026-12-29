//! Rotated x labels run down and to the left of their tick, so the first ticks
//! have the least room. The left margin holds them whole.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::{ChartElement, Transform};
use chartml_core::layout::labels::{measure_text, TextMetrics};
use chartml_core::theme::Theme;
use chartml_core::ChartML;

/// Spec for one of the four renderers that rotate labels.
fn spec(kind: &str, labels: &[String], height: f64) -> String {
    let rows: String = labels
        .iter()
        .enumerate()
        .map(|(i, label)| format!("    - {{name: \"{label}\", a: {}, b: {}}}\n", 100 + i, 50 + i))
        .collect();
    let visualize = match kind {
        "combo" => "  type: bar\n  columns: name\n  rows:\n    - {field: a, mark: bar}\n    - {field: b, mark: line}\n".to_string(),
        kind => format!("  type: {kind}\n  columns: name\n  rows: a\n"),
    };
    format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n{visualize}  style:\n    height: {height}\n")
}

const KINDS: [&str; 4] = ["bar", "line", "area", "combo"];

fn draw(yaml: &str, width: f64) -> ChartElement {
    let mut chartml = ChartML::new();
    for kind in ["bar", "line", "area"] {
        chartml.register_renderer(kind, CartesianRenderer::new());
    }
    chartml.render_from_yaml_with_size(yaml, Some(width), None).expect("the spec renders")
}

/// The text of every rotated label, in order.
fn rotated(element: &ChartElement, into: &mut Vec<String>) {
    match element {
        ChartElement::Text { content, transform: Some(Transform::Rotate(..)), class, .. }
            if class.contains("tick-label") =>
        {
            into.push(content.clone())
        }
        ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } => {
            children.iter().for_each(|child| rotated(child, into))
        }
        _ => {}
    }
}

fn labels_of(element: &ChartElement) -> Vec<String> {
    let mut labels = Vec::new();
    rotated(element, &mut labels);
    labels
}

fn names(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("Product line item {i:02}")).collect()
}

#[test]
fn the_leftmost_rotated_labels_are_whole() {
    let names = names(12);
    for kind in KINDS {
        for width in [400.0, 1190.0] {
            let drawn = labels_of(&draw(&spec(kind, &names, 400.0), width));
            assert_eq!(drawn, names, "{kind} at {width}");
        }
    }
}

/// Twelve labels are all shown until the plot is under about 280px, where every
/// second one is skipped. Widening the left margin takes this chart's plot under
/// that; the choice is made for the width before widening.
#[test]
fn a_narrower_plot_does_not_change_which_labels_show() {
    let names = names(12);
    for kind in KINDS {
        for width in [360.0, 370.0, 380.0] {
            let drawn = labels_of(&draw(&spec(kind, &names, 400.0), width));
            assert_eq!(drawn, names, "{kind} at {width}");
        }
    }
}

/// Every element of the drawing, outermost first.
fn walk<'a>(element: &'a ChartElement, into: &mut Vec<&'a ChartElement>) {
    into.push(element);
    if let ChartElement::Svg { children, .. }
    | ChartElement::Group { children, .. } = element
    {
        children.iter().for_each(|child| walk(child, into))
    }
}

/// The height of the plot, read from the upright axis line.
fn plot_height(element: &ChartElement) -> f64 {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .find_map(|e| match e {
            ChartElement::Line { x1, x2, y1, y2, class, .. } if class == "axis-line" && x1 == x2 => {
                Some((y2 - y1).abs())
            }
            _ => None,
        })
        .expect("a y axis")
}

/// How far down the lowest rotated label reaches, and where the legend starts.
fn labels_bottom_and_legend_top(element: &ChartElement) -> (f64, f64) {
    let metrics = TextMetrics::from_theme_axis_label(&Theme::default());
    let mut all = Vec::new();
    walk(element, &mut all);
    let bottom = all
        .iter()
        .filter_map(|e| match e {
            ChartElement::Text { content, y, transform: Some(Transform::Rotate(..)), .. } => {
                Some(y + measure_text(content, &metrics) * std::f64::consts::FRAC_1_SQRT_2)
            }
            _ => None,
        })
        .fold(0.0_f64, f64::max);
    let legend = all
        .iter()
        .filter_map(|e| match e {
            ChartElement::Rect { y, class, .. } if class.contains("legend-symbol") => Some(*y),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    (bottom, legend)
}

fn second_axis(labels: &[String], height: f64) -> String {
    spec("combo", labels, height).replace("{field: b, mark: line}", "{field: b, mark: line, axis: right}")
}

/// At 400px there is room for the labels whole.
#[test]
fn a_tall_combined_chart_holds_its_rotated_labels() {
    let names = names(12);
    for width in [400.0, 1190.0] {
        for yaml in [spec("combo", &names, 400.0), second_axis(&names, 400.0)] {
            let drawn = draw(&yaml, width);
            assert_eq!(labels_of(&drawn), names, "at {width}");
            let (bottom, legend) = labels_bottom_and_legend_top(&drawn);
            assert!(bottom < legend, "labels reach {bottom}, legend starts at {legend}");
        }
    }
}

/// At 150px the chart is crowded: its labels are cut, to no fewer than four
/// letters, so that the marks keep their height and the legend its row.
#[test]
fn a_short_combined_chart_keeps_three_quarters_of_its_plot() {
    let names = names(12);
    // Short labels stay level and take no extra room.
    let level: Vec<String> = ["A", "B", "C", "D"].map(String::from).to_vec();
    for width in [400.0, 1190.0] {
        for (yaml, without) in [
            (spec("combo", &names, 150.0), spec("combo", &level, 150.0)),
            (second_axis(&names, 150.0), second_axis(&level, 150.0)),
        ] {
            let drawn = draw(&yaml, width);
            let (plot, whole) = (plot_height(&drawn), plot_height(&draw(&without, width)));
            assert!(plot >= whole * 0.75 - 1e-6, "plot {plot} of {whole} at {width}");
            let shortest = labels_of(&drawn).iter().map(|l| l.chars().count()).min().unwrap_or(0);
            assert!(shortest >= "Prod…".chars().count(), "labels of {shortest} at {width}");
            let (bottom, legend) = labels_bottom_and_legend_top(&drawn);
            assert!(bottom < legend, "labels reach {bottom}, legend starts at {legend}");
        }
    }
}

/// Labels that turn but already fit under the axis take no room from the plot.
#[test]
fn a_combined_chart_whose_labels_fit_keeps_its_plot() {
    let short: Vec<String> = (0..12).map(|i| format!("Rg {i:02}")).collect();
    let level: Vec<String> = ["A", "B", "C", "D"].map(String::from).to_vec();
    for (yaml, without) in [
        (spec("combo", &short, 400.0), spec("combo", &level, 400.0)),
        (second_axis(&short, 400.0), second_axis(&level, 400.0)),
    ] {
        let drawn = draw(&yaml, 400.0);
        assert_eq!(labels_of(&drawn), short, "the labels turn and are whole");
        let (plot, whole) = (plot_height(&drawn), plot_height(&draw(&without, 400.0)));
        assert!((plot - whole).abs() < 1e-6, "plot {plot} of {whole}");
    }
}
