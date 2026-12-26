//! Điều phối bản nháp bền vững (`thread_drafts`) và hàng đợi gửi tin thống nhất (`outbox`).
//!
//! - Mọi truy vấn SQLCipher và kiểm tra tệp trên đĩa đều chạy nền qua `spawn_bg` / `spawn_blocking`,
//!   có kiểm tra `session_gen` và `owner_uid` trước mọi thao tác ghi ngược vào `AppStore` hoặc SQLite.
//! - Tự động gửi lại khi WebSocket kết nối lại chỉ áp dụng cho mục được tạo trong phiên hiện tại
//!   và vẫn nằm trong cửa sổ 3 phút (`AUTO_RETRY_WINDOW_MS`); mục khôi phục sau khi khởi động lại
//!   luôn giữ trạng thái `failed` để người dùng chủ động bấm Thử lại hoặc Xoá.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui::{App, AsyncApp, Entity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api;
use crate::app::{AppEvent, AppStore, ConnectionState, PendingAttachment, ThreadDraft, spawn_bg};
use crate::i18n;

/// Cửa sổ tự động thử lại khi WebSocket nối lại (3 phút, chỉ trong phiên hiện tại).
pub const AUTO_RETRY_WINDOW_MS: i64 = 180_000;

const DRAFT_DEBOUNCE_MS: u64 = 400;
const AUTO_RETRY_SPACING_MS: u64 = 250;

static OUTBOX_ID_SEQ: AtomicU64 = AtomicU64::new(1);
static DRAFT_PERSIST_SEQ: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutboxPayload {
    Text {
        text: String,
        quote: Option<Value>,
        mentions: Option<Value>,
        styles: Option<Value>,
    },
    Attachment {
        path: String,
        is_image: bool,
        caption: String,
    },
    Sticker {
        sticker_id: i64,
        cate_id: i64,
        sticker_type: i64,
        url: String,
    },
}

impl OutboxPayload {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Attachment { .. } => "attachment",
            Self::Sticker { .. } => "sticker",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxItem {
    pub local_id: String,
    pub client_id: i64,
    pub thread_id: String,
    pub kind: String,
    pub payload: OutboxPayload,
    pub status: String,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub auto_retry_until_ms: i64,
}

impl OutboxItem {
    pub fn to_record(&self) -> Option<api::OutboxRecord> {
        let payload_json = serde_json::to_string(&self.payload).ok()?;
        Some(api::OutboxRecord {
            local_id: self.local_id.clone(),
            client_id: self.client_id,
            thread_id: self.thread_id.clone(),
            kind: self.kind.clone(),
            payload_json,
            status: self.status.clone(),
            last_error: self.last_error.clone(),
            created_at_ms: self.created_at_ms,
            auto_retry_until_ms: self.auto_retry_until_ms,
        })
    }

