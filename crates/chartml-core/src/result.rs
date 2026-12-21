//! Decoder for the `result:` block: how a response payload reads as a table.
//!
//! The `result:` block says which shape a payload has and where in it the
//! table is. Decoding is strict: a payload that does not match the declared
//! format fails with [`FetchError::DecodeFailed`] naming what was expected
//! and what was found. There is no fallback to another format.
//!
//! Hosts that fetch a response on their own server use [`decode_result`] so
//! they apply the same rules as the built-in HTTP provider.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::data::{DataTable, Row};
use crate::resolver::FetchError;

/// A `result.format` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultFormat {
    /// An array of objects; optional `path` to the array.
    Records,
    /// An object with `columns` and `rows`; optional `path` to the object.
    ColumnsRows,
    /// Text with a header row; `path` is not allowed.
    Csv,
}

impl ResultFormat {
    /// The format's YAML spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Records => "records",
            Self::ColumnsRows => "columns_rows",
            Self::Csv => "csv",
        }
    }
}

/// The `result:` block of a data descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResultSpec {
    pub format: ResultFormat,
    /// Dot-separated object keys to the payload to read. Not allowed with `csv`.
    #[serde(default, deserialize_with = "deserialize_present_path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A missing `path` is `None`; an explicit `null` fails instead of being
/// treated as absent, matching the schema's `path: { type: string }`.
fn deserialize_present_path<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Some)
}

impl ResultSpec {
    /// Structural validation of the block itself: `csv` does not allow `path`.
    pub fn validate(&self) -> Result<(), crate::error::ChartError> {
        if self.format == ResultFormat::Csv && self.path.is_some() {
            return Err(crate::error::ChartError::InvalidSpec(
                "`result.path` is not allowed with `result.format` `csv`".to_string(),
            ));
        }
        Ok(())
    }

    /// Decode `payload` using this result block.
    pub fn decode(&self, payload: &Value) -> Result<DataTable, FetchError> {
        decode_result(payload, self)
    }
}

/// Decode a response payload into a table using a chart's `result:` block.
///
/// `payload` is the structured value the source returned (for example an MCP
/// result's `structuredContent`, or JSON parsed from an HTTP body). For a
/// `csv` result pass the response text as a JSON string
/// (`serde_json::Value::String`).
///
/// Every mismatch is [`FetchError::DecodeFailed`], with the expected shape
/// and the found shape in the message. A payload is never reinterpreted as a
/// different format.
pub fn decode_result(payload: &Value, result: &ResultSpec) -> Result<DataTable, FetchError> {
    match result.format {
        ResultFormat::Records => decode_records(payload, result.path.as_deref()),
        ResultFormat::ColumnsRows => decode_columns_rows(payload, result.path.as_deref()),
        ResultFormat::Csv => decode_csv(payload, result.path.as_deref()),
    }
}

pub(crate) fn shape_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Convert an array of JSON objects into a table. Shared by the strict
/// `records` decoder and the legacy HTTP wrapper-key path, each keeping its
/// own error framing.
pub(crate) fn table_from_object_array(
    items: &[Value],
    non_object: impl Fn(usize, &Value) -> FetchError,
    table_error: impl Fn(&crate::error::ChartError) -> FetchError,
) -> Result<DataTable, FetchError> {
    let mut rows: Vec<Row> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Value::Object(map) = item else {
            return Err(non_object(index, item));
        };
        rows.push(map.iter().map(|(key, value)| (key.clone(), value.clone())).collect());
    }
    DataTable::from_rows(&rows).map_err(|err| table_error(&err))
}

fn decode_error(format: ResultFormat, message: impl AsRef<str>) -> FetchError {
    FetchError::DecodeFailed(format!(
        "result.format `{}`: {}",
        format.as_str(),
        message.as_ref()
    ))
}

fn resolve_path<'a>(
    payload: &'a Value,
    path: Option<&str>,
    format: ResultFormat,
) -> Result<&'a Value, FetchError> {
    let Some(path) = path else {
        return Ok(payload);
    };
    let mut current = payload;
    let mut walked = String::new();
    for segment in path.split('.') {
        let Value::Object(map) = current else {
            let at = if walked.is_empty() { "payload" } else { walked.as_str() };
            return Err(decode_error(
                format,
                format!(
                    "expected an object at `{at}` while following `path: {path}` (to read key `{segment}`), found {}",
                    shape_name(current)
                ),
            ));
        };
        let Some(next) = map.get(segment) else {
            let at = if walked.is_empty() { "payload" } else { walked.as_str() };
            return Err(decode_error(
                format,
                format!(
                    "expected key `{segment}` at `{at}` while following `path: {path}`, found missing key"
                ),
            ));
        };
        if !walked.is_empty() {
            walked.push('.');
        }
        walked.push_str(segment);
        current = next;
    }
    Ok(current)
}

