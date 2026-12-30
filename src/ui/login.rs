//! Màn hình đăng nhập QR Zelo Power Pro thuần GPUI.
//!
//! - Bố cục 2 cột cân đối (`680px`) khi cửa sổ >= `740px`, tự động xếp dọc gọn trên khung hẹp.
//! - Thương hiệu Zelo (`media_cache::zelo_logo()`), nút đổi giao diện Sáng/Tối và ngôn ngữ VI/EN.
//! - Khung QR nền trắng độ tương phản cao (`216x216`) đảm bảo quét nhanh ở Dark / OLED / Light.
//! - Hỗ trợ xem trước tài khoản khi đã quét trên điện thoại, phím tắt làm mới (`R`), và chuyển đổi đa hồ sơ.

use std::sync::Arc;

use gpui::prelude::*;
use crate::ui::zoom::{logical, px};
use gpui::{
    AnyElement, App, AsyncApp, Entity, FontWeight, ImageSource, ObjectFit, RenderImage, Window,
    div, img,
};
use serde_json::json;

use crate::app::{AppEvent, AppStore, media_cache, profile_actions, social_actions};
use crate::i18n::{Lang, t};
use crate::system::SystemManager;
use crate::ui::common::{action_btn, render_avatar};
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{Palette, palette};

fn decode_qr_image(
    store: &Entity<AppStore>,
    raw: &str,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let src = if trimmed.starts_with("data:image/") {
        trimmed.to_string()
    } else {
        format!("data:image/png;base64,{trimmed}")
    };
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    if let Some(hit) = media_cache::request_image(src, 0, 0, move |key| {
        let _ = tx.send(key);
    }) {
        return Some(hit);
    }
    let weak = store.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok(key) = rx.await {
            let _ = weak.update(cx, |s, cx| {
                s.media_cache_rev = s.media_cache_rev.wrapping_add(1);
                cx.emit(AppEvent::MediaCacheUpdated(key));
                cx.notify();
            });
        }
    })
    .detach();
    None
}

