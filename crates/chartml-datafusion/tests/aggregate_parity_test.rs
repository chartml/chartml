//! The built-in aggregate and DataFusion give the same numbers: a rule on an
//! input column chooses rows before they are aggregated, and a column the rows
//! do not have is an error.

use chartml_core::{ChartML, RenderOptions};
use chartml_datafusion::DataFusionTransform;
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Numbers = BTreeMap<String, Option<f64>>;

/// The result of `aggregate` over the rows `(a, 1)`, `(b, 5)` of `team` and
/// `value`, from `chartml`'s engine: the numbers of each row, or its error.
async fn aggregated_by(chartml: &ChartML, aggregate: &Value) -> Result<Vec<Numbers>, String> {
    let yaml = format!(
        "type: chart\nversion: 1\ndata:\n  provider: inline\n  rows:\n    - {{ team: a, value: 1 }}\n    - {{ team: b, value: 5 }}\ntransform:\n  aggregate: {aggregate}\nvisualize:\n  type: table\n"
    );
    let options = RenderOptions::default();
    let fetched = chartml
        .fetch(&yaml, &options)
        .await
        .map_err(|e| e.to_string())?;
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
                .filter(|name| *name != "team" && *name != "side")
                .map(|name| (name.clone(), data.get_f64(row, name)))
                .collect()
        })
        .collect())
}

fn numbers(pairs: &[(&str, Option<f64>)]) -> Numbers {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), *value))
        .collect()
}

fn engines() -> [(&'static str, ChartML); 2] {
    let mut datafusion = ChartML::new();
    datafusion.register_transform(DataFusionTransform);
    [("built in", ChartML::new()), ("DataFusion", datafusion)]
}

#[tokio::test]
async fn a_filter_on_an_input_column_chooses_rows_before_they_are_aggregated() {
    let measures = json!([
        { "column": "value", "aggregation": "sum", "name": "s" },
        { "column": "value", "aggregation": "count", "name": "n" },
    ]);
    let rule = |field: &str, operator: &str, value: Value| json!({ "rules": [{ "field": field, "operator": operator, "value": value }] });
    let row = |s: Option<f64>, n: f64| numbers(&[("s", s), ("n", Some(n))]);
    for (aggregate, rows) in [
        (
            json!({ "measures": measures, "filters": rule("team", "=", json!("a")) }),
            vec![row(Some(1.0), 1.0)],
        ),
        (
            json!({ "measures": measures, "filters": rule("team", "=", json!("z")) }),
            vec![row(None, 0.0)],
        ),
        (
            json!({ "dimensions": ["team"], "measures": measures, "filters": rule("value", ">", json!(1)) }),
            vec![row(Some(5.0), 1.0)],
        ),
        (
            json!({ "dimensions": [{ "column": "team", "name": "side" }], "measures": measures,
                    "filters": rule("side", "=", json!("b")) }),
            vec![row(Some(5.0), 1.0)],
        ),
        (
            json!({ "dimensions": ["team"], "measures": measures, "filters": rule("s", ">", json!(1)) }),
            vec![row(Some(5.0), 1.0)],
        ),
    ] {
        for (engine, chartml) in &engines() {
            let result = aggregated_by(chartml, &aggregate).await;
            assert_eq!(result.as_ref(), Ok(&rows), "{engine}: {aggregate}");
        }
    }
}

/// The rows each operator keeps are the same in both engines.
#[tokio::test]
async fn each_filter_operator_keeps_the_same_rows_in_both_engines() {
    let sum = json!([{ "column": "value", "aggregation": "sum", "name": "s" }]);
    // The sum of `value` tells which of the two rows were kept.
    let (a, b, both, neither) = (Some(1.0), Some(5.0), Some(6.0), None);
    for (field, operator, value, kept) in [
        ("value", "=", json!(1), a),
        ("value", "!=", json!(1), b),
        ("value", ">", json!(1), b),
        ("value", ">=", json!(1), both),
        ("value", "<", json!(5), a),
        ("value", "<=", json!(5), both),
        ("value", "in", json!([5, 7]), b),
        ("value", "notIn", json!([5, 7]), a),
        ("value", "notIn", json!([]), both),
        ("value", "in", json!([]), neither),
        ("value", "between", json!([2, 9]), b),
        ("team", "=", json!("b"), b),
        ("team", "!=", json!("b"), a),
        ("team", ">", json!("a"), b),
        ("team", "<=", json!("a"), a),
        ("team", "between", json!(["b", "c"]), b),
        ("team", "in", json!(["a", "z"]), a),
        ("team", "notIn", json!(["a"]), b),
        ("team", "contains", json!("a"), a),
        ("team", "startsWith", json!("b"), b),
        ("team", "endsWith", json!("a"), a),
        ("team", "isNull", Value::Null, neither),
        ("team", "isNotNull", Value::Null, both),
    ] {
        let rules = json!([{ "field": field, "operator": operator, "value": value }]);
        let aggregate = json!({ "measures": sum, "filters": { "rules": rules } });
        for (engine, chartml) in &engines() {
            let result = aggregated_by(chartml, &aggregate).await;
            let expected = vec![numbers(&[("s", kept)])];
            assert_eq!(result.as_ref(), Ok(&expected), "{engine}: {rules}");
        }
    }
}

#[tokio::test]
async fn a_column_the_rows_do_not_have_is_an_error() {
    let sum = json!({ "column": "value", "aggregation": "sum", "name": "s" });
    for aggregate in [
        json!({ "measures": [{ "column": "nosuch", "aggregation": "sum", "name": "s" }] }),
        json!({ "dimensions": ["nosuch"], "measures": [sum] }),
        json!({ "measures": [sum], "filters": { "rules": [{ "field": "nosuch", "operator": "=", "value": 1 }] } }),
    ] {
        for (engine, chartml) in &engines() {
            let result = aggregated_by(chartml, &aggregate).await;
            let message = result.expect_err(&format!("{engine}: {aggregate} succeeded"));
            assert!(message.contains("nosuch"), "{engine}: {message}");
        }
    }
}
