//! Every bar starts at zero: positive ones go up or right, negative ones down
//! or left, and only the end away from zero is rounded.

use chartml_chart_cartesian::CartesianRenderer;
use chartml_core::element::{ChartElement, TextAnchor};
use chartml_core::layout::labels::approximate_text_width;
use chartml_core::theme::{BarCornerRadius, Theme};
use chartml_core::ChartML;

#[derive(Debug)]
struct Bar {
    value: f64,
    category: String,
    /// Start and end along the value axis, in drawing coordinates.
    from: f64,
    to: f64,
    /// Whether the corners at the low and the high coordinate are rounded.
    rounded: (bool, bool),
}

struct Drawn {
    bars: Vec<Bar>,
    ticks: Vec<f64>,
    labels: Vec<(String, f64, TextAnchor)>,
}

fn extent(d: &str) -> Vec<(f64, f64)> {
    let tokens: Vec<&str> = d.split_whitespace().collect();
    let point = |token: &str| token.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    let mut points = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match *token {
            "M" | "L" => points.extend(tokens.get(i + 1).and_then(|t| point(t))),
            // `A rx,ry rotation large sweep x,y`
            "A" => points.extend(tokens.get(i + 5).and_then(|t| point(t))),
            _ => {}
        }
    }
    points
}

fn collect(element: &ChartElement, horizontal: bool, drawn: &mut Drawn) {
    let mut bar = |value: &str, category: &str, class: &str, xs: (f64, f64), ys: (f64, f64), rounded| {
        if class.contains("bar-rect") {
            let (from, to) = if horizontal { xs } else { ys };
            drawn.bars.push(Bar { value: value.replace(',', "").parse().expect("a number"), category: category.to_string(), from, to, rounded });
        }
    };
    match element {
        ChartElement::Rect { x, y, width, height, rx, class, data: Some(data), .. } => {
            bar(&data.value, &data.label, class, (*x, x + width), (*y, y + height), (rx.is_some(), rx.is_some()));
        }
        ChartElement::Path { d, class, data: Some(data), .. } if class.contains("bar-rect") => {
            let points = extent(d);
            let low = |v: Vec<f64>| v.iter().copied().fold(f64::INFINITY, f64::min);
            let high = |v: Vec<f64>| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let xs: Vec<f64> = points.iter().map(|p| p.0).collect();
            let ys: Vec<f64> = points.iter().map(|p| p.1).collect();
            let (x0, x1, y0, y1) = (low(xs.clone()), high(xs), low(ys.clone()), high(ys));
            let square = |x: f64, y: f64| points.iter().any(|p| (p.0 - x).abs() < 1e-6 && (p.1 - y).abs() < 1e-6);
            let rounded = if horizontal { (!square(x0, y0), !square(x1, y0)) } else { (!square(x0, y0), !square(x0, y1)) };
            bar(&data.value, &data.label, class, (x0, x1), (y0, y1), rounded);
        }
        ChartElement::Text { content, class, x, anchor, .. } => {
            if class.contains("tick-value") {
                drawn.ticks.extend(content.replace(',', "").parse::<f64>().ok());
            } else if class.contains("data-label") {
                drawn.labels.push((content.clone(), *x, anchor.clone()));
            }
        }
        ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } | ChartElement::Div { children, .. } => {
            children.iter().for_each(|child| collect(child, horizontal, drawn))
        }
        _ => {}
    }
}

fn draw(orientation: &str, visualize: &str, rows: &str) -> Drawn {
    let mut chartml = ChartML::new();
    chartml.register_renderer("bar", CartesianRenderer::new());
    let mut theme = Theme::default();
    theme.bar_corner_radius = BarCornerRadius::Top(2.0);
    chartml.set_theme(theme);
    let yaml = format!("type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n{rows}visualize:\n  type: bar\n  orientation: {orientation}\n  columns: name\n{visualize}  style:\n    height: 400\n");
    let element = chartml.render_from_yaml_with_size(&yaml, Some(800.0), None).expect("the spec renders");
    let mut drawn = Drawn { bars: Vec::new(), ticks: Vec::new(), labels: Vec::new() };
    collect(&element, orientation == "horizontal", &mut drawn);
    drawn
}

fn rows(values: &[(&str, &str, i32)]) -> String {
    values.iter().map(|(name, series, a)| format!("    - {{name: {name}, s: {series}, a: {a}}}\n")).collect()
}

