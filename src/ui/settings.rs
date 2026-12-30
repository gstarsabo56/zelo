//! Hộp thoại Thiết lập Zalux trên GPUI (7 tab responsive:
//! Chung · Chụp & OCR · Phím tắt · Riêng tư · Âm thanh · Phản hồi · Hệ thống) + modal Đồng bộ lịch sử.

mod audio_call;
mod capture_ocr;
mod font_picker;
mod hotkeys;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::ui::stepped_slider::{Scale, SteppedSlider};
use crate::ui::zoom::{self, logical, px};
use gpui::{
    AnyElement, App, AsyncApp, Bounds, Context, ElementId, Entity, FocusHandle, FontWeight, ImageSource,
    MouseButton, ObjectFit, Pixels, Render, ScrollHandle, SharedString, StyledText, Subscription, Window,
    canvas, div, img, linear_color_stop, linear_gradient, relative,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use serde_json::json;

use crate::app::{
    AppStore, call_actions, media_cache, open_external, profile_actions, social_actions,
    updater_actions,
};
use crate::i18n::{Lang, t};
use crate::system::updater::{self, UpdatePhase, UpdateState};
use crate::system::{SystemManager, sound, window_state};
use crate::ui::common::{action_btn, modal_backdrop, modal_header, pill_badge, vertical_scrollbar};
use crate::ui::icons::{IconKind, icon};
use hotkeys::HotkeyAction;
use crate::ui::theme::{Palette, hex, hexa, palette, sync_gpui_component_theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsTab {
    General,
    Privacy,
    Sound,
    QuickReply,
    System,
    CaptureOcr,
    Hotkeys,
}

impl SettingsTab {
    /// Index cố định tương thích ngược: `4` luôn là `System` (rail/mobile dock
    /// mở thẳng index 4 khi có bản cập nhật). Hai tab mới chiếm 5 và 6.
    fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Privacy,
            2 => Self::Sound,
            3 => Self::QuickReply,
            4 => Self::System,
            5 => Self::CaptureOcr,
            6 => Self::Hotkeys,
            _ => Self::General,
        }
    }

    fn all() -> [Self; 7] {
        [
            Self::General,
            Self::Privacy,
            Self::CaptureOcr,
            Self::QuickReply,
            Self::Sound,
            Self::Hotkeys,
            Self::System,
        ]
    }

    fn id(self) -> &'static str {
        match self {
            Self::General => "set-tab-general",
            Self::Privacy => "set-tab-privacy",
            Self::Sound => "set-tab-sound",
            Self::QuickReply => "set-tab-quickreply",
            Self::System => "set-tab-system",
            Self::CaptureOcr => "set-tab-capture-ocr",
            Self::Hotkeys => "set-tab-hotkeys",
        }
    }

    fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::General => t(lang, "Chung", "General"),
            Self::Privacy => t(lang, "Riêng tư", "Privacy"),
            Self::Sound => t(lang, "Âm thanh", "Audio"),
            Self::QuickReply => t(lang, "Phản hồi nhanh", "Quick Reply"),
            Self::System => t(lang, "Hệ thống", "System"),
            Self::CaptureOcr => t(lang, "Chụp & OCR", "Capture & OCR"),
            Self::Hotkeys => t(lang, "Phím tắt", "Shortcuts"),
        }
    }

    fn icon(self) -> IconKind {
        match self {
            Self::General => IconKind::Sliders,
            Self::CaptureOcr => IconKind::Screenshot,
            Self::Hotkeys => IconKind::Keyboard,
            Self::Privacy => IconKind::Shield,
            Self::Sound => IconKind::Volume,
            Self::QuickReply => IconKind::Chat,
            Self::System => IconKind::Settings,
        }
    }

    fn subtitle(self, lang: Lang) -> &'static str {
        match self {
            Self::General => t(
                lang,
                "Giao diện, soạn thảo, thông báo và lưu trữ",
                "Appearance, messaging, notifications and storage",
            ),
            Self::CaptureOcr => t(
                lang,
                "Chụp màn hình và nhận diện chữ cục bộ",
                "Screenshot and on-device text recognition",
            ),
            Self::Hotkeys => t(
                lang,
                "Tuỳ chỉnh tổ hợp phím toàn cục",
                "Customise global keyboard shortcuts",
            ),
            Self::Privacy => t(
                lang,
                "Khoá ứng dụng và quyền riêng tư",
                "App lock and privacy controls",
            ),
            Self::Sound => t(
                lang,
                "Thiết bị gọi, lọc ồn micro, webcam và nhạc chuông",
                "Call devices, mic noise suppression, webcam & ringtones",
            ),
            Self::QuickReply => t(
                lang,
                "Câu trả lời nhanh khi từ chối cuộc gọi",
                "Quick replies when declining calls",
            ),
            Self::System => t(
                lang,
                "Phiên bản, cập nhật và cài đặt hệ thống",
                "Version, updates and system settings",
            ),
        }
    }
    fn search_keywords(self) -> &'static [&'static str] {
        match self {
            Self::General => &[
                "chung",
                "general",
                "ngon ngu",
                "language",
                "tieng viet",
                "english",
                "giao dien",
                "appearance",
                "theme",
                "toi",
                "dark",
                "sang",
                "light",
                "oled",
                "hinh nen",
                "wallpaper",
                "phong chu",
                "font",
                "mau",
                "color",
                "primary",
                "accent",
                "thu phong",
                "zoom",
                "scale",
                "ty le",
                "sidebar",
                "an danh sach",
                "enter",
                "gui",
                "send",
                "thong bao",
                "notification",
                "tai xuong",
                "download",
                "dung luong",
                "storage",
                "dong bo",
                "sync",
                "sao luu",
                "backup",
                "da ho so",
                "tai khoan",
            ],
            Self::Privacy => &[
                "rieng tu",
                "privacy",
                "pin",
                "khoa",
                "lock",
                "app lock",
                "passcode",
                "bao mat",
                "security",
                "da xem",
                "seen",
                "da nhan",
                "delivered",
                "dang nhap",
                "typing",
                "an tro chuyen",
                "hidden",
                "tu khoa",
                "auto lock",
            ],
            Self::CaptureOcr => &[
                "chup",
                "capture",
                "screenshot",
                "anh man hinh",
                "ocr",
                "nhan dien",
                "van ban",
                "text",
                "scan",
                "quet",
                "chu thich",
                "annotate",
            ],
            Self::QuickReply => &[
                "phan hoi",
                "quick reply",
                "snippet",
                "tin nhan nhanh",
                "lenh tat",
                "slash",
                "tra loi nhanh",
                "tu choi cuoc goi",
                "decline",
                "template",
                "mau tin",
            ],
            Self::Sound => &[
                "am thanh",
                "sound",
                "audio",
                "mic",
                "micro",
                "microphone",
                "loa",
                "speaker",
                "camera",
                "webcam",
                "cuoc goi",
                "call",
                "loc on",
                "noise",
                "nhac chuong",
                "ringtone",
                "chuong",
                "volume",
            ],
            Self::Hotkeys => &[
                "phim tat",
                "hotkey",
                "hotkeys",
                "shortcut",
                "shortcuts",
                "keyboard",
                "ban phim",
                "to hop phim",
                "keybind",
            ],
            Self::System => &[
                "he thong",
                "system",
                "da ho so",
                "multi-profile",
                "profile",
                "profiles",
                "tai khoan",
                "account",
                "accounts",
                "sao luu",
                "backup",
                "khoi phuc",
                "restore",
                "cap nhat",
                "update",
                "phien ban",
                "version",
                "khoi dong",
                "autostart",
                "tray",
                "khay",
                "giay phep",
                "license",
            ],
        }
    }
}

/// Chuẩn hoá chuỗi tìm kiếm VI/EN về chữ thường không dấu để lọc tab thiết lập tức thì.
fn fold_vi_ascii(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let lower = ch.to_lowercase();
        for c in lower {
            let mapped = match c {
                'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ'
                | 'ắ' | 'ặ' | 'ẳ' | 'ẵ' => 'a',
                'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => 'e',
                'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
                'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ'
                | 'ớ' | 'ợ' | 'ở' | 'ỡ' => 'o',
                'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => 'u',
                'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
                'đ' => 'd',
                _ => c,
            };
            out.push(mapped);
        }
    }
    out
}

/// Khớp danh sách tab thiết lập theo từ khoá VI/EN (ưu tiên khớp tên tab/từ khoá chính xác).
fn match_settings_tabs_by_query(query: &str) -> Vec<SettingsTab> {
    let norm = fold_vi_ascii(query);
    let q = norm.trim();
    if q.is_empty() {
        return SettingsTab::all().to_vec();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(u8, usize, SettingsTab)> = Vec::new();
    for (order, tab) in SettingsTab::all().into_iter().enumerate() {
        let keywords = tab.search_keywords();
        let all_tokens_match = tokens
            .iter()
            .all(|tok| keywords.iter().any(|kw| kw.contains(tok)));
        if !all_tokens_match {
            continue;
        }
        let rank = if keywords.contains(&q) {
            0
        } else if keywords.iter().any(|kw| kw.starts_with(q)) {
            1
        } else if keywords.iter().any(|kw| kw.contains(q)) {
            2
        } else {
            3
        };
        scored.push((rank, order, tab));
    }
    scored.sort_by_key(|&(rank, order, _)| (rank, order));
    scored.into_iter().map(|(_, _, tab)| tab).collect()
}

pub(crate) fn apply_shell_patch(
    store: &Entity<AppStore>,
    patch: serde_json::Value,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let next = SystemManager::update_shell_settings(patch);
    let theme_now = next.theme.clone();
    crate::ui::theme::set_oled_dark(next.oled_dark);
    crate::ui::theme::set_ui_font_pref(&next.font_family);
    crate::ui::theme::set_primary_color(&next.primary_color);
    store.update(cx, |s, cx| {
        s.shell_settings = next;
        cx.notify();
    });
    sync_gpui_component_theme(&theme_now, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn grouped_toggle_row(
    id: &'static str,
    kind: IconKind,
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    with_top_divider: bool,
    pal: Palette,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let switch_id = format!("{id}-sw");
    let cb = std::rc::Rc::new(on_toggle);
    let cb_sw = cb.clone();
    let mut row = div()
        .id(id)
        .w_full()
        .px(px(14.0))
        .py(px(10.5))
        .when(with_top_divider, |d| {
            d.border_t_1().border_color(pal.border)
        })
        .flex()
        .items_center()
        .gap(px(11.0))
        .when(disabled, |d| d.opacity(0.55))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(pal.surface2))
        })
        .child(
            div()
                .w(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(kind, 15.5, pal.muted)),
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
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .whitespace_normal()
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(pal.muted)
                        .whitespace_normal()
                        .child(desc.into()),
                ),
        )
        .child(studio_switch(
            ElementId::Name(SharedString::from(switch_id)),
            checked,
            disabled,
            pal,
            move |next, window, cx| cb_sw(next, window, cx),
        ));
    if !disabled {
        row = row.on_click(move |_, window, cx| {
            cx.stop_propagation();
            cb(!checked, window, cx);
        });
    }
    row.into_any_element()
}

#[allow(dead_code)]
fn kbd_row(label: &'static str, keys: &'static str, pal: Palette) -> AnyElement {
    div()
        .flex_1()
        .min_w(px(0.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(pal.surface2)
        .border_1()
        .border_color(pal.line_soft)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text2)
                .whitespace_nowrap()
                .truncate()
                .child(label),
        )
        .child(
            div()
                .px(px(6.5))
                .py(px(2.5))
                .rounded(px(5.0))
                .bg(pal.surface3)
                .border_1()
                .border_color(pal.border_strong)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(keys),
        )
        .into_any_element()
}

fn clean_inline_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '*' && chars.peek() == Some(&'*') {
            chars.next();
            continue;
        }
        if c == '`' {
            continue;
        }
        out.push(c);
    }
    out
}

fn normalize_release_heading(s: &str) -> String {
    let lowered = clean_inline_md(s).to_lowercase();
    let mut buf = String::with_capacity(lowered.len());
    for ch in lowered.chars() {
        match ch {
            '-' | '—' | '–' | ':' | '|' | '·' | '[' | ']' | '(' | ')' | '/' => buf.push(' '),
            _ => buf.push(ch),
        }
    }
    buf.split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| c == '.' || c == ','))
        .filter(|tok| !tok.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_redundant_release_heading(
    heading: &str,
    rel_tag: &str,
    rel_version: &str,
    rel_title: &str,
) -> bool {
    let h = normalize_release_heading(heading);
    if h.is_empty() {
        return false;
    }
    let version_bare = rel_version
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V');
    let tag_bare = rel_tag.trim().trim_start_matches('v').trim_start_matches('V');
    let mut targets: Vec<String> = Vec::new();
    for cand in [
        rel_title.to_string(),
        rel_tag.to_string(),
        rel_version.to_string(),
        format!("v{version_bare}"),
        tag_bare.to_string(),
        version_bare.to_string(),
    ] {
        let n = normalize_release_heading(&cand);
        if !n.is_empty() && !targets.contains(&n) {
            targets.push(n);
        }
    }
    if targets.iter().any(|t| t == &h) {
        return true;
    }
    let version_tokens: Vec<String> = [
        normalize_release_heading(rel_version),
        normalize_release_heading(&format!("v{version_bare}")),
        normalize_release_heading(rel_tag),
        normalize_release_heading(tag_bare),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect();
    let tokens: Vec<&str> = h.split_whitespace().collect();
    let is_decorative = |tok: &str| {
        matches!(
            tok,
            "zelo"
                | "zalux"
                | "release"
                | "releases"
                | "phiên"
                | "bản"
                | "version"
                | "v"
                | "changelog"
        ) || (tok.len() == 4 && tok.bytes().all(|b| b.is_ascii_digit()))
            || (tok.len() == 2 && tok.bytes().all(|b| b.is_ascii_digit()))
    };
    tokens.iter().any(|tok| version_tokens.iter().any(|vt| vt == tok))
        && tokens
            .iter()
            .all(|tok| is_decorative(tok) || version_tokens.iter().any(|vt| vt == tok))
}

fn markdown_indent_level(raw_line: &str) -> usize {
    let mut spaces = 0usize;
    for ch in raw_line.chars() {
        match ch {
            ' ' => spaces += 1,
            '\t' => spaces += 2,
            _ => break,
        }
    }
    (spaces / 2).min(3)
}

fn split_bold_lead(raw_item: &str) -> (Option<String>, String) {
    let s = raw_item.trim();
    if let Some(after_open) = s.strip_prefix("**") {
        if let Some(end) = after_open.find("**") {
            let lead_raw = &after_open[..end];
            let lead_clean = clean_inline_md(lead_raw)
                .trim()
                .trim_end_matches([':', '—', '–', '-'])
                .trim()
                .to_string();
            if !lead_clean.is_empty() {
                let mut rest = after_open[end + 2..].trim_start();
                if let Some(first) = rest.chars().next() {
                    if matches!(first, ':' | '—' | '–' | '-') {
                        rest = &rest[first.len_utf8()..];
                    }
                }
                let rest_clean = clean_inline_md(rest).trim().to_string();
                return (Some(lead_clean), rest_clean);
            }
        }
    }
    (None, clean_inline_md(s))
}

fn strip_ordered_list_prefix(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    let digit_len: usize = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .map(|c| c.len_utf8())
        .sum();
    if digit_len == 0 {
        return None;
    }
    let after = &trimmed[digit_len..];
    let rest = after.strip_prefix('.')?;
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some((&trimmed[..digit_len + 1], rest.trim_start()))
}

fn bold_lead_styled_text(full: String, lead_len: Option<usize>) -> StyledText {
    match lead_len {
        Some(len) if len > 0 && len <= full.len() && full.is_char_boundary(len) => {
            StyledText::new(full).with_highlights([(0..len, FontWeight::BOLD.into())])
        }
        _ => StyledText::new(full),
    }
}

fn release_item_content(raw_item: &str) -> (String, Option<usize>, String) {
    let (lead, rest) = split_bold_lead(raw_item);
    match lead {
        Some(lead) if !rest.is_empty() => {
            let full = format!("{lead}: {rest}");
            let classify = full.clone();
            (full, Some(lead.len()), classify)
        }
        Some(lead) => {
            let classify = lead.clone();
            let lead_len = lead.len();
            (lead, Some(lead_len), classify)
        }
        None => (rest.clone(), None, rest),
    }
}

fn render_release_markdown(
    body: &str,
    rel_tag: &str,
    rel_version: &str,
    rel_title: &str,
    pal: Palette,
    lang: Lang,
) -> AnyElement {
    let mut col = div().w_full().flex().flex_col().gap(px(5.0));
    let mut has_any = false;
    let mut in_section = false;
    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line == "---" || line == "***" {
            continue;
        }
        let indent_level = markdown_indent_level(raw_line);
        if let Some(rest) = line.strip_prefix("### ") {
            col = col.child(
                div()
                    .when(has_any, |d| d.mt(px(6.0)))
                    .pl(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w(px(2.5))
                            .h(px(12.0))
                            .rounded_full()
                            .bg(pal.accent)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_fg)
                            .whitespace_normal()
                            .child(clean_inline_md(rest.trim())),
                    ),
            );
            in_section = true;
            has_any = true;
        } else if let Some(rest) = line.strip_prefix("## ").or_else(|| line.strip_prefix("# ")) {
            let heading = rest.trim();
            if is_redundant_release_heading(heading, rel_tag, rel_version, rel_title) {
                continue;
            }
            col = col.child(
                div()
                    .when(has_any, |d| d.mt(px(8.0)))
                    .pb(px(4.0))
                    .border_b_1()
                    .border_color(pal.line_soft)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text)
                    .whitespace_normal()
                    .child(clean_inline_md(heading)),
            );
            in_section = true;
            has_any = true;
        } else if let Some(rest) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            let (full_text, lead_len, cleaned) = release_item_content(rest.trim());
            let base_pl = if in_section { 12.0 } else { 4.0 };
            let pl = base_pl + (indent_level as f32) * 18.0;
            let (text_size, line_h) = if indent_level == 0 {
                (px(12.0), px(18.5))
            } else {
                (px(11.8), px(18.0))
            };
            let marker_el: AnyElement = if indent_level == 0 {
                let lc = cleaned.to_ascii_lowercase();
                let (marker, marker_color) = if lc.starts_with("fix")
                    || lc.contains("sửa")
                    || lc.contains("khắc phục")
                    || lc.contains("bug")
                {
                    ("~", pal.accent_fg)
                } else if lc.starts_with("sec") || lc.contains("bảo mật") {
                    ("!", pal.amber)
                } else {
                    ("+", pal.green)
                };
                div()
                    .w(px(14.0))
                    .h(px(16.0))
                    .mt(px(1.0))
                    .rounded(px(4.0))
                    .bg(pal.surface2)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(marker_color)
                    .flex_shrink_0()
                    .child(marker)
                    .into_any_element()
            } else {
                let dot = div()
                    .size(px(4.5))
                    .mt(px(7.0))
                    .rounded_full()
                    .flex_shrink_0();
                if indent_level == 1 {
                    dot.bg(pal.muted).into_any_element()
                } else {
                    dot.border_1().border_color(pal.muted).into_any_element()
                }
            };
            col = col.child(
                div()
                    .w_full()
                    .pl(px(pl))
                    .flex()
                    .items_start()
                    .gap(px(7.0))
                    .child(marker_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(text_size)
                            .line_height(line_h)
                            .text_color(pal.text2)
                            .whitespace_normal()
                            .child(bold_lead_styled_text(full_text, lead_len)),
                    ),
            );
            has_any = true;
        } else if let Some((num, rest)) = strip_ordered_list_prefix(line) {
            let (full_text, lead_len, _) = release_item_content(rest.trim());
            let base_pl = if in_section { 12.0 } else { 4.0 };
            let pl = base_pl + (indent_level as f32) * 18.0;
            let (text_size, line_h) = if indent_level == 0 {
                (px(12.0), px(18.5))
            } else {
                (px(11.8), px(18.0))
            };
            let marker_el: AnyElement = if indent_level == 0 {
                div()
                    .min_w(px(14.0))
                    .h(px(16.0))
                    .mt(px(1.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.accent_fg)
                    .flex_shrink_0()
                    .child(num.to_string())
                    .into_any_element()
            } else {
                let dot = div()
                    .size(px(4.5))
                    .mt(px(7.0))
                    .rounded_full()
                    .flex_shrink_0();
                if indent_level == 1 {
                    dot.bg(pal.muted).into_any_element()
                } else {
                    dot.border_1().border_color(pal.muted).into_any_element()
                }
            };
            col = col.child(
                div()
                    .w_full()
                    .pl(px(pl))
                    .flex()
                    .items_start()
                    .gap(px(7.0))
                    .child(marker_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(text_size)
                            .line_height(line_h)
                            .text_color(pal.text2)
                            .whitespace_normal()
                            .child(bold_lead_styled_text(full_text, lead_len)),
                    ),
            );
            has_any = true;
        } else if line.starts_with('>') {
            let content = line.trim_start_matches('>').trim();
            if content.is_empty() {
                continue;
            }
            col = col.child(
                div()
                    .w_full()
                    .pl(px(if in_section { 12.0 } else { 4.0 }))
                    .child(
                        div()
                            .w_full()
                            .pl(px(10.0))
                            .py(px(3.0))
                            .border_l_2()
                            .border_color(pal.accent_border)
                            .text_size(px(11.8))
                            .line_height(px(18.0))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(clean_inline_md(content)),
                    ),
            );
            has_any = true;
        } else {
            let pl = (if in_section { 12.0 } else { 2.0 }) + (indent_level as f32) * 14.0;
            col = col.child(
                div()
                    .w_full()
                    .pl(px(pl))
                    .text_size(px(12.0))
                    .line_height(px(18.5))
                    .text_color(pal.text2)
                    .whitespace_normal()
                    .child(clean_inline_md(line)),
            );
            has_any = true;
        }
    }
    if !has_any {
        col = col.child(
            div()
                .text_size(px(12.0))
                .text_color(pal.muted)
                .child(t(
                    lang,
                    "Không có ghi chú phát hành chi tiết cho phiên bản này.",
                    "No detailed release notes for this version.",
                )),
        );
    }
    col.into_any_element()
}

fn footer_link(
    id: &'static str,
    label: &'static str,
    url: &'static str,
    pal: Palette,
) -> AnyElement {
    div()
        .id(id)
        .px(px(4.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.muted)
        .cursor_pointer()
        .hover(move |s| s.text_color(pal.text))
        .active(move |s| s.opacity(0.75))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            open_external(url);
        })
        .child(label)
        .into_any_element()
}

fn studio_switch(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    pal: Palette,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let track_bg = if checked { pal.accent } else { pal.surface2 };
    let track_border = if checked {
        pal.accent
    } else {
        pal.border_strong
    };

    let knob_bg = gpui::hsla(0.0, 0.0, 1.0, 1.0);
    let knob_border = hexa(0x000000, if pal.is_dark { 0.22 } else { 0.08 });

    let mut track = div()
        .id(id)
        .w(px(38.0))
        .h(px(22.0))
        .p(px(2.0))
        .rounded_full()
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .flex()
        .items_center()
        .flex_shrink_0()
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .when(disabled, |d| d.opacity(0.42))
        .when(!disabled, |d| d.cursor_pointer())
        .child(
            div()
                .size(px(16.0))
                .rounded_full()
                .bg(knob_bg)
                .border_1()
                .border_color(knob_border)
                .shadow_xs(),
        );

    if !disabled {
        track = track.on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_toggle(!checked, window, cx);
        });
    }

    track.into_any_element()
}

fn seg_btn(
    id: impl Into<ElementId>,
    opt_icon: Option<IconKind>,
    label: impl IntoElement,
    active: bool,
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
                hex(0xffffff)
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
    let mut btn = div()
        .id(id)
        // Chia phần dư sau khi đủ chỗ cho icon và nhãn dài như “Hệ thống”.
        .when(opt_icon.is_some(), |d| d.flex_auto())
        .when(opt_icon.is_none(), |d| d.flex_1())
        .min_w_0()
        .h(px(26.0))
        .px(px(7.0))
        .rounded(px(6.5))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .text_size(px(12.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(pal.surface3).text_color(pal.text)
            }
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        });
    if let Some(ico) = opt_icon {
        btn = btn.child(icon(ico, 13.0, fg));
    }
    btn.child(label).into_any_element()
}

// Đảo chiều từ vị trí hiện tại nếu người dùng đổi chế độ liên tiếp.
#[derive(Default)]
struct ToggleMotion {
    start: Option<Instant>,
    from: f32,
    target: f32,
}

impl ToggleMotion {
    fn sample(&mut self, enabled: bool, now: Instant, duration_ms: f32) -> f32 {
        let target = if enabled { 1.0 } else { 0.0 };
        let Some(start) = self.start else {
            self.start = Some(now);
            self.from = target;
            self.target = target;
            return target;
        };
        let t = (now.duration_since(start).as_secs_f32() * 1000.0 / duration_ms).min(1.0);
        let value = if t >= 1.0 {
            self.target
        } else {
            self.from + (self.target - self.from) * gpui::ease_out_quint()(t)
        };
        if target != self.target {
            self.from = value;
            self.target = target;
            self.start = Some(now);
        }
        value
    }
}

fn oled_slot(store: Entity<AppStore>, lang: Lang, pal: Palette, reveal: f32, level: f32) -> AnyElement {
    let tip = t(
        lang,
        "Đen thuần OLED · Dùng nền đen tuyệt đối khi giao diện tối",
        "OLED black · Use a pure black background in dark mode",
    );
    let glyph = gpui::svg()
        .path(crate::ui::icons::icon_path(IconKind::Contrast))
        .size(px(14.5))
        .text_color(pal.muted.blend(hex(0xffffff).opacity(level)))
        .with_transformation(gpui::Transformation::rotate(gpui::radians(std::f32::consts::PI * level)));
    let button = div()
        .id("set-oled-dark")
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(6.5))
        .border_1()
        .border_color(pal.accent_border.opacity(level))
        .bg(pal.accent_soft.opacity(level))
        .flex()
        .items_center()
        .justify_center()
        .when(pal.is_dark, |d| {
            d.cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .hover(move |s| {
                    if pal.is_oled { s.border_color(pal.accent) } else { s.bg(pal.surface3) }
                })
                .active(|s| s.opacity(0.68))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    apply_shell_patch(&store, json!({ "oled_dark": !pal.is_oled }), Some(window), cx);
                })
        })
        .child(glyph);

    // 26 + 4 + 1 + 1 px. Bù cả gap 3px của thanh khi thu gọn.
    div()
        .w(px(32.0 * reveal))
        .h(px(26.0))
        .mr(px(-3.0 * (1.0 - reveal)))
        .flex_shrink_0()
        .overflow_hidden()
        .opacity(reveal)
        .flex()
        .items_center()
        .child(button)
        .child(div().flex_shrink_0().ml(px(4.0)).w(px(1.0)).h(px(14.0)).bg(pal.border_strong))
        .into_any_element()
}

// Flip the picker above its button when zoom leaves too little room below.
fn picker_overlay(popup: impl IntoElement, offset: Pixels, priority: usize) -> impl IntoElement {
    let picker = gpui::anchored()
        .anchor(gpui::Anchor::TopRight)
        .offset(gpui::point(px(0.0), offset))
        .child(popup);
    gpui::deferred(div().absolute().top_0().right_0().child(picker)).with_priority(priority)
}