fn capability_row(kind: IconKind, text: &'static str, pal: Palette) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .mt(px(1.0))
                .size(px(26.0))
                .rounded(px(7.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(kind, 13.5, pal.accent_fg)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(pal.text2)
                .child(text),
        )
        .into_any_element()
}

/// Dựng toàn bộ màn hình đăng nhập QR Zelo Power Pro.
pub fn render_login(store: &Entity<AppStore>, window: &mut Window, cx: &mut App) -> AnyElement {
    let (
        lang,
        theme_name,
        qr_raw,
        qr_busy,
        qr_name,
        qr_avatar,
        qr_msg,
        qr_err,
        profiles,
        running_ids,
        active_profile_id,
    ) = {
        let s = store.read(cx);
        (
            s.lang(),
            s.shell_settings.theme.clone(),
            s.qr_image.clone(),
            s.qr_busy,
            s.qr_name.clone(),
            s.qr_avatar.clone(),
            s.qr_msg.clone(),
            s.qr_err,
            s.profiles.clone(),
            s.running_profile_ids.clone(),
            s.active_profile_id.clone(),
        )
    };
    let pal = palette(&theme_name);
    let vw = logical(window.viewport_size().width);
    let is_wide = vw >= 740.0;

    let has_qr = qr_raw.is_some();
    let qr_render_img = qr_raw
        .as_deref()
        .and_then(|raw| decode_qr_image(store, raw, cx));
    let logo_img = media_cache::zelo_logo();

    // Header strip: Logo Zelo (32px) + Zelo + badge hồ sơ (nếu không phải mặc định) | Theme + VI/EN.
    let logo_el: AnyElement = if let Some(logo) = logo_img {
        div()
            .size(px(32.0))
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(pal.surface2)
            .border_1()
            .border_color(pal.border)
            .flex_shrink_0()
            .child(
                img(ImageSource::Render(logo))
                    .size(px(32.0))
                    .rounded(px(8.0))
                    .object_fit(ObjectFit::Cover),
            )
            .into_any_element()
    } else {
        div()
            .size(px(32.0))
            .rounded(px(8.0))
            .bg(pal.accent)
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .child(icon(IconKind::Chat, 17.0, pal.accent_ink))
            .into_any_element()
    };

    let active_profile_label = profiles
        .iter()
        .find(|p| p.id == active_profile_id)
        .map(|p| p.label.clone())
        .unwrap_or_else(zalo_app::profile::active_profile_label);

    let profile_badge: Option<AnyElement> = (!zalo_app::profile::is_default_profile()).then(|| {
        div()
            .px(px(8.0))
            .py(px(2.5))
            .rounded(px(6.0))
            .bg(pal.accent_soft)
            .border_1()
            .border_color(pal.accent_border)
            .flex()
            .items_center()
            .gap(px(4.5))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.accent)
            .child(icon(IconKind::Users, 11.5, pal.accent))
            .child(active_profile_label)
            .into_any_element()
    });

    let next_lang = if lang == Lang::Vi { "en" } else { "vi" };
    let lang_btn_label = if lang == Lang::Vi { "EN" } else { "VI" };
    let st_lang = store.clone();
    let lang_toggle = div()
        .id("login-lang-toggle")
        .h(px(28.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .bg(pal.surface2)
        .border_1()
        .border_color(pal.border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text2)
        .cursor_pointer()
        .hover(move |s| s.bg(pal.surface3).text_color(pal.text))
        .on_click(move |_, _, cx| {
            let next = SystemManager::update_shell_settings(json!({ "lang": next_lang }));
            st_lang.update(cx, |s, cx| {
                s.shell_settings = next;
                cx.notify();
            });
        })
        .child(lang_btn_label);

    let next_theme = if pal.is_dark { "light" } else { "dark" };
    let theme_icon = if pal.is_dark {
        IconKind::Sun
    } else {
        IconKind::Moon
    };
    let st_theme = store.clone();
    let theme_toggle = div()
        .id("login-theme-toggle")
        .size(px(28.0))
        .rounded(px(7.0))
        .bg(pal.surface2)
        .border_1()
        .border_color(pal.border)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(pal.surface3))
        .on_click(move |_, _, cx| {
            let next = SystemManager::update_shell_settings(json!({ "theme": next_theme }));
            st_theme.update(cx, |s, cx| {
                s.shell_settings = next;
                cx.notify();
            });
        })
        .child(icon(theme_icon, 14.0, pal.text2));

    let header_strip = div()
        .w_full()
        .px(px(20.0))
        .py(px(13.0))
        .border_b_1()
        .border_color(pal.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(logo_el)
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(pal.text)
                        .child("Zelo"),
                )
                .when_some(profile_badge, |d, badge| d.child(badge)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(theme_toggle)
                .child(lang_toggle),
        );

    // Chuyển đổi đa hồ sơ.
    let other_profiles: Vec<zalo_app::profile::ProfileMeta> = profiles
        .iter()
        .filter(|p| p.id != active_profile_id)
        .cloned()
        .collect();
    let total_profiles = profiles.len().max(1);
    let can_add_profile = total_profiles < zalo_app::profile::MAX_PROFILES;

    let build_profiles_row = |centered: bool| -> AnyElement {
        let mut row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .when(centered, |d| d.justify_center())
            .gap(px(6.0));
        for (idx, p) in other_profiles.iter().enumerate() {
            let is_running = running_ids.contains(&p.id);
            let st_switch = store.clone();
            let pid = p.id.clone();
            row = row.child(
                div()
                    .id(("login-switch-profile", idx))
                    .px(px(9.0))
                    .py(px(4.5))
                    .rounded(px(7.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface3).text_color(pal.text))
                    .on_click(move |_, _, cx| {
                        profile_actions::launch_or_focus_profile_async(
                            st_switch.clone(),
                            pid.clone(),
                            cx,
                        );
                    })
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(if is_running { pal.green } else { pal.faint }),
                    )
                    .child(p.label.clone()),
            );
        }
        if can_add_profile {
            let st_add = store.clone();
            row = row.child(
                div()
                    .id("login-add-profile")
                    .px(px(9.0))
                    .py(px(4.5))
                    .rounded(px(7.0))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface2))
                    .on_click(move |_, _, cx| {
                        profile_actions::create_and_launch_profile_async(st_add.clone(), None, cx);
                    })
                    .child(icon(IconKind::UserPlus, 12.0, pal.accent))
                    .child(t(lang, "Mở thêm tài khoản", "Open another account")),
            );
        }
        row.into_any_element()
    };

    // Cột trái: tiêu đề hiển thị + mô tả ngắn + 3 năng lực cốt lõi + chuyển đổi hồ sơ.
    let left_panel = div()
        .when(is_wide, |d| {
            d.flex_1()
                .min_w(px(0.0))
                .p(px(24.0))
                .border_r_1()
                .border_color(pal.border)
        })
        .when(!is_wide, |d| d.w_full().px(px(20.0)).pt(px(18.0)).pb(px(10.0)))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(18.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(22.0))
                                .line_height(px(28.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(pal.text)
                                .child(t(lang, "Đăng nhập Zelo", "Sign in to Zelo")),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(pal.muted)
                                .child(t(
                                    lang,
                                    "Mở Zalo trên điện thoại, chọn biểu tượng quét mã QR và hướng camera vào mã bên cạnh.",
                                    "Open Zalo on your phone, tap the QR scanner icon, and scan the code to sign in.",
                                )),
                        ),
                )
                .when(is_wide, |d| {
                    d.child(
                        div()
                            .w_full()
                            .pt(px(4.0))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(capability_row(
                                IconKind::Lock,
                                t(
                                    lang,
                                    "Mã hoá cục bộ SQLCipher AES-256 & sao lưu .zelo-backup",
                                    "Local SQLCipher AES-256 encryption & .zelo-backup archive",
                                ),
                                pal,
                            ))
                            .child(capability_row(
                                IconKind::Users,
                                t(
                                    lang,
                                    "Đa hồ sơ cô lập tới 3 tài khoản song song",
                                    "Up to 3 isolated multi-profile accounts side by side",
                                ),
                                pal,
                            ))
                            .child(capability_row(
                                IconKind::Search,
                                t(
                                    lang,
                                    "Phím tắt Power Pro (Cmd/Ctrl+K, /snippet, OCR cục bộ)",
                                    "Power Pro shortcuts (Cmd/Ctrl+K, /snippet, local OCR)",
                                ),
                                pal,
                            )),
                    )
                }),
        )
        .when(is_wide && (!other_profiles.is_empty() || can_add_profile), |d| {
            d.child(
                div()
                    .w_full()
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.muted)
                            .child(t(lang, "Hồ sơ trên máy này", "Profiles on this device")),
                    )
                    .child(build_profiles_row(false)),
            )
        });

    // Khung hiển thị mã QR nền trắng tương phản cao (216x216, quiet zone 12px) hoặc trạng thái chờ.
    let qr_inner: AnyElement = if let Some(qr_img) = qr_render_img {
        let mut qr_stack = div()
            .relative()
            .size(px(216.0))
            .rounded(px(12.0))
            .bg(pal.badge_fg)
            .border_1()
            .border_color(pal.border_strong)
            .flex()
            .items_center()
            .justify_center()
            .p(px(12.0))
            .child(
                img(ImageSource::Render(qr_img))
                    .size(px(192.0))
                    .object_fit(ObjectFit::Contain),
            );

        if !qr_avatar.is_empty() || !qr_name.is_empty() {
            let display_name = if qr_name.is_empty() {
                t(lang, "Đã quét mã QR", "QR scanned").to_string()
            } else {
                qr_name.clone()
            };
            qr_stack = qr_stack.child(
                div()
                    .absolute()
                    .bottom(px(8.0))
                    .left(px(8.0))
                    .right(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(10.0))
                    .bg(pal.glass)
                    .border_1()
                    .border_color(pal.border_strong)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(render_avatar(
                        store,
                        &qr_avatar,
                        &display_name,
                        28.0,
                        false,
                        pal,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .truncate()
                                    .child(display_name),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(pal.green)
                                    .child(t(
                                        lang,
                                        "Xác nhận trên điện thoại",
                                        "Confirm on your phone",
                                    )),
                            ),
                    )
                    .child(icon(IconKind::Check, 14.0, pal.green)),
            );
        }

        qr_stack.into_any_element()
    } else {
        let placeholder_text = if qr_busy {
            t(lang, "Đang tạo mã QR…", "Generating QR code…")
        } else {
            t(lang, "Mã QR sẽ hiện ở đây", "QR code will appear here")
        };
        div()
            .size(px(216.0))
            .rounded(px(12.0))
            .bg(pal.surface2)
            .border_1()
            .border_color(pal.border_strong)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .px(px(16.0))
            .child(
                div()
                    .size(px(40.0))
                    .rounded(px(10.0))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        if qr_busy {
                            IconKind::Sync
                        } else {
                            IconKind::Refresh
                        },
                        18.0,
                        pal.accent,
                    )),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(pal.muted)
                    .text_center()
                    .child(placeholder_text),
            )
            .into_any_element()
    };

    // Dòng trạng thái / lỗi.
    let status_text = if qr_msg.trim().is_empty() {
        if has_qr {
            t(
                lang,
                "Quét mã bằng Zalo trên điện thoại",
                "Scan with Zalo on your phone",
            )
            .to_string()
        } else {
            t(
                lang,
                "Bấm \"Lấy mã QR\" để bắt đầu đăng nhập",
                "Click \"Get QR code\" to sign in",
            )
            .to_string()
        }
    } else {
        qr_msg
    };

    let status_el = div()
        .w_full()
        .px(px(11.0))
        .py(px(7.5))
        .rounded(px(9.0))
        .bg(if qr_err {
            pal.danger_soft
        } else {
            pal.surface2
        })
        .border_1()
        .border_color(if qr_err {
            pal.danger_border
        } else {
            pal.border
        })
        .text_size(px(12.0))
        .text_color(if qr_err { pal.danger } else { pal.text2 })
        .text_center()
        .child(status_text);

    // Hàng nút hành động: Huỷ + Lấy mã mới (R).
    let mut actions = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .w_full();

    if has_qr {
        let st_cancel = store.clone();
        let cancel_btn = if qr_busy {
            div()
                .px(px(12.0))
                .py(px(7.5))
                .rounded(px(8.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .text_size(px(12.5))
                .text_color(pal.faint)
                .opacity(0.6)
                .child(t(lang, "Huỷ", "Cancel"))
                .into_any_element()
        } else {
            action_btn(
                "login-cancel-qr",
                t(lang, "Huỷ", "Cancel"),
                false,
                false,
                pal,
                move |_, cx| {
                    social_actions::cancel_qr(st_cancel.clone(), cx);
                },
            )
        };
        actions = actions.child(cancel_btn);
    }

    let refresh_label = if qr_busy {
        t(lang, "Đang tạo mã…", "Generating…")
    } else if has_qr {
        t(lang, "Lấy mã mới (R)", "New QR (R)")
    } else {
        t(lang, "Lấy mã QR (R)", "Get QR (R)")
    };
    let st_start = store.clone();
    let refresh_btn = if qr_busy {
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .px(px(14.0))
            .py(px(7.5))
            .rounded(px(8.0))
            .bg(pal.accent)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.accent_ink)
            .opacity(0.7)
            .child(icon(IconKind::Sync, 13.5, pal.accent_ink))
            .child(refresh_label)
            .into_any_element()
    } else {
        action_btn(
            "login-refresh-qr",
            refresh_label,
            true,
            false,
            pal,
            move |_, cx| {
                social_actions::start_qr(st_start.clone(), cx);
            },
        )
    };
    actions = actions.child(refresh_btn);

    let right_panel = div()
        .when(is_wide, |d| d.w(px(278.0)).flex_shrink_0().p(px(24.0)))
        .when(!is_wide, |d| d.w_full().px(px(20.0)).py(px(16.0)))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .child(qr_inner)
        .child(status_el)
        .child(actions)
        .when(!is_wide && (!other_profiles.is_empty() || can_add_profile), |d| {
            d.child(
                div()
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.border)
                    .child(build_profiles_row(true)),
            )
        });

    let body = if is_wide {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .child(left_panel)
            .child(right_panel)
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(left_panel)
            .child(right_panel)
    };

    let attribution_footer = div()
        .w_full()
        .px(px(20.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(pal.border)
        .bg(pal.bg2)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(pal.faint)
                .child(t(
                    lang,
                    "Zelo · Dựa trên mã nguồn mở Zalux (GPL-3.0)",
                    "Zelo · Based on open-source Zalux (GPL-3.0)",
                )),
        )
        .when(is_wide, |d| {
            d.child(
                div()
                    .text_size(px(11.0))
                    .text_color(pal.faint)
                    .child(t(
                        lang,
                        "Khuyên dùng tài khoản phụ",
                        "Secondary account recommended",
                    )),
            )
        });

    let card = div()
        .my_auto()
        .flex_shrink_0()
        .when(is_wide, |d| d.w(px(680.0)))
        .when(!is_wide, |d| d.w_full().max_w(px(380.0)))
        .rounded(px(16.0))
        .overflow_hidden()
        .bg(pal.surface)
        .border_1()
        .border_color(pal.border_strong)
        .flex()
        .flex_col()
        .child(header_strip)
        .child(body)
        .child(attribution_footer);

    div()
        .id("login-screen")
        .size_full()
        .overflow_y_scroll()
        .bg(pal.bg)
        .flex()
        .flex_col()
        .items_center()
        .p(px(20.0))
        .child(card)
        .into_any_element()
}
