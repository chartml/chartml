//! Horizontal bars carry their category names at the left: the names take at
//! most half the width and are cut with an ellipsis, the full name on hover.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::ChartElement;
use chartml_core::ChartML;

fn draw(names: &[String], width: f64) -> ChartElement {
    let rows: String = names
        .iter()
        .enumerate()
        .map(|(i, name)| format!("    - {{name: \"{name}\", a: {}}}\n", 100 + i))
        .collect();
    let yaml = format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: bar\n  orientation: horizontal\n  columns: name\n  rows: a\n  style:\n    height: 190\n");
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CartesianRenderer::new());
    chartml.render_from_yaml_with_size(&yaml, Some(width), None).expect("the spec renders")
}

fn walk<'a>(element: &'a ChartElement, into: &mut Vec<&'a ChartElement>) {
    into.push(element);
    if let ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } = element {
        children.iter().for_each(|child| walk(child, into))
    }
}

/// The level axis line's length: the width left for the bars.
fn plot_width(element: &ChartElement) -> f64 {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter_map(|e| match e {
            ChartElement::Line { x1, x2, y1, y2, class, .. } if class == "axis-line" && y1 == y2 => Some((x2 - x1).abs()),
            _ => None,
        })
        .fold(0.0_f64, f64::max)
}

/// The category names as drawn.
fn shown_names(element: &ChartElement) -> Vec<String> {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter_map(|e| match e {
            ChartElement::Text { content, class, .. } if class.contains("axis-label") => Some(content.clone()),
            _ => None,
        })
        .collect()
}

/// The full names offered on hover.
fn hover_names(element: &ChartElement) -> Vec<String> {
    let mut all = Vec::new();
    walk(element, &mut all);
    all.iter()
        .filter_map(|e| match e {
            ChartElement::Title { content } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn long_names_leave_half_the_width_and_are_cut_with_an_ellipsis() {
    let names: Vec<String> = (0..6).map(|i| format!("Government and public sector contracts {i}")).collect();
    for width in [293.0, 453.0] {
        let drawn = draw(&names, width);
        assert!(plot_width(&drawn) >= width / 2.0 - 30.0 - 1e-6, "at {width}: plot {} wide", plot_width(&drawn));
        let shown = shown_names(&drawn);
        assert_eq!(shown.len(), names.len(), "at {width}: {shown:?}");
        assert!(shown.iter().all(|name| name.ends_with('\u{2026}')), "at {width}: {shown:?}");
        assert_eq!(hover_names(&drawn), names, "at {width}");
    }
}

#[test]
fn names_that_fit_are_drawn_in_full() {
    let names: Vec<String> = ["North", "South", "East", "West"].map(String::from).to_vec();
    for width in [293.0, 453.0, 934.0] {
        let drawn = draw(&names, width);
        assert_eq!(shown_names(&drawn), names, "at {width}");
        assert!(hover_names(&drawn).is_empty(), "at {width}");
    }
}
