use chartml_core::element::{paint_class, ChartElement, ElementData, TextAnchor, TextRole, TextStyle, Transform};
use chartml_core::error::ChartError;
use chartml_core::format::NumberFormatter;
pub use chartml_core::format::format_value;
use chartml_core::format::{detect_date_format, reformat_date_label};
use chartml_core::layout::labels::{TEXT_ASCENT_FRACTION, LabelStrategy, LabelStrategyConfig, TextMetrics, measure_text, truncate_label_with_metrics};
use chartml_core::layout::margins::{Margins, X_AXIS_TITLE_ROW};
use chartml_core::plugin::ChartConfig;
use chartml_core::scales::{ScaleBand, ScaleLinear};
use chartml_core::spec::{AnnotationSpec, FieldRef, FieldRefItem, MarkEncoding};
use chartml_core::theme::{GridStyle, Theme};

/// Whether horizontal (constant-y) gridlines should be drawn for the given
/// grid style. Horizontal gridlines are the ones emitted across the plot for
/// y-axis ticks (class `grid-line-y`).
#[inline]
pub fn should_draw_horizontal_grid(style: &GridStyle) -> bool {
    matches!(style, GridStyle::Both | GridStyle::HorizontalOnly)
}

/// Whether vertical (constant-x) gridlines should be drawn for the given
/// grid style. Vertical gridlines are the ones emitted up/down the plot for
/// x-axis ticks (class `grid-line-x`).
#[inline]
pub fn should_draw_vertical_grid(style: &GridStyle) -> bool {
    matches!(style, GridStyle::Both | GridStyle::VerticalOnly)
}

/// Emit an emphasized baseline "zero line" element, if `theme.zero_line` is set
/// AND the numeric domain strictly crosses zero (i.e. `domain.0 < 0 < domain.1`).
///
/// The returned element is positioned in the plot's INNER coordinate space
/// (origin `(0, 0)` at the top-left of the plot area). Callers are responsible
/// for offsetting by `(margins.left, margins.top)` like any other axis element.
///
/// For vertical orientation (the common case: categorical x-axis, numeric y-axis)
/// this emits a horizontal line spanning the full plot width at the pixel y-coord
/// corresponding to data value 0. For horizontal orientation (horizontal bar
/// charts: categorical y-axis, numeric x-axis) it emits a vertical line
/// spanning the full plot height at the pixel x-coord corresponding to value 0.
///
/// Scatter plots (two numeric axes) are intentionally out of scope for this
/// helper — emitting baselines on either/both numeric axes needs more design.
///
/// Returns `None` when:
/// - `theme.zero_line` is `None` (backward-compatible default), or
/// - the domain does not strictly cross zero (e.g. all-positive data anchored at 0).
pub fn emit_zero_line_if_crosses(
    theme: &Theme,
    domain: (f64, f64),
    inner_width: f64,
    inner_height: f64,
    is_horizontal: bool,
) -> Option<ChartElement> {
    let spec = theme.zero_line.as_ref()?;
    // Strictly crosses zero — avoids drawing when data is all-positive and the
    // axis simply starts at 0, which is the most common case.
    if !(domain.0 < 0.0 && domain.1 > 0.0) {
        return None;
    }
    if is_horizontal {
        // Numeric scale runs along x: (domain -> 0..inner_width)
        let scale = ScaleLinear::new(domain, (0.0, inner_width));
        let x = scale.map(0.0);
        Some(ChartElement::Line {
            x1: x,
            y1: 0.0,
            x2: x,
            y2: inner_height,
            stroke: spec.color.clone(),
            stroke_width: Some(spec.width as f64),
            stroke_dasharray: None, opacity: None,
            class: "zero-line".to_string(),
        })
    } else {
        // Numeric scale runs along y: (domain -> inner_height..0)
        let scale = ScaleLinear::new(domain, (inner_height, 0.0));
        let y = scale.map(0.0);
        Some(ChartElement::Line {
            x1: 0.0,
            y1: y,
            x2: inner_width,
            y2: y,
            stroke: spec.color.clone(),
            stroke_width: Some(spec.width as f64),
            stroke_dasharray: None, opacity: None,
            class: "zero-line".to_string(),
        })
    }
}

pub use chartml_core::layout::GridConfig;

/// Grid settings for a cartesian chart: horizontal grid lines on and
/// vertical ones off by default (the JS default), then `style.grid`.
pub fn cartesian_grid(config: &ChartConfig) -> GridConfig {
    GridConfig::from_config_with_defaults(config, false, true)
}

/// Parameters for generating an x-axis with band-based labels.
pub struct XAxisParams<'a> {
    pub labels: &'a [String],
    pub display_label_overrides: Option<&'a [String]>,
    pub range: (f64, f64),
    pub y_position: f64,
    pub available_width: f64,
    pub x_format: Option<&'a str>,
    pub chart_height: Option<f64>,
    pub grid: &'a GridConfig,
    pub axis_label: Option<&'a str>,
    pub theme: &'a Theme,
    /// Space between the SVG's left edge and `range.0`: how far a rotated
    /// label may reach left of the plot before it leaves the SVG.
    pub margin_left: f64,
    /// Space between the x axis line and the SVG's bottom edge: how far
    /// rotated labels may descend below the axis.
    pub margin_bottom: f64,
}

/// Parameters for generating a numeric y-axis.
pub struct YAxisNumericParams<'a> {
    pub domain: (f64, f64),
    pub range: (f64, f64),
    pub x_position: f64,
    pub fmt: Option<&'a str>,
    pub tick_count: usize,
    pub chart_width: Option<f64>,
    pub grid: &'a GridConfig,
    pub axis_label: Option<&'a str>,
    pub theme: &'a Theme,
}

/// Extract axis min/max bounds from the spec.
/// Adaptive bar padding matching JS d3CartesianChart.js behavior.
/// More bars = less padding to prevent overlap; fewer bars = more padding.
pub fn adaptive_bar_padding(num_categories: usize) -> f64 {
    if num_categories <= 6 {
        0.2
    } else if num_categories <= 12 {
        0.15
    } else if num_categories <= 20 {
        0.1
    } else {
        0.05
    }
}

/// A y axis's `min`, `max` and `nice` settings (`axes.left` / `axes.right`).
#[derive(Debug, Clone, Copy, Default)]
pub struct YAxisBounds {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub nice: Option<bool>,
}

fn axis_bounds(axis: Option<&chartml_core::spec::AxisSpec>) -> YAxisBounds {
    axis.map_or_else(YAxisBounds::default, |a| YAxisBounds { min: a.min, max: a.max, nice: a.nice })
}

/// The left axis's settings (`axes.left`, also written `axes.rows`).
pub fn get_y_axis_bounds(config: &ChartConfig) -> YAxisBounds {
    axis_bounds(config.visualize.axes.as_ref().and_then(|a| a.left.as_ref()))
}

/// The right axis's settings (`axes.right`).
pub fn get_right_axis_bounds(config: &ChartConfig) -> YAxisBounds {
    axis_bounds(config.visualize.axes.as_ref().and_then(|a| a.right.as_ref()))
}

/// The domain of a numeric y axis for data spanning `data_min..=data_max`:
/// the data's extent anchored at zero (an all-non-positive maximum falls
/// back to 1), each bound replaced by the user's when set, then rounded to
/// nice values when `nice` says so. `nice` defaults to true only when the
/// user set neither bound, so a bound the user chose is drawn as given
/// unless they also ask for `nice: true`. The one derivation bar, line and
/// area charts share, for the margin estimate and the drawn axis alike.
pub fn y_axis_domain(data_min: f64, data_max: f64, bounds: YAxisBounds) -> (f64, f64) {
    let min = bounds.min.unwrap_or(if data_min < 0.0 { data_min } else { 0.0 });
    let max = bounds.max.unwrap_or(if data_max <= 0.0 { 1.0 } else { data_max });
    if bounds.nice.unwrap_or(bounds.min.is_none() && bounds.max.is_none()) {
        nice_domain(min, max, 5)
    } else {
        (min, max)
    }
}

/// Get dataLabels config from the rows field spec.
pub fn get_data_labels_config(config: &ChartConfig) -> Option<&chartml_core::spec::DataLabelsSpec> {
    match &config.visualize.rows {
        Some(chartml_core::spec::FieldRef::Detailed(spec)) => spec.data_labels.as_ref(),
        _ => None,
    }
}

/// Extract the field name from a FieldRef (Simple, Detailed, or Multiple).
///
/// Errors if the resolved spec is a range-mark (which has no single `field`
/// name) — callers that may encounter range marks should branch on `mark`
/// themselves before calling this.
pub fn get_field_name(field_ref: &Option<FieldRef>) -> Result<String, ChartError> {
    fn field_or_err(spec: &chartml_core::spec::FieldSpec) -> Result<String, ChartError> {
        spec.field
            .clone()
            .ok_or_else(|| ChartError::MissingField("rows/columns field (range-mark spec has no `field`)".into()))
    }
    match field_ref {
        Some(FieldRef::Simple(name)) => Ok(name.clone()),
        Some(FieldRef::Detailed(spec)) => field_or_err(spec),
        Some(FieldRef::Multiple(items)) => match items.first() {
            Some(FieldRefItem::Simple(name)) => Ok(name.clone()),
            Some(FieldRefItem::Detailed(spec)) => field_or_err(spec),
            None => Err(ChartError::MissingField("rows/columns field".into())),
        },
        None => Err(ChartError::MissingField("rows/columns field".into())),
    }
}

