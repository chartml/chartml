//! Rotated x labels run down and to the left of their tick, so the first ticks
//! have the least room. The left margin holds them whole.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::{ChartElement, Transform};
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

/// Whether no label is cut shorter for being near the left edge. A combined
/// chart reserves no room below the axis for long labels, so it cuts them all
/// alike; the other kinds draw each one whole.
fn none_cut_by_the_left_edge(kind: &str, drawn: &[String], names: &[String]) -> bool {
    match kind {
        "combo" => {
            drawn.len() == names.len()
                && drawn.iter().all(|label| label.chars().count() == drawn[drawn.len() - 1].chars().count())
        }
        _ => drawn == names,
    }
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
            assert!(none_cut_by_the_left_edge(kind, &drawn, &names), "{kind} at {width}: {drawn:?}");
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
            assert!(none_cut_by_the_left_edge(kind, &drawn, &names), "{kind} at {width}: {drawn:?}");
        }
    }
}
