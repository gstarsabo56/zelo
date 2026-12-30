//! Tầng dữ liệu và nghiệp vụ thuần cho Zelo Work OS:
//! phân loại hội thoại (triage), thư mục công việc, hẹn nhắc (snooze),
//! đầu việc gắn tin nhắn (tasks), đánh dấu cục bộ (bookmarks) và mở rộng biến mẫu câu.

use serde::{Deserialize, Serialize};

/// Trạng thái xử lý công việc của một hội thoại.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkTriageState {
    #[default]
    None,
    NeedsReply,
    Waiting,
    Done,
}

impl WorkTriageState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NeedsReply => "needs_reply",
            Self::Waiting => "waiting",
            Self::Done => "done",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "needs_reply" | "needsreply" | "needs-reply" => Self::NeedsReply,
            "waiting" => Self::Waiting,
            "done" => Self::Done,
            _ => Self::None,
        }
    }
}

fn default_color_key() -> String {
    "pine".to_string()
}

fn default_triage_str() -> String {
    "none".to_string()
}

fn default_tags_json() -> String {
    "[]".to_string()
}

/// Thư mục công việc phân nhóm hội thoại.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkFolder {
    pub id: String,
    pub name: String,
    #[serde(default = "default_color_key")]
    pub color_key: String,
    pub sort_order: i32,
    pub created_at_ms: i64,
}

/// Siêu dữ liệu công việc gắn với một hội thoại (`thread_id`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkThreadMeta {
    pub thread_id: String,
    #[serde(default = "default_triage_str")]
    pub triage: String,
    pub folder_id: Option<String>,
    pub snooze_until_ms: Option<i64>,
    pub private_note: String,
    #[serde(default = "default_tags_json")]
    pub tags_json: String,
    pub updated_at_ms: i64,
}

impl Default for WorkThreadMeta {
    fn default() -> Self {
        Self {
            thread_id: String::new(),
            triage: default_triage_str(),
            folder_id: None,
            snooze_until_ms: None,
            private_note: String::new(),
            tags_json: default_tags_json(),
            updated_at_ms: 0,
        }
    }
}

impl WorkThreadMeta {
    pub fn triage_state(&self) -> WorkTriageState {
        WorkTriageState::from_str(&self.triage)
    }
}

/// Đầu việc (Task) có thể gắn trực tiếp tới một hội thoại và tin nhắn gốc.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkTask {
    pub id: String,
    pub thread_id: String,
    pub thread_name: String,
    pub msg_id: String,
    pub msg_ts: i64,
    pub msg_preview: String,
    pub title: String,
    /// Mức ưu tiên: `0` = thường, `1` = cao, `2` = khẩn cấp.
    pub priority: i32,
    pub due_at_ms: Option<i64>,
    pub done: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Đánh dấu tin nhắn cục bộ (lưu mã hoá trong SQLCipher, không gửi lên máy chủ).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkBookmark {
    pub id: String,
    pub thread_id: String,
    pub msg_id: String,
    pub msg_ts: i64,
    pub sender_name: String,
    pub preview: String,
    pub note: String,
    pub created_at_ms: i64,
}

/// Ảnh chụp đầy đủ trạng thái Work OS nạp từ SQLCipher khi đăng nhập.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkSnapshot {
    pub folders: Vec<WorkFolder>,
    pub meta: Vec<WorkThreadMeta>,
    pub tasks: Vec<WorkTask>,
    pub bookmarks: Vec<WorkBookmark>,
}

/// Các mốc thời gian hẹn nhắc nhanh (UTC epoch milliseconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnoozeTargets {
    /// Sau 1 giờ kể từ hiện tại.
    pub plus_1h_ms: i64,
    /// 17:00 hôm nay theo giờ địa phương (nếu đã qua 16:30 thì chuyển sang 17:00 ngày mai).
    pub today_evening_ms: i64,
    /// 08:30 sáng mai theo giờ địa phương.
    pub tomorrow_morning_ms: i64,
}

/// 4 thư mục công việc mặc định được khởi tạo duy nhất một lần cho mỗi tài khoản.
pub fn default_work_folders(now_ms: i64) -> Vec<WorkFolder> {
    vec![
        WorkFolder {
            id: "clients".to_string(),
            name: "Khách hàng".to_string(),
            color_key: "pine".to_string(),
            sort_order: 0,
            created_at_ms: now_ms,
        },
        WorkFolder {
            id: "projects".to_string(),
            name: "Dự án".to_string(),
            color_key: "indigo".to_string(),
            sort_order: 1,
            created_at_ms: now_ms,
        },
        WorkFolder {
            id: "internal".to_string(),
            name: "Nội bộ".to_string(),
            color_key: "slate".to_string(),
            sort_order: 2,
            created_at_ms: now_ms,
        },
        WorkFolder {
            id: "vip".to_string(),
            name: "VIP".to_string(),
            color_key: "amber".to_string(),
            sort_order: 3,
            created_at_ms: now_ms,
        },
    ]
}

