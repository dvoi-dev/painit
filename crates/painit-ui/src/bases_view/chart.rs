//! The Bases chart layout: bars, lines and pies drawn from the series in
//! [`crate::bases_view::BasesView::chart`].
//!
//! Bars use ordinary flex rows so labels and hit boxes lay out with the rest
//! of the UI; lines and pie slices paint on a canvas because GPUI has no
//! chart widget and those two need arcs. Nothing here writes to the vault.

use gpui::{Bounds, ContentMask, Corners, Edges, Hsla, PathBuilder, Role, fill, point, size};
use painit_core::bases::{ChartAggregate, ChartPoint, ChartType};

use super::*;

/// Height of the plotting area, labels excluded.
const CHART_HEIGHT: f32 = 300.0;
/// Height reserved under a plot for its x labels.
const CHART_LABEL_HEIGHT: f32 = 22.0;
/// Width of the y-axis tick labels.
const CHART_AXIS_WIDTH: f32 = 52.0;
/// Width one bar occupies, label included.
const BAR_SLOT: f32 = 64.0;
/// Width of the drawn bar inside its slot.
const BAR_WIDTH: f32 = 38.0;
/// Padding around the whole chart.
const CHART_PADDING: f32 = 12.0;
/// Space between a line plot's dots and its canvas edge.
const LINE_INSET: f32 = 6.0;
/// Side of the square a pie is drawn in.
const PIE_SIZE: f32 = 260.0;

impl BasesView {
    /// Draws the active chart, or a message when there is nothing to plot.
    pub(super) fn render_chart(&self, layout: &ChartLayout) -> AnyElement {
        let Some(series) = self.chart.as_ref() else {
            return chart_message(&self.theme, "No data to chart.");
        };
        if series.points.is_empty() {
            return chart_message(&self.theme, "No data to chart.");
        }
        let body = match layout.chart_type {
            ChartType::Bar => render_bar_chart(series, &self.theme),
            ChartType::Line => render_line_chart(series, &self.theme),
            ChartType::Pie => render_pie_chart(series, &self.theme),
        };
        div()
            .id("bases-chart")
            .debug_selector(|| "bases-chart".to_owned())
            .role(Role::Figure)
            .aria_label(accessible_summary(series, layout.chart_type))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .p(px(CHART_PADDING))
            .gap(px(8.0))
            .bg(self.theme.background)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(self.theme.muted)
                    .child(caption(series)),
            )
            .child(body)
            .into_any_element()
    }
}

fn chart_message(theme: &Theme, text: &str) -> AnyElement {
    div()
        .id("bases-chart-empty")
        .debug_selector(|| "bases-chart-empty".to_owned())
        .p(px(16.0))
        .text_color(theme.muted)
        .child(text.to_owned())
        .into_any_element()
}

fn caption(series: &ChartSeries) -> String {
    let x = if series.x_label.is_empty() {
        "category".to_string()
    } else {
        series.x_label.clone()
    };
    if series.aggregate == ChartAggregate::Count {
        format!("Count by {x}")
    } else {
        let y = if series.y_label.is_empty() {
            "value".to_string()
        } else {
            series.y_label.clone()
        };
        format!("{} of {y} by {x}", series.aggregate.label())
    }
}

/// What a screen reader reads for the chart as a whole.
fn accessible_summary(series: &ChartSeries, chart_type: ChartType) -> String {
    let kind = match chart_type {
        ChartType::Bar => "Bar chart",
        ChartType::Line => "Line chart",
        ChartType::Pie => "Pie chart",
    };
    let count = series.points.len();
    let noun = if count == 1 { "point" } else { "points" };
    format!("{kind}: {}, {count} {noun}", caption(series))
}

/// The y range with zero included, widened when every point is equal so the
/// plot always has height.
fn chart_range(series: &ChartSeries) -> (f64, f64) {
    let (min, max) = series.bounds();
    if (max - min).abs() < f64::EPSILON {
        (min, min + 1.0)
    } else {
        (min, max)
    }
}

