use std::collections::HashMap;
use chartml_core::plugin::{ChartRenderer, ChartConfig};
use chartml_core::data::DataTable;
use chartml_core::element::*;
use chartml_core::error::ChartError;
use chartml_core::format::NumberFormatter;
use chartml_core::layout::labels::{measure_text, TextMetrics};
use chartml_core::no_data;
use chartml_core::spec::VisualizeSpec;
use chartml_core::theme::Theme;

/// Cards shorter than this render the compact layout (CHA-14).
///
/// The standard layout needs about 142px (20px padding top and bottom, a 2.5em
/// label row, the 36px value's line box and the 20px trend row), so a card of
/// the renderer's own default height (150px) still uses it. Anything shorter
/// would push the trend row out of the bottom of the card, where it is clipped
/// or invisible.
///
/// The choice depends on the card height alone, never on whether a trend is
/// rendered: cards with and without a comparison, side by side, must pick the
/// same layout or their value bands would no longer line up (CHA-11).
const COMPACT_BELOW_HEIGHT_PX: f64 = 150.0;

/// The smallest a value too long for its card is shrunk to.
const SMALLEST_VALUE_PX: u32 = 14;

/// The width of `c` in bold, in hundredths of the font size: the wider of
/// DM Sans and the system UI font, rounded up. A character not listed counts
/// as a whole em, which is as wide as a CJK one.
fn char_width(c: char) -> u32 {
    match c {
        ' ' => 20,
        '.' | ',' | ':' | '|' | 'i' | 'l' => 25,
        ';' | 'j' => 26,
        'I' => 27,
        '\'' => 28,
        '!' => 32,
        'f' => 36,
        'r' | 't' => 37,
        '(' | ')' | '[' | ']' => 39,
        '/' => 43,
        '"' => 46,
        '1' | '*' => 48,
        'z' => 51,
        's' => 52,
        '?' | 'v' => 54,
        'a' | 'k' | 'x' | 'F' | 'L' => 55,
        'c' | 'e' | 'J' => 56,
        '7' | '-' | 'n' | 'o' | 'u' | 'y' | 'E' => 58,
        'h' => 59,
        'g' => 60,
        '2' | 'b' | 'd' | 'p' | 'q' | 'T' => 61,
        'P' => 62,
        '3' | '5' => 63,
        'B' | 'S' | 'Z' => 64,
        '4' | '8' | '$' | '£' | '₹' | '¢' | '+' | '−' | '=' | '<' | '>' | '~' | 'R' => 65,
        '6' | '9' | '^' | 'K' => 66,
        'Y' => 67,
        '¥' | 'V' => 68,
        'X' => 69,
        '0' | '–' | 'A' => 70,
        'D' | 'U' => 71,
        '&' | 'N' => 72,
        'C' | 'H' => 73,
        '_' => 74,
        'G' => 76,
        '€' | 'O' | 'Q' => 78,
        'w' => 80,
        '#' | 'M' => 87,
        '%' | 'm' => 90,
        '—' => 93,
        '@' => 103,
        '‰' => 127,
        _ => 100,
    }
}

/// The width in em of the longest part of `text` that cannot break.
fn longest_word_em(text: &str) -> f64 {
    let hundredths = text
        .split(' ')
        .map(|word| word.chars().map(char_width).sum::<u32>())
        .max()
        .unwrap_or(0);
    // 5% more: the system font spaces small text wider than large.
    f64::from(hundredths) * 1.05 / 100.0
}

/// The width of `c` in hundredths of the font size in DejaVu Sans Bold or
/// Verdana Bold, the wide fonts a host may set, rounded up.
fn wide_char_width(c: char) -> u32 {
    match c {
        '0'..='9' | '$' | '£' | '¥' | '€' | '₹' | '¢' => 72,
        ' ' | '.' | ',' | ':' => 38,
        '-' => 46,
        '+' | '=' | '<' | '>' | '~' | '−' => 84,
        '%' => 128,
        _ => {
            let width = char_width(c);
            // A character counted as a whole em is already as wide as it gets.
            if width >= 100 { width } else { width * 5 / 4 }
        }
    }
}

/// The width in em of the longest part of `text` that cannot break, in a wide
/// font.
fn longest_wide_word_em(text: &str) -> f64 {
    let hundredths = text
        .split(' ')
        .map(|word| word.chars().map(wide_char_width).sum::<u32>())
        .max()
        .unwrap_or(0);
    f64::from(hundredths) / 100.0
}

/// The CSS size of the value: the layout's (or the host's
/// `--chartml-metric-value-size`) while the value fits the card and its
/// padding, and otherwise the size at which it fits between the padding.
/// The card is the size container `cqi` reads.
///
/// The value takes the host's font, which is not known here. In a wide one it
/// may reach to the edges of the card, so the size is also held to what keeps
/// it inside them there; that leaves a value that has room to spare alone.
fn value_font_size(layout: &Layout, text: &str) -> String {
    let size = format!("var(--chartml-metric-value-size, {}px)", layout.value_font_px);
    let padding = layout.padding();
    let em = longest_word_em(text);
    let wide = longest_wide_word_em(text);
    let card = format!("100cqi + {padding} + {padding}");
    // `clamp(a, huge, b)` is `b`, and `clamp(a, negative, b)` is `a`: the
    // middle term picks between the two on whether the value fits.
    format!(
        "max({SMALLEST_VALUE_PX}px, clamp(min({size}, calc(100cqi / {em:.3}), calc(({card}) / {wide:.3})), \
         min(calc((100cqi + {padding} - {size} * {em:.3}) * 1000), calc(({card} - {size} * {wide:.3}) * 1000)), {size}))"
    )
}

/// The measurements one card layout is built from.
///
/// Every card of a given height uses the same `Layout`, whether or not it has a
/// trend. `trend_row_px` is both the height reserved for the trend row and the
/// trend span's line box. The two must be the same number: the row is reserved
/// on every card, so if the rendered trend were taller the row would grow only
/// on the cards that have one and the value band would drift out of alignment
/// across a dashboard row. It is a fixed px value and not an `em`: an `em` on
/// the card resolves against the card's font size, not the trend's.
struct Layout {
    padding_px: u32,
    label_font_px: u32,
    /// `None`: the label's line box follows its font (the standard layout).
    label_line_px: Option<u32>,
    label_clamp_lines: u32,
    /// Floor of the label row, as a CSS length.
    label_row_floor: &'static str,
    value_font_px: u32,
    /// `None`: the value's line box follows its font (the standard layout).
    value_line_px: Option<u32>,
    trend_font_px: u32,
    trend_row_px: u32,
    /// The class of the label on a card with no value, which is drawn as SVG.
    empty_label_class: &'static str,
}

impl Layout {
    /// The card's padding, which `--chartml-metric-card-padding` overrides.
    fn padding(&self) -> String {
        format!("var(--chartml-metric-card-padding, {}px)", self.padding_px)
    }

    /// The layout of cards at least `COMPACT_BELOW_HEIGHT_PX` tall.
    ///
    /// 20px is the label's line box at its 14px font size, so the trend reads
    /// as a matching band at the foot of the card.
    const STANDARD: Layout = Layout {
        padding_px: 20,
        label_font_px: 14,
        label_line_px: None,
        label_clamp_lines: 2,
        label_row_floor: "2.5em",
        value_font_px: 36,
        value_line_px: None,
        trend_font_px: 14,
        trend_row_px: 20,
        empty_label_class: "chartml-metric-label-standard",
    };