/// Trả `true` nếu hội thoại đang trong thời gian hẹn nhắc (chưa đến hạn).
pub fn is_snoozed_active(meta: Option<&WorkThreadMeta>, now_ms: i64) -> bool {
    meta.and_then(|m| m.snooze_until_ms)
        .is_some_and(|until| until > now_ms)
}

/// Trả `true` nếu hội thoại có lịch hẹn nhắc đã đến hạn (hoặc quá hạn).
pub fn is_snooze_due(meta: Option<&WorkThreadMeta>, now_ms: i64) -> bool {
    meta.and_then(|m| m.snooze_until_ms)
        .is_some_and(|until| until > 0 && until <= now_ms)
}

/// Tính trạng thái triage hiệu lực cho một hội thoại.
///
/// Thứ tự ưu tiên:
/// 1. Nếu hẹn nhắc đã đến hạn -> `NeedsReply` (nổi lại để xử lý ngay).
/// 2. Nếu đang hẹn nhắc chưa đến hạn -> `None` (tạm ẩn khỏi nhóm Cần phản hồi / Đang chờ).
/// 3. Nếu người dùng đã gắn trạng thái tường minh (`NeedsReply`, `Waiting`, `Done`) -> giữ nguyên.
/// 4. Suy luận tự động: có tin chưa đọc (`unread > 0`), không tắt thông báo (`!muted`),
///    và không phải Cloud của tôi (`!is_cloud`) -> `NeedsReply`; ngược lại `None`.
pub fn effective_triage(
    unread: i64,
    muted: bool,
    is_cloud: bool,
    meta: Option<&WorkThreadMeta>,
    now_ms: i64,
) -> WorkTriageState {
    if is_snooze_due(meta, now_ms) {
        return WorkTriageState::NeedsReply;
    }
    if is_snoozed_active(meta, now_ms) {
        return WorkTriageState::None;
    }
    if let Some(m) = meta {
        match m.triage_state() {
            WorkTriageState::None => {}
            explicit => return explicit,
        }
    }
    if unread > 0 && !muted && !is_cloud {
        WorkTriageState::NeedsReply
    } else {
        WorkTriageState::None
    }
}

/// Mở rộng các biến mẫu câu trong một lần duyệt (chống thay thế lồng nhau):
/// `{ten}`, `{name}`, `{ngay}`, `{date}`, `{gio}`, `{time}`.
///
/// Nếu `recipient_name` rỗng sau khi trim sẽ tự thay bằng `"anh/chị"`.
pub fn expand_template_variables(
    template: &str,
    recipient_name: &str,
    date_ddmmyyyy: &str,
    time_hhmm: &str,
) -> String {
    let recipient = recipient_name.trim();
    let recipient = if recipient.is_empty() {
        "anh/chị"
    } else {
        recipient
    };

    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 32);
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel_end) = template[i + 1..].find('}') {
                let token = &template[i + 1..i + 1 + rel_end];
                let replacement = match token.to_ascii_lowercase().as_str() {
                    "ten" | "name" => Some(recipient),
                    "ngay" | "date" => Some(date_ddmmyyyy),
                    "gio" | "time" => Some(time_hhmm),
                    _ => None,
                };
                if let Some(val) = replacement {
                    out.push_str(val);
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Chuyển ngày dương lịch (Howard Hinnant algorithm) sang số ngày kể từ 1970-01-01.
#[cfg(windows)]
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(unix)]
fn local_tz_offset_secs(utc_secs: i64) -> i64 {
    let t = utc_secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { libc::localtime_r(&t, &mut tm) };
    if ptr.is_null() {
        return 0;
    }
    tm.tm_gmtoff as i64
}

#[cfg(windows)]
fn local_tz_offset_secs(utc_secs: i64) -> i64 {
    #[repr(C)]
    struct CrtTm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
    }
    extern "C" {
        fn _localtime64_s(tm: *mut CrtTm, time: *const i64) -> i32;
    }
    let mut tm = CrtTm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
    };
    if unsafe { _localtime64_s(&mut tm, &utc_secs) } != 0 {
        return 0;
    }
    let days = days_from_civil(
        tm.tm_year as i64 + 1900,
        (tm.tm_mon + 1).max(1) as u32,
        tm.tm_mday.max(1) as u32,
    );
    let local_secs = days * 86_400
        + tm.tm_hour as i64 * 3_600
        + tm.tm_min as i64 * 60
        + tm.tm_sec as i64;
    local_secs - utc_secs
}

