//! What a chart shows when its data holds nothing to draw.

use crate::data::DataTable;
use crate::element::{ChartElement, TextAnchor, ViewBox};
use crate::error::ChartError;
use crate::plugin::ChartConfig;
use crate::spec::{FieldRef, FieldRefItem, FieldSpec, MarkEncoding, VisualizeSpec};

/// The words a chart with nothing to show draws.
pub const NO_DATA_TEXT: &str = "No data";

/// The class on the element that holds [`NO_DATA_TEXT`].
pub const NO_DATA_CLASS: &str = "chartml-no-data";

/// The picture a chart with nothing to show draws: "No data", muted and
/// centred, at the size the chart would have had.
pub fn element(config: &ChartConfig) -> ChartElement {
    ChartElement::Svg {
        viewbox: ViewBox::new(0.0, 0.0, config.width, config.height),
        width: Some(config.width),
        height: Some(config.height),
        class: "chartml-chart chartml-empty-chart".to_string(),
        children: vec![ChartElement::Text {
            x: config.width / 2.0,
            y: config.height / 2.0,
            content: NO_DATA_TEXT.to_string(),
            anchor: TextAnchor::Middle,
            dominant_baseline: Some("central".to_string()),
            transform: None,
            font_family: Some(config.theme.label_font_family.clone()),
            font_size: Some(format!("{}px", config.theme.label_font_size)),
            font_weight: None,
            letter_spacing: None,
            text_transform: None,
            fill: Some(config.theme.text_secondary.clone()),
            class: NO_DATA_CLASS.to_string(),
            data: None,
        }],
    }
}

/// The data columns `field` names, the bounds of a range included.
pub(crate) fn field_names(field: Option<&FieldRef>) -> Vec<&str> {
    fn of_spec(spec: &FieldSpec) -> impl Iterator<Item = &str> {
        [&spec.field, &spec.upper, &spec.lower]
            .into_iter()
            .filter_map(|name| name.as_deref())
    }
    match field {
        None => Vec::new(),
        Some(FieldRef::Simple(name)) => vec![name],
        Some(FieldRef::Detailed(spec)) => of_spec(spec).collect(),
        Some(FieldRef::Multiple(items)) => items
            .iter()
            .flat_map(|item| match item {
                FieldRefItem::Simple(name) => vec![name.as_str()],
                FieldRefItem::Detailed(spec) => of_spec(spec).collect(),
            })
            .collect(),
    }
}

/// Which of the `rows` fields a chart plots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plotted {
    /// Every field: a bar, line or area chart.
    Every,
    /// The first field only: a pie or a scatter chart.
    First,
}

/// [`element`] for a chart that plots its `rows` fields against its `columns`
/// field, when no row holds both a category and a value; otherwise `None`. A
/// chart that does not name both has nothing to plot only when it has no rows.
pub fn unplottable(data: &DataTable, config: &ChartConfig, plotted: Plotted) -> Option<ChartElement> {
    let columns = field_names(config.visualize.columns.as_ref());
    let mut values = field_names(config.visualize.rows.as_ref());
    if plotted == Plotted::First {
        values.truncate(1);
    }
    no_plottable_row(data, columns.first().copied(), &values).then(|| element(config))
}

fn no_plottable_row(data: &DataTable, category: Option<&str>, values: &[&str]) -> bool {
    match category {
        Some(category) if !values.is_empty() => !(0..data.num_rows()).any(|row| {
            data.has_value(row, category) && values.iter().any(|value| data.has_value(row, value))
        }),
        _ => data.is_empty(),
    }
}

/// Fails when `visualize` names a column that `data` does not have. Data of
/// which no column is known (no rows, and nothing that names them) passes.
pub fn check_columns(visualize: &VisualizeSpec, data: &DataTable) -> Result<(), ChartError> {
    let columns = data.field_names();
    if columns.is_empty() {
        return Ok(());
    }
    let marks = visualize.marks.as_ref().map(|marks| {
        [&marks.color, &marks.size, &marks.shape, &marks.text]
            .into_iter()
            .flatten()
            .map(|encoding| match encoding {
                MarkEncoding::Simple(name) => name.as_str(),
                MarkEncoding::Detailed(spec) => spec.field.as_str(),
            })
    });
    let named = field_names(visualize.columns.as_ref())
        .into_iter()
        .chain(field_names(visualize.rows.as_ref()))
        .chain(visualize.value.as_deref())
        .chain(visualize.compare_with.as_deref())
        .chain(marks.into_iter().flatten());
    for name in named {
        if !data.has_field(name) {
            return Err(ChartError::DataError(format!(
                "column `{name}` not found; columns are {}",
                columns
                    .iter()
                    .map(|column| format!("`{column}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    Ok(())
}