/// Checks each category's bars run outwards from one shared zero, to scale,
/// inside the axis, and rounded at their far end. Bars side by side each
/// start at zero; stacked ones start where the one before them ends.
fn assert_from_zero(drawn: &Drawn, orientation: &str, stacked: bool, what: &str) {
    let what = format!("{what}, {orientation}: {:?}", drawn.bars);
    // Towards larger values the coordinate grows across and shrinks down.
    let forward = if orientation == "horizontal" { 1.0 } else { -1.0 };
    let near_far = |bar: &Bar| {
        let outwards = forward * bar.value.signum();
        if outwards > 0.0 { (bar.from, bar.to, (bar.rounded.0, bar.rounded.1)) } else { (bar.to, bar.from, (bar.rounded.1, bar.rounded.0)) }
    };
    let first = drawn.bars.first().expect("bars");
    let zero = near_far(first).0;
    let scale = (first.to - first.from) / first.value.abs();
    let mut categories: Vec<&str> = drawn.bars.iter().map(|b| b.category.as_str()).collect();
    categories.dedup();
    for category in categories {
        for sign in [1.0, -1.0] {
            let side: Vec<&Bar> = drawn.bars.iter().filter(|b| b.category == category && b.value * sign > 0.0).collect();
            let mut start = zero;
            for (i, bar) in side.iter().enumerate() {
                let (near, far, (near_rounded, far_rounded)) = near_far(bar);
                let want = if stacked { start } else { zero };
                assert!((near - want).abs() < 1e-6, "{category} {} starts at {near}, not {want}. {what}", bar.value);
                let length = bar.value.abs() * scale;
                assert!(((far - near).abs() - length).abs() < 1e-6, "{category} {} is not to scale. {what}", bar.value);
                start = far;
                let outermost = !stacked || i + 1 == side.len();
                assert_eq!(far_rounded, outermost, "{category} {} far end. {what}", bar.value);
                // A stack on one side only also rounds where it meets zero.
                let one_sided = drawn.bars.iter().filter(|b| b.category == category).all(|b| b.value * sign > 0.0);
                let want_near = stacked && one_sided && side.len() > 1 && i == 0;
                assert_eq!(near_rounded, want_near, "{category} {} end nearest zero. {what}", bar.value);
            }
            let reach: f64 = side.iter().map(|b| b.value).map(f64::abs).fold(0.0, |sum, v| if stacked { sum + v } else { sum.max(v) });
            let end = drawn.ticks.iter().map(|t| t * sign).fold(0.0_f64, f64::max);
            assert!(reach <= end + 1e-6, "{category} reaches {} past the axis {:?}. {what}", reach * sign, drawn.ticks);
        }
    }
}

/// Named sets of `(category, series, value)` rows.
type Cases = &'static [(&'static str, &'static [(&'static str, &'static str, i32)])];

const PLAIN: Cases = &[
    ("mixed", &[("N", "x", 80), ("S", "x", -40), ("W", "x", 20)]),
    ("all negative", &[("N", "x", -80), ("S", "x", -40), ("W", "x", -20)]),
    ("all positive", &[("N", "x", 80), ("S", "x", 40), ("W", "x", 20)]),
];
const SERIES: Cases = &[
    ("mixed", &[("N", "x", 80), ("N", "y", -60), ("N", "z", 30), ("S", "x", -40), ("S", "y", -30), ("S", "z", 20)]),
    ("all negative", &[("N", "x", -80), ("N", "y", -60), ("N", "z", -30), ("S", "x", -40), ("S", "y", -30), ("S", "z", -20)]),
    ("all positive", &[("N", "x", 80), ("N", "y", 60), ("N", "z", 30), ("S", "x", 40), ("S", "y", 30), ("S", "z", 20)]),
    // Pairs with no row: the first, the middle or the last series is absent.
    ("both signs with gaps", &[("N", "x", 80), ("N", "y", -60), ("S", "y", -30), ("S", "z", 20), ("E", "x", 40), ("E", "z", 10), ("W", "y", -50)]),
];

fn check(visualize: &str, data: Cases, stacked: bool, orientations: &[&str]) {
    for (what, values) in data {
        for orientation in orientations {
            let drawn = draw(orientation, visualize, &rows(values));
            let bar_fields = visualize.matches("mark: bar").count().max(1);
            assert_eq!(drawn.bars.len(), values.len() * bar_fields, "{what}, {orientation}: a bar to every row");
            assert_from_zero(&drawn, orientation, stacked, what);
        }
    }
}

#[test]
fn plain_bars_start_at_zero() {
    check("  rows: a\n", PLAIN, false, &["vertical", "horizontal"]);
}

#[test]
fn grouped_bars_start_at_zero() {
    check("  rows: a\n  mode: grouped\n  marks:\n    color: s\n", SERIES, false, &["vertical", "horizontal"]);
}