fn decode_records(payload: &Value, path: Option<&str>) -> Result<DataTable, FetchError> {
    let target = resolve_path(payload, path, ResultFormat::Records)?;
    let items = match target {
        Value::Array(items) => items,
        other => {
            let at = path.map(|p| format!(" at `path: {p}`")).unwrap_or_default();
            return Err(decode_error(
                ResultFormat::Records,
                format!(
                    "expected an array of objects{at}, found {}",
                    shape_name(other)
                ),
            ));
        }
    };
    table_from_object_array(
        items,
        |index, other| {
            decode_error(
                ResultFormat::Records,
                format!(
                    "expected an object at index {index} of the array, found {}",
                    shape_name(other)
                ),
            )
        },
        |err| {
            decode_error(
                ResultFormat::Records,
                format!("expected row objects that form a table, found: {err}"),
            )
        },
    )
}

fn decode_columns_rows(payload: &Value, path: Option<&str>) -> Result<DataTable, FetchError> {
    let target = resolve_path(payload, path, ResultFormat::ColumnsRows)?;
    let object = match target {
        Value::Object(object) => object,
        other => {
            let at = path.map(|p| format!(" at `path: {p}`")).unwrap_or_default();
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                format!(
                    "expected an object with `columns` and `rows`{at}, found {}",
                    shape_name(other)
                ),
            ));
        }
    };

    let columns_value = match object.get("columns") {
        Some(value) => value,
        None => {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                "expected `columns` to be an array, found missing `columns`",
            ));
        }
    };
    let columns = match columns_value {
        Value::Array(columns) => columns,
        other => {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                format!(
                    "expected `columns` to be an array, found {}",
                    shape_name(other)
                ),
            ));
        }
    };
    let mut names: Vec<String> = Vec::with_capacity(columns.len());
    for (index, column) in columns.iter().enumerate() {
        let name = match column {
            Value::String(name) => name.clone(),
            Value::Object(map) => match map.get("name") {
                Some(Value::String(name)) => name.clone(),
                Some(other) => {
                    return Err(decode_error(
                        ResultFormat::ColumnsRows,
                        format!(
                            "expected `columns[{index}].name` to be a string, found {}",
                            shape_name(other)
                        ),
                    ));
                }
                None => {
                    return Err(decode_error(
                        ResultFormat::ColumnsRows,
                        format!(
                            "expected `columns[{index}]` to be an object with a string `name`, found missing `name`"
                        ),
                    ));
                }
            },
            other => {
                return Err(decode_error(
                    ResultFormat::ColumnsRows,
                    format!(
                        "expected `columns[{index}]` to be a string or an object with a string `name`, found {}",
                        shape_name(other)
                    ),
                ));
            }
        };
        if let Some(previous) = names.iter().position(|existing| existing == &name) {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                format!(
                    "expected unique column names, found duplicate `{name}` at index {index} (first at index {previous})"
                ),
            ));
        }
        names.push(name);
    }

    let rows_value = match object.get("rows") {
        Some(value) => value,
        None => {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                "expected `rows` to be an array, found missing `rows`",
            ));
        }
    };
    let rows_array = match rows_value {
        Value::Array(rows) => rows,
        other => {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                format!(
                    "expected `rows` to be an array, found {}",
                    shape_name(other)
                ),
            ));
        }
    };
    let mut rows: Vec<Row> = Vec::with_capacity(rows_array.len());
    for (row_index, row_value) in rows_array.iter().enumerate() {
        let cells = match row_value {
            Value::Array(cells) => cells,
            other => {
                return Err(decode_error(
                    ResultFormat::ColumnsRows,
                    format!(
                        "expected each `rows` entry to be an array, found {} at row {row_index}",
                        shape_name(other)
                    ),
                ));
            }
        };
        if cells.len() != names.len() {
            return Err(decode_error(
                ResultFormat::ColumnsRows,
                format!(
                    "expected {} values per row (one per column), found {} values at row {row_index}",
                    names.len(),
                    cells.len()
                ),
            ));
        }
        let row: Row = names
            .iter()
            .zip(cells.iter())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        rows.push(row);
    }
    DataTable::from_rows_with_columns(&names, &rows).map_err(|err| {
        decode_error(
            ResultFormat::ColumnsRows,
            format!("expected rows that form a table, found: {err}"),
        )
    })
}

