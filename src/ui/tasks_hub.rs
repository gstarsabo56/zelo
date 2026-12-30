//! Unified Work Tasks & Follow-ups Hub (`TasksHubView`).
//!
//! Full-pane productivity hub listing every `WorkTask` across all conversations
//! with quick capture, priority & due-date presets, grouped triage sections,
//! and 1-click jump back to the originating conversation message.

use std::sync::OnceLock;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, ElementId, Entity, Focusable, FontWeight, IntoElement, MouseButton,
    Render, ScrollHandle, SharedString, Subscription, Window, div,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use time::{Duration as TimeDuration, OffsetDateTime, Time, UtcOffset};
use zalo_app::work::WorkTask;

use crate::app::{AppStore, work_actions};
use crate::i18n::{Lang, t};
use crate::ui::common::vertical_scrollbar_auto;
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{Palette, palette};
use crate::ui::zoom::px;

fn local_offset() -> UtcOffset {
    static OFF: OnceLock<UtcOffset> = OnceLock::new();
    *OFF.get_or_init(|| UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC))
}

fn to_local_dt(ts_ms: i64, offset: UtcOffset) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(ts_ms.div_euclid(1_000))
        .ok()
        .map(|d| d.to_offset(offset))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DueTone {
    Overdue,
    Today,
    Upcoming,
    Done,
}

fn compute_due_preset_ms_with_offset(preset: usize, now_ms: i64, offset: UtcOffset) -> Option<i64> {
    if preset >= 3 {
        return None;
    }
    let now_dt = to_local_dt(now_ms, offset)?;
    let t17 = Time::from_hms(17, 0, 0).ok()?;
    let t2359 = Time::from_hms(23, 59, 0).ok()?;
    let target = match preset {
        // Hôm nay: 17:00 hôm nay (nếu đã qua 17:00 thì đặt 23:59 hôm nay).
        0 => {
            let evening = now_dt.replace_time(t17);
            if evening.unix_timestamp().saturating_mul(1_000) > now_ms {
                evening
            } else {
                now_dt.replace_time(t2359)
            }
        }
        // Ngày mai: 17:00 ngày mai.
        1 => (now_dt + TimeDuration::days(1)).replace_time(t17),
        // Tuần này: 17:00 Thứ Sáu (nếu đã sang Thứ Sáu/Bảy thì 17:00 Chủ Nhật; nếu Chủ Nhật thì +3 ngày).
        2 => {
            let wd = now_dt.weekday().number_days_from_monday() as i64;
            let delta = if wd < 4 {
                4 - wd
            } else if wd < 6 {
                6 - wd
            } else {
                3
            };
            (now_dt + TimeDuration::days(delta)).replace_time(t17)
        }
        _ => return None,
    };
    Some(target.unix_timestamp().saturating_mul(1_000))
}

fn compute_due_preset_ms(preset: usize, now_ms: i64) -> Option<i64> {
    compute_due_preset_ms_with_offset(preset, now_ms, local_offset())
}

fn is_task_overdue(task: &WorkTask, now_ms: i64) -> bool {
    !task.done && task.due_at_ms.is_some_and(|d| d > 0 && d < now_ms)
}

fn is_task_due_today_with_offset(task: &WorkTask, now_ms: i64, offset: UtcOffset) -> bool {
    if task.done {
        return false;
    }
    let Some(due_ms) = task.due_at_ms.filter(|&d| d >= now_ms) else {
        return false;
    };
    match (to_local_dt(due_ms, offset), to_local_dt(now_ms, offset)) {
        (Some(d), Some(now)) => d.date() == now.date(),
        _ => false,
    }
}

fn is_task_due_today(task: &WorkTask, now_ms: i64) -> bool {
    is_task_due_today_with_offset(task, now_ms, local_offset())
}