    pub fn from_record(rec: api::OutboxRecord) -> Option<Self> {
        let payload: OutboxPayload = serde_json::from_str(&rec.payload_json).ok()?;
        Some(Self {
            local_id: rec.local_id,
            client_id: rec.client_id,
            thread_id: rec.thread_id,
            kind: if rec.kind.is_empty() {
                payload.kind_str().to_string()
            } else {
                rec.kind
            },
            payload,
            status: rec.status,
            last_error: rec.last_error,
            created_at_ms: rec.created_at_ms,
            auto_retry_until_ms: rec.auto_retry_until_ms,
        })
    }
}

/// Tạo mã `local_id` duy nhất cho tệp/ảnh/sticker trong hàng đợi outbox.
pub fn next_outbox_id(prefix: &str, client_id: i64) -> String {
    let seq = OUTBOX_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("outbox-{prefix}-{client_id}-{seq}")
}

/// Nhận diện ID cục bộ của tin nhắn đang chờ gửi / gửi lỗi (`pending-*` hoặc `outbox-*`).
#[inline]
pub fn is_local_outbox_msg_id(id: &str) -> bool {
    id.starts_with("pending-") || id.starts_with("outbox-")
}

/// Quy tắc thuần kiểm tra một mục `outbox` có đủ điều kiện tự động gửi lại khi nối mạng hay không.
///
/// Chỉ trả `true` khi:
/// - Trạng thái hiện tại là `"failed"`
/// - Mục được tạo trong phiên làm việc hiện tại (`in_current_session == true`)
/// - Có mốc cửa sổ hợp lệ (`auto_retry_until_ms > 0`) và chưa quá hạn (`now_ms <= auto_retry_until_ms`)
pub fn is_auto_retry_eligible(
    status: &str,
    in_current_session: bool,
    now_ms: i64,
    auto_retry_until_ms: i64,
) -> bool {
    status == "failed" && in_current_session && auto_retry_until_ms > 0 && now_ms <= auto_retry_until_ms
}

// ---------------------------------------------------------------------------
// Tuần tự hoá / khôi phục `ThreadDraft` <-> `PersistedDraft`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedReplyAttachment {
    kind: String,
    url: String,
    thumb: String,
    href: String,
    title: String,
    size: i64,
    detail: String,
    is_folder: bool,
    file_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedReplyTo {
    id: String,
    cli_id: String,
    text: String,
    ts: i64,
    mine: bool,
    sender: String,
    sender_uid: String,
    kind: String,
    attachment: Option<PersistedReplyAttachment>,
}

impl From<&api::Message> for PersistedReplyTo {
    fn from(m: &api::Message) -> Self {
        Self {
            id: m.id.clone(),
            cli_id: m.cli_id.clone(),
            text: m.text.clone(),
            ts: m.ts,
            mine: m.mine,
            sender: m.sender.clone(),
            sender_uid: m.sender_uid.clone(),
            kind: m.kind.clone(),
            attachment: m.attachment.as_ref().map(|a| PersistedReplyAttachment {
                kind: a.kind.clone(),
                url: a.url.clone(),
                thumb: a.thumb.clone(),
                href: a.href.clone(),
                title: a.title.clone(),
                size: a.size,
                detail: a.detail.clone(),
                is_folder: a.is_folder,
                file_count: a.file_count,
            }),
        }
    }
}

impl From<PersistedReplyTo> for api::Message {
    fn from(r: PersistedReplyTo) -> Self {
        Self {
            id: r.id,
            cli_id: r.cli_id,
            text: r.text,
            ts: r.ts,
            mine: r.mine,
            sender: r.sender,
            sender_uid: r.sender_uid,
            kind: r.kind,
            attachment: r.attachment.map(|a| api::Attachment {
                kind: a.kind,
                url: a.url,
                thumb: a.thumb,
                href: a.href,
                title: a.title,
                size: a.size,
                detail: a.detail,
                is_folder: a.is_folder,
                file_count: a.file_count,
            }),
            ..Default::default()
        }
    }
}

pub fn draft_to_persisted(thread_id: &str, draft: &ThreadDraft) -> api::PersistedDraft {
    let attachments_json =
        serde_json::to_string(&draft.pending_attachments).unwrap_or_else(|_| "[]".to_string());
    let fmt_json =
        serde_json::to_string(&draft.composer_fmt).unwrap_or_else(|_| "{}".to_string());
    let rich_styles_json = draft
        .rich_styles_json
        .as_ref()
        .and_then(|v| serde_json::to_string(v).ok());
    let reply_to_json = draft
        .reply_to
        .as_ref()
        .map(PersistedReplyTo::from)
        .and_then(|r| serde_json::to_string(&r).ok());
    api::PersistedDraft {
        thread_id: thread_id.to_string(),
        text: draft.text.clone(),
        attachments_json,
        fmt_json,
        rich_styles_json,
        reply_to_json,
        updated_at: draft.updated_at,
    }
}

pub fn draft_from_persisted(row: api::PersistedDraft) -> Option<(String, ThreadDraft)> {
    let tid = row.thread_id.trim().to_string();
    if tid.is_empty() {
        return None;
    }
    let pending_attachments: Vec<PendingAttachment> =
        serde_json::from_str(&row.attachments_json).unwrap_or_default();
    let composer_fmt = serde_json::from_str(&row.fmt_json).unwrap_or_default();
    let rich_styles_json = row
        .rich_styles_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let reply_to = row
        .reply_to_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<PersistedReplyTo>(s).ok())
        .map(api::Message::from);
    let draft = ThreadDraft {
        text: row.text,
        pending_attachments,
        composer_fmt,
        rich_styles_json,
        reply_to,
        updated_at: row.updated_at,
    };
    if draft.is_empty() {
        return None;
    }
    Some((tid, draft))
}

fn next_draft_seq(thread_id: &str) -> u64 {
    let map = DRAFT_PERSIST_SEQ.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        let entry = guard.entry(thread_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    } else {
        0
    }
}

fn current_draft_seq(thread_id: &str) -> u64 {
    let map = DRAFT_PERSIST_SEQ.get_or_init(|| Mutex::new(HashMap::new()));
    map.lock()
        .ok()
        .and_then(|g| g.get(thread_id).copied())
        .unwrap_or(0)
}

