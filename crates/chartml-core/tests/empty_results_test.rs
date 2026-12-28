//! What a chart over no rows keeps and shows.

#![cfg(not(target_arch = "wasm32"))]

use chartml_core::pipeline::RenderOptions;
use chartml_core::ChartML;

/// The columns a chart's data has after its transform.
fn transformed_columns(yaml: &str) -> Vec<String> {
    let chartml = ChartML::new();
    let options = RenderOptions::default();
    pollster::block_on(async {
        let fetched = chartml.fetch(yaml, &options).await.expect("fetch");
        let prepared = chartml.transform(fetched, &options).await.expect("transform");
        assert_eq!(prepared.data.num_rows(), 0);
        prepared.data.field_names()
    })
}

#[test]
fn the_built_in_aggregate_keeps_its_column_names() {
    let columns = transformed_columns(
        r#"
type: chart
version: 1
data:
  rows: []
transform:
  aggregate:
    dimensions: [team]
    measures:
      - { column: value, aggregation: sum, name: total }
visualize:
  type: bar
  columns: team
  rows: total
"#,
    );
    assert_eq!(columns, ["team", "total"]);
}
