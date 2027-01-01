//! A pie keeps at least half its chart's height, whatever its legend holds.

use chartml_chart_pie::PieRenderer;
use chartml_core::element::ChartElement;
use chartml_core::ChartML;

const NAMES: [&str; 7] = [
    "Organic search", "Paid search ads", "Partner referrals", "Email campaigns",
    "Social media posts", "Direct traffic", "Affiliate network",
];

fn draw(height: f64, width: f64) -> ChartElement {
    let rows: String = NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| format!("    - {{name: \"{name}\", a: {}}}\n", 10 + i))
        .collect();
    let yaml = format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: pie\n  columns: name\n  rows: a\n  style:\n    height: {height}\n");
    let mut chartml = ChartML::new();
    chartml.register_renderer("pie", PieRenderer::new());
    chartml.render_from_yaml_with_size(&yaml, Some(width), None).expect("the spec renders")
}

/// The pie's radius, read from the first arc command of its first slice.
fn radius(element: &ChartElement) -> Option<f64> {
    match element {
        ChartElement::Path { d, class, .. } if class == "chartml-pie-slice" => d
            .split('A')
            .nth(1)?
            .split([' ', ','])
            .find(|part| !part.is_empty())?
            .parse()
            .ok(),
        ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } => {
            children.iter().find_map(radius)
        }
        _ => None,
    }
}

#[test]
fn a_crowded_pie_keeps_half_its_height() {
    let mut short = Vec::new();
    for height in [120.0, 190.0, 260.0, 400.0] {
        for width in [293.0, 453.0, 934.0] {
            let across = 2.0 * radius(&draw(height, width)).expect("a slice");
            if across < height / 2.0 - 1e-3 {
                short.push(format!("{height}px at {width}: pie {across} across"));
            }
        }
    }
    assert!(short.is_empty(), "{}", short.join("\n"));
}