fn format_due_badge_with_offset(
    due_ms: i64,
    done: bool,
    now_ms: i64,
    lang: Lang,
    offset: UtcOffset,
) -> (String, DueTone) {
    let Some(due_dt) = to_local_dt(due_ms, offset) else {
        return (String::new(), DueTone::Upcoming);
    };
    let Some(now_dt) = to_local_dt(now_ms, offset) else {
        return (String::new(), DueTone::Upcoming);
    };

    let hm = format!("{:02}:{:02}", due_dt.hour(), due_dt.minute());
    let dm = format!("{:02}/{:02}", due_dt.day(), u8::from(due_dt.month()));
    let same_day = due_dt.date() == now_dt.date();
    let is_tomorrow = due_dt.date() == (now_dt + TimeDuration::days(1)).date();

    if done {
        let lbl = if same_day {
            format!("{} {hm}", t(lang, "Hôm nay", "Today"))
        } else if due_dt.year() == now_dt.year() {
            format!("{dm} {hm}")
        } else {
            format!("{dm}/{}", due_dt.year())
        };
        return (lbl, DueTone::Done);
    }

    if due_ms < now_ms {
        let lbl = if same_day {
            format!("{} {hm}", t(lang, "Quá hạn", "Overdue"))
        } else {
            format!("{} · {dm}", t(lang, "Quá hạn", "Overdue"))
        };
        return (lbl, DueTone::Overdue);
    }

    if same_day {
        return (format!("{} {hm}", t(lang, "Hôm nay", "Today")), DueTone::Today);
    }

    if is_tomorrow {
        return (
            format!("{} {hm}", t(lang, "Ngày mai", "Tomorrow")),
            DueTone::Upcoming,
        );
    }

    let lbl = if due_dt.year() == now_dt.year() {
        format!("{dm} {hm}")
    } else {
        format!("{dm}/{}", due_dt.year())
    };
    (lbl, DueTone::Upcoming)
}

fn format_due_badge(due_ms: i64, done: bool, now_ms: i64, lang: Lang) -> (String, DueTone) {
    format_due_badge_with_offset(due_ms, done, now_ms, lang, local_offset())
}

pub struct TasksHubView {
    store: Entity<AppStore>,
    /// `0` = Đang mở, `1` = Hôm nay & Quá hạn, `2` = Đã xong, `3` = Tất cả.
    filter: usize,
    draft_input: Entity<InputState>,
    /// `0` = Thường, `1` = Cao, `2` = Gấp.
    draft_priority: i32,
    /// `0` = Hôm nay, `1` = Ngày mai, `2` = Tuần này, `3` = Không hạn.
    draft_due_preset: usize,
    list_scroll: ScrollHandle,
    last_lang: Lang,
    _subs: Vec<Subscription>,
}

