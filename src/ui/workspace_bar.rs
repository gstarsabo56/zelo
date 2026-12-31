//! Thanh điều hướng đỉnh 56px theo phong cách Editorial Paper Desk (Mẫu 1):
//! - Trái: Khoảng an toàn đèn giao thông macOS + chữ thương hiệu `Zelo` + đúng 3 mục lớn
//!   (`Hộp thư`, `Đầu việc`, `Danh bạ`).
//! - Giữa: 1 thanh tìm kiếm / Command Palette duy nhất (`Cmd K` / `Ctrl K`).
//! - Phải: 2 nút điềm tĩnh — `Chia đôi` (Split-View) và Menu Tài khoản (gom Đa tài khoản,
//!   Cloud, Sao lưu mã hóa, Khóa ứng dụng, Đổi Sáng/Tối và Thiết lập vào 1 popover gọn).

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, FontWeight, MouseButton, Render, SharedString,
    Subscription, Window, anchored, deferred, div, point,
};
use serde_json::json;

use crate::app::{
    AppStore, ConnectionState, WorkNavView, chat_actions, profile_actions, social_actions,
    work_actions,
};
use crate::i18n::{Lang, t};
use crate::ui::common::avatar_squircle;
use crate::ui::icons::{IconKind, icon};
use crate::ui::settings;
use crate::ui::theme::{Palette, hexa, palette};
use crate::ui::zoom::{logical, px};

/// Chiều cao cố định (logical px) của thanh đỉnh Editorial Paper Desk.
pub const WORKSPACE_BAR_HEIGHT_PX: f32 = 56.0;

#[derive(Clone, PartialEq, Eq)]
struct WorkspaceBarSnapshot {
    logged_in: bool,
    mobile_layout: bool,
    theme: String,
    primary_color: String,
    oled_dark: bool,
    lang: Lang,
    me_name: String,
    me_avatar: String,
    account: String,
    active_profile_id: String,
    profiles_sig: Vec<(String, String, Option<String>, bool)>,
    connection_state: ConnectionState,
    work_nav: WorkNavView,
    rail_tab: usize,
    open_tasks: usize,
    overdue_tasks: usize,
    split_open: bool,
    app_lock_enabled: bool,
    has_blocking_overlay: bool,
}

impl WorkspaceBarSnapshot {
    fn from_store(s: &AppStore) -> Self {
        let now_ms = work_actions::now_ms();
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
            me_avatar: s.me.avatar.clone(),
            account: s.account.clone(),
            active_profile_id: s.active_profile_id.clone(),
            profiles_sig,
            connection_state: s.connection_state.clone(),
            work_nav: s.work_nav.clone(),
            rail_tab: s.rail_tab,
            open_tasks: s.open_task_count(),
            overdue_tasks: s.overdue_task_count(now_ms),
            split_open: s.split_thread_id.is_some(),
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
    account_menu_open: bool,
    account_menu_closed_at: Option<Instant>,
    last_snapshot: WorkspaceBarSnapshot,
    _sub: Subscription,
}

impl WorkspaceBarView {
    pub fn new(store: Entity<AppStore>, cx: &mut Context<Self>) -> Self {
        let initial_snapshot = WorkspaceBarSnapshot::from_store(store.read(cx));
        let sub = cx.observe(&store, |this, store, cx| {
            let next = WorkspaceBarSnapshot::from_store(store.read(cx));
            if next.has_blocking_overlay && this.account_menu_open {
                this.account_menu_open = false;
            }
            if next != this.last_snapshot {
                this.last_snapshot = next;
                cx.notify();
            }
        });
        Self {
            store,
            account_menu_open: false,
            account_menu_closed_at: None,
            last_snapshot: initial_snapshot,
            _sub: sub,
        }
    }

    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.account_menu_open {
            self.account_menu_open = false;
            self.account_menu_closed_at = Some(Instant::now());
            cx.notify();
            return true;
        }
        false
    }

