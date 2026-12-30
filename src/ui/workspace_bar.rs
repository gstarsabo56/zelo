//! Thanh lệnh không gian làm việc toàn cục 38px (Global Workspace Command Bar)
//! hiển thị trên cùng ở chế độ Desktop đã đăng nhập:
//! - Trái: Biểu trưng Zelo + chuyển nhanh Đa hồ sơ tài khoản (1-click popover).
//! - Giữa: Thanh tìm kiếm & Command Palette (`Cmd K` / `Ctrl K`).
//! - Phải: Trạng thái kết nối mạng + đổi Sáng/Tối + Sao lưu mã hoá + Khoá ứng dụng + Thiết lập.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FontWeight, ImageSource, MouseButton, ObjectFit, Render,
    SharedString, Subscription, Window, anchored, deferred, div, img, point,
};
use gpui_component::tooltip::Tooltip;
use serde_json::json;

use crate::app::{AppStore, ConnectionState, media_cache, profile_actions};
use crate::i18n::{Lang, t};
use crate::ui::icons::{IconKind, icon};
use crate::ui::settings;
use crate::ui::theme::{Palette, palette};
use crate::ui::zoom::{logical, px};

/// Chiều cao cố định (logical px) của thanh lệnh không gian làm việc.
pub const WORKSPACE_BAR_HEIGHT_PX: f32 = 38.0;

#[derive(Clone, PartialEq, Eq)]
struct WorkspaceBarSnapshot {
    logged_in: bool,
    mobile_layout: bool,
    theme: String,
    primary_color: String,
    oled_dark: bool,
    lang: Lang,
    me_name: String,
    active_profile_id: String,
    profiles_sig: Vec<(String, String, Option<String>, bool)>,
    connection_state: ConnectionState,
    settings_open: bool,
    backup_modal_open: bool,
    command_palette_open: bool,
    app_lock_enabled: bool,
    has_blocking_overlay: bool,
}

impl WorkspaceBarSnapshot {
    fn from_store(s: &AppStore) -> Self {
        let profiles_sig = s
            .profiles
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    p.label.clone(),
                    p.last_name.clone(),
                    s.running_profile_ids.contains(&p.id),
                )
            })
            .collect();
        Self {
            logged_in: s.logged_in,
            mobile_layout: s.mobile_layout,
            theme: s.shell_settings.theme.clone(),
            primary_color: s.shell_settings.primary_color.clone(),
            oled_dark: s.shell_settings.oled_dark,
            lang: s.lang(),
            me_name: s.me.name.clone(),
            active_profile_id: s.active_profile_id.clone(),
            profiles_sig,
            connection_state: s.connection_state.clone(),
            settings_open: s.settings_open,
            backup_modal_open: s.backup_modal_open,
            command_palette_open: s.command_palette_open,
            app_lock_enabled: s.app_lock.enabled,
            has_blocking_overlay: s.settings_open
                || s.command_palette_open
                || s.backup_modal_open
                || s.profile_modal_open
                || s.storage_modal_open
                || s.app_lock.locked(),
        }
    }
}

pub struct WorkspaceBarView {
    store: Entity<AppStore>,
    profile_menu_open: bool,
    profile_menu_closed_at: Option<Instant>,
    last_snapshot: WorkspaceBarSnapshot,
    _sub: Subscription,
}

impl WorkspaceBarView {
    pub fn new(store: Entity<AppStore>, cx: &mut Context<Self>) -> Self {
        let initial_snapshot = WorkspaceBarSnapshot::from_store(store.read(cx));
        let sub = cx.observe(&store, |this, store, cx| {
            let next = WorkspaceBarSnapshot::from_store(store.read(cx));
            let closed_menu = if this.profile_menu_open && next.has_blocking_overlay {
                this.profile_menu_open = false;
                true
            } else {
                false
            };
            if next != this.last_snapshot || closed_menu {
                this.last_snapshot = next;
                cx.notify();
            }
        });
        Self {
            store,
            profile_menu_open: false,
            profile_menu_closed_at: None,
            last_snapshot: initial_snapshot,
            _sub: sub,
        }
    }

