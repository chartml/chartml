//! Aggregate stage: compile AggregateSpec → SQL → DataFusion execution.
//!
//! When no explicit `sort` is specified, the stage preserves the insertion
//! order of dimension values from the source data.  It does this by adding
//! a row-number column to the source, including `MIN("__row_num__")` in the
//! aggregate query, ordering the result by that column, and then stripping
//! it from the final output.

use std::collections::HashSet;
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::datatypes::{DataType, SchemaRef};
use chartml_core::error::ChartError;
use chartml_core::spec::AggregateSpec;
use datafusion::common::tree_node::{Transformed, TreeNode, TreeNodeRecursion};
use datafusion::common::DFSchema;
use datafusion::functions::core::expr_fn::nullif;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{cast, Aggregate, Expr, ExprSchemable, LogicalPlan, Operator};
use datafusion::prelude::*;

use crate::sql_builder;
use crate::stages::collect_with_schema;
use crate::statements::run_statement;

/// Name of the synthetic row-number column injected for insertion-order
/// preservation.
const ROW_NUM_COL: &str = "__row_num__";

/// Returns `true` when the spec carries an explicit, non-empty sort clause.
fn has_explicit_sort(spec: &AggregateSpec) -> bool {
    spec.sort.as_ref().is_some_and(|s| !s.is_empty())
}

/// Returns `true` when the spec has dimensions and at least one aggregated
/// measure — i.e. a GROUP BY will actually be emitted.
fn needs_group_by(spec: &AggregateSpec) -> bool {
    !spec.dimensions.is_empty()
        && spec
            .measures
            .iter()
            .any(|m| m.aggregation.is_some() || m.expression.is_some())
}

/// Register a row-numbered view of the source table.
///
/// Creates a new table named `{source}__numbered` with an additional
/// `__row_num__` column that reflects the original row order.
async fn register_numbered_source(
    ctx: &SessionContext,
    source: &str,
) -> Result<String, ChartError> {
    let numbered_name = format!("{}__numbered", source);
    let sql = format!(
        "SELECT *, ROW_NUMBER() OVER () AS \"{}\" FROM {}",
        ROW_NUM_COL, source
    );
    let df = run_statement(ctx, &sql)
        .await
        .map_err(|e| ChartError::DataError(format!("Row-number SQL error: {}", e)))?;
    let (schema, batches) = collect_with_schema(df)
        .await
        .map_err(|e| ChartError::DataError(format!("Row-number collect error: {}", e)))?;

    let mem = datafusion::datasource::MemTable::try_new(schema, vec![batches])
        .map_err(|e| ChartError::DataError(format!("MemTable error: {}", e)))?;
    ctx.register_table(&numbered_name, std::sync::Arc::new(mem))
        .map_err(|e| ChartError::DataError(format!("Register error: {}", e)))?;
    Ok(numbered_name)
}

/// Execute the aggregate stage.
///
/// Generates SQL from the aggregate spec, executes via DataFusion,
/// and registers the result as a new table.
///
/// When the spec contains dimensions, aggregated measures, and no explicit
/// sort, the stage automatically preserves the insertion order of dimension
/// values by injecting a row-number column, aggregating its MIN, sorting
/// by it, and removing it from the final output.
///
/// Returns the name of the output table.
pub async fn execute(
    ctx: &SessionContext,
    current_table: &str,
    spec: &AggregateSpec,
) -> Result<String, ChartError> {
    let preserve_order = !has_explicit_sort(spec) && needs_group_by(spec);
    let output_table = format!("__stage_agg_{}", current_table);

    if preserve_order {
        execute_with_insertion_order(ctx, current_table, spec, &output_table).await
    } else {
        execute_plain(ctx, current_table, spec, &output_table).await
    }
}

/// Standard path: run the aggregate SQL as-is and register the output.
async fn execute_plain(
    ctx: &SessionContext,
    current_table: &str,
    spec: &AggregateSpec,
    output_table: &str,
) -> Result<String, ChartError> {
    let sql = sql_builder::build_aggregate_sql(current_table, spec);
    let (schema, batches) = run_aggregate(ctx, &sql, spec).await?;
    register_batches(ctx, output_table, schema, batches).await
}