    /// The layout of short cards: smaller padding and type, fixed px line boxes
    /// and a one-line label, sized so that padding, label, value and trend
    /// (8 + 8 + 16 + 32 + 16 = 80px) fit in a card 80px tall or more.
    const COMPACT: Layout = Layout {
        padding_px: 8,
        label_font_px: 12,
        label_line_px: Some(16),
        label_clamp_lines: 1,
        label_row_floor: "16px",
        value_font_px: 28,
        value_line_px: Some(32),
        trend_font_px: 12,
        trend_row_px: 16,
        empty_label_class: "chartml-metric-label-compact",
    };

    fn for_height(height: f64) -> &'static Layout {
        if height < COMPACT_BELOW_HEIGHT_PX { &Self::COMPACT } else { &Self::STANDARD }
    }

    fn row_template(&self) -> String {
        format!(
            "[label] minmax({}, max-content) [value] 1fr [trend] minmax({}px, max-content)",
            self.label_row_floor, self.trend_row_px
        )
    }
}

#[derive(Default)]
pub struct MetricRenderer;

impl MetricRenderer {
    pub fn new() -> Self { Self }
}

impl ChartRenderer for MetricRenderer {
    fn draws_own_title(&self) -> bool {
        true
    }

    fn render(&self, data: &DataTable, config: &ChartConfig) -> Result<ChartElement, ChartError> {
        // Get the value field name
        let value_field = config.visualize.value.as_ref()
            .ok_or_else(|| ChartError::MissingField("visualize.value".into()))?;

        // Check for empty data
        if data.is_empty() {
            return Err(ChartError::DataError("No data for metric chart".into()));
        }

        if !data.has_value(0, value_field) {
            return Ok(empty_card(config, value_field));
        }

        Ok(card(data, config, value_field))
    }

    /// A card with no value in its first row keeps its label and says so where
    /// the number would be.
    fn nothing_to_show(&self, data: &DataTable, config: &ChartConfig) -> Option<ChartElement> {
        let value_field = config.visualize.value.as_ref()?;
        (!data.has_value(0, value_field)).then(|| empty_card(config, value_field))
    }

    fn default_dimensions(&self, _spec: &VisualizeSpec) -> Option<Dimensions> {
        Some(Dimensions::new(150.0)) // Metric cards are shorter
    }
}

/// The in-card label: `visualize.label`; else, with a title, the title
/// only when the host shows the card without a heading of its own (so
/// the title appears exactly once, never twice); else, with no title
/// at all, the value field's name so that a card always has a label.
/// A host heading is drawn only for a non-blank title, so a blank
/// title counts as none. A card whose heading carries the title keeps
/// its label row, empty, so that its value lines up with the value of
/// a labelled card beside it (CHA-11).
fn card_label(config: &ChartConfig, value_field: &str) -> (String, bool) {
    let title = config.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    match (&config.visualize.label, title) {
        (Some(label), _) => (label.clone(), false),
        (None, Some(_)) if config.title_heading => (String::new(), false),
        (None, Some(title)) => (title.to_string(), true),
        (None, None) => (value_field.to_string(), false),
    }
}

/// The title font's family, weight and colour, each where the theme or the
/// chart's style sets it, for a label that shows the title.
struct TitleStyle {
    family: Option<String>,
    weight: Option<String>,
    color: Option<String>,
}

fn title_style(theme: &Theme) -> TitleStyle {
    let default = Theme::default();
    TitleStyle {
        family: (theme.title_font_family != default.title_font_family)
            .then(|| theme.title_font_family.clone()),
        weight: (theme.title_font_weight != default.title_font_weight)
            .then(|| theme.title_font_weight.to_string()),
        color: theme.title_color.clone(),
    }
}

/// The card of a metric with no value: its label, and "No data" where the
/// number would be. A missing value is not an error, and there is nothing to
/// compare, so it has no trend. It is drawn as SVG, which a picture renderer
/// paints and HTML it does not.
fn empty_card(config: &ChartConfig, value_field: &str) -> ChartElement {
    let mut card = no_data::element(config);
    // Lets the stylesheet shrink it in a row as the card with a value shrinks.
    if let ChartElement::Svg { class, .. } = &mut card {
        class.push_str(" chartml-metric-empty");
    }
    let (label, label_is_title) = card_label(config, value_field);
    if label.is_empty() {
        return card;
    }
    let layout = Layout::for_height(config.height);
    let theme = &config.theme;
    let mut font_family = theme.label_font_family.clone();
    let mut font_weight = None;
    let mut fill = theme.text_secondary.clone();
    // The class of the layout lets the stylesheet move the label by the
    // host's `--chartml-metric-card-padding`, which an SVG position cannot read.
    let mut class = format!("chartml-metric-label {}", layout.empty_label_class);
    // As on the card with a value, a label that shows the title takes the
    // title's family, weight and colour where they are set.
    if label_is_title {
        let style = title_style(theme);
        if let Some(family) = style.family {
            font_family = family;
        }
        font_weight = style.weight;
        if let Some(color) = style.color {
            fill = color;
            class = format!("{class} explicit-paint");
        }
    }
    let padding = f64::from(layout.padding_px);
    let metrics = TextMetrics {
        font_size_px: f64::from(layout.label_font_px),
        ..TextMetrics::default()
    };
    if let ChartElement::Svg { children, .. } = &mut card {
        let width = config.width - 2.0 * padding;
        let lines = label_lines(&label, width, &metrics, layout.label_clamp_lines as usize);
        let line_px = layout.label_line_px.map_or(metrics.font_size_px * 1.3, f64::from);
        let lines = lines.into_iter().enumerate().map(|(i, content)| ChartElement::Text {
            x: config.width / 2.0,
            y: padding + metrics.font_size_px + i as f64 * line_px,
            content,
            anchor: TextAnchor::Middle,
            dominant_baseline: None,
            transform: None,
            font_family: Some(font_family.clone()),
            font_size: Some(format!("{}px", layout.label_font_px)),
            font_weight: font_weight.clone(),
            letter_spacing: None,
            text_transform: None,
            fill: Some(fill.clone()),
            class: class.clone(),
            data: None,
        });
        children.splice(0..0, lines);
    }
    card
}

/// Whether a line may break before and after `c` without a space, as it may
/// between Chinese, Japanese and Korean characters.
fn breaks_around(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}')
}

/// Punctuation that a line does not start with.
const NEVER_STARTS_A_LINE: &str = "、。，．！？：；）」』】";

/// The parts of `label` that a line does not break inside, each with whether a
/// space comes before it. A line also ends after a hyphen.
fn label_parts(label: &str) -> Vec<(bool, String)> {
    let mut parts: Vec<(bool, String)> = Vec::new();
    for word in label.split_whitespace() {
        let mut space = true;
        let mut part = String::new();
        for c in word.chars() {
            if breaks_around(c) && !part.is_empty() {
                parts.push((std::mem::take(&mut space), std::mem::take(&mut part)));
            }
            if part.is_empty() && !space && NEVER_STARTS_A_LINE.contains(c) {
                if let Some((_, last)) = parts.last_mut() {
                    last.push(c);
                    continue;
                }
            }
            part.push(c);
            if c == '-' || breaks_around(c) {
                parts.push((std::mem::take(&mut space), std::mem::take(&mut part)));
            }
        }
        if !part.is_empty() {
            parts.push((space, part));
        }
    }
    parts
}