    /// Đóng popover chuyển tài khoản khi nhấn Escape. Trả về `true` nếu đã tiêu thụ phím.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.profile_menu_open {
            self.profile_menu_open = false;
            self.profile_menu_closed_at = Some(Instant::now());
            cx.notify();
            true
        } else {
            false
        }
    }

    fn close_profile_menu(&mut self, cx: &mut Context<Self>) {
        if self.profile_menu_open {
            self.profile_menu_open = false;
            self.profile_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn toggle_profile_menu(&mut self, cx: &mut Context<Self>) {
        if self.profile_menu_open {
            self.close_profile_menu(cx);
            return;
        }
        // Chống mở lại ngay lập tức khi `on_mouse_down_out` vừa đóng popover cùng cú click.
        if let Some(at) = self.profile_menu_closed_at {
            if at.elapsed() < Duration::from_millis(180) {
                return;
            }
        }
        self.profile_menu_open = true;
        profile_actions::refresh_profiles_async(self.store.clone(), cx);
        cx.notify();
    }

    fn render_icon_action(
        id: &'static str,
        kind: IconKind,
        active: bool,
        tip: &'static str,
        pal: Palette,
        on_click: impl Fn(&mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let icon_color = if active { pal.accent_fg } else { pal.muted };
        div()
            .id(id)
            .size(px(26.0))
            .rounded(px(7.0))
            .bg(if active {
                pal.accent_soft
            } else {
                gpui::transparent_black()
            })
            .border_1()
            .border_color(if active {
                pal.accent_border
            } else {
                gpui::transparent_black()
            })
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .hover(move |s| {
                if active {
                    s.border_color(pal.accent)
                } else {
                    s.bg(pal.surface2).border_color(pal.border)
                }
            })
            .active(|s| s.opacity(0.75))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_click(window, cx);
            })
            .child(icon(kind, 14.0, icon_color))
            .into_any_element()
    }

    fn render_profile_popover(
        &self,
        profiles: Vec<zalo_app::profile::ProfileMeta>,
        running_ids: &std::collections::HashSet<String>,
        lang: Lang,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (active_profile_id, me_name) = {
            let s = self.store.read(cx);
            (s.active_profile_id.clone(), s.me.name.trim().to_string())
        };
        let count = profiles.len();
        let can_add = count < zalo_app::profile::MAX_PROFILES;

        let mut list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0));

        for (idx, p) in profiles.into_iter().enumerate() {
            let is_active = p.id == active_profile_id;
            let is_running = is_active || running_ids.contains(&p.id);
            let sub_name = p
                .last_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| (is_active && !me_name.trim().is_empty()).then(|| me_name.to_string()))
                .unwrap_or_else(|| t(lang, "Chưa đăng nhập", "Not signed in").to_string());

            let dot_color = if is_active {
                pal.accent
            } else if is_running {
                pal.online_dot
            } else {
                pal.faint
            };

            let (status_label, status_bg, status_fg) = if is_active {
                (
                    t(lang, "Đang dùng", "Current"),
                    pal.accent_soft,
                    pal.accent_fg,
                )
            } else if is_running {
                (
                    t(lang, "Đang mở", "Running"),
                    pal.surface2,
                    pal.green,
                )
            } else {
                (
                    t(lang, "Chưa mở", "Closed"),
                    pal.surface2,
                    pal.muted,
                )
            };

            let pid = p.id.clone();
            let row = div()
                .id(("ws-profile-item", idx))
                .w_full()
                .px(px(8.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(if is_active {
                    pal.surface2
                } else {
                    gpui::transparent_black()
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .hover(move |s| s.bg(pal.surface2))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_profile_menu(cx);
                    if !is_active {
                        profile_actions::launch_or_focus_profile_async(
                            this.store.clone(),
                            pid.clone(),
                            cx,
                        );
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .bg(dot_color)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(p.label),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(pal.muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(sub_name),
                                ),
                        ),
                )
                .child(
                    div()
                        .px(px(6.5))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(status_bg)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_fg)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(status_label),
                );
            list = list.child(row);
        }

        let mut footer = div()
            .w_full()
            .mt(px(4.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(2.0));

        if can_add {
            footer = footer.child(
                div()
                    .id("ws-profile-add")
                    .w_full()
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface2))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_profile_menu(cx);
                        profile_actions::create_and_launch_profile_async(
                            this.store.clone(),
                            None,
                            cx,
                        );
                    }))
                    .child(icon(IconKind::Plus, 13.0, pal.muted))
                    .child(t(lang, "Thêm tài khoản", "Add account")),
            );
        }

        footer = footer.child(
            div()
                .id("ws-profile-manage")
                .w_full()
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.muted)
                .cursor_pointer()
                .hover(move |s| s.bg(pal.surface2).text_color(pal.text))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_profile_menu(cx);
                    this.store.update(cx, |s, cx| {
                        s.close_popovers();
                        s.settings_target_tab = Some(4);
                        s.settings_open = true;
                        cx.notify();
                    });
                }))
                .child(icon(IconKind::Users, 13.0, pal.muted))
                .child(t(lang, "Quản lý đa hồ sơ…", "Manage profiles…")),
        );

        let menu = div()
            .id("ws-profile-menu")
            .occlude()
            .w(px(276.0))
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_profile_menu(cx);
            }))
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(4.0))
                    .pb(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.muted)
                            .child(t(lang, "TÀI KHOẢN & HỒ SƠ", "ACCOUNTS & PROFILES")),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.5))
                            .rounded(px(5.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.muted)
                            .child(format!("{count}/{}", zalo_app::profile::MAX_PROFILES)),
                    ),
            )
            .child(list)
            .child(footer);

        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(
                    anchored()
                        .anchor(gpui::Anchor::TopLeft)
                        .offset(point(px(0.0), px(31.0)))
                        .child(menu),
                ),
        )
        .with_priority(52)
        .into_any_element()
    }
}