#[test]
fn stacked_bars_stack_away_from_zero() {
    check("  rows: a\n  mode: stacked\n  marks:\n    color: s\n", SERIES, true, &["vertical", "horizontal"]);
}

#[test]
fn combined_chart_bars_start_at_zero() {
    let combined = "  rows:\n    - {field: a, mark: bar}\n    - {field: a, mark: line}\n";
    check(combined, PLAIN, false, &["vertical"]);
}

#[test]
fn stacked_combined_chart_bars_stack_away_from_zero() {
    let combined = "  rows:\n    - {field: a, mark: bar}\n  mode: stacked\n  marks:\n    color: s\n";
    check(combined, SERIES, true, &["vertical"]);
}

#[test]
fn a_negative_horizontal_bar_label_stays_off_the_names() {
    for (what, values) in PLAIN {
        let drawn = draw("horizontal", "  rows: {field: a, dataLabels: {show: true}}\n", &rows(values));
        assert_eq!(drawn.labels.len(), drawn.bars.len(), "{what}");
        for ((text, x, anchor), bar) in drawn.labels.iter().zip(&drawn.bars) {
            let width = approximate_text_width(text);
            if bar.value > 0.0 {
                assert!(*x > bar.to && *anchor == TextAnchor::Start, "{what}: {text} at {x}, bar {bar:?}");
            } else if *anchor == TextAnchor::End {
                // Past the bar's end, with room before the names at zero.
                assert!(*x < bar.from && x - width >= 0.0, "{what}: {text} at {x}, bar {bar:?}");
            } else {
                // No room there: just across zero, in the bar's empty row.
                assert!(*x > bar.to, "{what}: {text} at {x}, bar {bar:?}");
            }
        }
    }
}

#[test]
fn a_negative_horizontal_bar_label_follows_its_position() {
    // The axis reaches -60, so there is room past the end of the -47 bar.
    let values = rows(&[("N", "x", 80), ("S", "x", -47), ("W", "x", 0)]);
    for position in ["top", "center", "bottom"] {
        let visualize = format!("  rows: {{field: a, dataLabels: {{show: true, position: {position}}}}}\n");
        let drawn = draw("horizontal", &visualize, &values);
        let (bar, zero) = (&drawn.bars[1], drawn.bars[0].from);
        let (text, x, anchor) = &drawn.labels[1];
        assert!((bar.to - zero).abs() < 1e-6, "{bar:?} does not end at zero, {zero}");
        match position {
            "top" => assert!(*anchor == TextAnchor::End && *x < bar.from && x - approximate_text_width(text) >= 0.0, "{x}, {bar:?}"),
            "center" => assert!(*anchor == TextAnchor::Middle && (x - (bar.from + bar.to) / 2.0).abs() < 1e-6, "{x}, {bar:?}"),
            _ => assert!(*anchor == TextAnchor::End && *x < zero && *x > bar.from, "{x}, {bar:?}"),
        }
    }
    let drawn = draw("horizontal", "  rows: {field: a, dataLabels: {show: true}}\n", &values);
    let (_, x, anchor) = &drawn.labels[2];
    assert!(*anchor == TextAnchor::Start && *x > drawn.bars[0].from, "the zero label is at {x}");
}

#[test]
fn horizontal_bars_stay_on_an_axis_that_ends_below_zero() {
    let values = rows(&[("N", "x", -20), ("S", "x", -50)]);
    let drawn = draw("horizontal", "  rows: a\n  axes:\n    left:\n      max: -10\n", &values);
    let [shallow, deep] = &drawn.bars[..] else { panic!("two bars: {:?}", drawn.bars) };
    // The axis runs from -50 to -10: both bars end at its end.
    assert!((shallow.to - deep.to).abs() < 1e-6 && deep.from.abs() < 1e-6, "{:?}", drawn.bars);
    assert!(((shallow.to - shallow.from) / (deep.to - deep.from) - 0.25).abs() < 1e-6, "{:?}", drawn.bars);
}

#[test]
fn a_line_does_not_deepen_a_stacked_combined_axis() {
    let yaml = "  rows:\n    - {field: a, mark: bar}\n    - {field: b, mark: line}\n  mode: stacked\n  marks:\n    color: s\n";
    let data = "    - {name: N, s: x, a: 40, b: -10}\n    - {name: N, s: y, a: 30, b: -10}\n    - {name: N, s: z, a: 20, b: -10}\n";
    let drawn = draw("vertical", yaml, data);
    let lowest = drawn.ticks.iter().copied().fold(0.0_f64, f64::min);
    assert!(lowest > -30.0, "the axis reaches {lowest}: {:?}", drawn.ticks);
}