/// Extract color/series field from marks.
pub fn get_color_field(config: &ChartConfig) -> Option<String> {
    config
        .visualize
        .marks
        .as_ref()?
        .color
        .as_ref()
        .map(|enc| match enc {
            MarkEncoding::Simple(name) => name.clone(),
            MarkEncoding::Detailed(spec) => spec.field.clone(),
        })
}

/// Extract the y-axis (rows/left) format string from the spec.
pub fn get_y_format(config: &ChartConfig) -> Option<String> {
    config.visualize.axes.as_ref().and_then(|axes| {
        axes.left.as_ref().and_then(|a| a.format.clone())
    })
}

/// Extract the x-axis (columns) format string from the spec.
pub fn get_x_format(config: &ChartConfig) -> Option<String> {
    config.visualize.axes.as_ref().and_then(|axes| {
        axes.x.as_ref().and_then(|a| a.format.clone())
    })
}

/// Format a tick label with SI suffix abbreviation when values are large.
///
/// When `tick_step` is \>= 1_000_000_000 uses "B" suffix, \>= 1_000_000 uses "M",
/// \>= 1_000 uses "K". The value is divided by the magnitude before formatting
/// with the given format string, and the suffix is appended after the formatted
/// number. Trailing ".0" or unnecessary decimals are cleaned up so that e.g.
/// "$1.0B" becomes "$1B".
///
/// This is only applied when an explicit format string is provided AND the tick
/// step indicates large magnitude. For tick labels without an explicit format,
/// the standard `format_tick_value` is used unchanged.
fn format_tick_value_si(value: f64, tick_step: f64, fmt: &str) -> String {
    let (divisor, suffix) = if tick_step >= 1_000_000_000.0 {
        (1_000_000_000.0, "B")
    } else if tick_step >= 1_000_000.0 {
        (1_000_000.0, "M")
    } else if tick_step >= 1_000.0 {
        (1_000.0, "K")
    } else {
        // No abbreviation needed — use standard format_value
        return format_value(value, Some(fmt));
    };

    let scaled = value / divisor;

    // Build a modified format string: strip comma grouping since abbreviated
    // values are small (e.g. 1, 2, 3) and commas are meaningless.
    let fmt_no_comma = fmt.replace(',', "");
    let formatted = NumberFormatter::new(&fmt_no_comma).format(scaled);

    // Clean up unnecessary trailing decimals: "$1.0" -> "$1", "$2.00" -> "$2"
    // but preserve meaningful decimals like "$1.5" or "$3.52".
    let cleaned = strip_trailing_zero_decimals(&formatted);

    format!("{}{}", cleaned, suffix)
}

/// Strip trailing ".0", ".00", etc. from a formatted number string.
/// Handles currency prefixes/signs: finds the decimal point in the numeric
/// portion and removes it if all digits after it are zeros.
fn strip_trailing_zero_decimals(s: &str) -> String {
    // Find the position of the decimal point
    if let Some(dot_pos) = s.rfind('.') {
        // Check if everything after the dot is zeros
        let after_dot = &s[dot_pos + 1..];
        if !after_dot.is_empty() && after_dot.chars().all(|c| c == '0') {
            return s[..dot_pos].to_string();
        }
    }
    s.to_string()
}

/// Format a numeric value for use as an axis tick label.
///
/// This implements D3's automatic tick formatting: plain number notation with
/// appropriate decimal precision derived from the tick step, and comma separators
/// for large numbers. The user's format string (e.g. ".1%", ".3~s", "$,.0f") is
/// intentionally NOT applied — D3's `scale.tickFormat()` with no specifier uses
/// `",f"` with precision from `precisionFixed(tickStep)`.
///
/// `tick_step` is the distance between consecutive ticks (e.g. 50000 for ticks
/// [0, 50000, 100000, ...] or 0.01 for ticks [0.00, 0.01, 0.02, ...]).
pub fn format_tick_value(value: f64, tick_step: f64) -> String {
    // D3's precisionFixed(step): max(0, -floor(log10(abs(step))))
    let precision = if tick_step.abs() < 1e-15 {
        0usize
    } else {
        let p = -(tick_step.abs().log10().floor()) as i64;
        p.max(0) as usize
    };

    // Format with the computed precision
    let formatted = format!("{:.prec$}", value, prec = precision);

    // Insert comma separators into the integer part
    // Split on decimal point
    let (int_part, dec_part) = if let Some(dot_pos) = formatted.find('.') {
        (&formatted[..dot_pos], Some(&formatted[dot_pos..]))
    } else {
        (formatted.as_str(), None)
    };

    // Handle negative sign
    let (sign, digits) = if let Some(stripped) = int_part.strip_prefix('-') {
        ("-", stripped)
    } else {
        ("", int_part)
    };

    let with_commas = insert_commas_str(digits);

    match dec_part {
        Some(dec) => format!("{}{}{}", sign, with_commas, dec),
        None => format!("{}{}", sign, with_commas),
    }
}

/// Insert commas into a string of digits (no sign).
fn insert_commas_str(digits: &str) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut result = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(ch);
    }
    result
}

/// Compute the tick step from a slice of ticks, falling back to domain range.
///
/// Prefers the difference between the first two ticks (most reliable). If the
/// ticks slice has fewer than 2 entries, falls back to the domain extent.
fn compute_tick_step(ticks: &[f64], domain: (f64, f64)) -> f64 {
    if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        (domain.1 - domain.0).abs().max(1.0)
    }
}

/// Format labels for display, applying the same date reformatting that
/// `generate_x_axis` will use at render time. Call this before
/// `LabelStrategy::determine()` so the margin estimation uses the same
/// strings that will actually be rendered.
pub fn format_display_labels(
    raw_labels: &[String],
    x_format: Option<&str>,
) -> Vec<String> {
    if let Some(fmt) = x_format {
        raw_labels.iter().map(|l| reformat_date_label(l, fmt)).collect()
    } else if let Some(detected_fmt) = detect_date_format(raw_labels) {
        raw_labels.iter().map(|l| reformat_date_label(l, &detected_fmt)).collect()
    } else {
        raw_labels.to_vec()
    }
}

/// The longest a `-45°`, end-anchored tick label may be (px of text) and
/// stay inside the SVG.
///
/// The label's baseline starts `ROTATED_LABEL_OFFSET` below the axis line and
/// runs up and to the right to its anchor, so the text reaches
/// `(length + ascent)·cos45°` left of the anchor and
/// `ROTATED_LABEL_OFFSET + (length + descent)·sin45°` below the axis
/// line. `room_left` is the space from the SVG's left edge to the anchor,
/// `room_below` the space from the axis line to the SVG's bottom edge; with an
/// x axis title, its row stays clear of the labels too.
fn rotated_label_max_length(
    room_left: f64,
    room_below: f64,
    has_axis_title: bool,
    metrics: &TextMetrics,
) -> f64 {
    let font = metrics.font_size_px;
    // sin 45° = cos 45°.
    let diag = std::f64::consts::FRAC_1_SQRT_2;
    let title_row = if has_axis_title { X_AXIS_TITLE_ROW } else { 0.0 };
    let by_left = (room_left - ROTATED_LABEL_EDGE_PAD - TEXT_ASCENT_FRACTION * font * diag) / diag;
    let by_bottom = (room_below - title_row - ROTATED_LABEL_OFFSET - ROTATED_LABEL_EDGE_PAD
        - (1.0 - TEXT_ASCENT_FRACTION) * font * diag)
        / diag;
    by_left.min(by_bottom).max(0.0)
}

/// The room below the axis line a rotated label `length` long needs: the
/// inverse of [`rotated_label_max_length`]'s bottom limit.
fn room_below_rotated_label(length: f64, has_axis_title: bool, metrics: &TextMetrics) -> f64 {
    let diag = std::f64::consts::FRAC_1_SQRT_2;
    let title_row = if has_axis_title { X_AXIS_TITLE_ROW } else { 0.0 };
    title_row + ROTATED_LABEL_OFFSET + ROTATED_LABEL_EDGE_PAD
        + ((1.0 - TEXT_ASCENT_FRACTION) * metrics.font_size_px + length) * diag
        // So that rounding does not cut a label of exactly this length.
        + 1e-6
}

/// How x labels are measured when choosing their angle and which to show.
fn x_label_config(theme: &Theme) -> LabelStrategyConfig {
    LabelStrategyConfig {
        text_metrics: TextMetrics::from_theme_axis_label(theme),
        ..LabelStrategyConfig::default()
    }
}

/// Whether the rotated label at `index` is drawn.
fn rotated_label_is_shown(index: usize, skip_factor: Option<usize>) -> bool {
    skip_factor.is_none_or(|factor| index.is_multiple_of(factor))
}