/// The width of a line of a label. `measure_text` knows Latin widths only, so
/// a Chinese, Japanese or Korean character is counted as the em it takes.
fn label_width(text: &str, metrics: &TextMetrics) -> f64 {
    let (wide, rest): (String, String) =
        text.chars().partition(|&c| breaks_around(c) || NEVER_STARTS_A_LINE.contains(c));
    measure_text(&rest, metrics) + wide.chars().count() as f64 * metrics.font_size_px
}

/// `line`, ending in an ellipsis where it is wider than `width`.
fn fit_line(mut line: String, width: f64, metrics: &TextMetrics) -> String {
    if label_width(&line, metrics) <= width {
        return line;
    }
    while line.pop().is_some() && label_width(&format!("{line}\u{2026}"), metrics) > width {}
    line.push('\u{2026}');
    line
}

/// `label` on up to `max_lines` lines of `width`, broken where the label of a
/// card with a value breaks; what does not fit ends in an ellipsis.
fn label_lines(label: &str, width: f64, metrics: &TextMetrics, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for (space, part) in label_parts(label) {
        let full = lines.len() >= max_lines;
        let gap = if space { " " } else { "" };
        match lines.last_mut() {
            Some(line) if full || label_width(&format!("{line}{gap}{part}"), metrics) <= width => {
                line.push_str(gap);
                line.push_str(&part);
            }
            _ => lines.push(part),
        }
    }
    lines.into_iter().map(|line| fit_line(line, width, metrics)).collect()
}

