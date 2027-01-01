use crate::data::{get_f64, get_string, DataTable, Row};
use crate::error::ChartError;
use crate::spec::{AggregateSpec, Dimension, FilterGroup, FilterRule, SortSpec, TransformSpec};
use arrow::datatypes::DataType;
use std::borrow::Cow;
use std::collections::HashMap;

/// Apply transforms to data.
pub fn apply_transforms(data: Vec<Row>, spec: &TransformSpec) -> Result<Vec<Row>, ChartError> {
    let mut result = data;

    if let Some(ref agg) = spec.aggregate {
        result = aggregate(&result, agg)?;
    }

    Ok(result)
}

/// Apply transforms to a table. A result with no rows keeps its column names:
/// those the aggregate defines, or the input's when it only filters or sorts.
pub(crate) fn apply_transforms_to_table(
    table: &DataTable,
    spec: &TransformSpec,
) -> Result<DataTable, ChartError> {
    if let Some(agg) = &spec.aggregate {
        check_source_columns(table, agg)?;
    }
    let spec = &with_timestamp_bounds(table, spec);
    let rows = apply_transforms(table.to_rows(), spec)?;
    if !rows.is_empty() {
        return DataTable::from_rows(&rows);
    }
    let columns = match &spec.aggregate {
        Some(agg) if !(agg.dimensions.is_empty() && agg.measures.is_empty()) => agg
            .dimensions
            .iter()
            .map(dimension_name)
            .chain(agg.measures.iter().map(|measure| measure.name.clone()))
            .collect(),
        _ => table.field_names(),
    };
    DataTable::from_rows_with_columns(&columns, &rows)
}

/// `spec` with each time a filter compares a timestamp column with written as
/// the rows write that column, so that it is compared as a time, as in SQL: a
/// date is its midnight. The rows hold timestamps as text, so this has to come
/// from the column's type. The operators on text are left as written.
fn with_timestamp_bounds<'a>(table: &DataTable, spec: &'a TransformSpec) -> Cow<'a, TransformSpec> {
    let mut spec = Cow::Borrowed(spec);
    let Some(AggregateSpec {
        filters: Some(filters),
        dimensions,
        ..
    }) = &spec.aggregate
    else {
        return spec;
    };
    let schema = table.schema();
    // The rules to rewrite, each with whether its column has a time zone.
    let timestamps: Vec<(usize, bool)> = filters
        .rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| {
            !matches!(
                rule.operator.as_str(),
                "contains" | "startsWith" | "endsWith"
            )
        })
        .filter_map(|(index, rule)| {
            let column = dimensions
                .iter()
                .find(|d| dimension_name(d) == rule.field)
                .map_or(rule.field.as_str(), dimension_column);
            match schema.field_with_name(column).ok()?.data_type() {
                DataType::Timestamp(_, zone) => Some((index, zone.is_some())),
                _ => None,
            }
        })
        .collect();
    if timestamps.is_empty() {
        return spec;
    }
    let written = spec
        .to_mut()
        .aggregate
        .as_mut()
        .and_then(|aggregate| aggregate.filters.as_mut());
    if let Some(filters) = written {
        for (index, zoned) in timestamps {
            match &mut filters.rules[index].value {
                Some(serde_json::Value::Array(values)) => {
                    values.iter_mut().for_each(|v| as_timestamp(v, zoned))
                }
                Some(value) => as_timestamp(value, zoned),
                None => {}
            }
        }
    }
    spec
}

/// A date, or a date and time, written as a timestamp column's rows are; any
/// other value as it is. A time written with an offset is taken to UTC.
fn as_timestamp(value: &mut serde_json::Value, zoned: bool) {
    use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike};

    let serde_json::Value::String(text) = value else {
        return;
    };
    let offset = text.replacen(' ', "T", 1);
    let written = offset.strip_suffix('Z').unwrap_or(&offset);
    let time = DateTime::parse_from_rfc3339(&offset)
        .map(|time| time.naive_utc())
        .or_else(|_| NaiveDateTime::parse_from_str(written, "%Y-%m-%dT%H:%M:%S%.f"))
        .or_else(|_| NaiveDateTime::parse_from_str(written, "%Y-%m-%dT%H:%M"))
        .ok()
        .or_else(|| {
            let date = NaiveDate::parse_from_str(written, "%Y-%m-%d").ok()?;
            date.and_hms_opt(0, 0, 0)
        });
    let Some(time) = time else {
        return;
    };
    let mut row = time.format("%Y-%m-%dT%H:%M:%S").to_string();
    if time.nanosecond() != 0 {
        row.push_str(&format!(".{:03}", time.nanosecond() / 1_000_000));
    }
    if zoned {
        row.push('Z');
    }
    *text = row;
}