/// Lên lịch ghi (hoặc xoá) bản nháp vào SQLCipher ngoài luồng UI.
/// - `immediate = false`: gom chậm 400ms theo từng `thread_id` (khi người dùng đang gõ).
/// - `immediate = true`: ghi/xoá ngay lập tức (khi chuyển hội thoại hoặc gửi/xoá nháp).
pub fn schedule_persist_draft(
    sess_gen: u64,
    owner_uid: String,
    thread_id: String,
    draft: Option<ThreadDraft>,
    immediate: bool,
) {
    let tid = thread_id.trim().to_string();
    if tid.is_empty() || owner_uid.trim().is_empty() {
        return;
    }
    let seq = next_draft_seq(&tid);
    let api_gen = api::current_session_gen();
    let _ = sess_gen;
    let persisted = draft
        .filter(|d| !d.is_empty())
        .map(|d| draft_to_persisted(&tid, &d));

    spawn_bg(async move {
        if !immediate {
            tokio::time::sleep(Duration::from_millis(DRAFT_DEBOUNCE_MS)).await;
            if current_draft_seq(&tid) != seq {
                return;
            }
        }
        if api::current_session_gen() != api_gen {
            return;
        }
        match persisted {
            Some(row) => {
                let _ = api::upsert_draft_guarded(api_gen, owner_uid, row).await;
            }
            None => {
                let _ = api::delete_draft_guarded(api_gen, owner_uid, tid).await;
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Ghi nền các biến đổi `outbox` xuống SQLCipher
// ---------------------------------------------------------------------------

pub fn persist_outbox_upsert(owner_uid: String, item: &OutboxItem) {
    if owner_uid.trim().is_empty() {
        return;
    }
    let Some(rec) = item.to_record() else {
        return;
    };
    let api_gen = api::current_session_gen();
    spawn_bg(async move {
        let _ = api::upsert_outbox_item_guarded(api_gen, owner_uid, rec).await;
    });
}

pub fn persist_outbox_failed(owner_uid: String, local_id: String, err: String) {
    if owner_uid.trim().is_empty() || local_id.trim().is_empty() {
        return;
    }
    let api_gen = api::current_session_gen();
    spawn_bg(async move {
        let _ = api::mark_outbox_failed_guarded(api_gen, owner_uid, local_id, err).await;
    });
}

pub fn persist_outbox_pending(owner_uid: String, local_id: String) {
    if owner_uid.trim().is_empty() || local_id.trim().is_empty() {
        return;
    }
    let api_gen = api::current_session_gen();
    spawn_bg(async move {
        let _ = api::mark_outbox_pending_guarded(api_gen, owner_uid, local_id).await;
    });
}

pub fn persist_outbox_delete(owner_uid: String, local_id: String) {
    if owner_uid.trim().is_empty() || local_id.trim().is_empty() {
        return;
    }
    let api_gen = api::current_session_gen();
    spawn_bg(async move {
        let _ = api::delete_outbox_item_guarded(api_gen, owner_uid, local_id).await;
    });
}

// ---------------------------------------------------------------------------
// Thao tác đồng bộ trạng thái `outbox_by_thread` trong `AppStore`
// ---------------------------------------------------------------------------

pub fn record_outbox_pending_in_store(s: &mut AppStore, item: OutboxItem) {
    let tid = item.thread_id.clone();
    let lid = item.local_id.clone();
    s.outbox_in_session_ids.insert(lid.clone());
    let list = s.outbox_by_thread.entry(tid).or_default();
    if let Some(existing) = list.iter_mut().find(|x| x.local_id == lid) {
        *existing = item;
    } else {
        list.push(item);
        list.sort_by_key(|x| (x.created_at_ms, x.client_id));
    }
}

pub fn remove_outbox_in_store(s: &mut AppStore, tid: &str, local_id: &str) -> bool {
    s.outbox_in_session_ids.remove(local_id);
    let mut removed = false;
    if let Some(list) = s.outbox_by_thread.get_mut(tid) {
        let before = list.len();
        list.retain(|x| x.local_id != local_id);
        removed = list.len() != before;
        if list.is_empty() {
            s.outbox_by_thread.remove(tid);
        }
    }
    if !removed {
        // Phòng trường hợp gọi theo `local_id` mà không khớp thread truyền vào.
        let mut empty_tids = Vec::new();
        for (k, list) in s.outbox_by_thread.iter_mut() {
            let before = list.len();
            list.retain(|x| x.local_id != local_id);
            if list.len() != before {
                removed = true;
            }
            if list.is_empty() {
                empty_tids.push(k.clone());
            }
        }
        for k in empty_tids {
            s.outbox_by_thread.remove(&k);
        }
    }
    removed
}

pub fn mark_outbox_failed_in_store(
    s: &mut AppStore,
    tid: &str,
    local_id: &str,
    err: &str,
) -> bool {
    let Some(list) = s.outbox_by_thread.get_mut(tid) else {
        return false;
    };
    let Some(item) = list.iter_mut().find(|x| x.local_id == local_id) else {
        return false;
    };
    item.status = "failed".to_string();
    item.last_error = Some(err.to_string());
    true
}

// ---------------------------------------------------------------------------
// Chuyển đổi `OutboxItem` -> `api::Message` và trộn vào danh sách tin nhắn
// ---------------------------------------------------------------------------

pub fn outbox_item_to_message(item: &OutboxItem) -> api::Message {
    let is_pending = item.status == "pending";
    let is_failed = !is_pending;
    let cli_id = if item.client_id > 0 {
        item.client_id.to_string()
    } else {
        String::new()
    };

    match &item.payload {
        OutboxPayload::Text {
            text,
            quote,
            mentions: _,
            styles,
        } => {
            let opt_quote_meta = quote
                .as_ref()
                .and_then(|q| api::parse_quote_meta(&json!({ "quote": q })));
            let text_props_str = styles
                .as_ref()
                .map(|st| json!({ "styles": st, "ver": 0 }).to_string());
            let opt_raw = match (quote.as_ref(), text_props_str.as_ref()) {
                (Some(q), Some(tp)) => json!({
                    "action": "rtf",
                    "title": text,
                    "text": text,
                    "params": tp,
                    "quote": q
                })
                .to_string(),
                (None, Some(tp)) => json!({
                    "action": "rtf",
                    "title": text,
                    "text": text,
                    "params": tp
                })
                .to_string(),
                (Some(q), None) => json!({ "text": text, "quote": q }).to_string(),
                (None, None) => String::new(),
            };
            let opt_rtf = if opt_raw.is_empty() {
                None
            } else {
                zalo_app::rtf::parse_rtf(&opt_raw)
            };
            api::Message {
                id: item.local_id.clone(),
                cli_id,
                text: text.clone(),
                ts: item.created_at_ms,
                mine: true,
                kind: "webchat".to_string(),
                raw: opt_raw,
                quote: opt_quote_meta,
                rtf: opt_rtf,
                pending: is_pending,
                failed: is_failed,
                outbox_id: Some(item.local_id.clone()),
                failed_error: item.last_error.clone(),
                ..Default::default()
            }
        }
        OutboxPayload::Attachment {
            path,
            is_image,
            caption,
        } => {
            let file_name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("attachment")
                .to_string();
            let att_kind = if *is_image { "image" } else { "file" };
            let msg_kind = if *is_image { "chat.photo" } else { "share.file" };
            let raw = if *is_image && !caption.trim().is_empty() {
                json!({ "title": caption, "description": caption }).to_string()
            } else {
                String::new()
            };
            api::Message {
                id: item.local_id.clone(),
                cli_id,
                text: caption.clone(),
                ts: item.created_at_ms,
                mine: true,
                kind: msg_kind.to_string(),
                raw,
                attachment: Some(api::Attachment {
                    kind: att_kind.to_string(),
                    url: if *is_image {
                        path.clone()
                    } else {
                        String::new()
                    },
                    thumb: if *is_image {
                        path.clone()
                    } else {
                        String::new()
                    },
                    href: path.clone(),
                    title: file_name,
                    size: 0,
                    detail: String::new(),
                    is_folder: false,
                    file_count: 0,
                }),
                pending: is_pending,
                failed: is_failed,
                outbox_id: Some(item.local_id.clone()),
                failed_error: item.last_error.clone(),
                ..Default::default()
            }
        }
        OutboxPayload::Sticker {
            sticker_id,
            cate_id,
            sticker_type: _,
            url,
        } => {
            let raw = if !url.trim().is_empty() {
                json!({
                    "id": sticker_id,
                    "catId": cate_id,
                    "stickerUrl": url,
                })
                .to_string()
            } else {
                String::new()
            };
            api::Message {
                id: item.local_id.clone(),
                cli_id,
                text: String::new(),
                ts: item.created_at_ms,
                mine: true,
                kind: "chat.sticker".to_string(),
                raw,
                sticker: Some((*sticker_id, *cate_id)),
                pending: is_pending,
                failed: is_failed,
                outbox_id: Some(item.local_id.clone()),
                failed_error: item.last_error.clone(),
                ..Default::default()
            }
        }
    }
}

/// Trộn các mục `outbox` của hội thoại `tid` vào danh sách tin nhắn đang hiển thị mà không
/// tạo trùng lặp với bong bóng `pending-*` / `outbox-*` hoặc tin đã được server xác nhận.
pub fn merge_outbox_into_messages(
    tid: &str,
    outbox: &HashMap<String, Vec<OutboxItem>>,
    messages: &mut Vec<api::Message>,
) {
    let Some(items) = outbox.get(tid) else {
        return;
    };
    if items.is_empty() {
        return;
    }
    let mut added = false;
    for item in items {
        let cli_str = if item.client_id > 0 {
            item.client_id.to_string()
        } else {
            String::new()
        };
        if let Some(existing) = messages.iter_mut().find(|m| {
            m.outbox_id.as_deref() == Some(item.local_id.as_str())
                || m.id == item.local_id
                || (m.mine && !cli_str.is_empty() && m.cli_id == cli_str)
        }) {
            if is_local_outbox_msg_id(&existing.id)
                || existing.outbox_id.as_deref() == Some(item.local_id.as_str())
            {
                existing.outbox_id = Some(item.local_id.clone());
                existing.pending = item.status == "pending";
                existing.failed = item.status != "pending";
                existing.failed_error = item.last_error.clone();
            }
            continue;
        }
        messages.push(outbox_item_to_message(item));
        added = true;
    }
    if added {
        messages.sort_by_key(|m| m.ts);
    }
}

// ---------------------------------------------------------------------------
// Khôi phục bản nháp & outbox khi đăng nhập / khởi động lại phiên
// ---------------------------------------------------------------------------

pub fn hydrate_drafts_and_outbox_on_login(store: Entity<AppStore>, cx: &mut App) {
    let (logged_in, sess_gen, owner_uid, lang) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen, s.my_uid.clone(), s.lang())
    };
    if !logged_in || owner_uid.trim().is_empty() {
        return;
    }
    let boot_err = i18n::t(
        lang,
        "Tin nhắn bị gián đoạn khi ứng dụng khởi động lại",
        "Sending was interrupted when the app restarted",
    )
    .to_string();

    cx.spawn(async move |cx: &mut AsyncApp| {
        let loaded = spawn_bg(async move {
            let _ = api::mark_in_flight_failed_on_boot(boot_err).await;
            let drafts = api::load_all_drafts().await.unwrap_or_default();
            let outbox = api::load_all_outbox().await.unwrap_or_default();
            (drafts, outbox)
        })
        .await;
        let Ok((draft_rows, outbox_rows)) = loaded else {
            return;
        };

        store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                return;
            }
            let mut changed = false;
            let active_tid = s.active.clone();

            for row in draft_rows {
                let Some((tid, draft)) = draft_from_persisted(row) else {
                    continue;
                };
                if let Some(cur) = s.thread_drafts.get(&tid) {
                    if cur.updated_at >= draft.updated_at {
                        continue;
                    }
                }
                let is_active_empty = active_tid.as_deref() == Some(tid.as_str())
                    && !s.has_active_composer_draft();
                s.thread_drafts.insert(tid.clone(), draft.clone());
                if is_active_empty {
                    s.draft = draft.text;
                    s.pending_attachments = draft.pending_attachments;
                    s.composer_fmt = draft.composer_fmt;
                    s.rich_styles_json = draft.rich_styles_json;
                    s.reply_to = draft.reply_to;
                    cx.emit(AppEvent::ComposerSetDraft(s.draft.clone()));
                }
                changed = true;
            }

            // Lưu ý quan trọng: mục khôi phục từ DB KHÔNG được thêm vào `outbox_in_session_ids`
            // nên sẽ chỉ được thử lại khi người dùng bấm thủ công.
            for rec in outbox_rows {
                let Some(item) = OutboxItem::from_record(rec) else {
                    continue;
                };
                let entry = s
                    .outbox_by_thread
                    .entry(item.thread_id.clone())
                    .or_default();
                if !entry.iter().any(|x| x.local_id == item.local_id) {
                    entry.push(item);
                    entry.sort_by_key(|x| (x.created_at_ms, x.client_id));
                    changed = true;
                }
            }

            if let Some(tid) = active_tid {
                if s.outbox_by_thread.contains_key(&tid) {
                    let before_len = s.messages.len();
                    merge_outbox_into_messages(&tid, &s.outbox_by_thread, &mut s.messages);
                    if s.messages.len() != before_len {
                        s.bump_messages_rev();
                    }
                    changed = true;
                }
            }

            if changed {
                cx.notify();
            }
        });
    })
    .detach();
}

