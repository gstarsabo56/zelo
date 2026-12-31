//! Hệ thống giao diện và bảng màu chủ đề cho Zelo Work OS (GPUI).
//!
//! Hỗ trợ **Obsidian Slate (Dark)**, **OLED True Black** và **Warm Architectural Paper (Light)**,
//! chuyển đổi tức thì cùng với đồng bộ `gpui_component::ThemeMode`.

pub(crate) mod custom_font;

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use gpui::{App, FontFallbacks, Hsla, Window, WindowAppearance};
use gpui_component::{Theme, ThemeMode};

/// Phông chữ hệ thống mặc định sắc nét chuẩn bản địa (giống Chrome / Antigravity):
/// - Windows: `"Segoe UI"` (TrueType hinting gốc cho DirectWrite / ClearType)
/// - macOS: `".AppleSystemUIFont"` (SF Pro)
/// - Linux: `"Inter"`
#[cfg(target_os = "windows")]
pub const NATIVE_UI_FONT_FAMILY: &str = "Segoe UI";
#[cfg(target_os = "macos")]
pub const NATIVE_UI_FONT_FAMILY: &str = ".AppleSystemUIFont";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const NATIVE_UI_FONT_FAMILY: &str = "Inter";

static SYSTEM_LIGHT_APPEARANCE: AtomicBool = AtomicBool::new(false);
static OLED_DARK: AtomicBool = AtomicBool::new(false);

pub fn set_oled_dark(enabled: bool) {
    OLED_DARK.store(enabled, Ordering::Relaxed);
}

// 0 = unsynced, 1 = dark, 2 = light, 3 = OLED
static SYNCED_THEME_STATE: AtomicU8 = AtomicU8::new(0);
// 0 = system (native), 1 = Inter, 2 = Be Vietnam Pro, 3 = custom
static ACTIVE_FONT_PREF: AtomicU8 = AtomicU8::new(0);
/// Màu chủ đạo đang kích hoạt (`0x00RRGGBB`, `0xFF00_0000` = dùng mặc định Deep Pine / Bright Pine).
const DEFAULT_PRIMARY_SENTINEL: u32 = 0xFF00_0000;
static ACTIVE_PRIMARY_RGB: AtomicU32 = AtomicU32::new(DEFAULT_PRIMARY_SENTINEL);
static SYNCED_PRIMARY_RGB: AtomicU32 = AtomicU32::new(u32::MAX);

/// Bộ màu chủ đạo (Primary) dựng sẵn cho Thiết lập -> Giao diện & hiển thị.
pub const PRIMARY_PRESETS: &[(&str, &str, &str)] = &[
    ("#0f766e", "Thông trầm", "Deep Pine"),
    ("#4f46e5", "Chàm đá phiến", "Slate Indigo"),
    ("#b45309", "Hổ phách trầm", "Amber Ochre"),
    ("#52525b", "Than chì", "Graphite"),
    ("#be123c", "Đỏ thẫm", "Crimson"),
    ("#15803d", "Rừng thông", "Forest"),
    ("#2563eb", "Xanh coban", "Cobalt"),
];

/// Giải mã chuỗi mã màu hex (`#rrggbb`, `rrggbb`, `#rgb`) thành RGB 24-bit.
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let s = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok()
    } else if s.len() == 3 {
        let mut out = 0u32;
        for ch in s.chars() {
            let d = ch.to_digit(16)?;
            out = (out << 8) | (d << 4) | d;
        }
        Some(out)
    } else {
        None
    }
}

/// Cập nhật màu chủ đạo toàn cục từ cấu hình (mặc định Deep Pine / Bright Pine hoặc mã `#rrggbb` bất kỳ).
pub fn set_primary_color(raw: &str) {
    let next = match parse_hex_rgb(raw) {
        Some(rgb)
            if rgb != 0x0b7cff
                && rgb != 0x3b82f6
                && rgb != 0x0f766e
                && rgb != 0x14b8a6 =>
        {
            rgb & 0x00ff_ffff
        }
        _ => DEFAULT_PRIMARY_SENTINEL,
    };
    ACTIVE_PRIMARY_RGB.store(next, Ordering::Relaxed);
}

/// Mã RGB 24-bit của màu chủ đạo hiện hành (trả về mặc định Deep Pine / Bright Pine nếu chưa tuỳ chỉnh).
#[inline]
pub fn current_primary_rgb(is_light: bool) -> u32 {
    resolve_primary_rgb(ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed), is_light).1
}

/// Chuyển màu RGB 24-bit sang hệ HSV (`h`: `0.0..360.0`, `s`: `0.0..=1.0`, `v`: `0.0..=1.0`).
pub fn rgb_to_hsv(rgb: u32) -> (f32, f32, f32) {
    let r = (((rgb >> 16) & 0xff) as f32) / 255.0;
    let g = (((rgb >> 8) & 0xff) as f32) / 255.0;
    let b = ((rgb & 0xff) as f32) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

/// Chuyển hệ màu HSV (`h`: `0.0..360.0`, `s`: `0.0..=1.0`, `v`: `0.0..=1.0`) về RGB 24-bit.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = if h.is_finite() { h.rem_euclid(360.0) } else { 0.0 };
    let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// Pha trộn tuyến tính hai màu RGB 24-bit (`t = 0.0 -> a`, `t = 1.0 -> b`).
#[inline]
pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let ar = ((a >> 16) & 0xff) as f32;
    let ag = ((a >> 8) & 0xff) as f32;
    let ab = (a & 0xff) as f32;
    let br = ((b >> 16) & 0xff) as f32;
    let bg = ((b >> 8) & 0xff) as f32;
    let bb = (b & 0xff) as f32;
    let r = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
    let g = (ag + (bg - ag) * t).round().clamp(0.0, 255.0) as u32;
    let bl = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | bl
}

