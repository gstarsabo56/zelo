//! Zero-knowledge encrypted backup & merge-restore modal (`.zalux-backup`).
//!
//! - Uses `common::should_notify_gated` so zero work runs while closed.
//! - Uses `Palette` tokens from `src/ui/theme.rs` and `zoom::px` exclusively.
//! - Zero emoji anywhere; all status banners use full 4-sided hairline borders.
//! - Scrubs masked password `InputState`s on open and close.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, MouseButton, Render, SharedString,
    Subscription, Window, div,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use zalo_app::backup::{BackupOptions, MIN_PASSWORD_LEN};

use crate::app::{AppStore, backup_actions};
use crate::i18n::t;
use crate::ui::common::{fmt_size, modal_backdrop, should_notify_gated};
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{Palette, hexa, palette};
use crate::ui::zoom::px;

pub struct BackupModalView {
    store: Entity<AppStore>,
    /// `0` = Backup (Sao lưu), `1` = Restore (Khôi phục).
    tab: usize,
    include_images: bool,
    include_videos: bool,
    include_documents: bool,
    backup_pass_input: Entity<InputState>,
    backup_confirm_input: Entity<InputState>,
    restore_pass_input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl BackupModalView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = store.read(cx).lang();
        let backup_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(
                    lang,
                    "Nhập mật khẩu mã hoá (tối thiểu 8 ký tự)…",
                    "Enter encryption password (min 8 characters)…",
                ))
                .masked(true)
        });
        let backup_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(
                    lang,
                    "Nhập lại mật khẩu để xác nhận…",
                    "Re-enter password to confirm…",
                ))
                .masked(true)
        });
        let restore_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(
                    lang,
                    "Nhập mật khẩu đã dùng khi tạo bản sao lưu…",
                    "Enter the password used to create this backup…",
                ))
                .masked(true)
        });

        let mut subs = Vec::new();
        let mut obs_was_open = store.read(cx).backup_modal_open;
        subs.push(cx.observe_in(&store, window, move |this, store, window, cx| {
            let is_open = store.read(cx).backup_modal_open;
            let was_open_before = obs_was_open;
            if !should_notify_gated(is_open, &mut obs_was_open) {
                return;
            }
            if is_open && !was_open_before {
                this.on_opened(window, cx);
            } else if !is_open && was_open_before {
                this.clear_passwords(window, cx);
            }
            cx.notify();
        }));

        subs.push(cx.subscribe_in(
            &backup_pass_input,
            window,
            |_this, _, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &backup_confirm_input,
            window,
            |this, _, ev: &InputEvent, _window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    this.submit_backup(cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &restore_pass_input,
            window,
            |this, _, ev: &InputEvent, _window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    this.submit_restore(cx);
                }
                _ => {}
            },
        ));

        Self {
            store,
            tab: 0,
            include_images: true,
            include_videos: false,
            include_documents: true,
            backup_pass_input,
            backup_confirm_input,
            restore_pass_input,
            _subs: subs,
        }
    }

    fn clear_passwords(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backup_pass_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.backup_confirm_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.restore_pass_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
    }

    fn on_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.store.read(cx).lang();
        self.clear_passwords(window, cx);
        self.backup_pass_input.update(cx, |inp, cx| {
            inp.set_placeholder(
                t(
                    lang,
                    "Nhập mật khẩu mã hoá (tối thiểu 8 ký tự)…",
                    "Enter encryption password (min 8 characters)…",
                ),
                window,
                cx,
            );
        });
        self.backup_confirm_input.update(cx, |inp, cx| {
            inp.set_placeholder(
                t(
                    lang,
                    "Nhập lại mật khẩu để xác nhận…",
                    "Re-enter password to confirm…",
                ),
                window,
                cx,
            );
        });
        self.restore_pass_input.update(cx, |inp, cx| {
            inp.set_placeholder(
                t(
                    lang,
                    "Nhập mật khẩu đã dùng khi tạo bản sao lưu…",
                    "Enter the password used to create this backup…",
                ),
                window,
                cx,
            );
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).backup_busy {
            return;
        }
        self.store.update(cx, |s, cx| {
            s.backup_modal_open = false;
            s.backup_error = None;
            s.backup_result = None;
            s.backup_restore_report = None;
            cx.notify();
        });
    }

    /// Handles `Escape`: blocks closing while a crypto/IO job is active, otherwise closes cleanly.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.store.read(cx).backup_busy {
            return true;
        }
        self.close(cx);
        true
    }

    fn submit_backup(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).backup_busy {
            return;
        }
        let pass = self.backup_pass_input.read(cx).value().to_string();
        let confirm = self.backup_confirm_input.read(cx).value().to_string();
        if pass.chars().count() < MIN_PASSWORD_LEN || pass != confirm {
            return;
        }
        let opts = BackupOptions {
            include_images: self.include_images,
            include_videos: self.include_videos,
            include_documents: self.include_documents,
            excluded_thread_ids: Vec::new(),
        };
        backup_actions::run_backup_with_dialog(self.store.clone(), pass, opts, cx);
    }

    fn submit_restore(&mut self, cx: &mut Context<Self>) {
        let (busy, selected) = {
            let s = self.store.read(cx);
            (s.backup_busy, s.backup_selected_file.clone())
        };
        if busy {
            return;
        }
        let Some((src_path, info)) = selected else {
            return;
        };
        if !info.matches_owner {
            return;
        }
        let pass = self.restore_pass_input.read(cx).value().to_string();
        if pass.is_empty() {
            return;
        }
        backup_actions::run_restore_now(self.store.clone(), src_path, pass, cx);
    }

    fn render_seg_btn(
        id: impl Into<ElementId>,
        ic: IconKind,
        label: &'static str,
        active: bool,
        disabled: bool,
        pal: Palette,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let (bg, fg, border) = if active {
            (
                if pal.is_dark {
                    pal.accent_soft
                } else {
                    pal.surface
                },
                if pal.is_dark {
                    pal.text
                } else {
                    pal.accent_fg
                },
                if pal.is_dark {
                    pal.accent_border
                } else {
                    pal.border_strong
                },
            )
        } else {
            (
                gpui::transparent_black(),
                pal.muted,
                gpui::transparent_black(),
            )
        };
        div()
            .id(id)
            .flex_1()
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(7.5))
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_size(px(12.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .when(!active, |d2| d2.hover(move |s| s.bg(pal.hover_subtle)))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_click(window, cx);
                    })
            })
            .when(disabled, |d| d.opacity(0.6))
            .child(icon(ic, 13.5, fg))
            .child(label)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scope_check(
        id: impl Into<ElementId>,
        ic: IconKind,
        label: &'static str,
        checked: bool,
        locked: bool,
        disabled: bool,
        pal: Palette,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let box_bg = if checked {
            if locked {
                pal.accent_soft
            } else {
                pal.accent
            }
        } else {
            pal.surface
        };
        let box_border = if checked {
            if locked {
                pal.accent_border
            } else {
                pal.accent
            }
        } else {
            pal.border_strong
        };
        let check_fg = if locked { pal.accent_fg } else { pal.accent_ink };
        div()
            .id(id)
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(9.0))
            .bg(if checked { pal.surface2 } else { pal.surface })
            .border_1()
            .border_color(if checked { pal.border_strong } else { pal.border })
            .flex()
            .items_center()
            .gap(px(9.0))
            .when(!locked && !disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(pal.surface2).border_color(pal.border_strong))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_toggle(window, cx);
                    })
            })
            .when(disabled && !locked, |d| d.opacity(0.6))
            .child(
                div()
                    .size(px(16.0))
                    .rounded(px(4.5))
                    .bg(box_bg)
                    .border_1()
                    .border_color(box_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .when(checked, |d| d.child(icon(IconKind::Check, 11.0, check_fg))),
            )
            .child(icon(ic, 14.0, if checked { pal.accent_fg } else { pal.muted }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(if locked { pal.muted } else { pal.text })
                    .child(label),
            )
            .into_any_element()
    }

    fn render_scope_pill(label: &'static str, pal: Palette) -> AnyElement {
        div()
            .px(px(7.0))
            .py(px(2.5))
            .rounded(px(6.0))
            .bg(pal.surface2)
            .border_1()
            .border_color(pal.border)
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text2)
            .child(label)
            .into_any_element()
    }

    fn render_stat_cell(label: &'static str, value: String, pal: Palette) -> AnyElement {
        div()
            .flex_1()
            .min_w(px(0.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(pal.muted)
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(value),
            )
            .into_any_element()
    }
}