/// Fails when an aggregate names a column its input does not have, which would
/// otherwise read as empty. An input of which no column is known passes, and so
/// does an expression. A filter may also name a dimension or a measure.
fn check_source_columns(table: &DataTable, spec: &AggregateSpec) -> Result<(), ChartError> {
    let columns = table.field_names();
    if columns.is_empty() {
        return Ok(());
    }
    let dimensions = spec.dimensions.iter().map(dimension_column);
    let measures = spec.measures.iter().filter_map(|m| m.column.as_deref());
    let filtered = spec
        .filters
        .iter()
        .flat_map(|filters| &filters.rules)
        .map(|rule| rule.field.as_str())
        .filter(|field| {
            !spec.measures.iter().any(|m| m.name == *field)
                && !spec.dimensions.iter().any(|d| dimension_name(d) == *field)
        });
    for name in dimensions.chain(measures).chain(filtered) {
        if !name.contains(['(', '*']) && !table.has_field(name) {
            return Err(ChartError::DataError(format!("column `{name}` not found")));
        }
    }
    Ok(())
}

/// The input column a dimension reads.
fn dimension_column(dimension: &Dimension) -> &str {
    match dimension {
        Dimension::Simple(name) => name,
        Dimension::Detailed(spec) => &spec.column,
    }
}

/// The column a dimension comes out as.
fn dimension_name(dimension: &Dimension) -> String {
    match dimension {
        Dimension::Simple(name) => name.clone(),
        Dimension::Detailed(spec) => spec.name.clone().unwrap_or_else(|| spec.column.clone()),
    }
}

/// Aggregate data by dimensions with measures.
/// Matches JS behavior: if no dimensions and no measures, skip aggregation
/// and just apply filters/sort/limit to the raw data.
fn aggregate(data: &[Row], spec: &AggregateSpec) -> Result<Vec<Row>, ChartError> {
    // No aggregation needed — just filter/sort/limit the raw data
    if spec.dimensions.is_empty() && spec.measures.is_empty() {
        let mut result = data.to_vec();
        if let Some(ref filters) = spec.filters {
            result = apply_filters(result, filters);
        }
        if let Some(ref sorts) = spec.sort {
            apply_sort(&mut result, sorts);
        }
        if let Some(limit) = spec.limit {
            result.truncate(limit as usize);
        }
        return Ok(result);
    }

    // 1. Extract dimension output names and source column names
    let dim_fields: Vec<String> = spec.dimensions.iter().map(dimension_name).collect();

    let dim_columns: Vec<&str> = spec.dimensions.iter().map(dimension_column).collect();

    // As SQL's WHERE and HAVING, a rule on a measure chooses among the results
    // and any other chooses among the input rows.
    let (mut having, mut chosen) = (None, None);
    if let Some(filters) = &spec.filters {
        let (on_measures, mut on_input): (Vec<FilterRule>, Vec<FilterRule>) = filters
            .rules
            .iter()
            .cloned()
            .partition(|rule| spec.measures.iter().any(|m| m.name == rule.field));
        for rule in &mut on_input {
            if let Some(dimension) = spec.dimensions.iter().find(|d| dimension_name(d) == rule.field) {
                rule.field = dimension_column(dimension).to_string();
            }
        }
        let group = |rules: Vec<FilterRule>| {
            (!rules.is_empty()).then(|| FilterGroup {
                combinator: filters.combinator.clone(),
                rules,
            })
        };
        having = group(on_measures);
        chosen = group(on_input).map(|where_| apply_filters(data.to_vec(), &where_));
    }
    let data = chosen.as_deref().unwrap_or(data);

    // 2. Group rows by dimension values, preserving first-occurrence order of group keys.
    let mut groups: HashMap<Vec<String>, Vec<&Row>> = HashMap::new();
    let mut key_order: Vec<Vec<String>> = Vec::new();
    let mut seen_keys: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();
    for row in data {
        let key: Vec<String> = dim_columns
            .iter()
            .map(|field| get_string(row, field).unwrap_or_default())
            .collect();
        if seen_keys.insert(key.clone()) {
            key_order.push(key.clone());
        }
        groups.entry(key).or_default().push(row);
    }
    // As in SQL, measures with no dimensions give one row even over no rows.
    if spec.dimensions.is_empty() && data.is_empty() {
        key_order.push(Vec::new());
        groups.insert(Vec::new(), Vec::new());
    }

    // 3. For each group, compute measures (in insertion order)
    let mut result: Vec<Row> = Vec::new();
    for key in &key_order {
        let rows = &groups[key];
        let mut out_row = Row::new();

        // Add dimension values
        for (i, field_name) in dim_fields.iter().enumerate() {
            out_row.insert(
                field_name.clone(),
                serde_json::Value::String(key[i].clone()),
            );
        }

        // Compute each measure
        for measure in &spec.measures {
            let value = if let Some(ref col) = measure.column {
                if let Some(ref agg_fn) = measure.aggregation {
                    compute_aggregation(rows, col, agg_fn)?
                } else {
                    // No aggregation specified, take first value
                    rows.first().map(|r| get_f64(r, col).unwrap_or(0.0))
                }
            } else if let Some(ref expr) = measure.expression {
                evaluate_expression(&out_row, expr, data.is_empty())?
            } else {
                Some(0.0)
            };
            out_row.insert(measure.name.clone(), serde_json::json!(value));
        }

        result.push(out_row);
    }

    // 4. Apply the rules on measures (if any)
    if let Some(ref filters) = having {
        result = apply_filters(result, filters);
    }

    // 5. Apply sort (if any)
    if let Some(ref sorts) = spec.sort {
        apply_sort(&mut result, sorts);
    }

    // 6. Apply limit (if any)
    if let Some(limit) = spec.limit {
        result.truncate(limit as usize);
    }

    Ok(result)
}