    fn toggle_account_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(closed_at) = self.account_menu_closed_at {
            if closed_at.elapsed() < Duration::from_millis(160) {
                return;
            }
        }
        let next = !self.account_menu_open;
        self.account_menu_open = next;
        if next {
            profile_actions::refresh_profiles_async(self.store.clone(), cx);
        }
        cx.notify();
    }

    fn close_account_menu(&mut self, cx: &mut Context<Self>) {
        if self.account_menu_open {
            self.account_menu_open = false;
            self.account_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn render_account_popover(
        &self,
        pal: Palette,
        lang: Lang,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (profiles, active_id, running_ids, app_lock_enabled) = {
            let s = self.store.read(cx);
            (
                s.profiles.clone(),
                s.active_profile_id.clone(),
                s.running_profile_ids.clone(),
                s.app_lock.enabled,
            )
        };
        let vw = logical(window.viewport_size().width).max(320.0);
        let vh = logical(window.viewport_size().height).max(320.0);
        let pop_w = 264.0_f32;
        let pop_x = (vw - pop_w - 20.0).max(12.0);
        let pop_y = WORKSPACE_BAR_HEIGHT_PX + 6.0;

        let mut panel = div()
            .id("topbar-account-popover")
            .occlude()
            .w(px(pop_w))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow(vec![BoxShadow {
                color: hexa(0x000000, if pal.is_dark { 0.48 } else { 0.14 }),
                offset: point(px(0.0), px(12.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        // 1. Multi-account header & profile list
        let count_label = if lang.is_en() {
            format!("Work accounts ({}/3)", profiles.len().max(1))
        } else {
            format!("Tài khoản làm việc ({}/3)", profiles.len().max(1))
        };
        panel = panel.child(
            div()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(4.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.muted)
                .child(count_label),
        );

        for prof in &profiles {
            let is_cur = prof.id == active_id;
            let is_running = running_ids.contains(&prof.id);
            let display_name = prof
                .last_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(prof.label.as_str())
                .to_string();
            let pid = prof.id.clone();
            let st_launch = self.store.clone();
            panel = panel.child(
                div()
                    .id(SharedString::from(format!("topbar-prof-{}", prof.id)))
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(9.0))
                    .bg(if is_cur {
                        pal.accent_soft
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(if is_cur { pal.accent_soft } else { pal.hover_subtle }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_account_menu(cx);
                        if !is_cur {
                            profile_actions::launch_or_focus_profile_async(
                                st_launch.clone(),
                                pid.clone(),
                                cx,
                            );
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.0))
                            .font_weight(if is_cur {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_cur { pal.accent_fg } else { pal.text })
                            .truncate()
                            .child(display_name),
                    )
                    .when(is_cur || is_running, |d| {
                        d.child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_cur { pal.accent_fg } else { pal.muted })
                                .child(if is_cur {
                                    t(lang, "Đang mở", "Active")
                                } else {
                                    t(lang, "Đang chạy", "Running")
                                }),
                        )
                    }),
            );
        }

        // Helper for clean 14px menu actions
        let menu_item = |id: &'static str,
                         ic: IconKind,
                         label: &'static str,
                         on_act: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static>| {
            div()
                .id(id)
                .w_full()
                .px(px(10.0))
                .py(px(8.5))
                .rounded(px(9.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .cursor_pointer()
                .hover(move |s| s.bg(pal.hover_subtle))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_account_menu(cx);
                    on_act(this, window, cx);
                }))
                .child(icon(ic, 16.0, pal.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .truncate()
                        .child(label),
                )
        };

        panel = panel
            .child(div().w_full().h(px(1.0)).my(px(4.0)).bg(pal.border))
            .child(menu_item(
                "topbar-act-profiles",
                IconKind::Users,
                t(lang, "Quản lý đa tài khoản", "Manage accounts"),
                Box::new(|this, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.close_popovers();
                        s.settings_target_tab = Some(6);
                        s.settings_open = true;
                        cx.notify();
                    });
                    profile_actions::refresh_profiles_async(this.store.clone(), cx);
                }),
            ))
            .child(menu_item(
                "topbar-act-cloud",
                IconKind::Cloud,
                t(lang, "Cloud của tôi", "My Cloud"),
                Box::new(|this, _, cx| {
                    let cid = chat_actions::resolve_cloud_id(this.store.read(cx));
                    if let Some(cid) = cid {
                        this.store.update(cx, |s, cx| {
                            s.work_nav = WorkNavView::AllChats;
                            s.rail_tab = 0;
                            s.chat_menu = false;
                            cx.notify();
                        });
                        chat_actions::select_thread(this.store.clone(), cid, cx);
                    } else {
                        this.store.update(cx, |s, cx| {
                            let l = s.lang();
                            s.show_toast(
                                t(l, "Chưa tìm thấy hội thoại Cloud", "My Cloud chat not found"),
                                true,
                                cx,
                            );
                        });
                    }
                }),
            ))
            .child(menu_item(
                "topbar-act-backup",
                IconKind::Shield,
                t(lang, "Sao lưu mã hóa", "Encrypted backup"),
                Box::new(|this, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.close_popovers();
                        s.backup_error = None;
                        s.backup_result = None;
                        s.backup_restore_report = None;
                        s.backup_modal_open = true;
                        cx.notify();
                    });
                }),
            ))
            .when(app_lock_enabled, |d| {
                d.child(menu_item(
                    "topbar-act-lock",
                    IconKind::Lock,
                    t(lang, "Khóa ứng dụng", "Lock app"),
                    Box::new(|this, _, cx| {
                        this.store.update(cx, |s, cx| {
                            if s.app_lock.enabled {
                                s.app_lock.shortcut();
                                if s.app_lock.locked() {
                                    s.emit_incoming_call_window(cx);
                                }
                                cx.notify();
                            }
                        });
                    }),
                ))
            })
            .child(div().w_full().h(px(1.0)).my(px(4.0)).bg(pal.border))
            .child(menu_item(
                "topbar-act-theme",
                if pal.is_dark {
                    IconKind::Sun
                } else {
                    IconKind::Moon
                },
                if pal.is_dark {
                    t(lang, "Chuyển sang giao diện Sáng", "Switch to Light mode")
                } else {
                    t(lang, "Chuyển sang giao diện Tối", "Switch to Dark mode")
                },
                Box::new(|this, window, cx| {
                    let dark_now = palette(&this.store.read(cx).shell_settings.theme).is_dark;
                    settings::apply_shell_patch(
                        &this.store,
                        json!({ "theme": if dark_now { "light" } else { "dark" } }),
                        Some(window),
                        cx,
                    );
                }),
            ))
            .child(menu_item(
                "topbar-act-profile",
                IconKind::Edit,
                t(lang, "Hồ sơ cá nhân", "My profile"),
                Box::new(|this, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.close_popovers();
                        s.profile_modal_open = true;
                        cx.notify();
                    });
                }),
            ))
            .child(menu_item(
                "topbar-act-settings",
                IconKind::Settings,
                t(lang, "Thiết lập", "Settings"),
                Box::new(|this, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.close_popovers();
                        s.settings_target_tab = None;
                        s.settings_open = true;
                        cx.notify();
                    });
                }),
            ));

        let scrim = anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id("topbar-account-scrim")
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_account_menu(cx);
                })),
        );

        deferred(
            div()
                .child(scrim)
                .child(anchored().position(point(px(pop_x), px(pop_y))).child(panel)),
        )
        .with_priority(3)
        .into_any_element()
    }
}