/// The room to keep below the x axis for labels that will be rotated in a plot
/// `plot_width` wide; zero when they will not be.
pub(crate) fn rotated_label_margin(labels: &[String], plot_width: f64, theme: &Theme) -> f64 {
    match LabelStrategy::determine(labels, plot_width, &x_label_config(theme)) {
        LabelStrategy::Rotated { margin, .. } => margin,
        _ => 0.0,
    }
}

/// Whether labels turned in a plot `plot_width` wide would be cut with
/// `margin_bottom` between the x axis line and the SVG's bottom edge.
pub(crate) fn rotated_labels_are_cut(
    labels: &[String],
    plot_width: f64,
    margin_bottom: f64,
    has_axis_title: bool,
    theme: &Theme,
) -> bool {
    let config = x_label_config(theme);
    let LabelStrategy::Rotated { skip_factor, .. } =
        LabelStrategy::determine(labels, plot_width, &config)
    else {
        return false;
    };
    let longest = rotated_label_max_length(f64::INFINITY, margin_bottom, has_axis_title, &config.text_metrics);
    labels
        .iter()
        .enumerate()
        .filter(|(i, _)| rotated_label_is_shown(*i, skip_factor))
        .any(|(_, label)| measure_text(label, &config.text_metrics) > longest)
}

/// The fewest characters of a name, before its ellipsis, that still tell the
/// reader which one it is.
const SHORTEST_NAME_CHARS: usize = 4;

/// The bottom margin, legend aside, that holds every rotated label cut to
/// [`SHORTEST_NAME_CHARS`]; zero when the labels stay level in a plot
/// `plot_width` wide.
pub(crate) fn shortest_names_margin(labels: &[String], plot_width: f64, has_axis_title: bool, theme: &Theme) -> f64 {
    let config = x_label_config(theme);
    if !matches!(LabelStrategy::determine(labels, plot_width, &config), LabelStrategy::Rotated { .. }) {
        return 0.0;
    }
    let metrics = config.text_metrics;
    let longest = labels
        .iter()
        .map(|label| {
            let short = if label.chars().count() > SHORTEST_NAME_CHARS {
                format!("{}\u{2026}", label.chars().take(SHORTEST_NAME_CHARS).collect::<String>())
            } else {
                label.clone()
            };
            measure_text(&short, &metrics)
        })
        .fold(0.0_f64, f64::max);
    room_below_rotated_label(longest, has_axis_title, &metrics)
}

/// What [`make_room_for_rotated_labels`] needs to know about an x axis.
pub(crate) struct RotatedLabels<'a> {
    pub chart_width: f64,
    /// The band keys the ticks are placed by.
    pub categories: &'a [String],
    /// The text shown at each tick, as [`format_display_labels`] gives it.
    pub labels: &'a [String],
    /// Space between the x axis line and the SVG's bottom edge.
    pub margin_bottom: f64,
    pub has_axis_title: bool,
    pub max_left_margin: f64,
    pub theme: &'a Theme,
}

/// A rotated label runs down and to the left of its tick, so the first ticks
/// have the least room. Widens the left margin until every shown label is as
/// long as the bottom margin allows, up to `max_left_margin`; a chart whose
/// labels already are keeps its margin.
///
/// Returns the plot width the labels are to be chosen for: the width before
/// widening, so that a narrower plot cannot change which labels show or their
/// angle.
pub(crate) fn make_room_for_rotated_labels(margins: &mut Margins, axis: &RotatedLabels) -> f64 {
    let plot_width = margins.inner_width(axis.chart_width);
    let config = x_label_config(axis.theme);
    let metrics = config.text_metrics.clone();
    let LabelStrategy::Rotated { skip_factor, .. } =
        LabelStrategy::determine(axis.labels, plot_width, &config)
    else {
        return plot_width;
    };
    let longest = rotated_label_max_length(f64::INFINITY, axis.margin_bottom, axis.has_axis_title, &metrics);
    // Where each tick is as a share of the plot width.
    let band = ScaleBand::new(axis.categories.to_vec(), (0.0, 1.0));
    let diag = std::f64::consts::FRAC_1_SQRT_2;
    let needed = axis
        .categories
        .iter()
        .zip(axis.labels)
        .enumerate()
        .filter(|(i, _)| rotated_label_is_shown(*i, skip_factor))
        .filter_map(|(_, (category, label))| {
            let share = band.map(category)? + band.bandwidth() / 2.0;
            let length = measure_text(label, &metrics).min(longest);
            // Inverts `rotated_label_max_length`'s left limit; the last term
            // keeps rounding from cutting a label that exactly fits.
            let room = length * diag + ROTATED_LABEL_EDGE_PAD
                + TEXT_ASCENT_FRACTION * metrics.font_size_px * diag + 1e-6;
            // room <= left + share * (chart_width - left - right)
            Some((room - share * (axis.chart_width - margins.right)) / (1.0 - share))
        })
        .fold(0.0_f64, f64::max);
    let widest = axis.max_left_margin.min(margins.left + plot_width * MOST_OF_PLOT_GIVEN_TO_LABELS);
    margins.left = margins.left.max(needed.min(widest));
    plot_width
}

/// The most of the plot width the left margin takes to hold rotated labels.
const MOST_OF_PLOT_GIVEN_TO_LABELS: f64 = 0.25;

/// Gap between the x axis line and a rotated label's anchor.
const ROTATED_LABEL_OFFSET: f64 = 10.0;
/// Space kept between a rotated label and the SVG's edge.
const ROTATED_LABEL_EDGE_PAD: f64 = 2.0;
/// Room kept under the x axis title's baseline for its descenders.
const AXIS_TITLE_DESCENT: f64 = 4.0;

/// Result of x-axis generation, including the computed label strategy.
pub struct XAxisResult {
    pub elements: Vec<ChartElement>,
}

/// Generate x-axis elements with smart label handling.
/// Applies LabelStrategy (horizontal/rotated/truncated/sampled) based on available space.
/// Auto-detects date labels and reformats them if no explicit format is provided.
pub fn generate_x_axis(params: &XAxisParams) -> XAxisResult {
    generate_x_axis_with_display(params)
}