impl TasksHubView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = store.read(cx).lang();
        let ph = t(
            lang,
            "Thêm đầu việc mới... (Enter để lưu)",
            "Add a new task... (Enter to save)",
        );
        let draft_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));

        let mut subs = Vec::new();
        subs.push(cx.observe(&store, |_, _, cx| {
            cx.notify();
        }));
        subs.push(cx.observe(&draft_input, |_, _, cx| {
            cx.notify();
        }));
        subs.push(cx.subscribe_in(
            &draft_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_draft(window, cx);
                }
            },
        ));

        Self {
            store,
            filter: 0,
            draft_input,
            draft_priority: 0,
            draft_due_preset: 0,
            list_scroll: ScrollHandle::new(),
            last_lang: lang,
            _subs: subs,
        }
    }

    fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.draft_input.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        let now = work_actions::now_ms();
        let due_at_ms = compute_due_preset_ms(self.draft_due_preset, now);
        let priority = self.draft_priority;

        work_actions::create_work_task(
            self.store.clone(),
            String::new(),
            String::new(),
            String::new(),
            0,
            String::new(),
            title,
            priority,
            due_at_ms,
            cx,
        );

        self.draft_input
            .update(cx, |inp, cx| inp.set_value(String::new(), window, cx));
        self.draft_priority = 0;
        if self.filter == 2 {
            // Đang xem tab Đã xong: chuyển về Đang mở để thấy ngay đầu việc vừa tạo.
            self.filter = 0;
        }
        cx.notify();
    }

    fn render_task_row(
        &self,
        task: &WorkTask,
        now_ms: i64,
        pal: Palette,
        lang: Lang,
    ) -> AnyElement {
        let tid = task.id.clone();
        let is_done = task.done;

        let st_toggle = self.store.clone();
        let tid_toggle = tid.clone();
        let toggle_tip = if is_done {
            t(lang, "Đánh dấu chưa xong", "Mark as open")
        } else {
            t(lang, "Đánh dấu hoàn tất", "Mark as done")
        };

        let checkbox = div()
            .id(ElementId::Name(SharedString::from(format!(
                "task-check-{tid}"
            ))))
            .mt(px(2.0))
            .size(px(18.0))
            .rounded(px(5.0))
            .flex_shrink_0()
            .bg(if is_done { pal.accent } else { pal.surface })
            .border_1()
            .border_color(if is_done {
                pal.accent
            } else {
                pal.border_strong
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| {
                if is_done {
                    s.opacity(0.86)
                } else {
                    s.border_color(pal.accent).bg(pal.accent_soft)
                }
            })
            .active(|s| s.opacity(0.75))
            .tooltip(move |window, cx| Tooltip::new(toggle_tip).build(window, cx))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                work_actions::toggle_work_task_done(st_toggle.clone(), tid_toggle.clone(), cx);
            })
            .when(is_done, |d| d.child(icon(IconKind::Check, 11.5, pal.accent_ink)));

        let mut title_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_done { pal.muted } else { pal.text })
                    .when(is_done, |d| d.line_through())
                    .child(task.title.clone()),
            );

        if task.priority == 1 {
            title_row = title_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(pal.amber_border)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.amber)
                    .child(t(lang, "Cao", "High")),
            );
        } else if task.priority >= 2 {
            title_row = title_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .bg(pal.danger_soft)
                    .border_1()
                    .border_color(pal.danger_border)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.danger)
                    .child(t(lang, "Gấp", "Urgent")),
            );
        }

        if let Some(due_ms) = task.due_at_ms.filter(|&d| d > 0) {
            let (due_lbl, tone) = format_due_badge(due_ms, is_done, now_ms, lang);
            if !due_lbl.is_empty() {
                let (bg, bd, fg) = match tone {
                    DueTone::Overdue => (pal.danger_soft, pal.danger_border, pal.danger),
                    DueTone::Today => (pal.amber_soft, pal.amber_border, pal.amber),
                    DueTone::Upcoming => (pal.surface2, pal.border, pal.text2),
                    DueTone::Done => (pal.surface2, pal.border, pal.muted),
                };
                title_row = title_row.child(
                    div()
                        .px(px(6.5))
                        .py(px(1.5))
                        .rounded(px(5.0))
                        .bg(bg)
                        .border_1()
                        .border_color(bd)
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(icon(IconKind::Clock, 10.5, fg))
                        .child(due_lbl),
                );
            }
        }

        let mut content_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(title_row);

        let has_thread = !task.thread_id.trim().is_empty();
        if has_thread {
            let thread_label = if task.thread_name.trim().is_empty() {
                t(lang, "Hội thoại", "Conversation").to_string()
            } else {
                task.thread_name.clone()
            };

            let mut meta_row = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .max_w(px(200.0))
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(pal.surface2)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .gap(px(4.5))
                        .flex_shrink_0()
                        .child(icon(IconKind::Chat, 11.0, pal.muted))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text2)
                                .truncate()
                                .child(thread_label),
                        ),
                );

            let preview = task.msg_preview.trim();
            if !preview.is_empty() {
                meta_row = meta_row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(pal.muted)
                        .truncate()
                        .child(format!("\"{preview}\"")),
                );
            }

            content_col = content_col.child(meta_row);
        }

        let mut actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.0));

        if has_thread {
            let st_jump = self.store.clone();
            let jump_tid = task.thread_id.clone();
            let jump_ts = task.msg_ts;
            let jump_mid = task.msg_id.clone();
            actions = actions.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "task-jump-{tid}"
                    ))))
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(7.0))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .gap(px(4.5))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent_fg)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| s.border_color(pal.accent).bg(pal.accent_soft))
                    .active(|s| s.opacity(0.8))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        work_actions::jump_to_work_target(
                            st_jump.clone(),
                            jump_tid.clone(),
                            jump_ts,
                            jump_mid.clone(),
                            cx,
                        );
                    })
                    .child(t(lang, "Đi tới tin nhắn", "Go to message"))
                    .child(icon(IconKind::ArrowUpRight, 12.5, pal.accent_fg)),
            );
        }

        let st_del = self.store.clone();
        let tid_del = tid.clone();
        let del_tip = t(lang, "Xoá đầu việc", "Delete task");
        actions = actions.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "task-del-{tid}"
                ))))
                .size(px(28.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(del_tip).build(window, cx))
                .hover(move |s| s.bg(pal.danger_soft).border_color(pal.danger_border))
                .active(|s| s.opacity(0.75))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    work_actions::delete_work_task(st_del.clone(), tid_del.clone(), cx);
                })
                .child(icon(IconKind::Trash, 13.5, pal.muted)),
        );

        div()
            .id(ElementId::Name(SharedString::from(format!("task-row-{tid}"))))
            .w_full()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_start()
            .gap(px(10.0))
            .hover(move |s| s.bg(pal.surface2).border_color(pal.border_strong))
            .child(checkbox)
            .child(content_col)
            .child(actions)
            .into_any_element()
    }

    fn render_section(
        &self,
        title: &'static str,
        dot_color: gpui::Hsla,
        title_color: gpui::Hsla,
        tasks: &[&WorkTask],
        now_ms: i64,
        pal: Palette,
        lang: Lang,
    ) -> AnyElement {
        let mut group = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(div().size(px(7.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(5.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.muted)
                            .child(tasks.len().to_string()),
                    ),
            );

        for task in tasks {
            group = group.child(self.render_task_row(task, now_ms, pal, lang));
        }

        group.into_any_element()
    }
}

