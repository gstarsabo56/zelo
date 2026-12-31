//! Khung trò chuyện phụ thời gian thực Split-View (`SplitChatPaneView`).
//!
//! Hiển thị hội thoại thứ hai song song bên cạnh khung chính theo phong cách
//! Luồng công việc (Work Stream): tiêu đề kèm hoán đổi / đóng khung, danh sách
//! tin nhắn tự cuộn xuống cuối với thao tác nhanh `+ Việc` và `Trích dẫn`, cùng
//! thanh trả lời nhanh gửi trực tiếp vào hội thoại phụ.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, ElementId, Entity, Focusable, FontWeight, MouseButton, Render,
    ScrollHandle, SharedString, Subscription, Window, div, point,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;

use crate::api;
use crate::app::{AppStore, work_actions};
use crate::i18n::{Lang, t};
use crate::ui::common::{
    fmt_time, is_placeholder_text, should_notify_gated, vertical_scrollbar_auto,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{self, Palette};
use crate::ui::zoom::px;

pub struct SplitChatPaneView {
    store: Entity<AppStore>,
    scroll_handle: ScrollHandle,
    last_rev: u64,
    last_tid: Option<String>,
    last_lang: Lang,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl SplitChatPaneView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = store.read(cx).lang();
        let placeholder = t(
            lang,
            "Nhắn nhanh vào khung song song...",
            "Quick reply in split view...",
        );
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &input,
            window,
            |this, inp, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift, .. } = ev {
                    if !*shift {
                        let text = inp.read(cx).value().to_string();
                        if !text.trim().is_empty() {
                            work_actions::send_split_text(this.store.clone(), text, cx);
                            inp.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                    }
                }
            },
        ));
        subs.push(cx.observe(&input, |_, _, cx| {
            cx.notify();
        }));

        let mut was_open = store.read(cx).split_thread_id.is_some();
        subs.push(cx.observe(&store, move |_, st, cx| {
            let is_open = st.read(cx).split_thread_id.is_some();
            if should_notify_gated(is_open, &mut was_open) {
                cx.notify();
            }
        }));

        Self {
            store,
            scroll_handle: ScrollHandle::new(),
            last_rev: u64::MAX,
            last_tid: None,
            last_lang: lang,
            input,
            _subs: subs,
        }
    }

    fn send_current_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        work_actions::send_split_text(self.store.clone(), text, cx);
        self.input
            .update(cx, |state, cx| state.set_value("", window, cx));
    }
}

fn split_msg_media_tag(m: &api::Message, lang: Lang) -> Option<String> {
    if m.sticker.is_some() {
        return Some("[Sticker]".to_string());
    }
    let att = m.attachment.as_ref()?;
    match att.kind.as_str() {
        "image" | "gif" => Some(t(lang, "[Hình ảnh]", "[Image]").to_string()),
        "video" => Some("[Video]".to_string()),
        "file" => {
            let name = att.title.trim();
            if name.is_empty() {
                Some(t(lang, "[Tệp]", "[File]").to_string())
            } else {
                Some(format!("[{}: {name}]", t(lang, "Tệp", "File")))
            }
        }
        "voice" => Some(t(lang, "[Tin nhắn thoại]", "[Voice message]").to_string()),
        "link" => {
            let title = att.title.trim();
            if title.is_empty() {
                Some(t(lang, "[Liên kết]", "[Link]").to_string())
            } else {
                Some(format!("[{}: {title}]", t(lang, "Liên kết", "Link")))
            }
        }
        "location" => Some(t(lang, "[Vị trí]", "[Location]").to_string()),
        "contact" => Some(t(lang, "[Danh thiếp]", "[Contact]").to_string()),
        "call" => Some(t(lang, "[Cuộc gọi]", "[Call]").to_string()),
        _ => None,
    }
}

fn split_msg_display(m: &api::Message, lang: Lang) -> (Option<String>, String, bool) {
    if m.kind == "recall" || m.kind == "chat.undo" {
        return (
            None,
            t(lang, "Tin nhắn đã bị thu hồi", "Message recalled").to_string(),
            true,
        );
    }
    let media_tag = split_msg_media_tag(m, lang);
    let clean_text = m.text.trim();
    let has_text = !clean_text.is_empty()
        && !is_placeholder_text(clean_text)
        && !api::looks_like_raw_json(clean_text);
    if has_text {
        (media_tag, clean_text.to_string(), false)
    } else if let Some(tag) = media_tag {
        (None, tag, false)
    } else {
        (None, t(lang, "[Tin nhắn]", "[Message]").to_string(), false)
    }
}

