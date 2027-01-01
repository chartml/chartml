//! Whole numbers in a measure's expression divide into decimals, as in the
//! built-in engine.

use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray};
use chartml_core::data::DataTable;
use chartml_core::plugin::transform::{TransformContext, TransformMiddleware};
use chartml_core::spec::TransformSpec;
use chartml_datafusion::DataFusionTransform;
use indexmap::IndexMap;
use serde_json::{json, Value};

/// Four rows of whole numbers, as a database gives them.
fn whole_numbers() -> DataTable {
    let ints = |values: [i64; 4]| Arc::new(Int64Array::from(values.to_vec())) as ArrayRef;
    let batch = RecordBatch::try_from_iter([
        (
            "team",
            Arc::new(StringArray::from(vec!["t"; 4])) as ArrayRef,
        ),
        ("won", ints([1, 0, 0, 0])),
        ("played", ints([1, 1, 1, 1])),
        ("size", ints([4, 4, 4, 4])),
        ("none", ints([0, 0, 0, 0])),
        ("month", ints([1, 2, 4, 5])),
    ])
    .expect("a batch");
    DataTable::from_record_batch(batch)
}

async fn divided(aggregate: Value) -> DataTable {
    let sources: IndexMap<String, DataTable> = [("games".to_string(), whole_numbers())]
        .into_iter()
        .collect();
    let spec: TransformSpec =
        serde_json::from_value(json!({ "aggregate": aggregate })).expect("a transform");
    DataFusionTransform
        .transform(&sources, &spec, &TransformContext::default())
        .await
        .expect("aggregate")
        .data
}

#[tokio::test]
async fn whole_numbers_divide_into_decimals() {
    let measures = json!([
        { "column": "won", "aggregation": "sum", "name": "w" },
        { "column": "played", "aggregation": "sum", "name": "p" },
        { "column": "none", "aggregation": "sum", "name": "z" },
        { "column": "size", "aggregation": "countDistinct", "name": "teams" },
        { "column": "played", "aggregation": "count", "name": "games" },
        { "name": "of_sums", "expression": "w / p" },
        { "name": "of_counts", "expression": "teams / games" },
        { "name": "by_a_number", "expression": "w / 4" },
        { "name": "of_each_row", "expression": "sum(won / size)" },
        { "name": "by_nothing", "expression": "w / z" },
    ]);
    // With and without a dimension, which run by different paths.
    for dimensions in [json!([]), json!(["team"])] {
        let data = divided(json!({ "dimensions": dimensions, "measures": measures })).await;
        assert_eq!(data.num_rows(), 1, "{dimensions}");
        for name in ["of_sums", "of_counts", "by_a_number", "of_each_row"] {
            assert_eq!(data.get_f64(0, name), Some(0.25), "{dimensions}: {name}");
        }
        assert_eq!(data.get_f64(0, "by_nothing"), None, "{dimensions}");
    }
    for (above, rows) in [(0.2, 1), (0.5, 0)] {
        let data = divided(json!({
            "dimensions": ["team"],
            "measures": measures,
            "filters": { "rules": [{ "field": "of_sums", "operator": ">", "value": above }] },
        }))
        .await;
        assert_eq!(data.num_rows(), rows, "above {above}");
    }
}

/// Only measures are ratios: a dimension that divides whole numbers to make
/// buckets still groups by the whole number, and so does a filter on the rows.
#[tokio::test]
async fn whole_numbers_still_bucket_rows() {
    let data = divided(json!({
        "dimensions": [{ "column": "(month - 1) / 3 + 1", "name": "quarter" }],
        // Months 1, 2 and 4; dividing decimals here would leave out month 4.
        "filters": { "rules": [{ "field": "(month + 1) / 3", "operator": "<=", "value": 1 },
                               { "field": "month", "operator": "<", "value": 5 }] },
        "measures": [
            { "column": "played", "aggregation": "sum", "name": "p" },
            { "column": "size", "aggregation": "sum", "name": "s" },
            { "name": "ratio", "expression": "p / s" },
        ],
    }))
    .await;
    assert_eq!(data.num_rows(), 2);
    let mut quarters = [data.get_f64(0, "quarter"), data.get_f64(1, "quarter")];
    quarters.sort_by(|a, b| a.partial_cmp(b).expect("numbers"));
    assert_eq!(quarters, [Some(1.0), Some(2.0)]);
    for row in 0..2 {
        assert_eq!(data.get_f64(row, "ratio"), Some(0.25));
    }
    let mut played = [data.get_f64(0, "p"), data.get_f64(1, "p")];
    played.sort_by(|a, b| a.partial_cmp(b).expect("numbers"));
    assert_eq!(played, [Some(1.0), Some(2.0)]);
}
