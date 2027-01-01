//! Where each category's row is, found in one pass over the rows, so a
//! renderer does not read them all again for every point it plots.

use std::collections::HashMap;

use chartml_core::data::DataTable;

/// The first row of each category: the row a category is plotted from.
pub(crate) fn first_rows(data: &DataTable, category_field: &str) -> HashMap<String, usize> {
    let mut rows = HashMap::new();
    for i in 0..data.num_rows() {
        if let Some(category) = data.get_string(i, category_field) {
            rows.entry(category).or_insert(i);
        }
    }
    rows
}

/// A series' rows by [`first_rows`], in the order of the categories' places
/// in `positions`, so a series is plotted without walking every category.
pub(crate) fn in_category_order<'a>(
    rows: &'a HashMap<String, usize>,
    positions: &HashMap<&str, usize>,
) -> Vec<(&'a str, usize)> {
    let mut placed: Vec<_> = rows
        .iter()
        .filter_map(|(category, &row)| {
            let &position = positions.get(category.as_str())?;
            Some((position, category.as_str(), row))
        })
        .collect();
    placed.sort_unstable_by_key(|&(position, _, _)| position);
    placed
        .into_iter()
        .map(|(_, category, row)| (category, row))
        .collect()
}

/// The first value of each category: what a category adds to a stack. A row
/// without a value is passed over.
pub(crate) fn first_values(
    data: &DataTable,
    category_field: &str,
    value_field: &str,
) -> HashMap<String, f64> {
    let mut values = HashMap::new();
    for i in 0..data.num_rows() {
        if let (Some(category), Some(value)) = (
            data.get_string(i, category_field),
            data.get_f64(i, value_field),
        ) {
            values.entry(category).or_insert(value);
        }
    }
    values
}

/// The first row of each category within each series, by series and then by
/// category.
pub(crate) fn first_series_rows(
    data: &DataTable,
    category_field: &str,
    series_field: &str,
) -> HashMap<String, HashMap<String, usize>> {
    let mut rows: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for i in 0..data.num_rows() {
        if let (Some(category), Some(series)) = (
            data.get_string(i, category_field),
            data.get_string(i, series_field),
        ) {
            rows.entry(series).or_default().entry(category).or_insert(i);
        }
    }
    rows
}

/// The first value of each pair of series and category that has a row, by
/// series and then by category: zero where its rows have no value.
pub(crate) fn first_series_values(
    data: &DataTable,
    category_field: &str,
    series_field: &str,
    value_field: &str,
) -> HashMap<String, HashMap<String, f64>> {
    let mut values: HashMap<String, HashMap<String, Option<f64>>> = HashMap::new();
    for i in 0..data.num_rows() {
        if let (Some(category), Some(series)) = (
            data.get_string(i, category_field),
            data.get_string(i, series_field),
        ) {
            let first = values
                .entry(series)
                .or_default()
                .entry(category)
                .or_default();
            *first = first.or_else(|| data.get_f64(i, value_field));
        }
    }
    values
        .into_iter()
        .map(|(series, categories)| {
            let categories = categories
                .into_iter()
                .map(|(category, value)| (category, value.unwrap_or(0.0)))
                .collect();
            (series, categories)
        })
        .collect()
}

/// What each category's stack is built from: the series that have a row there,
/// as `(series position, value)` in series order. A series without a row adds
/// nothing and is not drawn.
pub(crate) fn stacks<T>(
    categories: &[String],
    series_names: &[String],
    by_series: &HashMap<String, HashMap<String, T>>,
    value: impl Fn(&T) -> f64,
) -> Vec<Vec<(usize, f64)>> {
    let category_positions = positions(categories);
    let mut stacks = vec![Vec::new(); categories.len()];
    for (series, name) in series_names.iter().enumerate() {
        for (category, found) in by_series.get(name).into_iter().flatten() {
            if let Some(&position) = category_positions.get(category.as_str()) {
                stacks[position].push((series, value(found)));
            }
        }
    }
    stacks
}