/// The value of `agg` over a group. `None` is SQL's NULL: over no rows only the
/// two counts have a value.
fn compute_aggregation(rows: &[&Row], column: &str, agg: &str) -> Result<Option<f64>, ChartError> {
    if rows.is_empty() {
        return match agg {
            "count" | "countDistinct" => Ok(Some(0.0)),
            "sum" | "avg" | "min" | "max" | "median" => Ok(None),
            other => Err(unknown_aggregation(other)),
        };
    }
    let values: Vec<f64> = rows.iter().filter_map(|r| get_f64(r, column)).collect();
    if values.is_empty() {
        return Ok(Some(0.0));
    }

    Ok(Some(match agg {
        "sum" => values.iter().sum(),
        "avg" => values.iter().sum::<f64>() / values.len() as f64,
        "count" => values.len() as f64,
        "min" => values.iter().cloned().fold(f64::INFINITY, f64::min),
        "max" => values.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        "countDistinct" => {
            let mut seen = std::collections::HashSet::new();
            for v in &values {
                seen.insert(v.to_bits());
            }
            seen.len() as f64
        }
        "median" => {
            let mut sorted = values.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mid = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[mid - 1] + sorted[mid]) / 2.0
            } else {
                sorted[mid]
            }
        }
        other => return Err(unknown_aggregation(other)),
    }))
}

fn unknown_aggregation(agg: &str) -> ChartError {
    ChartError::InvalidSpec(format!("Unknown aggregation: {}", agg))
}

/// Evaluate a simple arithmetic expression referencing fields already computed in the row.
/// Supports: field_a / field_b, field_a * field_b, field_a + field_b, field_a - field_b
/// An expression over an empty value is empty, and so is a division by zero
/// when the source has no rows.
fn evaluate_expression(row: &Row, expr: &str, over_no_rows: bool) -> Result<Option<f64>, ChartError> {
    let empty = |name: &str| row.get(name) == Some(&serde_json::Value::Null);
    // Find the operator
    let operators = ['/', '*', '+', '-'];
    for op in &operators {
        if let Some(pos) = expr.find(*op) {
            // Make sure it's not a negative sign at position 0
            if *op == '-' && pos == 0 {
                continue;
            }
            let left_name = expr[..pos].trim();
            let right_name = expr[pos + 1..].trim();
            if empty(left_name) || empty(right_name) {
                return Ok(None);
            }

            let left_val = get_f64(row, left_name).ok_or_else(|| {
                ChartError::DataError(format!(
                    "Expression field '{}' not found in row",
                    left_name
                ))
            })?;
            let right_val = get_f64(row, right_name).ok_or_else(|| {
                ChartError::DataError(format!(
                    "Expression field '{}' not found in row",
                    right_name
                ))
            })?;

            if *op == '/' && right_val == 0.0 && over_no_rows {
                return Ok(None);
            }

            return Ok(Some(match op {
                '+' => left_val + right_val,
                '-' => left_val - right_val,
                '*' => left_val * right_val,
                '/' => {
                    if right_val == 0.0 {
                        0.0
                    } else {
                        left_val / right_val
                    }
                }
                _ => unreachable!(),
            }));
        }
    }

    // No operator found — try interpreting as a field reference
    if empty(expr.trim()) {
        return Ok(None);
    }
    get_f64(row, expr.trim()).map(Some).ok_or_else(|| {
        ChartError::DataError(format!(
            "Cannot evaluate expression '{}': field not found",
            expr
        ))
    })
}

