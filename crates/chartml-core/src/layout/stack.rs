/// A single stacked data point with baseline and top values.
#[derive(Debug, Clone)]
pub struct StackedPoint {
    /// Category (e.g., month name)
    pub key: String,
    /// Series name (e.g., product line)
    pub series: String,
    /// Bottom of stack (baseline)
    pub y0: f64,
    /// Top of stack (y0 + value)
    pub y1: f64,
    /// The value used for stacking (raw value, or normalized proportion when using Normalize offset)
    pub value: f64,
}

/// Order in which series are stacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackOrder {
    /// Use input order
    None,
    /// Smallest series first (bottom)
    Ascending,
    /// Largest series first (bottom)
    Descending,
}

/// Offset mode for the stack baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackOffset {
    /// Zero baseline (standard stacking)
    None,
    /// Normalize to 0-1 (100% stacked)
    Normalize,
}

/// Computes stacked layout from grouped data.
/// Equivalent to D3's `d3.stack()`.
pub struct StackLayout {
    order: StackOrder,
    offset: StackOffset,
}

impl StackLayout {
    /// Create a new StackLayout with default settings (StackOrder::None, StackOffset::None).
    pub fn new() -> Self {
        Self {
            order: StackOrder::None,
            offset: StackOffset::None,
        }
    }

    /// Set the stacking order.
    pub fn order(mut self, order: StackOrder) -> Self {
        self.order = order;
        self
    }

    /// Set the stacking offset.
    pub fn offset(mut self, offset: StackOffset) -> Self {
        self.offset = offset;
        self
    }

    /// Compute stacked layout.
    ///
    /// # Arguments
    /// - `keys`: the categories (x-axis values), e.g., \["Jan", "Feb", "Mar"\]
    /// - `series_names`: the series (stacking groups), e.g., \["Hardware", "Software", "Services"\]
    /// - `values`: a 2D structure where `values[series_index][key_index]` = the value
    ///   (outer = series, inner = keys)
    ///
    /// # Returns
    /// A `Vec<StackedPoint>` for every (key, series) combination.
    pub fn layout(
        &self,
        keys: &[String],
        series_names: &[String],
        values: &[Vec<f64>],
    ) -> Vec<StackedPoint> {
        if values.is_empty() {
            return Vec::new();
        }

        let every_pair: Vec<Vec<(usize, f64)>> = (0..keys.len())
            .map(|k| {
                (0..series_names.len())
                    .map(|series| {
                        let value = values.get(series).and_then(|v| v.get(k));
                        (series, value.copied().unwrap_or(0.0))
                    })
                    .collect()
            })
            .collect();
        self.layout_present(keys, series_names, &every_pair)
    }

    /// [`Self::layout`] for only the pairs that have a value: `values[k]` holds
    /// those of `keys[k]`, as `(series index, value)`, series indices
    /// ascending. A pair left out adds nothing to its stack and gets no point,
    /// so the work follows the pairs given.
    ///
    /// # Panics
    ///
    /// Panics if a series index is not below `series_names.len()`.
    pub fn layout_present(
        &self,
        keys: &[String],
        series_names: &[String],
        values: &[Vec<(usize, f64)>],
    ) -> Vec<StackedPoint> {
        if keys.is_empty() || series_names.is_empty() {
            return Vec::new();
        }

        let rank = self.series_rank(series_names.len(), values);
        let mut results = Vec::with_capacity(values.iter().map(Vec::len).sum());

        for (key, present) in keys.iter().zip(values) {
            // Needed for Normalize, added in series order.
            let total = present.iter().fold(0.0, |total, &(_, value)| total + value);
            let mut present = present.clone();
            present.sort_by_key(|&(series, _)| rank[series]);
            let mut y_base = 0.0;

            for (series, raw_value) in present {
                let value = match self.offset {
                    StackOffset::None => raw_value,
                    StackOffset::Normalize => {
                        if total == 0.0 {
                            0.0
                        } else {
                            raw_value / total
                        }
                    }
                };

                let y0 = y_base;
                let y1 = y_base + value;
                y_base = y1;

                results.push(StackedPoint {
                    key: key.clone(),
                    series: series_names[series].clone(),
                    y0,
                    y1,
                    value,
                });
            }
        }

        results
    }

    /// Each series' place in a stack, from the configured StackOrder.
    fn series_rank(&self, num_series: usize, values: &[Vec<(usize, f64)>]) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..num_series).collect();
        let mut sums = vec![0.0; num_series];
        for &(series, value) in values.iter().flatten() {
            sums[series] += value;
        }

        match self.order {
            StackOrder::None => {
                // Keep input order
            }
            StackOrder::Ascending => {
                indices.sort_by(|&a, &b| sums[a].partial_cmp(&sums[b]).unwrap_or(std::cmp::Ordering::Equal));
            }
            StackOrder::Descending => {
                indices.sort_by(|&a, &b| sums[b].partial_cmp(&sums[a]).unwrap_or(std::cmp::Ordering::Equal));
            }
        }

        let mut rank = vec![0; num_series];
        for (place, series) in indices.into_iter().enumerate() {
            rank[series] = place;
        }
        rank
    }
}

impl Default for StackLayout {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn pairs_left_out_change_no_other_point_and_get_none() {
        let keys = vec!["Jan".to_string(), "Feb".to_string()];
        let series = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let dense = vec![vec![10.0, 0.0], vec![0.0, -4.0], vec![5.0, 6.0]];
        let present = vec![vec![(0, 10.0), (2, 5.0)], vec![(1, -4.0), (2, 6.0)]];