impl Render for TasksHubView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, lang, all_tasks) = {
            let s = self.store.read(cx);
            (
                palette(&s.shell_settings.theme),
                s.lang(),
                s.work_tasks.clone(),
            )
        };

        if self.last_lang != lang {
            self.last_lang = lang;
            let ph = t(
                lang,
                "Thêm đầu việc mới... (Enter để lưu)",
                "Add a new task... (Enter to save)",
            );
            self.draft_input
                .update(cx, |inp, cx| inp.set_placeholder(ph, window, cx));
        }

        let now_ms = work_actions::now_ms();
        let total_count = all_tasks.len();
        let open_count = all_tasks.iter().filter(|task| !task.done).count();
        let done_count = total_count.saturating_sub(open_count);
        let overdue_count = all_tasks
            .iter()
            .filter(|task| is_task_overdue(task, now_ms))
            .count();
        let today_and_overdue_count = all_tasks
            .iter()
            .filter(|task| is_task_overdue(task, now_ms) || is_task_due_today(task, now_ms))
            .count();

        let can_submit = !self.draft_input.read(cx).value().trim().is_empty();

        // --- Editorial Header ---
        let mut subtitle_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(13.0))
            .text_color(pal.muted)
            .child(if lang.is_en() {
                format!("{open_count} open")
            } else {
                format!("{open_count} đang mở")
            })
            .child("·")
            .child(
                div()
                    .text_color(if overdue_count > 0 {
                        pal.danger
                    } else {
                        pal.muted
                    })
                    .font_weight(if overdue_count > 0 {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(if lang.is_en() {
                        format!("{overdue_count} overdue")
                    } else {
                        format!("{overdue_count} quá hạn")
                    }),
            );

        if done_count > 0 {
            subtitle_row = subtitle_row.child("·").child(if lang.is_en() {
                format!("{done_count} completed")
            } else {
                format!("{done_count} hoàn tất")
            });
        }

        let filter_tabs: [(usize, &'static str, usize); 4] = [
            (0, t(lang, "Đang mở", "Open"), open_count),
            (
                1,
                t(lang, "Hôm nay & Quá hạn", "Today & Overdue"),
                today_and_overdue_count,
            ),
            (2, t(lang, "Đã xong", "Completed"), done_count),
            (3, t(lang, "Tất cả", "All"), total_count),
        ];

        let mut seg_bar = div()
            .mt(px(14.0))
            .p(px(3.0))
            .rounded(px(9.0))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(3.0));

        for (idx, label, count) in filter_tabs {
            let active = self.filter == idx;
            seg_bar = seg_bar.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "tasks-filter-{idx}"
                    ))))
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .bg(if active {
                        pal.surface
                    } else {
                        gpui::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        pal.border
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active { pal.text } else { pal.muted })
                    .cursor_pointer()
                    .hover(move |s| {
                        if active {
                            s
                        } else {
                            s.bg(pal.surface2).text_color(pal.text)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.filter = idx;
                        cx.notify();
                    }))
                    .child(label)
                    .child(
                        div()
                            .px(px(5.5))
                            .py(px(1.0))
                            .rounded(px(5.0))
                            .bg(if active { pal.accent_soft } else { pal.surface2 })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active { pal.accent_fg } else { pal.muted })
                            .child(count.to_string()),
                    ),
            );
        }

        let header = div()
            .w_full()
            .flex_shrink_0()
            .px(px(28.0))
            .pt(px(24.0))
            .pb(px(16.0))
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(24.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.text)
                                    .child(t(lang, "Đầu việc & Nhắc lịch", "Tasks & Follow-ups")),
                            )
                            .child(subtitle_row),
                    ),
            )
            .child(div().flex().child(seg_bar));

        // --- Inline Quick-Add Card ---
        let mut priority_row = div().flex().items_center().gap(px(4.0)).child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.muted)
                .mr(px(2.0))
                .child(t(lang, "Ưu tiên:", "Priority:")),
        );

        for (p_val, p_lbl) in [
            (0i32, t(lang, "Thường", "Normal")),
            (1, t(lang, "Cao", "High")),
            (2, t(lang, "Gấp", "Urgent")),
        ] {
            let active = self.draft_priority == p_val;
            let (bg, bd, fg) = if !active {
                (pal.surface, pal.border, pal.muted)
            } else if p_val == 2 {
                (pal.danger_soft, pal.danger_border, pal.danger)
            } else if p_val == 1 {
                (pal.amber_soft, pal.amber_border, pal.amber)
            } else {
                (pal.accent_soft, pal.accent_border, pal.accent_fg)
            };

            priority_row = priority_row.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "task-prio-{p_val}"
                    ))))
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(bg)
                    .border_1()
                    .border_color(bd)
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(move |s| {
                        if active {
                            s
                        } else {
                            s.bg(pal.surface3).text_color(pal.text)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.draft_priority = p_val;
                        cx.notify();
                    }))
                    .child(p_lbl),
            );
        }

        let mut due_row = div().flex().items_center().gap(px(4.0)).child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.muted)
                .mr(px(2.0))
                .child(t(lang, "Hạn:", "Due:")),
        );

        for (d_idx, d_lbl) in [
            (0usize, t(lang, "Hôm nay", "Today")),
            (1, t(lang, "Ngày mai", "Tomorrow")),
            (2, t(lang, "Tuần này", "This week")),
            (3, t(lang, "Không hạn", "No due date")),
        ] {
            let active = self.draft_due_preset == d_idx;
            due_row = due_row.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "task-due-{d_idx}"
                    ))))
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(if active { pal.accent_soft } else { pal.surface })
                    .border_1()
                    .border_color(if active {
                        pal.accent_border
                    } else {
                        pal.border
                    })
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active { pal.accent_fg } else { pal.muted })
                    .cursor_pointer()
                    .hover(move |s| {
                        if active {
                            s
                        } else {
                            s.bg(pal.surface3).text_color(pal.text)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.draft_due_preset = d_idx;
                        cx.notify();
                    }))
                    .child(d_lbl),
            );
        }

        let quick_add_card = div()
            .mx(px(28.0))
            .mt(px(16.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(pal.surface2)
            .border_1()
            .border_color(pal.border)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("tasks-quick-add-box")
                            .flex_1()
                            .min_w_0()
                            .h(px(34.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    let fh = this.draft_input.focus_handle(cx);
                                    window.focus(&fh, cx);
                                }),
                            )
                            .child(icon(IconKind::Plus, 14.0, pal.muted))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.draft_input)
                                        .appearance(false)
                                        .bordered(false)
                                        .focus_bordered(false)
                                        .bg(gpui::transparent_black())
                                        .px(px(0.0))
                                        .small(),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("tasks-quick-add-submit")
                            .h(px(34.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(if can_submit {
                                pal.accent
                            } else {
                                pal.surface3
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if can_submit {
                                pal.accent_ink
                            } else {
                                pal.muted
                            })
                            .when(can_submit, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(pal.accent2))
                                    .active(|s| s.opacity(0.82))
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.submit_draft(window, cx);
                            }))
                            .child(t(lang, "Thêm việc", "Add task")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(priority_row)
                    .child(div().w(px(1.0)).h(px(16.0)).bg(pal.border))
                    .child(due_row),
            );

        // --- Filtered & Partitioned Task Sections ---
        let filtered: Vec<&WorkTask> = all_tasks
            .iter()
            .filter(|task| match self.filter {
                0 => !task.done,
                1 => is_task_overdue(task, now_ms) || is_task_due_today(task, now_ms),
                2 => task.done,
                _ => true,
            })
            .collect();

        let mut overdue: Vec<&WorkTask> = Vec::new();
        let mut due_today: Vec<&WorkTask> = Vec::new();
        let mut upcoming: Vec<&WorkTask> = Vec::new();
        let mut completed: Vec<&WorkTask> = Vec::new();

        for task in filtered {
            if task.done {
                completed.push(task);
            } else if is_task_overdue(task, now_ms) {
                overdue.push(task);
            } else if is_task_due_today(task, now_ms) {
                due_today.push(task);
            } else {
                upcoming.push(task);
            }
        }

        let is_empty = overdue.is_empty()
            && due_today.is_empty()
            && upcoming.is_empty()
            && completed.is_empty();

        let list_body: AnyElement = if is_empty {
            let (empty_title, empty_sub) = match self.filter {
                1 => (
                    t(
                        lang,
                        "Không có đầu việc cần xử lý hôm nay",
                        "Nothing due today or overdue",
                    ),
                    t(
                        lang,
                        "Tất cả công việc trong ngày đều đã gọn gàng. Thêm đầu việc mới ở khung phía trên nếu cần.",
                        "You are clear for today. Capture a new follow-up above whenever needed.",
                    ),
                ),
                2 => (
                    t(lang, "Chưa có đầu việc hoàn tất", "No completed tasks yet"),
                    t(
                        lang,
                        "Đánh dấu hoàn tất các đầu việc đang mở để lưu lịch sử xử lý tại đây.",
                        "Check off open tasks to build your completion history here.",
                    ),
                ),
                _ => (
                    t(lang, "Chưa có đầu việc nào", "No tasks yet"),
                    t(
                        lang,
                        "Tạo đầu việc nhanh ở phía trên hoặc chọn + Việc ngay trên bất kỳ tin nhắn nào trong hội thoại.",
                        "Create a task above or click + Task on any message inside a conversation.",
                    ),
                ),
            };

            div()
                .flex_1()
                .w_full()
                .min_h(px(240.0))
                .px(px(28.0))
                .py(px(40.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(
                    div()
                        .size(px(48.0))
                        .rounded(px(12.0))
                        .bg(pal.surface2)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconKind::CheckSquare, 22.0, pal.accent_fg)),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .text_center()
                        .child(empty_title),
                )
                .child(
                    div()
                        .max_w(px(380.0))
                        .text_size(px(12.5))
                        .text_color(pal.muted)
                        .text_center()
                        .child(empty_sub),
                )
                .into_any_element()
        } else {
            let mut sections_col = div()
                .id("tasks-hub-scroll-list")
                .track_scroll(&self.list_scroll)
                .size_full()
                .overflow_y_scroll()
                .px(px(28.0))
                .py(px(16.0))
                .flex()
                .flex_col()
                .gap(px(18.0));

            if !overdue.is_empty() {
                sections_col = sections_col.child(self.render_section(
                    t(lang, "Quá hạn", "Overdue"),
                    pal.danger,
                    pal.danger,
                    &overdue,
                    now_ms,
                    pal,
                    lang,
                ));
            }
            if !due_today.is_empty() {
                sections_col = sections_col.child(self.render_section(
                    t(lang, "Hôm nay", "Today"),
                    pal.amber,
                    pal.amber,
                    &due_today,
                    now_ms,
                    pal,
                    lang,
                ));
            }
            if !upcoming.is_empty() {
                sections_col = sections_col.child(self.render_section(
                    t(lang, "Sắp tới & Không hạn", "Upcoming & No due date"),
                    pal.muted,
                    pal.text2,
                    &upcoming,
                    now_ms,
                    pal,
                    lang,
                ));
            }
            if !completed.is_empty() {
                sections_col = sections_col.child(self.render_section(
                    t(lang, "Hoàn tất", "Completed"),
                    pal.accent_fg,
                    pal.accent_fg,
                    &completed,
                    now_ms,
                    pal,
                    lang,
                ));
            }

            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_hidden()
                .child(sections_col)
                .child(vertical_scrollbar_auto(
                    "tasks-hub-scrollbar",
                    &self.list_scroll,
                    pal,
                ))
                .into_any_element()
        };

        div()
            .id("zelo-tasks-hub")
            .size_full()
            .bg(pal.surface)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(quick_add_card)
            .child(list_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_presets_compute_valid_future_timestamps() {
        // 2026-12-30 10:00:00 UTC+7 (Wednesday)
        let utc_plus_7 = UtcOffset::from_hms(7, 0, 0).unwrap();
        let now_ms = 1_798_599_600_000i64; // 2026-12-30T03:00:00Z = 10:00+07

        let today = compute_due_preset_ms_with_offset(0, now_ms, utc_plus_7).unwrap();
        let tomorrow = compute_due_preset_ms_with_offset(1, now_ms, utc_plus_7).unwrap();
        let this_week = compute_due_preset_ms_with_offset(2, now_ms, utc_plus_7).unwrap();
        let none = compute_due_preset_ms_with_offset(3, now_ms, utc_plus_7);

        assert!(today > now_ms);
        assert!(tomorrow > today);
        assert!(this_week > tomorrow);
        assert_eq!(none, None);
    }

    #[test]
    fn task_overdue_and_today_classification() {
        let utc_plus_7 = UtcOffset::from_hms(7, 0, 0).unwrap();
        let now_ms = 1_798_599_600_000i64; // 10:00 local

        let overdue = WorkTask {
            id: "t1".into(),
            title: "Overdue".into(),
            due_at_ms: Some(now_ms - 60_000),
            done: false,
            ..Default::default()
        };
        assert!(is_task_overdue(&overdue, now_ms));
        assert!(!is_task_due_today_with_offset(&overdue, now_ms, utc_plus_7));

        let today = WorkTask {
            id: "t2".into(),
            title: "Today".into(),
            due_at_ms: Some(now_ms + 3_600_000),
            done: false,
            ..Default::default()
        };
        assert!(!is_task_overdue(&today, now_ms));
        assert!(is_task_due_today_with_offset(&today, now_ms, utc_plus_7));

        let done_task = WorkTask {
            id: "t3".into(),
            title: "Done".into(),
            due_at_ms: Some(now_ms - 60_000),
            done: true,
            ..Default::default()
        };
        assert!(!is_task_overdue(&done_task, now_ms));
        let (_, tone) = format_due_badge_with_offset(
            done_task.due_at_ms.unwrap(),
            true,
            now_ms,
            Lang::Vi,
            utc_plus_7,
        );
        assert_eq!(tone, DueTone::Done);
    }
}