fn split_task_title(body: &str, sender: &str, lang: Lang) -> String {
    let single: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = single.trim();
    if trimmed.is_empty() {
        if lang.is_en() {
            format!("Follow up with {sender}")
        } else {
            format!("Xử lý tin từ {sender}")
        }
    } else if trimmed.chars().count() > 80 {
        let short: String = trimmed.chars().take(77).collect();
        format!("{short}...")
    } else {
        trimmed.to_string()
    }
}

fn render_split_message_row(
    store: &Entity<AppStore>,
    idx: usize,
    m: &api::Message,
    tid: &str,
    thread_name: &str,
    is_group: bool,
    my_name: &str,
    pal: Palette,
    lang: Lang,
) -> AnyElement {
    let display_sender = if m.mine {
        t(lang, "Bạn", "You").to_string()
    } else if !m.sender.trim().is_empty() {
        m.sender.trim().to_string()
    } else if !is_group && !thread_name.trim().is_empty() {
        thread_name.to_string()
    } else {
        t(lang, "Thành viên", "Member").to_string()
    };
    let quote_sender = if m.mine {
        my_name.to_string()
    } else {
        display_sender.clone()
    };

    let time_str = fmt_time(m.ts);
    let (media_tag, body_text, is_recalled) = split_msg_display(m, lang);
    let quote_body = if let Some(tag) = media_tag.as_deref() {
        format!("{tag} {body_text}")
    } else {
        body_text.clone()
    };

    let st_task = store.clone();
    let tid_task = tid.to_string();
    let tname_task = thread_name.to_string();
    let msg_id_task = m.id.clone();
    let msg_ts = m.ts;
    let preview_task = quote_body.clone();
    let title_task = split_task_title(&quote_body, &quote_sender, lang);

    let st_quote = store.clone();
    let sender_quote = quote_sender;
    let body_quote = quote_body;

    let mut header_left = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if m.mine { pal.accent_fg } else { pal.text })
                .truncate()
                .child(display_sender),
        );

    if m.pending {
        header_left = header_left.child(
            div()
                .text_size(px(12.0))
                .text_color(pal.faint)
                .flex_shrink_0()
                .child(t(lang, "Đang gửi...", "Sending...")),
        );
    } else if m.failed {
        header_left = header_left.child(
            div()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(5.0))
                .bg(pal.danger_soft)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.danger)
                .flex_shrink_0()
                .child(t(lang, "Lỗi gửi", "Failed")),
        );
    }

    let header_time = (!time_str.is_empty()).then(|| {
        div()
            .text_size(px(12.5))
            .text_color(pal.muted)
            .flex_shrink_0()
            .child(time_str)
    });

    let micro_actions = if !is_recalled {
        Some(
            div()
                .w_full()
                .pt(px(4.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "split-task-{idx}"
                        ))))
                        .h(px(26.0))
                        .px(px(9.0))
                        .rounded(px(7.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .gap(px(4.5))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.muted)
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(pal.accent_soft)
                                .border_color(pal.accent_border)
                                .text_color(pal.accent_fg)
                        })
                        .tooltip(move |window, cx| {
                            Tooltip::new(t(
                                lang,
                                "Tạo đầu việc từ tin nhắn này",
                                "Create task from message",
                            ))
                            .build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            work_actions::create_work_task(
                                st_task.clone(),
                                tid_task.clone(),
                                tname_task.clone(),
                                msg_id_task.clone(),
                                msg_ts,
                                preview_task.clone(),
                                title_task.clone(),
                                0,
                                None,
                                cx,
                            );
                            st_task.update(cx, |s, cx| {
                                s.show_info = true;
                                cx.notify();
                            });
                        })
                        .child(icon(IconKind::CheckSquare, 12.5, pal.accent_fg))
                        .child(t(lang, "+ Việc", "+ Task")),
                )
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "split-quote-{idx}"
                        ))))
                        .h(px(26.0))
                        .px(px(9.0))
                        .rounded(px(7.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .gap(px(4.5))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.muted)
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(pal.surface3)
                                .border_color(pal.border_strong)
                                .text_color(pal.text)
                        })
                        .tooltip(move |window, cx| {
                            Tooltip::new(t(
                                lang,
                                "Trích dẫn sang ô soạn tin khung chính",
                                "Quote into primary chat composer",
                            ))
                            .build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            work_actions::quote_split_msg_to_primary(
                                st_quote.clone(),
                                sender_quote.clone(),
                                body_quote.clone(),
                                cx,
                            );
                        })
                        .child(icon(IconKind::Reply, 12.5, pal.muted))
                        .child(t(lang, "Trích dẫn", "Quote")),
                ),
        )
    } else {
        None
    };

    let mut body_col = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

    if let Some(tag) = media_tag {
        body_col = body_col.child(
            div()
                .flex()
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(2.5))
                        .rounded(px(6.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.muted)
                        .child(tag),
                ),
        );
    }

    body_col = body_col.child(
        div()
            .w_full()
            .min_w(px(0.0))
            .text_size(px(15.0))
            .line_height(px(22.5))
            .text_color(if is_recalled { pal.muted } else { pal.text })
            .when(is_recalled, |el| el.italic())
            .child(body_text),
    );

    div()
        .id(ElementId::Name(SharedString::from(format!("split-row-{idx}"))))
        .w_full()
        .p(px(14.0))
        .rounded(px(12.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .when(m.pending, |el| el.opacity(0.76))
        .when(m.mine, |el| {
            el.bg(pal.mine)
                .border_1()
                .border_color(if m.failed {
                    pal.danger_border
                } else {
                    pal.mine_border
                })
        })
        .when(!m.mine, |el| {
            el.bg(pal.surface2)
                .border_1()
                .border_color(gpui::transparent_black())
                .hover(move |s| s.border_color(pal.border))
        })
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(header_left)
                .when_some(header_time, |el, t_el| el.child(t_el)),
        )
        .child(body_col)
        .when_some(micro_actions, |el, acts| el.child(acts))
        .into_any_element()
}