/// Độ chói tương đối chuẩn WCAG 2.1 (`0.0` đen tuyệt đối .. `1.0` trắng tuyệt đối).
#[inline]
pub fn relative_luminance(rgb: u32) -> f32 {
    fn lin(c: u32) -> f32 {
        let s = (c as f32) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = lin((rgb >> 16) & 0xff);
    let g = lin((rgb >> 8) & 0xff);
    let b = lin(rgb & 0xff);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Chọn màu chữ/icon đối lập tương phản cao trên nền `bg_rgb`:
/// nền sáng (`L > 0.24`) dùng mực tối `#0b1220`, nền đậm dùng trắng `#ffffff`.
#[inline]
pub fn contrast_ink_rgb(bg_rgb: u32) -> u32 {
    if relative_luminance(bg_rgb) > 0.24 {
        0x0b1220
    } else {
        0xffffff
    }
}

/// Trả về `Hsla` chữ/icon đối lập cho bất kỳ màu nền RGB 24-bit nào.
#[inline]
pub fn contrast_ink_for_rgb(bg_rgb: u32) -> Hsla {
    hex(contrast_ink_rgb(bg_rgb))
}

/// Tự động hiệu chỉnh sắc độ chữ/icon màu `rgb` để luôn rõ nét trên nền Dark hoặc Light.
pub fn readable_accent_fg_rgb(rgb: u32, is_dark: bool) -> u32 {
    let mut cur = rgb & 0x00ff_ffff;
    if is_dark {
        for _ in 0..8 {
            if relative_luminance(cur) >= 0.34 {
                break;
            }
            cur = mix_rgb(cur, 0xffffff, 0.22);
        }
    } else {
        for _ in 0..8 {
            if relative_luminance(cur) <= 0.22 {
                break;
            }
            cur = mix_rgb(cur, 0x0b1220, 0.22);
        }
    }
    cur
}

/// Cập nhật lựa chọn phông chữ toàn cục.
pub fn set_ui_font_pref(pref: &str) {
    let code = match pref.trim() {
        "inter" => 1,
        "be_vietnam_pro" => 2,
        key if custom_font::is_custom(key) => 3,
        _ => 0,
    };
    ACTIVE_FONT_PREF.store(code, Ordering::Relaxed);
}

/// Tên họ phông chữ đang áp dụng cho mọi cửa sổ GPUI.
#[inline]
pub fn current_ui_font_family() -> gpui::SharedString {
    match ACTIVE_FONT_PREF.load(Ordering::Relaxed) {
        1 => "Inter".into(),
        2 => "Be Vietnam Pro".into(),
        3 => custom_font::family().unwrap_or_else(|| NATIVE_UI_FONT_FAMILY.into()),
        _ => NATIVE_UI_FONT_FAMILY.into(),
    }
}

/// Byte font Be Vietnam Pro Regular nhúng sẵn (dùng chung cho UI + rasterizer ảnh chụp).
pub const BE_VIETNAM_PRO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/BeVietnamPro-Regular.ttf");

/// Byte font Be Vietnam Pro Bold nhúng sẵn (dùng chung cho UI + rasterizer ảnh chụp).
pub const BE_VIETNAM_PRO_BOLD: &[u8] =
    include_bytes!("../../assets/fonts/BeVietnamPro-Bold.ttf");

/// Nạp sẵn 8 face tĩnh OFL (4 Inter + 4 Be Vietnam Pro) để người dùng đổi phông tức thì
/// trong Cài đặt → Chung mà không phụ thuộc font cài sẵn trên máy.
pub fn bundled_ui_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Bold.ttf")),
        Cow::Borrowed(BE_VIETNAM_PRO_REGULAR),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BeVietnamPro-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BeVietnamPro-SemiBold.ttf")),
        Cow::Borrowed(BE_VIETNAM_PRO_BOLD),
    ]
}

/// Shared emoji & symbol fallback chain prioritizing the synthesized Zalo Emoji `sbix` font.
pub fn emoji_font_fallbacks() -> FontFallbacks {
    let mut families = vec![
        "Zalo Emoji".into(),
        "Segoe UI Emoji".into(),
        "Twemoji".into(),
        "Twitter Color Emoji".into(),
        "Apple Color Emoji".into(),
        "Noto Emoji".into(),
        "Noto Sans Symbols 2".into(),
        "Noto Sans Symbols".into(),
        "Symbola".into(),
    ];
    if ACTIVE_FONT_PREF.load(Ordering::Relaxed) == 3 {
        // DirectWrite chỉ tìm phông dự phòng trong bộ phông của hệ thống.
        #[cfg(target_os = "windows")]
        families.push("Segoe UI".into());
        #[cfg(not(target_os = "windows"))]
        families.push("Be Vietnam Pro".into());
    }
    FontFallbacks::from_fonts(families)
}

/// Update the cached OS appearance so `"system"` theme resolves dynamically to light or dark.
pub fn sync_window_appearance(appearance: WindowAppearance) -> bool {
    let is_light = matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    SYSTEM_LIGHT_APPEARANCE.swap(is_light, Ordering::Relaxed) != is_light
}

/// Chuyển mã màu RGB 24-bit (vd `0x070a10`) thành `gpui::Hsla` (alpha = 1.0).
#[inline]
pub fn hex(v: u32) -> Hsla {
    gpui::rgb(v).into()
}

/// Chuyển mã màu RGB 24-bit kèm độ mờ `a` (`0.0..=1.0`) thành `gpui::Hsla`.
#[inline]
pub fn hexa(v: u32, a: f32) -> Hsla {
    let mut c = gpui::rgb(v);
    c.a = a.clamp(0.0, 1.0);
    c.into()
}