fn appearance_icon(kind: IconKind, pal: Palette) -> gpui::Div {
    div()
        .w(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(icon(kind, 15.5, pal.muted))
}

const APPEARANCE_CONTROL_WIDTH: f32 = 282.0;

fn grouped_seg_row(
    kind: IconKind,
    title: &'static str,
    with_top_divider: bool,
    pal: Palette,
    leading: Option<AnyElement>,
    options: Vec<AnyElement>,
) -> AnyElement {
    let pill_bg = pal.control_track;
    let mut seg_wrap = div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .p(px(3.0))
        .rounded(px(9.0))
        .bg(pill_bg)
        .border_1()
        .border_color(pal.border)
        .children(leading);
    for opt in options {
        seg_wrap = seg_wrap.child(opt);
    }
    appearance_row(kind, title, with_top_divider, pal, seg_wrap)
}

fn appearance_row(
    kind: IconKind,
    title: &'static str,
    with_top_divider: bool,
    pal: Palette,
    control: gpui::Div,
) -> AnyElement {
    div()
        .w_full()
        .px(px(14.0))
        .py(px(9.0))
        .when(with_top_divider, |d| {
            d.border_t_1().border_color(pal.border)
        })
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(appearance_icon(kind, pal))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(title),
                ),
        )
        .child(
            control
                .w(px(APPEARANCE_CONTROL_WIDTH))
                .max_w_full()
                .flex_shrink_0(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn toggle_row(
    id: &'static str,
    kind: IconKind,
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    pal: Palette,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let switch_id = format!("{id}-sw");
    let cb = std::rc::Rc::new(on_toggle);
    let cb_sw = cb.clone();
    let mut row = div()
        .id(id)
        .w_full()
        .px(px(14.0))
        .py(px(11.0))
        .rounded(px(12.0))
        .bg(pal.surface)
        .border_1()
        .border_color(pal.border)
        .flex()
        .items_center()
        .gap(px(11.0))
        .when(disabled, |d| d.opacity(0.55))
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.border_color(pal.border_strong))
        })
        .child(
            div()
                .w(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(kind, 15.5, pal.muted)),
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
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .whitespace_normal()
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(pal.muted)
                        .whitespace_normal()
                        .child(desc.into()),
                ),
        )
        .child(studio_switch(
            ElementId::Name(SharedString::from(switch_id)),
            checked,
            disabled,
            pal,
            move |next, window, cx| cb_sw(next, window, cx),
        ));
    if !disabled {
        row = row.on_click(move |_, window, cx| {
            cx.stop_propagation();
            cb(!checked, window, cx);
        });
    }
    row.into_any_element()
}