// ---------------------------------------------------------------------------
// Thử lại & Xoá mục outbox (văn bản, tệp/ảnh, sticker)
// ---------------------------------------------------------------------------

pub fn retry_outbox_item(store: Entity<AppStore>, local_id: String, cx: &mut App) {
    let prepared = store.update(cx, |s, cx| {
        if !s.logged_in {
            return None;
        }
        let mut found: Option<OutboxItem> = None;
        for items in s.outbox_by_thread.values_mut() {
            if let Some(item) = items.iter_mut().find(|x| x.local_id == local_id) {
                if item.status == "pending" {
                    return None;
                }
                item.status = "pending".to_string();
                item.last_error = None;
                found = Some(item.clone());
                break;
            }
        }
        let item = found?;
        let tid = item.thread_id.clone();
        // Nếu đang ở đúng hội thoại bị khoá gửi tin trong nhóm, không cho gửi lại.
        if s.active.as_deref() == Some(tid.as_str()) && s.is_active_group_send_locked() {
            if let Some(items) = s.outbox_by_thread.get_mut(&tid) {
                if let Some(it) = items.iter_mut().find(|x| x.local_id == local_id) {
                    it.status = "failed".to_string();
                }
            }
            return None;
        }
        s.outbox_in_session_ids.insert(local_id.clone());
        if s.active.as_deref() == Some(tid.as_str()) {
            if let Some(m) = s
                .messages
                .iter_mut()
                .find(|m| m.outbox_id.as_deref() == Some(local_id.as_str()) || m.id == local_id)
            {
                m.pending = true;
                m.failed = false;
                m.failed_error = None;
                s.bump_messages_rev();
            }
        }
        cx.notify();
        Some((s.session_gen, s.my_uid.clone(), s.lang(), item))
    });

    let Some((sess_gen, owner_uid, lang, item)) = prepared else {
        return;
    };

    persist_outbox_pending(owner_uid.clone(), item.local_id.clone());

    match item.payload.clone() {
        OutboxPayload::Text {
            text,
            quote,
            mentions,
            styles,
        } => {
            let pending = Arc::new(api::PendingText {
                client_id: item.client_id,
                thread_id: item.thread_id.clone(),
                session_gen: api::current_session_gen(),
                quote,
                mentions,
                styles,
            });
            store.update(cx, |s, cx| {
                if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                    return;
                }
                if s.active.as_deref() == Some(item.thread_id.as_str()) {
                    if let Some(m) = s.messages.iter_mut().find(|m| {
                        m.outbox_id.as_deref() == Some(item.local_id.as_str())
                            || m.id == item.local_id
                    }) {
                        m.retry_text = Some(pending.clone());
                        m.pending = true;
                        m.failed = false;
                        m.failed_error = None;
                        s.bump_messages_rev();
                        cx.notify();
                    }
                }
            });
            crate::app::chat_actions::dispatch_outbox_text(
                store,
                sess_gen,
                text,
                pending,
                item.local_id,
                cx,
            );
        }
        OutboxPayload::Attachment { path, caption, .. } => {
            let tid = item.thread_id.clone();
            let lid = item.local_id.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let path_check = path.clone();
                let exists = spawn_bg(async move {
                    tokio::task::spawn_blocking(move || {
                        std::fs::metadata(&path_check)
                            .map(|m| m.is_file())
                            .unwrap_or(false)
                    })
                    .await
                    .unwrap_or(false)
                })
                .await
                .unwrap_or(false);

                if !exists {
                    let missing_err = i18n::t(
                        lang,
                        "Không tìm thấy tệp gốc trên máy để gửi lại",
                        "Original file is no longer on disk to retry",
                    )
                    .to_string();
                    persist_outbox_failed(owner_uid.clone(), lid.clone(), missing_err.clone());
                    store.update(cx, |s, cx| {
                        if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                            return;
                        }
                        mark_outbox_failed_in_store(s, &tid, &lid, &missing_err);
                        if s.active.as_deref() == Some(tid.as_str()) {
                            if let Some(m) = s.messages.iter_mut().find(|m| {
                                m.outbox_id.as_deref() == Some(lid.as_str()) || m.id == lid
                            }) {
                                m.pending = false;
                                m.failed = true;
                                m.failed_error = Some(missing_err.clone());
                                s.bump_messages_rev();
                            }
                        }
                        s.show_toast(missing_err, true, cx);
                        cx.notify();
                    });
                    return;
                }

                let tid_bg = tid.clone();
                let path_bg = path.clone();
                let cap_bg = caption.clone();
                let send_res = spawn_bg(async move {
                    crate::app::chat_actions::send_file_with_retry_pub(
                        &tid_bg, &path_bg, &cap_bg, None, None,
                    )
                    .await
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

                match send_res {
                    Ok(()) => {
                        persist_outbox_delete(owner_uid.clone(), lid.clone());
                        let still_valid = store.update(cx, |s, cx| {
                            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                                return false;
                            }
                            remove_outbox_in_store(s, &tid, &lid);
                            if s.active.as_deref() == Some(tid.as_str()) {
                                let before = s.messages.len();
                                s.messages.retain(|m| {
                                    m.outbox_id.as_deref() != Some(lid.as_str()) && m.id != lid
                                });
                                if s.messages.len() != before {
                                    s.bump_messages_rev();
                                }
                            } else {
                                api::invalidate_thread_msg_cache(&tid);
                            }
                            cx.notify();
                            true
                        });
                        if still_valid {
                            crate::app::chat_actions::reload_chat_async(
                                store.clone(),
                                tid.clone(),
                                cx,
                            )
                            .await;
                            crate::app::chat_actions::load_threads_async(store, cx).await;
                        }
                    }
                    Err(e) => {
                        persist_outbox_failed(owner_uid.clone(), lid.clone(), e.clone());
                        store.update(cx, |s, cx| {
                            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                                return;
                            }
                            mark_outbox_failed_in_store(s, &tid, &lid, &e);
                            if s.active.as_deref() == Some(tid.as_str()) {
                                if let Some(m) = s.messages.iter_mut().find(|m| {
                                    m.outbox_id.as_deref() == Some(lid.as_str()) || m.id == lid
                                }) {
                                    m.pending = false;
                                    m.failed = true;
                                    m.failed_error = Some(e.clone());
                                    s.bump_messages_rev();
                                }
                            }
                            s.show_toast(e, true, cx);
                            cx.notify();
                        });
                    }
                }
            })
            .detach();
        }
        OutboxPayload::Sticker {
            sticker_id,
            cate_id,
            sticker_type,
            ..
        } => {
            let tid = item.thread_id.clone();
            let lid = item.local_id.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let tid_bg = tid.clone();
                let res = spawn_bg(async move {
                    api::send_sticker(&tid_bg, sticker_id, cate_id, sticker_type).await
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

                match res {
                    Ok(()) => {
                        persist_outbox_delete(owner_uid.clone(), lid.clone());
                        let still_valid = store.update(cx, |s, cx| {
                            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                                return false;
                            }
                            remove_outbox_in_store(s, &tid, &lid);
                            if s.active.as_deref() == Some(tid.as_str()) {
                                let before = s.messages.len();
                                s.messages.retain(|m| {
                                    m.outbox_id.as_deref() != Some(lid.as_str()) && m.id != lid
                                });
                                if s.messages.len() != before {
                                    s.bump_messages_rev();
                                }
                            } else {
                                api::invalidate_thread_msg_cache(&tid);
                            }
                            cx.notify();
                            true
                        });
                        if still_valid {
                            let st = store.clone();
                            cx.update(|cx| crate::app::chat_actions::load_chat_now(st, tid, cx));
                        }
                    }
                    Err(e) => {
                        persist_outbox_failed(owner_uid.clone(), lid.clone(), e.clone());
                        store.update(cx, |s, cx| {
                            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                                return;
                            }
                            mark_outbox_failed_in_store(s, &tid, &lid, &e);
                            if s.active.as_deref() == Some(tid.as_str()) {
                                if let Some(m) = s.messages.iter_mut().find(|m| {
                                    m.outbox_id.as_deref() == Some(lid.as_str()) || m.id == lid
                                }) {
                                    m.pending = false;
                                    m.failed = true;
                                    m.failed_error = Some(e.clone());
                                    s.bump_messages_rev();
                                }
                            }
                            s.show_toast(e, true, cx);
                            cx.notify();
                        });
                    }
                }
            })
            .detach();
        }
    }
}

