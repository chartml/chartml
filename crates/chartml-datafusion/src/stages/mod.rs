pub mod aggregate_stage;
pub mod forecast_stage;
pub mod sql_stage;

use arrow::array::RecordBatch;
use arrow::datatypes::SchemaRef;
use datafusion::error::DataFusionError;
use datafusion::prelude::DataFrame;
use std::sync::Arc;

/// Collect a query's batches with the schema to register them under.
///
/// A result with no rows has no batch to take the schema from, so it is the
/// query's own: its columns are known whether or not a row follows them.
pub(crate) async fn collect_with_schema(
    df: DataFrame,
) -> Result<(SchemaRef, Vec<RecordBatch>), DataFusionError> {
    let planned: SchemaRef = Arc::new(df.schema().as_arrow().clone());
    let batches = df.collect().await?;
    let schema = batches.first().map_or(planned, RecordBatch::schema);
    Ok((schema, batches))
}