fn section_title(label: impl Into<SharedString>, pal: Palette) -> AnyElement {
    let eyebrow = label.into().to_uppercase();
    div()
        .px(px(2.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.muted)
        .child(eyebrow)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// SettingsModalView (GPUI Entity)
// ---------------------------------------------------------------------------

pub struct SettingsModalView {
    store: Entity<AppStore>,
    tab: SettingsTab,
    was_open: bool,
    oled_reveal: ToggleMotion,
    oled_switch: ToggleMotion,
    sound_sub: usize, // 0 = Nhạc chuông, 1 = Thông báo
    audio_call_section: usize, // 0 = Thiết bị & Cuộc gọi, 1 = Nhạc chuông & Thông báo
    audio_call: audio_call::AudioCallState,
    playing_file: Option<String>,
    playing_seq: u64,
    pin_input: Entity<InputState>,
    qr_input: Entity<InputState>,
    qr_edit_input: Entity<InputState>,
    editing_qr_idx: Option<usize>,
    quick_reply_sub: usize, // 0 = Tin nhắn nhanh (/), 1 = Từ chối cuộc gọi
    snippet_shortcut_input: Entity<InputState>,
    snippet_title_input: Entity<InputState>,
    snippet_content_input: Entity<InputState>,
    editing_snippet_idx: Option<usize>,
    profile_name_input: Entity<InputState>,
    adding_profile: bool,
    editing_profile_id: Option<String>,
    confirm_delete_profile_id: Option<String>,
    release_preview_open: bool,
    release_diff_only: bool,
    selected_release_tag: Option<String>,
    font_picker: font_picker::Picker,
    font_dropdown_open: bool,
    font_closed_at: Option<std::time::Instant>,
    sidebar_config_open: bool,
    sidebar_preview_unread: bool,
    primary_hex_open: bool,
    hex_closed_at: Option<std::time::Instant>,
    primary_hex_input: Entity<InputState>,
    picker_h: f32,
    picker_s: f32,
    picker_v: f32,
    picker_drag_sv: bool,
    picker_drag_hue: bool,
    sv_bounds: Rc<Cell<Bounds<Pixels>>>,
    hue_bounds: Rc<Cell<Bounds<Pixels>>>,
    account_display_seen: Option<bool>,
    account_seen_loading: bool,
    account_seen_saving: bool,
    account_seen_loaded_gen: u64,
    last_lang: Lang,
    body_scroll: ScrollHandle,
    sound_ring_scroll: ScrollHandle,
    sound_noti_scroll: ScrollHandle,
    /// Cần tự cuộn tới đúng dòng Nhạc chuông / Thông báo đang dùng khi vừa vào mục này.
    sound_focus_pending: bool,
    release_notes_scroll: ScrollHandle,
    /// Đang ghi tổ hợp phím mới cho hành động này (Live Key Recorder, S5).
    recording_hotkey: Option<HotkeyAction>,
    /// Tổ hợp vừa ghi bị trùng với một hành động khác, chờ người dùng xác nhận ghi đè/huỷ.
    hotkey_conflict: Option<(HotkeyAction, String, &'static str)>,
    /// Kết quả thăm dò khả dụng từng phím tắt (chấm xanh/đỏ/vàng kiểu ShareX).
    hotkey_probe_results: HashMap<&'static str, crate::system::hotkey_probe::HotkeyProbeStatus>,
    /// Thế hệ lần thăm dò gần nhất để bỏ qua kết quả cũ về muộn.
    hotkey_probe_gen: u64,
    /// Mốc thời gian bắt đầu animation mở modal (180ms ease-out-quint).
    open_anim_start: Option<Instant>,
    /// Mốc thời gian bắt đầu animation đổi tab (140ms; 0ms khi đổi bằng bàn phím).
    tab_anim_start: Option<Instant>,
    tab_changed_by_keyboard: bool,
    /// Focus handle của card modal khi đang ghi phím tắt (stop_propagation trước RootShell).
    focus_handle: FocusHandle,
    /// Focus handle của rail danh mục để ↑/↓ chuyển tab.
    nav_focus_handle: FocusHandle,
    /// Ô lọc nhanh danh mục thiết lập trên thanh bên trái.
    settings_search_input: Entity<InputState>,
    settings_search_query: String,
    clear_search_input_pending: bool,
    _subs: Vec<Subscription>,
}

impl SettingsModalView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        sound::prepare(&sound::sounds_dir());

        let lang = store.read(cx).lang();
        let pin_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(lang, "Nhập 4 chữ số (vd 1234)", "Enter 4 digits (e.g. 1234)"))
                .masked(true)
        });
        let qr_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Thêm câu phản hồi nhanh mới (tối đa 5 câu)…",
                "Add a new quick reply (up to 5)…",
            ))
        });
        let qr_edit_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Nhập nội dung phản hồi nhanh…",
                "Enter quick reply message…",
            ))
        });
        let snippet_shortcut_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Lệnh tắt (vd: chao, không cần /)",
                "Shortcut (e.g. hello, without /)",
            ))
        });
        let snippet_title_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Nhãn ngắn (tuỳ chọn, vd: Lời chào)",
                "Short label (optional, e.g. Greeting)",
            ))
        });
        let snippet_content_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Nội dung tin nhắn sẽ chèn khi gõ /lệnh…",
                "Message body inserted when typing /shortcut…",
            ))
        });
        let primary_hex_input = cx.new(|cx| InputState::new(window, cx).placeholder("#0b7cff"));
        let profile_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Tên hồ sơ (vd: Công việc)…",
                "Profile label (e.g. Work)…",
            ))
        });
        let settings_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Tìm thiết lập…",
                "Search settings…",
            ))
        });

        let mut subs = Vec::new();
        let mut was_active = {
            let s = store.read(cx);
            s.settings_open || s.sync_open
        };
        let mut was_settings_open = store.read(cx).settings_open;
        subs.push(cx.observe(&store, move |this, store, cx| {
            let (is_active, settings_open, stop_audio_tests) = {
                let s = store.read(cx);
                (
                    s.settings_open || s.sync_open,
                    s.settings_open,
                    !s.settings_open || s.call_state.is_some() || s.group_call.is_some(),
                )
            };
            let just_opened_settings = settings_open && !was_settings_open;
            was_settings_open = settings_open;
            let notify = crate::ui::common::should_notify_gated(is_active, &mut was_active);
            if !notify {
                return;
            }
            if just_opened_settings && this.tab == SettingsTab::System {
                profile_actions::refresh_profiles_async(store.clone(), cx);
            }
            if stop_audio_tests {
                this.audio_call.stop_all_tests();
            }
            if !settings_open {
                if this.playing_file.is_some() {
                    sound::stop_preview();
                    this.playing_file = None;
                }
                let was_drag = this.picker_drag_sv || this.picker_drag_hue;
                this.picker_drag_sv = false;
                this.picker_drag_hue = false;
                if was_drag {
                    let rgb = crate::ui::theme::hsv_to_rgb(
                        this.picker_h,
                        this.picker_s,
                        this.picker_v,
                    );
                    let norm = format!("#{rgb:06x}");
                    apply_shell_patch(&store, json!({ "primary_color": norm }), None, cx);
                }
                this.editing_qr_idx = None;
                this.editing_snippet_idx = None;
                this.adding_profile = false;
                this.editing_profile_id = None;
                this.confirm_delete_profile_id = None;
                this.release_preview_open = false;
                this.font_picker.cancel();
                this.font_dropdown_open = false;
                this.sidebar_config_open = false;
                this.primary_hex_open = false;
                this.recording_hotkey = None;
                this.hotkey_conflict = None;
                this.settings_search_query.clear();
                this.clear_search_input_pending = true;
                this.sound_focus_pending = true;
            }
            cx.notify();
        }));
        subs.push(cx.subscribe_in(
            &pin_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_hidden_pin(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &qr_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_quick_reply(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &qr_edit_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_edit_quick_reply(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &snippet_content_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save_chat_snippet(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &primary_hex_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_primary_hex(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &profile_name_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_profile_input(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &settings_search_input,
            window,
            |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    if this.settings_search_query != q {
                        this.settings_search_query = q;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    let matches = match_settings_tabs_by_query(&this.settings_search_query);
                    if let Some(&first_tab) = matches.first() {
                        this.select_tab(first_tab, cx);
                    }
                }
                _ => {}
            },
        ));

        Self {
            store,
            tab: SettingsTab::General,
            was_open: false,
            oled_reveal: ToggleMotion::default(),
            oled_switch: ToggleMotion::default(),
            sound_sub: 0,
            audio_call_section: 0,
            audio_call: Default::default(),
            playing_file: None,
            playing_seq: 0,
            pin_input,
            qr_input,
            qr_edit_input,
            editing_qr_idx: None,
            quick_reply_sub: 0,
            snippet_shortcut_input,
            snippet_title_input,
            snippet_content_input,
            editing_snippet_idx: None,
            profile_name_input,
            adding_profile: false,
            editing_profile_id: None,
            confirm_delete_profile_id: None,
            release_preview_open: false,
            release_diff_only: true,
            selected_release_tag: None,
            font_picker: Default::default(),
            font_dropdown_open: false,
            font_closed_at: None,
            sidebar_config_open: false,
            sidebar_preview_unread: true,
            primary_hex_open: false,
            hex_closed_at: None,
            primary_hex_input,
            picker_h: 212.0,
            picker_s: 0.96,
            picker_v: 1.0,
            picker_drag_sv: false,
            picker_drag_hue: false,
            sv_bounds: Rc::new(Cell::new(Bounds::default())),
            hue_bounds: Rc::new(Cell::new(Bounds::default())),
            account_display_seen: None,
            account_seen_loading: false,
            account_seen_saving: false,
            account_seen_loaded_gen: 0,
            last_lang: lang,
            body_scroll: ScrollHandle::new(),
            sound_ring_scroll: ScrollHandle::new(),
            sound_noti_scroll: ScrollHandle::new(),
            sound_focus_pending: true,
            release_notes_scroll: ScrollHandle::new(),
            recording_hotkey: None,
            hotkey_conflict: None,
            hotkey_probe_results: HashMap::new(),
            hotkey_probe_gen: 0,
            open_anim_start: None,
            tab_anim_start: None,
            tab_changed_by_keyboard: false,
            focus_handle: cx.focus_handle(),
            nav_focus_handle: cx.focus_handle(),
            settings_search_input,
            settings_search_query: String::new(),
            clear_search_input_pending: false,
            _subs: subs,
        }
    }

    fn load_account_display_seen(&mut self, force: bool, cx: &mut Context<Self>) {
        let (logged_in, sess_gen) = {
            let s = self.store.read(cx);
            (s.logged_in, s.session_gen)
        };
        if !logged_in {
            self.account_display_seen = None;
            self.account_seen_loading = false;
            return;
        }
        if self.account_seen_loading || (!force && self.account_seen_loaded_gen == sess_gen) {
            return;
        }
        self.account_seen_loading = true;
        cx.notify();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::app::spawn_bg(async move { crate::api::get_account_display_seen().await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |view, cx| {
                let valid = {
                    let s = store.read(cx);
                    s.logged_in && s.session_gen == sess_gen
                };
                view.account_seen_loading = false;
                if valid {
                    view.account_seen_loaded_gen = sess_gen;
                    if let Ok(val) = res {
                        view.account_display_seen = Some(val);
                        apply_shell_patch(
                            &store,
                            json!({ "account_display_seen": val }),
                            None,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_account_display_seen(&mut self, next: bool, cx: &mut Context<Self>) {
        let (logged_in, sess_gen, lang) = {
            let s = self.store.read(cx);
            (s.logged_in, s.session_gen, s.lang())
        };
        if !logged_in || self.account_seen_saving {
            return;
        }
        let prev = self.account_display_seen;
        self.account_display_seen = Some(next);
        self.account_seen_saving = true;
        apply_shell_patch(
            &self.store,
            json!({ "account_display_seen": next }),
            None,
            cx,
        );
        cx.notify();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::app::spawn_bg(async move {
                crate::api::set_account_display_seen(next).await
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |view, cx| {
                view.account_seen_saving = false;
                let valid = {
                    let s = store.read(cx);
                    s.logged_in && s.session_gen == sess_gen
                };
                if !valid {
                    cx.notify();
                    return;
                }
                match res {
                    Ok(()) => {
                        view.account_display_seen = Some(next);
                        view.account_seen_loaded_gen = sess_gen;
                        store.update(cx, |s, cx| {
                            let msg = if next {
                                t(
                                    lang,
                                    "Đã bật hiển thị trạng thái \"Đã xem\" trên tài khoản Zalo",
                                    "Enabled \"Seen\" status on your Zalo account",
                                )
                            } else {
                                t(
                                    lang,
                                    "Đã tắt hiển thị trạng thái \"Đã xem\" trên tài khoản Zalo",
                                    "Disabled \"Seen\" status on your Zalo account",
                                )
                            };
                            s.show_toast(msg, false, cx);
                        });
                    }
                    Err(err) => {
                        view.account_display_seen = prev;
                        if let Some(prev_val) = prev {
                            apply_shell_patch(
                                &store,
                                json!({ "account_display_seen": prev_val }),
                                None,
                                cx,
                            );
                        }
                        store.update(cx, |s, cx| {
                            s.show_toast(err, true, cx);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Đóng lớp popup con trên cùng khi nhấn `Escape`; trả về `true` nếu đã tiêu thụ phím.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.audio_call.open_dropdown.is_some() {
            self.audio_call.open_dropdown = None;
            cx.notify();
            return true;
        }
        if self.recording_hotkey.is_some() {
            self.cancel_hotkey_recording(cx);
            return true;
        }
        if self.hotkey_conflict.is_some() {
            self.hotkey_conflict = None;
            cx.notify();
            return true;
        }
        if self.primary_hex_open {
            let was_drag = self.picker_drag_sv || self.picker_drag_hue;
            self.picker_drag_sv = false;
            self.picker_drag_hue = false;
            self.primary_hex_open = false;
            if was_drag {
                let rgb = crate::ui::theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
                let norm = format!("#{rgb:06x}");
                apply_shell_patch(&self.store, json!({ "primary_color": norm }), None, cx);
            }
            cx.notify();
            return true;
        }
        if self.font_dropdown_open {
            self.font_dropdown_open = false;
            cx.notify();
            return true;
        }
        if self.sidebar_config_open {
            self.sidebar_config_open = false;
            cx.notify();
            return true;
        }
        if self.release_preview_open {
            self.release_preview_open = false;
            cx.notify();
            return true;
        }
        if !self.settings_search_query.trim().is_empty() {
            self.settings_search_query.clear();
            self.clear_search_input_pending = true;
            cx.notify();
            return true;
        }
        false
    }

    /// Đang ghi phím tắt? (RootShell dùng để chặn shortcut toàn cục khi ghi.)
    pub fn is_recording_hotkey_pub(&self) -> bool {
        self.recording_hotkey.is_some()
    }

    /// Ủy quyền keystroke cho Live Key Recorder khi đang ghi; `true` nếu đã tiêu thụ.
    pub fn try_handle_recording_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.recording_hotkey.is_some() {
            self.handle_recording_key_down(event, window, cx)
        } else {
            false
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.audio_call.stop_all_tests();
        self.audio_call.release_bg_thumbs();
        sound::stop_preview();
        self.playing_file = None;
        self.editing_qr_idx = None;
        self.editing_snippet_idx = None;
        self.release_preview_open = false;
        self.font_picker.cancel();
        self.font_dropdown_open = false;
        self.sidebar_config_open = false;
        self.primary_hex_open = false;
        self.recording_hotkey = None;
        self.hotkey_conflict = None;
        self.settings_search_query.clear();
        self.clear_search_input_pending = true;
        let was_drag = self.picker_drag_sv || self.picker_drag_hue;
        self.picker_drag_sv = false;
        self.picker_drag_hue = false;
        if was_drag {
            let rgb = crate::ui::theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
            let norm = format!("#{rgb:06x}");
            apply_shell_patch(&self.store, json!({ "primary_color": norm }), None, cx);
        }
        self.store.update(cx, |s, cx| {
            s.settings_open = false;
            s.settings_target_tab = None;
            cx.notify();
        });
    }

    /// Thăm dò khả dụng toàn bộ phím tắt ở nền (không chặn UI thread): mỗi lần gọi
    /// tăng thế hệ để kết quả cũ về muộn không ghi đè kết quả mới hơn.
    pub(super) fn refresh_hotkey_probes(&mut self, cx: &mut Context<Self>) {
        self.hotkey_probe_gen = self.hotkey_probe_gen.wrapping_add(1);
        let gen = self.hotkey_probe_gen;
        let prefs = self.store.read(cx).shell_settings.hotkeys.clone();
        cx.spawn(async move |weak, cx| {
            let results = crate::app::spawn_bg(async move {
                tokio::task::spawn_blocking(move || {
                    crate::system::hotkey_probe::probe_all_hotkeys(&prefs)
                })
                .await
                .unwrap_or_default()
            })
            .await
            .ok()
            .unwrap_or_default();
            let _ = weak.update(cx, |this, cx| {
                if this.hotkey_probe_gen == gen {
                    this.hotkey_probe_results = results;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn select_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.tab == SettingsTab::Sound && tab != SettingsTab::Sound {
            self.audio_call.stop_all_tests();
        }
        if tab != SettingsTab::Sound && self.playing_file.is_some() {
            sound::stop_preview();
            self.playing_file = None;
        }
        if tab != SettingsTab::QuickReply {
            self.editing_qr_idx = None;
            self.editing_snippet_idx = None;
        }
        if tab != SettingsTab::System {
            self.adding_profile = false;
            self.editing_profile_id = None;
            self.confirm_delete_profile_id = None;
        }
        self.font_picker.cancel();
        self.font_dropdown_open = false;
        self.sidebar_config_open = false;
        self.primary_hex_open = false;
        self.recording_hotkey = None;
        self.hotkey_conflict = None;
        self.tab = tab;
        self.tab_anim_start = Some(Instant::now());
        self.tab_changed_by_keyboard = false;
        if tab == SettingsTab::System {
            updater_actions::load_releases_history(self.store.clone(), false, cx);
            profile_actions::refresh_profiles_async(self.store.clone(), cx);
        }
        if tab == SettingsTab::Privacy {
            self.load_account_display_seen(false, cx);
        }
        if tab == SettingsTab::Sound {
            self.sound_focus_pending = true;
            self.refresh_audio_call_devices(cx);
        }
        if matches!(tab, SettingsTab::CaptureOcr | SettingsTab::Hotkeys) {
            self.refresh_hotkey_probes(cx);
        }
        cx.notify();
    }

    /// Đổi tab bằng bàn phím (↑/↓ trên rail): tức thì, không animation.
    fn select_tab_by_keyboard(&mut self, delta: isize, cx: &mut Context<Self>) {
        let visible = match_settings_tabs_by_query(&self.settings_search_query);
        let list: Vec<SettingsTab> = if visible.is_empty() {
            SettingsTab::all().to_vec()
        } else {
            visible
        };
        let cur = list.iter().position(|t| *t == self.tab).unwrap_or(0);
        let next = (cur as isize + delta).rem_euclid(list.len() as isize) as usize;
        self.tab_changed_by_keyboard = true;
        self.tab_anim_start = None;
        self.select_tab(list[next], cx);
        // select_tab đặt lại cờ chuột; khôi phục cờ bàn phím sau khi đổi.
        self.tab_changed_by_keyboard = true;
        self.tab_anim_start = None;
    }

    /// ↑/↓ khi rail đang focus: chuyển tab tức thì. `true` nếu đã tiêu thụ phím.
    pub fn handle_nav_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.recording_hotkey.is_some() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "up" => {
                self.select_tab_by_keyboard(-1, cx);
                true
            }
            "down" => {
                self.select_tab_by_keyboard(1, cx);
                true
            }
            _ => false,
        }
    }

    fn open_release_preview(&mut self, cx: &mut Context<Self>) {
        self.release_preview_open = true;
        updater_actions::load_releases_history(self.store.clone(), false, cx);
        cx.notify();
    }

    fn toggle_sound_preview(&mut self, key: String, path: PathBuf, cx: &mut Context<Self>) {
        if self.playing_file.as_deref() == Some(key.as_str()) {
            sound::stop_preview();
            self.playing_file = None;
            cx.notify();
            return;
        }
        self.playing_seq = self.playing_seq.wrapping_add(1);
        let seq = self.playing_seq;
        self.playing_file = Some(key);
        sound::play_preview(&path);
        cx.notify();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |view, cx| {
                if view.playing_seq == seq {
                    view.playing_file = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn submit_hidden_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin = self.pin_input.read(cx).value().trim().to_string();
        if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            self.store.update(cx, |s, cx| {
                let lang = s.lang();
                s.show_toast(
                    t(
                        lang,
                        "Mã PIN phải gồm đúng 4 chữ số",
                        "PIN must be exactly 4 digits",
                    ),
                    true,
                    cx,
                );
            });
            return;
        }
        social_actions::reset_hidden_chat_pin_now(self.store.clone(), pin, cx);
        self.pin_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
    }

    #[allow(dead_code)]
    fn clear_hidden_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        social_actions::reset_hidden_chat_pin_now(self.store.clone(), String::new(), cx);
        self.pin_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
    }

    fn add_quick_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.qr_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let mut next = self.store.read(cx).shell_settings.quick_replies.clone();
        if next.len() >= 5 {
            return;
        }
        next.push(text);
        apply_shell_patch(&self.store, json!({ "quick_replies": next }), Some(window), cx);
        self.qr_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
    }

    fn start_edit_quick_reply(
        &mut self,
        idx: usize,
        current: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_qr_idx = Some(idx);
        self.qr_edit_input.update(cx, |inp, cx| {
            inp.set_value(current, window, cx);
        });
        cx.notify();
    }

    fn commit_edit_quick_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.editing_qr_idx.take() else {
            return;
        };
        let cleaned = self.qr_edit_input.read(cx).value().trim().to_string();
        if cleaned.is_empty() {
            cx.notify();
            return;
        }
        let mut next = self.store.read(cx).shell_settings.quick_replies.clone();
        if idx < next.len() {
            next[idx] = cleaned;
            apply_shell_patch(&self.store, json!({ "quick_replies": next }), Some(window), cx);
        }
        cx.notify();
    }

    fn cancel_edit_quick_reply(&mut self, cx: &mut Context<Self>) {
        self.editing_qr_idx = None;
        cx.notify();
    }

    fn save_chat_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_shortcut = self.snippet_shortcut_input.read(cx).value().to_string();
        let shortcut = window_state::normalize_snippet_shortcut(&raw_shortcut);
        let title = self
            .snippet_title_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(60)
            .collect::<String>();
        let content = self
            .snippet_content_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(1000)
            .collect::<String>();

        let lang = self.store.read(cx).lang();
        if shortcut.is_empty() {
            self.store.update(cx, |s, cx| {
                s.show_toast(
                    t(
                        lang,
                        "Nhập lệnh tắt hợp lệ (chữ cái, số, _ hoặc -)",
                        "Enter a valid shortcut (letters, digits, _ or -)",
                    ),
                    true,
                    cx,
                );
            });
            return;
        }
        if content.is_empty() {
            self.store.update(cx, |s, cx| {
                s.show_toast(
                    t(
                        lang,
                        "Nội dung tin nhắn nhanh không được để trống",
                        "Snippet content cannot be empty",
                    ),
                    true,
                    cx,
                );
            });
            return;
        }

        let mut next = self.store.read(cx).shell_settings.chat_snippets.clone();
        let editing = self.editing_snippet_idx;
        let dup_exists = next
            .iter()
            .enumerate()
            .any(|(i, s)| Some(i) != editing && s.shortcut == shortcut);
        if dup_exists {
            self.store.update(cx, |s, cx| {
                s.show_toast(
                    if lang.is_en() {
                        format!("Shortcut /{shortcut} already exists")
                    } else {
                        format!("Lệnh tắt /{shortcut} đã tồn tại")
                    },
                    true,
                    cx,
                );
            });
            return;
        }

        let existing_category = editing
            .and_then(|idx| next.get(idx))
            .map(|s| s.category.clone())
            .unwrap_or_default();
        let item = window_state::ChatSnippet {
            shortcut,
            title,
            content,
            category: existing_category,
        };
        if let Some(idx) = editing {
            if idx < next.len() {
                next[idx] = item;
            } else {
                next.push(item);
            }
        } else {
            if next.len() >= 50 {
                self.store.update(cx, |s, cx| {
                    s.show_toast(
                        t(
                            lang,
                            "Đã đạt tối đa 50 mẫu tin nhắn nhanh",
                            "Maximum of 50 chat snippets reached",
                        ),
                        true,
                        cx,
                    );
                });
                return;
            }
            next.push(item);
        }

        apply_shell_patch(
            &self.store,
            json!({ "chat_snippets": next }),
            Some(window),
            cx,
        );
        self.editing_snippet_idx = None;
        self.snippet_shortcut_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.snippet_title_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.snippet_content_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        cx.notify();
    }

    fn start_edit_chat_snippet(
        &mut self,
        idx: usize,
        snippet: window_state::ChatSnippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_snippet_idx = Some(idx);
        self.snippet_shortcut_input
            .update(cx, |inp, cx| inp.set_value(snippet.shortcut, window, cx));
        self.snippet_title_input
            .update(cx, |inp, cx| inp.set_value(snippet.title, window, cx));
        self.snippet_content_input.update(cx, |inp, cx| {
            inp.set_value(snippet.content, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_edit_chat_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_snippet_idx = None;
        self.snippet_shortcut_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.snippet_title_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.snippet_content_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        cx.notify();
    }

    fn commit_primary_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.primary_hex_input.read(cx).value().trim().to_string();
        if let Some(rgb) = crate::ui::theme::parse_hex_rgb(&raw) {
            let (h, s, v) = crate::ui::theme::rgb_to_hsv(rgb);
            self.picker_h = h;
            self.picker_s = s;
            self.picker_v = v;
            let norm = format!("#{rgb:06x}");
            apply_shell_patch(
                &self.store,
                json!({ "primary_color": norm }),
                Some(window),
                cx,
            );
            self.primary_hex_open = false;
            cx.notify();
        } else {
            self.store.update(cx, |s, cx| {
                let lang = s.lang();
                s.show_toast(
                    t(
                        lang,
                        "Mã màu không hợp lệ (ví dụ: #0b7cff)",
                        "Invalid hex color (e.g. #0b7cff)",
                    ),
                    true,
                    cx,
                );
            });
        }
    }

    /// Cập nhật màu chủ đạo tức thì trong RAM khi kéo trên bảng màu vuông 2D (không ghi đĩa mỗi frame).
    fn apply_picker_hsv_live(&mut self, persist: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rgb = crate::ui::theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
        let norm = format!("#{rgb:06x}");
        self.primary_hex_input
            .update(cx, |inp, cx| inp.set_value(norm.clone(), window, cx));
        if persist {
            apply_shell_patch(
                &self.store,
                json!({ "primary_color": norm }),
                Some(window),
                cx,
            );
        } else {
            crate::ui::theme::set_primary_color(&norm);
            let theme_now = self.store.update(cx, |s, cx| {
                s.shell_settings.primary_color = norm;
                cx.notify();
                s.shell_settings.theme.clone()
            });
            sync_gpui_component_theme(&theme_now, Some(window), cx);
        }
        cx.notify();
    }

    fn update_sv_from_pos(
        &mut self,
        pos: gpui::Point<Pixels>,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = self.sv_bounds.get();
        let w = f32::from(b.size.width);
        let h = f32::from(b.size.height);
        if w <= 1.0 || h <= 1.0 {
            return;
        }
        let s = ((f32::from(pos.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0);
        let v = (1.0 - (f32::from(pos.y) - f32::from(b.origin.y)) / h).clamp(0.0, 1.0);
        self.picker_s = s;
        self.picker_v = v;
        self.apply_picker_hsv_live(persist, window, cx);
    }

    fn update_hue_from_pos(
        &mut self,
        pos: gpui::Point<Pixels>,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = self.hue_bounds.get();
        let w = f32::from(b.size.width);
        if w <= 1.0 {
            return;
        }
        let ratio = ((f32::from(pos.x) - f32::from(b.origin.x)) / w).clamp(0.0, 0.9999);
        self.picker_h = ratio * 360.0;
        self.apply_picker_hsv_live(persist, window, cx);
    }

    /// Popup cấu hình chi tiết cho tính năng ẩn thanh danh sách chat (giọt nước slime & bubble tin mới).
    fn render_sidebar_config_popup(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        modal_h: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view_close_bg = cx.entity().clone();
        let view_close_hdr = cx.entity().clone();
        let view_close_done = cx.entity().clone();

        let cur_mode = cfg.sidebar_reveal_mode.as_str();
        let cur_w = cfg.sidebar_droplet_width.clamp(16, 42);
        let cur_h = cfg.sidebar_droplet_height.clamp(64, 156);
        let cur_full = cfg.sidebar_droplet_fullness.clamp(30, 92);
        let cur_drop_col = cfg.sidebar_droplet_color.as_str();
        let cur_ttl = cfg.sidebar_bubble_ttl_ms;

        let pill_bg = pal.control_track;

        let st_m_click = self.store.clone();
        let st_m_hover = self.store.clone();
        let st_p_std = self.store.clone();
        let st_p_med = self.store.clone();
        let st_p_big = self.store.clone();
        let st_c_red = self.store.clone();
        let st_c_pri = self.store.clone();
        let st_t_3 = self.store.clone();
        let st_t_5 = self.store.clone();
        let st_t_8 = self.store.clone();
        let st_reset = self.store.clone();

        let is_preset_std = cur_w == 20 && cur_h == 84 && cur_full == 35;
        let is_preset_med = cur_w == 26 && cur_h == 96 && cur_full == 64;
        let is_preset_big = cur_w == 32 && cur_h == 116 && cur_full == 80;

        const DROPLET_WIDTH_STEPS: &[i16] =
            &[16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42];
        const DROPLET_HEIGHT_STEPS: &[i16] = &[64, 72, 84, 96, 108, 116, 128, 140, 156];
        const DROPLET_FULLNESS_STEPS: &[i16] = &[30, 35, 45, 55, 64, 72, 80, 86, 92];

        let st_w = self.store.clone();
        let st_h = self.store.clone();
        let st_full = self.store.clone();

        let card = div()
            .id("sidebar-config-popup-card")
            .w(px(456.0))
            .max_w(px(480.0))
            .max_h(px((modal_h - 24.0).clamp(320.0, 660.0)))
            .rounded(px(15.0))
            .bg(pal.glass)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(px(15.0))
                    .py(px(11.0))
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(18.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(icon(IconKind::Sliders, 15.0, pal.muted)),
                            )
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.text)
                                    .child(t(
                                        lang,
                                        "Tuỳ chỉnh ẩn danh sách chat",
                                        "Sidebar collapse settings",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("scfg-close-x")
                            .size(px(26.0))
                            .rounded(px(7.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_close_hdr.update(cx, |this, cx| {
                                    this.sidebar_config_open = false;
                                    cx.notify();
                                });
                            })
                            .child(icon(IconKind::Close, 14.0, pal.muted)),
                    ),
            )
            .child(
                div()
                    .id("scfg-body-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(13.0))
                    .flex()
                    .flex_col()
                    .gap(px(9.5))
                    // 0. Xem trước 1:1 trực tiếp giọt nước & thẻ bubble mẫu
                    .child({
                        let view_prev = cx.entity().clone();
                        crate::ui::sidebar_edge::render_droplet_preview_stage(
                            cur_w,
                            cur_h,
                            cur_full,
                            cur_drop_col == "primary",
                            self.sidebar_preview_unread,
                            cfg.sidebar_bubble_timer_bar,
                            lang,
                            pal,
                            move |next_unread, _, cx| {
                                view_prev.update(cx, |this, cx| {
                                    this.sidebar_preview_unread = next_unread;
                                    cx.notify();
                                });
                            },
                        )
                    })
                    // 1. Chế độ mở lại sidebar
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(t(lang, "Kiểu mở lại", "Reveal trigger")),
                            )
                            .child(
                                div()
                                    .w(px(236.0))
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(pill_bg)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(seg_btn(
                                        "scfg-mode-click",
                                        None,
                                        t(lang, "Bấm giọt", "Click"),
                                        cur_mode != "hover",
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_m_click,
                                                json!({ "sidebar_reveal_mode": "click" }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(seg_btn(
                                        "scfg-mode-hover",
                                        None,
                                        t(lang, "Rê mép trái", "Left-edge hover"),
                                        cur_mode == "hover",
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_m_hover,
                                                json!({ "sidebar_reveal_mode": "hover" }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    )),
                            ),
                    )
                    // 2. Kích thước & dáng giọt nước
                    .child(
                        div()
                            .w_full()
                            .p(px(11.0))
                            .rounded(px(11.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .flex_col()
                            .gap(px(9.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(t(lang, "Hình dáng giọt nước", "Droplet shape")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .id("scfg-pre-std")
                                                    .px(px(7.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .bg(if is_preset_std {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface2
                                                    })
                                                    .border_1()
                                                    .border_color(if is_preset_std {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border
                                                    })
                                                    .text_size(px(11.0))
                                                    .font_weight(if is_preset_std {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_preset_std {
                                                        pal.accent_fg
                                                    } else {
                                                        pal.text2
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(move |_, window, cx| {
                                                        cx.stop_propagation();
                                                        apply_shell_patch(
                                                            &st_p_std,
                                                            json!({
                                                                "sidebar_droplet_width": 20,
                                                                "sidebar_droplet_height": 84,
                                                                "sidebar_droplet_fullness": 35
                                                            }),
                                                            Some(window),
                                                            cx,
                                                        );
                                                    })
                                                    .child(t(lang, "Chuẩn", "Default")),
                                            )
                                            .child(
                                                div()
                                                    .id("scfg-pre-med")
                                                    .px(px(7.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .bg(if is_preset_med {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface2
                                                    })
                                                    .border_1()
                                                    .border_color(if is_preset_med {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border
                                                    })
                                                    .text_size(px(11.0))
                                                    .font_weight(if is_preset_med {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_preset_med {
                                                        pal.accent_fg
                                                    } else {
                                                        pal.text2
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(move |_, window, cx| {
                                                        cx.stop_propagation();
                                                        apply_shell_patch(
                                                            &st_p_med,
                                                            json!({
                                                                "sidebar_droplet_width": 26,
                                                                "sidebar_droplet_height": 96,
                                                                "sidebar_droplet_fullness": 64
                                                            }),
                                                            Some(window),
                                                            cx,
                                                        );
                                                    })
                                                    .child(t(lang, "Vừa", "Medium")),
                                            )
                                            .child(
                                                div()
                                                    .id("scfg-pre-big")
                                                    .px(px(7.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .bg(if is_preset_big {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface2
                                                    })
                                                    .border_1()
                                                    .border_color(if is_preset_big {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border
                                                    })
                                                    .text_size(px(11.0))
                                                    .font_weight(if is_preset_big {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_preset_big {
                                                        pal.accent_fg
                                                    } else {
                                                        pal.text2
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(move |_, window, cx| {
                                                        cx.stop_propagation();
                                                        apply_shell_patch(
                                                            &st_p_big,
                                                            json!({
                                                                "sidebar_droplet_width": 32,
                                                                "sidebar_droplet_height": 116,
                                                                "sidebar_droplet_fullness": 80
                                                            }),
                                                            Some(window),
                                                            cx,
                                                        );
                                                    })
                                                    .child(t(lang, "Bầu lớn", "Plump")),
                                            ),
                                    ),
                            )
                            .child(SteppedSlider {
                                id: "scfg-w".into(),
                                label: t(lang, "Độ rộng", "Width"),
                                inline: false,
                                percent_input_max: None,
                                scale: Scale::Progressive,
                                steps: DROPLET_WIDTH_STEPS,
                                value: cur_w as i16,
                                default: 20,
                                format: |v, _| format!("{v}px"),
                                release_only: false,
                                disabled: false,
                                pal,
                                lang,
                                on_change: Rc::new(move |v, cx| {
                                    apply_shell_patch(
                                        &st_w,
                                        json!({ "sidebar_droplet_width": v.clamp(16, 42) }),
                                        None,
                                        cx,
                                    );
                                }),
                            })
                            .child(SteppedSlider {
                                id: "scfg-h".into(),
                                label: t(lang, "Độ cao", "Height"),
                                inline: false,
                                percent_input_max: None,
                                scale: Scale::Progressive,
                                steps: DROPLET_HEIGHT_STEPS,
                                value: cur_h as i16,
                                default: 84,
                                format: |v, _| format!("{v}px"),
                                release_only: false,
                                disabled: false,
                                pal,
                                lang,
                                on_change: Rc::new(move |v, cx| {
                                    apply_shell_patch(
                                        &st_h,
                                        json!({ "sidebar_droplet_height": v.clamp(64, 156) }),
                                        None,
                                        cx,
                                    );
                                }),
                            })
                            .child(SteppedSlider {
                                id: "scfg-full".into(),
                                label: t(lang, "Độ bầu", "Roundness"),
                                inline: false,
                                percent_input_max: None,
                                scale: Scale::Progressive,
                                steps: DROPLET_FULLNESS_STEPS,
                                value: cur_full as i16,
                                default: 35,
                                format: |v, _| format!("{v}%"),
                                release_only: false,
                                disabled: false,
                                pal,
                                lang,
                                on_change: Rc::new(move |v, cx| {
                                    apply_shell_patch(
                                        &st_full,
                                        json!({ "sidebar_droplet_fullness": v.clamp(30, 92) }),
                                        None,
                                        cx,
                                    );
                                }),
                            }),
                    )
                    // 3. Màu giọt khi có tin chưa đọc
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(t(lang, "Màu giọt chưa đọc", "Unread droplet")),
                            )
                            .child(
                                div()
                                    .w(px(236.0))
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(pill_bg)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id("scfg-col-red")
                                            .flex_1()
                                            .h(px(26.0))
                                            .rounded(px(6.5))
                                            .bg(if cur_drop_col != "primary" {
                                                hex(0xe11d48)
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if cur_drop_col != "primary" {
                                                hex(0xffffff)
                                            } else {
                                                pal.muted
                                            })
                                            .cursor_pointer()
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                apply_shell_patch(
                                                    &st_c_red,
                                                    json!({ "sidebar_droplet_color": "red" }),
                                                    Some(window),
                                                    cx,
                                                );
                                            })
                                            .child(t(lang, "Đỏ nổi bật", "Vibrant Red")),
                                    )
                                    .child(
                                        div()
                                            .id("scfg-col-primary")
                                            .flex_1()
                                            .h(px(26.0))
                                            .rounded(px(6.5))
                                            .bg(if cur_drop_col == "primary" {
                                                pal.accent
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if cur_drop_col == "primary" {
                                                pal.accent_ink
                                            } else {
                                                pal.muted
                                            })
                                            .cursor_pointer()
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                apply_shell_patch(
                                                    &st_c_pri,
                                                    json!({ "sidebar_droplet_color": "primary" }),
                                                    Some(window),
                                                    cx,
                                                );
                                            })
                                            .child(t(lang, "Theo Primary", "Primary")),
                                    ),
                            ),
                    )
                    // 4. Thời gian tự thu bubble tin mới
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(t(lang, "Tự thu bubble sau", "Bubble auto-hide")),
                            )
                            .child(
                                div()
                                    .w(px(236.0))
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(pill_bg)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(seg_btn(
                                        "scfg-ttl-3",
                                        None,
                                        "3.0s",
                                        cur_ttl <= 3500,
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_t_3,
                                                json!({ "sidebar_bubble_ttl_ms": 3000 }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(seg_btn(
                                        "scfg-ttl-5",
                                        None,
                                        "5.0s",
                                        cur_ttl > 3500 && cur_ttl <= 6500,
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_t_5,
                                                json!({ "sidebar_bubble_ttl_ms": 5000 }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(seg_btn(
                                        "scfg-ttl-8",
                                        None,
                                        "8.0s",
                                        cur_ttl > 6500,
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_t_8,
                                                json!({ "sidebar_bubble_ttl_ms": 8000 }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    )),
                            ),
                    )
                    // 5. Thanh đếm ngược phía dưới bubble (mặc định tắt)
                    .child({
                        let st_bar = self.store.clone();
                        let bar_on = cfg.sidebar_bubble_timer_bar;
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(t(
                                                lang,
                                                "Thanh đếm ngược dưới bubble",
                                                "Bubble countdown bar",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(pal.muted)
                                            .child(t(
                                                lang,
                                                "Hiện vạch thời gian chạy cạn dưới mép thẻ thông báo",
                                                "Show remaining time bar along the bottom edge",
                                            )),
                                    ),
                            )
                            .child(studio_switch(
                                "scfg-timer-bar-sw",
                                bar_on,
                                false,
                                pal,
                                move |v, window, cx| {
                                    apply_shell_patch(
                                        &st_bar,
                                        json!({ "sidebar_bubble_timer_bar": v }),
                                        Some(window),
                                        cx,
                                    );
                                },
                            ))
                    })
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(pal.muted)
                            .child({
                                #[cfg(target_os = "macos")]
                                let shortcut = "Cmd+B";
                                #[cfg(not(target_os = "macos"))]
                                let shortcut = "Ctrl+B";
                                if lang.is_en() {
                                    format!(
                                        "Tip: Press {shortcut} to toggle; drag the droplet vertically along the left edge to reposition."
                                    )
                                } else {
                                    format!(
                                        "Mẹo: Dùng {shortcut} để ẩn/mở nhanh; giữ kéo giọt nước lên xuống dọc viền trái để đổi vị trí."
                                    )
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("scfg-reset-default")
                            .px(px(10.0))
                            .py(px(5.5))
                            .rounded(px(8.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                apply_shell_patch(
                                    &st_reset,
                                    json!({
                                        "sidebar_reveal_mode": "click",
                                        "sidebar_droplet_width": 20,
                                        "sidebar_droplet_height": 84,
                                        "sidebar_droplet_fullness": 35,
                                        "sidebar_droplet_color": "red",
                                        "sidebar_bubble_ttl_ms": 3000,
                                        "sidebar_bubble_timer_bar": false,
                                        "sidebar_droplet_y_ratio": 0.46
                                    }),
                                    Some(window),
                                    cx,
                                );
                            })
                            .child(t(lang, "Mặc định", "Reset")),
                    )
                    .child(
                        div()
                            .id("scfg-done-btn")
                            .px(px(16.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.accent)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_ink)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.accent2))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_close_done.update(cx, |this, cx| {
                                    this.sidebar_config_open = false;
                                    cx.notify();
                                });
                            })
                            .child(t(lang, "Xong", "Done")),
                    ),
            );

        div()
            .id("sidebar-config-overlay")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(pal.overlay)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                view_close_bg.update(cx, |this, cx| {
                    this.sidebar_config_open = false;
                    cx.notify();
                });
            })
            .child(card)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Tab 1: Chung (General)
    // -----------------------------------------------------------------------

    fn render_general_tab(
        &self,
        oled: Option<AnyElement>,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cur_lang = lang.code();
        let cur_theme = cfg.theme.clone();
        let cur_font_fam = cfg.font_family.clone();
        let cur_msg_layout = cfg.message_layout.clone();

        let st_th_dark = self.store.clone();
        let st_th_light = self.store.clone();
        let st_th_sys = self.store.clone();
        let st_layout_stream = self.store.clone();
        let st_layout_bubbles = self.store.clone();
        let st_wallpaper = self.store.clone();
        let st_lang_vi = self.store.clone();
        let st_lang_en = self.store.clone();
        let st_enter = self.store.clone();
        let st_noti = self.store.clone();
        let st_preview = self.store.clone();
        let st_focus = self.store.clone();
        let zoom_store = self.store.clone();
        let zoom_label = t(lang, "Tỷ lệ hiển thị", "App zoom");

        let appearance_group = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            // 1. Ngôn ngữ giao diện (Tiếng Việt / English)
            .child(grouped_seg_row(
                IconKind::Globe,
                t(lang, "Ngôn ngữ", "Language"),
                false,
                pal,
                None,
                vec![
                    seg_btn(
                        "set-lang-vi",
                        None,
                        "Tiếng Việt",
                        cur_lang == "vi",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_lang_vi,
                                json!({ "lang": "vi" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                    seg_btn(
                        "set-lang-en",
                        None,
                        "English",
                        cur_lang == "en",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_lang_en,
                                json!({ "lang": "en" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                ],
            ))
            // 2. Giao diện (Tối / Sáng / Hệ thống) kèm icon Moon / Sun / Monitor
            .child(grouped_seg_row(
                if cur_theme == "light" {
                    IconKind::Sun
                } else if cur_theme == "system" {
                    IconKind::Monitor
                } else {
                    IconKind::Moon
                },
                t(lang, "Giao diện", "Theme"),
                true,
                pal,
                oled,
                vec![
                    seg_btn(
                        "set-theme-dark",
                        Some(IconKind::Moon),
                        t(lang, "Tối", "Dark"),
                        cur_theme == "dark",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_th_dark,
                                json!({ "theme": "dark" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                    seg_btn(
                        "set-theme-light",
                        Some(IconKind::Sun),
                        t(lang, "Sáng", "Light"),
                        cur_theme == "light",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_th_light,
                                json!({ "theme": "light" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                    seg_btn(
                        "set-theme-system",
                        Some(IconKind::Monitor),
                        t(lang, "Hệ thống", "System"),
                        cur_theme == "system",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_th_sys,
                                json!({ "theme": "system" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                ],
            ))
            // 2b. Kiểu hiển thị tin nhắn (Luồng công việc Work Stream / Bong bóng gọn)
            .child(grouped_seg_row(
                IconKind::MessageBubble,
                t(lang, "Kiểu tin nhắn", "Message layout"),
                true,
                pal,
                None,
                vec![
                    seg_btn(
                        "set-layout-stream",
                        Some(IconKind::Inbox),
                        t(lang, "Luồng công việc", "Work stream"),
                        cur_msg_layout != "bubbles",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_layout_stream,
                                json!({ "message_layout": "stream" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                    seg_btn(
                        "set-layout-bubbles",
                        Some(IconKind::MessageBubble),
                        t(lang, "Bong bóng gọn", "Compact bubbles"),
                        cur_msg_layout == "bubbles",
                        pal,
                        move |window, cx| {
                            apply_shell_patch(
                                &st_layout_bubbles,
                                json!({ "message_layout": "bubbles" }),
                                Some(window),
                                cx,
                            );
                        },
                    ),
                ],
            ))
            // 3. Hình nền chung: 1 hàng chọn nhanh (Mặc định gạch chéo + 5 mẫu SVG) + nút Chi tiết
            .child({
                let (is_default, active_preset, is_custom, wall_busy) = {
                    let s = self.store.read(cx);
                    let w = &s.wallpaper;
                    (
                        w.common_is_default(),
                        w.common_preset(),
                        w.common_is_custom(),
                        w.common_busy() || !s.logged_in,
                    )
                };
                let st_def = self.store.clone();
                let def_tip = t(lang, "Mặc định", "Default");
                let mut wall_swatches = div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("set-wall-default")
                            .size(px(26.0))
                            .rounded(px(7.0))
                            .overflow_hidden()
                            .border_1()
                            .border_color(pal.border_strong)
                            .when(is_default, |d| {
                                d.border_2().border_color(pal.accent).p(px(1.5))
                            })
                            .tooltip(move |window, cx| Tooltip::new(def_tip).build(window, cx))
                            .when(!wall_busy && !is_default, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.border_color(pal.accent))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        crate::app::wallpaper::quick_set_common(&st_def, None, cx);
                                    })
                            })
                            .child(crate::ui::wallpaper::default_swatch_graphic(
                                if is_default { 4.5 } else { 6.0 },
                            )),
                    );

                for (i, preset) in crate::app::wallpaper::Preset::ALL.into_iter().enumerate() {
                    let selected = active_preset == Some(preset);
                    let tip = crate::ui::wallpaper::preset_title(preset, lang);
                    let st_p = self.store.clone();
                    wall_swatches = wall_swatches.child(
                        div()
                            .id(("set-wall-preset", i))
                            .size(px(26.0))
                            .rounded(px(7.0))
                            .overflow_hidden()
                            .border_1()
                            .border_color(pal.border_strong)
                            .when(selected, |d| {
                                d.border_2().border_color(pal.accent).p(px(1.5))
                            })
                            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                            .when(!wall_busy && !selected, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.border_color(pal.accent))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        crate::app::wallpaper::quick_set_common(
                                            &st_p,
                                            Some(preset),
                                            cx,
                                        );
                                    })
                            })
                            .child(
                                img(crate::ui::wallpaper::preset_thumb(i))
                                    .size_full()
                                    .rounded(px(if selected { 4.5 } else { 6.0 }))
                                    .object_fit(ObjectFit::Cover),
                            ),
                    );
                }

                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border)
                    .px(px(14.0))
                    .py(px(9.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .child(appearance_icon(IconKind::Image, pal))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(t(lang, "Hình nền", "Wallpaper")),
                            ),
                    )
                    .child(
                        div()
                            .w(px(282.0))
                            .max_w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(wall_swatches)
                            .child(
                                div()
                                    .id("set-wallpaper")
                                    .h(px(28.0))
                                    .px(px(8.5))
                                    .rounded(px(8.0))
                                    .bg(pal.surface2)
                                    .border_1()
                                    .border_color(if is_custom {
                                        pal.accent
                                    } else {
                                        pal.border
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(pal.surface3)
                                            .border_color(pal.border_strong)
                                            .text_color(pal.text)
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(t(
                                            lang,
                                            "Tuỳ chỉnh ảnh nền, độ đậm, độ sáng & làm mờ",
                                            "Customize image, opacity, brightness & blur",
                                        ))
                                        .build(window, cx)
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        crate::app::wallpaper::open(&st_wallpaper, None, cx);
                                    })
                                    .child(icon(IconKind::Settings, 13.0, pal.muted))
                                    .child(t(lang, "Chi tiết", "Details")),
                            ),
                    )
            })
            // 3. Phông chữ giao diện dạng Dropdown popup nổi gọn gàng (cùng bề rộng với nút chọn, không đẩy bố cục)
            .child({
                let font_choices = [
                    (
                        "system",
                        #[cfg(target_os = "windows")]
                        if lang.is_en() { "System (Segoe UI)" } else { "Hệ thống (Segoe UI)" },
                        #[cfg(target_os = "macos")]
                        if lang.is_en() { "System (SF Pro)" } else { "Hệ thống (SF Pro)" },
                        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                        if lang.is_en() { "System" } else { "Hệ thống" },
                    ),
                    ("inter", "Inter"),
                    ("be_vietnam_pro", "Be Vietnam Pro"),
                ];
                let custom = crate::ui::theme::custom_font::is_custom(&cur_font_fam);
                let active_key = if cur_font_fam.is_empty()
                    || (custom && crate::ui::theme::custom_font::family().is_none())
                {
                    "system"
                } else {
                    cur_font_fam.as_str()
                };
                let active_label = font_choices
                    .iter()
                    .find(|(k, _)| *k == active_key)
                    .map(|(_, l)| *l)
                    .unwrap_or(t(lang, "Hệ thống", "System"));
                let active_label = if custom && active_key != "system" {
                    crate::ui::theme::current_ui_font_family()
                } else {
                    SharedString::from(active_label)
                };
                let dd_open = self.font_dropdown_open;
                let view_toggle = cx.entity().clone();
                let view_out = cx.entity().clone();
                let dd_w = px(200.0);

                let mut dd_wrap = div()
                    .relative()
                    .w(dd_w)
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("set-font-dd-btn")
                            .w(dd_w)
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(if dd_open { pal.accent } else { pal.border })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(move |s| s.border_color(pal.accent))
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view_toggle.update(cx, |this, cx| {
                                    let just_closed = this
                                        .font_closed_at
                                        .is_some_and(|t0| t0.elapsed() < Duration::from_millis(180));
                                    this.font_closed_at = None;
                                    if just_closed && !this.font_dropdown_open {
                                        return;
                                    }
                                    this.font_dropdown_open = !this.font_dropdown_open;
                                    if this.font_dropdown_open {
                                        this.load_font_choices(cx);
                                    }
                                    cx.notify();
                                });
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .truncate()
                                    .child(active_label),
                            )
                            .child(icon(
                                if dd_open {
                                    IconKind::ChevronUp
                                } else {
                                    IconKind::ChevronDown
                                },
                                14.0,
                                pal.muted,
                            )),
                    );

                if dd_open {
                    let popup = div()
                        .id("set-font-dd-popup")
                        .occlude()
                        .w(dd_w)
                        .p(px(4.0))
                        .rounded(px(10.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border_strong)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down_out(move |_, _, cx| {
                            view_out.update(cx, |this, cx| {
                                if this.font_dropdown_open {
                                    this.font_dropdown_open = false;
                                    this.font_closed_at = Some(std::time::Instant::now());
                                    cx.notify();
                                }
                            });
                        });
                    let mut list = div()
                        .id("set-font-list")
                        .max_h(px(202.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(2.0));
                    let saved = self.font_picker.choices.as_deref().unwrap_or_default();
                    for (fkey, flabel) in font_choices.into_iter()
                        .chain(saved.iter().map(|c| (c.key.as_str(), c.name.as_str())))
                    {
                        let is_sel = active_key == fkey;
                        let fkey = fkey.to_owned();
                        let view_close = cx.entity().clone();
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("set-ff-opt-{fkey}")))
                                .flex_shrink_0()
                                .w_full()
                                .px(px(9.0))
                                .py(px(6.5))
                                .rounded(px(7.0))
                                .bg(if is_sel {
                                    pal.accent_soft
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.surface2))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_close.update(cx, |this, cx| this.select_font(Some(fkey.clone()), cx));
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.5))
                                        .font_weight(if is_sel {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if is_sel {
                                            pal.accent_fg
                                        } else {
                                            pal.text
                                        })
                                        .truncate()
                                        .child(flabel.to_owned()),
                                )
                                .when(is_sel, |d| {
                                    d.child(icon(IconKind::Check, 13.5, pal.accent_fg))
                                }),
                        );
                    }
                    let view_add = cx.entity();
                    let popup = popup.child(list).child(
                        div()
                            .border_t_1()
                            .border_color(pal.line_soft)
                            .pt(px(3.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("set-font-add")
                                    .rounded(px(7.0))
                                    .px(px(9.0))
                                    .py(px(6.5))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.surface2))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        view_add.update(cx, |this, cx| this.select_font(None, cx));
                                    })
                                    .child(icon(IconKind::Plus, 14.0, pal.muted))
                                    .child(t(lang, "Thêm phông chữ…", "Add font…")),
                            ),
                    );
                    dd_wrap = dd_wrap.child(picker_overlay(popup, px(34.0), 72));
                }

                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border)
                    .px(px(14.0))
                    .py(px(9.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .child(appearance_icon(IconKind::Sparkles, pal))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(t(lang, "Phông chữ", "Font")),
                            ),
                    )
                    .child(dd_wrap)
            })
            // 4. Màu chủ đạo (Primary) kèm chọn mã màu tuỳ chỉnh
            .child({
                let cur_pri_rgb = crate::ui::theme::parse_hex_rgb(&cfg.primary_color)
                    .unwrap_or(0x0b7cff);
                let cur_pri_hex = format!("#{cur_pri_rgb:06x}");
                let mut swatches = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0();
                for (hex_str, vi_name, en_name) in crate::ui::theme::PRIMARY_PRESETS {
                    let sw_rgb = crate::ui::theme::parse_hex_rgb(hex_str).unwrap_or(0x3b82f6);
                    let is_sel = sw_rgb == cur_pri_rgb
                        || (sw_rgb == 0x3b82f6 && cur_pri_rgb == 0x0b7cff);
                    let ink = crate::ui::theme::contrast_ink_for_rgb(sw_rgb);
                    let st_sw = self.store.clone();
                    let tip = if lang.is_en() { *en_name } else { *vi_name };
                    swatches = swatches.child(
                        div()
                            .id(SharedString::from(format!("set-pri-{sw_rgb:06x}")))
                            .size(px(20.0))
                            .rounded_full()
                            .bg(hex(sw_rgb))
                            .border_2()
                            .border_color(if is_sel {
                                pal.text
                            } else {
                                hexa(0xffffff, if pal.is_dark { 0.14 } else { 0.0 })
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                apply_shell_patch(
                                    &st_sw,
                                    json!({ "primary_color": *hex_str }),
                                    Some(window),
                                    cx,
                                );
                            })
                            .when(is_sel, |d| d.child(icon(IconKind::Check, 11.0, ink))),
                    );
                }

                let hex_open = self.primary_hex_open;
                let view_hex_btn = cx.entity().clone();
                let view_hex_out = cx.entity().clone();
                let view_hex_ok = cx.entity().clone();
                let cur_hex_init = cur_pri_hex.clone();
                let mut hex_wrap = div().relative().flex_shrink_0().child(
                    div()
                        .id("set-pri-hex-trigger")
                        .h(px(26.0))
                        .px(px(7.0))
                        .rounded(px(7.0))
                        .bg(if hex_open { pal.surface3 } else { pal.surface2 })
                        .border_1()
                        .border_color(if hex_open { pal.accent } else { pal.border })
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.surface3))
                        .tooltip(move |window, cx| {
                            Tooltip::new(t(lang, "Chọn màu tuỳ chỉnh", "Pick custom color"))
                                .build(window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let h_str = cur_hex_init.clone();
                            view_hex_btn.update(cx, |this, cx| {
                                let just_closed = this
                                    .hex_closed_at
                                    .is_some_and(|t0| t0.elapsed() < Duration::from_millis(180));
                                this.hex_closed_at = None;
                                if just_closed && !this.primary_hex_open {
                                    return;
                                }
                                this.primary_hex_open = !this.primary_hex_open;
                                this.picker_drag_sv = false;
                                this.picker_drag_hue = false;
                                if this.primary_hex_open {
                                    let (hh, ss, vv) = crate::ui::theme::rgb_to_hsv(cur_pri_rgb);
                                    this.picker_h = hh;
                                    this.picker_s = ss;
                                    this.picker_v = vv;
                                    this.primary_hex_input
                                        .update(cx, |inp, cx| inp.set_value(h_str, window, cx));
                                }
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .size(px(11.0))
                                .rounded(px(3.0))
                                .bg(hex(cur_pri_rgb))
                                .border_1()
                                .border_color(pal.border_strong),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text2)
                                .child(cur_pri_hex),
                        ),
                );
                if hex_open {
                    let sq_w = 216.0f32;
                    let sq_h = 144.0f32;
                    let hue_h = 14.0f32;
                    let pure_hue_rgb = crate::ui::theme::hsv_to_rgb(self.picker_h, 1.0, 1.0);
                    let picked_rgb =
                        crate::ui::theme::hsv_to_rgb(self.picker_h, self.picker_s, self.picker_v);
                    let picked_ink = crate::ui::theme::contrast_ink_for_rgb(picked_rgb);
                    let ret_x = (self.picker_s * sq_w - 6.5).clamp(-4.0, sq_w - 9.0);
                    let ret_y = ((1.0 - self.picker_v) * sq_h - 6.5).clamp(-4.0, sq_h - 9.0);
                    let hue_x = ((self.picker_h / 360.0) * sq_w - 7.0).clamp(0.0, sq_w - 14.0);

                    let sv_bounds_cap = self.sv_bounds.clone();
                    let hue_bounds_cap = self.hue_bounds.clone();
                    let view_sv_down = cx.entity().clone();
                    let view_hue_down = cx.entity().clone();
                    let view_pop_move = cx.entity().clone();
                    let view_pop_up = cx.entity().clone();
                    let view_pop_up_out = cx.entity().clone();

                    let sv_square = div()
                        .id("set-pri-sv-square")
                        .relative()
                        .w(px(sq_w))
                        .h(px(sq_h))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(pal.border_strong)
                        .cursor(gpui::CursorStyle::Crosshair)
                        .bg(linear_gradient(
                            90.0,
                            linear_color_stop(hex(0xffffff), 0.0),
                            linear_color_stop(hex(pure_hue_rgb), 1.0),
                        ))
                        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            view_sv_down.update(cx, |this, cx| {
                                this.picker_drag_sv = true;
                                this.picker_drag_hue = false;
                                this.update_sv_from_pos(pos, false, window, cx);
                            });
                        })
                        // Phủ đen dọc từ trong suốt -> đen tạo không gian HSV 2D chuẩn
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .bg(linear_gradient(
                                    180.0,
                                    linear_color_stop(hexa(0x000000, 0.0), 0.0),
                                    linear_color_stop(hex(0x000000), 1.0),
                                )),
                        )
                        // Ghi nhận chính xác toạ độ khung 2D để chọn/kéo đúng pixel
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    sv_bounds_cap.set(bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(sq_w))
                            .h(px(sq_h)),
                        )
                        // Tâm tròn chỉ màu đang chọn
                        .child(
                            div()
                                .absolute()
                                .left(px(ret_x))
                                .top(px(ret_y))
                                .size(px(13.0))
                                .rounded_full()
                                .bg(hex(picked_rgb))
                                .border_2()
                                .border_color(hex(0xffffff))
                                .shadow_md(),
                        );

                    let hue_seg = |a: u32, b: u32| {
                        div().flex_1().h_full().bg(linear_gradient(
                            90.0,
                            linear_color_stop(hex(a), 0.0),
                            linear_color_stop(hex(b), 1.0),
                        ))
                    };
                    let hue_bar = div()
                        .id("set-pri-hue-bar")
                        .relative()
                        .w(px(sq_w))
                        .h(px(hue_h))
                        .rounded_full()
                        .overflow_hidden()
                        .border_1()
                        .border_color(pal.border_strong)
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            view_hue_down.update(cx, |this, cx| {
                                this.picker_drag_hue = true;
                                this.picker_drag_sv = false;
                                this.update_hue_from_pos(pos, false, window, cx);
                            });
                        })
                        .child(hue_seg(0xff0000, 0xffff00))
                        .child(hue_seg(0xffff00, 0x00ff00))
                        .child(hue_seg(0x00ff00, 0x00ffff))
                        .child(hue_seg(0x00ffff, 0x0000ff))
                        .child(hue_seg(0x0000ff, 0xff00ff))
                        .child(hue_seg(0xff00ff, 0xff0000))
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    hue_bounds_cap.set(bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(sq_w))
                            .h(px(hue_h)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(hue_x))
                                .top(px(-0.5))
                                .size(px(14.0))
                                .rounded_full()
                                .bg(hex(pure_hue_rgb))
                                .border_2()
                                .border_color(hex(0xffffff))
                                .shadow_sm(),
                        );

                    let pop = div()
                        .id("set-pri-hex-popover")
                        .w(px(236.0))
                        .p(px(10.0))
                        .rounded(px(12.0))
                        .bg(pal.glass)
                        .border_1()
                        .border_color(pal.border_strong)
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap(px(9.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_move(move |ev: &gpui::MouseMoveEvent, window, cx| {
                            let pos = ev.position;
                            view_pop_move.update(cx, |this, cx| {
                                if this.picker_drag_sv {
                                    this.update_sv_from_pos(pos, false, window, cx);
                                } else if this.picker_drag_hue {
                                    this.update_hue_from_pos(pos, false, window, cx);
                                }
                            });
                        })
                        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                            view_pop_up.update(cx, |this, cx| {
                                if this.picker_drag_sv || this.picker_drag_hue {
                                    this.picker_drag_sv = false;
                                    this.picker_drag_hue = false;
                                    this.apply_picker_hsv_live(true, window, cx);
                                }
                            });
                        })
                        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                            view_pop_up_out.update(cx, |this, cx| {
                                if this.picker_drag_sv || this.picker_drag_hue {
                                    this.picker_drag_sv = false;
                                    this.picker_drag_hue = false;
                                    this.apply_picker_hsv_live(true, window, cx);
                                }
                            });
                        })
                        .on_mouse_down_out(move |_, window, cx| {
                            view_hex_out.update(cx, |this, cx| {
                                if this.primary_hex_open {
                                    let was_drag = this.picker_drag_sv || this.picker_drag_hue;
                                    this.picker_drag_sv = false;
                                    this.picker_drag_hue = false;
                                    if was_drag {
                                        this.apply_picker_hsv_live(true, window, cx);
                                    }
                                    this.primary_hex_open = false;
                                    this.hex_closed_at = Some(std::time::Instant::now());
                                    cx.notify();
                                }
                            });
                        })
                        .child(sv_square)
                        .child(hue_bar)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .w(px(28.0))
                                        .h(px(26.0))
                                        .rounded(px(6.5))
                                        .bg(hex(picked_rgb))
                                        .border_1()
                                        .border_color(pal.border_strong)
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(picked_ink)
                                        .child("Aa"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.primary_hex_input).small()),
                                )
                                .child(
                                    div()
                                        .id("set-pri-hex-apply")
                                        .px(px(9.0))
                                        .h(px(26.0))
                                        .rounded(px(6.5))
                                        .bg(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_ink)
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            view_hex_ok.update(cx, |this, cx| {
                                                this.commit_primary_hex(window, cx);
                                            });
                                        })
                                        .child(t(lang, "Xong", "Done")),
                                ),
                        );
                    hex_wrap = hex_wrap.child(picker_overlay(pop, px(30.0), 74));
                }

                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border)
                    .px(px(14.0))
                    .py(px(9.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .child(appearance_icon(IconKind::Star, pal))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(t(lang, "Màu chủ đạo", "Primary color")),
                            ),
                    )
                    .child(
                        div()
                            .w(px(APPEARANCE_CONTROL_WIDTH))
                            .max_w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(swatches)
                            .child(hex_wrap),
                    )
            })
            // 5. Tỷ lệ hiển thị (đặt dưới các thiết lập giao diện dùng hằng ngày)
            .child(appearance_row(
                IconKind::ZoomIn,
                zoom_label,
                true,
                pal,
                div().child(SteppedSlider {
                    id: "set-ui-zoom".into(),
                    label: zoom_label,
                    inline: true,
                    percent_input_max: Some(window_state::ShellSettings::MAX_ZOOM),
                    scale: Scale::Progressive,
                    steps: window_state::ShellSettings::ZOOM_STEPS,
                    value: cfg.ui_zoom,
                    default: window_state::ShellSettings::DEFAULT_ZOOM,
                    format: |value, _| format!("{value}%"),
                    // Keep the track stationary while dragging. Apply the scale on release.
                    release_only: true,
                    disabled: false,
                    pal,
                    lang,
                    on_change: Rc::new(move |value, cx| zoom::set_percent(&zoom_store, value, cx)),
                }),
            ))
            // 6. Ẩn danh sách chat: 2 chế độ trên 1 dòng + nút Chi tiết mở popup cấu hình riêng
            .child({
                let cur_mode = cfg.sidebar_reveal_mode.as_str();
                let st_sb_click = self.store.clone();
                let st_sb_hover = self.store.clone();
                let view_open_cfg = cx.entity().clone();
                let pill_bg = pal.control_track;
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border)
                    .px(px(14.0))
                    .py(px(9.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .child(appearance_icon(IconKind::ChevronLeft, pal))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(t(lang, "Ẩn danh sách chat", "Sidebar collapse")),
                            ),
                    )
                    .child(
                        div()
                            .w(px(APPEARANCE_CONTROL_WIDTH))
                            .max_w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(pill_bg)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(seg_btn(
                                        "set-sb-click",
                                        None,
                                        t(lang, "Bấm", "Click"),
                                        cur_mode != "hover",
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_sb_click,
                                                json!({ "sidebar_reveal_mode": "click" }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(seg_btn(
                                        "set-sb-hover",
                                        None,
                                        t(lang, "Rê mép", "Hover"),
                                        cur_mode == "hover",
                                        pal,
                                        move |window, cx| {
                                            apply_shell_patch(
                                                &st_sb_hover,
                                                json!({ "sidebar_reveal_mode": "hover" }),
                                                Some(window),
                                                cx,
                                            );
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("set-sb-detail-btn")
                                    .h(px(32.0))
                                    .px(px(9.0))
                                    .rounded(px(8.5))
                                    .bg(pal.surface2)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(pal.surface3)
                                            .border_color(pal.border_strong)
                                            .text_color(pal.text)
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(t(
                                            lang,
                                            "Tuỳ chỉnh giọt nước & bubble thông báo",
                                            "Configure droplet & floating bubbles",
                                        ))
                                        .build(window, cx)
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        view_open_cfg.update(cx, |this, cx| {
                                            this.sidebar_config_open = true;
                                            cx.notify();
                                        });
                                    })
                                    .child(icon(IconKind::Settings, 13.0, pal.muted))
                                    .child(t(lang, "Chi tiết", "Details")),
                            ),
                    )
            });

        let messaging_group = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(grouped_toggle_row(
                "set-send-enter",
                IconKind::Send,
                t(lang, "Nhấn Enter để gửi tin nhắn", "Press Enter to send"),
                if cfg.send_on_enter {
                    t(
                        lang,
                        "Enter gửi · Shift+Enter xuống dòng",
                        "Enter sends · Shift+Enter new line",
                    )
                } else {
                    t(
                        lang,
                        "Ctrl+Enter gửi · Enter xuống dòng",
                        "Ctrl+Enter sends · Enter new line",
                    )
                },
                cfg.send_on_enter,
                false,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_enter, json!({ "send_on_enter": v }), Some(window), cx);
                },
            ))
            .child(grouped_toggle_row(
                "set-notifications",
                IconKind::Bell,
                t(lang, "Thông báo desktop", "Desktop notifications"),
                t(
                    lang,
                    "Hiển thị thông báo hệ thống khi có tin nhắn mới",
                    "Show system notifications for incoming messages",
                ),
                cfg.notifications,
                false,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_noti, json!({ "notifications": v }), Some(window), cx);
                },
            ))
            .child(grouped_toggle_row(
                "set-notify-hide",
                IconKind::EyeOff,
                t(lang, "Ẩn nội dung trên thông báo", "Hide message preview"),
                t(
                    lang,
                    "Chỉ hiện tên người gửi để bảo mật màn hình",
                    "Show sender name only for screen privacy",
                ),
                cfg.notify_hide_preview,
                !cfg.notifications,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_preview,
                        json!({ "notify_hide_preview": v }),
                        Some(window),
                        cx,
                    );
                },
            ))
            .child(grouped_toggle_row(
                "set-notify-focus",
                IconKind::Chat,
                t(
                    lang,
                    "Thông báo cả khi đang mở cửa sổ",
                    "Notify while window is focused",
                ),
                t(
                    lang,
                    "Vẫn bắn thông báo khi Zelo đang hiện phía trước",
                    "Send alerts even when Zelo is in foreground",
                ),
                cfg.notify_when_focused,
                !cfg.notifications,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_focus,
                        json!({ "notify_when_focused": v }),
                        Some(window),
                        cx,
                    );
                },
            ));

        let _ = is_wide;
        let profile_count = self.store.read(cx).profiles.len().max(1);

        let downloads_row = {
            let eff_dir = window_state::effective_download_dir();
            let eff_str = eff_dir.to_string_lossy().to_string();
            let is_custom = !cfg.download_dir.trim().is_empty();
            let st_pick = self.store.clone();
            let st_rst = self.store.clone();
            let st_stor = self.store.clone();
            let title_pick = t(
                lang,
                "Chọn thư mục tải xuống mặc định",
                "Choose default download folder",
            )
            .to_string();
            div()
                .w_full()
                .px(px(14.0))
                .py(px(11.0))
                .flex()
                .flex_col()
                .gap(px(9.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .child(
                            div()
                                .w(px(18.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .child(icon(IconKind::Folder, 15.5, pal.muted)),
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
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(t(
                                            lang,
                                            "Thư mục tải xuống mặc định",
                                            "Default download folder",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(pal.muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(eff_str),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .pl(px(29.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("set-dl-pick")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(7.0))
                                .bg(pal.surface2)
                                .border_1()
                                .border_color(pal.border)
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .cursor_pointer()
                                .hover(move |s| {
                                    s.bg(pal.surface3).border_color(pal.border_strong)
                                })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let st = st_pick.clone();
                                    let title = title_pick.clone();
                                    let init = eff_dir.clone();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        let picked = crate::app::spawn_bg(async move {
                                            crate::app::pick_folder_native(&title, Some(&init))
                                                .await
                                        })
                                        .await
                                        .ok()
                                        .flatten();
                                        if let Some(dir) = picked {
                                            cx.update(|cx| {
                                                apply_shell_patch(
                                                    &st,
                                                    json!({ "download_dir": dir }),
                                                    None,
                                                    cx,
                                                );
                                            });
                                        }
                                    })
                                    .detach();
                                })
                                .child(icon(IconKind::Folder, 13.0, pal.muted))
                                .child(t(lang, "Chọn thư mục", "Choose folder")),
                        )
                        .when(is_custom, |el| {
                            el.child(
                                div()
                                    .id("set-dl-reset")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .rounded(px(7.0))
                                    .bg(pal.surface2)
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(pal.surface3).border_color(pal.border_strong)
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        apply_shell_patch(
                                            &st_rst,
                                            json!({ "download_dir": "" }),
                                            Some(window),
                                            cx,
                                        );
                                    })
                                    .child(icon(IconKind::Refresh, 12.5, pal.muted))
                                    .child(t(lang, "Mặc định", "Reset")),
                            )
                        })
                        .child(
                            div()
                                .id("set-open-storage")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(7.0))
                                .bg(pal.surface2)
                                .border_1()
                                .border_color(pal.border)
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .cursor_pointer()
                                .hover(move |s| {
                                    s.bg(pal.surface3).border_color(pal.border_strong)
                                })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    st_stor.update(cx, |s, cx| {
                                        s.settings_open = false;
                                        s.storage_modal_open = true;
                                        cx.notify();
                                    });
                                })
                                .child(icon(IconKind::PieChart, 13.0, pal.muted))
                                .child(t(lang, "Dung lượng", "Storage")),
                        ),
                )
        };

        // Nút Đồng bộ tin nhắn từ điện thoại (#198): luôn chủ động đồng bộ lại được.
        let st_sync = self.store.clone();
        let sync_row = div()
            .id("set-sync-from-phone")
            .w_full()
            .px(px(14.0))
            .py(px(10.5))
            .border_t_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(11.0))
            .cursor_pointer()
            .hover(move |s| s.bg(pal.surface2))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                st_sync.update(cx, |s, cx| {
                    s.settings_open = false;
                    s.sync_open = true;
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Sync, 15.5, pal.muted)),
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
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(lang, "Đồng bộ tin nhắn từ điện thoại", "Sync messages from phone")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Kéo lại lịch sử tin nhắn từ điện thoại bất cứ lúc nào",
                                "Pull message history from your phone any time",
                            )),
                    ),
            )
            .child(icon(IconKind::ChevronRight, 14.5, pal.muted));

        // Lối tắt Đa hồ sơ tài khoản (2-3 tài khoản) -> chuyển thẳng sang tab Hệ thống.
        let profiles_shortcut_row = div()
            .id("set-gen-goto-profiles")
            .w_full()
            .px(px(14.0))
            .py(px(10.5))
            .border_t_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(11.0))
            .cursor_pointer()
            .hover(move |s| s.bg(pal.surface2))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.select_tab(SettingsTab::System, cx);
            }))
            .child(
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Users, 15.5, pal.muted)),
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
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(
                                lang,
                                "Đa hồ sơ tài khoản (2–3 tài khoản)",
                                "Multi-Profile Accounts (2–3 accounts)",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Chạy song song các tài khoản cá nhân và công việc tách biệt hoàn toàn",
                                "Run personal and work accounts side by side in isolated sandboxes",
                            )),
                    ),
            )
            .child(pill_badge(
                format!("{profile_count}/{}", zalo_app::profile::MAX_PROFILES),
                pal.surface2,
                pal.muted,
            ))
            .child(icon(IconKind::ChevronRight, 14.5, pal.muted));

        // Lối tắt Sao lưu & Khôi phục mã hoá (.zelo-backup) -> mở thẳng modal Backup.
        let st_gen_backup = self.store.clone();
        let backup_shortcut_row = div()
            .id("set-gen-open-backup")
            .w_full()
            .px(px(14.0))
            .py(px(10.5))
            .border_t_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(11.0))
            .cursor_pointer()
            .hover(move |s| s.bg(pal.surface2))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                st_gen_backup.update(cx, |s, cx| {
                    s.settings_open = false;
                    s.backup_error = None;
                    s.backup_result = None;
                    s.backup_restore_report = None;
                    s.backup_modal_open = true;
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Cloud, 15.5, pal.muted)),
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
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(
                                lang,
                                "Sao lưu & Khôi phục mã hoá (.zelo-backup)",
                                "Encrypted Backup & Restore (.zelo-backup)",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Đóng gói và khôi phục dữ liệu cục bộ bằng AES-256-GCM + Argon2id",
                                "Archive and merge-restore local data with AES-256-GCM + Argon2id",
                            )),
                    ),
            )
            .child(icon(IconKind::ChevronRight, 14.5, pal.muted));

        let storage_backup_group = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(downloads_row)
            .child(sync_row)
            .child(profiles_shortcut_row)
            .child(backup_shortcut_row);

        // Bố cục 1 cột biên tập chuẩn Linear / macOS Sequoia System Settings (max_w 680px).
        div()
            .w_full()
            .max_w(px(680.0))
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(section_title(t(lang, "Giao diện", "Appearance"), pal))
                    .child(appearance_group),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(section_title(
                        t(lang, "Soạn thảo & thông báo", "Messaging & notifications"),
                        pal,
                    ))
                    .child(messaging_group),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(section_title(
                        t(
                            lang,
                            "Lưu trữ, sao lưu & đa hồ sơ",
                            "Storage, backup & multi-profile",
                        ),
                        pal,
                    ))
                    .child(storage_backup_group),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Tab 2: Riêng tư (Privacy)
    // -----------------------------------------------------------------------

    fn render_privacy_tab(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        _hidden_pin_count: usize,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = cfg.privacy_count();
        let status_text = if count > 0 {
            if lang.is_en() {
                format!("{count}/3 privacy shields active across all conversations")
            } else {
                format!("Đang bật {count}/3 lớp bảo vệ riêng tư trên toàn bộ cuộc trò chuyện")
            }
        } else {
            t(
                lang,
                "Chế độ mặc định — các trạng thái Đang nhập / Đã nhận / Đã xem được gửi bình thường",
                "Default mode — Typing / Delivered / Seen statuses are sent normally",
            )
            .to_string()
        };

        let st_typing = self.store.clone();
        let st_deliv = self.store.clone();
        let st_seen = self.store.clone();

        let pin_row = {
            use crate::app::app_lock::IdleTimer;
            const AUTO_LOCK_STEPS: &[i16] = &[1, 5, 15, 30];

            let lock = &self.store.read(cx).app_lock;
            let timer = lock.timer;
            let enabled = lock.enabled;
            let busy = lock.busy;
            let pin_store = self.store.clone();
            let pin_header_store = self.store.clone();
            let timer_store = self.store.clone();
            let status_pill = div()
                .px(px(7.0))
                .py(px(2.5))
                .rounded_full()
                .bg(if enabled {
                    hexa(0x22c55e, if pal.is_dark { 0.16 } else { 0.12 })
                } else {
                    pal.surface3
                })
                .border_1()
                .border_color(if enabled {
                    hexa(0x22c55e, 0.35)
                } else {
                    pal.border
                })
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .flex_shrink_0()
                .text_color(if enabled { pal.green } else { pal.muted })
                .child(if enabled {
                    t(lang, "Đang bật", "On")
                } else {
                    t(lang, "Đang tắt", "Off")
                });
            let desc = if enabled {
                t(
                    lang,
                    "Ứng dụng khoá bằng mã PIN khi mở lại hoặc sau thời gian nhàn rỗi.",
                    "Locks with a PIN on reopen or after inactivity.",
                )
            } else {
                t(
                    lang,
                    "Bảo vệ Zelo bằng mã PIN, lưu cục bộ trên thiết bị này.",
                    "Protect Zelo with a PIN stored locally on this device.",
                )
            };
            let icon_badge = |kind: IconKind, _size: f32| {
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(kind, 16.0, pal.muted))
            };
            let mut card = div()
                .w_full()
                .rounded(px(14.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("app-pin-header")
                        .w_full()
                        .px(px(14.0))
                        .py(px(12.0))
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .when(!busy, |d| {
                            d.cursor_pointer().on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                super::app_lock::configure(&pin_header_store, cx);
                            })
                        })
                        .child(icon_badge(IconKind::Lock, 34.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text)
                                                .child(t(lang, "Khoá ứng dụng", "App lock")),
                                        )
                                        .child(status_pill),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(pal.muted)
                                        .whitespace_normal()
                                        .child(desc),
                                ),
                        )
                        .child(studio_switch(
                            ElementId::Name(SharedString::from("app-pin-sw")),
                            enabled,
                            busy,
                            pal,
                            move |_, _, cx| super::app_lock::configure(&pin_store, cx),
                        )),
                );
            if enabled {
                let timer_row_store = self.store.clone();
                card = card.child(
                    div()
                        .id("app-auto-lock-row")
                        .w_full()
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(pal.line_soft)
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .when(!busy, |d| {
                            d.cursor_pointer().on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                super::app_lock::set_timer(
                                    &timer_row_store,
                                    IdleTimer {
                                        enabled: !timer.enabled,
                                        ..timer
                                    },
                                    cx,
                                );
                            })
                        })
                        .child(icon_badge(IconKind::Clock, 30.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .child(t(lang, "Tự khoá", "Auto-lock")),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(pal.muted)
                                        .child(t(
                                            lang,
                                            "Khoá khi không thao tác trong Zelo",
                                            "Lock after inactivity in Zelo",
                                        )),
                                ),
                        )
                        .child(studio_switch(
                            ElementId::Name(SharedString::from("app-auto-lock-sw")),
                            timer.enabled,
                            busy,
                            pal,
                            move |enabled, _, cx| {
                                super::app_lock::set_timer(
                                    &timer_store,
                                    IdleTimer { enabled, ..timer },
                                    cx,
                                );
                            },
                        )),
                );
                if timer.enabled {
                    let st_idle = self.store.clone();
                    let idle_lbl = t(lang, "Tự khoá sau", "Auto-lock after");
                    card = card.child(
                        div()
                            .w_full()
                            .px(px(14.0))
                            .py(px(8.0))
                            .border_t_1()
                            .border_color(pal.line_soft)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.muted)
                                    .child(idle_lbl),
                            )
                            .child(
                                div()
                                    .w(px(248.0))
                                    .max_w_full()
                                    .flex_shrink_0()
                                    .child(SteppedSlider {
                                        id: "pin-idle-slider".into(),
                                        label: idle_lbl,
                                        inline: true,
                                        percent_input_max: None,
                                        scale: Scale::Uniform,
                                        steps: AUTO_LOCK_STEPS,
                                        value: timer.minutes as i16,
                                        default: IdleTimer::default().minutes as i16,
                                        format: |v, lang| {
                                            if lang.is_en() {
                                                format!("{v}m")
                                            } else {
                                                format!("{v}p")
                                            }
                                        },
                                        release_only: false,
                                        disabled: busy,
                                        pal,
                                        lang,
                                        on_change: Rc::new(move |minutes, cx| {
                                            super::app_lock::set_timer(
                                                &st_idle,
                                                IdleTimer {
                                                    minutes: minutes.max(1) as u8,
                                                    ..timer
                                                },
                                                cx,
                                            );
                                        }),
                                    }),
                            ),
                    );
                }
            }
            let lock_key =
                hotkeys::format_combo_display(&cfg.hotkeys.lock_app, cfg!(target_os = "macos"));
            let hint = if enabled {
                if lang.is_en() {
                    format!("Press {lock_key} to lock now · PIN stays on this device")
                } else {
                    format!("Nhấn {lock_key} để khoá ngay · PIN chỉ lưu trên thiết bị này")
                }
            } else if lang.is_en() {
                format!("Press {lock_key} to set up a PIN quickly")
            } else {
                format!("Nhấn {lock_key} để tạo PIN nhanh")
            };
            card = card.child(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(pal.line_soft)
                    .bg(if pal.is_dark {
                        hexa(0xffffff, 0.025)
                    } else {
                        pal.surface2
                    })
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(icon(IconKind::Shield, 12.0, pal.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .text_color(pal.muted)
                            .child(hint),
                    ),
            );
            card.into_any_element()
        };

        let info_note = div()
            .w_full()
            .overflow_hidden()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(10.0))
            .bg(hexa(pal.accent_rgb, if pal.is_dark { 0.07 } else { 0.06 }))
            .border_1()
            .border_color(hexa(pal.accent_rgb, 0.20))
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .mt(px(1.0))
                    .flex_shrink_0()
                    .child(icon(IconKind::Info, 15.0, pal.accent_fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .text_color(pal.text2)
                    .child(t(
                        lang,
                        "Các tuỳ chọn trên chỉ áp dụng cục bộ trong Zelo trên máy tính, không đổi cài đặt Zalo điện thoại.",
                        "The shields above apply locally inside Zelo on desktop without modifying your Zalo mobile settings.",
                    )),
            );

        let account_seen_toggle = {
            let view_toggle = cx.entity();
            let acct_seen_on = self.account_display_seen.unwrap_or(cfg.account_display_seen);
            toggle_row(
                "set-account-display-seen",
                IconKind::CheckDouble,
                t(lang, "Hiển thị trạng thái \"Đã xem\"", "Show \"Seen\" status"),
                t(
                    lang,
                    "Để đồng bộ trạng thái đã xem với đối phương",
                    "Sync read status with the other person",
                ),
                acct_seen_on,
                self.account_seen_saving,
                pal,
                move |v, _window, cx| {
                    view_toggle.update(cx, |this, cx| {
                        this.toggle_account_display_seen(v, cx);
                    });
                },
            )
        };

        let status_strip = div()
            .w_full()
            .overflow_hidden()
            .px(px(13.0))
            .py(px(10.0))
            .rounded(px(11.0))
            .bg(if count > 0 {
                hexa(0x22c55e, if pal.is_dark { 0.11 } else { 0.10 })
            } else {
                pal.surface
            })
            .border_1()
            .border_color(if count > 0 {
                hexa(0x22c55e, 0.30)
            } else {
                pal.border
            })
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(
                div()
                    .size(px(8.0))
                    .rounded_full()
                    .bg(if count > 0 { pal.green } else { pal.faint })
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .text_color(if count > 0 { pal.green } else { pal.muted })
                    .child(status_text),
            );

        let shields_col = div()
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(section_title(
                t(
                    lang,
                    "Lớp bảo vệ trạng thái hoạt động",
                    "Activity privacy shields",
                ),
                pal,
            ))
            .child(toggle_row(
                "set-hide-typing",
                IconKind::Chat,
                t(lang, "Ẩn trạng thái đang soạn tin", "Hide typing indicator"),
                t(
                    lang,
                    "Người bên kia sẽ không thấy hiệu ứng \"Đang nhập…\" khi bạn gõ phím",
                    "Others won't see \"Typing…\" while you compose a message",
                ),
                cfg.hide_typing,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_typing, json!({ "hide_typing": v }), Some(window), cx);
                },
            ))
            .child(toggle_row(
                "set-hide-delivered",
                IconKind::Check,
                t(lang, "Ẩn trạng thái đã nhận tin", "Hide delivered receipts"),
                t(
                    lang,
                    "Chặn gửi tín hiệu \"Đã nhận\" tự động về máy của người gửi",
                    "Block automatic \"Delivered\" receipts from being sent",
                ),
                cfg.hide_delivered,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_deliv,
                        json!({ "hide_delivered": v }),
                        Some(window),
                        cx,
                    );
                },
            ))
            .child(toggle_row(
                "set-hide-seen",
                IconKind::EyeOff,
                t(lang, "Ẩn trạng thái đã xem", "Hide read receipts"),
                t(
                    lang,
                    "Đọc tin nhắn thoải mái mà không hiển thị \"Đã xem\" cho đối phương",
                    "Read messages freely without sending \"Seen\" receipts",
                ),
                cfg.hide_seen,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_seen, json!({ "hide_seen": v }), Some(window), cx);
                },
            ))
            .child(account_seen_toggle);

        if is_wide {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(9.0))
                        .child(pin_row)
                        .child(status_strip)
                        .child(info_note),
                )
                .child(div().flex_1().min_w(px(0.0)).child(shields_col))
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(9.0))
                .child(pin_row)
                .child(shields_col)
                .child(info_note)
                .child(status_strip)
                .into_any_element()
        }
    }