impl Render for BackupModalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            is_open,
            busy,
            backup_error,
            backup_result,
            selected_file,
            restore_report,
            theme_name,
            lang,
            viewport,
            me_name,
            my_uid,
        ) = {
            let s = self.store.read(cx);
            (
                s.backup_modal_open,
                s.backup_busy,
                s.backup_error.clone(),
                s.backup_result.clone(),
                s.backup_selected_file.clone(),
                s.backup_restore_report.clone(),
                s.shell_settings.theme.clone(),
                s.lang(),
                s.viewport,
                s.me.name.clone(),
                s.my_uid.clone(),
            )
        };

        if !is_open {
            return div().into_any_element();
        }

        let pal = palette(&theme_name);
        let modal_w = (viewport.0 as f32 - 32.0).clamp(320.0, 560.0);
        let modal_h = (viewport.1 as f32 - 48.0).clamp(360.0, 720.0);

        let pass = self.backup_pass_input.read(cx).value().to_string();
        let confirm = self.backup_confirm_input.read(cx).value().to_string();
        let restore_pass = self.restore_pass_input.read(cx).value().to_string();

        let pass_len = pass.chars().count();
        let pass_ok = pass_len >= MIN_PASSWORD_LEN;
        let pass_match = !confirm.is_empty() && pass == confirm;
        let can_submit_backup = !busy && pass_ok && pass_match;

        let selected_matches_owner = selected_file
            .as_ref()
            .is_some_and(|(_, info)| info.matches_owner);
        let can_submit_restore =
            !busy && selected_matches_owner && !restore_pass.is_empty();

        let success_bg = hexa(0x10b981, if pal.is_dark { 0.14 } else { 0.09 });
        let success_border = hexa(0x10b981, if pal.is_dark { 0.36 } else { 0.30 });

        let account_label = if !me_name.trim().is_empty() {
            format!("{} ({my_uid})", me_name.trim())
        } else {
            my_uid.clone()
        };

        // --- Header ---
        let view_close_btn = cx.entity().clone();
        let header = div()
            .px(px(18.0))
            .py(px(14.0))
            .border_b_1()
            .border_color(pal.line_soft)
            .flex()
            .items_center()
            .gap(px(11.0))
            .child(
                div()
                    .size(px(34.0))
                    .rounded(px(9.5))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Shield, 17.0, pal.accent_fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(t(
                                lang,
                                "Sao lưu & Khôi phục mã hoá",
                                "Encrypted Backup & Restore",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .truncate()
                            .child(format!(".zelo-backup · {account_label}")),
                    ),
            )
            .child(
                div()
                    .id("backup-modal-close")
                    .size(px(28.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!busy, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_subtle))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_close_btn.update(cx, |this, cx| this.close(cx));
                            })
                    })
                    .when(busy, |d| d.opacity(0.4))
                    .child(icon(IconKind::Close, 15.0, pal.muted)),
            );

        // --- Segmented tab switcher ---
        let v_tab0 = cx.entity().clone();
        let v_tab1 = cx.entity().clone();
        let tab_bar = div()
            .w_full()
            .p(px(3.5))
            .rounded(px(10.0))
            .bg(pal.bg2)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(Self::render_seg_btn(
                "backup-tab-create",
                IconKind::Lock,
                t(lang, "Sao lưu", "Backup"),
                self.tab == 0,
                busy,
                pal,
                move |_, cx| {
                    v_tab0.update(cx, |this, cx| {
                        if this.tab != 0 {
                            this.tab = 0;
                            this.store.update(cx, |s, cx| {
                                s.backup_error = None;
                                cx.notify();
                            });
                            cx.notify();
                        }
                    });
                },
            ))
            .child(Self::render_seg_btn(
                "backup-tab-restore",
                IconKind::History,
                t(lang, "Khôi phục", "Restore"),
                self.tab == 1,
                busy,
                pal,
                move |_, cx| {
                    v_tab1.update(cx, |this, cx| {
                        if this.tab != 1 {
                            this.tab = 1;
                            this.store.update(cx, |s, cx| {
                                s.backup_error = None;
                                cx.notify();
                            });
                            cx.notify();
                        }
                    });
                },
            ));

        // --- Tab content ---
        let body_content: AnyElement = if self.tab == 0 {
            let v_img = cx.entity().clone();
            let v_vid = cx.entity().clone();
            let v_doc = cx.entity().clone();

            let (val_text, val_color): (SharedString, gpui::Hsla) = if pass.is_empty() && confirm.is_empty() {
                (
                    t(
                        lang,
                        "Mật khẩu không thể khôi phục nếu quên — hãy lưu giữ an toàn.",
                        "Passwords cannot be recovered if forgotten — store it safely.",
                    )
                    .into(),
                    pal.muted,
                )
            } else if !pass_ok {
                (
                    if lang.is_en() {
                        format!("Password needs at least {MIN_PASSWORD_LEN} characters ({pass_len}/{MIN_PASSWORD_LEN}).")
                    } else {
                        format!("Mật khẩu cần tối thiểu {MIN_PASSWORD_LEN} ký tự ({pass_len}/{MIN_PASSWORD_LEN}).")
                    }
                    .into(),
                    pal.amber,
                )
            } else if confirm.is_empty() {
                (
                    t(
                        lang,
                        "Nhập lại mật khẩu ở ô bên dưới để xác nhận.",
                        "Re-enter your password below to confirm.",
                    )
                    .into(),
                    pal.muted,
                )
            } else if !pass_match {
                (
                    t(
                        lang,
                        "Mật khẩu xác nhận không khớp.",
                        "Confirmation password does not match.",
                    )
                    .into(),
                    pal.danger,
                )
            } else {
                (
                    t(
                        lang,
                        "Mật khẩu hợp lệ và khớp nhau. Sẵn sàng mã hoá.",
                        "Password meets length requirements and matches.",
                    )
                    .into(),
                    pal.green,
                )
            };

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                // Zero-knowledge note card (full 1px hairline border)
                .child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(pal.surface2)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .child(
                            div()
                                .pt(px(1.5))
                                .flex_shrink_0()
                                .child(icon(IconKind::Shield, 15.0, pal.accent_fg)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .text_color(pal.text2)
                                .whitespace_normal()
                                .child(t(
                                    lang,
                                    "Mã hoá cục bộ bằng AES-256-GCM + Argon2id và gắn chặt vào tài khoản Zalo hiện tại. Không bao giờ xuất phiên đăng nhập, cookie hay mã PIN khoá ứng dụng.",
                                    "Encrypted locally with AES-256-GCM + Argon2id and bound to your current Zalo account. Never exports login sessions, cookies, or App Lock PINs.",
                                )),
                        ),
                )
                // Scope checkboxes
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.muted)
                                .child(t(lang, "Phạm vi sao lưu", "Backup scope")),
                        )
                        .child(Self::render_scope_check(
                            "backup-scope-core",
                            IconKind::Chat,
                            t(
                                lang,
                                "Tin nhắn, danh bạ, bản nháp & việc cần làm (luôn bao gồm)",
                                "Messages, contacts, drafts & todos (always included)",
                            ),
                            true,
                            true,
                            busy,
                            pal,
                            |_, _| {},
                        ))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(div().flex_1().min_w(px(0.0)).child(Self::render_scope_check(
                                    "backup-scope-images",
                                    IconKind::Image,
                                    t(lang, "Hình ảnh", "Images"),
                                    self.include_images,
                                    false,
                                    busy,
                                    pal,
                                    move |_, cx| {
                                        v_img.update(cx, |this, cx| {
                                            this.include_images = !this.include_images;
                                            cx.notify();
                                        });
                                    },
                                )))
                                .child(div().flex_1().min_w(px(0.0)).child(Self::render_scope_check(
                                    "backup-scope-videos",
                                    IconKind::Video,
                                    t(lang, "Video", "Videos"),
                                    self.include_videos,
                                    false,
                                    busy,
                                    pal,
                                    move |_, cx| {
                                        v_vid.update(cx, |this, cx| {
                                            this.include_videos = !this.include_videos;
                                            cx.notify();
                                        });
                                    },
                                )))
                                .child(div().flex_1().min_w(px(0.0)).child(Self::render_scope_check(
                                    "backup-scope-docs",
                                    IconKind::File,
                                    t(lang, "Tài liệu", "Documents"),
                                    self.include_documents,
                                    false,
                                    busy,
                                    pal,
                                    move |_, cx| {
                                        v_doc.update(cx, |this, cx| {
                                            this.include_documents = !this.include_documents;
                                            cx.notify();
                                        });
                                    },
                                ))),
                        ),
                )
                // Password + Confirm fields
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.muted)
                                        .child(t(lang, "Mật khẩu mã hoá", "Encryption password")),
                                )
                                .child(
                                    Input::new(&self.backup_pass_input)
                                        .small()
                                        .disabled(busy)
                                        .w_full(),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.muted)
                                        .child(t(lang, "Xác nhận mật khẩu", "Confirm password")),
                                )
                                .child(
                                    Input::new(&self.backup_confirm_input)
                                        .small()
                                        .disabled(busy)
                                        .w_full(),
                                ),
                        )
                        // Fixed-height inline feedback line (zero layout shift)
                        .child(
                            div()
                                .min_h(px(18.0))
                                .text_size(px(11.5))
                                .text_color(val_color)
                                .child(val_text),
                        ),
                )
                .into_any_element()
        } else {
            // --- Restore tab ---
            let st_pick = self.store.clone();
            let file_card: AnyElement = if let Some((ref path, ref info)) = selected_file {
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("backup.zelo-backup")
                    .to_string();
                let size_str = fmt_size(info.file_size_bytes as i64);
                let match_bg = if info.matches_owner {
                    success_bg
                } else {
                    pal.danger_soft
                };
                let match_border = if info.matches_owner {
                    success_border
                } else {
                    pal.danger_border
                };
                let match_fg = if info.matches_owner {
                    pal.green
                } else {
                    pal.danger
                };
                let match_icon = if info.matches_owner {
                    IconKind::Check
                } else {
                    IconKind::Close
                };
                let match_label = if info.matches_owner {
                    t(lang, "Khớp tài khoản hiện tại", "Matches current account")
                } else {
                    t(lang, "Sai tài khoản Zalo", "Wrong Zalo account")
                };

                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(icon(IconKind::File, 15.0, pal.accent_fg))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .truncate()
                                            .child(file_name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.muted)
                                            .flex_shrink_0()
                                            .child(size_str),
                                    ),
                            )
                            .child(
                                div()
                                    .id("backup-repick-file")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(7.0))
                                    .bg(pal.surface)
                                    .border_1()
                                    .border_color(pal.border)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text2)
                                    .flex_shrink_0()
                                    .when(!busy, |d| {
                                        d.cursor_pointer()
                                            .hover(move |s| s.border_color(pal.border_strong))
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                backup_actions::pick_restore_file_and_inspect(
                                                    st_pick.clone(),
                                                    cx,
                                                );
                                            })
                                    })
                                    .child(t(lang, "Đổi tệp", "Change")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .child(Self::render_scope_pill(
                                        t(lang, "Tin nhắn & CSDL", "Messages & DB"),
                                        pal,
                                    ))
                                    .when(info.include_images, |d| {
                                        d.child(Self::render_scope_pill(
                                            t(lang, "Hình ảnh", "Images"),
                                            pal,
                                        ))
                                    })
                                    .when(info.include_videos, |d| {
                                        d.child(Self::render_scope_pill(
                                            t(lang, "Video", "Videos"),
                                            pal,
                                        ))
                                    })
                                    .when(info.include_documents, |d| {
                                        d.child(Self::render_scope_pill(
                                            t(lang, "Tài liệu", "Documents"),
                                            pal,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(7.0))
                                    .bg(match_bg)
                                    .border_1()
                                    .border_color(match_border)
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(match_fg)
                                    .child(icon(match_icon, 12.0, match_fg))
                                    .child(match_label),
                            ),
                    )
                    .into_any_element()
            } else {
                div()
                    .id("backup-pick-file")
                    .w_full()
                    .px(px(14.0))
                    .py(px(16.0))
                    .rounded(px(10.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border_strong)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .when(!busy, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_subtle).border_color(pal.accent_border))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                backup_actions::pick_restore_file_and_inspect(st_pick.clone(), cx);
                            })
                    })
                    .child(icon(IconKind::Folder, 16.0, pal.accent_fg))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .child(t(
                                lang,
                                "Chọn tệp .zelo-backup / .zalux-backup",
                                "Select .zelo-backup / .zalux-backup file",
                            )),
                    )
                    .into_any_element()
            };

            let report_card: Option<AnyElement> = restore_report.as_ref().map(|rep| {
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(success_bg)
                    .border_1()
                    .border_color(success_border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(icon(IconKind::Check, 14.5, pal.green))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(t(
                                        lang,
                                        "Khôi phục và hợp nhất hoàn tất",
                                        "Restore & merge complete",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(Self::render_stat_cell(
                                t(lang, "Hội thoại", "Conversations"),
                                rep.conversations_merged.to_string(),
                                pal,
                            ))
                            .child(Self::render_stat_cell(
                                t(lang, "Tin nhắn mới", "Messages added"),
                                rep.messages_inserted.to_string(),
                                pal,
                            ))
                            .child(Self::render_stat_cell(
                                t(lang, "Nháp / Việc", "Drafts / Todos"),
                                format!("{} / {}", rep.drafts_merged, rep.todos_merged),
                                pal,
                            ))
                            .child(Self::render_stat_cell(
                                t(lang, "Tệp media", "Media files"),
                                rep.media_files_restored.to_string(),
                                pal,
                            )),
                    )
                    .when(rep.outbox_merged > 0 || rep.media_files_skipped > 0, |d| {
                        let note = if lang.is_en() {
                            format!(
                                "Outbox merged (paused): {} · Existing media skipped: {}",
                                rep.outbox_merged, rep.media_files_skipped
                            )
                        } else {
                            format!(
                                "Tin chờ gửi (tạm dừng): {} · Tệp media trùng bỏ qua: {}",
                                rep.outbox_merged, rep.media_files_skipped
                            )
                        };
                        d.child(div().text_size(px(11.0)).text_color(pal.muted).child(note))
                    })
                    .into_any_element()
            });

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.muted)
                                .child(t(lang, "Tệp bản sao lưu", "Backup archive")),
                        )
                        .child(file_card),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.muted)
                                .child(t(lang, "Mật khẩu giải mã", "Decryption password")),
                        )
                        .child(
                            Input::new(&self.restore_pass_input)
                                .small()
                                .disabled(busy || !selected_matches_owner)
                                .w_full(),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(pal.muted)
                                .child(t(
                                    lang,
                                    "Dữ liệu khôi phục sẽ được hợp nhất an toàn mà không xoá tin nhắn mới hơn trên máy này.",
                                    "Restored history merges safely without overwriting newer messages on this device.",
                                )),
                        ),
                )
                .when_some(report_card, |d, card| d.child(card))
                .into_any_element()
        };

        // --- Status / Error / Result banners (full 1px hairline border) ---
        let busy_banner: Option<AnyElement> = if busy {
            let msg = if self.tab == 0 {
                t(
                    lang,
                    "Đang dẫn xuất khoá Argon2id và mã hoá bản sao lưu…",
                    "Deriving Argon2id key and encrypting backup archive…",
                )
            } else {
                t(
                    lang,
                    "Đang dẫn xuất khoá Argon2id, giải mã và hợp nhất dữ liệu…",
                    "Deriving Argon2id key, decrypting and merging data…",
                )
            };
            Some(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(9.0))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconKind::Refresh, 14.0, pal.accent_fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent_fg)
                            .child(msg),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        let error_banner: Option<AnyElement> = backup_error.map(|err| {
            div()
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(9.0))
                .bg(pal.danger_soft)
                .border_1()
                .border_color(pal.danger_border)
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .pt(px(1.5))
                        .flex_shrink_0()
                        .child(icon(IconKind::Info, 14.0, pal.danger)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.0))
                        .text_color(pal.danger)
                        .whitespace_normal()
                        .child(err),
                )
                .into_any_element()
        });

        let result_banner: Option<AnyElement> = if self.tab == 0 {
            backup_result.map(|msg| {
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(9.0))
                    .bg(success_bg)
                    .border_1()
                    .border_color(success_border)
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .pt(px(1.5))
                            .flex_shrink_0()
                            .child(icon(IconKind::Check, 14.0, pal.green)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.0))
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(msg),
                    )
                    .into_any_element()
            })
        } else {
            None
        };

        // --- Footer actions ---
        let view_cancel = cx.entity().clone();
        let view_submit = cx.entity().clone();
        let primary_enabled = if self.tab == 0 {
            can_submit_backup
        } else {
            can_submit_restore
        };
        let primary_label = if self.tab == 0 {
            if busy {
                t(lang, "Đang sao lưu…", "Backing up…")
            } else {
                t(lang, "Chọn tệp & Sao lưu", "Choose File & Backup")
            }
        } else if busy {
            t(lang, "Đang khôi phục…", "Restoring…")
        } else {
            t(lang, "Giải mã & Hợp nhất", "Decrypt & Merge")
        };
        let primary_icon = if self.tab == 0 {
            IconKind::Lock
        } else {
            IconKind::Download
        };
        let active_tab = self.tab;

        let footer = div()
            .px(px(18.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(pal.line_soft)
            .bg(pal.surface)
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(
                div()
                    .id("backup-modal-cancel")
                    .h(px(34.0))
                    .px(px(14.0))
                    .rounded(px(9.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text2)
                    .when(!busy, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.border_color(pal.border_strong).bg(pal.hover_subtle))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_cancel.update(cx, |this, cx| this.close(cx));
                            })
                    })
                    .when(busy, |d| d.opacity(0.45))
                    .child(t(lang, "Đóng", "Close")),
            )
            .child(
                div()
                    .id("backup-modal-primary")
                    .h(px(34.0))
                    .px(px(15.0))
                    .rounded(px(9.0))
                    .bg(if primary_enabled {
                        pal.accent
                    } else {
                        pal.surface2
                    })
                    .border_1()
                    .border_color(if primary_enabled {
                        pal.accent
                    } else {
                        pal.border
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if primary_enabled {
                        pal.accent_ink
                    } else {
                        pal.faint
                    })
                    .when(primary_enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(pal.accent2))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_submit.update(cx, |this, cx| {
                                    if active_tab == 0 {
                                        this.submit_backup(cx);
                                    } else {
                                        this.submit_restore(cx);
                                    }
                                });
                            })
                    })
                    .child(icon(
                        primary_icon,
                        13.5,
                        if primary_enabled {
                            pal.accent_ink
                        } else {
                            pal.faint
                        },
                    ))
                    .child(primary_label),
            );

        let card = div()
            .w(px(modal_w))
            .max_w(px(modal_w))
            .max_h(px(modal_h))
            .rounded(px(16.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(header)
            .child(
                div()
                    .id("backup-modal-body")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(tab_bar)
                    .child(body_content)
                    .when_some(busy_banner, |d, b| d.child(b))
                    .when_some(error_banner, |d, e| d.child(e))
                    .when_some(result_banner, |d, r| d.child(r)),
            )
            .child(footer);

        let view_bg_close = cx.entity().clone();
        modal_backdrop(
            "backup-modal-backdrop",
            pal,
            move |_, cx| {
                view_bg_close.update(cx, |this, cx| this.close(cx));
            },
            card,
        )
    }
}

pub fn render_backup_modal(view: &Entity<BackupModalView>) -> AnyElement {
    view.clone().into_any_element()
}