#[cfg(not(any(unix, windows)))]
fn local_tz_offset_secs(_utc_secs: i64) -> i64 {
    0
}

/// Tính 3 mốc hẹn nhắc nhanh theo độ lệch múi giờ `tz_offset_secs` (hàm thuần cho kiểm thử).
pub fn compute_snooze_targets_with_offset(now_ms: i64, tz_offset_secs: i64) -> SnoozeTargets {
    const HOUR_MS: i64 = 3_600_000;
    const DAY_SECS: i64 = 86_400;
    const EVENING_CUTOFF_SECS: i64 = 16 * 3_600 + 30 * 60; // 16:30
    const EVENING_TARGET_SECS: i64 = 17 * 3_600; // 17:00
    const MORNING_TARGET_SECS: i64 = 8 * 3_600 + 30 * 60; // 08:30

    let plus_1h_ms = now_ms.saturating_add(HOUR_MS);
    let now_secs = now_ms.div_euclid(1_000);
    let local_secs = now_secs.saturating_add(tz_offset_secs);
    let local_day = local_secs.div_euclid(DAY_SECS);
    let sec_of_day = local_secs.rem_euclid(DAY_SECS);

    let evening_day = if sec_of_day >= EVENING_CUTOFF_SECS {
        local_day + 1
    } else {
        local_day
    };
    let evening_utc_secs = (evening_day * DAY_SECS + EVENING_TARGET_SECS) - tz_offset_secs;
    let tomorrow_morning_utc_secs =
        ((local_day + 1) * DAY_SECS + MORNING_TARGET_SECS) - tz_offset_secs;

    SnoozeTargets {
        plus_1h_ms,
        today_evening_ms: evening_utc_secs.saturating_mul(1_000),
        tomorrow_morning_ms: tomorrow_morning_utc_secs.saturating_mul(1_000),
    }
}