#[allow(clippy::too_many_arguments)]
    fn sound_list_rows(
        &self,
        sub: usize,
        list: Vec<sound::SoundItem>,
        current_file: String,
        dir: &std::path::Path,
        lang: Lang,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::with_capacity(list.len());
        for (idx, item) in list.into_iter().enumerate() {
            let is_selected = current_file == item.file;
            let preview_file = if item.file.is_empty() {
                "ringtone-marimba.mp3".to_string()
            } else {
                item.file.clone()
            };
            let preview_key = format!("{sub}:{preview_file}");
            let is_playing = self.playing_file.as_deref() == Some(preview_key.as_str());
            let path = dir.join(&preview_file);
            let file_val = item.file.clone();
            let key_name = if sub == 0 { "ringtone" } else { "noti_sound" };
            let st_pick = self.store.clone();

            let on_play = cx.listener(move |this, _, _, cx| {
                this.toggle_sound_preview(preview_key.clone(), path.clone(), cx);
            });

            let (row_bg, row_border) = if is_playing {
                (pal.accent_soft, hexa(pal.accent_rgb, 0.55))
            } else if is_selected {
                (
                    hexa(0x22c55e, if pal.is_dark { 0.16 } else { 0.11 }),
                    hexa(0x22c55e, 0.62),
                )
            } else {
                (pal.surface, pal.border)
            };

            let right_el: AnyElement = if is_selected {
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded_full()
                    .bg(hexa(0x22c55e, if pal.is_dark { 0.22 } else { 0.16 }))
                    .border_1()
                    .border_color(hexa(0x22c55e, 0.55))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.green)
                    .child(icon(IconKind::Check, 11.5, pal.green))
                    .child(t(lang, "Đang dùng", "In use"))
                    .into_any_element()
            } else {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "set-snd-pick-{sub}-{idx}"
                    ))))
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded_full()
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent_soft).text_color(pal.accent_fg))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        apply_shell_patch(
                            &st_pick,
                            json!({ key_name: &file_val }),
                            Some(window),
                            cx,
                        );
                    })
                    .child(t(lang, "Chọn", "Select"))
                    .into_any_element()
            };

            let mut row = div()
                .w_full()
                .px(px(11.0))
                .py(px(8.0))
                .rounded(px(11.0))
                .bg(row_bg)
                .border_1()
                .border_color(row_border)
                .flex()
                .items_center()
                .gap(px(10.0))
                .when(is_selected, |d| {
                    d.child(
                        div()
                            .w(px(3.5))
                            .h(px(22.0))
                            .rounded_full()
                            .bg(pal.green)
                            .flex_shrink_0(),
                    )
                })
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "set-snd-play-{sub}-{idx}"
                        ))))
                        .size(px(28.0))
                        .rounded_full()
                        .bg(if is_playing { pal.accent } else { pal.surface2 })
                        .border_1()
                        .border_color(if is_playing { pal.accent2 } else { pal.border })
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(if is_playing {
                                pal.accent2
                            } else {
                                pal.accent_soft
                            })
                        })
                        .on_click(on_play)
                        .child(icon(
                            if is_playing {
                                IconKind::Pause
                            } else {
                                IconKind::Play
                            },
                            12.0,
                            if is_playing {
                                pal.accent_ink
                            } else {
                                pal.text2
                            },
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(13.0))
                        .font_weight(if is_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(pal.text)
                        .truncate()
                        .child(item.name),
                );

            if is_playing {
                row = row.child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(2.0))
                        .h(px(14.0))
                        .px(px(3.0))
                        .child(div().w(px(3.0)).h(px(7.0)).rounded(px(2.0)).bg(pal.accent2))
                        .child(div().w(px(3.0)).h(px(14.0)).rounded(px(2.0)).bg(pal.accent2))
                        .child(div().w(px(3.0)).h(px(10.0)).rounded(px(2.0)).bg(pal.accent2))
                        .child(div().w(px(3.0)).h(px(12.0)).rounded(px(2.0)).bg(pal.accent2)),
                );
            }

            rows.push(row.child(right_el).into_any_element());
        }
        rows
    }

    pub(super) fn trigger_sound_focus_scroll(&mut self, cx: &mut Context<Self>) {
        self.sound_focus_pending = true;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Tab 3: Âm thanh (Sound)
    // -----------------------------------------------------------------------

    fn render_sound_tab(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.audio_call_section == 0 {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(self.audio_call_segmented(lang, pal, cx))
                .child(self.render_audio_call_section(lang, cfg, pal, is_wide, cx))
                .into_any_element();
        }
        let dir = sound::sounds_dir();
        let entries = sound::list_dir_names(&dir);
        let mut ringtones = sound::list_by_prefix(&entries, "ringtone-");
        ringtones.insert(
            0,
            sound::SoundItem {
                file: String::new(),
                name: t(lang, "Mặc định (Marimba)", "Default (Marimba)").into(),
            },
        );
        let mut notis: Vec<sound::SoundItem> = sound::list_by_prefix(&entries, "noti-")
            .into_iter()
            .filter(|i| i.file != sound::PLACEHOLDER_FILE)
            .collect();
        if notis.is_empty() {
            notis.push(sound::SoundItem {
                file: sound::PLACEHOLDER_FILE.to_string(),
                name: t(lang, "Mặc định (Ding)", "Default (Ding)").into(),
            });
        }
        let ring_count = ringtones.len();
        let noti_count = notis.len();
        let effective_ringtone = resolve_effective_sound_file(&cfg.ringtone, &ringtones, "");
        let resolved_noti_fallback = sound::resolve_notification_sound(&dir, cfg)
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
            .unwrap_or_default();
        let effective_noti =
            resolve_effective_sound_file(&cfg.noti_sound, &notis, &resolved_noti_fallback);
        let active_ring_idx = ringtones
            .iter()
            .position(|i| i.file == effective_ringtone)
            .unwrap_or(0);
        let active_noti_idx = notis
            .iter()
            .position(|i| i.file == effective_noti)
            .unwrap_or(0);
        let active_ring_name = ringtones
            .get(active_ring_idx)
            .map(|i| i.name.clone())
            .unwrap_or_default();
        let active_noti_name = notis
            .get(active_noti_idx)
            .map(|i| i.name.clone())
            .unwrap_or_default();
        let sub = self.sound_sub;

        // Khi vừa mở phân mục Nhạc chuông & Thông báo (hoặc đổi sub-tab), tự cuộn ngay
        // tới đúng dòng đang chọn sau 1 nhịp layout để người dùng thấy rõ ngay lập tức.
        if self.sound_focus_pending {
            let ring_h = self.sound_ring_scroll.clone();
            let noti_h = self.sound_noti_scroll.clone();
            let body_h = self.body_scroll.clone();
            let narrow_idx = if sub == 0 {
                active_ring_idx
            } else {
                active_noti_idx
            };
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(24))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if !view.sound_focus_pending {
                        return;
                    }
                    view.sound_focus_pending = false;
                    if view.tab == SettingsTab::Sound && view.audio_call_section == 1 {
                        if is_wide {
                            ring_h.scroll_to_item(active_ring_idx);
                            noti_h.scroll_to_item(active_noti_idx);
                        } else {
                            let target_y = -((narrow_idx as f32 * 52.0).max(0.0));
                            body_h.set_offset(gpui::point(px(0.0), px(target_y)));
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        let st_sound_master = self.store.clone();
        let master_toggle = toggle_row(
            "set-sound-master",
            IconKind::Volume,
            t(
                lang,
                "Bật âm báo tin nhắn & nhạc chuông cuộc gọi",
                "Enable message alerts & call ringtones",
            ),
            t(
                lang,
                "Phát âm thanh khi có tin nhắn mới hoặc cuộc gọi đến",
                "Play audio for incoming messages and calls",
            ),
            cfg.sound,
            false,
            pal,
            move |v, window, cx| {
                apply_shell_patch(&st_sound_master, json!({ "sound": v }), Some(window), cx);
            },
        );

        if is_wide {
            let ring_rows = self.sound_list_rows(
                0,
                ringtones,
                effective_ringtone.clone(),
                &dir,
                lang,
                pal,
                cx,
            );
            let noti_rows = self.sound_list_rows(
                1,
                notis,
                effective_noti.clone(),
                &dir,
                lang,
                pal,
                cx,
            );
            return div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .w_full()
                        .child(self.audio_call_segmented(lang, pal, cx)),
                )
                .child(div().flex_shrink_0().w_full().child(master_toggle))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(16.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .child(section_title(
                                            t(lang, "Nhạc chuông", "Ringtones"),
                                            pal,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .when(!active_ring_name.is_empty(), |d| {
                                                    d.child(pill_badge(
                                                        active_ring_name.clone(),
                                                        hexa(0x22c55e, if pal.is_dark { 0.18 } else { 0.12 }),
                                                        pal.green,
                                                    ))
                                                })
                                                .child(pill_badge(
                                                    ring_count.to_string(),
                                                    pal.surface3,
                                                    pal.muted,
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .id("set-sound-ring-scroll")
                                                .flex_1()
                                                .min_h_0()
                                                .w_full()
                                                .overflow_y_scroll()
                                                .track_scroll(&self.sound_ring_scroll)
                                                .pr(px(8.0))
                                                .pb(px(6.0))
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .children(ring_rows),
                                        )
                                        .child(vertical_scrollbar(
                                            "set-sound-ring-scrollbar",
                                            &self.sound_ring_scroll,
                                            pal,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .child(section_title(
                                            t(lang, "Âm thanh thông báo", "Notification sounds"),
                                            pal,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .when(!active_noti_name.is_empty(), |d| {
                                                    d.child(pill_badge(
                                                        active_noti_name.clone(),
                                                        hexa(0x22c55e, if pal.is_dark { 0.18 } else { 0.12 }),
                                                        pal.green,
                                                    ))
                                                })
                                                .child(pill_badge(
                                                    noti_count.to_string(),
                                                    pal.surface3,
                                                    pal.muted,
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .id("set-sound-noti-scroll")
                                                .flex_1()
                                                .min_h_0()
                                                .w_full()
                                                .overflow_y_scroll()
                                                .track_scroll(&self.sound_noti_scroll)
                                                .pr(px(8.0))
                                                .pb(px(6.0))
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .children(noti_rows),
                                        )
                                        .child(vertical_scrollbar(
                                            "set-sound-noti-scrollbar",
                                            &self.sound_noti_scroll,
                                            pal,
                                        )),
                                ),
                        ),
                )
                .into_any_element();
        }

        let list = if sub == 0 { ringtones } else { notis };
        let current_file = if sub == 0 {
            effective_ringtone
        } else {
            effective_noti
        };
        let on_sub0 = cx.listener(|this, _, _, cx| {
            sound::stop_preview();
            this.playing_file = None;
            this.sound_sub = 0;
            this.sound_focus_pending = true;
            cx.notify();
        });
        let on_sub1 = cx.listener(|this, _, _, cx| {
            sound::stop_preview();
            this.playing_file = None;
            this.sound_sub = 1;
            this.sound_focus_pending = true;
            cx.notify();
        });
        let list_rows = self.sound_list_rows(sub, list, current_file, &dir, lang, pal, cx);
        let list_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(list_rows);

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.audio_call_segmented(lang, pal, cx))
            .child(master_toggle)
            // 2 sub-tabs: Nhạc chuông / Thông báo
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("set-snd-sub-ring")
                            .flex_1()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(10.0))
                            .bg(if sub == 0 { pal.accent_soft } else { pal.surface })
                            .border_1()
                            .border_color(if sub == 0 {
                                hexa(pal.accent_rgb, 0.45)
                            } else {
                                pal.border
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| {
                                if sub == 0 {
                                    s
                                } else {
                                    s.bg(pal.surface2)
                                }
                            })
                            .on_click(on_sub0)
                            .child(icon(
                                IconKind::Phone,
                                14.0,
                                if sub == 0 { pal.accent_fg } else { pal.muted },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if sub == 0 { pal.accent_fg } else { pal.text2 })
                                    .child(t(lang, "Nhạc chuông", "Ringtones")),
                            )
                            .child(pill_badge(
                                ring_count.to_string(),
                                if sub == 0 {
                                    hexa(pal.accent_rgb, 0.22)
                                } else {
                                    pal.surface3
                                },
                                if sub == 0 { pal.accent_fg } else { pal.muted },
                            )),
                    )
                    .child(
                        div()
                            .id("set-snd-sub-noti")
                            .flex_1()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(10.0))
                            .bg(if sub == 1 { pal.accent_soft } else { pal.surface })
                            .border_1()
                            .border_color(if sub == 1 {
                                hexa(pal.accent_rgb, 0.45)
                            } else {
                                pal.border
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| {
                                if sub == 1 {
                                    s
                                } else {
                                    s.bg(pal.surface2)
                                }
                            })
                            .on_click(on_sub1)
                            .child(icon(
                                IconKind::Bell,
                                14.0,
                                if sub == 1 { pal.accent_fg } else { pal.muted },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if sub == 1 { pal.accent_fg } else { pal.text2 })
                                    .child(t(lang, "Thông báo", "Notifications")),
                            )
                            .child(pill_badge(
                                noti_count.to_string(),
                                if sub == 1 {
                                    hexa(pal.accent_rgb, 0.22)
                                } else {
                                    pal.surface3
                                },
                                if sub == 1 { pal.accent_fg } else { pal.muted },
                            )),
                    ),
            )
            .child(list_col)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Tab 4: Phản hồi nhanh (Quick reply)
    // -----------------------------------------------------------------------

    fn render_quick_reply_tab(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sub = self.quick_reply_sub;
        let view_s0 = cx.entity().clone();
        let view_s1 = cx.entity().clone();
        let pill_bg = if pal.is_dark { pal.surface } else { pal.surface2 };
        let sub_switch = div()
            .w_full()
            .p(px(3.0))
            .rounded(px(9.0))
            .bg(pill_bg)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(3.0))
            .child(seg_btn(
                "set-qr-sub-snippets",
                None,
                t(lang, "Tin nhắn nhanh (/)", "Chat Snippets (/)"),
                sub == 0,
                pal,
                move |_, cx| {
                    view_s0.update(cx, |this, cx| {
                        this.quick_reply_sub = 0;
                        this.editing_qr_idx = None;
                        cx.notify();
                    });
                },
            ))
            .child(seg_btn(
                "set-qr-sub-call",
                None,
                t(lang, "Từ chối cuộc gọi", "Call Decline"),
                sub == 1,
                pal,
                move |_, cx| {
                    view_s1.update(cx, |this, cx| {
                        this.quick_reply_sub = 1;
                        this.editing_snippet_idx = None;
                        cx.notify();
                    });
                },
            ));

        if sub == 0 {
            return self.render_chat_snippets_subtab(sub_switch, lang, cfg, pal, is_wide, cx);
        }

        let replies = cfg.quick_replies.clone();
        let count = replies.len();
        let head_label = if lang.is_en() {
            format!("Quick reply templates ({count}/5) — click to edit")
        } else {
            format!("Câu trả lời mẫu ({count}/5) — nhấn để sửa")
        };

        let st_toggle = self.store.clone();
        let st_reset = self.store.clone();
        let on_add = cx.listener(|this, _, window, cx| {
            this.add_quick_reply(window, cx);
        });

        let mut list_col = div().w_full().flex().flex_col().gap(px(7.0));
        if replies.is_empty() {
            list_col = list_col.child(
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(11.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .text_size(px(12.0))
                    .text_color(pal.muted)
                    .child(t(
                        lang,
                        "Chưa có câu trả lời mẫu — thêm bên dưới hoặc bấm Khôi phục mẫu.",
                        "No quick replies yet — add one below or click Reset defaults.",
                    )),
            );
        } else {
            for (idx, item) in replies.iter().enumerate() {
                let is_editing = self.editing_qr_idx == Some(idx);
                let st_del = self.store.clone();

                let num_badge = div()
                    .size(px(22.0))
                    .rounded(px(7.0))
                    .bg(pal.surface3)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.muted)
                    .child(format!("{}", idx + 1));

                if is_editing {
                    let on_save = cx.listener(|this, _, window, cx| {
                        this.commit_edit_quick_reply(window, cx);
                    });
                    let on_cancel = cx.listener(|this, _, _, cx| {
                        this.cancel_edit_quick_reply(cx);
                    });
                    list_col = list_col.child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(11.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(hexa(pal.accent_rgb, 0.55))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(num_badge)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.qr_edit_input).small().w_full()),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-qr-save-{idx}"
                                    ))))
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.accent2))
                                    .on_click(on_save)
                                    .child(icon(IconKind::Check, 14.0, pal.accent_ink)),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-qr-cancel-{idx}"
                                    ))))
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.surface3))
                                    .on_click(on_cancel)
                                    .child(icon(IconKind::Close, 14.0, pal.muted)),
                            ),
                    );
                } else {
                    let cur_for_edit = item.clone();
                    let cur_for_btn = item.clone();
                    let on_start_edit_text = cx.listener(move |this, _, window, cx| {
                        this.start_edit_quick_reply(idx, cur_for_edit.clone(), window, cx);
                    });
                    let on_start_edit_btn = cx.listener(move |this, _, window, cx| {
                        this.start_edit_quick_reply(idx, cur_for_btn.clone(), window, cx);
                    });
                    let on_del = cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.editing_qr_idx == Some(idx) {
                            this.editing_qr_idx = None;
                        }
                        let mut next = st_del.read(cx).shell_settings.quick_replies.clone();
                        if idx < next.len() {
                            next.remove(idx);
                            apply_shell_patch(
                                &st_del,
                                json!({ "quick_replies": next }),
                                Some(window),
                                cx,
                            );
                        }
                    });

                    list_col = list_col.child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(11.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(num_badge)
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-qr-text-{idx}"
                                    ))))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(7.0))
                                    .text_size(px(12.5))
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.surface2))
                                    .on_click(on_start_edit_text)
                                    .child(item.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-qr-edit-{idx}"
                                    ))))
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.accent_soft))
                                    .on_click(on_start_edit_btn)
                                    .child(icon(IconKind::Edit, 13.5, pal.accent_fg)),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-qr-del-{idx}"
                                    ))))
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hexa(0xf05d67, 0.18)))
                                    .on_click(on_del)
                                    .child(icon(IconKind::Trash, 14.0, pal.danger)),
                            ),
                    );
                }
            }
        }

        let toggle_el = toggle_row(
                "set-qr-enabled",
                IconKind::Sparkles,
                t(
                    lang,
                    "Phản hồi nhanh khi từ chối cuộc gọi",
                    "Quick reply when declining calls",
                ),
                t(
                    lang,
                    "Rê chuột vào nút Từ chối cuộc gọi đến (1-1) để chọn và gửi ngay",
                    "Hover over the Decline button on incoming 1-on-1 calls to send a quick reply",
                ),
                cfg.quick_reply_enabled,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_toggle,
                        json!({ "quick_reply_enabled": v }),
                        Some(window),
                        cx,
                    );
                },
            );
        let head_el = 
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text2)
                            .child(head_label),
                    )
                    .child(
                        div()
                            .id("set-qr-reset")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(7.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.accent_soft))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.editing_qr_idx = None;
                                apply_shell_patch(
                                    &st_reset,
                                    json!({ "quick_replies": window_state::default_quick_replies() }),
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(icon(IconKind::RotateCw, 12.5, pal.accent_fg))
                            .child(t(lang, "Khôi phục mẫu", "Reset defaults")),
                    );
        let add_el = 
                div()
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.qr_input)
                                .small()
                                .disabled(count >= 5)
                                .w_full(),
                        ),
                    )
                    .child(
                        div()
                            .id("set-qr-add")
                            .px(px(13.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.accent)
                            .text_color(pal.accent_ink)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(count >= 5, |d| d.opacity(0.45))
                            .when(count < 5, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(pal.accent2))
                                    .on_click(on_add)
                            })
                            .child(t(lang, "Thêm", "Add")),
                    );

        let call_body = if is_wide {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(toggle_el)
                        .child(list_col),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(head_el)
                        .child(add_el),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(toggle_el)
                .child(head_el)
                .child(list_col)
                .child(add_el)
                .into_any_element()
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(sub_switch)
            .child(call_body)
            .into_any_element()
    }

    fn render_chat_snippets_subtab(
        &self,
        sub_switch: gpui::Div,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let snippets = cfg.chat_snippets.clone();
        let count = snippets.len();
        let head_label = if lang.is_en() {
            format!("Slash snippets ({count}/50) - type / at line start")
        } else {
            format!("Mẫu tin nhắn nhanh ({count}/50) - gõ / ở đầu dòng")
        };

        let st_reset = self.store.clone();
        let head_el = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text2)
                    .child(head_label),
            )
            .child(
                div()
                    .id("set-snip-reset")
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.accent_fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent_soft))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.cancel_edit_chat_snippet(window, cx);
                        apply_shell_patch(
                            &st_reset,
                            json!({ "chat_snippets": window_state::default_chat_snippets() }),
                            Some(window),
                            cx,
                        );
                    }))
                    .child(icon(IconKind::RotateCw, 12.5, pal.accent_fg))
                    .child(t(lang, "Khôi phục mẫu", "Reset defaults")),
            );

        let mut list_col = div().w_full().flex().flex_col().gap(px(7.0));
        if snippets.is_empty() {
            list_col = list_col.child(
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(11.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .text_size(px(12.0))
                    .text_color(pal.muted)
                    .child(t(
                        lang,
                        "Chưa có mẫu tin nhắn nhanh - tạo mới bên cạnh hoặc bấm Khôi phục mẫu.",
                        "No chat snippets yet - add one or click Reset defaults.",
                    )),
            );
        } else {
            for (idx, item) in snippets.iter().enumerate() {
                let is_editing = self.editing_snippet_idx == Some(idx);
                let st_del = self.store.clone();
                let item_edit = item.clone();
                let item_click = item.clone();
                let shortcut_lbl = format!("/{}", item.shortcut);
                let title_lbl = item.title.clone();
                let body_lbl = item.content.clone();

                list_col = list_col.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "set-snip-row-{idx}"
                        ))))
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(11.0))
                        .bg(if is_editing { pal.accent_soft } else { pal.surface })
                        .border_1()
                        .border_color(if is_editing {
                            pal.accent_border
                        } else {
                            pal.border
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "set-snip-body-{idx}"
                                ))))
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_edit_chat_snippet(
                                        idx,
                                        item_click.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(6.0))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_fg)
                                                .child(shortcut_lbl),
                                        )
                                        .when(!title_lbl.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text)
                                                    .truncate()
                                                    .child(title_lbl),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.muted)
                                        .truncate()
                                        .child(body_lbl),
                                ),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "set-snip-edit-{idx}"
                                ))))
                                .size(px(28.0))
                                .rounded(px(7.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.accent_soft))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.start_edit_chat_snippet(
                                        idx,
                                        item_edit.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon(IconKind::Edit, 13.5, pal.accent_fg)),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "set-snip-del-{idx}"
                                ))))
                                .size(px(28.0))
                                .rounded(px(7.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hexa(0xf05d67, 0.18)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if this.editing_snippet_idx == Some(idx) {
                                        this.cancel_edit_chat_snippet(window, cx);
                                    } else if let Some(ed) = this.editing_snippet_idx {
                                        if idx < ed {
                                            this.editing_snippet_idx = Some(ed - 1);
                                        }
                                    }
                                    let mut next =
                                        st_del.read(cx).shell_settings.chat_snippets.clone();
                                    if idx < next.len() {
                                        next.remove(idx);
                                        apply_shell_patch(
                                            &st_del,
                                            json!({ "chat_snippets": next }),
                                            Some(window),
                                            cx,
                                        );
                                    }
                                }))
                                .child(icon(IconKind::Trash, 14.0, pal.danger)),
                        ),
                );
            }
        }

        let is_editing_any = self.editing_snippet_idx.is_some();
        let form_title = if is_editing_any {
            t(lang, "Chỉnh sửa tin nhắn nhanh", "Edit chat snippet")
        } else {
            t(lang, "Thêm tin nhắn nhanh mới", "Add new chat snippet")
        };
        let save_label = if is_editing_any {
            t(lang, "Lưu thay đổi", "Save changes")
        } else {
            t(lang, "Thêm mẫu", "Add snippet")
        };

        let form_card = div()
            .w_full()
            .p(px(12.0))
            .rounded(px(11.0))
            .bg(pal.surface)
            .border_1()
            .border_color(if is_editing_any {
                pal.accent_border
            } else {
                pal.border
            })
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(form_title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(150.0))
                            .flex_shrink_0()
                            .child(Input::new(&self.snippet_shortcut_input).small().w_full()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.snippet_title_input).small().w_full()),
                    ),
            )
            .child(Input::new(&self.snippet_content_input).small().w_full())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .when(is_editing_any, |d| {
                        d.child(
                            div()
                                .id("set-snip-cancel")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(pal.surface2)
                                .border_1()
                                .border_color(pal.border)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text2)
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.surface3))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_edit_chat_snippet(window, cx);
                                }))
                                .child(t(lang, "Huỷ", "Cancel")),
                        )
                    })
                    .child(
                        div()
                            .id("set-snip-save")
                            .px(px(13.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.accent)
                            .text_color(pal.accent_ink)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.accent2))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_chat_snippet(window, cx);
                            }))
                            .child(save_label),
                    ),
            );

        let body = if is_wide {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(head_el)
                        .child(list_col),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(form_card),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(head_el)
                .child(form_card)
                .child(list_col)
                .into_any_element()
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(sub_switch)
            .child(body)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Tab 5: Hệ thống (System)
    // -----------------------------------------------------------------------

    fn commit_profile_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.profile_name_input.read(cx).value().trim().to_string();
        if self.adding_profile {
            self.adding_profile = false;
            self.profile_name_input.update(cx, |inp, cx| {
                inp.set_value(String::new(), window, cx);
            });
            let label_opt = (!text.is_empty()).then_some(text);
            profile_actions::create_and_launch_profile_async(self.store.clone(), label_opt, cx);
            cx.notify();
        } else if let Some(pid) = self.editing_profile_id.take() {
            self.profile_name_input.update(cx, |inp, cx| {
                inp.set_value(String::new(), window, cx);
            });
            if !text.is_empty() {
                profile_actions::rename_profile_async(self.store.clone(), pid, text, cx);
            }
            cx.notify();
        }
    }

    fn render_profiles_card(
        &self,
        lang: Lang,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (profiles, running_ids, active_profile_id, me_name) = {
            let s = self.store.read(cx);
            (
                s.profiles.clone(),
                s.running_profile_ids.clone(),
                s.active_profile_id.clone(),
                s.me.name.clone(),
            )
        };
        let display_profiles: Vec<zalo_app::profile::ProfileMeta> = if profiles.is_empty() {
            vec![zalo_app::profile::ProfileMeta {
                id: active_profile_id.clone(),
                label: zalo_app::profile::active_profile_label(),
                last_uid: None,
                last_name: (!me_name.trim().is_empty()).then_some(me_name.clone()),
                last_avatar: None,
                created_at_ms: 0,
            }]
        } else {
            profiles
        };
        let can_add = display_profiles.len() < zalo_app::profile::MAX_PROFILES;

        let mut card = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            // Header row
            .child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(18.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(icon(IconKind::Users, 15.5, pal.muted)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(t(
                                                lang,
                                                "Đa hồ sơ tài khoản (tối đa 3)",
                                                "Multi-Profile Accounts (up to 3)",
                                            )),
                                    )
                                    .child(pill_badge(
                                        format!(
                                            "{}/{}",
                                            display_profiles.len(),
                                            zalo_app::profile::MAX_PROFILES
                                        ),
                                        pal.surface3,
                                        pal.text2,
                                    )),
                            ),
                    )
                    .when(can_add && !self.adding_profile, |d| {
                        d.child(
                            div()
                                .id("set-sys-profile-add-open")
                                .px(px(9.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .hover(move |s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    let lang = this.store.read(cx).lang();
                                    this.adding_profile = true;
                                    this.editing_profile_id = None;
                                    this.confirm_delete_profile_id = None;
                                    this.profile_name_input.update(cx, |inp, cx| {
                                        inp.set_placeholder(
                                            t(
                                                lang,
                                                "Tên hồ sơ (vd: Công việc) — để trống tự đặt",
                                                "Profile label (e.g. Work) — optional",
                                            ),
                                            window,
                                            cx,
                                        );
                                        inp.set_value(String::new(), window, cx);
                                        inp.focus(window, cx);
                                    });
                                    cx.notify();
                                }))
                                .child(icon(IconKind::UserPlus, 13.0, pal.accent_fg))
                                .child(t(lang, "Thêm tài khoản", "Add account")),
                        )
                    }),
            );

        // Inline add profile bar
        if self.adding_profile {
            card = card.child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(pal.line_soft)
                    .bg(pal.surface2)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(Input::new(&self.profile_name_input).xsmall()),
                    )
                    .child(
                        div()
                            .id("set-sys-profile-add-submit")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(7.5))
                            .bg(pal.accent)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_ink)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.accent2))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.commit_profile_input(window, cx);
                            }))
                            .child(t(lang, "Tạo & Mở", "Create & Open")),
                    )
                    .child(
                        div()
                            .id("set-sys-profile-add-cancel")
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(7.5))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.adding_profile = false;
                                cx.notify();
                            }))
                            .child(t(lang, "Huỷ", "Cancel")),
                    ),
            );
        }

        // Profile rows
        for (idx, p) in display_profiles.iter().enumerate() {
            let is_active = p.id == active_profile_id;
            let is_running = is_active || running_ids.contains(&p.id);
            let is_default = p.id == zalo_app::profile::DEFAULT_PROFILE_ID;
            let is_editing = self.editing_profile_id.as_deref() == Some(p.id.as_str());
            let is_confirm_del = self.confirm_delete_profile_id.as_deref() == Some(p.id.as_str());

            if is_editing {
                card = card.child(
                    div()
                        .id(("set-sys-profile-edit-row", idx))
                        .w_full()
                        .px(px(12.0))
                        .py(px(7.5))
                        .border_t_1()
                        .border_color(pal.line_soft)
                        .bg(pal.surface2)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(Input::new(&self.profile_name_input).xsmall()),
                        )
                        .child(
                            div()
                                .id(("set-sys-profile-edit-save", idx))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(7.5))
                                .bg(pal.accent)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_ink)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.accent2))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.commit_profile_input(window, cx);
                                }))
                                .child(t(lang, "Lưu", "Save")),
                        )
                        .child(
                            div()
                                .id(("set-sys-profile-edit-cancel", idx))
                                .px(px(9.0))
                                .py(px(5.0))
                                .rounded(px(7.5))
                                .bg(pal.surface)
                                .border_1()
                                .border_color(pal.border)
                                .text_size(px(11.5))
                                .text_color(pal.muted)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.surface3))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.editing_profile_id = None;
                                    cx.notify();
                                }))
                                .child(t(lang, "Huỷ", "Cancel")),
                        ),
                );
                continue;
            }

            if is_confirm_del {
                let pid_del = p.id.clone();
                card = card.child(
                    div()
                        .id(("set-sys-profile-del-confirm-row", idx))
                        .w_full()
                        .px(px(12.0))
                        .py(px(7.5))
                        .border_t_1()
                        .border_color(pal.line_soft)
                        .bg(pal.danger_soft)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .truncate()
                                .child(if lang.is_en() {
                                    format!("Delete \"{}\" and all its local data?", p.label)
                                } else {
                                    format!("Xoá hồ sơ \"{}\" và toàn bộ dữ liệu cục bộ?", p.label)
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id(("set-sys-profile-del-yes", idx))
                                        .px(px(9.0))
                                        .py(px(4.5))
                                        .rounded(px(7.0))
                                        .bg(pal.danger)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hex(0xffffff))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.confirm_delete_profile_id = None;
                                            profile_actions::delete_profile_async(
                                                this.store.clone(),
                                                pid_del.clone(),
                                                cx,
                                            );
                                            cx.notify();
                                        }))
                                        .child(t(lang, "Xác nhận xoá", "Confirm delete")),
                                )
                                .child(
                                    div()
                                        .id(("set-sys-profile-del-no", idx))
                                        .px(px(8.5))
                                        .py(px(4.5))
                                        .rounded(px(7.0))
                                        .bg(pal.surface)
                                        .border_1()
                                        .border_color(pal.border)
                                        .text_size(px(11.5))
                                        .text_color(pal.text2)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(pal.surface3))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.confirm_delete_profile_id = None;
                                            cx.notify();
                                        }))
                                        .child(t(lang, "Huỷ", "Cancel")),
                                ),
                        ),
                );
                continue;
            }

            let acct_sub = p
                .last_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| (is_active && !me_name.trim().is_empty()).then(|| me_name.clone()))
                .unwrap_or_else(|| t(lang, "Chưa đăng nhập", "Not signed in").to_string());

            let status_el = if is_active {
                pill_badge(
                    t(lang, "Đang dùng", "Current"),
                    pal.accent_soft,
                    pal.accent_fg,
                )
            } else if is_running {
                pill_badge(
                    t(lang, "Đang mở", "Running"),
                    hexa(0x22c55e, if pal.is_dark { 0.18 } else { 0.12 }),
                    pal.green,
                )
            } else {
                pill_badge(t(lang, "Chưa mở", "Closed"), pal.surface3, pal.muted)
            };

            let mut actions_box = div().flex().items_center().gap(px(5.0)).flex_shrink_0();
            if !is_active {
                let st_open = self.store.clone();
                let pid_open = p.id.clone();
                actions_box = actions_box.child(
                    div()
                        .id(("set-sys-profile-launch", idx))
                        .px(px(8.5))
                        .py(px(4.0))
                        .rounded(px(7.0))
                        .bg(pal.surface2)
                        .border_1()
                        .border_color(pal.border_strong)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.surface3))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            profile_actions::launch_or_focus_profile_async(
                                st_open.clone(),
                                pid_open.clone(),
                                cx,
                            );
                        })
                        .child(if is_running {
                            t(lang, "Chuyển", "Switch")
                        } else {
                            t(lang, "Mở", "Open")
                        }),
                );
            }

            let pid_rename = p.id.clone();
            let cur_lbl = p.label.clone();
            actions_box = actions_box.child(
                div()
                    .id(("set-sys-profile-rename", idx))
                    .size(px(26.0))
                    .rounded(px(7.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface3))
                    .tooltip(move |window, cx| {
                        Tooltip::new(t(lang, "Đổi tên hồ sơ", "Rename profile")).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.adding_profile = false;
                        this.confirm_delete_profile_id = None;
                        this.editing_profile_id = Some(pid_rename.clone());
                        this.profile_name_input.update(cx, |inp, cx| {
                            inp.set_value(cur_lbl.clone(), window, cx);
                            inp.focus(window, cx);
                        });
                        cx.notify();
                    }))
                    .child(icon(IconKind::Edit, 13.0, pal.muted)),
            );

            let can_delete = !is_default && !is_running;
            let del_tip: &'static str = if is_default {
                t(lang, "Không thể xoá hồ sơ mặc định", "Default profile cannot be deleted")
            } else if is_running {
                t(
                    lang,
                    "Đóng cửa sổ hồ sơ này trước khi xoá",
                    "Close this profile window before deleting",
                )
            } else {
                t(lang, "Xoá hồ sơ", "Delete profile")
            };
            let pid_del_ask = p.id.clone();
            let mut del_btn = div()
                .id(("set-sys-profile-del", idx))
                .size(px(26.0))
                .rounded(px(7.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(del_tip).build(window, cx))
                .child(icon(
                    IconKind::Trash,
                    13.0,
                    if can_delete { pal.danger } else { pal.faint },
                ));
            if can_delete {
                del_btn = del_btn
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.danger_soft).border_color(pal.danger_border))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.adding_profile = false;
                        this.editing_profile_id = None;
                        this.confirm_delete_profile_id = Some(pid_del_ask.clone());
                        cx.notify();
                    }));
            } else {
                del_btn = del_btn.opacity(0.45);
            }
            actions_box = actions_box.child(del_btn);

            card = card.child(
                div()
                    .id(("set-sys-profile-row", idx))
                    .w_full()
                    .px(px(12.0))
                    .py(px(7.5))
                    .border_t_1()
                    .border_color(pal.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text)
                                                    .truncate()
                                                    .child(p.label.clone()),
                                            )
                                            .child(status_el),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(pal.muted)
                                            .truncate()
                                            .child(acct_sub),
                                    ),
                            ),
                    )
                    .child(actions_box),
            );
        }

        card.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_system_tab(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        upd: &UpdateState,
        pal: Palette,
        is_wide: bool,
        min_body_h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let logo_el: AnyElement = if let Some(logo) = media_cache::zelo_logo() {
            div()
                .size(px(40.0))
                .rounded(px(10.0))
                .overflow_hidden()
                .flex_shrink_0()
                .child(
                    img(ImageSource::Render(logo))
                        .size(px(40.0))
                        .rounded(px(10.0))
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else {
            div()
                .size(px(40.0))
                .rounded(px(10.0))
                .bg(pal.accent)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(IconKind::Chat, 20.0, pal.accent_ink))
                .into_any_element()
        };

        let cur_ver = format!("v{}", updater::CURRENT_VERSION);
        let has_notice = upd.has_update_notice();
        let can_self_replace = upd.install_kind.can_self_replace();

        let (status_text, status_color, progress_ratio, notes_line, release_url_opt): (
            String,
            gpui::Hsla,
            Option<f32>,
            Option<String>,
            Option<String>,
        ) = match &upd.phase {
            UpdatePhase::Idle => {
                if updater::AUTO_UPDATE_CONFIGURED {
                    (
                        t(
                            lang,
                            "Sẵn sàng kiểm tra phiên bản mới",
                            "Ready to check for updates",
                        )
                        .to_string(),
                        pal.muted,
                        None,
                        None,
                        None,
                    )
                } else {
                    (
                        t(
                            lang,
                            "Bản dựng độc lập · Cập nhật thủ công · GPL-3.0-only",
                            "Independent fork build · Manual updates · GPL-3.0-only",
                        )
                        .to_string(),
                        pal.muted,
                        None,
                        None,
                        None,
                    )
                }
            }
            UpdatePhase::Checking => (
                t(
                    lang,
                    "Đang kiểm tra phiên bản mới…",
                    "Checking for updates…",
                )
                .to_string(),
                pal.muted,
                None,
                None,
                None,
            ),
            UpdatePhase::UpToDate => {
                let text = if !updater::AUTO_UPDATE_CONFIGURED {
                    t(
                        lang,
                        "Bản dựng độc lập · Cập nhật thủ công · GPL-3.0-only",
                        "Independent fork build · Manual updates · GPL-3.0-only",
                    )
                    .to_string()
                } else {
                    match upd.last_checked_hm.as_deref().filter(|s| !s.is_empty()) {
                        Some(hm) => {
                            if lang.is_en() {
                                format!("You're up to date · Checked at {hm}")
                            } else {
                                format!("Bạn đang dùng phiên bản mới nhất · {hm}")
                            }
                        }
                        None => t(
                            lang,
                            "Bạn đang dùng phiên bản mới nhất",
                            "You're on the latest version",
                        )
                        .to_string(),
                    }
                };
                (text, pal.green, None, None, None)
            }
            UpdatePhase::Available(rel) => {
                let text = if !can_self_replace || rel.asset_url.is_none() {
                    if lang.is_en() {
                        format!("v{} available · Install via package manager or release page", rel.version)
                    } else {
                        format!("Có bản mới v{} · Tải từ trang phát hành hoặc trình quản lý gói", rel.version)
                    }
                } else if lang.is_en() {
                    format!("Version v{} is available", rel.version)
                } else {
                    format!("Có phiên bản mới v{}", rel.version)
                };
                let notes = if rel.notes.trim().is_empty() {
                    None
                } else {
                    Some(rel.notes.clone())
                };
                (
                    text,
                    pal.accent_fg,
                    None,
                    notes,
                    Some(rel.release_url.clone()),
                )
            }
            UpdatePhase::Downloading {
                release,
                downloaded,
                total,
            } => {
                let (pct, ratio, meta) = if *total > 0 {
                    let r = (*downloaded as f64 / *total as f64).clamp(0.0, 1.0);
                    let p = (r * 100.0).round() as u32;
                    (
                        p,
                        r as f32,
                        format!(
                            "{} / {}",
                            updater::format_mb(*downloaded),
                            updater::format_mb(*total)
                        ),
                    )
                } else {
                    (0, 0.15, updater::format_mb(*downloaded))
                };
                let text = if *total > 0 {
                    if lang.is_en() {
                        format!("Downloading v{}… {pct}% ({meta})", release.version)
                    } else {
                        format!("Đang tải v{}… {pct}% ({meta})", release.version)
                    }
                } else if lang.is_en() {
                    format!("Downloading v{}… {meta}", release.version)
                } else {
                    format!("Đang tải v{}… {meta}", release.version)
                };
                (text, pal.accent_fg, Some(ratio), None, None)
            }
            UpdatePhase::ReadyToRestart { release, .. } => {
                let text = if lang.is_en() {
                    format!("v{} downloaded — restart to apply", release.version)
                } else {
                    format!("Đã tải xong v{} — khởi động lại để áp dụng", release.version)
                };
                (text, pal.green, Some(1.0), None, None)
            }
            UpdatePhase::Applying(release) => {
                let text = if lang.is_en() {
                    format!("Applying v{}…", release.version)
                } else {
                    format!("Đang áp dụng v{}…", release.version)
                };
                (text, pal.accent_fg, Some(1.0), None, None)
            }
            UpdatePhase::Error(err) => (err.clone(), pal.danger, None, None, None),
        };

        let st_check = self.store.clone();
        let st_dl = self.store.clone();
        let st_apply = self.store.clone();

        let action_el: AnyElement = match &upd.phase {
            UpdatePhase::Checking => div()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.muted)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(t(lang, "Đang kiểm tra…", "Checking…"))
                .into_any_element(),
            UpdatePhase::Downloading { .. } => div()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .bg(pal.accent_soft)
                .border_1()
                .border_color(hexa(pal.accent_rgb, 0.30))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.accent_fg)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(t(lang, "Đang tải…", "Downloading…"))
                .into_any_element(),
            UpdatePhase::Applying(_) => div()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .bg(pal.accent_soft)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.accent_fg)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(t(lang, "Đang cài…", "Applying…"))
                .into_any_element(),
            UpdatePhase::Available(rel) => {
                let direct = can_self_replace && rel.asset_url.is_some();
                let btn_label = if direct {
                    t(lang, "Cập nhật", "Update")
                } else {
                    t(lang, "Tải về", "Download")
                };
                let btn_icon = if direct {
                    IconKind::Download
                } else {
                    IconKind::ExternalLink
                };
                div()
                    .id("set-sys-update-go")
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_ink)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent2))
                    .active(move |s| s.opacity(0.86))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        updater_actions::start_download_update(st_dl.clone(), cx);
                    })
                    .child(icon(btn_icon, 13.5, pal.accent_ink))
                    .child(btn_label)
                    .into_any_element()
            }
            UpdatePhase::ReadyToRestart { .. } => div()
                .id("set-sys-update-restart")
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .bg(pal.green)
                .text_color(hex(0xffffff))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(move |s| s.opacity(0.92))
                .active(move |s| s.opacity(0.84))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    updater_actions::apply_staged_update_and_restart(st_apply.clone(), cx);
                })
                .child(icon(IconKind::RotateCw, 13.5, hex(0xffffff)))
                .child(t(lang, "Khởi động lại", "Restart"))
                .into_any_element(),
            UpdatePhase::Idle | UpdatePhase::UpToDate | UpdatePhase::Error(_) => {
                let label = if matches!(upd.phase, UpdatePhase::Error(_)) {
                    t(lang, "Thử lại", "Retry")
                } else {
                    t(lang, "Kiểm tra", "Check")
                };
                div()
                    .id("set-sys-update-check")
                    .px(px(11.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border_strong)
                    .text_color(pal.text)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface3))
                    .active(move |s| s.opacity(0.84))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        updater_actions::check_for_updates_now(st_check.clone(), true, cx);
                    })
                    .child(icon(IconKind::RotateCw, 13.0, pal.text2))
                    .child(label)
                    .into_any_element()
            }
        };

        let latest_ver_raw = upd
            .available_version()
            .map(ToString::to_string)
            .or_else(|| upd.latest_known_version.clone());
        let latest_is_newer = latest_ver_raw
            .as_deref()
            .is_some_and(|v| updater::is_newer_version(updater::CURRENT_VERSION, v));
        let newer_count =
            updater::releases_newer_than(&upd.releases, updater::CURRENT_VERSION).len();
        let on_open_notes = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.open_release_preview(cx);
        });
        let on_open_notes_row = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.open_release_preview(cx);
        });

        // Tầng 1: Hero Card Phiên bản & Cập nhật
        let mut version_card = div()
            .w_full()
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(if has_notice || latest_is_newer {
                hexa(pal.accent_rgb, if pal.is_dark { 0.42 } else { 0.36 })
            } else {
                pal.border
            })
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(logo_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text)
                                            .whitespace_nowrap()
                                            .child("Zelo"),
                                    )
                                    .child(pill_badge(cur_ver.clone(), pal.surface3, pal.text2))
                                    .when_some(latest_ver_raw.clone(), |el, lv| {
                                        if latest_is_newer {
                                            el.child(pill_badge(
                                                format!("{} v{lv}", t(lang, "Mới", "New")),
                                                pal.accent_soft,
                                                pal.accent_fg,
                                            ))
                                        } else {
                                            el
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(status_color)
                                    .whitespace_normal()
                                    .child(status_text),
                            ),
                    )
                    .child(action_el),
            );

        if let Some(ratio) = progress_ratio {
            let fill_color = if matches!(upd.phase, UpdatePhase::ReadyToRestart { .. }) {
                pal.green
            } else {
                pal.accent
            };
            version_card = version_card.child(
                div()
                    .w_full()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(pal.surface3)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio.clamp(0.0, 1.0)))
                            .rounded_full()
                            .bg(fill_color),
                    ),
            );
        }

        // Hàng xem Release Notes dạng diff ngay trong ứng dụng (luôn hiện để người dùng click preview)
        let preview_summary = if upd.releases_loading {
            t(
                lang,
                "Đang tải nhật ký phiên bản từ GitHub Releases…",
                "Loading release notes from GitHub Releases…",
            )
            .to_string()
        } else if newer_count > 0 {
            if lang.is_en() {
                format!("{newer_count} newer release(s) available · Click to view changes")
            } else {
                format!("Có {newer_count} bản phát hành mới · Bấm để xem thay đổi")
            }
        } else if let Some(notes) = notes_line.as_deref().and_then(|raw| {
            raw.lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#') && *l != "---" && *l != "***")
                .map(|l| {
                    clean_inline_md(
                        l.trim_start_matches("- ")
                            .trim_start_matches("* ")
                            .trim_start_matches("• "),
                    )
                })
                .filter(|s| !s.is_empty())
        }) {
            notes
        } else {
            t(
                lang,
                "Xem ghi chú phát hành & lịch sử thay đổi ngay trong ứng dụng",
                "View release notes & changelog history in app",
            )
            .to_string()
        };
        let _ = release_url_opt;
        if updater::AUTO_UPDATE_CONFIGURED {
            version_card = version_card.child(
                div()
                    .id("set-sys-release-preview-row")
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(on_open_notes_row)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(preview_summary),
                    )
                    .child(
                        div()
                            .id("set-sys-release-notes")
                            .px(px(9.0))
                            .py(px(4.5))
                            .rounded(px(7.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(hexa(pal.accent_rgb, 0.28))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_fg)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .hover(move |s| s.opacity(0.9))
                            .on_click(on_open_notes)
                            .child(t(lang, "Xem Release Notes", "Release Notes")),
                    ),
            );
        } else {
            let _ = (preview_summary, on_open_notes_row, on_open_notes);
            version_card = version_card.child(
                div()
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Dựa trên mã nguồn mở Zalux (GPL-3.0-only)",
                                "Based on open-source Zalux (GPL-3.0-only)",
                            )),
                    )
                    .child(pill_badge("GPL-3.0".to_string(), pal.surface2, pal.text2)),
            );
        }

        let st_auto = self.store.clone();
        let st_start_minimized = self.store.clone();
        let st_upd = self.store.clone();
        let st_tray = self.store.clone();

        // Tầng 2: Khối gộp công tắc Hệ thống (1 khung, kẻ mảnh line_soft)
        let system_group = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(grouped_toggle_row(
                "set-sys-autostart",
                IconKind::Sparkles,
                t(
                    lang,
                    "Tự khởi động cùng hệ thống",
                    "Start automatically on login",
                ),
                t(
                    lang,
                    "Tự mở Zelo khi bạn đăng nhập máy tính",
                    "Launch Zelo automatically when you sign in",
                ),
                cfg.autostart,
                false,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_auto, json!({ "autostart": v }), Some(window), cx);
                },
            ))
            .child(grouped_toggle_row(
                "set-sys-start-minimized",
                IconKind::Bell,
                t(
                    lang,
                    "Khởi động thu nhỏ xuống khay",
                    "Start minimized to tray",
                ),
                t(
                    lang,
                    "Khi đã đăng nhập, bấm biểu tượng trên khay để mở cửa sổ chat",
                    "When signed in, click the tray icon to open the chat window",
                ),
                cfg.start_minimized,
                !SystemManager::tray_available() && !cfg.start_minimized,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_start_minimized,
                        json!({ "start_minimized": v }),
                        Some(window),
                        cx,
                    );
                },
            ))
            .child(grouped_toggle_row(
                "set-sys-minimize-tray",
                IconKind::Bell,
                t(
                    lang,
                    "Thu gọn xuống khay hệ thống khi bấm đóng",
                    "Minimize to system tray when closing",
                ),
                t(
                    lang,
                    "Tắt tuỳ chọn này để bấm nút X thoát hẳn ứng dụng",
                    "Turn off to quit Zelo completely when closing the window",
                ),
                cfg.minimize_to_tray,
                false,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_tray,
                        json!({ "minimize_to_tray": v }),
                        Some(window),
                        cx,
                    );
                },
            ))
            .child(grouped_toggle_row(
                "set-sys-autocheck",
                IconKind::RotateCw,
                t(
                    lang,
                    "Tự động kiểm tra cập nhật",
                    "Check for updates automatically",
                ),
                if updater::AUTO_UPDATE_CONFIGURED {
                    t(
                        lang,
                        "Kiểm tra phiên bản mới ở nền từ GitHub Releases",
                        "Silently check for new releases in the background",
                    )
                } else {
                    t(
                        lang,
                        "Tắt tự động cập nhật trên bản dựng độc lập Zelo",
                        "Auto-update is disabled on independent Zelo fork builds",
                    )
                },
                cfg.auto_check_updates && updater::AUTO_UPDATE_CONFIGURED,
                !updater::AUTO_UPDATE_CONFIGURED,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_upd,
                        json!({ "auto_check_updates": v }),
                        Some(window),
                        cx,
                    );
                },
            ));

        // Tầng 2b (S5): thẻ lối tắt mở thẳng tab Phím tắt chuyên sâu (gỡ bảng phím tắt tĩnh cũ).
        let hotkeys_jump_card = div()
            .id("set-sys-goto-hotkeys")
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.border_color(pal.border_strong).bg(pal.surface2))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.select_tab(SettingsTab::Hotkeys, cx);
            }))
            .child(
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Keyboard, 15.5, pal.muted)),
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
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .child(t(
                                lang,
                                "Phím tắt (Tuỳ chỉnh chuyên sâu…)",
                                "Shortcuts (advanced customisation…)",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Đổi tổ hợp phím cho tìm kiếm, chụp màn hình, khoá và thoát ứng dụng",
                                "Change shortcuts for search, screenshots, locking and quitting",
                            )),
                    ),
            )
            .child(icon(IconKind::ChevronRight, 15.0, pal.muted));

        // Tầng 3: Footer gọn — hàng link (3) nằm trên dòng disclaimer (4)
        let footer = div()
            .w_full()
            .pt(px(12.0))
            .border_t_1()
            .border_color(pal.line_soft)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(footer_link(
                        "set-sys-link-upstream",
                        t(lang, "Mã nguồn gốc Zalux (GPL-3.0)", "Upstream Zalux (GPL-3.0)"),
                        updater::UPSTREAM_GITHUB_URL,
                        pal,
                    )),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(pal.faint)
                    .text_center()
                    .child(t(
                        lang,
                        "Zelo dựa trên mã nguồn mở Zalux (GPL-3.0-only) · Không liên kết với VNG / Zalo.",
                        "Zelo is based on open-source Zalux (GPL-3.0-only) · Not affiliated with VNG / Zalo.",
                    )),
            );

        let profiles_card = self.render_profiles_card(lang, pal, cx);

        let st_backup = self.store.clone();
        let backup_jump_card = div()
            .id("set-sys-open-backup")
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.border_color(pal.border_strong).bg(pal.surface2))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                st_backup.update(cx, |s, cx| {
                    s.settings_open = false;
                    s.backup_error = None;
                    s.backup_result = None;
                    s.backup_restore_report = None;
                    s.backup_modal_open = true;
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Lock, 15.5, pal.muted)),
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
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text)
                            .child(t(
                                lang,
                                "Sao lưu & Khôi phục mã hoá (.zelo-backup)",
                                "Encrypted Backup & Restore (.zelo-backup)",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Đóng gói và khôi phục dữ liệu cục bộ bằng AES-256-GCM + Argon2id",
                                "Archive and merge-restore local data with AES-256-GCM + Argon2id",
                            )),
                    ),
            )
            .child(icon(IconKind::ChevronRight, 15.0, pal.muted));

        if is_wide {
            let st_auto_w = self.store.clone();
            let st_start_minimized_w = self.store.clone();
            let st_tray_w = self.store.clone();
            let st_upd_w = self.store.clone();

            let startup_card = div()
                .flex_1()
                .rounded(px(12.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(grouped_toggle_row(
                    "set-sys-autostart",
                    IconKind::Sparkles,
                    t(
                        lang,
                        "Tự khởi động cùng hệ thống",
                        "Start automatically on login",
                    ),
                    t(
                        lang,
                        "Tự mở Zelo khi bạn đăng nhập máy tính",
                        "Launch Zelo automatically when you sign in",
                    ),
                    cfg.autostart,
                    false,
                    false,
                    pal,
                    move |v, window, cx| {
                        apply_shell_patch(&st_auto_w, json!({ "autostart": v }), Some(window), cx);
                    },
                ))
                .child(grouped_toggle_row(
                    "set-sys-start-minimized",
                    IconKind::Bell,
                    t(
                        lang,
                        "Khởi động thu nhỏ xuống khay",
                        "Start minimized to tray",
                    ),
                    t(
                        lang,
                        "Khi đã đăng nhập, bấm biểu tượng trên khay để mở cửa sổ chat",
                        "When signed in, click the tray icon to open the chat window",
                    ),
                    cfg.start_minimized,
                    !SystemManager::tray_available() && !cfg.start_minimized,
                    true,
                    pal,
                    move |v, window, cx| {
                        apply_shell_patch(
                            &st_start_minimized_w,
                            json!({ "start_minimized": v }),
                            Some(window),
                            cx,
                        );
                    },
                ))
                .child(grouped_toggle_row(
                    "set-sys-minimize-tray",
                    IconKind::Bell,
                    t(
                        lang,
                        "Thu gọn xuống khay hệ thống khi bấm đóng",
                        "Minimize to system tray when closing",
                    ),
                    t(
                        lang,
                        "Tắt tuỳ chọn này để bấm nút X thoát hẳn ứng dụng",
                        "Turn off to quit Zelo completely when closing the window",
                    ),
                    cfg.minimize_to_tray,
                    false,
                    true,
                    pal,
                    move |v, window, cx| {
                        apply_shell_patch(
                            &st_tray_w,
                            json!({ "minimize_to_tray": v }),
                            Some(window),
                            cx,
                        );
                    },
                ));

            let hotkeys_row_wide = div()
                .id("set-sys-goto-hotkeys")
                .w_full()
                .px(px(14.0))
                .py(px(10.5))
                .border_t_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .gap(px(11.0))
                .cursor_pointer()
                .hover(move |s| s.bg(pal.surface2))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.select_tab(SettingsTab::Hotkeys, cx);
                }))
                .child(
                    div()
                        .w(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(icon(IconKind::Keyboard, 15.5, pal.muted)),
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
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .whitespace_nowrap()
                                .child(t(
                                    lang,
                                    "Phím tắt (Tuỳ chỉnh chuyên sâu…)",
                                    "Shortcuts (advanced customisation…)",
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(pal.muted)
                                .whitespace_normal()
                                .child(t(
                                    lang,
                                    "Đổi tổ hợp phím cho tìm kiếm, chụp màn hình, khoá và thoát ứng dụng",
                                    "Change shortcuts for search, screenshots, locking and quitting",
                                )),
                        ),
                )
                .child(div().flex_shrink_0().child(icon(IconKind::ChevronRight, 15.0, pal.muted)));

            let build_row_wide = div()
                .id("set-sys-build-license")
                .w_full()
                .px(px(14.0))
                .py(px(10.5))
                .border_t_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .gap(px(11.0))
                .child(
                    div()
                        .w(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(icon(IconKind::Shield, 15.5, pal.muted)),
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
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .whitespace_nowrap()
                                .child(t(lang, "Bản dựng & Giấy phép", "Build & License")),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(pal.muted)
                                .whitespace_nowrap()
                                .child(format!(
                                    "{} / {} · GPL-3.0-only",
                                    std::env::consts::OS,
                                    std::env::consts::ARCH
                                )),
                        ),
                );

            let updates_card = div()
                .flex_1()
                .rounded(px(12.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(grouped_toggle_row(
                    "set-sys-autocheck",
                    IconKind::RotateCw,
                    t(
                        lang,
                        "Tự động kiểm tra cập nhật",
                        "Check for updates automatically",
                    ),
                    if updater::AUTO_UPDATE_CONFIGURED {
                        t(
                            lang,
                            "Kiểm tra phiên bản mới ở nền từ GitHub Releases",
                            "Silently check for new releases in the background",
                        )
                    } else {
                        t(
                            lang,
                            "Tắt tự động cập nhật trên bản dựng độc lập Zelo",
                            "Auto-update is disabled on independent Zelo fork builds",
                        )
                    },
                    cfg.auto_check_updates && updater::AUTO_UPDATE_CONFIGURED,
                    !updater::AUTO_UPDATE_CONFIGURED,
                    false,
                    pal,
                    move |v, window, cx| {
                        apply_shell_patch(
                            &st_upd_w,
                            json!({ "auto_check_updates": v }),
                            Some(window),
                            cx,
                        );
                    },
                ))
                .child(hotkeys_row_wide)
                .child(build_row_wide);

            let footer_wide = div()
                .w_full()
                .pt(px(12.0))
                .border_t_1()
                .border_color(pal.line_soft)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(pal.faint)
                        .whitespace_nowrap()
                        .child(t(
                            lang,
                            "Zelo dựa trên mã nguồn mở Zalux (GPL-3.0-only) · Không liên kết với VNG / Zalo.",
                            "Zelo is based on open-source Zalux (GPL-3.0-only) · Not affiliated with VNG / Zalo.",
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(footer_link(
                            "set-sys-link-upstream",
                            t(lang, "Mã nguồn gốc Zalux (GPL-3.0)", "Upstream Zalux (GPL-3.0)"),
                            updater::UPSTREAM_GITHUB_URL,
                            pal,
                        )),
                );

            div()
                .w_full()
                .min_h(px(min_body_h))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(version_card)
                .child(profiles_card)
                .child(backup_jump_card)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .gap(px(16.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(section_title(
                                    t(
                                        lang,
                                        "Khởi động & Khay hệ thống",
                                        "Startup & System tray",
                                    ),
                                    pal,
                                ))
                                .child(startup_card),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(section_title(
                                    t(lang, "Cập nhật & Tuỳ chỉnh", "Updates & Customisation"),
                                    pal,
                                ))
                                .child(updates_card),
                        ),
                )
                .child(div().flex_1().min_h(px(6.0)))
                .child(footer_wide)
                .into_any_element()
        } else {
            div()
                .w_full()
                .min_h(px(456.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(version_card)
                .child(profiles_card)
                .child(backup_jump_card)
                .child(
                    div()
                        .mt(px(2.0))
                        .child(section_title(t(lang, "Hệ thống", "System"), pal)),
                )
                .child(system_group)
                .child(
                    div()
                        .mt(px(2.0))
                        .child(section_title(t(lang, "Phím tắt", "Shortcuts"), pal)),
                )
                .child(hotkeys_jump_card)
                .child(div().flex_1().min_h(px(12.0)))
                .child(footer)
                .into_any_element()
        }
    }

    fn render_release_notes_preview(
        &self,
        lang: Lang,
        upd: &UpdateState,
        modal_h: f32,
        modal_w: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cur_ver = updater::CURRENT_VERSION;
        let newer = updater::releases_newer_than(&upd.releases, cur_ver);
        let latest_ver = upd
            .available_version()
            .or(upd.latest_known_version.as_deref())
            .or_else(|| upd.releases.first().map(|r| r.version.as_str()))
            .unwrap_or(cur_ver);
        let has_newer = !newer.is_empty();

        let on_close = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.release_preview_open = false;
            cx.notify();
        });
        let st_refresh = self.store.clone();
        let on_mode_diff = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.release_diff_only = true;
            cx.notify();
        });
        let on_mode_all = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.release_diff_only = false;
            cx.notify();
        });

        let header = div()
            .w_full()
            .flex_shrink_0()
            .pl(px(16.0))
            .pr(px(12.0))
            .py(px(12.0))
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
                    .gap(px(8.0))
                    .min_w_0()
                    .child(icon(IconKind::Sparkles, 16.0, pal.accent_fg))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child(t(lang, "Nhật ký phiên bản", "Release Notes")),
                    )
                    .child(pill_badge(
                        if updater::is_newer_version(cur_ver, latest_ver) {
                            format!("v{cur_ver} → v{latest_ver}")
                        } else {
                            format!("v{cur_ver}")
                        },
                        pal.accent_soft,
                        pal.accent_fg,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("rn-refresh-btn")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(7.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(11.5))
                            .text_color(pal.text2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                updater_actions::load_releases_history(st_refresh.clone(), true, cx);
                            })
                            .child(icon(IconKind::RotateCw, 12.0, pal.text2))
                            .child(t(lang, "Làm mới", "Refresh")),
                    )
                    .child(
                        div()
                            .id("rn-close-btn")
                            .size(px(28.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(on_close)
                            .child(icon(IconKind::Close, 16.0, pal.muted)),
                    ),
            );

        let mode_bar = div()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(9.0))
            .border_b_1()
            .border_color(pal.line_soft)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("rn-mode-diff")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(if self.release_diff_only {
                                pal.accent_soft
                            } else {
                                pal.surface2
                            })
                            .border_1()
                            .border_color(if self.release_diff_only {
                                hexa(pal.accent_rgb, 0.35)
                            } else {
                                pal.border
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.release_diff_only {
                                pal.accent_fg
                            } else {
                                pal.muted
                            })
                            .cursor_pointer()
                            .on_click(on_mode_diff)
                            .child(if has_newer {
                                format!(
                                    "{} (+{})",
                                    t(lang, "Diff từ bản hiện tại", "Diff since current"),
                                    newer.len()
                                )
                            } else {
                                t(lang, "Diff từ bản hiện tại", "Diff since current").to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("rn-mode-all")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(if !self.release_diff_only {
                                pal.accent_soft
                            } else {
                                pal.surface2
                            })
                            .border_1()
                            .border_color(if !self.release_diff_only {
                                hexa(pal.accent_rgb, 0.35)
                            } else {
                                pal.border
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if !self.release_diff_only {
                                pal.accent_fg
                            } else {
                                pal.muted
                            })
                            .cursor_pointer()
                            .on_click(on_mode_all)
                            .child(format!(
                                "{} ({})",
                                t(lang, "Tất cả phiên bản", "All releases"),
                                upd.releases.len()
                            )),
                    ),
            )
            .child(
                div()
                    .id("rn-open-gh")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent_fg)
                    .cursor_pointer()
                    .hover(move |s| s.underline())
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                        open_external(updater::RELEASES_URL);
                    })
                    .child("GitHub Releases")
                    .child(icon(IconKind::ExternalLink, 11.5, pal.accent_fg)),
            );

        let mut content = div().w_full().flex().flex_col().gap(px(12.0));

        if upd.releases_loading && upd.releases.is_empty() {
            content = content.child(
                div()
                    .w_full()
                    .py(px(42.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(pal.muted)
                    .child(t(
                        lang,
                        "Đang tải danh sách phiên bản từ GitHub Releases…",
                        "Fetching releases from GitHub…",
                    )),
            );
        } else if let Some(err) = upd.releases_error.as_deref() {
            if upd.releases.is_empty() {
                content = content.child(
                    div()
                        .w_full()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(hexa(0xf05d67, if pal.is_dark { 0.14 } else { 0.08 }))
                        .border_1()
                        .border_color(hexa(0xf05d67, 0.35))
                        .text_size(px(12.5))
                        .text_color(pal.danger)
                        .whitespace_normal()
                        .child(err.to_string()),
                );
            }
        } else {
            let entries_to_show: Vec<&updater::ReleaseEntry> = if self.release_diff_only {
                if !newer.is_empty() {
                    newer
                } else {
                    content = content.child(
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(hexa(0x22c55e, if pal.is_dark { 0.14 } else { 0.09 }))
                            .border_1()
                            .border_color(hexa(0x22c55e, 0.32))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.green)
                            .child(t(
                                lang,
                                "✓ Bạn đang sử dụng phiên bản mới nhất",
                                "✓ You are on the latest release",
                            )),
                    );
                    upd.releases
                        .iter()
                        .find(|r| r.version == cur_ver)
                        .or_else(|| upd.releases.first())
                        .into_iter()
                        .collect()
                }
            } else {
                if upd.releases.len() > 1 {
                    let mut chips = div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0));
                    let all_sel = self.selected_release_tag.is_none();
                    chips = chips.child(
                        div()
                            .id("rn-tag-all")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(7.0))
                            .bg(if all_sel { pal.accent_soft } else { pal.surface2 })
                            .border_1()
                            .border_color(if all_sel {
                                hexa(pal.accent_rgb, 0.35)
                            } else {
                                pal.border
                            })
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if all_sel { pal.accent_fg } else { pal.text2 })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.selected_release_tag = None;
                                cx.notify();
                            }))
                            .child(t(lang, "Tất cả", "All")),
                    );
                    for r in &upd.releases {
                        let tag_s = r.tag.clone();
                        let sel = self.selected_release_tag.as_deref() == Some(r.tag.as_str());
                        let is_cur = r.version == cur_ver;
                        let tag_click = tag_s.clone();
                        chips = chips.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "rn-tag-{tag_s}"
                                ))))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(7.0))
                                .bg(if sel { pal.accent_soft } else { pal.surface2 })
                                .border_1()
                                .border_color(if sel {
                                    hexa(pal.accent_rgb, 0.35)
                                } else {
                                    pal.border
                                })
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if sel { pal.accent_fg } else { pal.text2 })
                                .whitespace_nowrap()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.selected_release_tag = Some(tag_click.clone());
                                    cx.notify();
                                }))
                                .child(r.tag.clone())
                                .when(is_cur, |el| {
                                    el.child(
                                        div()
                                            .size(px(5.0))
                                            .rounded_full()
                                            .bg(pal.accent)
                                            .flex_shrink_0(),
                                    )
                                }),
                        );
                    }
                    content = content.child(chips);
                }
                if let Some(sel_tag) = self.selected_release_tag.as_deref() {
                    upd.releases
                        .iter()
                        .filter(|r| r.tag == sel_tag)
                        .collect()
                } else {
                    upd.releases.iter().collect()
                }
            };

            for rel in entries_to_show {
                let is_newer = updater::is_newer_version(cur_ver, &rel.version);
                let is_current = rel.version == cur_ver;
                let date_str = updater::format_release_date(&rel.published_at);
                let rel_url = rel.html_url.clone();
                let card_border = if is_newer {
                    hexa(0x22c55e, 0.38)
                } else if is_current {
                    hexa(pal.accent_rgb, 0.35)
                } else {
                    pal.border
                };

                content = content.child(
                    div()
                        .w_full()
                        .p(px(13.0))
                        .rounded(px(11.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(card_border)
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
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(pal.text)
                                                .whitespace_nowrap()
                                                .child(if rel.title.trim().is_empty() {
                                                    rel.tag.clone()
                                                } else {
                                                    rel.title.clone()
                                                }),
                                        )
                                        .when(is_newer, |el| {
                                            el.child(pill_badge(
                                                format!("+ {}", t(lang, "Mới hơn", "Newer")),
                                                hexa(
                                                    0x22c55e,
                                                    if pal.is_dark { 0.20 } else { 0.14 },
                                                ),
                                                pal.green,
                                            ))
                                        })
                                        .when(is_current, |el| {
                                            el.child(pill_badge(
                                                t(lang, "Đang cài", "Installed"),
                                                pal.accent_soft,
                                                pal.accent_fg,
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_shrink_0()
                                        .when(!date_str.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(pal.muted)
                                                    .child(date_str),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "rn-ext-{}",
                                                    rel.tag
                                                ))))
                                                .text_size(px(11.0))
                                                .text_color(pal.accent_fg)
                                                .cursor_pointer()
                                                .hover(move |s| s.underline())
                                                .on_click(move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    open_external(&rel_url);
                                                })
                                                .child(icon(
                                                    IconKind::ExternalLink,
                                                    12.0,
                                                    pal.accent_fg,
                                                )),
                                        ),
                                ),
                        )
                        .child(render_release_markdown(
                            &rel.body,
                            &rel.tag,
                            &rel.version,
                            &rel.title,
                            pal,
                            lang,
                        )),
                );
            }
        }

        let card = div()
            .w(px((modal_w - 40.0).clamp(580.0, 760.0)))
            .h(px(modal_h))
            .rounded(px(16.0))
            .bg(pal.glass)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(mode_bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("rn-body-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.release_notes_scroll)
                            .px(px(16.0))
                            .py(px(12.0))
                            .child(content),
                    )
                    .child(vertical_scrollbar(
                        "rn-body-scrollbar",
                        &self.release_notes_scroll,
                        pal,
                    )),
            );

        let view_close = cx.entity();
        modal_backdrop(
            "release-notes-preview-backdrop",
            pal,
            move |_, cx| {
                view_close.update(cx, |this, cx| {
                    this.release_preview_open = false;
                    cx.notify();
                });
            },
            card,
        )
    }
}