/// Five evenly spaced ticks, bottom to top.
fn ticks(min: f64, max: f64) -> Vec<f64> {
    (0..=4)
        .map(|index| min + (max - min) * f64::from(index) / 4.0)
        .collect()
}

/// A number as a chart label: no trailing zeros, and an integral value bare.
fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let abs = value.abs();
    let decimals = if abs >= 100.0 || (abs - abs.round()).abs() < 1e-9 {
        0
    } else if abs >= 10.0 {
        1
    } else {
        2
    };
    let mut text = format!("{value:.decimals$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" { "0".to_string() } else { text }
}

fn palette(index: usize, theme: &Theme) -> Hsla {
    let fixed = [
        theme.primary,
        theme.accent,
        theme.success,
        theme.warning,
        theme.info,
        theme.secondary,
        theme.danger,
    ];
    if let Some(color) = fixed.get(index) {
        return *color;
    }
    let base = theme.accent;
    let hue = (index as f32).mul_add(0.618_034, base.h).fract();
    Hsla {
        h: hue,
        s: base.s.max(0.55),
        l: 0.55,
        a: 1.0,
    }
}

/// The y-axis tick labels, positioned beside a plot of `height` whose data
/// area is inset by `inset` on both ends.
fn y_axis(ticks: &[f64], min: f64, max: f64, height: f32, inset: f32, theme: &Theme) -> AnyElement {
    let range = (max - min).max(f64::EPSILON);
    let inner = inset.mul_add(-2.0, height).max(1.0);
    div()
        .relative()
        .w(px(CHART_AXIS_WIDTH))
        .h(px(height))
        .flex_shrink_0()
        .children(ticks.iter().map(|tick| {
            let top = (((max - tick) / range) as f32)
                .mul_add(inner, inset - 8.0)
                .clamp(0.0, (height - 14.0).max(0.0));
            div()
                .absolute()
                .right(px(6.0))
                .top(px(top))
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .child(format_number(*tick))
                .into_any_element()
        }))
        .into_any_element()
}

/// Where a bar starts and how tall it is, measured from the top of the plot.
fn bar_geometry(value: f64, min: f64, max: f64, height: f32) -> (f32, f32) {
    let range = (max - min).max(f64::EPSILON);
    let y_of = |v: f64| ((max - v) / range) as f32 * height;
    let baseline = y_of(0.0);
    let y = y_of(value);
    let top = y.min(baseline).clamp(0.0, height);
    let bottom = y.max(baseline).clamp(0.0, height);
    let bar_height = (bottom - top).max(if value == 0.0 { 0.0 } else { 1.0 });
    (top, bar_height)
}

fn render_bar_chart(series: &ChartSeries, theme: &Theme) -> AnyElement {
    let (min, max) = chart_range(series);
    let ticks = ticks(min, max);
    let range = (max - min).max(f64::EPSILON);
    let total_width = BAR_SLOT * series.points.len() as f32;
    let grid = ticks.iter().map(|tick| {
        let top = ((max - tick) / range) as f32 * CHART_HEIGHT;
        let color = if tick.abs() < 1e-9 {
            theme.outline
        } else {
            theme.border
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(top))
            .h(px(1.0))
            .bg(color)
            .into_any_element()
    });
    let columns = series.points.iter().enumerate().map(|(index, point)| {
        let (top, height) = bar_geometry(point.value, min, max, CHART_HEIGHT);
        let selector = format!("bases-chart-bar-{index}");
        div()
            .flex()
            .flex_col()
            .items_center()
            .w(px(BAR_SLOT))
            .flex_shrink_0()
            .child(
                div().relative().w(px(BAR_WIDTH)).h(px(CHART_HEIGHT)).child(
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector)
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(top))
                        .h(px(height))
                        .rounded(px(RADIUS_S))
                        .bg(theme.accent),
                ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(CHART_LABEL_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(point.label.clone()),
            )
            .into_any_element()
    });
    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h(px(0.0))
        .gap(px(4.0))
        .child(y_axis(&ticks, min, max, CHART_HEIGHT, 0.0, theme))
        .child(
            div()
                .id("bases-chart-plot-scroll")
                .flex_1()
                .min_w(px(0.0))
                .overflow_x_scroll()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_w(px(total_width.max(1.0)))
                        .h(px(CHART_HEIGHT + CHART_LABEL_HEIGHT))
                        .children(grid)
                        .child(div().flex().flex_row().items_start().children(columns)),
                ),
        )
        .into_any_element()
}