impl Render for SplitChatPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, lang, split_tid, split_thread, split_rev, split_loading, split_msgs, my_name) = {
            let s = self.store.read(cx);
            let pal = theme::palette(&s.shell_settings.theme);
            let my_name = if !s.me.name.trim().is_empty() {
                s.me.name.clone()
            } else if !s.account.trim().is_empty() {
                s.account.clone()
            } else {
                t(s.lang(), "Bạn", "You").to_string()
            };
            (
                pal,
                s.lang(),
                s.split_thread_id.clone(),
                s.split_thread().cloned(),
                s.split_messages_rev,
                s.split_loading,
                s.split_messages.clone(),
                my_name,
            )
        };

        if self.last_lang != lang {
            self.last_lang = lang;
            let ph = t(
                lang,
                "Nhắn nhanh vào khung song song...",
                "Quick reply in split view...",
            );
            self.input
                .update(cx, |inp, cx| inp.set_placeholder(ph, window, cx));
        }

        let Some(tid) = split_tid else {
            self.last_tid = None;
            return div().size_full().bg(pal.surface).into_any_element();
        };

        let tid_changed = self.last_tid.as_deref() != Some(tid.as_str());
        if tid_changed || self.last_rev != split_rev {
            self.last_rev = split_rev;
            self.last_tid = Some(tid.clone());
            if tid_changed && !self.input.read(cx).value().is_empty() {
                self.input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
            }
            let sh = self.scroll_handle.clone();
            window.on_next_frame(move |_, _| {
                let max_y = sh.max_offset().y;
                sh.set_offset(point(px(0.0), -max_y));
            });
        }

        let thread_name = split_thread
            .as_ref()
            .map(|th| {
                if !th.group && !th.alias.trim().is_empty() {
                    th.alias.trim().to_string()
                } else if !th.name.trim().is_empty() {
                    th.name.clone()
                } else {
                    tid.clone()
                }
            })
            .unwrap_or_else(|| tid.clone());
        let is_group = split_thread.as_ref().is_some_and(|th| th.group);

        let st_swap = self.store.clone();
        let st_close = self.store.clone();
        let close_tip: &'static str = if cfg!(target_os = "macos") {
            t(lang, "Đóng khung song song (Cmd+\\)", "Close split view (Cmd+\\)")
        } else {
            t(lang, "Đóng khung song song (Ctrl+\\)", "Close split view (Ctrl+\\)")
        };

        let header = div()
            .id("split-pane-header")
            .h(px(68.0))
            .w_full()
            .flex_shrink_0()
            .px(px(20.0))
            .bg(pal.surface)
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(16.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .child(thread_name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(pal.muted)
                            .child(t(lang, "Khung song song", "Split view")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("split-hdr-swap")
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3).text_color(pal.text))
                            .active(|s| s.opacity(0.8))
                            .tooltip(move |window, cx| {
                                Tooltip::new(t(
                                    lang,
                                    "Hoán đổi với khung chính",
                                    "Swap with primary chat",
                                ))
                                .build(window, cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                work_actions::swap_split_and_primary(st_swap.clone(), cx);
                            })
                            .child(t(lang, "Hoán đổi", "Swap")),
                    )
                    .child(
                        div()
                            .id("split-hdr-close")
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3).text_color(pal.text))
                            .active(|s| s.opacity(0.8))
                            .tooltip(move |window, cx| Tooltip::new(close_tip).build(window, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                work_actions::close_split_thread(st_close.clone(), cx);
                            })
                            .child(t(lang, "Đóng", "Close")),
                    ),
            );

        let mut feed_list = div()
            .id("split-pane-feed")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(14.0));

        if split_loading && split_msgs.is_empty() {
            feed_list = feed_list.child(
                div()
                    .flex_1()
                    .py(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.5))
                    .text_color(pal.muted)
                    .child(t(lang, "Đang tải tin nhắn...", "Loading messages...")),
            );
        } else if split_msgs.is_empty() {
            feed_list = feed_list.child(
                div()
                    .flex_1()
                    .py(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.5))
                    .text_color(pal.muted)
                    .child(t(lang, "Chưa có tin nhắn", "No messages yet")),
            );
        } else {
            for (idx, m) in split_msgs.iter().enumerate() {
                feed_list = feed_list.child(render_split_message_row(
                    &self.store,
                    idx,
                    m,
                    &tid,
                    &thread_name,
                    is_group,
                    &my_name,
                    pal,
                    lang,
                ));
            }
        }

        let feed_wrap = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .bg(pal.surface)
            .child(feed_list)
            .child(vertical_scrollbar_auto(
                "split-pane-vscroll",
                &self.scroll_handle,
                pal,
            ));

        let can_send = !self.input.read(cx).value().trim().is_empty();
        let quick_reply = div()
            .id("split-pane-composer")
            .w_full()
            .flex_shrink_0()
            .p(px(16.0))
            .border_t_1()
            .border_color(pal.border)
            .bg(pal.surface)
            .child(
                div()
                    .id("split-pane-input-shell")
                    .w_full()
                    .h(px(44.0))
                    .rounded(px(12.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .pl(px(14.0))
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            let fh = this.input.focus_handle(cx);
                            window.focus(&fh, cx);
                        }),
                    )
                    .child(
                        div().flex_1().min_w(px(0.0)).child(
                            Input::new(&self.input)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .bg(gpui::transparent_black())
                                .px(px(0.0))
                                .text_size(px(14.5)),
                        ),
                    )
                    .child(
                        div()
                            .id("split-pane-send")
                            .h(px(34.0))
                            .px(px(14.0))
                            .rounded(px(9.0))
                            .bg(if can_send { pal.accent } else { pal.surface3 })
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if can_send { pal.accent_ink } else { pal.muted })
                            .when(can_send, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(pal.accent2))
                                    .active(|s| s.opacity(0.82))
                            })
                            .tooltip(move |window, cx| {
                                Tooltip::new(t(lang, "Gửi tin nhắn", "Send message"))
                                    .build(window, cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.send_current_input(window, cx);
                            }))
                            .child(t(lang, "Gửi", "Send")),
                    ),
            );

        div()
            .id("split-chat-pane")
            .size_full()
            .bg(pal.surface)
            .flex()
            .flex_col()
            .child(header)
            .child(feed_wrap)
            .child(quick_reply)
            .into_any_element()
    }
}