/// Insertion-order-preserving path.
///
/// 1. Register a numbered copy of the source table.
/// 2. Build the normal aggregate SQL against the numbered source.
/// 3. Inject `MIN("__row_num__")` into the SELECT and append
///    `ORDER BY MIN("__row_num__")`.
/// 4. Strip the ordering column from the final output.
async fn execute_with_insertion_order(
    ctx: &SessionContext,
    current_table: &str,
    spec: &AggregateSpec,
    output_table: &str,
) -> Result<String, ChartError> {
    // Step 1 — numbered source
    let numbered = register_numbered_source(ctx, current_table).await?;

    // Step 2 — build aggregate SQL against the numbered source
    let base_sql = sql_builder::build_aggregate_sql(&numbered, spec);

    // Step 3 — inject the ordering column and ORDER BY clause.
    // Use the alias in ORDER BY to avoid DataFusion creating a duplicate
    // expression entry for the same MIN(...) aggregate.
    let select_expr = format!("MIN(\"{}\") AS \"{}\"", ROW_NUM_COL, ROW_NUM_COL);
    let order_expr = format!("\"{}\"", ROW_NUM_COL);
    let augmented_sql = inject_insertion_order(&base_sql, &select_expr, &order_expr);

    let (schema, batches) = run_aggregate(ctx, &augmented_sql, spec).await?;

    // Step 4 — strip the __row_num__ column
    let (schema, batches) = strip_column(&schema, &batches, ROW_NUM_COL)?;

    register_batches(ctx, output_table, schema, batches).await
}

/// Inject an insertion-order column into an aggregate SQL statement.
///
/// Adds `order_alias` (e.g. `MIN("__row_num__") AS "__row_num__"`) to the
/// SELECT list and inserts `ORDER BY order_expr` (e.g. `MIN("__row_num__")`)
/// before any LIMIT clause (or at the end if there is none).
fn inject_insertion_order(sql: &str, order_alias: &str, order_expr: &str) -> String {
    // The SQL from build_aggregate_sql always starts with "SELECT\n  ".
    // Insert the order alias as an additional column at the end of the
    // SELECT list, right before the FROM clause.
    //
    // Structure: SELECT\n  col1,\n  col2\nFROM ...[\nGROUP BY ...][\nHAVING ...][\nLIMIT ...]
    let from_pos = match sql.find("\nFROM ") {
        Some(pos) => pos,
        None => return sql.to_string(),
    };

    let mut result = String::with_capacity(sql.len() + order_alias.len() + 64);
    result.push_str(&sql[..from_pos]);
    result.push_str(",\n  ");
    result.push_str(order_alias);

    let rest = &sql[from_pos..];

    // Insert ORDER BY before LIMIT if present, otherwise append at end.
    let order_clause = format!("\nORDER BY {}", order_expr);
    if let Some(limit_pos) = rest.find("\nLIMIT ") {
        result.push_str(&rest[..limit_pos]);
        result.push_str(&order_clause);
        result.push_str(&rest[limit_pos..]);
    } else {
        result.push_str(rest);
        result.push_str(&order_clause);
    }

    result
}

/// Execute an aggregate statement, its divisions made to give ratios.
async fn run_aggregate(
    ctx: &SessionContext,
    sql: &str,
    spec: &AggregateSpec,
) -> Result<(SchemaRef, Vec<RecordBatch>), ChartError> {
    let query = statement(ctx, sql).await?;
    let (state, plan) = query.into_parts();
    let mut input = None;
    let mut divides = false;
    plan.apply(|node| {
        if let LogicalPlan::Aggregate(aggregate) = node {
            input = Some(aggregate.input.as_ref().clone());
        }
        node.apply_expressions(|expr| {
            divides |= expr.exists(|e| Ok(is_division(e)))?;
            Ok(TreeNodeRecursion::Continue)
        })
    })
    .map_err(sql_error)?;
    if !divides {
        return collect(DataFrame::new(state, plan)).await;
    }
    // Measures with no dimensions give a row even when no row reaches them.
    let over_no_rows = match input {
        Some(input) if spec.dimensions.is_empty() => {
            let rows = DataFrame::new(state.clone(), input).count().await;
            rows.map_err(collect_error)? == 0
        }
        _ => false,
    };
    let measures: HashSet<&str> = spec.measures.iter().map(|m| m.name.as_str()).collect();
    let plan = ratios(plan, &measures, over_no_rows).map_err(sql_error)?;
    collect(DataFrame::new(state, plan)).await
}

fn is_division(expr: &Expr) -> bool {
    matches!(expr, Expr::BinaryExpr(binary) if binary.op == Operator::Divide)
}