fn render_line_chart(series: &ChartSeries, theme: &Theme) -> AnyElement {
    let theme = *theme;
    let (min, max) = chart_range(series);
    let ticks = ticks(min, max);
    let paint_points = series.points.clone();
    let plot = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            paint_line(bounds, &paint_points, min, max, &theme, window);
        },
    )
    .w_full()
    .h(px(CHART_HEIGHT));
    let step = (series.points.len() / 12).max(1);
    let labels = series.points.iter().enumerate().map(|(index, point)| {
        let text = if index % step == 0 {
            point.label.clone()
        } else {
            String::new()
        };
        div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .justify_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .child(text)
            .into_any_element()
    });
    div()
        .id("bases-chart-line")
        .debug_selector(|| "bases-chart-line".to_owned())
        .flex()
        .flex_row()
        .flex_1()
        .min_h(px(0.0))
        .gap(px(4.0))
        .child(y_axis(&ticks, min, max, CHART_HEIGHT, LINE_INSET, &theme))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .child(plot)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .h(px(CHART_LABEL_HEIGHT))
                        .children(labels),
                ),
        )
        .into_any_element()
}

fn paint_line(
    bounds: Bounds<Pixels>,
    points: &[ChartPoint],
    min: f64,
    max: f64,
    theme: &Theme,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let range = (max - min).max(f64::EPSILON);
    let top = bounds.top() + px(LINE_INSET);
    let inner = LINE_INSET.mul_add(-2.0, height).max(1.0);
    let y_of = |value: f64| top + px(((max - value) / range) as f32 * inner);
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for tick in ticks(min, max) {
            let color = if tick.abs() < 1e-9 {
                theme.outline
            } else {
                theme.border
            };
            window.paint_quad(fill(
                Bounds::new(point(bounds.left(), y_of(tick)), size(px(width), px(1.0))),
                color,
            ));
        }
        let count = points.len();
        if count == 0 {
            return;
        }
        let x_of = |index: usize| bounds.left() + px(width * (index as f32 + 0.5) / count as f32);
        if count >= 2 {
            let mut path = PathBuilder::stroke(px(2.0));
            path.move_to(point(x_of(0), y_of(points[0].value)));
            for (index, entry) in points.iter().enumerate().skip(1) {
                path.line_to(point(x_of(index), y_of(entry.value)));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, theme.accent);
            }
        }
        let radius = px(3.5);
        for (index, entry) in points.iter().enumerate() {
            let center = point(x_of(index), y_of(entry.value));
            let mut quad = fill(
                Bounds::new(
                    point(center.x - radius, center.y - radius),
                    size(radius * 2.0, radius * 2.0),
                ),
                theme.accent,
            );
            quad.corner_radii = Corners::all(radius);
            quad.border_widths = Edges::all(px(1.0));
            quad.border_color = theme.background;
            window.paint_quad(quad);
        }
    });
}