/// Bảng màu toàn cục Zelo Work OS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub is_dark: bool,
    pub is_oled: bool,
    pub canvas: Hsla,
    pub pane_border: Hsla,
    pub control_track: Hsla,
    pub bg: Hsla,
    pub bg2: Hsla,
    pub rail: Hsla,
    pub rail_fg: Hsla,
    pub rail_ink_rgb: u32,
    pub rail_ink: Hsla,
    pub rail_hover: Hsla,
    pub rail_active: Hsla,
    pub panel2: Hsla,
    pub chat_bg: Hsla,
    pub surface: Hsla,
    pub surface2: Hsla,
    pub surface3: Hsla,
    pub glass: Hsla,
    pub border: Hsla,
    pub line_soft: Hsla,
    pub border_strong: Hsla,
    pub pinned_bg: Hsla,
    pub composer_bg: Hsla,
    pub hover_subtle: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent_rgb: u32,
    pub accent: Hsla,
    pub accent2: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    pub accent_ink: Hsla,
    pub accent_grad_start: Hsla,
    pub accent_grad_end: Hsla,
    pub accent_grad_hover_start: Hsla,
    pub accent_grad_hover_end: Hsla,
    pub badge: Hsla,
    pub green: Hsla,
    pub mine: Hsla,
    pub mine_border: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub danger_border: Hsla,
    pub star: Hsla,
    pub amber: Hsla,
    pub amber_soft: Hsla,
    pub amber_border: Hsla,
    pub online_dot: Hsla,
    pub overlay: Hsla,
    pub scrim: Hsla,
    pub dock_bg: Hsla,
    pub dock_border: Hsla,
    pub badge_fg: Hsla,
    pub stage_bg: Hsla,
    pub stage_surface: Hsla,
    pub stage_border: Hsla,
    pub stage_text: Hsla,
    pub stage_muted: Hsla,
}

/// Alias tương thích cho các module tham chiếu `ThemePalette`.
#[allow(dead_code)]
pub type ThemePalette = Palette;

/// Returns whether the configured theme (`"light"`, `"dark"`, or `"system"`) resolves to light mode.
#[inline]
pub fn is_light_theme(theme: &str) -> bool {
    let t = theme.trim();
    t.eq_ignore_ascii_case("light")
        || (t.eq_ignore_ascii_case("system") && SYSTEM_LIGHT_APPEARANCE.load(Ordering::Relaxed))
}

#[inline]
fn resolve_primary_rgb(primary_raw: u32, is_light: bool) -> (bool, u32) {
    if primary_raw == DEFAULT_PRIMARY_SENTINEL {
        (true, if is_light { 0x0f766e } else { 0x14b8a6 })
    } else {
        (false, primary_raw & 0x00ff_ffff)
    }
}

/// Bảng màu Obsidian Slate (Dark mặc định của Zelo Work OS).
pub fn dark_palette() -> Palette {
    dark_palette_for(ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed))
}

fn dark_palette_for(primary_raw: u32) -> Palette {
    let (is_default, acc_rgb) = resolve_primary_rgb(primary_raw, false);
    let acc2_rgb = if is_default {
        0x2dd4bf
    } else {
        mix_rgb(acc_rgb, 0xffffff, 0.20)
    };
    let acc_fg_rgb = if is_default {
        0x2dd4bf
    } else {
        readable_accent_fg_rgb(acc_rgb, true)
    };
    let ink_rgb = contrast_ink_rgb(acc_rgb);
    let mine_rgb = if is_default {
        0x132a29
    } else {
        mix_rgb(0x141820, acc_rgb, 0.24)
    };
    let mine_bd_rgb = if is_default {
        0x1f4745
    } else {
        mix_rgb(acc_rgb, 0xffffff, 0.25)
    };
    let (g0, g1, gh0, gh1) = if is_default {
        (0x14b8a6, 0x0d9488, 0x2dd4bf, 0x14b8a6)
    } else {
        (
            mix_rgb(acc_rgb, 0xffffff, 0.16),
            mix_rgb(acc_rgb, 0x0b1220, 0.22),
            mix_rgb(acc_rgb, 0xffffff, 0.26),
            mix_rgb(acc_rgb, 0x0b1220, 0.12),
        )
    };

    Palette {
        is_dark: true,
        is_oled: false,
        canvas: hex(0x090b0e),
        pane_border: hex(0x252c38),
        control_track: hexa(0x090b0e, 0.70),
        bg: hex(0x101318),
        bg2: hex(0x11141a),
        rail: hex(0x101318),
        rail_fg: hex(0x939aa8),
        rail_ink_rgb: 0xf3f4f6,
        rail_ink: hex(0xf3f4f6),
        rail_hover: hex(0x1a1f29),
        rail_active: hexa(acc_rgb, 0.16),
        panel2: hex(0x11141a),
        chat_bg: hex(0x141820),
        surface: hex(0x141820),
        surface2: hex(0x1a1f29),
        surface3: hex(0x212734),
        glass: hexa(0x141820, 0.96),
        border: hex(0x252c38),
        line_soft: hex(0x1d232e),
        border_strong: hex(0x323b4c),
        pinned_bg: hexa(0x1a1f29, 0.94),
        composer_bg: hex(0x141820),
        hover_subtle: hexa(0xffffff, 0.055),
        text: hex(0xf3f4f6),
        text2: hex(0xd1d5db),
        muted: hex(0x939aa8),
        faint: hex(0x687082),
        accent_rgb: acc_rgb,
        accent: hex(acc_rgb),
        accent2: hex(acc2_rgb),
        accent_fg: hex(acc_fg_rgb),
        accent_soft: hexa(acc_rgb, 0.16),
        accent_border: hexa(acc2_rgb, 0.30),
        accent_ink: hex(ink_rgb),
        accent_grad_start: hex(g0),
        accent_grad_end: hex(g1),
        accent_grad_hover_start: hex(gh0),
        accent_grad_hover_end: hex(gh1),
        badge: hex(0xe53935),
        green: hex(0x2dd4bf),
        mine: hex(mine_rgb),
        mine_border: if is_default {
            hex(mine_bd_rgb)
        } else {
            hexa(mine_bd_rgb, 0.28)
        },
        danger: hex(0xf87171),
        danger_soft: hexa(0xf87171, 0.15),
        danger_border: hexa(0xf87171, 0.36),
        star: hex(0xf59e0b),
        amber: hex(0xf59e0b),
        amber_soft: hexa(0xf59e0b, 0.15),
        amber_border: hexa(0xf59e0b, 0.36),
        online_dot: hex(0x22c55e),
        overlay: hexa(0x05070a, 0.72),
        scrim: hexa(0x05070a, 0.56),
        dock_bg: hexa(0x12151b, 0.94),
        dock_border: hex(0x242934),
        badge_fg: hex(0xffffff),
        stage_bg: hex(0x090b0e),
        stage_surface: hex(0x12151b),
        stage_border: hex(0x242934),
        stage_text: hex(0xf1f3f5),
        stage_muted: hex(0x8e95a3),
    }
}