/// Each name's position in `names`.
pub(crate) fn positions(names: &[String]) -> HashMap<&str, usize> {
    let mut positions = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        positions.entry(name.as_str()).or_insert(i);
    }
    positions
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use chartml_core::data::{DataTable, Row};
    use chartml_core::element::ChartElement;
    use chartml_core::plugin::{ChartConfig, ChartRenderer};
    use serde_json::{Value, json};

    use crate::CartesianRenderer;

    fn render(rows: &[Value], visualize: &str) -> ChartElement {
        let rows: Vec<Row> = rows
            .iter()
            .map(|row| serde_json::from_value(row.clone()).expect("row"))
            .collect();
        let config = ChartConfig {
            visualize: serde_yaml::from_str(visualize).expect("visualize"),
            title: None,
            width: 800.0,
            height: 400.0,
            colors: vec!["#2E7D9A".to_string(), "#D4A445".to_string()],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };
        let data = DataTable::from_rows(&rows).expect("table");
        CartesianRenderer::new()
            .render(&data, &config)
            .expect("chart")
    }

    fn draw(rows: &[Value], visualize: &str) -> String {
        format!("{:?}", render(rows, visualize))
    }

    /// The lines and their dots, leaving out everything else drawn.
    fn lines(element: &ChartElement, found: &mut Vec<String>) {
        match element {
            ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } => {
                children.iter().for_each(|child| lines(child, found));
            }
            ChartElement::Path { class, .. } if class.contains("series-line") => {
                found.push(format!("{element:?}"));
            }
            ChartElement::Circle { .. } => found.push(format!("{element:?}")),
            _ => {}
        }
    }

    /// A row whose range runs 2 either side of its sales.
    fn row(month: &str, team: &str, sales: impl Into<Value>) -> Value {
        let sales = sales.into();
        let low = sales.as_i64().map(|sales| sales - 2);
        let high = sales.as_i64().map(|sales| sales + 2);
        json!({ "month": month, "team": team, "sales": sales, "goal": 20, "low": low, "high": high })
    }

    const LINES: [&str; 6] = [
        "{ type: line, columns: month, rows: sales }",
        "{ type: line, columns: month, rows: [{ field: sales }, { field: goal }] }",
        "{ type: line, columns: month, rows: sales, marks: { color: team } }",
        "{ type: area, columns: month, rows: sales }",
        "{ type: area, columns: month, rows: sales, marks: { color: team } }",
        "{ type: line, columns: month, \
            rows: [{ field: sales }, { mark: range, upper: high, lower: low }] }",
    ];

    const COMBINED_STACK: &str = "{ type: bar, mode: stacked, columns: month, \
        rows: [{ field: sales, mark: bar }], marks: { color: team } }";

    /// A series' points join in the order of the categories, not of its rows.
    #[test]
    fn a_series_is_plotted_in_category_order() {
        let rows = [
            row("Jan", "north", 10),
            row("Feb", "north", 30),
            row("Mar", "north", 20),
            row("Jan", "south", 12),
            row("Feb", "south", 28),
            row("Mar", "south", 18),
        ];
        let mut shuffled = rows.to_vec();
        shuffled.swap(3, 5);

        for visualize in [
            LINES[2],
            "{ type: area, columns: month, rows: sales, marks: { color: team } }",
        ] {
            assert_eq!(
                draw(&shuffled, visualize),
                draw(&rows, visualize),
                "{visualize}"
            );
        }
    }

    #[test]
    fn a_repeated_category_is_plotted_from_its_first_row() {
        let first = [
            row("Jan", "north", 10),
            row("Feb", "north", 30),
            row("Mar", "north", 20),
            row("Jan", "south", 12),
            row("Feb", "south", 28),
        ];
        let mut repeated = first.to_vec();
        repeated.extend([row("Jan", "north", 25), row("Feb", "south", 15)]);

        // Without a colour, every row of a month is the same series.
        for visualize in LINES.into_iter().chain([COMBINED_STACK]) {
            let (rows, again) = if visualize.contains("color") {
                (&first[..], &repeated[..])
            } else {
                (&first[..3], &repeated[..])
            };
            assert_eq!(draw(again, visualize), draw(rows, visualize), "{visualize}");
        }
    }

    /// A combined chart draws a bar for every row, and its line from the
    /// first row of each category.
    #[test]
    fn a_combined_charts_line_is_plotted_from_the_first_row() {
        let visualize = "{ type: bar, columns: month, \
            rows: [{ field: goal, mark: bar }, { field: sales, mark: line }] }";
        let first = [
            row("Jan", "north", 10),
            row("Feb", "north", 30),
            row("Mar", "north", 20),
        ];
        let mut repeated = first.to_vec();
        repeated.extend([row("Jan", "north", 25), row("Feb", "north", 15)]);
        let drawn = |rows: &[Value]| {
            let mut found = Vec::new();
            lines(&render(rows, visualize), &mut found);
            found
        };

        assert!(!drawn(&first).is_empty());
        assert_eq!(drawn(&repeated), drawn(&first));
    }

    #[test]
    fn a_stack_takes_each_categorys_first_value_that_is_one() {
        let kept = [
            row("Jan", "north", 10),
            row("Feb", "north", 30),
            row("Jan", "south", 5),
            row("Feb", "south", 5),
        ];
        let mut rows = vec![row("Jan", "north", Value::Null)];
        rows.extend(kept.iter().cloned());
        rows.push(row("Feb", "north", 1));

        for visualize in [
            "{ type: bar, mode: stacked, columns: month, rows: sales, marks: { color: team } }",
            "{ type: area, mode: stacked, columns: month, rows: sales, marks: { color: team } }",
        ] {
            assert_eq!(
                draw(&rows, visualize),
                draw(&kept, visualize),
                "{visualize}"
            );
        }
    }

    fn bars(element: &ChartElement) -> usize {
        match element {
            ChartElement::Svg { children, .. } | ChartElement::Group { children, .. } => {
                children.iter().map(bars).sum()
            }
            ChartElement::Rect { class, .. } | ChartElement::Path { class, .. } => {
                usize::from(class.split_whitespace().any(|c| c == "bar-rect"))
            }
            _ => 0,
        }
    }

    /// A stacked bar chart draws a segment for each pair of category and series
    /// that has a row, a zero one included, and none for the other pairs.
    #[test]
    fn a_stacked_bar_chart_draws_only_the_pairs_that_have_a_row() {
        let rows = [
            row("Jan", "north", 10),
            row("Feb", "south", 30),
            row("Mar", "north", 0),
            row("Mar", "south", Value::Null),
        ];
        let stacked = "{ type: bar, mode: stacked, columns: month, rows: sales, \
            marks: { color: team } }";
        let normalized = "{ type: bar, mode: normalized, columns: month, rows: sales, \
            marks: { color: team } }";
        let sideways = "{ type: bar, mode: stacked, orientation: horizontal, columns: month, \
            rows: sales, marks: { color: team } }";

        for visualize in [stacked, normalized, sideways, COMBINED_STACK] {
            assert_eq!(bars(&render(&rows, visualize)), rows.len(), "{visualize}");
        }

        let own_colour: Vec<Value> = (0..300)
            .map(|i| row(&format!("c{i}"), "north", i))
            .collect();
        let visualize = "{ type: bar, mode: stacked, columns: month, rows: sales, \
            marks: { color: month } }";
        assert_eq!(bars(&render(&own_colour, visualize)), 300);
    }

    /// Searching the rows again for every point takes minutes at this size.
    #[test]
    fn a_hundred_thousand_points_draw_in_seconds() {
        let one_series: Vec<Value> = (0..100_000)
            .map(|i| row(&format!("{i}"), "north", i % 50))
            .collect();
        let two_series: Vec<Value> = (0..100_000)
            .map(|i| {
                let team = if i % 2 == 0 { "north" } else { "south" };
                row(&format!("{}", i / 2), team, i % 50)
            })
            .collect();
        let charts = [
            (&one_series, LINES[0]),
            (&one_series, LINES[1]),
            (&two_series, LINES[2]),
            (&one_series, LINES[3]),
            (&two_series, LINES[4]),
            (&one_series, LINES[5]),
            (
                &two_series,
                "{ type: area, mode: stacked, columns: month, rows: sales, marks: { color: team } }",
            ),
            (
                &two_series,
                "{ type: bar, mode: stacked, columns: month, rows: sales, marks: { color: team } }",
            ),
            (
                &two_series,
                "{ type: bar, mode: grouped, columns: month, rows: sales, marks: { color: team } }",
            ),
            (
                &one_series,
                "{ type: bar, columns: month, rows: [{ field: sales, mark: bar }, { field: goal, mark: line }] }",
            ),
            (&two_series, COMBINED_STACK),
            // A series to every point.
            (
                &one_series,
                "{ type: line, columns: month, rows: sales, marks: { color: month } }",
            ),
            (
                &one_series,
                "{ type: area, columns: month, rows: sales, marks: { color: month } }",
            ),
        ];

        for (rows, visualize) in charts {
            let started = Instant::now();
            draw(rows, visualize);
            let took = started.elapsed();
            assert!(took < Duration::from_secs(60), "{took:?}: {visualize}");
        }
    }
}
