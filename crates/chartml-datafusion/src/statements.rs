//! Which SQL statements the transform stages run.
//!
//! A statement is planned, its plan is checked against the list below, and only
//! then executed. Planning on its own changes nothing, whereas
//! `SessionContext::sql` also runs statements such as `CREATE` as it goes.

use datafusion::common::tree_node::TreeNodeRecursion;
use datafusion::error::{DataFusionError, Result};
use datafusion::logical_expr::{DdlStatement, LogicalPlan, WriteOp};
use datafusion::prelude::*;

const ACCEPTED: &str = "The SQL step accepts queries, CREATE VIEW, CREATE TABLE, \
     INSERT INTO, DROP VIEW and DROP TABLE, all on in-memory data. \
     This statement is not one of them.";

/// Plan `sql`, check the plan and execute it.
pub(crate) async fn run_statement(ctx: &SessionContext, sql: &str) -> Result<DataFrame> {
    let plan = ctx.state().create_logical_plan(sql).await?;
    check_statement(&plan)?;
    ctx.execute_logical_plan(plan).await
}

/// Accept a query, or an in-memory setup statement wrapped around queries.
fn check_statement(plan: &LogicalPlan) -> Result<()> {
    match plan {
        LogicalPlan::Ddl(
            DdlStatement::CreateMemoryTable(_)
            | DdlStatement::CreateView(_)
            | DdlStatement::DropTable(_)
            | DdlStatement::DropView(_),
        ) => plan.inputs().into_iter().try_for_each(check_query),
        LogicalPlan::Dml(write) if matches!(write.op, WriteOp::Insert(_)) => {
            check_query(&write.input)
        }
        other => check_query(other),
    }
}

/// Every node of a query, subqueries included, must be a relational operator.
fn check_query(plan: &LogicalPlan) -> Result<()> {
    plan.apply_with_subqueries(|node| match node {
        LogicalPlan::Projection(_)
        | LogicalPlan::Filter(_)
        | LogicalPlan::Window(_)
        | LogicalPlan::Aggregate(_)
        | LogicalPlan::Sort(_)
        | LogicalPlan::Join(_)
        | LogicalPlan::Repartition(_)
        | LogicalPlan::Union(_)
        | LogicalPlan::TableScan(_)
        | LogicalPlan::EmptyRelation(_)
        | LogicalPlan::Subquery(_)
        | LogicalPlan::SubqueryAlias(_)
        | LogicalPlan::Limit(_)
        | LogicalPlan::Values(_)
        | LogicalPlan::Distinct(_)
        | LogicalPlan::Unnest(_)
        | LogicalPlan::RecursiveQuery(_)
        | LogicalPlan::DescribeTable(_) => Ok(TreeNodeRecursion::Continue),
        LogicalPlan::Statement(_)
        | LogicalPlan::Explain(_)
        | LogicalPlan::Analyze(_)
        | LogicalPlan::Extension(_)
        | LogicalPlan::Dml(_)
        | LogicalPlan::Ddl(_)
        | LogicalPlan::Copy(_) => Err(DataFusionError::Plan(ACCEPTED.to_string())),
    })?;
    Ok(())
}