/// Nền khung ngoài tắt hẳn điểm ảnh OLED True Black; các khung nổi giữ viền tóc và tách lớp rõ.
fn oled_palette() -> Palette {
    oled_palette_for(ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed))
}

fn oled_palette_for(primary_raw: u32) -> Palette {
    let dark = dark_palette_for(primary_raw);
    let black = hex(0x000000);
    let is_default = primary_raw == DEFAULT_PRIMARY_SENTINEL;
    let mine_rgb = if is_default {
        0x0d2120
    } else {
        mix_rgb(0x0a0c0f, dark.accent_rgb, 0.26)
    };
    let mine_bd_rgb = if is_default {
        0x2dd4bf
    } else {
        mix_rgb(dark.accent_rgb, 0xffffff, 0.25)
    };
    Palette {
        is_oled: true,
        canvas: black,
        pane_border: hex(0x1f242d),
        bg: hex(0x080a0d),
        bg2: hex(0x0e1117),
        rail: hex(0x080a0d),
        chat_bg: hex(0x0a0c0f),
        panel2: hex(0x0e1117),
        glass: hexa(0x0a0c0f, 0.96),
        control_track: black,
        rail_fg: hex(0x8e95a3),
        rail_hover: hex(0x11141b),
        rail_active: hexa(dark.accent_rgb, 0.18),
        surface: hex(0x0a0c0f),
        surface2: hex(0x11141b),
        surface3: hex(0x191e28),
        pinned_bg: hex(0x0e1117),
        composer_bg: hex(0x11141b),
        hover_subtle: hexa(0xffffff, 0.07),
        border: hex(0x1a1f28),
        border_strong: hex(0x282f3d),
        line_soft: hex(0x141821),
        text: hex(0xf1f3f5),
        text2: hex(0xc8ced8),
        muted: hex(0x8e95a3),
        faint: hex(0x636a78),
        accent_soft: hexa(dark.accent_rgb, 0.18),
        mine: hex(mine_rgb),
        mine_border: hexa(mine_bd_rgb, 0.30),
        danger_soft: hexa(0xf87171, 0.18),
        danger_border: hexa(0xf87171, 0.40),
        amber_soft: hexa(0xf59e0b, 0.16),
        amber_border: hexa(0xf59e0b, 0.40),
        overlay: hexa(0x000000, 0.78),
        scrim: hexa(0x000000, 0.64),
        dock_bg: hexa(0x0a0c0f, 0.94),
        dock_border: hex(0x1f242d),
        stage_bg: black,
        stage_surface: hex(0x0a0c0f),
        stage_border: hex(0x1f242d),
        ..dark
    }
}

/// Chỉ nội suy nền của hộp Thiết lập trong lúc xoay biểu tượng OLED.
pub(super) fn transition_oled_surfaces(mut pal: Palette, level: f32) -> Palette {
    let (slate, oled) = if pal.is_oled {
        (dark_palette(), pal)
    } else {
        (pal, oled_palette())
    };
    let mix = |from: Hsla, to: Hsla| {
        from.alpha(1.0)
            .blend(to.alpha(level))
            .alpha(from.a + (to.a - from.a) * level)
    };
    pal.canvas = mix(slate.canvas, oled.canvas);
    pal.pane_border = mix(slate.pane_border, oled.pane_border);
    pal.glass = mix(slate.glass, oled.glass);
    pal.control_track = mix(slate.control_track, oled.control_track);
    pal.surface = mix(slate.surface, oled.surface);
    pal.surface2 = mix(slate.surface2, oled.surface2);
    pal.surface3 = mix(slate.surface3, oled.surface3);
    pal
}

/// Bảng màu Warm Architectural Paper (Light mặc định của Zelo Work OS).
pub fn light_palette() -> Palette {
    light_palette_for(ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed))
}

fn light_palette_for(primary_raw: u32) -> Palette {
    let (is_default, acc_rgb) = resolve_primary_rgb(primary_raw, true);
    let acc2_rgb = if is_default {
        0x115e59
    } else {
        mix_rgb(acc_rgb, 0x0b1220, 0.12)
    };
    let acc_fg_rgb = if is_default {
        0x0f766e
    } else {
        readable_accent_fg_rgb(acc_rgb, false)
    };
    let ink_rgb = contrast_ink_rgb(acc_rgb);
    let rail_ink = 0x18181b;
    let mine_rgb = if is_default {
        0xeef6f4
    } else {
        mix_rgb(0xfdfcfa, acc_rgb, 0.12)
    };
    let mine_bd_rgb = if is_default {
        0xcde5e0
    } else {
        mix_rgb(0xfdfcfa, acc_rgb, 0.32)
    };
    let (g0, g1, gh0, gh1) = if is_default {
        (0x13847b, 0x0f766e, 0x0f766e, 0x115e59)
    } else {
        (
            mix_rgb(acc_rgb, 0xffffff, 0.14),
            mix_rgb(acc_rgb, 0x0b1220, 0.20),
            mix_rgb(acc_rgb, 0xffffff, 0.24),
            mix_rgb(acc_rgb, 0x0b1220, 0.10),
        )
    };

    Palette {
        is_dark: false,
        is_oled: false,
        canvas: hex(0xeceae3),
        pane_border: hex(0xdfdbd0),
        control_track: hex(0xeae6dc),
        bg: hex(0xf6f4ee),
        bg2: hex(0xf5f3ec),
        rail: hex(0xf6f4ee),
        rail_fg: hex(0x66635b),
        rail_ink_rgb: rail_ink,
        rail_ink: hex(rail_ink),
        rail_hover: hex(0xeae6dc),
        rail_active: hexa(acc_rgb, 0.10),
        panel2: hex(0xf6f4ee),
        chat_bg: hex(0xfdfcfa),
        surface: hex(0xfdfcfa),
        surface2: hex(0xf2efe7),
        surface3: hex(0xeae6dc),
        glass: hexa(0xfdfcfa, 0.96),
        border: hex(0xdfdbd0),
        line_soft: hex(0xebe8df),
        border_strong: hex(0xc9c4b8),
        pinned_bg: hex(0xf2efe7),
        composer_bg: hex(0xfdfcfa),
        hover_subtle: hex(0xeae6dc),
        text: hex(0x18181b),
        text2: hex(0x3f3f46),
        muted: hex(0x66635b),
        faint: hex(0x8c897f),
        accent_rgb: acc_rgb,
        accent: hex(acc_rgb),
        accent2: hex(acc2_rgb),
        accent_fg: hex(acc_fg_rgb),
        accent_soft: hexa(acc_rgb, 0.11),
        accent_border: hexa(acc_rgb, 0.28),
        accent_ink: hex(ink_rgb),
        accent_grad_start: hex(g0),
        accent_grad_end: hex(g1),
        accent_grad_hover_start: hex(gh0),
        accent_grad_hover_end: hex(gh1),
        badge: hex(0xdc2626),
        green: hex(0x0f766e),
        mine: hex(mine_rgb),
        mine_border: hex(mine_bd_rgb),
        danger: hex(0xdc2626),
        danger_soft: hexa(0xdc2626, 0.10),
        danger_border: hexa(0xdc2626, 0.30),
        star: hex(0xb45309),
        amber: hex(0xb45309),
        amber_soft: hexa(0xb45309, 0.11),
        amber_border: hexa(0xb45309, 0.30),
        online_dot: hex(0x16a34a),
        overlay: hexa(0x18181b, 0.42),
        scrim: hexa(0x18181b, 0.28),
        dock_bg: hexa(0xfaf9f6, 0.96),
        dock_border: hex(0xddd9ce),
        badge_fg: hex(0xffffff),
        stage_bg: hex(0x090b0e),
        stage_surface: hex(0x12151b),
        stage_border: hex(0x242934),
        stage_text: hex(0xf1f3f5),
        stage_muted: hex(0x8e95a3),
    }
}

