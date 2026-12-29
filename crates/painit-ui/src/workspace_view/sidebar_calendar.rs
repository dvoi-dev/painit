//! The Calendar pane: a month grid with markers for existing daily notes.

#![allow(
    clippy::wildcard_imports,
    reason = "pane modules share the workspace view imports"
)]

use super::*;

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

impl WorkspaceView {
    pub(super) fn render_calendar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let grid = self.sidebar_cache.calendar.grid.as_ref();
        let today = local_now().date();
        let title = grid.map_or_else(
            || "Calendar".to_owned(),
            |grid| {
                format!(
                    "{} {}",
                    painit_core::periodic::month_name(grid.month),
                    grid.year
                )
            },
        );
        let mut panel = div()
            .id("calendar-pane")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .p(px(8.0))
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(self.explorer_icon_button(
                        "calendar-prev",
                        IconName::ArrowLeft,
                        TabState::Inactive,
                        cx.listener(|this, _event, _window, cx| {
                            this.step_calendar_month(-1, cx);
                        }),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .justify_center()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(self.explorer_icon_button(
                        "calendar-next",
                        IconName::ArrowRight,
                        TabState::Inactive,
                        cx.listener(|this, _event, _window, cx| {
                            this.step_calendar_month(1, cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.0))
                    .children(WEEKDAYS.map(|label| {
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .justify_center()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child(label)
                    })),
            );
        if let Some(grid) = grid {
            for (index, week) in grid.weeks.iter().enumerate() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("calendar-week-{index}")))
                        .flex()
                        .flex_row()
                        .gap(px(2.0))
                        .children(
                            week.iter()
                                .map(|cell| self.render_calendar_day(*cell, today, cx)),
                        ),
                );
            }
        } else {
            panel = panel.child(
                div()
                    .py(px(8.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No month to show"),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_center()
                    .child(self.pane_chip(
                        "calendar-today",
                        "Today",
                        false,
                        cx.listener(|this, _event, _window, cx| {
                            this.show_calendar_today(cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_calendar_day(
        &self,
        cell: painit_core::periodic::CalendarCell,
        today: jiff::civil::Date,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let date = cell.date;
        let is_today = date == today;
        let exists =
            self.sidebar_cache
                .calendar
                .existing
                .contains(&(date.year(), date.month(), date.day()));
        let text_color = if is_today {
            theme.primary
        } else if cell.in_month {
            theme.foreground
        } else {
            theme.faint
        };
        let mut day = div()
            .id(SharedString::from(format!(
                "calendar-day-{}-{}-{}",
                date.year(),
                date.month(),
                date.day()
            )))
            .flex_1()
            .min_w(px(0.0))
            .h(px(34.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(1.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_calendar_day(date, cx);
            }))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .font_weight(if is_today {
                        gpui::FontWeight::BOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(text_color)
                    .child(date.day().to_string()),
            );
        if is_today {
            day = day
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.accent.opacity(0.5));
        }
        let marker = if exists {
            div().size(px(4.0)).rounded_full().bg(if is_today {
                theme.primary
            } else {
                theme.accent
            })
        } else {
            div().size(px(4.0))
        };
        day.child(marker).into_any_element()
    }

    pub(super) fn step_calendar_month(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(next) =
            painit_core::periodic::shift_date(self.calendar_month, Period::Monthly, delta)
        {
            self.calendar_month = painit_core::periodic::month_start(next);
            cx.notify();
        }
    }

    pub(super) fn show_calendar_today(&mut self, cx: &mut Context<Self>) {
        self.calendar_month = painit_core::periodic::month_start(local_now().date());
        cx.notify();
    }

    pub(super) fn open_calendar_day(&mut self, date: jiff::civil::Date, cx: &mut Context<Self>) {
        self.calendar_month = painit_core::periodic::month_start(date);
        self.open_periodic_note(Period::Daily, date, cx);
    }
}