/// Tính 3 mốc hẹn nhắc nhanh (`+1h`, `17:00 hôm nay / ngày mai`, `08:30 sáng mai`) theo múi giờ máy.
pub fn compute_snooze_targets(now_ms: i64) -> SnoozeTargets {
    let utc_secs = now_ms.div_euclid(1_000);
    let tz_offset = local_tz_offset_secs(utc_secs);
    compute_snooze_targets_with_offset(now_ms, tz_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triage_state_roundtrip_str() {
        for state in [
            WorkTriageState::None,
            WorkTriageState::NeedsReply,
            WorkTriageState::Waiting,
            WorkTriageState::Done,
        ] {
            assert_eq!(WorkTriageState::from_str(state.as_str()), state);
        }
        assert_eq!(WorkTriageState::from_str("NEEDS_REPLY"), WorkTriageState::NeedsReply);
        assert_eq!(WorkTriageState::from_str("waiting"), WorkTriageState::Waiting);
        assert_eq!(WorkTriageState::from_str("Done"), WorkTriageState::Done);
        assert_eq!(WorkTriageState::from_str("unknown"), WorkTriageState::None);
    }

    #[test]
    fn default_folders_match_spec() {
        let folders = default_work_folders(1_700_000_000_000);
        assert_eq!(folders.len(), 4);
        assert_eq!(folders[0].id, "clients");
        assert_eq!(folders[0].name, "Khách hàng");
        assert_eq!(folders[0].color_key, "pine");
        assert_eq!(folders[0].sort_order, 0);

        assert_eq!(folders[1].id, "projects");
        assert_eq!(folders[1].name, "Dự án");
        assert_eq!(folders[1].color_key, "indigo");
        assert_eq!(folders[1].sort_order, 1);

        assert_eq!(folders[2].id, "internal");
        assert_eq!(folders[2].name, "Nội bộ");
        assert_eq!(folders[2].color_key, "slate");
        assert_eq!(folders[2].sort_order, 2);

        assert_eq!(folders[3].id, "vip");
        assert_eq!(folders[3].name, "VIP");
        assert_eq!(folders[3].color_key, "amber");
        assert_eq!(folders[3].sort_order, 3);
    }

    #[test]
    fn effective_triage_inference_and_overrides() {
        let now = 10_000;
        // Auto-infer unread -> NeedsReply unless muted or cloud.
        assert_eq!(
            effective_triage(3, false, false, None, now),
            WorkTriageState::NeedsReply
        );
        assert_eq!(
            effective_triage(0, false, false, None, now),
            WorkTriageState::None
        );
        assert_eq!(
            effective_triage(5, true, false, None, now),
            WorkTriageState::None
        );
        assert_eq!(
            effective_triage(5, false, true, None, now),
            WorkTriageState::None
        );

        // Explicit Waiting overrides unread=0.
        let waiting = WorkThreadMeta {
            thread_id: "t1".into(),
            triage: "waiting".into(),
            ..Default::default()
        };
        assert_eq!(
            effective_triage(0, false, false, Some(&waiting), now),
            WorkTriageState::Waiting
        );

        // Explicit Done overrides unread > 0.
        let done = WorkThreadMeta {
            thread_id: "t1".into(),
            triage: "done".into(),
            ..Default::default()
        };
        assert_eq!(
            effective_triage(2, false, false, Some(&done), now),
            WorkTriageState::Done
        );

        // Active snooze suppresses triage until due.
        let snoozed_future = WorkThreadMeta {
            thread_id: "t1".into(),
            triage: "needs_reply".into(),
            snooze_until_ms: Some(now + 60_000),
            ..Default::default()
        };
        assert!(is_snoozed_active(Some(&snoozed_future), now));
        assert!(!is_snooze_due(Some(&snoozed_future), now));
        assert_eq!(
            effective_triage(4, false, false, Some(&snoozed_future), now),
            WorkTriageState::None
        );

        // Due snooze resurfaces to NeedsReply even if muted or Done.
        let snoozed_due = WorkThreadMeta {
            thread_id: "t1".into(),
            triage: "done".into(),
            snooze_until_ms: Some(now),
            ..Default::default()
        };
        assert!(!is_snoozed_active(Some(&snoozed_due), now));
        assert!(is_snooze_due(Some(&snoozed_due), now));
        assert_eq!(
            effective_triage(0, true, false, Some(&snoozed_due), now),
            WorkTriageState::NeedsReply
        );
    }

    #[test]
    fn template_variable_expansion_and_fallback() {
        let tpl = "Chào {ten} ({name}), báo giá ngày {ngay} ({date}) lúc {gio} ({time}). {unknown}";
        let out = expand_template_variables(tpl, "  Minh Anh ", "30/12/2026", "14:25");
        assert_eq!(
            out,
            "Chào Minh Anh (Minh Anh), báo giá ngày 30/12/2026 (30/12/2026) lúc 14:25 (14:25). {unknown}"
        );

        // Empty recipient falls back to "anh/chị".
        let fallback = expand_template_variables("Xin chào {ten}, hẹn {ngay}", "   ", "31/12/2026", "09:00");
        assert_eq!(fallback, "Xin chào anh/chị, hẹn 31/12/2026");

        // No double expansion when recipient contains placeholder syntax.
        let safe = expand_template_variables("Gửi {ten} ngày {ngay}", "{ngay}", "30/12/2026", "10:00");
        assert_eq!(safe, "Gửi {ngay} ngày 30/12/2026");
    }

    #[test]
    fn compute_snooze_targets_before_and_after_cutoff() {
        let tz_vn = 7 * 3_600; // UTC+7
        // 2026-12-30 10:00:00 UTC+7 = 2026-12-30 03:00:00 UTC
        // Day index: 2026-12-30 is 20817 days after 1970-01-01.
        let day_secs = 20_817_i64 * 86_400;
        let morning_local_utc_secs = day_secs + 10 * 3_600 - tz_vn;
        let morning_ms = morning_local_utc_secs * 1_000;

        let t = compute_snooze_targets_with_offset(morning_ms, tz_vn);
        assert_eq!(t.plus_1h_ms, morning_ms + 3_600_000);
        // Same day 17:00 UTC+7
        assert_eq!(t.today_evening_ms, (day_secs + 17 * 3_600 - tz_vn) * 1_000);
        // Next day 08:30 UTC+7
        assert_eq!(
            t.tomorrow_morning_ms,
            ((20_818_i64 * 86_400) + 8 * 3_600 + 30 * 60 - tz_vn) * 1_000
        );

        // 2026-12-30 16:35:00 UTC+7 (past 16:30 cutoff) -> shifts evening target to tomorrow 17:00
        let late_ms = (day_secs + 16 * 3_600 + 35 * 60 - tz_vn) * 1_000;
        let t_late = compute_snooze_targets_with_offset(late_ms, tz_vn);
        assert_eq!(t_late.plus_1h_ms, late_ms + 3_600_000);
        assert_eq!(
            t_late.today_evening_ms,
            ((20_818_i64 * 86_400) + 17 * 3_600 - tz_vn) * 1_000
        );
        assert_eq!(
            t_late.tomorrow_morning_ms,
            ((20_818_i64 * 86_400) + 8 * 3_600 + 30 * 60 - tz_vn) * 1_000
        );

        // Live OS timezone wrapper must always return future targets relative to now.
        let live = compute_snooze_targets(morning_ms);
        assert_eq!(live.plus_1h_ms, morning_ms + 3_600_000);
        assert!(live.today_evening_ms > morning_ms);
        assert!(live.tomorrow_morning_ms > morning_ms);
    }
}