type PaletteCacheKey = (u8, bool, u32);
type PaletteCacheEntry = Option<(PaletteCacheKey, Palette)>;

thread_local! {
    static PALETTE_CACHE: RefCell<PaletteCacheEntry> = const { RefCell::new(None) };
}

/// Trả về bảng màu với tham số tường minh, lưu cache thread-local theo `(theme_name_id, oled_dark, primary_rgb)`
/// để tránh tính lại HSV/độ tương phản nhiều lần trong cùng một khung hình 120Hz.
pub fn palette_with_options(is_light: bool, oled_dark: bool, primary_raw: u32) -> Palette {
    let theme_name_id = u8::from(is_light);
    let oled = !is_light && oled_dark;
    let key = (theme_name_id, oled, primary_raw);
    PALETTE_CACHE.with(|cache| {
        if let Some((cached_key, cached_pal)) = *cache.borrow() {
            if cached_key == key {
                return cached_pal;
            }
        }
        let pal = if is_light {
            light_palette_for(primary_raw)
        } else if oled {
            oled_palette_for(primary_raw)
        } else {
            dark_palette_for(primary_raw)
        };
        *cache.borrow_mut() = Some((key, pal));
        pal
    })
}

/// Trả về bảng màu ứng với `shell_settings.theme` (`"light"` | `"dark"` | `"system"`).
pub fn palette(theme: &str) -> Palette {
    let is_light = is_light_theme(theme);
    let oled = !is_light && OLED_DARK.load(Ordering::Relaxed);
    let primary_raw = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed);
    palette_with_options(is_light, oled, primary_raw)
}

/// Đồng bộ chế độ sáng/tối của `gpui_component::Theme` khớp với `shell_settings.theme`.
///
/// An toàn để gọi nhiều lần: chỉ gọi `Theme::change` khi `mode` thực sự thay đổi
/// nhằm tránh làm mới cửa sổ thừa mỗi frame.
pub fn sync_gpui_component_theme(theme: &str, window: Option<&mut Window>, cx: &mut App) {
    if let Some(win) = window.as_deref() {
        sync_window_appearance(win.appearance());
    }
    let light = is_light_theme(theme);
    let target = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let target_tag: u8 = if light { 2 } else if OLED_DARK.load(Ordering::Relaxed) { 3 } else { 1 };
    let mode_changed = cx
        .try_global::<Theme>()
        .map(|t| t.mode != target)
        .unwrap_or(true);
    if mode_changed {
        Theme::change(target, window, cx);
    }
    let active_font = current_ui_font_family();
    let active_primary = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed);
    if cx.has_global::<Theme>()
        && (mode_changed
            || SYNCED_THEME_STATE.load(Ordering::Relaxed) != target_tag
            || SYNCED_PRIMARY_RGB.load(Ordering::Relaxed) != active_primary
            || Theme::global(cx).font_family != active_font
            || Theme::global(cx).font_size != super::zoom::px(16.0))
    {
        let pal = palette(theme);
        Theme::update(cx, |th| {
            th.font_family = active_font;
            th.font_size = super::zoom::px(16.0);
            th.mono_font_size = super::zoom::px(13.0);
            apply_component_palette(th, pal);
        });
        SYNCED_THEME_STATE.store(target_tag, Ordering::Relaxed);
        SYNCED_PRIMARY_RGB.store(active_primary, Ordering::Relaxed);
    }
}