        for offset in [StackOffset::None, StackOffset::Normalize] {
            for order in [StackOrder::None, StackOrder::Ascending, StackOrder::Descending] {
                let layout = StackLayout::new().offset(offset).order(order);
                let shape = |p: StackedPoint| (p.key, p.series, p.y0, p.y1, p.value);
                let kept: Vec<_> = layout
                    .layout(&keys, &series, &dense)
                    .into_iter()
                    .filter(|p| p.value != 0.0)
                    .map(shape)
                    .collect();
                let got: Vec<_> = layout
                    .layout_present(&keys, &series, &present)
                    .into_iter()
                    .map(shape)
                    .collect();
                assert_eq!(got, kept, "{offset:?} {order:?}");
            }
        }
    }

    #[test]
    fn stack_basic() {
        let keys = vec!["Jan".to_string(), "Feb".to_string(), "Mar".to_string()];
        let series = vec!["A".to_string(), "B".to_string()];
        let values = vec![
            vec![10.0, 20.0, 30.0], // Series A
            vec![5.0, 10.0, 15.0],  // Series B
        ];

        let layout = StackLayout::new();
        let points = layout.layout(&keys, &series, &values);

        assert_eq!(points.len(), 6);

        // Jan: A(0-10), B(10-15)
        assert_eq!(points[0].key, "Jan");
        assert_eq!(points[0].series, "A");
        assert_eq!(points[0].y0, 0.0);
        assert_eq!(points[0].y1, 10.0);
        assert_eq!(points[0].value, 10.0);

        assert_eq!(points[1].key, "Jan");
        assert_eq!(points[1].series, "B");
        assert_eq!(points[1].y0, 10.0);
        assert_eq!(points[1].y1, 15.0);
        assert_eq!(points[1].value, 5.0);

        // Feb: A(0-20), B(20-30)
        assert_eq!(points[2].y0, 0.0);
        assert_eq!(points[2].y1, 20.0);
        assert_eq!(points[3].y0, 20.0);
        assert_eq!(points[3].y1, 30.0);

        // Mar: A(0-30), B(30-45)
        assert_eq!(points[4].y0, 0.0);
        assert_eq!(points[4].y1, 30.0);
        assert_eq!(points[5].y0, 30.0);
        assert_eq!(points[5].y1, 45.0);
    }

    #[test]
    fn stack_y0_y1_chain() {
        let keys = vec!["X".to_string()];
        let series = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let values = vec![vec![10.0], vec![20.0], vec![30.0]];

        let layout = StackLayout::new();
        let points = layout.layout(&keys, &series, &values);

        assert_eq!(points.len(), 3);
        // Each series y0 equals previous series y1
        assert_eq!(points[0].y0, 0.0);
        assert_eq!(points[0].y1, 10.0);
        assert_eq!(points[1].y0, points[0].y1);
        assert_eq!(points[1].y1, 30.0);
        assert_eq!(points[2].y0, points[1].y1);
        assert_eq!(points[2].y1, 60.0);
    }

    #[test]
    fn stack_normalize() {
        let keys = vec!["Jan".to_string(), "Feb".to_string()];
        let series = vec!["A".to_string(), "B".to_string()];
        let values = vec![
            vec![30.0, 40.0], // Series A
            vec![70.0, 60.0], // Series B
        ];

        let layout = StackLayout::new().offset(StackOffset::Normalize);
        let points = layout.layout(&keys, &series, &values);

        assert_eq!(points.len(), 4);

        // Jan: total=100, A=0.3, B=0.7 → top should be 1.0
        assert!((points[0].y0 - 0.0).abs() < 1e-10);
        assert!((points[0].y1 - 0.3).abs() < 1e-10);
        assert!((points[1].y0 - 0.3).abs() < 1e-10);
        assert!((points[1].y1 - 1.0).abs() < 1e-10);

        // Feb: total=100, A=0.4, B=0.6 → top should be 1.0
        assert!((points[2].y0 - 0.0).abs() < 1e-10);
        assert!((points[2].y1 - 0.4).abs() < 1e-10);
        assert!((points[3].y0 - 0.4).abs() < 1e-10);
        assert!((points[3].y1 - 1.0).abs() < 1e-10);
    }

    #[test]
    fn stack_empty() {
        let layout = StackLayout::new();

        let points = layout.layout(&[], &[], &[]);
        assert!(points.is_empty());

        let points = layout.layout(&["A".to_string()], &[], &[]);
        assert!(points.is_empty());

        let points = layout.layout(&[], &["S".to_string()], &[vec![1.0]]);
        assert!(points.is_empty());
    }

    #[test]
    fn stack_single_series() {
        let keys = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let series = vec!["Only".to_string()];
        let values = vec![vec![10.0, 20.0, 30.0]];

        let layout = StackLayout::new();
        let points = layout.layout(&keys, &series, &values);

        assert_eq!(points.len(), 3);
        for point in &points {
            assert_eq!(point.y0, 0.0);
            assert_eq!(point.series, "Only");
        }
        assert_eq!(points[0].y1, 10.0);
        assert_eq!(points[1].y1, 20.0);
        assert_eq!(points[2].y1, 30.0);
    }
}