fn apply_filters(data: Vec<Row>, filters: &FilterGroup) -> Vec<Row> {
    data.into_iter()
        .filter(|row| passes_filters(row, filters))
        .collect()
}

fn passes_filters(row: &Row, filters: &FilterGroup) -> bool {
    let mut results = filters
        .rules
        .iter()
        .filter_map(|rule| eval_filter_rule(row, rule))
        .peekable();
    if results.peek().is_none() {
        true
    } else if filters.combinator.as_deref() == Some("or") {
        results.any(|passes| passes)
    } else {
        results.all(|passes| passes)
    }
}

/// Whether `row` passes `rule`, as in SQL, where an empty value passes only
/// `isNull`. `None` for a rule that chooses nothing: an unknown operator, or a
/// `between` without its two ends.
fn eval_filter_rule(row: &Row, rule: &FilterRule) -> Option<bool> {
    use std::cmp::Ordering;

    let value = row.get(&rule.field).filter(|value| !value.is_null());
    match rule.operator.as_str() {
        "isNull" => return Some(value.is_none()),
        "isNotNull" => return Some(value.is_some()),
        _ => {}
    }
    let written = rule.value.as_ref();
    // A single value stands for a list of one.
    let listed = written.map(|v| v.as_array().map_or_else(|| std::slice::from_ref(v), Vec::as_slice));
    // Whether the row's value orders against `other` in a way `wanted` accepts.
    let compares = |other: Option<&serde_json::Value>, wanted: fn(Ordering) -> bool| {
        value
            .zip(other)
            .and_then(|(value, other)| order_values(value, other))
            .is_some_and(wanted)
    };
    let text = || value.map(value_text);
    let pattern = written.and_then(|v| v.as_str()).unwrap_or("");
    Some(match rule.operator.as_str() {
        "=" | "==" => compares(written, Ordering::is_eq),
        "!=" => compares(written, Ordering::is_ne),
        ">" => compares(written, Ordering::is_gt),
        ">=" => compares(written, Ordering::is_ge),
        "<" => compares(written, Ordering::is_lt),
        "<=" => compares(written, Ordering::is_le),
        "in" => listed.is_some_and(|list| list.iter().any(|v| compares(Some(v), Ordering::is_eq))),
        "notIn" => listed.is_some_and(|list| {
            list.is_empty()
                || value.is_some() && list.iter().all(|v| compares(Some(v), Ordering::is_ne))
        }),
        "between" => match written.and_then(|v| v.as_array()).map(Vec::as_slice) {
            Some([low, high]) => {
                compares(Some(low), Ordering::is_ge) && compares(Some(high), Ordering::is_le)
            }
            _ => return None,
        },
        "contains" => text().is_some_and(|text| text.contains(pattern)),
        "startsWith" => text().is_some_and(|text| text.starts_with(pattern)),
        "endsWith" => text().is_some_and(|text| text.ends_with(pattern)),
        _ => return None,
    })
}

