//! `variance` is the sample variance, as SQL's `VARIANCE` is.

use chartml_core::data::{DataTable, Row};
use chartml_core::plugin::transform::{TransformContext, TransformMiddleware};
use chartml_core::spec::TransformSpec;
use chartml_datafusion::DataFusionTransform;
use indexmap::IndexMap;
use serde_json::json;

#[tokio::test]
async fn a_variance_is_the_sample_variance() {
    let rows: Vec<Row> = [1.0, 3.0]
        .iter()
        .map(|value| [("value".to_string(), json!(value))].into_iter().collect())
        .collect();
    let sources = IndexMap::from([(
        "sales".to_string(),
        DataTable::from_rows(&rows).expect("build table"),
    )]);
    let spec: TransformSpec = serde_json::from_value(json!({ "aggregate": { "measures":
        [{ "column": "value", "aggregation": "variance", "name": "v" }] } }))
    .expect("a transform");

    let result = DataFusionTransform
        .transform(&sources, &spec, &TransformContext::default())
        .await
        .expect("variance");

    // The population variance of these rows would be 1.
    assert_eq!(result.data.get_f64(0, "v"), Some(2.0));
}