/// The metric card for the first row of `data`.
fn card(data: &DataTable, config: &ChartConfig, value_field: &str) -> ChartElement {
    let viz = &config.visualize;
    let layout = Layout::for_height(config.height);

    let raw_value = data.get_f64(0, value_field);

    // Format the value
    let formatted_value = match raw_value {
        // A value that is not a number.
        None => "\u{2014}".to_string(),
        Some(n) => {
            if let Some(fmt_str) = &viz.format {
                NumberFormatter::new(fmt_str).format(n)
            } else {
                format!("{}", n)
            }
        }
    };

    let (label, label_is_title) = card_label(config, value_field);

    // Build the metric card using Div/Span elements
    let mut card_children: Vec<ChartElement> = Vec::new();

    // Label
    let mut label_style = HashMap::from([
            ("font-size".to_string(), format!("{}px", layout.label_font_px)),
            ("color".to_string(), format!("var(--chartml-text-secondary, {})", config.theme.text_secondary)),
            ("grid-row".to_string(), "label".to_string()),
            ("grid-column".to_string(), "1".to_string()),
            // `justify-items: center` makes every child fit-content sized, and
            // fit-content has a min-content floor — a label with no break
            // opportunity (the auto-derived field name below is snake_case)
            // would otherwise grow its own box past the column and bleed
            // outside the card, since `overflow: hidden` clips the span's
            // contents, not the span's overflow of its grid area.
            ("max-width".to_string(), "100%".to_string()),
            ("display".to_string(), "-webkit-box".to_string()),
            ("-webkit-box-orient".to_string(), "vertical".to_string()),
            ("-webkit-line-clamp".to_string(), layout.label_clamp_lines.to_string()),
            ("overflow".to_string(), "hidden".to_string()),
            ("text-align".to_string(), "center".to_string()),
        ]);
    if let Some(line_px) = layout.label_line_px {
        label_style.insert("line-height".to_string(), format!("{line_px}px"));
    }
    // A label that shows the title takes the title font's family, weight
    // and colour where the theme or the chart's style sets them. Its size
    // stays the card's own, which is fitted to the card.
    if label_is_title {
        let style = title_style(&config.theme);
        let overrides = [("font-family", style.family), ("font-weight", style.weight), ("color", style.color)];
        for (property, value) in overrides {
            if let Some(value) = value {
                label_style.insert(property.to_string(), value);
            }
        }
    }
    card_children.push(ChartElement::Span {
        class: "chartml-metric-label".to_string(),
        style: label_style,
        content: label,
    });

    // Value
    let mut value_style = HashMap::from([
            ("font-size".to_string(), value_font_size(layout, &formatted_value)),
            ("font-weight".to_string(), "bold".to_string()),
            ("color".to_string(), format!("var(--chartml-text, {})", config.theme.text)),
            ("grid-row".to_string(), "value".to_string()),
            ("grid-column".to_string(), "1".to_string()),
            // As wide as the number, out into the padding, which is as far
            // as the size above lets it reach in a wide font.
            ("width".to_string(), "max-content".to_string()),
            ("max-width".to_string(), format!("calc(100% + {0} + {0})", layout.padding())),
            ("justify-self".to_string(), "center".to_string()),
            ("align-self".to_string(), "center".to_string()),
            ("text-align".to_string(), "center".to_string()),
            // A card too narrow for the value even at its smallest breaks
            // it rather than cutting it. A card in a grid is narrower than
            // `config.width`, so this cannot be decided here.
            ("overflow-wrap".to_string(), "anywhere".to_string()),
        ]);
    if let Some(line_px) = layout.value_line_px {
        value_style.insert("line-height".to_string(), format!("{line_px}px"));
    }
    card_children.push(ChartElement::Span {
        class: "chartml-metric-value".to_string(),
        style: value_style,
        content: formatted_value,
    });

    // Comparison/trend (if compareWith is specified). Trend is only meaningful
    // when the primary value is numeric — skip entirely when null.
    if let (Some(raw_value), Some(compare_field)) = (raw_value, &viz.compare_with) {
        if let Some(compare_value) = data.get_f64(0, compare_field) {
            let change = raw_value - compare_value;
            let pct_change = if compare_value != 0.0 {
                (change / compare_value) * 100.0
            } else {
                0.0
            };

            let invert = viz.invert_trend.unwrap_or(false);
            let is_positive = if invert { change < 0.0 } else { change > 0.0 };
            let trend_color = if change == 0.0 {
                format!("var(--chartml-text-secondary, {})", config.theme.text_secondary)
            } else if is_positive {
                "#34a853".to_string() // green
            } else {
                "#dc3545".to_string() // red
            };

            let arrow = if change > 0.0 { "↑" } else if change < 0.0 { "↓" } else { "→" };
            let trend_text = format!("{} {:.1}%", arrow, pct_change.abs());

            card_children.push(ChartElement::Span {
                class: "chartml-metric-trend".to_string(),
                style: HashMap::from([
                    ("font-size".to_string(), format!("{}px", layout.trend_font_px)),
                    ("color".to_string(), trend_color),
                    ("grid-row".to_string(), "trend".to_string()),
                    ("grid-column".to_string(), "1".to_string()),
                    ("max-width".to_string(), "100%".to_string()),
                    // Pin the line box to a fixed px height so the trend row
                    // reserved on the card (`Layout::trend_row_px`) is
                    // exactly the height this span occupies. Without it the
                    // line box is font-dependent and the reservation would
                    // only approximately match the rendered trend.
                    ("line-height".to_string(), format!("{}px", layout.trend_row_px)),
                    ("align-self".to_string(), "end".to_string()),
                    ("text-align".to_string(), "center".to_string()),
                ]),
                content: trend_text,
            });
        }
    }

    // The card is a single-column grid. The explicit column plus
    // `justify-items: center` is what actually centres the children in the
    // card — without it the children auto-place into implicit columns that
    // are packed at the start of the card, which reads as left-aligned no
    // matter how much `text-align: center` the spans carry.
    //
    // The trend gets its own row rather than sharing the value cell, so the
    // two can never vertically overlap on a short card. That row is
    // *reserved* — `minmax(trend_row_px, max-content)`, mirroring the
    // label row's `minmax(2.5em, max-content)` idiom — rather than `auto`.
    // An `auto` row collapses to zero when no trend is rendered, and the
    // `1fr` value track absorbs the difference, which would move the big
    // number's centre depending on whether a sibling card happens to have a
    // comparison. Reserving it keeps every card's value band in the same
    // place, which is the KYO-131 promise.
    ChartElement::Div {
        class: "chartml-metric-card".to_string(),
        style: HashMap::from([
            ("display".to_string(), "grid".to_string()),
            ("grid-template-rows".to_string(), layout.row_template()),
            ("grid-template-columns".to_string(), "minmax(0, 1fr)".to_string()),
            ("justify-items".to_string(), "center".to_string()),
            ("padding".to_string(), layout.padding()),
            // What the value's size is measured against.
            ("container-type".to_string(), "inline-size".to_string()),
            // A size container has no width of its own, so in a parent sized
            // by its content (a flex row, an inline block) it would collapse
            // to its padding. It fills its parent, as the SVG of a card with
            // no value does, and asks for the chart's width where the parent
            // asks it.
            ("width".to_string(), "100%".to_string()),
            ("min-width".to_string(), "0".to_string()),
            (
                "contain-intrinsic-inline-size".to_string(),
                format!("calc({}px - {1} - {1})", config.width, layout.padding()),
            ),
            ("height".to_string(), "100%".to_string()),
            ("box-sizing".to_string(), "border-box".to_string()),
        ]),
        children: card_children,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use chartml_core::data::Row;
    use chartml_core::element::count_elements;
    use serde_json::json;

    fn make_metric_data() -> DataTable {
        let rows: Vec<Row> = vec![
            [("current".to_string(), json!(1234567)), ("previous".to_string(), json!(1100000))].into_iter().collect(),
        ];
        DataTable::from_rows(&rows).unwrap()
    }

    fn make_metric_config() -> ChartConfig {
        let viz: chartml_core::spec::VisualizeSpec = serde_yaml::from_str(r#"
            type: metric
            value: current
            label: "Total Revenue"
            format: "$,.0f"
            compareWith: previous
        "#).unwrap();
        ChartConfig {
            visualize: viz,
            title: None,
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        }
    }

    #[test]
    fn metric_renders() {
        let renderer = MetricRenderer::new();
        let result = renderer.render(&make_metric_data(), &make_metric_config());
        assert!(result.is_ok(), "Metric render failed: {:?}", result.err());
    }

    #[test]
    fn metric_has_formatted_value() {
        let renderer = MetricRenderer::new();
        let element = renderer.render(&make_metric_data(), &make_metric_config()).unwrap();
        // Should have a Span with the formatted value "$1,234,567"
        let span_count = count_elements(&element, &|e| matches!(e, ChartElement::Span { .. }));
        assert!(span_count >= 2, "Should have label + value spans, got {}", span_count);
    }

    /// Render a single-value metric card that has no `visualize.format` and
    /// return the value span's content.
    fn render_unformatted_value(value: serde_json::Value) -> String {
        let rows: Vec<Row> = vec![[("current".to_string(), value)].into_iter().collect()];
        let data = DataTable::from_rows(&rows).expect("DataTable::from_rows should succeed");

        let viz: chartml_core::spec::VisualizeSpec =
            serde_yaml::from_str("type: metric\nvalue: current\n")
                .expect("metric VisualizeSpec YAML should parse");
        let config = ChartConfig {
            visualize: viz,
            title: None,
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };

        let element = MetricRenderer::new()
            .render(&data, &config)
            .expect("a metric without a format must render");

        let children = match element {
            ChartElement::Div { children, .. } => children,
            other => panic!("root must be Div, got {other:?}"),
        };
        match children.get(1) {
            Some(ChartElement::Span { content, .. }) => content.clone(),
            other => panic!("value child must be Span, got {other:?}"),
        }
    }

    /// Render a metric card. `title_heading` says whether the host draws the
    /// title as a heading above the card (the Leptos component does).
    fn rendered_card(title: Option<&str>, label: Option<&str>, title_heading: bool) -> ChartElement {
        let label_line = label.map(|l| format!("label: \"{l}\"\n")).unwrap_or_default();
        let viz: chartml_core::spec::VisualizeSpec =
            serde_yaml::from_str(&format!("type: metric\nvalue: total_revenue\n{label_line}"))
                .expect("metric VisualizeSpec YAML should parse");
        let config = ChartConfig {
            visualize: viz,
            title: title.map(str::to_string),
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading,
        };
        let rows: Vec<Row> = vec![[("total_revenue".to_string(), json!(1234567))].into_iter().collect()];
        let data = DataTable::from_rows(&rows).expect("DataTable::from_rows should succeed");
        MetricRenderer::new().render(&data, &config).expect("metric must render")
    }

    /// The label span's content (the card's first child).
    fn rendered_label(title: Option<&str>, label: Option<&str>, title_heading: bool) -> String {
        let children = match rendered_card(title, label, title_heading) {
            ChartElement::Div { children, .. } => children,
            other => panic!("root must be Div, got {other:?}"),
        };
        match children.first() {
            Some(ChartElement::Span { class, content, .. }) => {
                assert_eq!(class, "chartml-metric-label");
                content.clone()
            }
            other => panic!("label child must be Span, got {other:?}"),
        }
    }

    fn count_text(card: &ChartElement, text: &str) -> usize {
        count_elements(card, &|e| matches!(e, ChartElement::Span { content, .. } if content == text))
    }

    #[test]
    fn metric_label_falls_back_to_the_field_name_only_with_no_title() {
        // CHA-41: with neither `visualize.label` nor a chart title the card
        // shows the value field's name, so a card always has a label.
        for heading in [false, true] {
            assert_eq!(rendered_label(None, None, heading), "total_revenue");
            // A label always wins, and the title never appears beside it.
            assert_eq!(rendered_label(Some("Q3"), Some("Revenue"), heading), "Revenue");
            assert_eq!(rendered_label(None, Some("Revenue"), heading), "Revenue");
            assert_eq!(count_text(&rendered_card(Some("Q3"), Some("Revenue"), heading), "Q3"), 0);
        }
    }

    #[test]
    fn title_only_metric_shows_its_title_once_whether_or_not_the_host_draws_a_heading() {
        // CHA-49: the renderer emits no chart-title element. A host that draws
        // the heading (title_heading) shows the title there, so the card has
        // an empty label and no field name; a host that shows the SVG alone
        // (React, markdown, PNG, the test runner) gets the title in the card.
        let with_heading = rendered_card(Some("Q3"), None, true);
        assert_eq!(rendered_label(Some("Q3"), None, true), "");
        assert_eq!(count_text(&with_heading, "Q3"), 0);
        assert_eq!(count_text(&with_heading, "total_revenue"), 0);

        let alone = rendered_card(Some("Q3"), None, false);
        assert_eq!(rendered_label(Some("Q3"), None, false), "Q3");
        assert_eq!(count_text(&alone, "Q3"), 1);
        assert_eq!(count_elements(&alone, &|e| matches!(e, ChartElement::Text { class, .. } if class == "chart-title")), 0);

        // A blank title is no title: the host draws no heading for it.
        assert_eq!(rendered_label(Some("  "), None, true), "total_revenue");
        assert_eq!(rendered_label(Some("  "), None, false), "total_revenue");
    }

    #[test]
    fn title_only_card_keeps_the_label_row_so_values_align_with_a_labelled_card() {
        // CHA-49 / CHA-11: a title-only card (heading above) beside a labelled
        // card must keep the same grid and the same label span, only empty, so
        // the two value bands stay on one line.
        let strip = |card: ChartElement| match card {
            ChartElement::Div { style, children, .. } => {
                let kids: Vec<(String, HashMap<String, String>)> = children
                    .into_iter()
                    .map(|c| match c {
                        ChartElement::Span { class, style, .. } => (class, style),
                        other => panic!("card child must be Span, got {other:?}"),
                    })
                    .collect();
                (style, kids)
            }
            other => panic!("root must be Div, got {other:?}"),
        };
        let labelled = strip(rendered_card(None, Some("Revenue"), true));
        let title_only = strip(rendered_card(Some("Q3"), None, true));
        assert_eq!(labelled, title_only);
    }

    #[test]
    fn metric_without_format_shows_the_raw_number() {
        // CHA-29: with no `visualize.format` the card prints the raw f64 via
        // `format!("{}", n)` — no thousands separators, no currency or unit
        // symbols and no fixed decimals. `docs/docs/spec.md` documents exactly
        // these outputs, so this test pins them: if the renderer's default ever
        // changes, the spec has to change with it.
        let cases: Vec<(serde_json::Value, &str)> = vec![
            // The example the spec uses: a large integer stays ungrouped.
            (json!(1234567), "1234567"),
            // A float keeps its fractional digits and gains no separators.
            (json!(1234567.89), "1234567.89"),
            (json!(0.125), "0.125"),
            // Shortest round-trip decimal, not a rounded display string.
            (json!(0.30000000000000004_f64), "0.30000000000000004"),
            // Negatives keep their sign, with or without a fraction.
            (json!(-1234567), "-1234567"),
            (json!(-1234567.89), "-1234567.89"),
            (json!(-2.5), "-2.5"),
            // Whole numbers print with no decimal point.
            (json!(0), "0"),
            (json!(100), "100"),
            // Large values print in full and never switch to scientific
            // notation; above 2^53 the digits are limited by f64 precision,
            // so 9007199254740993 arrives as the nearest f64.
            (json!(1234567890123456_i64), "1234567890123456"),
            (json!(1e21), "1000000000000000000000"),
            (json!(9007199254740993_i64), "9007199254740992"),
        ];

        for (value, expected) in cases {
            assert_eq!(
                render_unformatted_value(value.clone()),
                expected,
                "no-format metric output drifted for data value {value}",
            );
        }
    }

    #[test]
    fn metric_has_trend_indicator() {
        let renderer = MetricRenderer::new();
        let element = renderer.render(&make_metric_data(), &make_metric_config()).unwrap();
        // Should have 3 spans: label, value, trend
        let span_count = count_elements(&element, &|e| matches!(e, ChartElement::Span { .. }));
        assert_eq!(span_count, 3, "Should have label + value + trend spans");
    }

    #[test]
    fn metric_inverted_trend() {
        let viz: chartml_core::spec::VisualizeSpec = serde_yaml::from_str(r#"
            type: metric
            value: current
            format: ".2%"
            compareWith: previous
            invertTrend: true
        "#).unwrap();
        let config = ChartConfig {
            visualize: viz,
            title: None,
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };
        // Error rate going down (0.023 < 0.031) should be green with invertTrend
        let rows: Vec<Row> = vec![
            [("current".to_string(), json!(0.023)), ("previous".to_string(), json!(0.031))].into_iter().collect(),
        ];
        let data = DataTable::from_rows(&rows).unwrap();
        let renderer = MetricRenderer::new();
        let result = renderer.render(&data, &config);
        assert!(result.is_ok());
    }

    #[test]
    fn metric_default_dimensions() {
        let renderer = MetricRenderer::new();
        let dims = renderer.default_dimensions(&serde_yaml::from_str("type: metric").unwrap());
        assert_eq!(dims.unwrap().height, 150.0);
    }

    #[test]
    fn metric_empty_data_errors() {
        let renderer = MetricRenderer::new();
        let data = DataTable::from_rows(&Vec::<Row>::new()).unwrap();
        assert!(renderer.render(&data, &make_metric_config()).is_err());
    }

    #[test]
    fn metric_null_value_renders_no_data() {
        // A null value (JSON null) says "No data" instead of an error.
        let rows: Vec<Row> = vec![
            [("current".to_string(), serde_json::Value::Null)].into_iter().collect(),
        ];
        let data = DataTable::from_rows(&rows).unwrap();

        let viz: chartml_core::spec::VisualizeSpec = serde_yaml::from_str(r#"
            type: metric
            value: current
            label: "Revenue"
            format: "$,.0f"
        "#).unwrap();
        let config = ChartConfig {
            visualize: viz,
            title: None,
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };

        let renderer = MetricRenderer::new();
        let element = renderer.render(&data, &config)
            .expect("null value must not error — should say No data");

        assert_eq!(svg_texts(&element), ["Revenue", "No data"]);
    }

    /// The words of an SVG card, in order.
    fn svg_texts(element: &ChartElement) -> Vec<&str> {
        let ChartElement::Svg { children, .. } = element else {
            panic!("root must be Svg, got {element:?}");
        };
        children
            .iter()
            .filter_map(|child| match child {
                ChartElement::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn metric_null_value_skips_trend() {
        // When the primary value is null, the trend span must not be rendered
        // even when compareWith is specified and the comparison field has a value.
        let rows: Vec<Row> = vec![
            [
                ("current".to_string(), serde_json::Value::Null),
                ("previous".to_string(), serde_json::json!(1000)),
            ]
            .into_iter()
            .collect(),
        ];
        let data = DataTable::from_rows(&rows).unwrap();

        let viz: chartml_core::spec::VisualizeSpec = serde_yaml::from_str(r#"
            type: metric
            value: current
            label: "Revenue"
            compareWith: previous
        "#).unwrap();
        let config = ChartConfig {
            visualize: viz,
            title: None,
            width: 300.0,
            height: 150.0,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };

        let renderer = MetricRenderer::new();
        let element = renderer.render(&data, &config)
            .expect("null value must not error");

        // Only label + value spans — no trend span.
        assert_eq!(svg_texts(&element), ["Revenue", "No data"], "no trend");
    }

    #[test]
    fn the_label_of_a_card_with_no_value_wraps_as_the_label_of_a_card_with_one() {
        let label = "Average Monthly Revenue Per Paying Account In Europe";
        let lines_at = |height: f64| {
            let viz = serde_yaml::from_str(&format!("type: metric\nvalue: current\nlabel: {label}\n"))
                .expect("metric VisualizeSpec YAML should parse");
            let config = ChartConfig { visualize: viz, width: 200.0, height, ..make_metric_config() };
            let data = DataTable::from_rows(&[Row::from([("current".to_string(), json!(null))])])
                .expect("one row");
            let element = MetricRenderer::new().render(&data, &config).expect("metric must render");
            let mut lines: Vec<String> = svg_texts(&element).into_iter().map(str::to_string).collect();
            assert_eq!(lines.pop().as_deref(), Some("No data"));
            lines
        };

        let standard = lines_at(150.0);
        assert_eq!(standard.len(), 2, "{standard:?}");
        assert!(label.starts_with(&standard[0]) && standard[1].ends_with('\u{2026}'), "{standard:?}");
        let compact = lines_at(100.0);
        assert_eq!(compact.len(), 1, "{compact:?}");
        assert!(compact[0].ends_with('\u{2026}'), "{compact:?}");
    }

    #[test]
    fn a_label_also_breaks_after_a_hyphen_and_between_cjk_characters() {
        let metrics = TextMetrics { font_size_px: 14.0, ..TextMetrics::default() };
        for label in ["Year-over-year-revenue-growth", "月間経常収益の合計と前年比の推移"] {
            let width = label_width(label, &metrics) * 0.7;
            let lines = label_lines(label, width, &metrics, 2);
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert_eq!(lines.concat(), label, "nothing is cut or added");
        }
        // Each of these characters is as wide as the font is tall, and a full
        // stop stays with the character before it.
        assert_eq!(label_lines("月間経常収益。合計", 98.0, &metrics, 3), ["月間経常収益。", "合計"]);
        assert_eq!(label_lines("月間経常収益。合計", 98.0 - 1.0, &metrics, 3), ["月間経常収", "益。合計"]);
        assert_eq!(label_lines("月間経常収益の合計", 56.0, &metrics, 1), ["月間経\u{2026}"]);
    }

    /// Split a `grid-template-*` value into its tokens, keeping bracketed line
    /// names (`[label]`) and parenthesised functions (`minmax(0, 1fr)`) whole.
    fn tokenize_track_list(template: &str) -> Vec<String> {
        let mut tokens: Vec<String> = Vec::new();
        let mut current = String::new();
        let mut paren_depth = 0usize;
        let mut in_brackets = false;

        let flush = |current: &mut String, tokens: &mut Vec<String>| {
            if !current.is_empty() {
                tokens.push(std::mem::take(current));
            }
        };

        for ch in template.chars() {
            match ch {
                '[' => {
                    flush(&mut current, &mut tokens);
                    in_brackets = true;
                    current.push(ch);
                }
                ']' => {
                    current.push(ch);
                    in_brackets = false;
                    flush(&mut current, &mut tokens);
                }
                '(' => {
                    paren_depth += 1;
                    current.push(ch);
                }
                ')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    current.push(ch);
                }
                c if c.is_whitespace() && paren_depth == 0 && !in_brackets => {
                    flush(&mut current, &mut tokens);
                }
                c => current.push(c),
            }
        }
        flush(&mut current, &mut tokens);
        tokens
    }

    /// Count the explicit tracks in a `grid-template-*` value.
    ///
    /// Parenthesised argument lists (`minmax(0, 1fr)`) collapse to a single
    /// token and bracketed line names (`[label]`) are dropped, so the result is
    /// the number of actual grid tracks the declaration defines.
    fn count_explicit_tracks(template: &str) -> usize {
        tokenize_track_list(template)
            .iter()
            .filter(|t| !t.starts_with('['))
            .count()
    }

    /// The track sizing function that follows the named grid line `name`.
    fn track_after_line_name(template: &str, name: &str) -> Option<String> {
        let tokens = tokenize_track_list(template);
        let marker = format!("[{name}]");
        let idx = tokens.iter().position(|t| *t == marker)?;
        tokens.get(idx + 1).cloned()
    }

    /// The guaranteed minimum height a track sizing function reserves, in px.
    ///
    /// `minmax(20px, max-content)` reserves 20px; `20px` reserves 20px. Anything
    /// whose floor is content-derived (`auto`, `max-content`, `1fr`, `2.5em` —
    /// an `em` resolves against the *container's* font size, not the item's, so
    /// it is not a dependable reservation for a differently-sized child)
    /// reserves nothing this test can rely on, and yields `None`.
    fn reserved_floor_px(track: &str) -> Option<f64> {
        let floor = match track.strip_prefix("minmax(") {
            Some(args) => args.split(',').next()?.trim().to_string(),
            None => track.trim().to_string(),
        };
        floor.strip_suffix("px")?.parse::<f64>().ok()
    }

    /// Render one metric card and return `(card style, child spans)`.
    fn render_metric_card(
        label: &str,
        compare: bool,
        width: f64,
        height: f64,
    ) -> (HashMap<String, String>, Vec<ChartElement>) {
        let compare_line = if compare { "compareWith: previous" } else { "" };
        let viz: chartml_core::spec::VisualizeSpec = serde_yaml::from_str(&format!(
            r#"
            type: metric
            value: current
            label: "{label}"
            format: "$,.0f"
            {compare_line}
            "#
        ))
        .expect("metric VisualizeSpec YAML should parse");
        let config = ChartConfig {
            visualize: viz,
            title: None,
            width,
            height,
            colors: vec![],
            theme: chartml_core::theme::Theme::default(),
            table_page: None,
            title_heading: false,
        };

        let rows: Vec<Row> = vec![[
            ("current".to_string(), json!(1234567)),
            ("previous".to_string(), json!(1100000)),
        ]
        .into_iter()
        .collect()];
        let data = DataTable::from_rows(&rows).expect("DataTable::from_rows should succeed");

        let element = MetricRenderer::new()
            .render(&data, &config)
            .unwrap_or_else(|e| panic!("render failed for {label:?} (compare={compare}): {e:?}"));

        match element {
            ChartElement::Div { class, style, children } => {
                assert_eq!(class, "chartml-metric-card", "card outer class drifted");
                (style, children)
            }
            other => panic!("card {label:?} must render as a Div, got {other:?}"),
        }
    }

    #[test]
    fn metric_cards_produce_consistent_grid_styles_for_alignment() {
        // KYO-131: side-by-side metric cards on a dashboard row must align their
        // labels and values vertically. Alignment holds because every card emits
        // the same CSS grid template plus identical grid-row / grid-column /
        // clamp / align-self styles on the label and value spans. This test locks
        // those style outputs in so the alignment contract can't drift silently.
        let labels = [
            "Users",
            "Total Active Customers",
            "Average Monthly Revenue Per Paying Account",
            "Conversion Rate",
        ];

        let rendered: Vec<(HashMap<String, String>, Vec<ChartElement>)> = labels
            .iter()
            .map(|label| render_metric_card(label, false, 300.0, 150.0))
            .collect();

        // Extract the canonical grid template once from the first card.
        let expected_grid_template = rendered[0]
            .0
            .get("grid-template-rows")
            .expect("first card must have grid-template-rows")
            .clone();
        assert_eq!(
            expected_grid_template,
            "[label] minmax(2.5em, max-content) [value] 1fr [trend] minmax(20px, max-content)",
            "canonical grid-template-rows drifted from KYO-131 contract",
        );

        for (i, (style, children)) in rendered.iter().enumerate() {
            let label = labels[i];

            // Outer card: grid container styles that enable row-track alignment.
            assert_eq!(
                style.get("display").map(String::as_str),
                Some("grid"),
                "card {i} ({label:?}) outer display drifted",
            );
            assert_eq!(
                style.get("grid-template-rows"),
                Some(&expected_grid_template),
                "card {i} ({label:?}) outer grid-template-rows drifted",
            );
            assert_eq!(
                style.get("grid-template-columns").map(String::as_str),
                Some("minmax(0, 1fr)"),
                "card {i} ({label:?}) outer grid-template-columns drifted",
            );
            assert_eq!(
                style.get("justify-items").map(String::as_str),
                Some("center"),
                "card {i} ({label:?}) outer justify-items drifted",
            );
            assert_eq!(
                style.get("height").map(String::as_str),
                Some("100%"),
                "card {i} ({label:?}) outer height drifted",
            );
            assert_eq!(
                style.get("box-sizing").map(String::as_str),
                Some("border-box"),
                "card {i} ({label:?}) outer box-sizing drifted",
            );

            // Label span is always children[0]; value span always children[1].
            let label_span = children
                .first()
                .unwrap_or_else(|| panic!("card {i} ({label:?}) missing label span"));
            let value_span = children
                .get(1)
                .unwrap_or_else(|| panic!("card {i} ({label:?}) missing value span"));

            match label_span {
                ChartElement::Span { class, style, .. } => {
                    assert_eq!(
                        class, "chartml-metric-label",
                        "card {i} ({label:?}) label class drifted",
                    );
                    assert_eq!(
                        style.get("grid-row").map(String::as_str),
                        Some("label"),
                        "card {i} ({label:?}) label grid-row drifted",
                    );
                    assert_eq!(
                        style.get("grid-column").map(String::as_str),
                        Some("1"),
                        "card {i} ({label:?}) label grid-column drifted",
                    );
                    assert_eq!(
                        style.get("display").map(String::as_str),
                        Some("-webkit-box"),
                        "card {i} ({label:?}) label display drifted",
                    );
                    assert_eq!(
                        style.get("-webkit-box-orient").map(String::as_str),
                        Some("vertical"),
                        "card {i} ({label:?}) label -webkit-box-orient drifted",
                    );
                    assert_eq!(
                        style.get("-webkit-line-clamp").map(String::as_str),
                        Some("2"),
                        "card {i} ({label:?}) label -webkit-line-clamp drifted",
                    );
                    assert_eq!(
                        style.get("overflow").map(String::as_str),
                        Some("hidden"),
                        "card {i} ({label:?}) label overflow drifted",
                    );
                }
                other => panic!("card {i} ({label:?}) label child must be Span, got {other:?}"),
            }

            match value_span {
                ChartElement::Span { class, style, .. } => {
                    assert_eq!(
                        class, "chartml-metric-value",
                        "card {i} ({label:?}) value class drifted",
                    );
                    assert_eq!(
                        style.get("grid-row").map(String::as_str),
                        Some("value"),
                        "card {i} ({label:?}) value grid-row drifted",
                    );
                    assert_eq!(
                        style.get("grid-column").map(String::as_str),
                        Some("1"),
                        "card {i} ({label:?}) value grid-column drifted",
                    );
                    assert_eq!(
                        style.get("align-self").map(String::as_str),
                        Some("center"),
                        "card {i} ({label:?}) value align-self drifted",
                    );
                }
                other => panic!("card {i} ({label:?}) value child must be Span, got {other:?}"),
            }
        }
    }

    #[test]
    fn metric_card_children_are_centred_in_a_single_explicit_column() {
        // CHA-11: metric card content must be horizontally centred in the card.
        //
        // Centring is a *positional* property of the grid, so this test derives
        // it from the placement of each child rather than string-matching the
        // emitted CSS. The pre-existing guards (SVG snapshots and the
        // cross-card consistency test) compare markup for equality, which is
        // exactly why the regression shipped: styles that are identical across
        // cards and byte-stable across runs can still be uniformly wrong.
        //
        // 300x150 is the renderer's own default and the size at which layout
        // defects show most clearly, 800x400 the size the snapshot fixtures
        // render at; 240x120 and 200x100 are short dashboard tiles, which use
        // the compact layout (CHA-14).
        for (width, height) in [(300.0, 150.0), (800.0, 400.0), (240.0, 120.0), (200.0, 100.0)] {
            for compare in [true, false] {
                let case = format!("{width}x{height} compare={compare}");
                let (card_style, children) =
                    render_metric_card("Average Monthly Revenue Per Paying Account", compare, width, height);
                let expected_children = if compare { 3 } else { 2 };
                assert_eq!(
                    children.len(),
                    expected_children,
                    "{case}: expected {expected_children} child spans",
                );

                // 1. The card defines exactly one explicit column, and items are
                //    centred within it. Without an explicit column track there is
                //    nothing spanning the card's content box for the children to
                //    be centred in.
                let columns = card_style
                    .get("grid-template-columns")
                    .unwrap_or_else(|| panic!("{case}: card must declare grid-template-columns"));
                assert!(
                    !columns.contains("repeat("),
                    "{case}: grid-template-columns must not use repeat() — the single-column \
                     invariant cannot be verified through it (got {columns:?})",
                );
                assert_eq!(
                    count_explicit_tracks(columns),
                    1,
                    "{case}: card must define exactly one explicit column track, got {columns:?}",
                );
                assert_eq!(
                    card_style.get("justify-items").map(String::as_str),
                    Some("center"),
                    "{case}: card must centre its items within the column track",
                );

                // 2. Every child carries an explicit grid-column. This is the
                //    direct guard against the root cause: a child left to
                //    auto-placement is put into an *implicit* column of its own,
                //    which sits outside the explicit (centred) column and drags
                //    the layout off-centre.
                // 3. Every child caps its width at the column. `justify-items:
                //    center` sizes items fit-content, and fit-content has a
                //    min-content floor — an unbreakable string would otherwise
                //    grow the item's box past the column and bleed outside the
                //    card, over neighbouring cards and out of the viewBox.
                // 4. No two children may share a cell (they would visually
                //    overlap), and no child may sit outside column 1.
                let mut cells: Vec<(String, String)> = Vec::new();
                for (i, child) in children.iter().enumerate() {
                    let (class, style) = match child {
                        ChartElement::Span { class, style, .. } => (class, style),
                        other => panic!("{case}: child {i} must be a Span, got {other:?}"),
                    };
                    let row = style
                        .get("grid-row")
                        .unwrap_or_else(|| panic!("{case}: {class} must declare grid-row"))
                        .clone();
                    let column = style
                        .get("grid-column")
                        .unwrap_or_else(|| {
                            panic!(
                                "{case}: {class} has no explicit grid-column — it would \
                                 auto-place into an implicit column and break centring"
                            )
                        })
                        .clone();
                    assert_eq!(
                        column, "1",
                        "{case}: {class} must sit in the single explicit column",
                    );
                    // The value may also use the card's padding on each side.
                    let cap = if class == "chartml-metric-value" {
                        "calc(100% + var(--chartml-metric-card-padding, "
                    } else {
                        "100%"
                    };
                    assert!(
                        style.get("max-width").is_some_and(|width| width.starts_with(cap)),
                        "{case}: {class} must cap its width inside the card or unbreakable \
                         content will bleed outside it",
                    );
                    cells.push((row, column));
                }

                let mut distinct = cells.clone();
                distinct.sort();
                distinct.dedup();
                assert_eq!(
                    distinct.len(),
                    cells.len(),
                    "{case}: children must each occupy their own grid cell, got {cells:?}",
                );

                // Every row a child is placed in must be a named line the card's
                // row template actually defines, or the child silently lands in
                // an implicit row outside the shared alignment template.
                let rows_template = card_style
                    .get("grid-template-rows")
                    .unwrap_or_else(|| panic!("{case}: card must declare grid-template-rows"));
                for (row, _) in &cells {
                    assert!(
                        rows_template.contains(&format!("[{row}]")),
                        "{case}: grid-row {row:?} is not a line defined by {rows_template:?}",
                    );
                }

                // 5. The trend row must reserve a fixed, non-zero height on
                //    *every* card, present trend or not. A content-sized row
                //    (`auto`) resolves to 0 without a trend and to the trend's
                //    height with one; the `1fr` value track absorbs the
                //    difference, so the big number's centre would move depending
                //    on whether a sibling card happens to have a comparison —
                //    the block-axis form of the same defect, and invisible to a
                //    string comparison because both cards emit the identical
                //    template either way.
                let trend_track = track_after_line_name(rows_template, "trend").unwrap_or_else(|| {
                    panic!("{case}: row template {rows_template:?} defines no [trend] track")
                });
                let floor = reserved_floor_px(&trend_track).unwrap_or_else(|| {
                    panic!(
                        "{case}: trend track {trend_track:?} reserves no fixed px height — it \
                         collapses on cards without a trend and shifts the value band"
                    )
                });
                assert!(
                    floor > 0.0,
                    "{case}: trend track {trend_track:?} must reserve a non-zero height",
                );

                // The reservation is only honest if the trend span's own line box
                // is that exact height; otherwise the row grows past the floor on
                // the cards that have a trend.
                if let Some(ChartElement::Span { style, .. }) = children.get(2) {
                    assert_eq!(
                        style.get("line-height").map(String::as_str),
                        Some(format!("{floor}px").trim_end_matches(".0")),
                        "{case}: trend line-height must equal the reserved row floor of {floor}px",
                    );
                }
            }
        }
    }

    /// The px a property is drawn at where the host sets no variable.
    fn px(style: &HashMap<String, String>, prop: &str) -> f64 {
        let value = style.get(prop).unwrap_or_else(|| panic!("no {prop} in {style:?}"));
        let fallback = match value.split_once("var(--chartml-metric-") {
            Some((_, rest)) => rest.split_once(", ").and_then(|(_, rest)| rest.split_once(')')).map(|(px, _)| px),
            None => Some(value.as_str()),
        };
        fallback
            .and_then(|v| v.strip_suffix("px"))
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("{prop}: {value:?} is not a px length"))
    }

    fn span_style(children: &[ChartElement], class: &str) -> HashMap<String, String> {
        children
            .iter()
            .find_map(|c| match c {
                ChartElement::Span { class: k, style, .. } if k == class => Some(style.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {class} span"))
    }

    #[test]
    fn short_card_with_a_trend_fits_label_value_and_trend_inside_the_card() {
        // CHA-14: at 200x100 the trend row used to start at y=102, outside the
        // card. Every stacked row's reserved height (padding, label, value
        // line box, trend row) must sum to no more than the card's height, so
        // the trend sits inside it. Row heights are all fixed px in the compact
        // layout, so the sum is exact.
        for (width, height) in [(200.0, 100.0), (240.0, 120.0), (300.0, 149.0), (200.0, 80.0)] {
            let case = format!("{width}x{height}");
            let (card, children) = render_metric_card("Monthly Revenue", true, width, height);
            assert_eq!(children.len(), 3, "{case}: label, value and trend expected");

            let rows = card.get("grid-template-rows").unwrap();
            let label_row = reserved_floor_px(&track_after_line_name(rows, "label").unwrap())
                .unwrap_or_else(|| panic!("{case}: label row {rows:?} has no fixed px floor"));
            let trend_row = reserved_floor_px(&track_after_line_name(rows, "trend").unwrap()).unwrap();
            let value = px(&span_style(&children, "chartml-metric-value"), "line-height");
            let padding = px(&card, "padding");

            let stacked = 2.0 * padding + label_row + value + trend_row;
            assert!(
                stacked <= height,
                "{case}: padding {padding}x2 + label {label_row} + value {value} + trend {trend_row} \
                 = {stacked}px does not fit in {height}px",
            );

            // The label's line box must be what its row reserves, or the row
            // grows past the floor and pushes the trend down.
            let label = span_style(&children, "chartml-metric-label");
            assert_eq!(px(&label, "line-height"), label_row, "{case}: label line box != label row");
            assert_eq!(label.get("-webkit-line-clamp").map(String::as_str), Some("1"), "{case}");
            // The value's line box must hold its glyphs.
            let value_font = px(&span_style(&children, "chartml-metric-value"), "font-size");
            assert!(value >= value_font, "{case}: value line box {value} < font {value_font}");
        }
    }

    #[test]
    fn layout_depends_on_height_alone_so_cards_with_and_without_a_trend_stay_aligned() {
        // CHA-11 / KYO-131: the value band lines up across side-by-side cards
        // only if cards with and without a comparison emit the same card-level
        // layout, whichever layout the height selects.
        for (width, height) in [(200.0, 100.0), (240.0, 120.0), (300.0, 149.0), (300.0, 150.0), (800.0, 400.0)] {
            let (with, with_children) = render_metric_card("Revenue", true, width, height);
            let (without, without_children) = render_metric_card("Revenue", false, width, height);
            assert_eq!(with, without, "{width}x{height}: card style depends on the trend");
            for class in ["chartml-metric-label", "chartml-metric-value"] {
                assert_eq!(
                    span_style(&with_children, class),
                    span_style(&without_children, class),
                    "{width}x{height}: {class} style depends on the trend",
                );
            }
        }
    }

    #[test]
    fn cards_at_the_default_height_and_taller_keep_the_standard_layout() {
        // The standard layout is unchanged by CHA-14: only cards shorter than
        // the renderer's own default height switch to the compact one.
        let (tall, _) = render_metric_card("Revenue", true, 300.0, 150.0);
        assert_eq!(
            tall.get("grid-template-rows").map(String::as_str),
            Some("[label] minmax(2.5em, max-content) [value] 1fr [trend] minmax(20px, max-content)"),
        );
        assert_eq!(px(&tall, "padding"), 20.0);

        let (short, _) = render_metric_card("Revenue", true, 300.0, 149.0);
        assert_eq!(
            short.get("grid-template-rows").map(String::as_str),
            Some("[label] minmax(16px, max-content) [value] 1fr [trend] minmax(16px, max-content)"),
        );
        assert_eq!(px(&short, "padding"), 8.0);
    }

    #[test]
    fn the_value_size_follows_the_card_and_the_hosts_variables() {
        let (card, children) = render_metric_card("Revenue", false, 300.0, 150.0);
        assert_eq!(card.get("container-type").map(String::as_str), Some("inline-size"));
        assert_eq!(card["padding"], "var(--chartml-metric-card-padding, 20px)");
        let value = span_style(&children, "chartml-metric-value");
        let size = &value["font-size"];
        assert!(size.starts_with("max(14px, clamp(min(var(--chartml-metric-value-size, 36px), calc(100cqi / "), "{size}");
        assert!(size.contains("var(--chartml-metric-card-padding, 20px)"), "{size}");
        assert_eq!(value["overflow-wrap"], "anywhere");
        // Only past the width the size allows: the padding on each side.
        assert_eq!(value["width"], "max-content");
        assert_eq!(
            value["max-width"],
            "calc(100% + var(--chartml-metric-card-padding, 20px) + var(--chartml-metric-card-padding, 20px))"
        );
    }

    #[test]
    fn a_value_is_estimated_by_its_longest_word() {
        assert_eq!(longest_word_em("42"), f64::from(65 + 61) * 1.05 / 100.0);
        assert_eq!(longest_word_em("1 000"), longest_word_em("000"));
        assert_eq!(longest_word_em("値段"), 2.1);
    }
}
