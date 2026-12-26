//! Which statements the SQL and aggregate steps accept.

use chartml_core::data::{DataTable, Row};
use chartml_core::plugin::transform::{TransformContext, TransformMiddleware, TransformResult};
use chartml_core::spec::{
    AggregateSpec, Dimension, ForecastSpec, Measure, SortSpec, SqlSpec, TransformSpec,
};
use chartml_datafusion::DataFusionTransform;
use indexmap::IndexMap;
use serde_json::json;
use std::path::PathBuf;

/// A fresh, empty directory for one test.
fn scratch_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "chartml-sql-statements-{}-{}",
        std::process::id(),
        label
    ));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear scratch directory");
    }
    std::fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn table(rows: &[(&str, &str, f64)]) -> DataTable {
    let rows: Vec<Row> = rows
        .iter()
        .map(|(date, region, value)| {
            [
                ("date".to_string(), json!(date)),
                ("region".to_string(), json!(region)),
                ("value".to_string(), json!(value)),
            ]
            .into_iter()
            .collect()
        })
        .collect();
    DataTable::from_rows(&rows).expect("build table")
}

fn sales() -> DataTable {
    table(&[
        ("2024-01-01", "north", 10.0),
        ("2024-01-02", "south", 20.0),
        ("2024-01-03", "north", 30.0),
    ])
}

fn statements(sql: &[&str]) -> TransformSpec {
    TransformSpec {
        sql: Some(SqlSpec::Multiple(
            sql.iter().map(|s| s.to_string()).collect(),
        )),
        aggregate: None,
        forecast: None,
    }
}

async fn run(spec: &TransformSpec) -> Result<TransformResult, String> {
    let mut sources = IndexMap::new();
    sources.insert("source".to_string(), sales());
    DataFusionTransform
        .transform(&sources, spec, &TransformContext::default())
        .await
        .map_err(|e| e.to_string())
}

/// Assert that the statements are rejected by the statement check itself.
async fn assert_refused(sql: &[&str]) {
    match run(&statements(sql)).await {
        Ok(result) => panic!(
            "expected {sql:?} to be refused, got {} row(s)",
            result.data.num_rows()
        ),
        Err(message) => assert!(
            message.contains("The SQL step accepts queries"),
            "unexpected error for {sql:?}: {message}"
        ),
    }
}

#[tokio::test]
async fn copy_is_refused() {
    let dir = scratch_dir("copy");
    let out = dir.join("out.csv");
    let copy = format!("COPY (SELECT 1 AS a) TO '{}' STORED AS CSV", out.display());
    let explained = format!("EXPLAIN ANALYZE {copy}");

    for sql in [
        vec![copy.as_str()],
        vec![copy.as_str(), "SELECT * FROM source"],
        vec![explained.as_str()],
        vec![explained.as_str(), "SELECT * FROM source"],
    ] {
        assert_refused(&sql).await;
        assert!(!out.exists(), "{sql:?} ran");
    }
}

#[tokio::test]
async fn external_tables_are_refused() {
    let dir = scratch_dir("external");
    let file = dir.join("in.csv");
    std::fs::write(&file, "a\nsample\n").expect("write input file");
    let create = format!(
        "CREATE EXTERNAL TABLE ext (a VARCHAR) STORED AS CSV LOCATION '{}' \
         OPTIONS ('format.has_header' 'true')",
        file.display()
    );
    let explained = format!("EXPLAIN {create}");

    assert_refused(&[create.as_str(), "SELECT * FROM ext"]).await;
    assert_refused(&[explained.as_str(), "SELECT * FROM source"]).await;
    assert_refused(&[create.as_str()]).await;
}

#[tokio::test]
async fn only_registered_tables_are_found() {
    let dir = scratch_dir("unregistered-table");
    let file = dir.join("in.csv");
    std::fs::write(&file, "a\nsample\n").expect("write input file");
    let quoted = format!("SELECT * FROM '{}'", file.display());
    let double_quoted = format!("SELECT * FROM \"{}\"", file.display());

    for sql in [quoted, double_quoted] {
        let message = run(&statements(&[sql.as_str()]))
            .await
            .map(|r| r.data.num_rows())
            .expect_err("not a registered table");
        assert!(message.contains("not found"), "{message}");
    }
}

#[tokio::test]
async fn settings_and_session_statements_are_refused() {
    let set = "SET datafusion.catalog.information_schema = true";
    assert_refused(&[set, "SELECT * FROM information_schema.tables"]).await;
    assert_refused(&[set]).await;
    assert_refused(&[
        "EXPLAIN SET datafusion.execution.batch_size = 1",
        "SELECT 1",
    ])
    .await;
    assert_refused(&[
        "RESET datafusion.execution.batch_size",
        "SELECT * FROM source",
    ])
    .await;
    assert_refused(&["PREPARE p AS SELECT 1", "SELECT * FROM source"]).await;
}