fn selection_contrast(bg: Hsla, selection: Hsla) -> f32 {
    let luminance = |color: Hsla| {
        let rgb = color.to_rgb();
        let byte = |channel: f32| (channel * 255.0).round() as u32;
        relative_luminance((byte(rgb.r) << 16) | (byte(rgb.g) << 8) | byte(rgb.b))
    };
    let a = luminance(bg);
    let b = luminance(bg.blend(selection));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn text_selection_color(pal: &Palette) -> Hsla {
    // Đo sau khi pha lên cả nền tin nhắn đến (`surface`/`surface2`) và tin nhắn đi (`mine`).
    if [pal.surface, pal.surface2, pal.mine]
        .into_iter()
        .any(|bg| selection_contrast(bg, pal.accent_soft) < 1.14)
    {
        pal.accent_fg.alpha(0.22)
    } else {
        pal.accent_soft
    }
}

fn apply_component_palette(th: &mut Theme, pal: Palette) {
    let c = &mut th.colors;
    c.background = pal.bg;
    c.foreground = pal.text;
    c.border = pal.border;
    c.input = pal.border_strong;
    c.ring = pal.accent;
    c.caret = pal.accent_fg;
    c.selection = text_selection_color(&pal);
    c.accent = pal.surface3;
    c.accent_foreground = pal.text;
    c.muted = pal.surface2;
    c.muted_foreground = pal.muted;
    c.popover = pal.surface;
    c.popover_foreground = pal.text;
    c.primary = pal.accent;
    c.primary_hover = pal.accent2;
    c.primary_active = pal.accent;
    c.primary_foreground = pal.accent_ink;
    c.secondary = pal.surface2;
    c.secondary_hover = pal.surface3;
    c.secondary_active = pal.surface3;
    c.secondary_foreground = pal.text2;
    c.danger = pal.danger;
    c.danger_hover = pal.danger;
    c.danger_active = pal.danger;
    c.danger_foreground = if pal.is_dark {
        contrast_ink_for_rgb(0xf87171)
    } else {
        pal.badge_fg
    };
    c.link = pal.accent_fg;
    c.link_hover = pal.accent2;
    c.link_active = pal.accent;
    c.list = pal.bg2;
    c.list_hover = pal.hover_subtle;
    c.list_active = pal.accent_soft;
    c.list_active_border = pal.accent;
    c.sidebar = pal.bg2;
    c.sidebar_foreground = pal.text;
    c.sidebar_border = pal.border;
    c.sidebar_accent = pal.surface2;
    c.sidebar_accent_foreground = pal.text;
    c.scrollbar = gpui::transparent_black();
    c.scrollbar_thumb = if pal.is_dark {
        hexa(0x8e95a3, 0.28)
    } else {
        hexa(0x18181b, 0.20)
    };
    c.scrollbar_thumb_hover = if pal.is_dark {
        hexa(0xc8ced8, 0.44)
    } else {
        hexa(0x18181b, 0.36)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oled_uses_black_panels_and_distinct_message_surfaces() {
        let pal = oled_palette();
        assert!(pal.is_dark && pal.is_oled);
        assert_eq!(pal.canvas, hex(0x000000));
        assert_eq!(pal.bg, hex(0x080a0d));
        assert_eq!(pal.surface, hex(0x0a0c0f));
        assert_eq!(pal.chat_bg, hex(0x0a0c0f));
        assert_eq!(pal.pane_border, hex(0x1f242d));
        assert_ne!(pal.bg, pal.canvas);
        assert_ne!(pal.surface, pal.canvas);
        assert_ne!(pal.surface2, pal.surface);
        assert_ne!(pal.mine, pal.surface);
        assert_ne!(dark_palette().canvas, pal.canvas);
        assert_ne!(dark_palette().chat_bg, pal.chat_bg);
        assert!(!palette("light").is_oled);
    }

    #[test]
    fn palette_switches_dark_and_light() {
        let d = palette("dark");
        let l = palette("light");
        assert!(d.is_dark);
        assert!(!l.is_dark);
        assert_ne!(d.canvas, l.canvas);
        assert_ne!(d.pane_border, l.pane_border);
        assert_ne!(d.bg, l.bg);
        assert_ne!(d.chat_bg, l.chat_bg);
        assert_ne!(d.mine, l.mine);
    }

    #[test]
    fn selection_stays_visible_when_primary_matches_message_background() {
        // Chỉ đổi bản sao bảng màu để không ảnh hưởng các test chạy song song.
        for (mut pal, primary, mine) in [
            (light_palette(), 0xffffff, 0xffffff),
            (light_palette(), 0xf0f9ff, 0xfdfeff),
            (dark_palette(), 0x000000, 0x090f19),
            (oled_palette(), 0x1b1b1e, 0x141417),
        ] {
            pal.accent_soft = hexa(primary, pal.accent_soft.a);
            pal.accent_fg = hex(readable_accent_fg_rgb(primary, pal.is_dark));
            pal.mine = hex(mine);
            let incoming = if pal.is_dark { pal.surface2 } else { pal.surface };
            let selection = text_selection_color(&pal);
            for bg in [incoming, pal.mine] {
                assert!(selection_contrast(bg, selection) >= 1.2, "primary #{primary:06x}");
            }
        }
    }

    #[test]
    fn selection_checks_sent_messages_even_when_received_messages_are_clear() {
        let mut pal = light_palette();
        let primary = 0xf13af1;
        pal.accent_soft = hexa(primary, pal.accent_soft.a);
        pal.accent_fg = hex(readable_accent_fg_rgb(primary, false));
        pal.mine = hex(mix_rgb(0xffffff, primary, 0.13));
        assert!(selection_contrast(pal.surface, pal.accent_soft) >= 1.14);
        assert!(selection_contrast(pal.mine, pal.accent_soft) < 1.14);
        assert!(selection_contrast(pal.mine, text_selection_color(&pal)) >= 1.14);
    }

    #[test]
    fn selection_keeps_default_blue_on_all_themes() {
        for pal in [light_palette(), dark_palette(), oled_palette()] {
            assert_eq!(text_selection_color(&pal), pal.accent_soft);
        }
    }

    #[test]
    fn hex_and_hexa_preserve_alpha() {
        let opaque = hex(0x0b7cff);
        assert!((opaque.a - 1.0).abs() < 1e-4);
        let soft = hexa(0x0b7cff, 0.16);
        assert!((soft.a - 0.16).abs() < 1e-4);
    }

    #[test]
    fn system_theme_follows_window_appearance() {
        sync_window_appearance(WindowAppearance::Light);
        assert!(is_light_theme("system"));
        assert!(!palette("system").is_dark);

        sync_window_appearance(WindowAppearance::Dark);
        assert!(!is_light_theme("system"));
        assert!(palette("system").is_dark);
    }

    #[test]
    fn bundled_ui_fonts_are_valid_ttf_faces() {
        set_ui_font_pref("system");
        assert_eq!(current_ui_font_family(), NATIVE_UI_FONT_FAMILY);
        set_ui_font_pref("inter");
        assert_eq!(current_ui_font_family(), "Inter");
        set_ui_font_pref("be_vietnam_pro");
        assert_eq!(current_ui_font_family(), "Be Vietnam Pro");
        set_ui_font_pref("system");
        let fonts = bundled_ui_fonts();
        assert_eq!(fonts.len(), 8);
        for data in fonts {
            assert!(data.len() > 32_768);
            assert!(data.starts_with(&[0x00, 0x01, 0x00, 0x00]));
        }
    }

    #[test]
    fn primary_color_contrast_ink_switches_for_bright_and_dark_hues() {
        assert_eq!(parse_hex_rgb("#0b7cff"), Some(0x0b7cff));
        assert_eq!(parse_hex_rgb("eab308"), Some(0xeab308));
        assert_eq!(parse_hex_rgb("#fff"), Some(0xffffff));
        assert_eq!(parse_hex_rgb("xyz"), None);

        // Màu đậm dùng chữ/icon trắng; màu sáng (kể cả Cam năng động #f97316) dùng mực tối đối lập.
        assert_eq!(contrast_ink_rgb(0x0b7cff), 0xffffff);
        assert_eq!(contrast_ink_rgb(0x8b5cf6), 0xffffff);
        assert_eq!(contrast_ink_rgb(0xe11d48), 0xffffff);
        assert_eq!(contrast_ink_rgb(0xf97316), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0x10b981), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0xeab308), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0x06b6d4), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0xffffff), 0x0b1220);

        // Chặn chuỗi hex giả dạng có dấu `+` hoặc nhiều `#`.
        assert_eq!(parse_hex_rgb("#+12345"), None);
        assert_eq!(parse_hex_rgb("###0b7cff"), None);
        assert_eq!(parse_hex_rgb("+00000"), None);

        // NaN / Inf không làm lệch màu hoặc panic.
        assert_eq!(hsv_to_rgb(f32::NAN, f32::INFINITY, f32::NEG_INFINITY), 0x000000);
        assert_eq!(mix_rgb(0x112233, 0xaabbcc, f32::NAN), 0x112233);

        // Mọi preset màu chủ đạo phải đạt tương phản >= 4.5:1 với contrast_ink_rgb.
        assert_eq!(PRIMARY_PRESETS[0].0, "#0f766e");
        for (hex_str, _, _) in PRIMARY_PRESETS {
            let bg = parse_hex_rgb(hex_str).expect("valid preset");
            let ink = contrast_ink_rgb(bg);
            let l1 = relative_luminance(bg);
            let l2 = relative_luminance(ink);
            let ratio = (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05);
            assert!(ratio >= 4.5, "preset {hex_str} contrast ratio too low: {ratio:.2}");
        }

        // Chữ accent trên nền tối luôn đủ sáng, trên nền sáng luôn đủ đậm.
        assert!(relative_luminance(readable_accent_fg_rgb(0x1e3a8a, true)) >= 0.34);
        assert!(relative_luminance(readable_accent_fg_rgb(0xeab308, false)) <= 0.22);

        // Chuyển đổi RGB <-> HSV khứ hồi chính xác.
        for sample in [0x0b7cff, 0x10b981, 0xeab308, 0xe11d48, 0x8b5cf6, 0x06b6d4] {
            let (h, s, v) = rgb_to_hsv(sample);
            let back = hsv_to_rgb(h, s, v);
            let dr = (((sample >> 16) & 0xff) as i32 - ((back >> 16) & 0xff) as i32).abs();
            let dg = (((sample >> 8) & 0xff) as i32 - ((back >> 8) & 0xff) as i32).abs();
            let db = ((sample & 0xff) as i32 - (back & 0xff) as i32).abs();
            assert!(dr <= 1 && dg <= 1 && db <= 1, "hsv roundtrip mismatch: {sample:#08x} vs {back:#08x}");
        }
    }

    #[test]
    fn palette_cache_tracks_theme_oled_and_primary_and_keeps_semantic_contrast() {
        let hsla_lum = |color: Hsla| {
            let rgb = color.to_rgb();
            let byte = |ch: f32| (ch * 255.0).round().clamp(0.0, 255.0) as u32;
            relative_luminance((byte(rgb.r) << 16) | (byte(rgb.g) << 8) | byte(rgb.b))
        };
        let contrast = |a: Hsla, b: Hsla| {
            let l1 = hsla_lum(a);
            let l2 = hsla_lum(b);
            (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
        };

        let d1 = palette_with_options(false, false, DEFAULT_PRIMARY_SENTINEL);
        let d2 = palette_with_options(false, false, DEFAULT_PRIMARY_SENTINEL);
        assert_eq!(d1, d2);

        let oled = palette_with_options(false, true, DEFAULT_PRIMARY_SENTINEL);
        assert!(oled.is_oled);
        assert_ne!(oled.bg, d1.bg);
        assert_ne!(oled.dock_bg, d1.dock_bg);

        let custom_dark = palette_with_options(false, false, 0x10b981);
        assert_eq!(custom_dark.accent_rgb, 0x10b981);
        assert_ne!(custom_dark.accent, d1.accent);

        let light = palette_with_options(true, true, DEFAULT_PRIMARY_SENTINEL);
        assert!(!light.is_dark && !light.is_oled);
        assert_ne!(light.dock_bg, d1.dock_bg);
        assert_ne!(light.danger_soft, d1.danger_soft);

        // Kiểm tra tương phản semantic tokens ở cả 3 chế độ (Dark, OLED, Light).
        for pal in [d1, oled, light, custom_dark] {
            assert!(
                contrast(pal.text, pal.bg) >= 12.0,
                "text on bg contrast too low"
            );
            assert!(
                contrast(pal.text, pal.surface) >= 12.0,
                "text on surface contrast too low"
            );
            assert!(
                contrast(pal.text, pal.canvas) >= 12.0,
                "text on canvas contrast too low"
            );
            assert!(
                contrast(pal.text, pal.mine) >= 7.0,
                "text on mine bubble contrast too low"
            );
            assert!(
                contrast(pal.text2, pal.surface) >= 7.0,
                "text2 on surface contrast too low"
            );
            assert!(
                contrast(pal.muted, pal.surface) >= 4.5,
                "muted on surface contrast too low"
            );
            assert!(
                contrast(pal.accent_fg, pal.surface) >= 4.5,
                "accent_fg on surface contrast too low"
            );
            assert!(
                contrast(pal.green, pal.surface) >= 4.5,
                "green on surface contrast too low"
            );
            assert!(
                contrast(pal.danger, pal.surface) >= 4.5,
                "danger on surface contrast too low"
            );
            assert!(
                contrast(pal.amber, pal.surface) >= 4.5,
                "amber on surface contrast too low"
            );
            assert!(
                contrast(pal.stage_text, pal.stage_bg) >= 10.0,
                "stage_text contrast too low"
            );
            assert!(
                contrast(pal.stage_muted, pal.stage_bg) >= 5.0,
                "stage_muted contrast too low"
            );
            assert!(
                contrast(pal.badge_fg, pal.badge) >= 3.0,
                "badge_fg contrast too low"
            );
            let danger_ink = if pal.is_dark {
                contrast_ink_for_rgb(0xf87171)
            } else {
                pal.badge_fg
            };
            assert!(
                contrast(danger_ink, pal.danger) >= 4.5,
                "danger foreground contrast too low"
            );
            assert!(pal.danger_soft.a > 0.0 && pal.danger_border.a > pal.danger_soft.a);
            assert!(pal.amber_soft.a > 0.0 && pal.amber_border.a > pal.amber_soft.a);
            assert!(pal.scrim.a > 0.0 && pal.dock_bg.a > 0.8 && pal.dock_border.a > 0.0);
        }
    }

    #[test]
    fn work_os_deep_pine_and_floating_pane_tokens_meet_wcag_aa() {
        let hsla_lum = |color: Hsla| {
            let rgb = color.to_rgb();
            let byte = |ch: f32| (ch * 255.0).round().clamp(0.0, 255.0) as u32;
            relative_luminance((byte(rgb.r) << 16) | (byte(rgb.g) << 8) | byte(rgb.b))
        };
        let contrast = |a: Hsla, b: Hsla| {
            let l1 = hsla_lum(a);
            let l2 = hsla_lum(b);
            (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
        };

        // Light: Warm Editorial Paper + Deep Pine (Mẫu 1)
        let light = palette_with_options(true, false, DEFAULT_PRIMARY_SENTINEL);
        assert_eq!(light.canvas, hex(0xeceae3));
        assert_eq!(light.bg, hex(0xf6f4ee));
        assert_eq!(light.bg2, hex(0xf5f3ec));
        assert_eq!(light.surface, hex(0xfdfcfa));
        assert_eq!(light.surface2, hex(0xf2efe7));
        assert_eq!(light.surface3, hex(0xeae6dc));
        assert_eq!(light.chat_bg, hex(0xfdfcfa));
        assert_eq!(light.composer_bg, hex(0xfdfcfa));
        assert_eq!(light.border, hex(0xdfdbd0));
        assert_eq!(light.pane_border, hex(0xdfdbd0));
        assert_eq!(light.accent_rgb, 0x0f766e);
        assert_eq!(light.mine, hex(0xeef6f4));
        assert_eq!(light.mine_border, hex(0xcde5e0));
        assert!(contrast(light.accent, light.surface) >= 5.0);
        assert!(contrast(light.accent, hex(0xffffff)) >= 5.2);
        assert!(contrast(light.accent_ink, light.accent) >= 4.5);

        // Dark: Obsidian Slate + Bright Pine (Mẫu 1)
        let dark = palette_with_options(false, false, DEFAULT_PRIMARY_SENTINEL);
        assert_eq!(dark.canvas, hex(0x090b0e));
        assert_eq!(dark.bg, hex(0x101318));
        assert_eq!(dark.bg2, hex(0x11141a));
        assert_eq!(dark.surface, hex(0x141820));
        assert_eq!(dark.surface2, hex(0x1a1f29));
        assert_eq!(dark.surface3, hex(0x212734));
        assert_eq!(dark.chat_bg, hex(0x141820));
        assert_eq!(dark.composer_bg, hex(0x141820));
        assert_eq!(dark.border, hex(0x252c38));
        assert_eq!(dark.pane_border, hex(0x252c38));
        assert_eq!(dark.accent_rgb, 0x14b8a6);
        assert_eq!(dark.mine, hex(0x132a29));
        assert_eq!(dark.mine_border, hex(0x1f4745));
        assert!(contrast(dark.accent, dark.surface) >= 7.0);
        assert!(contrast(dark.accent_ink, dark.accent) >= 7.0);

        // OLED True Black + Bright Pine
        let oled = palette_with_options(false, true, DEFAULT_PRIMARY_SENTINEL);
        assert_eq!(oled.canvas, hex(0x000000));
        assert_eq!(oled.bg, hex(0x080a0d));
        assert_eq!(oled.surface, hex(0x0a0c0f));
        assert_eq!(oled.chat_bg, hex(0x0a0c0f));
        assert_eq!(oled.pane_border, hex(0x1f242d));
        assert_eq!(oled.accent_rgb, 0x14b8a6);
        assert_eq!(oled.mine, hex(0x0d2120));
        assert!(contrast(oled.accent, oled.surface) >= 7.5);

        // Every executive preset meets WCAG AA (>= 3.0:1 UI accent & >= 4.5:1 text)
        for (hex_str, _, _) in PRIMARY_PRESETS {
            let rgb = parse_hex_rgb(hex_str).expect("valid preset");
            for (is_light, is_oled) in [(true, false), (false, false), (false, true)] {
                let raw = if rgb == 0x0f766e {
                    DEFAULT_PRIMARY_SENTINEL
                } else {
                    rgb
                };
                let pal = palette_with_options(is_light, is_oled, raw);
                assert!(
                    contrast(pal.text, pal.surface) >= 4.5,
                    "primary text WCAG AA failed for {hex_str}"
                );
                assert!(
                    contrast(pal.accent_fg, pal.surface) >= 4.5,
                    "accent_fg WCAG AA failed for {hex_str} (light={is_light}, oled={is_oled})"
                );
                assert!(
                    contrast(pal.accent_ink, pal.accent) >= 4.5,
                    "accent_ink WCAG AA failed for {hex_str} (light={is_light}, oled={is_oled})"
                );
            }
        }
    }
}