/// Huỷ bỏ hoàn toàn một tin nhắn lỗi khỏi khung chat, RAM và bảng `outbox` SQLCipher.
pub fn discard_outbox_item(store: Entity<AppStore>, local_id: String, cx: &mut App) {
    let owner_uid = store.update(cx, |s, cx| {
        let before = s.messages.len();
        s.messages
            .retain(|m| m.outbox_id.as_deref() != Some(local_id.as_str()) && m.id != local_id);
        if s.messages.len() != before {
            s.bump_messages_rev();
        }
        remove_outbox_in_store(s, "", &local_id);
        cx.notify();
        s.my_uid.clone()
    });
    persist_outbox_delete(owner_uid, local_id);
}

/// Tự động gửi lại tuần tự (cách nhau 250ms) các mục `outbox` đủ điều kiện khi WS kết nối lại.
pub fn auto_retry_eligible_on_reconnect(store: Entity<AppStore>, cx: &mut App) {
    let now = crate::app::chat_actions::now_ms();
    let (sess_gen, owner_uid, eligible_ids) = {
        let s = store.read(cx);
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return;
        }
        let mut items: Vec<(i64, i64, String)> = Vec::new();
        for list in s.outbox_by_thread.values() {
            for item in list {
                let in_session = s.outbox_in_session_ids.contains(&item.local_id);
                if is_auto_retry_eligible(
                    &item.status,
                    in_session,
                    now,
                    item.auto_retry_until_ms,
                ) {
                    items.push((item.created_at_ms, item.client_id, item.local_id.clone()));
                }
            }
        }
        items.sort_by_key(|(ts, cid, _)| (*ts, *cid));
        let ids: Vec<String> = items.into_iter().map(|(_, _, id)| id).collect();
        (s.session_gen, s.my_uid.clone(), ids)
    };

    if eligible_ids.is_empty() {
        return;
    }

    cx.spawn(async move |cx: &mut AsyncApp| {
        for (idx, lid) in eligible_ids.into_iter().enumerate() {
            if idx > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(AUTO_RETRY_SPACING_MS))
                    .await;
            }
            let still_ok = store.read_with(cx, |s, _| {
                s.logged_in
                    && s.session_gen == sess_gen
                    && s.my_uid == owner_uid
                    && s.connection_state == ConnectionState::Connected
            });
            if !still_ok {
                return;
            }
            let st = store.clone();
            cx.update(|cx| retry_outbox_item(st, lid, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_text_outbox(
        local_id: &str,
        client_id: i64,
        tid: &str,
        status: &str,
        ts: i64,
    ) -> OutboxItem {
        OutboxItem {
            local_id: local_id.to_string(),
            client_id,
            thread_id: tid.to_string(),
            kind: "text".to_string(),
            payload: OutboxPayload::Text {
                text: format!("msg-{client_id}"),
                quote: None,
                mentions: None,
                styles: None,
            },
            status: status.to_string(),
            last_error: if status == "failed" {
                Some("timeout".to_string())
            } else {
                None
            },
            created_at_ms: ts,
            auto_retry_until_ms: ts + AUTO_RETRY_WINDOW_MS,
        }
    }

    #[test]
    fn auto_retry_eligibility_enforces_session_and_three_minute_window() {
        let created = 1_000_000;
        let deadline = created + AUTO_RETRY_WINDOW_MS;

        // Trong phiên hiện tại, đang failed, trong cửa sổ 3 phút -> hợp lệ.
        assert!(is_auto_retry_eligible("failed", true, created + 60_000, deadline));
        assert!(is_auto_retry_eligible("failed", true, deadline, deadline));

        // Quá cửa sổ 3 phút -> KHÔNG tự gửi lại.
        assert!(!is_auto_retry_eligible("failed", true, deadline + 1, deadline));

        // Khôi phục từ phiên trước (`in_current_session = false`) -> KHÔNG tự gửi lại.
        assert!(!is_auto_retry_eligible("failed", false, created + 1_000, deadline));

        // Mốc cửa sổ bằng 0 (bị ngắt khi restart) -> KHÔNG tự gửi lại.
        assert!(!is_auto_retry_eligible("failed", true, created + 1_000, 0));

        // Đang pending -> KHÔNG gửi lại trùng.
        assert!(!is_auto_retry_eligible("pending", true, created + 1_000, deadline));
    }

    #[test]
    fn merge_outbox_into_messages_appends_and_deduplicates() {
        let mut outbox: HashMap<String, Vec<OutboxItem>> = HashMap::new();
        outbox.insert(
            "t1".to_string(),
            vec![
                sample_text_outbox("pending-100", 100, "t1", "failed", 1_000),
                sample_text_outbox("pending-200", 200, "t1", "failed", 2_000),
                OutboxItem {
                    local_id: "outbox-att-300-1".to_string(),
                    client_id: 300,
                    thread_id: "t1".to_string(),
                    kind: "attachment".to_string(),
                    payload: OutboxPayload::Attachment {
                        path: "/tmp/report.pdf".to_string(),
                        is_image: false,
                        caption: "tai lieu".to_string(),
                    },
                    status: "failed".to_string(),
                    last_error: Some("offline".to_string()),
                    created_at_ms: 3_000,
                    auto_retry_until_ms: 0,
                },
            ],
        );

        let mut messages = vec![
            // Đã có sẵn bubble pending-100 trong danh sách -> không nhân đôi, chỉ đồng bộ lỗi.
            api::Message {
                id: "pending-100".to_string(),
                cli_id: "100".to_string(),
                text: "msg-100".to_string(),
                ts: 1_000,
                mine: true,
                kind: "webchat".to_string(),
                pending: true,
                failed: false,
                ..Default::default()
            },
            // Tin 200 đã được server xác nhận (id thật, trùng cli_id) -> không chèn đè bubble lỗi.
            api::Message {
                id: "server-200".to_string(),
                cli_id: "200".to_string(),
                text: "msg-200".to_string(),
                ts: 2_000,
                mine: true,
                kind: "webchat".to_string(),
                pending: false,
                failed: false,
                ..Default::default()
            },
        ];

        merge_outbox_into_messages("t1", &outbox, &mut messages);

        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].id, "pending-100");
        assert!(!messages[0].pending && messages[0].failed);
        assert_eq!(messages[0].outbox_id.as_deref(), Some("pending-100"));
        assert_eq!(messages[0].failed_error.as_deref(), Some("timeout"));

        assert_eq!(messages[1].id, "server-200");
        assert!(!messages[1].failed && messages[1].outbox_id.is_none());

        assert_eq!(messages[2].id, "outbox-att-300-1");
        assert!(messages[2].failed);
        assert_eq!(messages[2].outbox_id.as_deref(), Some("outbox-att-300-1"));
        assert_eq!(
            messages[2].attachment.as_ref().map(|a| a.title.as_str()),
            Some("report.pdf")
        );

        // Gọi lần 2 vẫn bất biến (idempotent, không nhân đôi).
        merge_outbox_into_messages("t1", &outbox, &mut messages);
        assert_eq!(messages.len(), 3);
    }
}