impl Render for WorkspaceBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            lang,
            theme_name,
            me_name,
            active_profile_id,
            profiles_raw,
            running_ids,
            conn_state,
            settings_open,
            backup_modal_open,
            app_lock_enabled,
        ) = {
            let s = self.store.read(cx);
            (
                s.lang(),
                s.shell_settings.theme.clone(),
                s.me.name.trim().to_string(),
                s.active_profile_id.clone(),
                s.profiles.clone(),
                s.running_profile_ids.clone(),
                s.connection_state.clone(),
                s.settings_open,
                s.backup_modal_open,
                s.app_lock.enabled,
            )
        };

        let pal = palette(&theme_name);
        let vw = logical(window.viewport_size().width);
        let cmd_w = if vw > 100.0 {
            (vw - 450.0).clamp(184.0, 340.0)
        } else {
            340.0
        };

        let profiles: Vec<zalo_app::profile::ProfileMeta> = if profiles_raw.is_empty() {
            vec![zalo_app::profile::ProfileMeta {
                id: active_profile_id.clone(),
                label: zalo_app::profile::active_profile_label(),
                last_uid: None,
                last_name: (!me_name.is_empty()).then_some(me_name.clone()),
                last_avatar: None,
                created_at_ms: 0,
            }]
        } else {
            profiles_raw
        };

        let active_meta_label = profiles
            .iter()
            .find(|p| p.id == active_profile_id)
            .map(|p| p.label.trim().to_string())
            .filter(|l| !l.is_empty());

        let profile_pill_label: SharedString = if zalo_app::profile::is_default_profile() {
            if !me_name.is_empty() {
                me_name.clone().into()
            } else {
                active_meta_label
                    .unwrap_or_else(zalo_app::profile::active_profile_label)
                    .into()
            }
        } else {
            active_meta_label
                .or_else(|| (!me_name.is_empty()).then_some(me_name.clone()))
                .unwrap_or_else(zalo_app::profile::active_profile_label)
                .into()
        };

        let logo_el: AnyElement = if let Some(logo) = media_cache::zelo_logo() {
            img(ImageSource::Render(logo))
                .size(px(20.0))
                .rounded(px(5.0))
                .object_fit(ObjectFit::Cover)
                .flex_shrink_0()
                .into_any_element()
        } else {
            div()
                .size(px(20.0))
                .rounded(px(5.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.text)
                .child("Z")
                .into_any_element()
        };

        let menu_open = self.profile_menu_open;
        let profile_popover = menu_open.then(|| {
            self.render_profile_popover(profiles, &running_ids, lang, pal, cx)
        });

        let left_cluster = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .flex_shrink_0()
                    .child(logo_el)
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child("Zelo"),
                    ),
            )
            .child(div().w(px(1.0)).h(px(14.0)).bg(pal.border).flex_shrink_0())
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .child(
                        div()
                            .id("ws-profile-pill")
                            .h(px(26.0))
                            .max_w(px(210.0))
                            .px(px(8.0))
                            .rounded(px(8.0))
                            .bg(if menu_open { pal.surface2 } else { pal.surface })
                            .border_1()
                            .border_color(if menu_open {
                                pal.border_strong
                            } else {
                                pal.border
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface2).border_color(pal.border_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_profile_menu(cx);
                            }))
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(pal.online_dot)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(profile_pill_label),
                            )
                            .child(icon(
                                if menu_open {
                                    IconKind::ChevronUp
                                } else {
                                    IconKind::ChevronDown
                                },
                                12.0,
                                pal.muted,
                            )),
                    )
                    .children(profile_popover),
            );

        let keycap_label = if cfg!(target_os = "macos") {
            "Cmd K"
        } else {
            "Ctrl K"
        };

        let center_cluster = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("ws-cmd-pill")
                    .w(px(cmd_w))
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface2).border_color(pal.border_strong))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_profile_menu(cx);
                        this.store.update(cx, |s, cx| {
                            if !s.app_lock.locked() {
                                s.close_popovers();
                                s.command_palette_open = true;
                                cx.notify();
                            }
                        });
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(icon(IconKind::Search, 13.0, pal.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.0))
                                    .text_color(pal.muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(t(
                                        lang,
                                        "Tìm hội thoại hoặc chạy lệnh…",
                                        "Search chats or commands…",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(1.5))
                            .rounded(px(5.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(keycap_label),
                    ),
            );

        let net_status_el: AnyElement = match conn_state {
            ConnectionState::Connected => {
                let tip = t(lang, "Đã kết nối", "Connected");
                div()
                    .id("ws-net-status")
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .child(div().size(px(7.0)).rounded_full().bg(pal.online_dot))
                    .into_any_element()
            }
            ConnectionState::Connecting => div()
                .id("ws-net-status")
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .bg(pal.amber_soft)
                .border_1()
                .border_color(pal.amber_border)
                .flex()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .child(div().size(px(7.0)).rounded_full().bg(pal.amber))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.amber)
                        .whitespace_nowrap()
                        .child(t(lang, "Đang kết nối lại", "Reconnecting")),
                )
                .into_any_element(),
            ConnectionState::Disconnected { .. } => div()
                .id("ws-net-status")
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .bg(pal.danger_soft)
                .border_1()
                .border_color(pal.danger_border)
                .flex()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .child(div().size(px(7.0)).rounded_full().bg(pal.danger))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.danger)
                        .whitespace_nowrap()
                        .child(t(lang, "Ngoại tuyến", "Offline")),
                )
                .into_any_element(),
        };

        let st_theme = self.store.clone();
        let next_theme = if pal.is_dark { "light" } else { "dark" };
        let theme_btn = Self::render_icon_action(
            "ws-theme-btn",
            if pal.is_dark {
                IconKind::Sun
            } else {
                IconKind::Moon
            },
            false,
            t(lang, "Đổi Sáng / Tối", "Toggle Light / Dark"),
            pal,
            move |window, cx| {
                settings::apply_shell_patch(&st_theme, json!({ "theme": next_theme }), Some(window), cx);
            },
        );

        let st_backup = self.store.clone();
        let backup_btn = Self::render_icon_action(
            "ws-backup-btn",
            IconKind::Cloud,
            backup_modal_open,
            t(
                lang,
                "Sao lưu & Khôi phục (.zelo-backup)",
                "Encrypted Backup & Restore (.zelo-backup)",
            ),
            pal,
            move |_, cx| {
                st_backup.update(cx, |s, cx| {
                    s.close_popovers();
                    s.backup_error = None;
                    s.backup_result = None;
                    s.backup_restore_report = None;
                    s.backup_modal_open = true;
                    cx.notify();
                });
            },
        );

        let st_lock = self.store.clone();
        let lock_tip = if cfg!(target_os = "macos") {
            t(lang, "Khoá ứng dụng (Cmd+L)", "Lock app (Cmd+L)")
        } else {
            t(lang, "Khoá ứng dụng (Ctrl+L)", "Lock app (Ctrl+L)")
        };
        let lock_btn = Self::render_icon_action(
            "ws-lock-btn",
            IconKind::Lock,
            false,
            lock_tip,
            pal,
            move |_, cx| {
                if app_lock_enabled {
                    crate::ui::app_lock::lock(&st_lock, cx);
                } else {
                    st_lock.update(cx, |s, cx| {
                        s.close_popovers();
                        s.settings_target_tab = Some(1);
                        s.settings_open = true;
                        cx.notify();
                    });
                }
            },
        );

        let st_settings = self.store.clone();
        let settings_tip = if cfg!(target_os = "macos") {
            t(lang, "Thiết lập (Cmd+,)", "Settings (Cmd+,)")
        } else {
            t(lang, "Thiết lập (Ctrl+,)", "Settings (Ctrl+,)")
        };
        let settings_btn = Self::render_icon_action(
            "ws-settings-btn",
            IconKind::Settings,
            settings_open,
            settings_tip,
            pal,
            move |_, cx| {
                st_settings.update(cx, |s, cx| {
                    s.close_popovers();
                    s.settings_open = !s.settings_open;
                    cx.notify();
                });
            },
        );

        let right_cluster = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.0))
            .child(net_status_el)
            .child(
                div()
                    .mx(px(2.0))
                    .w(px(1.0))
                    .h(px(14.0))
                    .bg(pal.border)
                    .flex_shrink_0(),
            )
            .child(theme_btn)
            .child(backup_btn)
            .child(lock_btn)
            .child(settings_btn);

        div()
            .id("zelo-workspace-bar")
            .w_full()
            .h(px(WORKSPACE_BAR_HEIGHT_PX))
            .flex_shrink_0()
            .px(px(12.0))
            .bg(pal.bg)
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(left_cluster)
            .child(center_cluster)
            .child(right_cluster)
    }
}