/// Generate x-axis with optional separate display labels.
/// `labels` are used for ScaleBand positioning (must be unique).
/// `display_label_overrides`, when Some, provides the text to show (may contain duplicates).
pub fn generate_x_axis_with_display(
    params: &XAxisParams,
) -> XAxisResult {
    let band_keys = params.labels;
    let display_label_overrides = params.display_label_overrides;
    let range = params.range;
    let y_position = params.y_position;
    let available_width = params.available_width;
    let x_format = params.x_format;
    let chart_height = params.chart_height;
    let grid = params.grid;
    let axis_label = params.axis_label;
    let theme = params.theme;
    let band = ScaleBand::new(band_keys.to_vec(), range);
    let bandwidth = band.bandwidth();

    // Use display overrides if provided, otherwise use band_keys as labels
    let raw_labels: &[String] = display_label_overrides.unwrap_or(band_keys);

    // Step 1: Format labels (date detection or explicit format)
    let display_labels = format_display_labels(raw_labels, x_format);

    // Step 2: Determine label strategy — measured under the theme's axis
    // label metrics so rotation, skip factors, and truncation all see the
    // actual rendered width of the tick text.
    let label_config = x_label_config(theme);
    let strategy = LabelStrategy::determine(&display_labels, available_width, &label_config);

    let mut elements = Vec::new();
    // Margin for rotated labels is pre-computed via MarginConfig.x_label_strategy_margin

    // Axis line
    elements.push(ChartElement::Line {
        x1: range.0,
        y1: y_position,
        x2: range.1,
        y2: y_position,
        stroke: theme.axis_line.clone(),
        stroke_width: Some(theme.axis_line_weight as f64),
        stroke_dasharray: None, opacity: None,
        class: "axis-line".to_string(),
    });

    // Vertical grid lines (if grid.show_x and chart_height provided)
    if grid.show_x && should_draw_vertical_grid(&theme.grid_style) {
        if let Some(ch) = chart_height {
            for band_key in band_keys.iter() {
                let x = match band.map(band_key) {
                    Some(x) => x + bandwidth / 2.0,
                    None => continue,
                };
                elements.push(ChartElement::Line {
                    x1: x, y1: y_position, x2: x, y2: y_position - ch,
                    stroke: grid.color.clone(), stroke_width: Some(theme.grid_line_weight as f64),
                    stroke_dasharray: grid.dash_array.clone(), opacity: grid.opacity,
                    class: paint_class("grid-line grid-line-x", grid.explicit_color),
                });
            }
        }
    }

    // Step 3: Apply strategy
    match &strategy {
        LabelStrategy::Horizontal => {
            // no extra margin needed
            for (i, label) in display_labels.iter().enumerate() {
                let orig_label = &band_keys[i];
                let x = match band.map(orig_label) {
                    Some(x) => x + bandwidth / 2.0,
                    None => continue,
                };
                // Tick mark
                elements.push(ChartElement::Line {
                    x1: x, y1: y_position, x2: x, y2: y_position + 5.0,
                    stroke: theme.tick.clone(), stroke_width: Some(theme.axis_line_weight as f64),
                    stroke_dasharray: None, opacity: None, class: "tick".to_string(),
                });
                // Label
                let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
                elements.push(ChartElement::Text {
                    x, y: y_position + 18.0,
                    content: label.clone(),
                    anchor: TextAnchor::Middle,
                    dominant_baseline: None,
                    transform: None,
                    font_family: ts.font_family,
                    font_size: ts.font_size,
                    font_weight: ts.font_weight,
                    letter_spacing: ts.letter_spacing,
                    text_transform: ts.text_transform,
                    fill: Some(theme.axis_text_color().to_string()),
                    class: paint_class("tick-label axis-label", theme.axis_label_color.is_some()),
                    data: None,
                });
            }
        }

        LabelStrategy::Rotated { margin: _, skip_factor } => {
            // rotation margin handled by MarginConfig
            let cut = |i: usize, x: f64, label: &str| {
                rotated_label_is_shown(i, *skip_factor).then(|| {
                    let max_length = rotated_label_max_length(
                        x + params.margin_left,
                        params.margin_bottom,
                        axis_label.is_some(),
                        &label_config.text_metrics,
                    );
                    truncate_label_with_metrics(label, max_length, &label_config.text_metrics)
                })
            };
            // Where not even one letter and its ellipsis fit, the axis draws no
            // names at all.
            let names_fit = display_labels.iter().enumerate().all(|(i, label)| {
                band.map(&band_keys[i])
                    .and_then(|x| cut(i, x + bandwidth / 2.0, label))
                    .is_none_or(|shown| shown != "\u{2026}" || *label == shown)
            });

            for (i, label) in display_labels.iter().enumerate() {
                let orig_label = &band_keys[i];
                let x = match band.map(orig_label) {
                    Some(x) => x + bandwidth / 2.0,
                    None => continue,
                };
                // Tick mark (always shown)
                elements.push(ChartElement::Line {
                    x1: x, y1: y_position, x2: x, y2: y_position + 5.0,
                    stroke: theme.tick.clone(), stroke_width: Some(theme.axis_line_weight as f64),
                    stroke_dasharray: None, opacity: None, class: "tick".to_string(),
                });
                // Label -- skip if skip_factor says so
                if let Some(shown) = cut(i, x, label).filter(|_| names_fit) {
                    // A rotated label runs from its anchor down and to the
                    // left. It keeps its full text while that fits inside the
                    // SVG; a longer one is cut with an ellipsis (the full text
                    // stays as its <title>) so it never leaves the SVG.
                    let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
                    let text = ChartElement::Text {
                        x, y: y_position + 10.0,
                        content: shown.clone(),
                        anchor: TextAnchor::End,
                        dominant_baseline: None,
                        transform: Some(Transform::Rotate(-45.0, x, y_position + 10.0)),
                        font_family: ts.font_family,
                        font_size: ts.font_size,
                        font_weight: ts.font_weight,
                        letter_spacing: ts.letter_spacing,
                        text_transform: ts.text_transform,
                        fill: Some(theme.axis_text_color().to_string()),
                        class: paint_class("tick-label axis-label", theme.axis_label_color.is_some()),
                        data: None,
                    };
                    push_tick_label(&mut elements, text, &shown, label);
                }
            }
        }

        LabelStrategy::Truncated { max_width } => {
            // no extra margin needed
            for (i, label) in display_labels.iter().enumerate() {
                let orig_label = &band_keys[i];
                let x = match band.map(orig_label) {
                    Some(x) => x + bandwidth / 2.0,
                    None => continue,
                };
                elements.push(ChartElement::Line {
                    x1: x, y1: y_position, x2: x, y2: y_position + 5.0,
                    stroke: theme.tick.clone(), stroke_width: Some(theme.axis_line_weight as f64),
                    stroke_dasharray: None, opacity: None, class: "tick".to_string(),
                });
                let truncated = truncate_label_with_metrics(label, *max_width, &TextMetrics::from_theme_axis_label(theme));
                let is_truncated = truncated != *label;
                let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
                elements.push(ChartElement::Text {
                    x, y: y_position + 18.0,
                    content: truncated,
                    anchor: TextAnchor::Middle,
                    dominant_baseline: None,
                    transform: None,
                    font_family: ts.font_family,
                    font_size: ts.font_size,
                    font_weight: ts.font_weight,
                    letter_spacing: ts.letter_spacing,
                    text_transform: ts.text_transform,
                    fill: Some(theme.axis_text_color().to_string()),
                    class: paint_class("tick-label axis-label", theme.axis_label_color.is_some()),
                    data: if is_truncated {
                        Some(ElementData::new(label.clone(), ""))
                    } else {
                        None
                    },
                });
            }
        }

        LabelStrategy::Sampled { indices } => {
            // Compute available space per sampled label for truncation
            let sampled_count = indices.len();
            let available_per_sampled = if sampled_count > 0 {
                available_width / sampled_count as f64
            } else {
                available_width
            };
            let sampled_max_width = available_per_sampled - 10.0; // 10px spacing

            for (i, label) in display_labels.iter().enumerate() {
                let orig_label = &band_keys[i];
                let x = match band.map(orig_label) {
                    Some(x) => x + bandwidth / 2.0,
                    None => continue,
                };
                // Tick mark for all
                elements.push(ChartElement::Line {
                    x1: x, y1: y_position, x2: x, y2: y_position + 5.0,
                    stroke: theme.tick.clone(), stroke_width: Some(theme.axis_line_weight as f64),
                    stroke_dasharray: None, opacity: None, class: "tick".to_string(),
                });
                // Label only for sampled indices, with truncation if needed
                if indices.contains(&i) {
                    let display_text = if sampled_max_width > 0.0 {
                        truncate_label_with_metrics(label, sampled_max_width, &TextMetrics::from_theme_axis_label(theme))
                    } else {
                        label.clone()
                    };
                    let is_truncated = display_text != *label;
                    let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
                    elements.push(ChartElement::Text {
                        x, y: y_position + 18.0,
                        content: display_text,
                        anchor: TextAnchor::Middle,
                        dominant_baseline: None,
                        transform: None,
                        font_family: ts.font_family,
                        font_size: ts.font_size,
                        font_weight: ts.font_weight,
                        letter_spacing: ts.letter_spacing,
                        text_transform: ts.text_transform,
                        fill: Some(theme.axis_text_color().to_string()),
                        class: paint_class("tick-label axis-label", theme.axis_label_color.is_some()),
                        data: if is_truncated {
                            Some(ElementData::new(label.clone(), ""))
                        } else {
                            None
                        },
                    });
                }
            }
        }
    }

    // Axis label (centered below the tick labels)
    if let Some(label_text) = axis_label {
        let mid_x = (range.0 + range.1) / 2.0;
        // Position below the tick labels: y_position + tick offset + label height + gap.
        // Rotated labels descend past the base offset; their strategy margin
        // reserves exactly that extra space, so the title shifts down with it.
        let strategy_margin = match &strategy {
            LabelStrategy::Rotated { margin, .. } => *margin,
            _ => 0.0,
        };
        // A crowded chart grants less than that: the title then sits at the
        // bottom of the room below the axis.
        let label_y = (y_position + 38.0 + strategy_margin)
            .min(y_position + params.margin_bottom - AXIS_TITLE_DESCENT);
        let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
        elements.push(ChartElement::Text {
            x: mid_x,
            y: label_y,
            content: label_text.to_string(),
            anchor: TextAnchor::Middle,
            dominant_baseline: None,
            transform: None,
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("axis-label", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    XAxisResult { elements }
}

/// Adds a tick label. One drawn cut carries its full text as hover text.
fn push_tick_label(elements: &mut Vec<ChartElement>, text: ChartElement, shown: &str, full: &str) {
    if shown == full {
        elements.push(text);
    } else {
        elements.push(ChartElement::Group {
            class: "tick-label-shortened".to_string(),
            transform: None,
            children: vec![text, ChartElement::Title { content: full.to_string() }],
        });
    }
}

/// Room between a category name at the left and the axis line.
pub(crate) const CATEGORY_NAME_OFFSET: f64 = 8.0;

/// Generate y-axis with optional separate display labels.
/// `band_keys` are used for ScaleBand positioning (must be unique).
/// `display_label_overrides`, when Some, provides the text to show (may contain duplicates).
pub fn generate_y_axis_with_display(
    band_keys: &[String],
    display_label_overrides: Option<&[String]>,
    range: (f64, f64),
    x_position: f64,
    max_name_width: f64,
    theme: &Theme,
) -> Vec<ChartElement> {
    let band = ScaleBand::new(band_keys.to_vec(), range);
    let metrics = TextMetrics::from_theme_axis_label(theme);
    let bandwidth = band.bandwidth();
    let mut elements = Vec::new();

    let display_labels: &[String] = display_label_overrides.unwrap_or(band_keys);

    // Axis line
    elements.push(ChartElement::Line {
        x1: x_position,
        y1: range.0.min(range.1),
        x2: x_position,
        y2: range.0.max(range.1),
        stroke: theme.axis_line.clone(),
        stroke_width: Some(theme.axis_line_weight as f64),
        stroke_dasharray: None, opacity: None,
        class: "axis-line".to_string(),
    });

    for (i, band_key) in band_keys.iter().enumerate() {
        let y = match band.map(band_key) {
            Some(y) => y + bandwidth / 2.0,
            None => continue,
        };

        // Tick mark
        elements.push(ChartElement::Line {
            x1: x_position - 5.0,
            y1: y,
            x2: x_position,
            y2: y,
            stroke: theme.tick.clone(),
            stroke_width: Some(theme.axis_line_weight as f64),
            stroke_dasharray: None, opacity: None,
            class: "tick".to_string(),
        });

        // Label
        let label = &display_labels[i];
        let shown = truncate_label_with_metrics(label, max_name_width, &metrics);
        let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
        let text = ChartElement::Text {
            x: x_position - CATEGORY_NAME_OFFSET,
            y,
            content: shown.clone(),
            anchor: TextAnchor::End,
            dominant_baseline: Some("middle".to_string()),
            transform: None,
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("tick-label axis-label", theme.axis_label_color.is_some()),
            data: None,
        };
        push_tick_label(&mut elements, text, &shown, label);
    }

    elements
}

/// A numeric y axis tick's label: an explicit format with SI abbreviation for
/// large values, else D3-style auto-formatting at the axis's tick step.
fn y_tick_label(value: f64, fmt: Option<&str>, tick_step: f64) -> String {
    match fmt {
        Some(f) => format_tick_value_si(value, tick_step, f),
        None => format_tick_value(value, tick_step),
    }
}

/// The labels a numeric y axis over `domain` draws at five ticks (a short
/// plot draws fewer, never wider ones). Callers measure these to give the left margin room for the widest
/// label actually drawn (an axis shows `0.5` and `1.0` where the domain's
/// ends alone would be `0` and `3`).
pub fn y_axis_tick_labels(domain: (f64, f64), fmt: Option<&str>) -> Vec<String> {
    let ticks = d3_ticks(domain.0, domain.1, 5);
    let tick_step = compute_tick_step(&ticks, domain);
    ticks.iter().map(|v| y_tick_label(*v, fmt, tick_step)).collect()
}

/// How many ticks a numeric y axis aims for: 5, or fewer when the axis is too
/// short to give each label two lines of its font size, so tick labels of a
/// short plot (a small chart, or one with a title band) never touch.
fn y_tick_target(range: (f64, f64), theme: &Theme) -> usize {
    let length = (range.0 - range.1).abs();
    let per_tick = 2.0 * TextMetrics::from_theme_tick_value(theme).font_size_px;
    ((length / per_tick).floor() as usize).clamp(2, 5)
}

/// Generate y-axis elements for numeric data (used by bar, line, and area charts).
/// Grid lines are controlled by `grid` config and `chart_width`.
pub fn generate_y_axis_numeric(
    params: &YAxisNumericParams,
) -> Vec<ChartElement> {
    let domain = params.domain;
    let range = params.range;
    let x_position = params.x_position;
    let fmt = params.fmt;
    let tick_count = params.tick_count;
    let chart_width = params.chart_width;
    let grid = params.grid;
    let axis_label = params.axis_label;
    let theme = params.theme;
    let scale = ScaleLinear::new(domain, range);
    // Match JS: d3.axisLeft(yLeft).ticks(5) — a count of 5 regardless of the
    // tick_count param, fewer only when 5 would not leave the labels room.
    let _ = tick_count;
    let ticks = d3_ticks(domain.0, domain.1, y_tick_target(range, theme));
    // Compute the tick step for automatic formatting (D3's tickStep)
    let tick_step = compute_tick_step(&ticks, domain);
    let mut elements = Vec::new();

    // Axis line
    elements.push(ChartElement::Line {
        x1: x_position,
        y1: range.0.min(range.1),
        x2: x_position,
        y2: range.0.max(range.1),
        stroke: theme.axis_line.clone(),
        stroke_width: Some(theme.axis_line_weight as f64),
        stroke_dasharray: None, opacity: None,
        class: "axis-line".to_string(),
    });

    for val in &ticks {
        let y = scale.map(*val);
        // When an explicit format string is provided (e.g. ".0%" for normalized
        // stacked charts), use it with SI abbreviation for large values.
        // Otherwise fall back to D3-style auto-formatting.
        let label = y_tick_label(*val, fmt, tick_step);

        // Horizontal grid line
        if grid.show_y && should_draw_horizontal_grid(&theme.grid_style) {
            if let Some(cw) = chart_width {
                elements.push(ChartElement::Line {
                    x1: x_position,
                    y1: y,
                    x2: x_position + cw,
                    y2: y,
                    stroke: grid.color.clone(),
                    stroke_width: Some(theme.grid_line_weight as f64),
                    stroke_dasharray: grid.dash_array.clone(), opacity: grid.opacity,
                    class: paint_class("grid-line grid-line-y", grid.explicit_color),
                });
            }
        }

        // Tick mark
        elements.push(ChartElement::Line {
            x1: x_position - 5.0,
            y1: y,
            x2: x_position,
            y2: y,
            stroke: theme.tick.clone(),
            stroke_width: Some(theme.axis_line_weight as f64),
            stroke_dasharray: None, opacity: None,
            class: "tick".to_string(),
        });

        let ts = TextStyle::for_role(theme, TextRole::TickValue);
        elements.push(ChartElement::Text {
            x: x_position - 8.0,
            y,
            content: label,
            anchor: TextAnchor::End,
            dominant_baseline: Some("middle".to_string()),
            transform: None,
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("tick-label tick-value", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    // Axis label (rotated -90°, centered along the axis)
    if let Some(label_text) = axis_label {
        let mid_y = (range.0 + range.1) / 2.0;
        // Position left of the widest tick label: estimate max tick width and offset
        let max_tick_width = ticks.iter()
            .map(|val| {
                let label = match fmt {
                    Some(f) => format_value(*val, Some(f)),
                    None => format_tick_value(*val, tick_step),
                };
                measure_text(&label, &TextMetrics::from_theme_tick_value(theme))
            })
            .fold(0.0_f64, f64::max);
        let label_x = (x_position - 8.0 - max_tick_width - 12.0).max(10.0);
        let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
        elements.push(ChartElement::Text {
            x: label_x,
            y: mid_y,
            content: label_text.to_string(),
            anchor: TextAnchor::Middle,
            dominant_baseline: Some("middle".to_string()),
            transform: Some(Transform::Rotate(-90.0, label_x, mid_y)),
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("axis-label", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    elements
}

/// Generate a right-side y-axis (ticks and labels to the right of x_position).
pub fn generate_y_axis_numeric_right(
    domain: (f64, f64),
    range: (f64, f64),
    x_position: f64,
    fmt: Option<&str>,
    tick_count: usize,
    axis_label: Option<&str>,
    theme: &Theme,
) -> Vec<ChartElement> {
    let scale = ScaleLinear::new(domain, range);
    let _ = tick_count;
    let ticks = d3_ticks(domain.0, domain.1, y_tick_target(range, theme));
    let tick_step = compute_tick_step(&ticks, domain);
    let mut elements = Vec::new();

    // Axis line
    elements.push(ChartElement::Line {
        x1: x_position, y1: range.0.min(range.1),
        x2: x_position, y2: range.0.max(range.1),
        stroke: theme.axis_line.clone(), stroke_width: Some(theme.axis_line_weight as f64),
        stroke_dasharray: None, opacity: None, class: "axis-line".to_string(),
    });

    for val in &ticks {
        let y = scale.map(*val);
        let label = y_tick_label(*val, fmt, tick_step);

        // Tick mark (to the right)
        elements.push(ChartElement::Line {
            x1: x_position, y1: y,
            x2: x_position + 5.0, y2: y,
            stroke: theme.tick.clone(), stroke_width: Some(theme.axis_line_weight as f64),
            stroke_dasharray: None, opacity: None, class: "tick".to_string(),
        });

        // Label (to the right)
        let ts = TextStyle::for_role(theme, TextRole::TickValue);
        elements.push(ChartElement::Text {
            x: x_position + 8.0, y,
            content: label,
            anchor: TextAnchor::Start,
            dominant_baseline: Some("middle".to_string()),
            transform: None,
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("tick-label tick-value", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    // Axis label (rotated 90°, centered along the axis, to the right of tick labels)
    if let Some(label_text) = axis_label {
        let mid_y = (range.0 + range.1) / 2.0;
        let label_x = x_position + 45.0;
        let ts = TextStyle::for_role(theme, TextRole::AxisLabel);
        elements.push(ChartElement::Text {
            x: label_x,
            y: mid_y,
            content: label_text.to_string(),
            anchor: TextAnchor::Middle,
            dominant_baseline: Some("middle".to_string()),
            transform: Some(Transform::Rotate(90.0, label_x, mid_y)),
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("axis-label", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    elements
}

/// Parameters for generating a numeric x-axis (used by horizontal bar charts).
pub struct XAxisNumericParams<'a> {
    pub domain: (f64, f64),
    pub range: (f64, f64),
    pub y_position: f64,
    pub fmt: Option<&'a str>,
    pub tick_count: usize,
    pub chart_height: Option<f64>,
    pub grid: &'a GridConfig,
    pub theme: &'a Theme,
}

/// Generate x-axis elements for numeric data (used by horizontal bar charts).
/// Grid lines controlled by `grid` config and `chart_height`.
pub fn generate_x_axis_numeric(params: &XAxisNumericParams) -> Vec<ChartElement> {
    let domain = params.domain;
    let range = params.range;
    let y_position = params.y_position;
    let fmt = params.fmt;
    let tick_count = params.tick_count;
    let chart_height = params.chart_height;
    let grid = params.grid;
    let theme = params.theme;
    let scale = ScaleLinear::new(domain, range);
    let ticks = scale.ticks(tick_count);
    let tick_step = compute_tick_step(&ticks, domain);
    let mut elements = Vec::new();

    // Axis line
    elements.push(ChartElement::Line {
        x1: range.0,
        y1: y_position,
        x2: range.1,
        y2: y_position,
        stroke: theme.axis_line.clone(),
        stroke_width: Some(theme.axis_line_weight as f64),
        stroke_dasharray: None, opacity: None,
        class: "axis-line".to_string(),
    });

    for val in &ticks {
        let x = scale.map(*val);
        // When an explicit format string is provided (e.g. ".0%" for normalized
        // stacked charts), use it with SI abbreviation for large values.
        // Otherwise fall back to D3-style auto-formatting with comma separators,
        // matching the vertical y-axis behavior.
        let label = y_tick_label(*val, fmt, tick_step);

        // Vertical grid line
        if grid.show_x && should_draw_vertical_grid(&theme.grid_style) {
            if let Some(ch) = chart_height {
                elements.push(ChartElement::Line {
                    x1: x,
                    y1: y_position,
                    x2: x,
                    y2: y_position - ch,
                    stroke: grid.color.clone(),
                    stroke_width: Some(theme.grid_line_weight as f64),
                    stroke_dasharray: grid.dash_array.clone(), opacity: grid.opacity,
                    class: paint_class("grid-line grid-line-x", grid.explicit_color),
                });
            }
        }

        elements.push(ChartElement::Line {
            x1: x,
            y1: y_position,
            x2: x,
            y2: y_position + 5.0,
            stroke: theme.tick.clone(),
            stroke_width: Some(theme.axis_line_weight as f64),
            stroke_dasharray: None, opacity: None,
            class: "tick".to_string(),
        });

        let ts = TextStyle::for_role(theme, TextRole::TickValue);
        elements.push(ChartElement::Text {
            x,
            y: y_position + 18.0,
            content: label,
            anchor: TextAnchor::Middle,
            dominant_baseline: None,
            transform: None,
            font_family: ts.font_family,
            font_size: ts.font_size,
            font_weight: ts.font_weight,
            letter_spacing: ts.letter_spacing,
            text_transform: ts.text_transform,
            fill: Some(theme.axis_text_color().to_string()),
            class: paint_class("tick-label tick-value", theme.axis_label_color.is_some()),
            data: None,
        });
    }

    elements
}

// Re-export from core for backward compatibility
pub use chartml_core::layout::legend::LegendMark;

/// Generate ticks matching D3's `ticks(start, stop, count)` algorithm exactly.
///
/// This is a direct port of `ticks()` from d3-array/src/ticks.js, using the same
/// `tickSpec` logic (via `d3_tick_spec`) to compute `i1`, `i2`, and `inc`, then
/// producing tick values identical to D3.
///
/// For domain (0, 200000) with count=5 this returns [0, 50000, 100000, 150000, 200000].
pub fn d3_ticks(start: f64, stop: f64, count: usize) -> Vec<f64> {
    if count == 0 {
        return vec![];
    }
    if start == stop {
        return vec![start];
    }
    let reverse = stop < start;
    let (s0, s1) = if reverse { (stop, start) } else { (start, stop) };
    let (i1, i2, inc) = d3_tick_spec(s0, s1, count as f64);
    if i2 < i1 {
        return vec![];
    }
    let n = (i2 - i1 + 1.0).round() as usize;
    let mut ticks = Vec::with_capacity(n);
    if reverse {
        if inc < 0.0 {
            for i in 0..n {
                ticks.push((i2 - i as f64) / -inc);
            }
        } else {
            for i in 0..n {
                ticks.push((i2 - i as f64) * inc);
            }
        }
    } else if inc < 0.0 {
        for i in 0..n {
            ticks.push((i1 + i as f64) / -inc);
        }
    } else {
        for i in 0..n {
            ticks.push((i1 + i as f64) * inc);
        }
    }
    ticks
}

/// Compute D3's `tickSpec(start, stop, count)` — returns `(i1, i2, inc)`.
///
/// This is a direct port of the internal `tickSpec` function from d3-array/src/ticks.js.
/// - When `power >= 0`: `inc = 10^power * factor`, `i1/i2` are integer multiples of `inc`
/// - When `power < 0`: `inc = -(10^(-power) / factor)`, `i1/i2` are integer multiples of `1/(-inc)`
fn d3_tick_spec(start: f64, stop: f64, count: f64) -> (f64, f64, f64) {
    let e10: f64 = 50_f64.sqrt(); // ≈ 7.071
    let e5: f64 = 10_f64.sqrt();  // ≈ 3.162
    let e2: f64 = 2_f64.sqrt();   // ≈ 1.414

    let step = (stop - start) / count.max(0.0);
    let power = step.log10().floor();
    let error = step / 10_f64.powf(power);
    let factor = if error >= e10 {
        10.0
    } else if error >= e5 {
        5.0
    } else if error >= e2 {
        2.0
    } else {
        1.0
    };

    if power < 0.0 {
        let inc = 10_f64.powf(-power) / factor;
        let mut i1 = (start * inc).round();
        let mut i2 = (stop * inc).round();
        if i1 / inc < start { i1 += 1.0; }
        if i2 / inc > stop  { i2 -= 1.0; }
        (i1, i2, -inc)
    } else {
        let inc = 10_f64.powf(power) * factor;
        let mut i1 = (start / inc).round();
        let mut i2 = (stop / inc).round();
        if i1 * inc < start { i1 += 1.0; }
        if i2 * inc > stop  { i2 -= 1.0; }
        (i1, i2, inc)
    }
}

/// Compute the D3 `tickIncrement(start, stop, count)` value.
///
/// This matches D3's `tickSpec` return value `inc` exactly:
/// - When `power >= 0`: returns `10^power * factor` (positive integer step)
/// - When `power < 0`: returns `-(10^(-power) / factor)` (negative, meaning step = 1/(-inc))
///
/// This is the Rust port of `tickIncrement` from d3-array/src/ticks.js.
fn d3_tick_increment(start: f64, stop: f64, count: f64) -> f64 {
    let e10: f64 = 50_f64.sqrt(); // ≈ 7.071
    let e5: f64 = 10_f64.sqrt();  // ≈ 3.162
    let e2: f64 = 2_f64.sqrt();   // ≈ 1.414

    let step = (stop - start) / count.max(0.0);
    let power = step.log10().floor();
    let error = step / 10_f64.powf(power);
    let factor = if error >= e10 {
        10.0
    } else if error >= e5 {
        5.0
    } else if error >= e2 {
        2.0
    } else {
        1.0
    };

    if power < 0.0 {
        // Negative inc: actual step = 1/(-inc)
        -(10_f64.powf(-power) / factor)
    } else {
        10_f64.powf(power) * factor
    }
}

/// Compute a "nice" domain for a numeric axis.
///
/// This is a direct port of D3's `scale.nice(count)` from d3-scale/src/linear.js.
/// It iterates up to 10 times using `tickIncrement`, flooring the start and ceiling
/// the stop at each step, until the step stabilises. This produces identical results
/// to D3 for any input range and count.
///
/// Example: `nice_domain(0.0, 152_000.0, 5)` → `(0.0, 200_000.0)` (step 50_000),
/// matching D3's output of ticks 0, 50k, 100k, 150k, 200k.
pub fn nice_domain(domain_min: f64, domain_max: f64, tick_count: usize) -> (f64, f64) {
    let reversed = domain_min > domain_max;
    let (mut start, mut stop) = if reversed {
        (domain_max, domain_min)
    } else {
        (domain_min, domain_max)
    };

    if start == stop {
        return (domain_min, domain_max);
    }

    let count = tick_count.max(1) as f64;
    let mut prestep = f64::NAN;
    let mut max_iter = 10i32;

    while max_iter > 0 {
        max_iter -= 1;
        let step = d3_tick_increment(start, stop, count);
        if step == prestep {
            // Converged
            break;
        } else if step > 0.0 {
            start = (start / step).floor() * step;
            stop = (stop / step).ceil() * step;
        } else if step < 0.0 {
            // D3: start = Math.ceil(start * step) / step;
            //     stop  = Math.floor(stop * step) / step;
            // step is NEGATIVE, so multiplying by step flips sign.
            // floor(negative) rounds towards -∞, then dividing by negative
            // flips back — net effect is rounding OUTWARD (expanding domain).
            start = (start * step).ceil() / step;
            stop = (stop * step).floor() / step;
        } else {
            break;
        }
        prestep = step;
    }

    if reversed {
        (stop, start)
    } else {
        (start, stop)
    }
}

#[cfg(test)]
mod tick_tests {
    #![allow(clippy::unwrap_used)]
    use super::d3_ticks;

    #[test]
    fn d3_ticks_200k_domain_count5() {
        // Verification case from the bug report:
        // domain (0, 200000) with count=5 must produce [0, 50000, 100000, 150000, 200000]
        let ticks = d3_ticks(0.0, 200_000.0, 5);
        let expected = [0.0, 50_000.0, 100_000.0, 150_000.0, 200_000.0];
        assert_eq!(ticks.len(), expected.len(), "wrong tick count: {:?}", ticks);
        for (got, exp) in ticks.iter().zip(expected.iter()) {
            assert!((got - exp).abs() < 1e-6, "tick mismatch: got {}, expected {}", got, exp);
        }
    }

    #[test]
    fn d3_ticks_0_to_100_count5() {
        // Standard case: should produce [0, 20, 40, 60, 80, 100]
        let ticks = d3_ticks(0.0, 100.0, 5);
        let expected = [0.0, 20.0, 40.0, 60.0, 80.0, 100.0];
        assert_eq!(ticks.len(), expected.len(), "wrong tick count: {:?}", ticks);
        for (got, exp) in ticks.iter().zip(expected.iter()) {
            assert!((got - exp).abs() < 1e-6, "tick mismatch: got {}, expected {}", got, exp);
        }
    }

    #[test]
    fn d3_ticks_empty_on_zero_count() {
        assert!(d3_ticks(0.0, 100.0, 0).is_empty());
    }

    #[test]
    fn d3_ticks_single_on_equal_bounds() {
        let ticks = d3_ticks(50.0, 50.0, 5);
        assert_eq!(ticks, vec![50.0]);
    }
}

#[cfg(test)]
mod zero_line_tests {
    #![allow(clippy::unwrap_used)]
    use super::emit_zero_line_if_crosses;
    use chartml_core::element::ChartElement;
    use chartml_core::theme::{Theme, ZeroLineSpec};

    fn themed(spec: Option<ZeroLineSpec>) -> Theme {
        let mut t = Theme::default();
        t.zero_line = spec;
        t
    }

    #[test]
    fn none_when_theme_zero_line_is_none() {
        let theme = themed(None);
        // Even with a crossing domain, no element should be emitted.
        assert!(emit_zero_line_if_crosses(&theme, (-5.0, 10.0), 400.0, 300.0, false).is_none());
        assert!(emit_zero_line_if_crosses(&theme, (-5.0, 10.0), 400.0, 300.0, true).is_none());
    }

    #[test]
    fn none_when_domain_all_positive() {
        let theme = themed(Some(ZeroLineSpec { color: "#ff0000".into(), width: 1.5 }));
        // Domain starts AT zero (non-strict) — per plan, we draw only when strictly crossing.
        assert!(emit_zero_line_if_crosses(&theme, (0.0, 10.0), 400.0, 300.0, false).is_none());
        // Fully positive
        assert!(emit_zero_line_if_crosses(&theme, (1.0, 3.0), 400.0, 300.0, false).is_none());
    }

    #[test]
    fn none_when_domain_all_negative() {
        let theme = themed(Some(ZeroLineSpec { color: "#ff0000".into(), width: 1.5 }));
        assert!(emit_zero_line_if_crosses(&theme, (-10.0, -1.0), 400.0, 300.0, false).is_none());
        // Domain ends AT zero (non-strict)
        assert!(emit_zero_line_if_crosses(&theme, (-10.0, 0.0), 400.0, 300.0, false).is_none());
    }

    #[test]
    fn vertical_emits_horizontal_line_at_value_zero() {
        let theme = themed(Some(ZeroLineSpec { color: "#ff0000".into(), width: 1.5 }));
        let el = emit_zero_line_if_crosses(&theme, (-5.0, 10.0), 400.0, 300.0, false)
            .expect("should emit when domain crosses zero");
        match el {
            ChartElement::Line {
                x1, y1, x2, y2, stroke, stroke_width, stroke_dasharray, class, ..
            } => {
                // Spans the full plot width
                assert_eq!(x1, 0.0);
                assert_eq!(x2, 400.0);
                // Horizontal (y1 == y2)
                assert!((y1 - y2).abs() < 1e-9);
                // Value 0 on a domain (-5..10) mapped to (inner_height..0):
                // scale(0) = 300 * (10 - 0) / (10 - (-5)) = 300 * 10/15 = 200
                assert!((y1 - 200.0).abs() < 1e-6, "expected y=200, got {}", y1);
                assert_eq!(stroke, "#ff0000");
                assert_eq!(stroke_width, Some(1.5));
                assert_eq!(stroke_dasharray, None);
                assert_eq!(class, "zero-line");
            }
            other => panic!("expected ChartElement::Line, got {:?}", other),
        }
    }

    #[test]
    fn horizontal_emits_vertical_line_at_value_zero() {
        let theme = themed(Some(ZeroLineSpec { color: "#00ff00".into(), width: 2.0 }));
        let el = emit_zero_line_if_crosses(&theme, (-5.0, 15.0), 400.0, 300.0, true)
            .expect("should emit for horizontal orientation");
        match el {
            ChartElement::Line {
                x1, y1, x2, y2, stroke, stroke_width, class, ..
            } => {
                // Spans the full plot height
                assert_eq!(y1, 0.0);
                assert_eq!(y2, 300.0);
                // Vertical (x1 == x2)
                assert!((x1 - x2).abs() < 1e-9);
                // Value 0 on domain (-5..15) mapped to (0..400):
                // scale(0) = 400 * (0 - (-5)) / (15 - (-5)) = 400 * 5/20 = 100
                assert!((x1 - 100.0).abs() < 1e-6, "expected x=100, got {}", x1);
                assert_eq!(stroke, "#00ff00");
                assert_eq!(stroke_width, Some(2.0));
                assert_eq!(class, "zero-line");
            }
            other => panic!("expected ChartElement::Line, got {:?}", other),
        }
    }
}

/// Offset an element's position by wrapping it in a Group with a Translate transform.
pub fn offset_element(element: ChartElement, dx: f64, dy: f64) -> ChartElement {
    if dx == 0.0 && dy == 0.0 {
        return element;
    }
    ChartElement::Group {
        class: String::new(),
        transform: Some(Transform::Translate(dx, dy)),
        children: vec![element],
    }
}

/// Convert a hex color string (e.g. "#34a853") and opacity (0.0–1.0) to an rgba() CSS string.
/// Falls back to the original color string if parsing fails.
fn hex_to_rgba(hex: &str, opacity: f64) -> String {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return format!("rgba(0,0,0,{})", opacity);
    }
    let r = u8::from_str_radix(&hex[0..2], 16);
    let g = u8::from_str_radix(&hex[2..4], 16);
    let b = u8::from_str_radix(&hex[4..6], 16);
    match (r, g, b) {
        (Ok(r), Ok(g), Ok(b)) => format!("rgba({},{},{},{})", r, g, b, opacity),
        _ => format!("rgba(0,0,0,{})", opacity),
    }
}

/// Extract a numeric f64 from a serde_json::Value (number or numeric string).
fn json_to_f64(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

/// Generate annotation elements for a chart.
///
/// Annotations are rendered in the chart's inner coordinate space (before margin offset).
/// The caller must apply `offset_element` with `(margins.left, margins.top)` to position
/// them correctly.
///
/// - `scale_y`: maps data values to pixel y-coordinates (higher data value → smaller y)
/// - `x_start`: left edge of the chart area (0.0 in inner coordinates)
/// - `x_end`: right edge of the chart area (= inner_width)
/// - `inner_height`: height of the chart area (used for clipping reference)
pub fn generate_annotations(
    annotations: &[AnnotationSpec],
    scale_y: &ScaleLinear,
    x_start: f64,
    x_end: f64,
    inner_height: f64,
    // Optional x-axis categories for vertical annotations (used to map category value → pixel x)
    x_categories: Option<&[String]>,
    theme: &Theme,
) -> Vec<ChartElement> {
    let mut elements = Vec::new();

    // Resolve the effective dash array for an annotation: explicit dash_array takes
    // precedence, then the style shorthand ("dashed" → "6,4", "dotted" → "2,3").
    let resolve_dash_array = |ann: &AnnotationSpec| -> Option<String> {
        if ann.dash_array.is_some() {
            return ann.dash_array.clone();
        }
        match ann.style.as_deref() {
            Some("dashed") => Some("6,4".to_string()),
            Some("dotted") => Some("2,3".to_string()),
            _ => None,
        }
    };

    for ann in annotations {
        let ann_type = ann.annotation_type.as_str();
        let orientation = ann.orientation.as_deref().unwrap_or("horizontal");

        if ann_type == "line" && orientation == "vertical" {
            // Vertical line annotation — value is an x-axis category label
            let value_str = match ann.value.as_ref() {
                Some(v) => v.as_str().unwrap_or("").to_string(),
                None => continue,
            };
            let x_px = if let Some(cats) = x_categories {
                if let Some(idx) = cats.iter().position(|c| c == &value_str) {
                    let step = (x_end - x_start) / cats.len() as f64;
                    x_start + step * idx as f64 + step / 2.0
                } else {
                    continue;
                }
            } else {
                continue;
            };
            let color = ann.color.as_deref().unwrap_or(&theme.text_secondary).to_string();
            let stroke_width = ann.stroke_width;
            let dash_array = resolve_dash_array(ann);

            elements.push(ChartElement::Line {
                x1: x_px, y1: 0.0,
                x2: x_px, y2: inner_height,
                stroke: color.clone(),
                stroke_width,
                stroke_dasharray: dash_array, opacity: None,
                class: "annotation-line annotation-vertical".to_string(),
            });

            if let Some(ref label) = ann.label {
                elements.push(ChartElement::Text {
                    x: x_px + 4.0,
                    y: 14.0,
                    content: label.clone(),
                    anchor: TextAnchor::Start,
                    dominant_baseline: None,
                    transform: None,
                    font_family: None,
                    font_size: Some("12px".to_string()),
                    font_weight: None,
                    letter_spacing: None,
                    text_transform: None,
                    fill: Some(color.clone()),
                    class: "annotation-label".to_string(),
                    data: None,
                });
            }
        } else if ann_type == "line" && orientation == "horizontal" {
            let value = match ann.value.as_ref().and_then(json_to_f64) {
                Some(v) => v,
                None => continue,
            };
            let y_px = scale_y.map(value);
            let color = ann.color.as_deref().unwrap_or(&theme.text_secondary).to_string();
            let stroke_width = ann.stroke_width;
            let dash_array = resolve_dash_array(ann);

            elements.push(ChartElement::Line {
                x1: x_start,
                y1: y_px,
                x2: x_end,
                y2: y_px,
                stroke: color.clone(),
                stroke_width,
                stroke_dasharray: dash_array, opacity: None,
                class: "annotation-line".to_string(),
            });

            if let Some(ref label) = ann.label {
                let label_position = ann.label_position.as_deref().unwrap_or("end");
                let (label_x, anchor) = if label_position == "end" {
                    (x_end, TextAnchor::End)
                } else {
                    (x_start, TextAnchor::Start)
                };
                elements.push(ChartElement::Text {
                    x: label_x,
                    y: y_px - 4.0,
                    content: label.clone(),
                    anchor,
                    dominant_baseline: None,
                    transform: None,
                    font_family: None,
                    font_size: Some("12px".to_string()),
                    font_weight: None,
                    letter_spacing: None,
                    text_transform: None,
                    fill: Some(color.clone()),
                    class: "annotation-label".to_string(),
                    data: None,
                });
            }
        } else if ann_type == "band" && orientation == "horizontal" {
            let from_val = match ann.from.as_ref().and_then(json_to_f64) {
                Some(v) => v,
                None => continue,
            };
            let to_val = match ann.to.as_ref().and_then(json_to_f64) {
                Some(v) => v,
                None => continue,
            };

            let y_from = scale_y.map(from_val);
            let y_to = scale_y.map(to_val);
            let y_top = y_from.min(y_to);
            let band_height = (y_from - y_to).abs();
            let band_width = x_end - x_start;

            let color = ann.color.as_deref().unwrap_or(&theme.text_secondary);
            let opacity = ann.opacity.unwrap_or(0.15);
            let fill_color = hex_to_rgba(color, opacity);

            elements.push(ChartElement::Rect {
                x: x_start,
                y: y_top,
                width: band_width,
                height: band_height,
                fill: fill_color,
                stroke: ann.stroke_color.clone(),
                rx: None,
                ry: None,
                class: "annotation-band".to_string(),
                data: None,
                animation_origin: None,
            });

            if let Some(ref label) = ann.label {
                elements.push(ChartElement::Text {
                    x: x_start + 4.0,
                    y: y_top + 12.0,
                    content: label.clone(),
                    anchor: TextAnchor::Start,
                    dominant_baseline: None,
                    transform: None,
                    font_family: None,
                    font_size: Some("12px".to_string()),
                    font_weight: None,
                    letter_spacing: None,
                    text_transform: None,
                    fill: Some(ann.color.clone().unwrap_or_else(|| theme.text_secondary.clone())),
                    class: "annotation-label".to_string(),
                    data: None,
                });
            }
        }
    }

    elements
}

/// Gap between a bar or point and its value label, and between a label past
/// a horizontal bar's end and the chart edge.
pub(crate) const DATA_LABEL_OFFSET: f64 = 5.0;

/// Where a horizontal bar's value label goes along the bar, for
/// `dataLabels.position`: past the bar's end by default (`top`, the
/// counterpart of above a vertical bar), in its middle (`center`), or inside
/// its start (`bottom`). Returns the label's x, its anchor, and whether it
/// sits past the bar's end (so the chart keeps room for it on the right).
pub(crate) fn horizontal_label_position(position: Option<&str>, bar_end: f64) -> (f64, TextAnchor, bool) {
    match position {
        Some("center") => (bar_end / 2.0, TextAnchor::Middle, false),
        Some("bottom") => (DATA_LABEL_OFFSET, TextAnchor::Start, false),
        _ => (bar_end + DATA_LABEL_OFFSET, TextAnchor::Start, true),
    }
}

/// A bar's value label at `(x, y)`: the field's `dataLabels`
/// format, font size and colour where set, else the chart's data label font
/// and colour.
pub(crate) fn bar_data_label(
    (x, y): (f64, f64),
    anchor: TextAnchor,
    dominant_baseline: Option<String>,
    val: f64,
    dl: &chartml_core::spec::DataLabelsSpec,
    fmt: Option<&str>,
    config: &ChartConfig,
) -> ChartElement {
    let dl_ts = TextStyle::data_label(&config.theme, dl.font_size);
    ChartElement::Text {
        x,
        y,
        content: format_value(val, dl.format.as_deref().or(fmt)),
        anchor,
        dominant_baseline,
        transform: None,
        font_family: dl_ts.font_family,
        font_size: dl_ts.font_size,
        font_weight: dl_ts.font_weight,
        letter_spacing: None,
        text_transform: None,
        fill: Some(dl.color.clone().unwrap_or_else(|| config.theme.data_label_text_color().to_string())),
        class: paint_class("data-label", dl.color.is_some() || config.theme.data_label_color.is_some()),
        data: None,
    }
}

/// Value labels for a line's points when `dl.show` is set: above each point,
/// or below with `position: bottom`, in the data label font, coloured by the
/// field's `dataLabels.color`, else the style's data label colour, else the
/// line's own colour.
pub(crate) fn point_data_labels(
    points: &[(f64, f64)],
    point_data: &[(String, f64)],
    dl: &chartml_core::spec::DataLabelsSpec,
    fmt: Option<&str>,
    color: &str,
    config: &ChartConfig,
) -> Vec<ChartElement> {
    if dl.show != Some(true) {
        return Vec::new();
    }
    let dl_fmt = dl.format.as_deref().or(fmt);
    points
        .iter()
        .zip(point_data)
        .map(|(&(px, py), (_, val))| {
            let label_y = match dl.position.as_deref() {
                Some("bottom") => py + 15.0,
                _ => py - 10.0,
            };
            let dl_ts = TextStyle::data_label(&config.theme, dl.font_size);
            ChartElement::Text {
                x: px,
                y: label_y,
                content: format_value(*val, dl_fmt),
                anchor: TextAnchor::Middle,
                dominant_baseline: None,
                transform: None,
                font_family: dl_ts.font_family,
                font_size: dl_ts.font_size,
                font_weight: dl_ts.font_weight,
                letter_spacing: None,
                text_transform: None,
                fill: Some(dl.color.clone().unwrap_or_else(|| {
                    config.theme.data_label_color.clone().unwrap_or_else(|| color.to_string())
                })),
                // A line's labels default to its own colour, which the page
                // theme must not replace.
                class: paint_class("data-label", true),
                data: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod y_tick_target_tests {
    use super::y_tick_target;
    use chartml_core::theme::Theme;

    #[test]
    fn y_tick_target_is_five_until_the_axis_is_too_short_for_the_labels() {
        let theme = Theme::default();
        // Two lines of the 12px tick font per tick: 120px holds five.
        assert_eq!(y_tick_target((330.0, 0.0), &theme), 5);
        assert_eq!(y_tick_target((120.0, 0.0), &theme), 5);
        assert_eq!(y_tick_target((119.0, 0.0), &theme), 4);
        assert_eq!(y_tick_target((60.0, 0.0), &theme), 2);
        assert_eq!(y_tick_target((10.0, 0.0), &theme), 2);
    }
}

#[cfg(test)]
mod rotated_label_margin_tests {
    use super::*;

    #[test]
    fn the_plot_keeps_three_quarters_of_its_width() {
        let theme = Theme::default();
        let labels: Vec<String> = (0..4).map(|i| format!("A very long category name number {i}")).collect();
        let mut margins = Margins { top: 10.0, right: 20.0, bottom: 200.0, left: 40.0 };
        make_room_for_rotated_labels(&mut margins, &RotatedLabels {
            chart_width: 300.0,
            categories: &labels,
            labels: &labels,
            margin_bottom: 200.0,
            has_axis_title: false,
            max_left_margin: 250.0,
            theme: &theme,
        });
        assert_eq!(margins.left, 40.0 + (300.0 - 40.0 - 20.0) * 0.25);
    }
}