/// `plan` with the divisions of its measures giving ratios. Whole numbers divide
/// into decimals, with no value for a divisor of 0, where this engine would drop
/// the fraction or fail. Over no rows every divisor of 0 gives no value. What
/// chooses and groups the input rows is left as it is.
fn ratios(
    plan: LogicalPlan,
    measures: &HashSet<&str>,
    over_no_rows: bool,
) -> datafusion::error::Result<LogicalPlan> {
    plan.transform_up(|node| {
        let schema = match node.inputs().first() {
            Some(input) => Arc::clone(input.schema()),
            None => Arc::clone(node.schema()),
        };
        // Other parts of the plan read an expression by its name, which stays.
        let names = NamePreserver::new(&node);
        let divided = |expr: Expr| -> datafusion::error::Result<Transformed<Expr>> {
            let name = names.save(&expr);
            let divided = expr.transform_up(|expr| divide(expr, &schema, over_no_rows))?;
            Ok(divided.update_data(|expr| name.restore(expr)))
        };
        let node = match node {
            LogicalPlan::Aggregate(aggregate) => {
                let aggregated = aggregate
                    .aggr_expr
                    .into_iter()
                    .map(|expr| divided(expr).map(|expr| expr.data))
                    .collect::<datafusion::error::Result<Vec<_>>>()?;
                let aggregate =
                    Aggregate::try_new(aggregate.input, aggregate.group_expr, aggregated)?;
                Transformed::yes(LogicalPlan::Aggregate(aggregate))
            }
            // `HAVING` is the filter on the results of the aggregate.
            LogicalPlan::Filter(ref filter)
                if matches!(filter.input.as_ref(), LogicalPlan::Aggregate(_)) =>
            {
                node.map_expressions(divided)?
            }
            LogicalPlan::Projection(_) => node.map_expressions(|expr| match &expr {
                Expr::Alias(alias) if measures.contains(alias.name.as_str()) => divided(expr),
                _ => Ok(Transformed::no(expr)),
            })?,
            other => Transformed::no(other),
        };
        node.map_data(LogicalPlan::recompute_schema)
    })
    .map(|transformed| transformed.data)
}

/// The division `expr` as [`ratios`] describes it; any other `expr` as it is.
fn divide(
    expr: Expr,
    schema: &DFSchema,
    over_no_rows: bool,
) -> datafusion::error::Result<Transformed<Expr>> {
    let Expr::BinaryExpr(mut binary) = expr else {
        return Ok(Transformed::no(expr));
    };
    if binary.op != Operator::Divide {
        return Ok(Transformed::no(Expr::BinaryExpr(binary)));
    }
    let whole =
        binary.left.get_type(schema)?.is_integer() && binary.right.get_type(schema)?.is_integer();
    if !whole && !over_no_rows {
        return Ok(Transformed::no(Expr::BinaryExpr(binary)));
    }
    if whole {
        binary.left = Box::new(cast(*binary.left, DataType::Float64));
    }
    binary.right = Box::new(nullif(*binary.right, lit(0_i64)));
    Ok(Transformed::yes(Expr::BinaryExpr(binary)))
}

fn sql_error(e: datafusion::error::DataFusionError) -> ChartError {
    ChartError::DataError(format!("Aggregate stage SQL error: {}", e))
}

fn collect_error(e: datafusion::error::DataFusionError) -> ChartError {
    ChartError::DataError(format!("Aggregate stage collect error: {}", e))
}

/// Parse and plan a SQL statement.
async fn statement(ctx: &SessionContext, sql: &str) -> Result<DataFrame, ChartError> {
    run_statement(ctx, sql).await.map_err(sql_error)
}

async fn collect(query: DataFrame) -> Result<(SchemaRef, Vec<RecordBatch>), ChartError> {
    collect_with_schema(query).await.map_err(collect_error)
}

/// Remove a column by name from the schema and every batch.
fn strip_column(
    schema: &SchemaRef,
    batches: &[RecordBatch],
    col_name: &str,
) -> Result<(SchemaRef, Vec<RecordBatch>), ChartError> {
    let idx = schema.index_of(col_name).map_err(|e| {
        ChartError::DataError(format!(
            "Cannot find column '{}' to strip: {}",
            col_name, e
        ))
    })?;
    let mut fields = schema.fields().to_vec();
    fields.remove(idx);
    let schema = std::sync::Arc::new(arrow::datatypes::Schema::new_with_metadata(
        fields,
        schema.metadata().clone(),
    ));
    let batches = batches
        .iter()
        .map(|batch| {
            let mut batch = batch.clone();
            batch.remove_column(idx);
            batch
        })
        .collect();
    Ok((schema, batches))
}

/// Register record batches as a named in-memory table.
async fn register_batches(
    ctx: &SessionContext,
    table_name: &str,
    schema: SchemaRef,
    batches: Vec<RecordBatch>,
) -> Result<String, ChartError> {
    let mem_table = datafusion::datasource::MemTable::try_new(schema, vec![batches])
        .map_err(|e| ChartError::DataError(format!("Aggregate stage MemTable error: {}", e)))?;

    ctx.register_table(table_name, std::sync::Arc::new(mem_table))
        .map_err(|e| ChartError::DataError(format!("Aggregate stage register error: {}", e)))?;

    Ok(table_name.to_string())
}