#[tokio::test]
async fn catalogs_schemas_and_explain_are_refused() {
    for sql in [
        "CREATE SCHEMA other",
        "CREATE DATABASE other",
        "DROP SCHEMA public",
        "EXPLAIN SELECT * FROM source",
        "EXPLAIN ANALYZE CREATE TABLE t AS SELECT * FROM source",
    ] {
        assert_refused(&[sql, "SELECT * FROM source"]).await;
    }
}

#[tokio::test]
async fn statements_nested_inside_accepted_ones_are_refused() {
    let nested = "SELECT * FROM (SELECT * INTO x FROM source)";
    let as_table = format!("CREATE TABLE t AS {nested}");
    let as_view = format!("CREATE VIEW v AS {nested}");
    let in_filter = "SELECT * FROM source \
                     WHERE value IN (SELECT value FROM (SELECT * INTO x FROM source))";
    let empty = "CREATE TABLE e (date VARCHAR, region VARCHAR, value DOUBLE)";
    let inserted = format!("INSERT INTO e {nested}");

    for sql in [
        vec![nested],
        vec![as_table.as_str(), "SELECT * FROM source"],
        vec![as_view.as_str(), "SELECT * FROM source"],
        vec![in_filter],
        vec![empty, inserted.as_str(), "SELECT * FROM source"],
    ] {
        assert_refused(&sql).await;
    }
}

#[tokio::test]
async fn update_and_delete_are_refused() {
    let create = "CREATE TABLE t AS SELECT * FROM source";
    assert_refused(&[create, "UPDATE t SET value = 0", "SELECT * FROM t"]).await;
    assert_refused(&[create, "DELETE FROM t", "SELECT * FROM t"]).await;
}

#[tokio::test]
async fn functions_are_refused() {
    assert_refused(&[
        "CREATE FUNCTION f(DOUBLE) RETURNS DOUBLE RETURN $1",
        "SELECT * FROM source",
    ])
    .await;
    assert_refused(&["DROP FUNCTION f", "SELECT * FROM source"]).await;
}

#[tokio::test]
async fn the_aggregate_step_still_works() {
    let spec = TransformSpec {
        sql: None,
        aggregate: Some(AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("value".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total".to_string(),
                expression: None,
            }],
            filters: None,
            sort: Some(vec![SortSpec {
                field: "total".to_string(),
                direction: Some("desc".to_string()),
            }]),
            limit: None,
        }),
        forecast: None,
    };
    let result = run(&spec).await.expect("aggregate");
    assert_eq!(result.data.num_rows(), 2);
}

#[tokio::test]
async fn views_tables_inserts_and_drops_work() {
    let result = run(&statements(&[
        "CREATE VIEW v AS SELECT region, value FROM {source}",
        "CREATE OR REPLACE VIEW v AS SELECT region, value FROM {source}",
        "CREATE TABLE t AS SELECT * FROM v",
        "CREATE TABLE empty_t (region VARCHAR, value DOUBLE)",
        "CREATE TABLE IF NOT EXISTS empty_t (region VARCHAR, value DOUBLE)",
        "INSERT INTO empty_t VALUES ('east', 5.0)",
        "INSERT INTO empty_t SELECT region, value FROM t",
        "DROP VIEW v",
        "DROP VIEW IF EXISTS v",
        "DROP TABLE t",
        "DROP TABLE IF EXISTS t",
        "SELECT region, SUM(value) AS total FROM empty_t GROUP BY region ORDER BY region",
    ]))
    .await
    .expect("in-memory setup statements");
    assert_eq!(result.data.num_rows(), 3);
}

#[tokio::test]
async fn ordinary_query_shapes_work() {
    for sql in [
        "WITH a AS (SELECT * FROM source) SELECT * FROM a WHERE value IN (SELECT value FROM a)",
        "SELECT region, value, SUM(value) OVER (PARTITION BY region) AS t FROM source",
        "SELECT DISTINCT region FROM source UNION ALL SELECT region FROM source ORDER BY 1 LIMIT 3",
        "SELECT region FROM source WHERE EXISTS (SELECT 1 FROM source s WHERE s.value > 0)",
        "SELECT * FROM generate_series(1, 3)",
        "WITH RECURSIVE n AS (SELECT 1 AS i UNION ALL SELECT i + 1 FROM n WHERE i < 3) SELECT * FROM n",
        "VALUES (1, 'a'), (2, 'b')",
        "SELECT * INTO copied FROM source",
        "DESCRIBE source",
    ] {
        run(&statements(&[sql, "SELECT 1 AS one"]))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

#[tokio::test]
async fn forecast_after_setup_statements_works() {
    let mut spec = statements(&[
        "CREATE VIEW v AS SELECT value FROM source",
        "SELECT value AS day, value FROM v UNION ALL SELECT 40.0 AS day, 40.0 AS value ORDER BY day",
    ]);
    spec.forecast = Some(ForecastSpec {
        timestamp: "day".to_string(),
        value: "value".to_string(),
        horizon: Some(2),
        confidence_level: None,
        model: Some("linear".to_string()),
        group_by: None,
    });
    let result = run(&spec).await.expect("forecast");
    assert_eq!(result.data.num_rows(), 6);
}