/// A value as text: a whole number has no decimal point.
fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => match n.as_f64() {
            Some(float) if n.is_f64() => float.to_string(),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// How two values order: numbers by their value, anything else as text. `None`
/// where there is nothing to compare.
fn order_values(a: &serde_json::Value, b: &serde_json::Value) -> Option<std::cmp::Ordering> {
    use serde_json::Value;
    match (a, b) {
        (Value::Null, _) | (_, Value::Null) => None,
        (Value::Number(a), Value::Number(b)) => match (a.as_i64(), b.as_i64()) {
            // Whole numbers that fit an `i64` stay exact.
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
        },
        _ => {
            let (a, b) = (value_text(a), value_text(b));
            // Two UTC timestamps order by their time, fraction or not.
            match (utc_time(&a), utc_time(&b)) {
                (Some(a), Some(b)) => Some(a.cmp(b)),
                _ => Some(a.cmp(&b)),
            }
        }
    }
}

/// The time of a UTC timestamp's text, without its `Z`.
fn utc_time(text: &str) -> Option<&str> {
    text.strip_suffix('Z')
        .filter(|time| time.as_bytes().get(10) == Some(&b'T'))
}

fn apply_sort(data: &mut [Row], sorts: &[SortSpec]) {
    data.sort_by(|a, b| {
        for sort in sorts {
            let a_val = get_f64(a, &sort.field);
            let b_val = get_f64(b, &sort.field);
            let ord = match (a_val, b_val) {
                (Some(av), Some(bv)) => av
                    .partial_cmp(&bv)
                    .unwrap_or(std::cmp::Ordering::Equal),
                _ => std::cmp::Ordering::Equal,
            };
            let ord = if sort.direction.as_deref() == Some("desc") {
                ord.reverse()
            } else {
                ord
            };
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::spec::{AggregateSpec, Dimension, Measure, SortSpec, TransformSpec};
    use serde_json::json;

    fn make_row(pairs: Vec<(&str, serde_json::Value)>) -> Row {
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    fn rule_passes(row: &Row, rule: &FilterRule) -> bool {
        eval_filter_rule(row, rule).expect("a rule that chooses")
    }

    fn sales_data() -> Vec<Row> {
        vec![
            make_row(vec![
                ("region", json!("North")),
                ("product", json!("Widget")),
                ("revenue", json!(100.0)),
                ("units", json!(10)),
            ]),
            make_row(vec![
                ("region", json!("North")),
                ("product", json!("Gadget")),
                ("revenue", json!(200.0)),
                ("units", json!(15)),
            ]),
            make_row(vec![
                ("region", json!("South")),
                ("product", json!("Widget")),
                ("revenue", json!(150.0)),
                ("units", json!(12)),
            ]),
            make_row(vec![
                ("region", json!("South")),
                ("product", json!("Widget")),
                ("revenue", json!(50.0)),
                ("units", json!(5)),
            ]),
            make_row(vec![
                ("region", json!("East")),
                ("product", json!("Gadget")),
                ("revenue", json!(300.0)),
                ("units", json!(20)),
            ]),
        ]
    }

    #[test]
    fn aggregate_sum() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 3);

        // Find each region and check totals
        let north = result
            .iter()
            .find(|r| get_string(r, "region") == Some("North".to_string()))
            .unwrap();
        assert_eq!(get_f64(north, "total_revenue"), Some(300.0));

        let south = result
            .iter()
            .find(|r| get_string(r, "region") == Some("South".to_string()))
            .unwrap();
        assert_eq!(get_f64(south, "total_revenue"), Some(200.0));

        let east = result
            .iter()
            .find(|r| get_string(r, "region") == Some("East".to_string()))
            .unwrap();
        assert_eq!(get_f64(east, "total_revenue"), Some(300.0));
    }

    /// The regions whose `n`, a count of their rows, passes `operator value`.
    fn regions_counting(operator: &str, value: serde_json::Value) -> Vec<String> {
        let spec: AggregateSpec = serde_json::from_value(json!({
            "dimensions": ["region"],
            "measures": [{ "column": "revenue", "aggregation": "count", "name": "n" }],
            "filters": { "rules": [{ "field": "n", "operator": operator, "value": value }] },
        }))
        .unwrap();
        aggregate(&sales_data(), &spec)
            .unwrap()
            .iter()
            .filter_map(|row| get_string(row, "region"))
            .collect()
    }

    #[test]
    fn a_computed_number_equals_the_number_written() {
        assert_eq!(regions_counting("=", json!(2)), ["North", "South"]);
        assert_eq!(regions_counting("==", json!(1.0)), ["East"]);
        assert_eq!(regions_counting("!=", json!(2)), ["East"]);
        assert_eq!(regions_counting("in", json!([1, 3])), ["East"]);
        // Against text a number is read as text, as in SQL.
        assert_eq!(regions_counting("=", json!("2")), ["North", "South"]);
        assert_eq!(regions_counting("!=", json!("2")), ["East"]);
    }

    #[test]
    fn a_date_compared_with_a_timestamp_is_its_midnight() {
        use arrow::array::{ArrayRef, Int64Array, RecordBatch, TimestampSecondArray};
        use std::sync::Arc;

        // Midnight on 30 and 31 January 2024, and noon on the 31st.
        let at = vec![1_706_572_800, 1_706_659_200, 1_706_702_400];
        for zone in [None, Some("UTC")] {
            let times = TimestampSecondArray::from(at.clone()).with_timezone_opt(zone);
            let batch = RecordBatch::try_from_iter([
                ("at", Arc::new(times) as ArrayRef),
                ("n", Arc::new(Int64Array::from(vec![1, 2, 4])) as ArrayRef),
            ])
            .unwrap();
            let table = DataTable::from_record_batch(batch);
            for (operator, value, sum) in [
                ("=", json!("2024-01-31"), 2.0),
                ("<=", json!("2024-01-31"), 3.0),
                (">", json!("2024-01-31"), 4.0),
                ("between", json!(["2024-01-01", "2024-01-31"]), 3.0),
                ("in", json!(["2024-01-30"]), 1.0),
                ("<=", json!("2024-01-31 00:00:00"), 3.0),
                (">", json!("2024-01-31T00:00:00.000Z"), 4.0),
                ("startsWith", json!("2024-01-31"), 6.0),
                ("contains", json!("01-30"), 1.0),
                ("<=", json!("2024-01-31 11:59"), 3.0),
                (">=", json!("2024-01-31T13:00:00+01:00"), 4.0),
            ] {
                let spec: TransformSpec = serde_json::from_value(json!({ "aggregate": {
                    "measures": [{ "column": "n", "aggregation": "sum", "name": "s" }],
                    "filters": { "rules": [{ "field": "at", "operator": operator, "value": value }] },
                }}))
                .unwrap();
                let result = apply_transforms_to_table(&table, &spec).unwrap();
                assert_eq!(result.get_f64(0, "s"), Some(sum), "{zone:?}: {operator}");
            }
        }
    }

    #[test]
    fn aggregate_avg() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("avg".to_string()),
                name: "avg_revenue".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let north = result
            .iter()
            .find(|r| get_string(r, "region") == Some("North".to_string()))
            .unwrap();
        assert_eq!(get_f64(north, "avg_revenue"), Some(150.0)); // (100+200)/2

        let south = result
            .iter()
            .find(|r| get_string(r, "region") == Some("South".to_string()))
            .unwrap();
        assert_eq!(get_f64(south, "avg_revenue"), Some(100.0)); // (150+50)/2
    }

    #[test]
    fn aggregate_count() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("count".to_string()),
                name: "count".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let north = result
            .iter()
            .find(|r| get_string(r, "region") == Some("North".to_string()))
            .unwrap();
        assert_eq!(get_f64(north, "count"), Some(2.0));

        let south = result
            .iter()
            .find(|r| get_string(r, "region") == Some("South".to_string()))
            .unwrap();
        assert_eq!(get_f64(south, "count"), Some(2.0));
    }

    #[test]
    fn aggregate_min_max() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![
                Measure {
                    column: Some("revenue".to_string()),
                    aggregation: Some("min".to_string()),
                    name: "min_rev".to_string(),
                    expression: None,
                },
                Measure {
                    column: Some("revenue".to_string()),
                    aggregation: Some("max".to_string()),
                    name: "max_rev".to_string(),
                    expression: None,
                },
            ],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let south = result
            .iter()
            .find(|r| get_string(r, "region") == Some("South".to_string()))
            .unwrap();
        assert_eq!(get_f64(south, "min_rev"), Some(50.0));
        assert_eq!(get_f64(south, "max_rev"), Some(150.0));
    }

    #[test]
    fn aggregate_count_distinct() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("countDistinct".to_string()),
                name: "distinct_rev".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let north = result
            .iter()
            .find(|r| get_string(r, "region") == Some("North".to_string()))
            .unwrap();
        assert_eq!(get_f64(north, "distinct_rev"), Some(2.0)); // 100 and 200
    }

    #[test]
    fn aggregate_median() {
        let data = vec![
            make_row(vec![("g", json!("A")), ("v", json!(1.0))]),
            make_row(vec![("g", json!("A")), ("v", json!(3.0))]),
            make_row(vec![("g", json!("A")), ("v", json!(5.0))]),
            make_row(vec![("g", json!("B")), ("v", json!(2.0))]),
            make_row(vec![("g", json!("B")), ("v", json!(4.0))]),
        ];
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("g".to_string())],
            measures: vec![Measure {
                column: Some("v".to_string()),
                aggregation: Some("median".to_string()),
                name: "med".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let a = result
            .iter()
            .find(|r| get_string(r, "g") == Some("A".to_string()))
            .unwrap();
        assert_eq!(get_f64(a, "med"), Some(3.0)); // odd count: middle

        let b = result
            .iter()
            .find(|r| get_string(r, "g") == Some("B".to_string()))
            .unwrap();
        assert_eq!(get_f64(b, "med"), Some(3.0)); // even count: (2+4)/2
    }

    #[test]
    fn aggregate_with_sort() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: None,
            sort: Some(vec![SortSpec {
                field: "total_revenue".to_string(),
                direction: Some("desc".to_string()),
            }]),
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 3);
        // North=300, East=300, South=200 — both 300s first, then 200
        let first_val = get_f64(&result[0], "total_revenue").unwrap();
        let second_val = get_f64(&result[1], "total_revenue").unwrap();
        let third_val = get_f64(&result[2], "total_revenue").unwrap();
        assert!(first_val >= second_val);
        assert!(second_val >= third_val);
        assert_eq!(third_val, 200.0);
    }

    #[test]
    fn aggregate_with_limit() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: None,
            sort: Some(vec![SortSpec {
                field: "total_revenue".to_string(),
                direction: Some("desc".to_string()),
            }]),
            limit: Some(2),
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn aggregate_with_detailed_dimension() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Detailed(crate::spec::DimensionSpec {
                column: "region".to_string(),
                name: Some("Region".to_string()),
                dim_type: None,
            })],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        // Output field name should be "Region" not "region"
        let north = result
            .iter()
            .find(|r| get_string(r, "Region") == Some("North".to_string()))
            .unwrap();
        assert_eq!(get_f64(north, "total"), Some(300.0));
    }

    #[test]
    fn aggregate_with_filter_gt() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: Some(FilterGroup {
                combinator: None, // defaults to "and"
                rules: vec![FilterRule {
                    field: "total_revenue".to_string(),
                    operator: ">".to_string(),
                    value: Some(json!(250)),
                }],
            }),
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        // North=300, East=300 pass; South=200 filtered out
        assert_eq!(result.len(), 2);
        for row in &result {
            assert!(get_f64(row, "total_revenue").unwrap() > 250.0);
        }
    }

    #[test]
    fn aggregate_with_filter_eq() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: Some(FilterGroup {
                combinator: None,
                rules: vec![FilterRule {
                    field: "region".to_string(),
                    operator: "=".to_string(),
                    value: Some(json!("North")),
                }],
            }),
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            get_string(&result[0], "region"),
            Some("North".to_string())
        );
    }

    #[test]
    fn aggregate_with_filter_in() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: Some(FilterGroup {
                combinator: None,
                rules: vec![FilterRule {
                    field: "region".to_string(),
                    operator: "in".to_string(),
                    value: Some(json!(["North", "East"])),
                }],
            }),
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn aggregate_with_filter_or_combinator() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total_revenue".to_string(),
                expression: None,
            }],
            filters: Some(FilterGroup {
                combinator: Some("or".to_string()),
                rules: vec![
                    FilterRule {
                        field: "region".to_string(),
                        operator: "=".to_string(),
                        value: Some(json!("North")),
                    },
                    FilterRule {
                        field: "region".to_string(),
                        operator: "=".to_string(),
                        value: Some(json!("East")),
                    },
                ],
            }),
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn aggregate_with_expression_measure() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![
                Measure {
                    column: Some("revenue".to_string()),
                    aggregation: Some("sum".to_string()),
                    name: "total_revenue".to_string(),
                    expression: None,
                },
                Measure {
                    column: Some("units".to_string()),
                    aggregation: Some("sum".to_string()),
                    name: "total_units".to_string(),
                    expression: None,
                },
                Measure {
                    column: None,
                    aggregation: None,
                    name: "avg_price".to_string(),
                    expression: Some("total_revenue / total_units".to_string()),
                },
            ],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        let north = result
            .iter()
            .find(|r| get_string(r, "region") == Some("North".to_string()))
            .unwrap();
        // North: revenue=300, units=25, avg_price=12
        assert_eq!(get_f64(north, "total_revenue"), Some(300.0));
        assert_eq!(get_f64(north, "total_units"), Some(25.0));
        assert_eq!(get_f64(north, "avg_price"), Some(12.0));
    }

    #[test]
    fn apply_transforms_full_pipeline() {
        let data = sales_data();
        let spec = TransformSpec {
            sql: None,
            forecast: None,
            aggregate: Some(AggregateSpec {
                dimensions: vec![Dimension::Simple("region".to_string())],
                measures: vec![Measure {
                    column: Some("revenue".to_string()),
                    aggregation: Some("sum".to_string()),
                    name: "total_revenue".to_string(),
                    expression: None,
                }],
                filters: None,
                sort: Some(vec![SortSpec {
                    field: "total_revenue".to_string(),
                    direction: Some("desc".to_string()),
                }]),
                limit: Some(2),
            }),
        };

        let result = apply_transforms(data, &spec).unwrap();
        assert_eq!(result.len(), 2);
        let first_val = get_f64(&result[0], "total_revenue").unwrap();
        let second_val = get_f64(&result[1], "total_revenue").unwrap();
        assert!(first_val >= second_val);
    }

    #[test]
    fn unknown_aggregation_returns_error() {
        let data = sales_data();
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("bogus".to_string()),
                name: "x".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Unknown aggregation: bogus"));
    }

    #[test]
    fn filter_contains() {
        let row = make_row(vec![("name", json!("Hello World"))]);
        let rule = FilterRule {
            field: "name".to_string(),
            operator: "contains".to_string(),
            value: Some(json!("World")),
        };
        assert!(rule_passes(&row, &rule));

        let rule_miss = FilterRule {
            field: "name".to_string(),
            operator: "contains".to_string(),
            value: Some(json!("xyz")),
        };
        assert!(!rule_passes(&row, &rule_miss));
    }

    #[test]
    fn filter_is_null_and_is_not_null() {
        let row_with = make_row(vec![("a", json!(42))]);
        let row_null = make_row(vec![("a", serde_json::Value::Null)]);
        let row_missing: Row = HashMap::new();

        let rule_null = FilterRule {
            field: "a".to_string(),
            operator: "isNull".to_string(),
            value: None,
        };
        let rule_not_null = FilterRule {
            field: "a".to_string(),
            operator: "isNotNull".to_string(),
            value: None,
        };

        assert!(!rule_passes(&row_with, &rule_null));
        assert!(rule_passes(&row_with, &rule_not_null));

        assert!(rule_passes(&row_null, &rule_null));
        assert!(!rule_passes(&row_null, &rule_not_null));

        assert!(rule_passes(&row_missing, &rule_null));
        assert!(!rule_passes(&row_missing, &rule_not_null));
    }

    #[test]
    fn filter_ne() {
        let row = make_row(vec![("x", json!("A"))]);
        let rule = FilterRule {
            field: "x".to_string(),
            operator: "!=".to_string(),
            value: Some(json!("B")),
        };
        assert!(rule_passes(&row, &rule));

        let rule_same = FilterRule {
            field: "x".to_string(),
            operator: "!=".to_string(),
            value: Some(json!("A")),
        };
        assert!(!rule_passes(&row, &rule_same));
    }

    #[test]
    fn filter_lte_gte() {
        let row = make_row(vec![("v", json!(10))]);

        assert!(rule_passes(
            &row,
            &FilterRule {
                field: "v".to_string(),
                operator: "<=".to_string(),
                value: Some(json!(10)),
            }
        ));
        assert!(rule_passes(
            &row,
            &FilterRule {
                field: "v".to_string(),
                operator: ">=".to_string(),
                value: Some(json!(10)),
            }
        ));
        assert!(!rule_passes(
            &row,
            &FilterRule {
                field: "v".to_string(),
                operator: "<".to_string(),
                value: Some(json!(10)),
            }
        ));
    }

    #[test]
    fn sort_asc_default() {
        let mut data = vec![
            make_row(vec![("v", json!(30))]),
            make_row(vec![("v", json!(10))]),
            make_row(vec![("v", json!(20))]),
        ];
        apply_sort(
            &mut data,
            &[SortSpec {
                field: "v".to_string(),
                direction: None, // defaults to asc
            }],
        );
        assert_eq!(get_f64(&data[0], "v"), Some(10.0));
        assert_eq!(get_f64(&data[1], "v"), Some(20.0));
        assert_eq!(get_f64(&data[2], "v"), Some(30.0));
    }

    #[test]
    fn empty_data_aggregation() {
        let data: Vec<Row> = vec![];
        let spec = AggregateSpec {
            dimensions: vec![Dimension::Simple("region".to_string())],
            measures: vec![Measure {
                column: Some("revenue".to_string()),
                aggregation: Some("sum".to_string()),
                name: "total".to_string(),
                expression: None,
            }],
            filters: None,
            sort: None,
            limit: None,
        };

        let result = aggregate(&data, &spec).unwrap();
        assert!(result.is_empty());
    }
}
