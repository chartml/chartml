//! A transform whose result has no rows gives a table with its columns and no
//! rows; it is not an error. A wrong column name still is.

use std::collections::BTreeMap;
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::datatypes::{DataType, Field, Schema};
use chartml_core::data::{DataTable, Row};
use chartml_core::error::ChartError;
use chartml_core::plugin::transform::{TransformContext, TransformMiddleware};
use chartml_core::spec::TransformSpec;
use chartml_core::{ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use indexmap::IndexMap;
use serde_json::{json, Value};

/// A table of `team` (text) and `value` (number) holding `rows`.
fn table(rows: &[(&str, Option<f64>)]) -> DataTable {
    if rows.is_empty() {
        let schema = Schema::new(vec![
            Field::new("team", DataType::Utf8, true),
            Field::new("value", DataType::Float64, true),
        ]);
        return DataTable::from_record_batch(RecordBatch::new_empty(Arc::new(schema)));
    }
    let rows: Vec<Row> = rows
        .iter()
        .map(|(team, value)| {
            [
                ("team".to_string(), json!(team)),
                ("value".to_string(), json!(value)),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    DataTable::from_rows(&rows).expect("build table")
}

/// A table of which nothing is known: no rows and no columns.
fn unknown() -> DataTable {
    DataTable::from_rows(&[]).expect("build table")
}

async fn run(sources: &[(&str, DataTable)], spec: Value) -> Result<DataTable, ChartError> {
    let sources: IndexMap<String, DataTable> = sources
        .iter()
        .map(|(name, table)| (name.to_string(), table.clone()))
        .collect();
    let spec: TransformSpec = serde_json::from_value(spec).expect("a transform");
    DataFusionTransform
        .transform(&sources, &spec, &TransformContext::default())
        .await
        .map(|result| result.data)
}

/// The result of `spec` has the columns `columns` and no rows.
async fn assert_no_rows(sources: &[(&str, DataTable)], spec: Value, columns: &[&str]) {
    let data = run(sources, spec.clone())
        .await
        .unwrap_or_else(|error| panic!("{spec}: {error}"));
    assert_eq!(data.num_rows(), 0, "{spec}");
    assert_eq!(data.field_names(), columns, "{spec}");
}

async fn error(sources: &[(&str, DataTable)], spec: Value) -> String {
    run(sources, spec.clone())
        .await
        .expect_err(&format!("{spec} succeeded"))
        .to_string()
}

fn sql(statement: &str) -> Value {
    json!({ "sql": statement })
}

#[tokio::test]
async fn sql_over_no_rows_keeps_its_columns() {
    assert_no_rows(
        &[("sales", table(&[]))],
        sql("SELECT team, value FROM sales"),
        &["team", "value"],
    )
    .await;
}

#[tokio::test]
async fn a_where_or_join_that_matches_nothing_has_no_rows() {
    let full = || table(&[("a", Some(1.0))]);
    assert_no_rows(
        &[("sales", full())],
        sql("SELECT team FROM sales WHERE value > 5"),
        &["team"],
    )
    .await;
    let other = table(&[("b", Some(2.0))]);
    assert_no_rows(
        &[("sales", full()), ("targets", other)],
        sql("SELECT s.team, t.value FROM sales s JOIN targets t ON s.team = t.team"),
        &["team", "value"],
    )
    .await;
}

#[tokio::test]
async fn joins_with_an_empty_side_give_what_sql_defines() {
    let rows = || table(&[("a", Some(1.0))]);
    let join = |kind: &str| {
        sql(&format!(
            "SELECT s.team, t.value AS target FROM sales s {kind} JOIN targets t \
             ON s.team = t.team"
        ))
    };
    let left = run(&[("sales", rows()), ("targets", table(&[]))], join("LEFT"))
        .await
        .expect("left join");
    assert_eq!(left.num_rows(), 1);
    assert_eq!(left.get_string(0, "team").as_deref(), Some("a"));
    assert_eq!(left.get_f64(0, "target"), None);

    for (sales, targets, kind) in [
        (table(&[]), rows(), "LEFT"),
        (rows(), table(&[]), "INNER"),
        (table(&[]), rows(), "INNER"),
        (table(&[]), table(&[]), "LEFT"),
        (table(&[]), table(&[]), "FULL"),
    ] {
        assert_no_rows(
            &[("sales", sales), ("targets", targets)],
            join(kind),
            &["team", "target"],
        )
        .await;
    }

    let right = run(&[("sales", table(&[])), ("targets", rows())], join("RIGHT"))
        .await
        .expect("right join");
    assert_eq!(right.num_rows(), 1);
    assert_eq!(right.get_f64(0, "target"), Some(1.0));

    let union = run(
        &[("sales", table(&[])), ("targets", rows())],
        sql("SELECT * FROM sales UNION ALL SELECT * FROM targets"),
    )
    .await
    .expect("union");
    assert_eq!(union.num_rows(), 1);
}

#[tokio::test]
async fn ungrouped_sql_aggregates_over_nothing_give_one_row() {
    let data = run(
        &[("sales", table(&[]))],
        sql("SELECT SUM(value) AS total, COUNT(*) AS n FROM sales"),
    )
    .await
    .expect("aggregate");
    assert_eq!(data.num_rows(), 1);
    assert_eq!(data.get_f64(0, "total"), None);
    assert_eq!(data.get_f64(0, "n"), Some(0.0));

    assert_no_rows(
        &[("sales", table(&[]))],
        sql("SELECT team, SUM(value) AS total FROM sales GROUP BY team"),
        &["team", "total"],
    )
    .await;
}

fn measures() -> Value {
    json!([{ "column": "value", "aggregation": "sum", "name": "total" }])
}

#[tokio::test]
async fn an_aggregate_step_over_no_rows_keeps_its_columns() {
    for aggregate in [
        json!({ "dimensions": ["team"], "measures": measures() }),
        json!({ "dimensions": ["team"], "measures": measures(),
                "sort": [{ "field": "total", "direction": "desc" }] }),
        json!({ "dimensions": ["team"], "measures": measures(),
                "filters": { "rules": [{ "field": "total", "operator": ">", "value": 0 }] } }),
    ] {
        assert_no_rows(
            &[("sales", table(&[]))],
            json!({ "aggregate": aggregate }),
            &["team", "total"],
        )
        .await;
    }
}

#[tokio::test]
async fn a_count_with_no_dimensions_over_no_rows_is_zero() {
    let data = run(
        &[("sales", table(&[]))],
        json!({ "aggregate": { "measures":
            [{ "column": "value", "aggregation": "count", "name": "n" }] } }),
    )
    .await
    .expect("count");
    assert_eq!(data.num_rows(), 1);
    assert_eq!(data.get_f64(0, "n"), Some(0.0));
}

#[tokio::test]
async fn an_aggregate_step_filtered_to_nothing_keeps_its_columns() {
    assert_no_rows(
        &[("sales", table(&[("a", Some(1.0))]))],
        json!({ "aggregate": { "dimensions": ["team"], "measures": measures(),
            "filters": { "rules": [{ "field": "total", "operator": ">", "value": 5 }] } } }),
        &["team", "total"],
    )
    .await;
}

fn forecast(timestamp: &str, value: &str, group_by: &[&str]) -> Value {
    json!({ "forecast": {
        "timestamp": timestamp, "value": value, "horizon": 3, "groupBy": group_by,
    } })
}

#[tokio::test]
async fn a_forecast_over_no_rows_passes_through() {
    assert_no_rows(
        &[("sales", table(&[]))],
        forecast("team", "value", &[]),
        &[
            "team",
            "value",
            "is_forecast",
            "forecast",
            "lower_bound",
            "upper_bound",
        ],
    )
    .await;
}

#[tokio::test]
async fn a_forecast_over_no_rows_still_checks_its_columns() {
    for (spec, missing) in [
        (forecast("day", "value", &[]), "day"),
        (forecast("team", "amount", &[]), "amount"),
        (forecast("team", "value", &["region"]), "region"),
    ] {
        let message = error(&[("sales", table(&[]))], spec).await;
        assert!(message.contains(missing), "{message}");
    }
}

#[tokio::test]
async fn a_forecast_over_rows_with_no_values_adds_no_points() {
    let rows = table(&[("a", None), ("b", None)]);
    let data = run(&[("sales", rows)], forecast("team", "value", &[]))
        .await
        .expect("forecast");
    assert_eq!(data.num_rows(), 2);
    for row in 0..2 {
        assert_eq!(data.get_string(row, "is_forecast").as_deref(), Some("false"));
        assert_eq!(data.get_f64(row, "forecast"), None);
    }
}

#[tokio::test]
async fn a_wrong_column_name_is_an_error_with_no_rows() {
    let sales = || table(&[]);
    for spec in [
        sql("SELECT nosuch FROM sales"),
        json!({ "aggregate": { "dimensions": ["nosuch"], "measures": measures() } }),
        json!({ "aggregate": { "dimensions": ["team"], "measures":
            [{ "column": "nosuch", "aggregation": "sum", "name": "total" }] } }),
    ] {
        let message = error(&[("sales", sales())], spec).await;
        assert!(message.contains("nosuch"), "{message}");
    }
}

#[tokio::test]
async fn a_failure_over_unknown_columns_names_the_source() {
    let message = error(
        &[("sales", table(&[("a", Some(1.0))])), ("targets", unknown())],
        sql("SELECT s.team, t.value FROM sales s JOIN targets t ON s.team = t.team"),
    )
    .await;
    assert!(message.contains("`targets`"), "{message}");
    assert!(message.contains("`columns`"), "{message}");
}

#[tokio::test]
async fn a_count_over_unknown_columns_is_zero() {
    let data = run(&[("sales", unknown())], sql("SELECT COUNT(*) AS n FROM sales"))
        .await
        .expect("count");
    assert_eq!(data.get_f64(0, "n"), Some(0.0));
}

/// The result of the aggregate step `aggregate` over a source of `team` and
/// `value` with no rows, from `chartml`'s engine: its rows by column name, or
/// its error. The engines order columns differently, which no chart shows.
async fn aggregated_by(chartml: &ChartML, aggregate: &Value) -> Result<Vec<BTreeMap<String, Option<f64>>>, String> {
    let yaml = format!(
        "type: chart\nversion: 1\ndata:\n  provider: inline\n  rows: []\n  columns: {{ team: string, value: number }}\ntransform:\n  aggregate: {aggregate}\nvisualize:\n  type: table\n"
    );
    let options = RenderOptions::default();
    let fetched = chartml.fetch(&yaml, &options).await.map_err(|e| e.to_string())?;
    let data = chartml
        .transform(fetched, &options)
        .await
        .map_err(|e| e.to_string())?
        .data;
    let names = data.field_names();
    Ok((0..data.num_rows())
        .map(|row| {
            names
                .iter()
                .map(|name| (name.clone(), data.get_f64(row, name)))
                .collect()
        })
        .collect())
}

#[tokio::test]
async fn both_engines_aggregate_no_rows_alike() {
    let built_in = ChartML::new();
    let mut datafusion = ChartML::new();
    datafusion.register_transform(DataFusionTransform);
    let measure = |aggregation: &str, name: &str| json!({ "column": "value", "aggregation": aggregation, "name": name });
    let all = json!([
        measure("count", "n"),
        measure("countDistinct", "d"),
        measure("sum", "s"),
        measure("avg", "a"),
        measure("min", "lo"),
        measure("max", "hi"),
        measure("median", "mid"),
        { "name": "mean", "expression": "s / n" },
    ]);
    let filtered = |operator: &str, field: &str| {
        json!({ "measures": all, "filters": { "rules": [{ "field": field, "operator": operator, "value": 0 }] } })
    };
    let rules = |combinator: &str, rules: Value| {
        json!({ "measures": all, "filters": { "combinator": combinator, "rules": rules } })
    };
    let zero = |name: &str| (name.to_string(), Some(0.0));
    let empty = ["s", "a", "lo", "hi", "mid", "mean"].map(|name| (name.to_string(), None));
    let one_row = vec![[zero("n"), zero("d")].into_iter().chain(empty).collect::<BTreeMap<_, _>>()];
    for (aggregate, rows) in [
        (json!({ "measures": all }), one_row.clone()),
        (json!({ "measures": all, "sort": [{ "field": "n" }], "limit": 1 }), one_row.clone()),
        (json!({ "measures": all, "limit": 0 }), vec![]),
        (filtered("=", "n"), one_row.clone()),
        (filtered(">", "n"), vec![]),
        (filtered(">", "s"), vec![]),
        (filtered("!=", "s"), vec![]),
        (json!({ "dimensions": ["team"], "measures": all }), vec![]),
        (rules("and", json!([{ "field": "n", "operator": "between", "value": [1, 5] }])), vec![]),
        (rules("and", json!([{ "field": "n", "operator": "between", "value": [0, 5] }])), one_row.clone()),
        (rules("and", json!([{ "field": "n", "operator": "notIn", "value": [0] }])), vec![]),
        (rules("and", json!([{ "field": "team", "operator": "=", "value": "a" }])), one_row.clone()),
        (
            rules("or", json!([
                { "field": "team", "operator": "=", "value": "a" },
                { "field": "n", "operator": ">", "value": 0 },
            ])),
            vec![],
        ),
    ] {
        for (engine, chartml) in [("built in", &built_in), ("DataFusion", &datafusion)] {
            let result = aggregated_by(chartml, &aggregate).await;
            assert_eq!(result.as_ref(), Ok(&rows), "{engine}: {aggregate}");
        }
    }
    // The built-in engine has no standard deviation, variance or percentile,
    // over no rows as over some.
    for aggregation in ["stddev", "variance", "percentile90"] {
        let aggregate = json!({ "measures": [measure(aggregation, "v")] });
        let empty: BTreeMap<_, _> = [("v".to_string(), None)].into_iter().collect();
        assert_eq!(aggregated_by(&datafusion, &aggregate).await, Ok(vec![empty]), "{aggregation}");
        let error = aggregated_by(&built_in, &aggregate).await.expect_err(aggregation);
        assert!(error.contains("Unknown aggregation"), "{aggregation}: {error}");
    }
    // A ratio over nothing has no value.
    let ratio = json!({ "measures": [
        measure("count", "n"),
        measure("countDistinct", "d"),
        { "name": "r", "expression": "d / n" },
    ] });
    for (engine, chartml) in [("built in", &built_in), ("DataFusion", &datafusion)] {
        let result = aggregated_by(chartml, &ratio).await;
        let row: BTreeMap<_, _> = [("n", Some(0.0)), ("d", Some(0.0)), ("r", None)]
            .map(|(name, value)| (name.to_string(), value))
            .into_iter()
            .collect();
        assert_eq!(result, Ok(vec![row]), "{engine}");
    }
    // A name with a space or a slash divides like any other.
    let named = json!({ "measures": [
        measure("sum", "net sales"),
        measure("count", "km/h orders"),
        { "name": "r", "expression": "net sales / km/h orders" },
    ] });
    let row: BTreeMap<_, _> = [("net sales", None), ("km/h orders", Some(0.0)), ("r", None)]
        .map(|(name, value)| (name.to_string(), value))
        .into_iter()
        .collect();
    assert_eq!(aggregated_by(&datafusion, &named).await, Ok(vec![row]));
    for aggregate in [
        json!({ "measures": [{ "column": "nosuch", "aggregation": "count", "name": "n" }] }),
        json!({ "dimensions": ["nosuch"], "measures": [measure("sum", "s")] }),
    ] {
        for (engine, chartml) in [("built in", &built_in), ("DataFusion", &datafusion)] {
            let result = aggregated_by(chartml, &aggregate).await;
            let message = result.expect_err(&format!("{engine}: {aggregate} succeeded"));
            assert!(message.contains("nosuch"), "{engine}: {message}");
        }
    }
}

/// The rows a filter leaves out do not reach the aggregate either.
#[tokio::test]
async fn a_ratio_of_counts_has_no_value_when_a_filter_leaves_no_rows() {
    let source = DataTable::from_rows(&[[("team".to_string(), json!("a"))].into_iter().collect()])
        .expect("a table");
    let counted = |team: &str| {
        json!({ "aggregate": {
            "measures": [
                { "column": "team", "aggregation": "count", "name": "n" },
                { "column": "team", "aggregation": "countDistinct", "name": "d" },
                { "name": "r", "expression": "d / n" },
            ],
            "filters": { "rules": [{ "field": "team", "operator": "=", "value": team }] },
        } })
    };
    for (team, n, r) in [("b", 0.0, None), ("a", 1.0, Some(1.0))] {
        let data = run(&[("sales", source.clone())], counted(team))
            .await
            .expect("aggregate");
        assert_eq!(data.num_rows(), 1, "{team}");
        assert_eq!(data.get_f64(0, "n"), Some(n), "{team}");
        assert_eq!(data.get_f64(0, "r"), r, "{team}");
    }
}