impl Render for SettingsModalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.audio_call.flush_stale_images(window);
        let (is_open, target_tab, lang, cfg, hidden_pin_count, update_state) = {
            let s = self.store.read(cx);
            (
                s.settings_open,
                s.settings_target_tab,
                s.lang(),
                s.shell_settings.clone(),
                s.hidden_pin_count(),
                s.update_state.clone(),
            )
        };
        if !is_open {
            if self.was_open {
                self.audio_call.stop_all_tests();
                self.audio_call.release_bg_thumbs();
                self.audio_call.flush_stale_images(window);
            }
            self.was_open = false;
            return div().into_any_element();
        }
        if !self.was_open {
            self.oled_reveal = ToggleMotion::default();
            self.oled_switch = ToggleMotion::default();
            self.was_open = true;
            self.open_anim_start = Some(Instant::now());
            self.tab_anim_start = None;
            self.tab_changed_by_keyboard = false;
            self.recording_hotkey = None;
            self.hotkey_conflict = None;
            self.settings_search_query.clear();
            self.clear_search_input_pending = true;
            if let Some(idx) = target_tab {
                self.tab = SettingsTab::from_index(idx);
            }
            if self.tab == SettingsTab::System {
                updater_actions::load_releases_history(self.store.clone(), false, cx);
            }
            if self.tab == SettingsTab::Privacy {
                self.load_account_display_seen(false, cx);
            }
            if self.tab == SettingsTab::Sound
                && !self.audio_call.devices_loaded
                && !self.audio_call.devices_loading
            {
                self.refresh_audio_call_devices(cx);
            }
            if matches!(self.tab, SettingsTab::CaptureOcr | SettingsTab::Hotkeys) {
                self.refresh_hotkey_probes(cx);
            }
        }
        if self.clear_search_input_pending {
            self.clear_search_input_pending = false;
            self.settings_search_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }
        if self.last_lang != lang {
            self.last_lang = lang;
            self.settings_search_input.update(cx, |inp, cx| {
                inp.set_placeholder(t(lang, "Tìm thiết lập…", "Search settings…"), window, cx);
            });
            self.pin_input.update(cx, |inp, cx| {
                inp.set_placeholder(
                    t(lang, "Nhập 4 chữ số (vd 1234)", "Enter 4 digits (e.g. 1234)"),
                    window,
                    cx,
                );
            });
            self.qr_input.update(cx, |inp, cx| {
                inp.set_placeholder(
                    t(
                        lang,
                        "Thêm câu phản hồi nhanh mới (tối đa 5 câu)…",
                        "Add a new quick reply (up to 5)…",
                    ),
                    window,
                    cx,
                );
            });
            self.qr_edit_input.update(cx, |inp, cx| {
                inp.set_placeholder(
                    t(
                        lang,
                        "Nhập nội dung phản hồi nhanh…",
                        "Enter quick reply message…",
                    ),
                    window,
                    cx,
                );
            });
        }

        let mut pal = palette(&cfg.theme);
        let now = Instant::now();
        let reveal = self.oled_reveal.sample(pal.is_dark, now, 220.0);
        let level = self.oled_switch.sample(cfg.oled_dark, now, 250.0);
        if reveal != self.oled_reveal.target || level != self.oled_switch.target {
            window.request_animation_frame();
        }
        if pal.is_dark && level != self.oled_switch.target {
            pal = crate::ui::theme::transition_oled_surfaces(pal, level);
        }
        let has_update_notice = update_state.has_update_notice();
        let update_ready = matches!(update_state.phase, UpdatePhase::ReadyToRestart { .. });

        let view_close = cx.entity();
        let on_close_header = cx.listener(|this, _, _, cx| {
            this.close(cx);
        });

        let header_logo: AnyElement = if let Some(logo) = media_cache::zelo_logo() {
            img(ImageSource::Render(logo))
                .size(px(28.0))
                .rounded(px(7.0))
                .object_fit(ObjectFit::Cover)
                .flex_shrink_0()
                .into_any_element()
        } else {
            div()
                .size(px(28.0))
                .rounded(px(7.0))
                .bg(pal.accent_soft)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(IconKind::Settings, 15.0, pal.accent_fg))
                .into_any_element()
        };

        // Top header matching `.settings-head` in main
        let header = div()
            .w_full()
            .flex_shrink_0()
            .pl(px(16.0))
            .pr(px(12.0))
            .py(px(12.0))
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
                    .gap(px(9.0))
                    .min_w_0()
                    .child(header_logo)
                    .child(
                        div()
                            .text_size(px(15.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(lang, "Thiết lập Zelo", "Zelo Settings")),
                    ),
            )
            .child(
                div()
                    .id("settings-close-btn")
                    .size(px(28.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.surface3))
                    .on_click(on_close_header)
                    .child(icon(IconKind::Close, 16.0, pal.muted)),
            );

        // Sleek 5-segment horizontal pill tab bar (`.za-tabs`)
        let tabs_track_bg = if pal.is_dark && !pal.is_oled {
            hexa(0x080c14, 0.72)
        } else {
            pal.control_track
        };
        let mut tab_bar = div()
            .mx(px(16.0))
            .mt(px(10.0))
            .mb(px(6.0))
            .p(px(3.0))
            .rounded(px(11.0))
            .bg(tabs_track_bg)
            .border_1()
            .border_color(pal.border)
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(3.0));

        for tab_item in SettingsTab::all() {
            let is_active = self.tab == tab_item;
            let on_tab = cx.listener(move |this, _, _, cx| {
                this.select_tab(tab_item, cx);
            });
            let (pill_bg, pill_border, pill_fg) = if is_active {
                (
                    if pal.is_dark {
                        pal.surface3
                    } else {
                        pal.surface
                    },
                    if pal.is_dark {
                        hexa(pal.accent_rgb, 0.28)
                    } else {
                        pal.border_strong
                    },
                    if pal.is_dark {
                        hex(0xffffff)
                    } else {
                        pal.text
                    },
                )
            } else {
                (
                    gpui::transparent_black(),
                    gpui::transparent_black(),
                    pal.muted,
                )
            };
            let mut tab_el = div()
                .id(tab_item.id())
                .flex_auto()
                .flex_shrink_0()
                .py(px(6.5))
                .px(px(10.0))
                .rounded(px(8.5))
                .bg(pill_bg)
                .border_1()
                .border_color(pill_border)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .text_size(px(12.0))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(pill_fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.text_color(pal.text)
                    }
                })
                .on_click(on_tab)
                .child(tab_item.label(lang));
            if tab_item == SettingsTab::System && has_update_notice {
                tab_el = tab_el.child(
                    div()
                        .size(px(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(if update_ready { pal.green } else { pal.accent }),
                );
            }
            tab_bar = tab_bar.child(tab_el);
        }

        // Responsive 3 bậc tính từ viewport logical (S5).
        let vp_w = logical(window.viewport_size().width);
        let vp_h = logical(window.viewport_size().height);
        let is_wide = vp_w >= 920.0;
        let is_medium = !is_wide && vp_w >= 680.0;
        let is_narrow = !is_wide && !is_medium;
        let (modal_w, modal_h) = if is_wide {
            ((vp_w - 64.0).clamp(860.0, 1100.0), (vp_h - 68.0).clamp(520.0, 680.0))
        } else if is_medium {
            ((vp_w - 48.0).clamp(640.0, 860.0), (vp_h - 64.0).clamp(480.0, 680.0))
        } else {
            ((vp_w - 24.0).min(640.0), (vp_h - 48.0).clamp(320.0, 680.0))
        };

        // Animation mở modal (180ms) + đổi tab (140ms), tôn trọng reduce_motion.
        let reduce_motion = cx.reduce_motion();
        let open_p = if reduce_motion {
            1.0f32
        } else if let Some(start) = self.open_anim_start {
            let t0 = (start.elapsed().as_secs_f32() * 1000.0 / 180.0).clamp(0.0, 1.0);
            gpui::ease_out_quint()(t0)
        } else {
            1.0
        };
        let tab_p = if reduce_motion || self.tab_changed_by_keyboard {
            1.0f32
        } else if let Some(start) = self.tab_anim_start {
            let t0 = (start.elapsed().as_secs_f32() * 1000.0 / 140.0).clamp(0.0, 1.0);
            gpui::ease_out_quint()(t0)
        } else {
            1.0
        };
        if open_p < 1.0 || tab_p < 1.0 {
            window.request_animation_frame();
        }
        let tab_opacity = 0.35 + 0.65 * tab_p;

        let body: AnyElement = match self.tab {
            SettingsTab::General => {
                let oled = (reveal > 0.0)
                    .then(|| oled_slot(self.store.clone(), lang, pal, reveal, level));
                self.render_general_tab(oled, lang, &cfg, pal, is_wide, cx)
            }
            SettingsTab::Privacy => {
                self.render_privacy_tab(lang, &cfg, hidden_pin_count, pal, is_wide, cx)
            }
            SettingsTab::Sound => self.render_sound_tab(lang, &cfg, pal, is_wide, cx),
            SettingsTab::QuickReply => {
                self.render_quick_reply_tab(lang, &cfg, pal, is_wide, cx)
            }
            SettingsTab::System => self.render_system_tab(
                lang,
                &cfg,
                &update_state,
                pal,
                is_wide,
                (modal_h - 92.0).max(360.0),
                cx,
            ),
            SettingsTab::CaptureOcr => {
                self.render_capture_ocr_tab(lang, &cfg, pal, is_wide, cx)
            }
            SettingsTab::Hotkeys => {
                self.render_hotkeys_tab(lang, &cfg, pal, is_wide, cx)
            }
        };

        if self.release_preview_open {
            return self.render_release_notes_preview(lang, &update_state, modal_h, modal_w, pal, cx);
        }

        let body_px = if is_wide { 28.0 } else if is_medium { 20.0 } else { 16.0 };
        let body_py = if is_wide { 20.0 } else { 10.0 };
        let sound_wide_dual =
            is_wide && self.tab == SettingsTab::Sound && self.audio_call_section == 1;
        let body_el = if sound_wide_dual {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .px(px(body_px))
                .pt(px(body_py))
                .pb(px(16.0))
                .opacity(tab_opacity)
                .when(tab_p < 1.0, |d| d.mt(px(6.0 * (1.0 - tab_p))))
                .child(body)
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .opacity(tab_opacity)
                .when(tab_p < 1.0, |d| d.mt(px(6.0 * (1.0 - tab_p))))
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.body_scroll)
                        .px(px(body_px))
                        .pt(px(body_py))
                        .pb(px(20.0))
                        .child(body),
                )
                .child(vertical_scrollbar(
                    "settings-body-scrollbar",
                    &self.body_scroll,
                    pal,
                ))
                .into_any_element()
        };

        let card_radius = px(14.0);
        let mut card = div()
            .id("settings-modal-card")
            .relative()
            .w(px(modal_w))
            .max_w_full()
            .h(px(modal_h))
            .max_h(px(780.0))
            .rounded(card_radius)
            .bg(pal.bg2)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .opacity(open_p)
            .when(open_p < 1.0, |d| d.mt(px(8.0 * (1.0 - open_p))));

        if is_narrow {
            card = card
                .flex()
                .flex_col()
                .child(header)
                .child(tab_bar)
                .child(body_el);
        } else {
            // Left Category Rail (212px Wide / 196px Medium) + Right Stage (Linear / macOS Sequoia).
            let rail_w = if is_wide { 212.0 } else { 196.0 };
            let filtered_tabs = match_settings_tabs_by_query(&self.settings_search_query);
            let search_active = !self.settings_search_query.trim().is_empty();

            let mut nav_col = div()
                .px(px(10.0))
                .py(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0));

            if filtered_tabs.is_empty() {
                nav_col = nav_col.child(
                    div()
                        .px(px(10.0))
                        .py(px(14.0))
                        .text_size(px(12.0))
                        .text_color(pal.muted)
                        .child(t(lang, "Không tìm thấy mục phù hợp", "No matching settings")),
                );
            } else {
                for tab_item in filtered_tabs {
                    let is_active = self.tab == tab_item;
                    let fg = if is_active { pal.text } else { pal.text2 };
                    let mut nav_item = div()
                        .id(tab_item.id())
                        .h(px(32.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .bg(if is_active {
                            pal.surface
                        } else {
                            gpui::transparent_black()
                        })
                        .border_1()
                        .border_color(if is_active {
                            pal.border
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(move |s| {
                            if is_active {
                                s
                            } else {
                                s.bg(pal.surface2).text_color(pal.text)
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.nav_focus_handle, cx);
                            this.select_tab(tab_item, cx);
                        }))
                        .child(icon(
                            tab_item.icon(),
                            14.5,
                            if is_active { pal.accent } else { pal.muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .whitespace_nowrap()
                                .child(tab_item.label(lang)),
                        );
                    if tab_item == SettingsTab::System && has_update_notice {
                        nav_item = nav_item.child(
                            div()
                                .size(px(6.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(if update_ready { pal.green } else { pal.accent }),
                        );
                    }
                    nav_col = nav_col.child(nav_item);
                }
            }

            let rail_logo: AnyElement = if let Some(logo) = media_cache::zelo_logo() {
                img(ImageSource::Render(logo))
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .object_fit(ObjectFit::Cover)
                    .flex_shrink_0()
                    .into_any_element()
            } else {
                div()
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .bg(pal.surface2)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon(IconKind::Settings, 13.0, pal.muted))
                    .into_any_element()
            };

            let search_box = div()
                .px(px(10.0))
                .pb(px(8.0))
                .flex_shrink_0()
                .child(
                    div()
                        .w_full()
                        .h(px(30.0))
                        .px(px(8.0))
                        .rounded(px(8.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon(IconKind::Search, 13.0, pal.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Input::new(&self.settings_search_input)
                                        .xsmall()
                                        .appearance(false)
                                        .w_full(),
                                ),
                        )
                        .when(search_active, |d| {
                            d.child(
                                div()
                                    .id("settings-search-clear")
                                    .size(px(18.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.surface2))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.settings_search_query.clear();
                                        this.settings_search_input.update(cx, |inp, cx| {
                                            inp.set_value("", window, cx);
                                        });
                                        cx.notify();
                                    }))
                                    .child(icon(IconKind::Close, 11.0, pal.muted)),
                            )
                        }),
                );

            // GPUI's overflow mask is rectangular. Match the card's inner arc
            // on the independently painted rail, inset by the card's 1 px border.
            let rail_radius = card_radius - gpui::Pixels::from(1.0);
            let rail = div()
                .w(px(rail_w))
                .flex_shrink_0()
                .h_full()
                .rounded_tl(rail_radius)
                .rounded_bl(rail_radius)
                .bg(pal.bg)
                .border_r_1()
                .border_color(pal.border)
                .flex()
                .flex_col()
                .track_focus(&self.nav_focus_handle)
                .on_key_down(cx.listener(|this, ev, _, cx| {
                    if this.handle_nav_key_down(ev, cx) {
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .px(px(14.0))
                        .pt(px(14.0))
                        .pb(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(rail_logo)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .whitespace_nowrap()
                                        .child(t(lang, "Thiết lập", "Settings")),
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
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                ),
                        ),
                )
                .child(search_box)
                .child(nav_col)
                .child(div().flex_1());

            let on_close_stage = cx.listener(|this, _, _, cx| {
                this.close(cx);
            });
            let stage_header = div()
                .w_full()
                .h(px(56.0))
                .flex_shrink_0()
                .px(px(28.0))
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
                                .text_size(px(17.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(self.tab.label(lang)),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(pal.muted)
                                .truncate()
                                .whitespace_nowrap()
                                .child(self.tab.subtitle(lang)),
                        ),
                )
                .child(
                    div()
                        .id("settings-close-btn-stage")
                        .size(px(28.0))
                        .rounded(px(7.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.surface2))
                        .on_click(on_close_stage)
                        .child(icon(IconKind::Close, 15.0, pal.muted)),
                );

            card = card
                .flex()
                .flex_row()
                .child(rail)
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.0))
                        .min_h_0()
                        .bg(pal.bg2)
                        .flex()
                        .flex_col()
                        .child(stage_header)
                        .child(body_el),
                );
        }

        if self.recording_hotkey.is_some() {
            card = card
                .track_focus(&self.focus_handle)
                .on_key_down(cx.listener(|this, ev, window, cx| {
                    if this.handle_recording_key_down(ev, window, cx) {
                        cx.stop_propagation();
                    }
                }));
        }

        let card = card.when(self.sidebar_config_open, |el| {
            el.child(self.render_sidebar_config_popup(lang, &cfg, modal_h, pal, cx))
        });

        let backdrop = modal_backdrop(
            "settings-modal-backdrop",
            pal,
            move |_, cx| {
                view_close.update(cx, |this, cx| this.close(cx));
            },
            card,
        );

        if self.primary_hex_open && (self.picker_drag_sv || self.picker_drag_hue) {
            let view_dm = cx.entity().clone();
            let view_du = cx.entity().clone();
            let view_do = cx.entity().clone();
            let capture = div()
                .id("set-pri-drag-capture")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(gpui::CursorStyle::Crosshair)
                .on_mouse_move(move |ev: &gpui::MouseMoveEvent, window, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    let left_down = ev.pressed_button == Some(MouseButton::Left);
                    view_dm.update(cx, |this, cx| {
                        if !left_down {
                            if this.picker_drag_sv || this.picker_drag_hue {
                                this.picker_drag_sv = false;
                                this.picker_drag_hue = false;
                                this.apply_picker_hsv_live(true, window, cx);
                            }
                            return;
                        }
                        if this.picker_drag_sv {
                            this.update_sv_from_pos(pos, false, window, cx);
                        } else if this.picker_drag_hue {
                            this.update_hue_from_pos(pos, false, window, cx);
                        }
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    view_du.update(cx, |this, cx| {
                        if this.picker_drag_sv || this.picker_drag_hue {
                            this.picker_drag_sv = false;
                            this.picker_drag_hue = false;
                            this.apply_picker_hsv_live(true, window, cx);
                        }
                    });
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                    view_do.update(cx, |this, cx| {
                        if this.picker_drag_sv || this.picker_drag_hue {
                            this.picker_drag_sv = false;
                            this.picker_drag_hue = false;
                            this.apply_picker_hsv_live(true, window, cx);
                        }
                    });
                });
            div()
                .absolute()
                .inset_0()
                .child(backdrop)
                .child(gpui::deferred(capture).with_priority(80))
                .into_any_element()
        } else {
            backdrop
        }
    }
}

/// Hàm tiện ích nhúng `SettingsModalView` vào cửa sổ chính (`src/ui/mod.rs`).
pub fn render_settings_modal(view: &Entity<SettingsModalView>) -> AnyElement {
    view.clone().into_any_element()
}

// ---------------------------------------------------------------------------
// Modal Đồng bộ lịch sử tin nhắn từ điện thoại (`transfer-sync-v2`)
// ---------------------------------------------------------------------------

fn sync_step_chip(label: &'static str, done: bool, active: bool, pal: Palette) -> AnyElement {
    let (bg, fg, border) = if done {
        (
            hexa(0x22c55e, if pal.is_dark { 0.16 } else { 0.12 }),
            pal.green,
            hexa(0x22c55e, 0.35),
        )
    } else if active {
        (pal.accent_soft, pal.accent_fg, hexa(pal.accent_rgb, 0.35))
    } else {
        (pal.surface2, pal.muted, pal.border)
    };
    div()
        .flex_1()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(if done || active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .whitespace_nowrap()
        .child(label)
        .into_any_element()
}

/// Dựng hộp thoại Đồng bộ lịch sử tin nhắn (`transfer-sync-v2`).
pub fn render_sync_modal(
    store: &Entity<AppStore>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (is_open, lang, pal, sync_msg, prog) = {
        let s = store.read(cx);
        (
            s.sync_open,
            s.lang(),
            palette(&s.shell_settings.theme),
            s.sync_msg.clone(),
            s.sync_progress.clone(),
        )
    };
    if !is_open {
        return div().into_any_element();
    }

    let step_idx = if prog.done && prog.error.is_none() {
        3
    } else if prog.phase == "message" || prog.status_code == 5 || prog.messages > 0 {
        2
    } else if prog.status_code == 4 || (prog.running && prog.phase == "conversation") {
        1
    } else {
        0
    };

    let show_bar = prog.running || (prog.done && prog.error.is_none() && prog.percent > 0);

    let progress_meta = if prog.messages > 0 {
        if lang.is_en() {
            format!("{} messages · {} chats", prog.messages, prog.conversations)
        } else {
            format!("{} tin nhắn · {} hội thoại", prog.messages, prog.conversations)
        }
    } else if prog.conversations > 0 {
        if lang.is_en() {
            format!("{} chats", prog.conversations)
        } else {
            format!("{} hội thoại", prog.conversations)
        }
    } else if prog.running {
        t(
            lang,
            "Đang chờ điện thoại gửi dữ liệu…",
            "Waiting for phone to send data…",
        )
        .to_string()
    } else {
        t(lang, "Hoàn tất", "Completed").to_string()
    };

    let status_display = if !sync_msg.trim().is_empty() {
        sync_msg
    } else if !prog.status.trim().is_empty() {
        prog.status.clone()
    } else {
        t(lang, "Sẵn sàng đồng bộ", "Ready to sync").to_string()
    };

    let st_close_bd = store.clone();
    let st_close_hd = store.clone();
    let st_close_btn = store.clone();
    let st_start = store.clone();
    let st_full = store.clone();
    let st_cancel = store.clone();

    let pct_f = (prog.percent.min(100) as f32) / 100.0;

    let mut body = div()
        .w_full()
        .p(px(18.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(pal.muted)
                .child(t(
                    lang,
                    "Mở Zalo trên điện thoại và bấm Đồng ý khi được hỏi. Toàn bộ dữ liệu sẽ đồng bộ liên tục trong một phiên duy nhất.",
                    "Open Zalo on your phone and tap Confirm when prompted. All data will sync continuously in a single session.",
                )),
        );

    if show_bar {
        body = body.child(
            div()
                .w_full()
                .p(px(12.0))
                .rounded(px(12.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(sync_step_chip(
                            t(lang, "1. Xác nhận", "1. Confirm"),
                            step_idx >= 1,
                            step_idx == 0,
                            pal,
                        ))
                        .child(sync_step_chip(
                            t(lang, "2. Chuẩn bị", "2. Prepare"),
                            step_idx >= 2,
                            step_idx == 1,
                            pal,
                        ))
                        .child(sync_step_chip(
                            t(lang, "3. Đang tải tin", "3. Downloading"),
                            step_idx >= 3,
                            step_idx == 2,
                            pal,
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(7.0))
                        .rounded_full()
                        .bg(pal.surface3)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(pct_f))
                                .rounded_full()
                                .bg(if prog.running { pal.accent } else { pal.green }),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(format!("{}%", prog.percent)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(pal.muted)
                                .child(progress_meta),
                        ),
                ),
        );
    }

    body = body.child(
        div()
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(pal.surface3)
            .text_size(px(11.5))
            .text_color(pal.text)
            .child(status_display),
    );

    if let Some(err) = prog.error.clone() {
        body = body.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(hexa(0xf05d67, if pal.is_dark { 0.14 } else { 0.10 }))
                .border_1()
                .border_color(hexa(0xf05d67, 0.35))
                .text_size(px(11.5))
                .text_color(pal.danger)
                .child(err),
        );
    }

    let primary_btn: AnyElement = if prog.running {
        div()
            .px(px(13.0))
            .py(px(7.0))
            .rounded(px(9.0))
            .bg(pal.accent)
            .text_color(pal.accent_ink)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .opacity(0.65)
            .child(t(lang, "Đang đồng bộ…", "Syncing…"))
            .into_any_element()
    } else {
        action_btn(
            "sync-start-inc",
            t(lang, "Bắt đầu đồng bộ", "Start sync"),
            true,
            false,
            pal,
            move |_, cx| {
                call_actions::sync_start_now(st_start.clone(), cx);
            },
        )
    };

    let secondary_btn: AnyElement = if prog.running {
        action_btn(
            "sync-cancel",
            t(lang, "Huỷ đồng bộ", "Cancel sync"),
            false,
            true,
            pal,
            move |_, cx| {
                call_actions::sync_cancel_now(st_cancel.clone(), cx);
            },
        )
    } else {
        action_btn(
            "sync-start-full",
            t(lang, "Đồng bộ lại toàn bộ", "Full resync"),
            false,
            false,
            pal,
            move |_, cx| {
                call_actions::sync_start_full_now(st_full.clone(), cx);
            },
        )
    };

    let close_btn = action_btn(
        "sync-close-btn",
        if prog.running {
            t(lang, "Chạy nền", "Run in background")
        } else {
            t(lang, "Đóng", "Close")
        },
        false,
        false,
        pal,
        move |_, cx| {
            st_close_btn.update(cx, |s, cx| {
                s.sync_open = false;
                cx.notify();
            });
        },
    );

    let card = div()
        .w(px(460.0))
        .max_w(px(500.0))
        .rounded(px(14.0))
        .bg(pal.glass)
        .border_1()
        .border_color(pal.border_strong)
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(modal_header(
            t(lang, "Đồng bộ tin nhắn", "Sync messages"),
            pal,
            move |_, cx| {
                st_close_hd.update(cx, |s, cx| {
                    s.sync_open = false;
                    cx.notify();
                });
            },
        ))
        .child(body)
        .child(
            div()
                .w_full()
                .px(px(16.0))
                .py(px(12.0))
                .border_t_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(primary_btn)
                .child(secondary_btn)
                .child(close_btn),
        );

    modal_backdrop(
        "sync-modal-backdrop",
        pal,
        move |_, cx| {
            st_close_bd.update(cx, |s, cx| {
                s.sync_open = false;
                cx.notify();
            });
        },
        card,
    )
}

/// Xác định tên file âm thanh đang thực sự có hiệu lực trong danh sách hiển thị
/// để luôn focus đúng 1 mục "Đang dùng" (kể cả khi `saved` đang rỗng mặc định).
fn resolve_effective_sound_file(
    saved: &str,
    items: &[sound::SoundItem],
    fallback: &str,
) -> String {
    if items.iter().any(|i| i.file == saved) {
        return saved.to_string();
    }
    if !fallback.is_empty() && items.iter().any(|i| i.file == fallback) {
        return fallback.to_string();
    }
    items.first().map(|i| i.file.clone()).unwrap_or_default()
}

impl Drop for SettingsModalView {
    fn drop(&mut self) {
        self.audio_call.stop_all_tests();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oled_motion_starts_at_rest_and_reverses_without_jumping() {
        let mut motion = ToggleMotion::default();
        let start = Instant::now();
        assert_eq!(motion.sample(true, start, 220.0), 1.0);
        assert_eq!(motion.sample(false, start, 220.0), 1.0);
        let mid = start + Duration::from_millis(55);
        let partial = motion.sample(false, mid, 220.0);
        assert!(partial > 0.0 && partial < 1.0);
        assert_eq!(motion.sample(true, mid, 220.0), partial);
        let end = mid + Duration::from_millis(220);
        assert_eq!(motion.sample(true, end, 220.0), 1.0);
        motion.sample(false, end, 220.0);
        assert_eq!(motion.sample(false, end + Duration::from_millis(220), 220.0), 0.0);
    }

    #[test]
    fn release_markdown_filters_duplicate_version_headings() {
        let tag = "v1.3.1";
        let ver = "1.3.1";
        let title = "Zelo v1.3.1";
        for heading in [
            "Zelo v1.3.1",
            "Zalux v1.3.1",
            "v1.3.1",
            "1.3.1",
            "Release v1.3.1",
            "Phiên bản 1.3.1",
            "**Zelo v1.3.1**",
            "**Zalux v1.3.1**",
            "[v1.3.1] - 2026-12-20",
            "v1.3.1 (2026-12-20)",
        ] {
            assert!(
                is_redundant_release_heading(heading, tag, ver, title),
                "expected redundant: {heading}"
            );
        }
        for heading in [
            "Tính năng mới",
            "Sửa lỗi",
            "What's Changed",
            "Highlights",
            "Release Notes",
            "Version 2 improvements",
        ] {
            assert!(
                !is_redundant_release_heading(heading, tag, ver, title),
                "expected kept: {heading}"
            );
        }
    }

    #[test]
    fn release_markdown_parses_indent_levels_and_bold_lead() {
        assert_eq!(markdown_indent_level("- item"), 0);
        assert_eq!(markdown_indent_level("  - item"), 1);
        assert_eq!(markdown_indent_level("    - item"), 2);
        assert_eq!(markdown_indent_level("      - item"), 3);
        assert_eq!(markdown_indent_level("        - item"), 3);
        assert_eq!(markdown_indent_level("\t- item"), 1);
        assert_eq!(markdown_indent_level("\t\t- item"), 2);

        assert_eq!(
            split_bold_lead("**Fix:** login crash"),
            (Some("Fix".to_string()), "login crash".to_string())
        );
        assert_eq!(
            split_bold_lead("**New** — dark mode"),
            (Some("New".to_string()), "dark mode".to_string())
        );
        assert_eq!(
            split_bold_lead("**Perf** - faster sync"),
            (Some("Perf".to_string()), "faster sync".to_string())
        );
        assert_eq!(split_bold_lead("plain `code` text").0, None);
        assert_eq!(split_bold_lead("plain `code` text").1, "plain code text");
        assert_eq!(split_bold_lead("**unclosed lead").0, None);

        assert_eq!(
            strip_ordered_list_prefix("1. First"),
            Some(("1.", "First"))
        );
        assert_eq!(
            strip_ordered_list_prefix("10. Tenth"),
            Some(("10.", "Tenth"))
        );
        assert_eq!(strip_ordered_list_prefix("- bullet"), None);
        assert_eq!(strip_ordered_list_prefix("1) no dot"), None);
    }

    #[test]
    fn settings_tabs_order_and_effective_sound_selection() {
        assert_eq!(
            SettingsTab::all(),
            [
                SettingsTab::General,
                SettingsTab::Privacy,
                SettingsTab::CaptureOcr,
                SettingsTab::QuickReply,
                SettingsTab::Sound,
                SettingsTab::Hotkeys,
                SettingsTab::System,
            ]
        );
        let items = vec![
            sound::SoundItem {
                file: "noti-bells.mp3".into(),
                name: "Bells".into(),
            },
            sound::SoundItem {
                file: "noti-pop.mp3".into(),
                name: "Pop".into(),
            },
        ];
        assert_eq!(
            resolve_effective_sound_file("", &items, "noti-pop.mp3"),
            "noti-pop.mp3"
        );
        assert_eq!(
            resolve_effective_sound_file("noti-bells.mp3", &items, "noti-pop.mp3"),
            "noti-bells.mp3"
        );
        assert_eq!(
            resolve_effective_sound_file("missing.mp3", &items, ""),
            "noti-bells.mp3"
        );
    }

    #[test]
    fn settings_quick_search_matches_vi_and_en_keywords() {
        assert_eq!(match_settings_tabs_by_query("").len(), 7);
        assert!(match_settings_tabs_by_query("backup").contains(&SettingsTab::System));
        assert!(match_settings_tabs_by_query("sao lưu").contains(&SettingsTab::System));
        assert!(match_settings_tabs_by_query("sao luu").contains(&SettingsTab::System));
        assert!(match_settings_tabs_by_query("đa hồ sơ").contains(&SettingsTab::System));
        assert_eq!(
            match_settings_tabs_by_query("pin").first().copied(),
            Some(SettingsTab::Privacy)
        );
        assert_eq!(
            match_settings_tabs_by_query("khoá").first().copied(),
            Some(SettingsTab::Privacy)
        );
        assert_eq!(
            match_settings_tabs_by_query("snippet").first().copied(),
            Some(SettingsTab::QuickReply)
        );
        assert_eq!(
            match_settings_tabs_by_query("ocr").first().copied(),
            Some(SettingsTab::CaptureOcr)
        );
        assert_eq!(
            match_settings_tabs_by_query("webcam").first().copied(),
            Some(SettingsTab::Sound)
        );
        assert_eq!(
            match_settings_tabs_by_query("phim tat").first().copied(),
            Some(SettingsTab::Hotkeys)
        );
        assert_eq!(
            match_settings_tabs_by_query("wallpaper").first().copied(),
            Some(SettingsTab::General)
        );
        assert!(match_settings_tabs_by_query("zzzz-no-such-setting").is_empty());
    }
}