fn decode_csv(payload: &Value, path: Option<&str>) -> Result<DataTable, FetchError> {
    if let Some(path) = path {
        return Err(decode_error(
            ResultFormat::Csv,
            format!("expected no `path` with format `csv`, found `path: {path}`"),
        ));
    }
    let text = match payload {
        Value::String(text) => text,
        other => {
            return Err(decode_error(
                ResultFormat::Csv,
                format!(
                    "expected CSV text as a string with a header row, found {}",
                    shape_name(other)
                ),
            ));
        }
    };
    if text.trim().is_empty() {
        return Err(decode_error(
            ResultFormat::Csv,
            "expected CSV text with a header row, found empty input",
        ));
    }
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut records = reader.records();
    let header_record = match records.next() {
        None => {
            return Err(decode_error(
                ResultFormat::Csv,
                "expected CSV text with a header row, found empty input",
            ));
        }
        Some(Ok(record)) => record,
        Some(Err(err)) => {
            return Err(decode_error(
                ResultFormat::Csv,
                format!("expected valid CSV text with a header row, found malformed CSV: {err}"),
            ));
        }
    };
    if header_record.is_empty() || header_record.iter().all(|header| header.is_empty()) {
        return Err(decode_error(
            ResultFormat::Csv,
            "expected a header row of column names, found an empty header",
        ));
    }
    let headers: Vec<String> = header_record.iter().map(str::to_string).collect();
    for (index, header) in headers.iter().enumerate() {
        if header.is_empty() {
            return Err(decode_error(
                ResultFormat::Csv,
                format!("expected non-empty header names, found an empty name at column {index}"),
            ));
        }
        if let Some(previous) = headers[..index].iter().position(|h| h == header) {
            return Err(decode_error(
                ResultFormat::Csv,
                format!(
                    "expected unique header names, found duplicate `{header}` at column {index} (first at column {previous})"
                ),
            ));
        }
    }

    let mut rows: Vec<Row> = Vec::new();
    for (row_index, record) in records.enumerate() {
        let record = match record {
            Ok(record) => record,
            Err(err) => {
                if let csv::ErrorKind::UnequalLengths {
                    expected_len, len, ..
                } = err.kind()
                {
                    return Err(decode_error(
                        ResultFormat::Csv,
                        format!(
                            "expected {expected_len} fields per row (matching the header row), found {len} fields at data row {}",
                            row_index + 1
                        ),
                    ));
                }
                return Err(decode_error(
                    ResultFormat::Csv,
                    format!("expected valid CSV text, found malformed CSV: {err}"),
                ));
            }
        };
        if record.len() != headers.len() {
            return Err(decode_error(
                ResultFormat::Csv,
                format!(
                    "expected {} fields per row (matching the header row), found {} fields at data row {}",
                    headers.len(),
                    record.len(),
                    row_index + 1
                ),
            ));
        }
        let row: Row = headers
            .iter()
            .zip(record.iter())
            .map(|(header, field)| (header.clone(), Value::String(field.to_string())))
            .collect();
        rows.push(row);
    }
    DataTable::from_rows_with_columns(&headers, &rows).map_err(|err| {
        decode_error(
            ResultFormat::Csv,
            format!("expected rows that form a table, found: {err}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(format: ResultFormat, path: Option<&str>) -> ResultSpec {
        ResultSpec {
            format,
            path: path.map(str::to_string),
        }
    }

    fn failed(payload: &serde_json::Value, result: &ResultSpec) -> String {
        let err = decode_result(payload, result)
            .map(|table| format!("{} rows", table.num_rows()))
            .expect_err("expected a decode failure");
        match err {
            FetchError::DecodeFailed(message) => message,
            other => panic!("expected DecodeFailed, got {other:?}"),
        }
    }

    fn assert_mismatch(
        payload: &serde_json::Value,
        result: &ResultSpec,
        expected_parts: &[&str],
        found_parts: &[&str],
    ) {
        let message = failed(payload, result);
        assert!(message.contains("expected"), "missing expected: {message}");
        assert!(message.contains("found"), "missing found: {message}");
        for part in expected_parts {
            assert!(message.contains(part), "missing {part:?} in {message}");
        }
        for part in found_parts {
            assert!(message.contains(part), "missing {part:?} in {message}");
        }
    }

    #[test]
    fn records_reads_an_array_and_an_optional_path() {
        let table = decode_result(
            &json!([
                {"month": "Jan", "revenue": 10},
                {"month": "Feb", "revenue": 20}
            ]),
            &spec(ResultFormat::Records, None),
        )
        .expect("records array decodes");
        assert_eq!(table.num_rows(), 2);
        assert_eq!(table.get_string(0, "month").as_deref(), Some("Jan"));
        assert_eq!(table.get_f64(1, "revenue"), Some(20.0));

        let nested = decode_result(
            &json!({"a": {"results": [{"x": "A", "y": 1}]}}),
            &spec(ResultFormat::Records, Some("a.results")),
        )
        .expect("records with path decodes");
        assert_eq!(nested.num_rows(), 1);
        assert_eq!(nested.get_string(0, "x").as_deref(), Some("A"));
        assert_eq!(nested.get_f64(0, "y"), Some(1.0));
    }

    #[test]
    fn records_rejects_mismatches_without_fallback() {
        assert_mismatch(
            &json!({"results": [{"month": "Jan"}]}),
            &spec(ResultFormat::Records, None),
            &["records", "array of objects"],
            &["object"],
        );
        assert_mismatch(
            &json!([{"month": "Jan"}, 42]),
            &spec(ResultFormat::Records, None),
            &["object", "index 1"],
            &["number"],
        );
        assert_mismatch(
            &json!({"a": {}}),
            &spec(ResultFormat::Records, Some("a.missing")),
            &["key `missing`", "a"],
            &["missing key"],
        );
        assert_mismatch(
            &json!({"a": []}),
            &spec(ResultFormat::Records, Some("a.results")),
            &["object", "a"],
            &["array"],
        );
        assert_mismatch(
            &json!({"rows": [{"month": "Jan"}]}),
            &spec(ResultFormat::Records, None),
            &["records", "array of objects"],
            &["object"],
        );
    }

    #[test]
    fn columns_rows_reads_names_objects_and_path() {
        let table = decode_result(
            &json!({
                "columns": ["month", "revenue"],
                "rows": [["Jan", 10], ["Feb", 20]]
            }),
            &spec(ResultFormat::ColumnsRows, None),
        )
        .expect("columns_rows decodes");
        assert_eq!(table.num_rows(), 2);
        assert_eq!(table.get_string(1, "month").as_deref(), Some("Feb"));
        assert_eq!(table.get_f64(0, "revenue"), Some(10.0));

        let objects = decode_result(
            &json!({
                "data": {
                    "columns": [{"name": "day", "type": "Date"}, {"name": "events"}],
                    "rows": [["2025-01-01", 5]]
                }
            }),
            &spec(ResultFormat::ColumnsRows, Some("data")),
        )
        .expect("columns objects decode");
        assert_eq!(objects.get_string(0, "day").as_deref(), Some("2025-01-01"));
        assert_eq!(objects.get_f64(0, "events"), Some(5.0));
    }

    #[test]
    fn columns_rows_preserves_column_order_and_empty_schema() {
        let table = decode_result(
            &json!({
                "columns": ["revenue", "month"],
                "rows": [[10, "Jan"]]
            }),
            &spec(ResultFormat::ColumnsRows, None),
        )
        .expect("columns_rows decodes in declared order");
        assert_eq!(table.field_names(), vec!["revenue".to_string(), "month".to_string()]);
        assert_eq!(table.get_f64(0, "revenue"), Some(10.0));
        assert_eq!(table.get_string(0, "month").as_deref(), Some("Jan"));

        let empty = decode_result(
            &json!({"columns": ["month", "revenue"], "rows": []}),
            &spec(ResultFormat::ColumnsRows, None),
        )
        .expect("empty columns_rows keeps its columns");
        assert_eq!(empty.num_rows(), 0);
        assert_eq!(empty.field_names(), vec!["month".to_string(), "revenue".to_string()]);

        let empty_objects = decode_result(
            &json!({"columns": [{"name": "day"}, {"name": "events"}], "rows": []}),
            &spec(ResultFormat::ColumnsRows, None),
        )
        .expect("empty columns_rows objects keep their columns");
        assert_eq!(empty_objects.field_names(), vec!["day".to_string(), "events".to_string()]);
    }

    #[test]
    fn columns_rows_rejects_mismatches_without_fallback() {
        let result = spec(ResultFormat::ColumnsRows, None);
        assert_mismatch(
            &json!([{"x": 1}]),
            &result,
            &["columns_rows", "object with `columns` and `rows`"],
            &["array"],
        );
        assert_mismatch(
            &json!({"rows": []}),
            &result,
            &["`columns`", "array"],
            &["missing"],
        );
        assert_mismatch(
            &json!({"columns": "x", "rows": []}),
            &result,
            &["`columns`", "array"],
            &["string"],
        );
        assert_mismatch(
            &json!({"columns": [1], "rows": []}),
            &result,
            &["columns[0]", "string or an object"],
            &["number"],
        );
        assert_mismatch(
            &json!({"columns": [{}], "rows": []}),
            &result,
            &["columns[0]", "`name`"],
            &["missing"],
        );
        assert_mismatch(
            &json!({"columns": [{"name": 1}], "rows": []}),
            &result,
            &["columns[0].name", "string"],
            &["number"],
        );
        assert_mismatch(
            &json!({"columns": ["x"]}),
            &result,
            &["`rows`", "array"],
            &["missing"],
        );
        assert_mismatch(
            &json!({"columns": ["x"], "rows": {}}),
            &result,
            &["`rows`", "array"],
            &["object"],
        );
        assert_mismatch(
            &json!({"columns": ["x"], "rows": ["x"]}),
            &result,
            &["rows", "array"],
            &["string"],
        );
        assert_mismatch(
            &json!({"columns": ["x", "y"], "rows": [["a"]]}),
            &result,
            &["expected 2 values per row", "row 0"],
            &["found 1 values"],
        );
        assert_mismatch(
            &json!({"columns": ["x", "x"], "rows": [["a", "b"]]}),
            &result,
            &["unique column names"],
            &["duplicate `x`"],
        );
    }

    #[test]
    fn csv_reads_header_rows_quoting_and_crlf() {
        let text = "month,revenue,note\r\nJan,\"1,000\",\"hello, world\"\r\nFeb,20,\"said \"\"hi\"\"\"\r\n";
        let table = decode_result(
            &Value::String(text.to_string()),
            &spec(ResultFormat::Csv, None),
        )
        .expect("csv decodes");
        assert_eq!(table.num_rows(), 2);
        assert_eq!(table.get_string(0, "month").as_deref(), Some("Jan"));
        assert_eq!(table.get_string(0, "revenue").as_deref(), Some("1,000"));
        assert_eq!(table.get_string(0, "note").as_deref(), Some("hello, world"));
        assert_eq!(table.get_string(1, "note").as_deref(), Some("said \"hi\""));
    }

    #[test]
    fn csv_preserves_column_order_and_header_only_schema() {
        let table = decode_result(
            &Value::String("revenue,month\n10,Jan\n".to_string()),
            &spec(ResultFormat::Csv, None),
        )
        .expect("csv keeps header order");
        assert_eq!(table.field_names(), vec!["revenue".to_string(), "month".to_string()]);
        assert_eq!(table.get_string(0, "month").as_deref(), Some("Jan"));

        let header_only = decode_result(
            &Value::String("month,revenue\n".to_string()),
            &spec(ResultFormat::Csv, None),
        )
        .expect("header-only csv keeps its columns");
        assert_eq!(header_only.num_rows(), 0);
        assert_eq!(header_only.field_names(), vec!["month".to_string(), "revenue".to_string()]);
    }

    #[test]
    fn csv_rejects_mismatches_without_fallback() {
        assert_mismatch(
            &json!({"columns": ["x"], "rows": [["a"]]}),
            &spec(ResultFormat::Csv, None),
            &["csv", "CSV text", "header row"],
            &["object"],
        );
        assert_mismatch(
            &json!([["x", "y"]]),
            &spec(ResultFormat::Csv, None),
            &["csv", "CSV text"],
            &["array"],
        );
        assert_mismatch(
            &Value::String("x,y\n1,2\n".to_string()),
            &spec(ResultFormat::Csv, Some("data")),
            &["csv", "no `path`"],
            &["path: data"],
        );
        assert_mismatch(
            &Value::String(String::new()),
            &spec(ResultFormat::Csv, None),
            &["csv", "header row"],
            &["empty input"],
        );
        assert_mismatch(
            &Value::String("x,y\n1,2\n3\n".to_string()),
            &spec(ResultFormat::Csv, None),
            &["csv", "expected 2 fields per row"],
            &["found 1 fields at data row 2"],
        );
        assert_mismatch(
            &Value::String("x,x\n1,2\n".to_string()),
            &spec(ResultFormat::Csv, None),
            &["unique header names"],
            &["duplicate `x`"],
        );
        assert_mismatch(
            &Value::String(",y\n1,2\n".to_string()),
            &spec(ResultFormat::Csv, None),
            &["non-empty header names"],
            &["empty name at column 0"],
        );
    }

    #[test]
    fn result_spec_validation_rejects_csv_with_path() {
        let invalid = spec(ResultFormat::Csv, Some("results"));
        assert!(invalid.validate().is_err());
        assert!(spec(ResultFormat::Csv, None).validate().is_ok());
        assert!(spec(ResultFormat::Records, Some("results")).validate().is_ok());
        assert!(spec(ResultFormat::ColumnsRows, Some("results")).validate().is_ok());
    }
}