impl Render for WorkspaceBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = &self.last_snapshot;
        if !snap.logged_in || snap.mobile_layout {
            return div().into_any_element();
        }

        let pal: Palette = palette(&snap.theme);
        let lang = snap.lang;
        let vw = logical(window.viewport_size().width);
        let show_labels = vw >= 980.0;

        let is_tasks = matches!(snap.work_nav, WorkNavView::TasksHub);
        let is_contacts = matches!(snap.work_nav, WorkNavView::Contacts) || snap.rail_tab == 1;
        let is_inbox = !is_tasks && !is_contacts;

        let display_name = if !snap.me_name.trim().is_empty() {
            snap.me_name.trim().to_string()
        } else if !snap.account.trim().is_empty() {
            snap.account.trim().to_string()
        } else {
            t(lang, "Tài khoản", "Account").to_string()
        };

        let conn_dot = match snap.connection_state {
            ConnectionState::Connected => pal.online_dot,
            ConnectionState::Connecting => pal.amber,
            ConnectionState::Disconnected { .. } => pal.danger,
        };

        let nav_tab = |id: &'static str,
                       label: &'static str,
                       active: bool,
                       badge: Option<(String, bool)>,
                       on_click: Box<dyn Fn(&mut App) + 'static>| {
            div()
                .id(id)
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(10.0))
                .bg(if active {
                    pal.accent_soft
                } else {
                    gpui::transparent_black()
                })
                .flex()
                .items_center()
                .gap(px(7.0))
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s.bg(pal.accent_soft)
                    } else {
                        s.bg(pal.hover_subtle)
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    on_click(cx);
                })
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { pal.accent_fg } else { pal.muted })
                        .child(label),
                )
                .when_some(badge, |d, (txt, is_urgent)| {
                    d.child(
                        div()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded(px(6.0))
                            .bg(if is_urgent {
                                pal.danger_soft
                            } else {
                                pal.amber_soft
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_urgent { pal.danger } else { pal.amber })
                            .child(txt),
                    )
                })
        };

        let st_inbox = self.store.clone();
        let st_tasks = self.store.clone();
        let st_contacts = self.store.clone();
        let st_cmd = self.store.clone();
        let st_split = self.store.clone();

        let tasks_badge = if snap.open_tasks > 0 {
            Some((
                if snap.open_tasks > 99 {
                    "99+".to_string()
                } else {
                    snap.open_tasks.to_string()
                },
                snap.overdue_tasks > 0,
            ))
        } else {
            None
        };

        let cmd_shortcut = if cfg!(target_os = "macos") {
            "Cmd K"
        } else {
            "Ctrl K"
        };

        let left_pad = if cfg!(target_os = "macos") { 86.0 } else { 20.0 };

        let bar = div()
            .id("zelo-editorial-topbar")
            .w_full()
            .h(px(WORKSPACE_BAR_HEIGHT_PX))
            .flex_shrink_0()
            .pl(px(left_pad))
            .pr(px(20.0))
            .bg(pal.bg2)
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            // Left: Zelo wordmark + ONLY 3 clean spacious tabs
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(20.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(16.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .child("Zelo"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(nav_tab(
                                "topbar-tab-inbox",
                                t(lang, "Hộp thư", "Inbox"),
                                is_inbox,
                                None,
                                Box::new(move |cx| {
                                    let cur_nav = st_inbox.read(cx).work_nav.clone();
                                    let target = match cur_nav {
                                        WorkNavView::TasksHub | WorkNavView::Contacts => {
                                            WorkNavView::AllChats
                                        }
                                        other => other,
                                    };
                                    work_actions::set_work_nav(st_inbox.clone(), target, cx);
                                }),
                            ))
                            .child(nav_tab(
                                "topbar-tab-tasks",
                                t(lang, "Đầu việc", "Tasks"),
                                is_tasks,
                                tasks_badge,
                                Box::new(move |cx| {
                                    work_actions::set_work_nav(
                                        st_tasks.clone(),
                                        WorkNavView::TasksHub,
                                        cx,
                                    );
                                }),
                            ))
                            .child(nav_tab(
                                "topbar-tab-contacts",
                                t(lang, "Danh bạ", "Contacts"),
                                is_contacts,
                                None,
                                Box::new(move |cx| {
                                    work_actions::set_work_nav(
                                        st_contacts.clone(),
                                        WorkNavView::Contacts,
                                        cx,
                                    );
                                    social_actions::load_contacts_now(st_contacts.clone(), cx);
                                    social_actions::load_friend_requests_now(
                                        st_contacts.clone(),
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            // Center: ONE calm Command/Search pill
            .child(
                div()
                    .id("topbar-cmd-pill")
                    .flex_1()
                    .max_w(px(360.0))
                    .min_w(px(180.0))
                    .h(px(36.0))
                    .px(px(14.0))
                    .rounded(px(11.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface3))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        st_cmd.update(cx, |s, cx| {
                            s.close_popovers();
                            s.command_palette_open = true;
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .min_w_0()
                            .child(icon(IconKind::Search, 15.5, pal.muted))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(pal.muted)
                                    .truncate()
                                    .child(t(
                                        lang,
                                        "Tìm hội thoại hoặc lệnh...",
                                        "Search chats or commands...",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.border)
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.muted)
                            .child(cmd_shortcut),
                    ),
            )
            // Right: ONLY 2 calm controls (Split-View + Account Avatar Menu)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("topbar-split-btn")
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(10.0))
                            .bg(if snap.split_open {
                                pal.accent_soft
                            } else {
                                pal.surface
                            })
                            .border_1()
                            .border_color(if snap.split_open {
                                pal.accent_border
                            } else {
                                pal.border
                            })
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .cursor_pointer()
                            .hover(move |s| {
                                s.bg(if snap.split_open {
                                    pal.accent_soft
                                } else {
                                    pal.hover_subtle
                                })
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let next_tid = {
                                    let s = st_split.read(cx);
                                    if s.split_thread_id.is_some() {
                                        None
                                    } else {
                                        let ids =
                                            crate::ui::sidebar::visible_thread_ids_in_order(s);
                                        ids.into_iter()
                                            .find(|id| Some(id.as_str()) != s.active.as_deref())
                                            .or_else(|| s.active.clone())
                                    }
                                };
                                match next_tid {
                                    Some(tid) => {
                                        if matches!(
                                            st_split.read(cx).work_nav,
                                            WorkNavView::TasksHub | WorkNavView::Contacts
                                        ) {
                                            work_actions::set_work_nav(
                                                st_split.clone(),
                                                WorkNavView::AllChats,
                                                cx,
                                            );
                                        }
                                        work_actions::open_split_thread(st_split.clone(), tid, cx);
                                    }
                                    None => {
                                        work_actions::close_split_thread(st_split.clone(), cx);
                                    }
                                }
                            })
                            .child(icon(
                                IconKind::SplitPane,
                                16.0,
                                if snap.split_open {
                                    pal.accent_fg
                                } else {
                                    pal.text2
                                },
                            ))
                            .when(show_labels, |d| {
                                d.child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if snap.split_open {
                                            pal.accent_fg
                                        } else {
                                            pal.text2
                                        })
                                        .child(t(lang, "Chia đôi", "Split")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("topbar-account-btn")
                            .h(px(36.0))
                            .pl(px(6.0))
                            .pr(px(12.0))
                            .rounded(px(10.0))
                            .bg(if self.account_menu_open {
                                pal.surface2
                            } else {
                                pal.surface
                            })
                            .border_1()
                            .border_color(if self.account_menu_open {
                                pal.accent_border
                            } else {
                                pal.border
                            })
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_subtle))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_account_menu(cx);
                            }))
                            .child(
                                div().relative().child(avatar_squircle(
                                    &self.store,
                                    &snap.me_avatar,
                                    &display_name,
                                    24.0,
                                    7.0,
                                    false,
                                    pal,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-1.0))
                                        .right(px(-1.0))
                                        .size(px(8.0))
                                        .rounded_full()
                                        .bg(conn_dot)
                                        .border_1()
                                        .border_color(pal.surface),
                                ),
                            )
                            .when(show_labels, |d| {
                                d.child(
                                    div()
                                        .max_w(px(120.0))
                                        .truncate()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text)
                                        .child(display_name.clone()),
                                )
                            })
                            .child(icon(IconKind::ChevronDown, 14.0, pal.muted)),
                    ),
            );

        if self.account_menu_open {
            div()
                .w_full()
                .child(bar)
                .child(self.render_account_popover(pal, lang, window, cx))
                .into_any_element()
        } else {
            bar.into_any_element()
        }
    }
}
