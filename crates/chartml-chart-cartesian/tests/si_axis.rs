//! A value axis whose format writes its own SI prefix gets one suffix, not two.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::ChartElement;
use chartml_core::format::NumberFormatter;
use chartml_core::ChartML;

fn value_labels(element: &ChartElement, into: &mut Vec<String>) {
    match element {
        ChartElement::Text { content, class, .. } if class.contains("tick-value") => into.push(content.clone()),
        ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } => {
            children.iter().for_each(|child| value_labels(child, into))
        }
        _ => {}
    }
}

#[test]
fn an_si_format_writes_one_suffix_on_either_value_axis() {
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CartesianRenderer::new());
    let cases = [
        ([500_000_u64, 1_000_000, 1_500_000], ["500K", "1M", "1.5M"]),
        ([500_000_000, 1_000_000_000, 1_500_000_000], ["500M", "1B", "1.5B"]),
    ];
    for ((values, labels_wanted), orientation) in cases.iter().flat_map(|case| [(case, "vertical"), (case, "horizontal")]) {
        let [north, south, west] = values;
        let yaml = format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n    - {{name: North, a: {north}}}\n    - {{name: South, a: {south}}}\n    - {{name: West, a: {west}}}\nvisualize:\n  type: bar\n  orientation: {orientation}\n  columns: name\n  rows: a\n  axes:\n    left:\n      format: \".3~s\"\n  style:\n    height: 300\n");
        let drawn = chartml.render_from_yaml_with_size(&yaml, Some(1200.0), None).expect("the spec renders");
        let mut labels = Vec::new();
        value_labels(&drawn, &mut labels);
        for wanted in labels_wanted {
            assert!(labels.iter().any(|label| label == wanted), "{orientation}: no {wanted} in {labels:?}");
        }
    }
}

/// A value that rounds up to the next unit is written in that unit.
#[test]
fn an_si_format_chooses_the_prefix_after_rounding() {
    assert_eq!(NumberFormatter::new(".3~s").format(999_999.0), "1M");
    assert_eq!(NumberFormatter::new(".3s").format(999_999.0), "1.00M");
    assert_eq!(NumberFormatter::new(".3~s").format(999_400.0), "999k");
    assert_eq!(NumberFormatter::new(".3~s").format(1_500_000_000.0), "1.5G");
}