fn render_pie_chart(series: &ChartSeries, theme: &Theme) -> AnyElement {
    let slices: Vec<(&ChartPoint, Hsla)> = series
        .points
        .iter()
        .filter(|point| point.value > 0.0)
        .enumerate()
        .map(|(index, point)| (point, palette(index, theme)))
        .collect();
    if slices.is_empty() {
        return chart_message(theme, "No positive values to chart.");
    }
    let total: f64 = slices.iter().map(|(point, _)| point.value).sum();
    let paint_slices: Vec<(f64, Hsla)> = slices
        .iter()
        .map(|(point, color)| (point.value, *color))
        .collect();
    let paint_theme = *theme;
    let plot = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            paint_pie(bounds, &paint_slices, total, &paint_theme, window);
        },
    )
    .w(px(PIE_SIZE))
    .h(px(PIE_SIZE));
    let legend = slices.iter().map(|(point, color)| {
        let percent = if total > 0.0 {
            point.value / total * 100.0
        } else {
            0.0
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .size(px(10.0))
                    .flex_shrink_0()
                    .rounded(px(2.0))
                    .bg(*color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(point.label.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("{} ({:.0}%)", format_number(point.value), percent)),
            )
            .into_any_element()
    });
    div()
        .id("bases-chart-pie")
        .debug_selector(|| "bases-chart-pie".to_owned())
        .flex()
        .flex_row()
        .items_start()
        .flex_1()
        .min_h(px(0.0))
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(plot),
        )
        .child(
            div()
                .id("bases-chart-legend")
                .flex()
                .flex_col()
                .gap(px(4.0))
                .flex_1()
                .min_w(px(0.0))
                .max_h(px(PIE_SIZE))
                .overflow_y_scroll()
                .children(legend),
        )
        .into_any_element()
}

fn paint_pie(
    bounds: Bounds<Pixels>,
    slices: &[(f64, Hsla)],
    total: f64,
    theme: &Theme,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let radius = f32::mul_add(width.min(height), 0.5, -4.0).max(1.0);
    let center = bounds.center();
    if slices.len() == 1 {
        let r = px(radius);
        let mut quad = fill(
            Bounds::new(point(center.x - r, center.y - r), size(r * 2.0, r * 2.0)),
            slices[0].1,
        );
        quad.corner_radii = Corners::all(r);
        window.paint_quad(quad);
        return;
    }
    if total <= 0.0 {
        return;
    }
    let radii = point(px(radius), px(radius));
    let mut angle = -std::f32::consts::FRAC_PI_2;
    for (value, color) in slices {
        let sweep = (value / total) as f32 * std::f32::consts::TAU;
        let end_angle = angle + sweep;
        let start = point(
            center.x + px(radius * angle.cos()),
            center.y + px(radius * angle.sin()),
        );
        let end = point(
            center.x + px(radius * end_angle.cos()),
            center.y + px(radius * end_angle.sin()),
        );
        let large = sweep > std::f32::consts::PI;
        let mut fill_path = PathBuilder::fill();
        fill_path.move_to(center);
        fill_path.line_to(start);
        fill_path.arc_to(radii, px(0.0), large, true, end);
        fill_path.close();
        if let Ok(path) = fill_path.build() {
            window.paint_path(path, *color);
        }
        let mut stroke = PathBuilder::stroke(px(1.5));
        stroke.move_to(center);
        stroke.line_to(start);
        stroke.arc_to(radii, px(0.0), large, true, end);
        stroke.close();
        if let Ok(path) = stroke.build() {
            window.paint_path(path, theme.background);
        }
        angle = end_angle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_is_drawn_from_the_zero_baseline() {
        assert_eq!(bar_geometry(5.0, 0.0, 10.0, 100.0), (50.0, 50.0));
        assert_eq!(bar_geometry(-2.0, -2.0, 8.0, 100.0), (80.0, 20.0));
        assert_eq!(bar_geometry(0.0, 0.0, 10.0, 100.0), (100.0, 0.0));
    }

    #[test]
    fn numbers_are_printed_without_trailing_zeros() {
        assert_eq!(format_number(5.0), "5");
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(12.345), "12.3");
        assert_eq!(format_number(-0.4), "-0.4");
        assert_eq!(format_number(-0.001), "0");
        assert_eq!(format_number(1000.0), "1000");
    }

    #[test]
    fn a_chart_summary_names_the_kind_caption_and_point_count() {
        let series = ChartSeries {
            x_label: "status".into(),
            y_label: "rating".into(),
            aggregate: ChartAggregate::Sum,
            points: vec![ChartPoint {
                label: "todo".into(),
                value: 5.0,
            }],
        };
        assert_eq!(
            accessible_summary(&series, ChartType::Bar),
            "Bar chart: Sum of rating by status, 1 point"
        );
    }
}
