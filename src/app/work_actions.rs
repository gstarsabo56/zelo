//! Điều phối trạng thái và thao tác nghiệp vụ cho Zelo Work OS:
//! triage hội thoại, thư mục công việc, hẹn nhắc (snooze), ghi chú riêng,
//! đầu việc gắn tin nhắn (Tasks Hub), đánh dấu cục bộ và Split-View thời gian thực.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{App, AsyncApp, Entity};
use zalo_app::work::{
    is_snooze_due, WorkBookmark, WorkFolder, WorkTask, WorkThreadMeta, WorkTriageState,
};

use crate::api;
use crate::app::{chat_actions, spawn_bg, AppEvent, AppStore, WorkNavView};
use crate::i18n;

const SPLIT_INITIAL_LIMIT: usize = 80;
const SPLIT_MAX_MESSAGES: usize = 120;

static WORK_ID_SEQ: AtomicU64 = AtomicU64::new(1);
static SNOOZE_TIMER_GEN: AtomicU64 = AtomicU64::new(0);

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn next_work_id(prefix: &str) -> String {
    let seq = WORK_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{seq}", now_ms())
}

fn sort_work_tasks(tasks: &mut [WorkTask]) {
    tasks.sort_by(|a, b| {
        a.done
            .cmp(&b.done)
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| {
                a.due_at_ms
                    .unwrap_or(i64::MAX)
                    .cmp(&b.due_at_ms.unwrap_or(i64::MAX))
            })
            .then_with(|| b.created_at_ms.cmp(&a.created_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn bookmark_matches_msg(b: &WorkBookmark, tid: &str, msg_id: &str, msg_ts: i64) -> bool {
    if b.thread_id != tid {
        return false;
    }
    if !msg_id.is_empty() && !b.msg_id.is_empty() {
        return b.msg_id == msg_id;
    }
    msg_ts > 0 && b.msg_ts == msg_ts
}

fn persist_thread_meta_bg(owner_uid: String, meta: WorkThreadMeta) {
    if owner_uid.trim().is_empty() || meta.thread_id.trim().is_empty() {
        return;
    }
    let api_gen = api::current_session_gen();
    spawn_bg(async move {
        let _ = tokio::task::spawn_blocking(move || {
            if api::current_session_gen() != api_gen {
                return;
            }
            let _ = api::upsert_work_thread_meta(&owner_uid, &meta);
        })
        .await;
    });
}

/// Nạp toàn bộ dữ liệu Zelo Work OS từ SQLCipher khi đăng nhập (hoặc dọn sạch khi đăng xuất).
pub fn hydrate_work_os_on_login(store: Entity<AppStore>, cx: &mut App) {
    let (logged_in, sess_gen, owner_uid) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen, s.my_uid.clone())
    };
    if !logged_in || owner_uid.trim().is_empty() {
        store.update(cx, |s, cx| {
            s.work_folders.clear();
            s.work_meta.clear();
            s.work_tasks.clear();
            s.work_bookmarks.clear();
            s.work_nav = WorkNavView::AllChats;
            s.split_thread_id = None;
            s.split_messages.clear();
            s.split_loading = false;
            s.split_seq = s.split_seq.wrapping_add(1);
            s.bump_split_messages_rev();
            s.template_drawer_open = false;
            cx.notify();
        });
        return;
    }

    let api_gen = api::current_session_gen();
    let uid_bg = owner_uid.clone();
    let now = now_ms();

    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move {
            tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return Err("stale session".to_string());
                }
                api::load_work_snapshot(&uid_bg, now)
            })
            .await
            .map_err(|e| e.to_string())?
        })
        .await;

        let Ok(Ok(snap)) = res else {
            return;
        };

        let hydrated = store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                return false;
            }
            s.work_folders = snap.folders;
            s.work_meta = snap
                .meta
                .into_iter()
                .map(|m| (m.thread_id.clone(), m))
                .collect();
            let mut tasks = snap.tasks;
            sort_work_tasks(&mut tasks);
            s.work_tasks = tasks;
            s.work_bookmarks = snap.bookmarks;
            cx.notify();
            true
        });

        if hydrated {
            cx.update(|cx| {
                check_due_snoozes(store.clone(), cx);
            });
        }
    })
    .detach();
}

/// Khởi chạy bộ đếm 60 giây kiểm tra hẹn nhắc đến hạn (tự dừng ngay khi đổi `session_gen` hoặc đăng xuất).
pub fn start_snooze_timer(store: Entity<AppStore>, cx: &mut App) {
    let (logged_in, sess_gen) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen)
    };
    if !logged_in {
        return;
    }
    let marker = sess_gen.max(1);
    if SNOOZE_TIMER_GEN.swap(marker, Ordering::SeqCst) == marker {
        return;
    }

    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            let still_active = store.read_with(cx, |s, _| {
                s.logged_in && s.session_gen == sess_gen
            });
            if !still_active {
                break;
            }
            cx.update(|cx| {
                check_due_snoozes(store.clone(), cx);
            });
        }
    })
    .detach();
}

/// Chuyển khung điều hướng Work OS và đồng bộ `rail_tab` tương ứng.
pub fn set_work_nav(store: Entity<AppStore>, nav: WorkNavView, cx: &mut App) {
    store.update(cx, |s, cx| {
        s.rail_tab = match &nav {
            WorkNavView::Contacts => 1,
            WorkNavView::TasksHub => 2,
            _ => 0,
        };
        if !matches!(nav, WorkNavView::AllChats) {
            s.stranger_filter = false;
        }
        s.work_nav = nav;
        cx.notify();
    });
}

/// Cập nhật trạng thái triage của hội thoại (tự xoá lịch hẹn nhắc nếu đang đặt).
pub fn set_thread_triage(
    store: Entity<AppStore>,
    tid: String,
    triage: WorkTriageState,
    cx: &mut App,
) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let now = now_ms();
        let entry = s
            .work_meta
            .entry(tid.clone())
            .or_insert_with(|| WorkThreadMeta {
                thread_id: tid.clone(),
                ..Default::default()
            });
        entry.triage = triage.as_str().to_string();
        entry.snooze_until_ms = None;
        entry.updated_at_ms = now;
        let snapshot = entry.clone();
        cx.notify();
        Some((s.my_uid.clone(), snapshot))
    });
    if let Some((owner_uid, meta)) = persisted {
        persist_thread_meta_bg(owner_uid, meta);
    }
}

/// Gắn hoặc gỡ thư mục công việc cho hội thoại.
pub fn set_thread_folder(
    store: Entity<AppStore>,
    tid: String,
    folder_id: Option<String>,
    cx: &mut App,
) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let normalized = folder_id
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty());

    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let now = now_ms();
        let entry = s
            .work_meta
            .entry(tid.clone())
            .or_insert_with(|| WorkThreadMeta {
                thread_id: tid.clone(),
                ..Default::default()
            });
        entry.folder_id = normalized;
        entry.updated_at_ms = now;
        let snapshot = entry.clone();
        cx.notify();
        Some((s.my_uid.clone(), snapshot))
    });
    if let Some((owner_uid, meta)) = persisted {
        persist_thread_meta_bg(owner_uid, meta);
    }
}

/// Đặt hoặc huỷ lịch hẹn nhắc (snooze) cho hội thoại.
pub fn snooze_thread(
    store: Entity<AppStore>,
    tid: String,
    until_ms: Option<i64>,
    cx: &mut App,
) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let clean_until = until_ms.filter(|&v| v > 0);
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let now = now_ms();
        let entry = s
            .work_meta
            .entry(tid.clone())
            .or_insert_with(|| WorkThreadMeta {
                thread_id: tid.clone(),
                ..Default::default()
            });
        entry.snooze_until_ms = clean_until;
        entry.updated_at_ms = now;
        let snapshot = entry.clone();
        let lang = s.lang();
        let toast = if clean_until.is_some() {
            i18n::t(lang, "Đã hẹn nhắc hội thoại", "Conversation snoozed")
        } else {
            i18n::t(lang, "Đã bỏ hẹn nhắc", "Snooze cleared")
        };
        s.show_toast(toast, false, cx);
        cx.notify();
        Some((s.my_uid.clone(), snapshot))
    });
    if let Some((owner_uid, meta)) = persisted {
        persist_thread_meta_bg(owner_uid, meta);
    }
}

/// Lưu ghi chú riêng (mã hoá trong SQLCipher) cho hội thoại.
pub fn save_thread_note(store: Entity<AppStore>, tid: String, note: String, cx: &mut App) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let now = now_ms();
        let entry = s
            .work_meta
            .entry(tid.clone())
            .or_insert_with(|| WorkThreadMeta {
                thread_id: tid.clone(),
                ..Default::default()
            });
        if entry.private_note == note {
            return None;
        }
        entry.private_note = note;
        entry.updated_at_ms = now;
        let snapshot = entry.clone();
        cx.notify();
        Some((s.my_uid.clone(), snapshot))
    });
    if let Some((owner_uid, meta)) = persisted {
        persist_thread_meta_bg(owner_uid, meta);
    }
}

/// Tạo thư mục công việc mới.
pub fn create_work_folder(
    store: Entity<AppStore>,
    name: String,
    color_key: String,
    cx: &mut App,
) {
    let clean_name = name.trim().to_string();
    if clean_name.is_empty() {
        return;
    }
    let clean_color = {
        let c = color_key.trim();
        if c.is_empty() {
            "pine".to_string()
        } else {
            c.to_string()
        }
    };
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let sort_order = s
            .work_folders
            .iter()
            .map(|f| f.sort_order)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        let folder = WorkFolder {
            id: next_work_id("wf"),
            name: clean_name,
            color_key: clean_color,
            sort_order,
            created_at_ms: now_ms(),
        };
        s.work_folders.push(folder.clone());
        cx.notify();
        Some((s.my_uid.clone(), folder))
    });
    if let Some((owner_uid, folder)) = persisted {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::upsert_work_folder(&owner_uid, &folder);
            })
            .await;
        });
    }
}

/// Xoá thư mục công việc và gỡ `folder_id` khỏi các hội thoại đang gắn thư mục đó.
pub fn delete_work_folder(store: Entity<AppStore>, folder_id: String, cx: &mut App) {
    let fid = folder_id.trim().to_string();
    if fid.is_empty() {
        return;
    }
    let owner_uid = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        s.work_folders.retain(|f| f.id != fid);
        for m in s.work_meta.values_mut() {
            if m.folder_id.as_deref() == Some(fid.as_str()) {
                m.folder_id = None;
            }
        }
        if matches!(&s.work_nav, WorkNavView::Folder(cur) if cur == &fid) {
            s.work_nav = WorkNavView::AllChats;
            s.rail_tab = 0;
        }
        cx.notify();
        Some(s.my_uid.clone())
    });
    if let Some(owner_uid) = owner_uid {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::delete_work_folder(&owner_uid, &fid);
            })
            .await;
        });
    }
}

/// Tạo đầu việc mới (có thể gắn trực tiếp tới hội thoại và tin nhắn gốc).
#[allow(clippy::too_many_arguments)]
pub fn create_work_task(
    store: Entity<AppStore>,
    thread_id: String,
    thread_name: String,
    msg_id: String,
    msg_ts: i64,
    msg_preview: String,
    title: String,
    priority: i32,
    due_at_ms: Option<i64>,
    cx: &mut App,
) {
    let clean_title = title.trim().to_string();
    if clean_title.is_empty() {
        return;
    }
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let now = now_ms();
        let task = WorkTask {
            id: next_work_id("wt"),
            thread_id: thread_id.trim().to_string(),
            thread_name: thread_name.trim().to_string(),
            msg_id: msg_id.trim().to_string(),
            msg_ts,
            msg_preview: msg_preview.trim().chars().take(240).collect(),
            title: clean_title,
            priority: priority.clamp(0, 2),
            due_at_ms: due_at_ms.filter(|&v| v > 0),
            done: false,
            created_at_ms: now,
            updated_at_ms: now,
        };
        s.work_tasks.push(task.clone());
        sort_work_tasks(&mut s.work_tasks);
        let msg = i18n::t(s.lang(), "Đã thêm đầu việc", "Task created");
        s.show_toast(msg, false, cx);
        cx.notify();
        Some((s.my_uid.clone(), task))
    });
    if let Some((owner_uid, task)) = persisted {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::upsert_work_task(&owner_uid, &task);
            })
            .await;
        });
    }
}

/// Đảo trạng thái hoàn thành của một đầu việc.
pub fn toggle_work_task_done(store: Entity<AppStore>, task_id: String, cx: &mut App) {
    let id = task_id.trim().to_string();
    if id.is_empty() {
        return;
    }
    let persisted = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let task = s.work_tasks.iter_mut().find(|t| t.id == id)?;
        task.done = !task.done;
        task.updated_at_ms = now_ms();
        let snapshot = task.clone();
        sort_work_tasks(&mut s.work_tasks);
        cx.notify();
        Some((s.my_uid.clone(), snapshot))
    });
    if let Some((owner_uid, task)) = persisted {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::upsert_work_task(&owner_uid, &task);
            })
            .await;
        });
    }
}

/// Xoá một đầu việc khỏi danh sách và SQLCipher.
pub fn delete_work_task(store: Entity<AppStore>, task_id: String, cx: &mut App) {
    let id = task_id.trim().to_string();
    if id.is_empty() {
        return;
    }
    let owner_uid = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let before = s.work_tasks.len();
        s.work_tasks.retain(|t| t.id != id);
        if s.work_tasks.len() == before {
            return None;
        }
        cx.notify();
        Some(s.my_uid.clone())
    });
    if let Some(owner_uid) = owner_uid {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::delete_work_task(&owner_uid, &id);
            })
            .await;
        });
    }
}

/// Bật/tắt đánh dấu cục bộ (bookmark) cho một tin nhắn.
pub fn toggle_work_bookmark(
    store: Entity<AppStore>,
    tid: String,
    msg_id: String,
    msg_ts: i64,
    sender_name: String,
    preview: String,
    cx: &mut App,
) {
    let tid = tid.trim().to_string();
    let msg_id = msg_id.trim().to_string();
    if tid.is_empty() || (msg_id.is_empty() && msg_ts <= 0) {
        return;
    }
    enum BookmarkOp {
        Upsert(String, WorkBookmark),
        Delete(String, String),
    }

    let op = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let lang = s.lang();
        if let Some(pos) = s
            .work_bookmarks
            .iter()
            .position(|b| bookmark_matches_msg(b, &tid, &msg_id, msg_ts))
        {
            let removed = s.work_bookmarks.remove(pos);
            let toast = i18n::t(lang, "Đã bỏ đánh dấu", "Bookmark removed");
            s.show_toast(toast, false, cx);
            cx.notify();
            Some(BookmarkOp::Delete(s.my_uid.clone(), removed.id))
        } else {
            let bm = WorkBookmark {
                id: next_work_id("wb"),
                thread_id: tid,
                msg_id,
                msg_ts,
                sender_name: sender_name.trim().to_string(),
                preview: preview.trim().chars().take(240).collect(),
                note: String::new(),
                created_at_ms: now_ms(),
            };
            s.work_bookmarks.insert(0, bm.clone());
            let toast = i18n::t(lang, "Đã đánh dấu tin nhắn", "Message bookmarked");
            s.show_toast(toast, false, cx);
            cx.notify();
            Some(BookmarkOp::Upsert(s.my_uid.clone(), bm))
        }
    });

    if let Some(op) = op {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                match op {
                    BookmarkOp::Upsert(uid, bm) => {
                        let _ = api::upsert_work_bookmark(&uid, &bm);
                    }
                    BookmarkOp::Delete(uid, id) => {
                        let _ = api::delete_work_bookmark(&uid, &id);
                    }
                }
            })
            .await;
        });
    }
}

/// Xoá một đánh dấu cục bộ theo ID.
pub fn delete_work_bookmark(store: Entity<AppStore>, bookmark_id: String, cx: &mut App) {
    let id = bookmark_id.trim().to_string();
    if id.is_empty() {
        return;
    }
    let owner_uid = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let before = s.work_bookmarks.len();
        s.work_bookmarks.retain(|b| b.id != id);
        if s.work_bookmarks.len() == before {
            return None;
        }
        cx.notify();
        Some(s.my_uid.clone())
    });
    if let Some(owner_uid) = owner_uid {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                let _ = api::delete_work_bookmark(&owner_uid, &id);
            })
            .await;
        });
    }
}

/// Kiểm tra các hội thoại đã đến hạn hẹn nhắc, tự chuyển sang `NeedsReply`,
/// lưu xuống SQLCipher và hiển thị thông báo ngắn gọn.
pub fn check_due_snoozes(store: Entity<AppStore>, cx: &mut App) {
    let now = now_ms();
    let resurfaced = store.update(cx, |s, cx| {
        if !s.logged_in || s.my_uid.trim().is_empty() {
            return None;
        }
        let mut updated: Vec<WorkThreadMeta> = Vec::new();
        let mut names: Vec<String> = Vec::new();

        for meta in s.work_meta.values_mut() {
            if is_snooze_due(Some(meta), now) {
                meta.snooze_until_ms = None;
                meta.triage = WorkTriageState::NeedsReply.as_str().to_string();
                meta.updated_at_ms = now;
                updated.push(meta.clone());
            }
        }
        if updated.is_empty() {
            return None;
        }

        for m in &updated {
            let label = s
                .threads
                .iter()
                .find(|t| t.id == m.thread_id)
                .map(|t| {
                    if !t.group && !t.alias.trim().is_empty() {
                        t.alias.trim().to_string()
                    } else {
                        t.name.clone()
                    }
                })
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| m.thread_id.clone());
            names.push(label);
        }

        let lang = s.lang();
        let toast = if names.len() == 1 {
            if lang.is_en() {
                format!("Snooze due: {}", names[0])
            } else {
                format!("Đến hẹn nhắc: {}", names[0])
            }
        } else if lang.is_en() {
            format!("{} snoozed conversations due", names.len())
        } else {
            format!("{} hội thoại đến hẹn nhắc", names.len())
        };
        s.show_toast(toast, false, cx);
        cx.notify();
        Some((s.my_uid.clone(), updated))
    });

    if let Some((owner_uid, metas)) = resurfaced {
        let api_gen = api::current_session_gen();
        spawn_bg(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if api::current_session_gen() != api_gen {
                    return;
                }
                for m in &metas {
                    let _ = api::upsert_work_thread_meta(&owner_uid, m);
                }
            })
            .await;
        });
    }
}

/// Mở hội thoại ở khung chia đôi (Split-View), nạp 80 tin nhắn gần nhất bất đồng bộ.
pub fn open_split_thread(store: Entity<AppStore>, tid: String, cx: &mut App) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let pin_locked = {
        let s = store.read(cx);
        s.threads
            .iter()
            .any(|th| th.id == tid && th.hidden && th.pin_protected)
            && !s.unlocked_hidden.contains(&tid)
    };
    if pin_locked {
        store.update(cx, |s, cx| {
            let msg = i18n::t(
                s.lang(),
                "Hội thoại đang được khoá mã PIN",
                "Conversation is locked with a PIN",
            );
            s.show_toast(msg, true, cx);
        });
        return;
    }

    let prepared = store.update(cx, |s, cx| {
        if !s.logged_in {
            return None;
        }
        s.split_seq = s.split_seq.wrapping_add(1);
        let seq = s.split_seq;
        s.split_thread_id = Some(tid.clone());
        s.split_loading = true;
        if let Some(mut cached) = api::history_cached_only(&tid) {
            chat_actions::dedupe_messages(&mut cached);
            cached.sort_by_key(|m| m.ts);
            if cached.len() > SPLIT_INITIAL_LIMIT {
                let drop_n = cached.len() - SPLIT_INITIAL_LIMIT;
                cached.drain(..drop_n);
            }
            s.split_messages = cached;
        } else {
            s.split_messages.clear();
        }
        s.bump_split_messages_rev();
        cx.notify();
        Some((s.session_gen, seq))
    });

    let Some((sess_gen, seq)) = prepared else {
        return;
    };

    let tid_bg = tid.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move { api::load_messages(&tid_bg, SPLIT_INITIAL_LIMIT).await })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

        store.update(cx, |s, cx| {
            if !s.logged_in
                || s.session_gen != sess_gen
                || s.split_seq != seq
                || s.split_thread_id.as_deref() != Some(tid.as_str())
            {
                return;
            }
            if let Ok(mut msgs) = res {
                chat_actions::dedupe_messages(&mut msgs);
                msgs.sort_by_key(|m| m.ts);
                if msgs.len() > SPLIT_INITIAL_LIMIT {
                    let drop_n = msgs.len() - SPLIT_INITIAL_LIMIT;
                    msgs.drain(..drop_n);
                }
                s.split_messages = msgs;
            }
            s.split_loading = false;
            s.bump_split_messages_rev();
            cx.notify();
        });
    })
    .detach();
}

/// Đóng khung Split-View và giải phóng bộ đệm tin nhắn phụ.
pub fn close_split_thread(store: Entity<AppStore>, cx: &mut App) {
    store.update(cx, |s, cx| {
        s.split_seq = s.split_seq.wrapping_add(1);
        s.split_thread_id = None;
        s.split_messages.clear();
        s.split_loading = false;
        s.bump_split_messages_rev();
        cx.notify();
    });
}

/// Hoán đổi hội thoại giữa khung chính (`active`) và khung chia đôi (`split_thread_id`).
pub fn swap_split_and_primary(store: Entity<AppStore>, cx: &mut App) {
    let (primary, split) = {
        let s = store.read(cx);
        (s.active.clone(), s.split_thread_id.clone())
    };
    let Some(split_tid) = split else {
        return;
    };
    chat_actions::select_thread(store.clone(), split_tid, cx);
    if let Some(primary_tid) = primary {
        open_split_thread(store, primary_tid, cx);
    } else {
        close_split_thread(store, cx);
    }
}

/// Gửi tin nhắn văn bản trực tiếp vào hội thoại đang mở ở khung Split-View.
pub fn send_split_text(store: Entity<AppStore>, text: String, cx: &mut App) {
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    let prepared = store.update(cx, |s, cx| {
        if !s.logged_in {
            return None;
        }
        let tid = s.split_thread_id.clone()?;
        let now = now_ms();
        let local_id = next_work_id("pending-split");
        let sender_name = if !s.me.name.trim().is_empty() {
            s.me.name.clone()
        } else {
            s.account.clone()
        };
        let optimistic = api::Message {
            id: local_id.clone(),
            cli_id: String::new(),
            text: trimmed.clone(),
            ts: now,
            mine: true,
            sender: sender_name,
            sender_uid: s.my_uid.clone(),
            kind: "webchat".to_string(),
            pending: true,
            ..Default::default()
        };
        apply_live_message_to_split(s, &tid, optimistic);
        cx.notify();
        Some((s.session_gen, tid, local_id, s.lang()))
    });

    let Some((sess_gen, tid, local_id, lang)) = prepared else {
        return;
    };

    let tid_bg = tid.clone();
    let text_bg = trimmed.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move { api::send_text(&tid_bg, &text_bg).await })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

        store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen {
                return;
            }
            match res {
                Ok((cli_id, msg_id)) => {
                    if s.split_thread_id.as_deref() == Some(tid.as_str()) {
                        if let Some(m) = s.split_messages.iter_mut().find(|m| m.id == local_id) {
                            m.pending = false;
                            m.failed = false;
                            if !cli_id.is_empty() {
                                m.cli_id = cli_id;
                            }
                            if !msg_id.is_empty() {
                                m.id = msg_id;
                            }
                        }
                        chat_actions::dedupe_messages(&mut s.split_messages);
                        s.split_messages.sort_by_key(|m| m.ts);
                        s.bump_split_messages_rev();
                        cx.notify();
                    }
                }
                Err(err) => {
                    if s.split_thread_id.as_deref() == Some(tid.as_str()) {
                        if let Some(m) = s.split_messages.iter_mut().find(|m| m.id == local_id) {
                            m.pending = false;
                            m.failed = true;
                            m.failed_error = Some(err.clone());
                        }
                        s.bump_split_messages_rev();
                    }
                    let msg = if lang.is_en() {
                        format!("Send failed: {err}")
                    } else {
                        format!("Gửi tin thất bại: {err}")
                    };
                    s.show_toast(msg, true, cx);
                    cx.notify();
                }
            }
        });
    })
    .detach();
}

/// Nhảy từ Tasks Hub hoặc Dossier thẳng tới hội thoại và tin nhắn gốc.
pub fn jump_to_work_target(
    store: Entity<AppStore>,
    thread_id: String,
    msg_ts: i64,
    msg_id: String,
    cx: &mut App,
) {
    let tid = thread_id.trim().to_string();
    store.update(cx, |s, cx| {
        s.work_nav = WorkNavView::AllChats;
        s.rail_tab = 0;
        s.side_tab = 0;
        s.stranger_filter = false;
        cx.notify();
    });
    if tid.is_empty() {
        return;
    }
    let clean_msg_id = msg_id.trim().to_string();
    if msg_ts > 0 || !clean_msg_id.is_empty() {
        chat_actions::select_thread_for_jump(store.clone(), tid, cx);
        chat_actions::jump_to(store, clean_msg_id, String::new(), msg_ts, cx);
    } else {
        chat_actions::select_thread(store, tid, cx);
    }
}

/// Trích dẫn một tin nhắn từ khung Split-View sang ô soạn tin của khung chính.
pub fn quote_split_msg_to_primary(
    store: Entity<AppStore>,
    sender_name: String,
    text: String,
    cx: &mut App,
) {
    let body = text.trim();
    if body.is_empty() {
        return;
    }
    let who = sender_name.trim();
    let snippet: String = body.chars().take(240).collect();
    let quote_line = if who.is_empty() {
        format!("> {snippet}\n")
    } else {
        format!("> [{who}]: {snippet}\n")
    };

    store.update(cx, |s, cx| {
        if s.draft.trim().is_empty() {
            s.draft = quote_line;
        } else if s.draft.ends_with('\n') {
            s.draft.push_str(&quote_line);
        } else {
            s.draft.push('\n');
            s.draft.push_str(&quote_line);
        }
        let next_draft = s.draft.clone();
        let toast = i18n::t(
            s.lang(),
            "Đã trích dẫn sang khung chính",
            "Quoted into primary chat",
        );
        s.show_toast(toast, false, cx);
        cx.emit(AppEvent::ComposerSetDraft(next_draft));
        cx.emit(AppEvent::FocusComposer);
        cx.notify();
    });
}

/// Hợp nhất tin nhắn thời gian thực vào `split_messages` (giới hạn tối đa 120 tin)
/// nếu `tid` khớp với hội thoại đang mở ở Split-View.
pub fn apply_live_message_to_split(s: &mut AppStore, tid: &str, m: api::Message) -> bool {
    if s.split_thread_id.as_deref() != Some(tid) {
        return false;
    }

    let dup_idx = s.split_messages.iter().position(|x| {
        (!m.id.is_empty() && !x.id.is_empty() && x.id == m.id)
            || (!m.cli_id.is_empty() && x.mine == m.mine && x.cli_id == m.cli_id)
            || (x.mine
                && m.mine
                && (x.pending || x.id.starts_with("pending-split-") || m.pending)
                && x.kind == m.kind
                && x.text == m.text
                && (x.ts - m.ts).abs() < 120_000)
            || (x.ts == m.ts
                && x.kind == m.kind
                && x.text == m.text
                && (x.sender == m.sender || x.mine == m.mine))
    });

    if let Some(idx) = dup_idx {
        let cur = &mut s.split_messages[idx];
        if !m.id.is_empty() && !m.id.starts_with("pending-split-") {
            cur.id = m.id;
        }
        if !m.cli_id.is_empty() {
            cur.cli_id = m.cli_id;
        }
        if !m.pending {
            cur.pending = false;
            cur.failed = m.failed;
            if m.ts > 0 {
                cur.ts = m.ts;
            }
        }
        if !m.text.is_empty() {
            cur.text = m.text;
        }
        if !m.sender.is_empty() {
            cur.sender = m.sender;
        }
        if m.attachment.is_some() {
            cur.attachment = m.attachment;
        }
        if !m.raw.is_empty() {
            cur.raw = m.raw;
        }
    } else {
        s.split_messages.push(m);
    }

    chat_actions::dedupe_messages(&mut s.split_messages);
    s.split_messages.sort_by_key(|x| x.ts);
    if s.split_messages.len() > SPLIT_MAX_MESSAGES {
        let excess = s.split_messages.len() - SPLIT_MAX_MESSAGES;
        s.split_messages.drain(..excess);
    }
    s.bump_split_messages_rev();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_live_message_merges_optimistic_and_caps_at_120() {
        let mut s = AppStore::new();
        s.split_thread_id = Some("t_split".to_string());

        // Optimistic echo followed by confirmed server echo must merge without duplicating.
        let opt = api::Message {
            id: "pending-split-1000-1".to_string(),
            text: "Đã nhận file".to_string(),
            ts: 10_000,
            mine: true,
            kind: "webchat".to_string(),
            pending: true,
            ..Default::default()
        };
        assert!(apply_live_message_to_split(&mut s, "t_split", opt));
        assert_eq!(s.split_messages.len(), 1);
        assert!(s.split_messages[0].pending);

        let confirmed = api::Message {
            id: "srv-999".to_string(),
            cli_id: "c-999".to_string(),
            text: "Đã nhận file".to_string(),
            ts: 10_250,
            mine: true,
            kind: "webchat".to_string(),
            pending: false,
            ..Default::default()
        };
        assert!(apply_live_message_to_split(&mut s, "t_split", confirmed));
        assert_eq!(s.split_messages.len(), 1);
        assert_eq!(s.split_messages[0].id, "srv-999");
        assert!(!s.split_messages[0].pending);

        // Unrelated thread must be ignored.
        let other = api::Message {
            id: "other-1".to_string(),
            text: "Ignore".to_string(),
            ts: 11_000,
            ..Default::default()
        };
        assert!(!apply_live_message_to_split(&mut s, "t_other", other));

        // Capped at 120 newest messages.
        for i in 0..140 {
            let msg = api::Message {
                id: format!("m-{i}"),
                text: format!("msg {i}"),
                ts: 20_000 + i as i64 * 100,
                kind: "webchat".to_string(),
                ..Default::default()
            };
            apply_live_message_to_split(&mut s, "t_split", msg);
        }
        assert_eq!(s.split_messages.len(), SPLIT_MAX_MESSAGES);
        assert_eq!(s.split_messages.last().unwrap().id, "m-139");
    }

    #[test]
    fn store_work_getters_compute_counts_accurately() {
        let mut s = AppStore::new();
        let now = 50_000;
        s.threads = vec![
            api::Thread {
                id: "t1".into(),
                name: "Khách A".into(),
                unread: 2,
                ..Default::default()
            },
            api::Thread {
                id: "t2".into(),
                name: "Đối tác B".into(),
                unread: 0,
                ..Default::default()
            },
            api::Thread {
                id: "t3".into(),
                name: "Nội bộ C".into(),
                unread: 5,
                muted: true,
                ..Default::default()
            },
            api::Thread {
                id: "t4".into(),
                name: "Hẹn nhắc D".into(),
                unread: 1,
                ..Default::default()
            },
        ];
        s.work_meta.insert(
            "t1".into(),
            WorkThreadMeta {
                thread_id: "t1".into(),
                triage: "none".into(),
                folder_id: Some("clients".into()),
                ..Default::default()
            },
        );
        s.work_meta.insert(
            "t2".into(),
            WorkThreadMeta {
                thread_id: "t2".into(),
                triage: "waiting".into(),
                folder_id: Some("clients".into()),
                ..Default::default()
            },
        );
        s.work_meta.insert(
            "t4".into(),
            WorkThreadMeta {
                thread_id: "t4".into(),
                triage: "needs_reply".into(),
                snooze_until_ms: Some(now + 60_000),
                ..Default::default()
            },
        );
        s.work_tasks = vec![
            WorkTask {
                id: "wt1".into(),
                thread_id: "t1".into(),
                title: "Quá hạn".into(),
                due_at_ms: Some(now - 1_000),
                done: false,
                ..Default::default()
            },
            WorkTask {
                id: "wt2".into(),
                thread_id: "t1".into(),
                title: "Sắp tới".into(),
                due_at_ms: Some(now + 10_000),
                done: false,
                ..Default::default()
            },
            WorkTask {
                id: "wt3".into(),
                thread_id: "t2".into(),
                title: "Đã xong".into(),
                due_at_ms: Some(now - 5_000),
                done: true,
                ..Default::default()
            },
        ];
        s.work_bookmarks = vec![WorkBookmark {
            id: "wb1".into(),
            thread_id: "t1".into(),
            msg_id: "m42".into(),
            msg_ts: 12_345,
            sender_name: "An".into(),
            preview: "Báo giá".into(),
            ..Default::default()
        }];
        s.split_thread_id = Some("t2".into());

        assert_eq!(s.split_thread().map(|t| t.id.as_str()), Some("t2"));
        assert_eq!(s.needs_reply_count(now), 1); // t1 only (t3 muted, t4 snoozed)
        assert_eq!(s.waiting_count(now), 1); // t2
        assert_eq!(s.snoozed_count(now), 1); // t4
        assert_eq!(s.folder_thread_count("clients"), 2);
        assert_eq!(s.open_task_count(), 2);
        assert_eq!(s.overdue_task_count(now), 1);
        assert_eq!(s.tasks_for_thread("t1").len(), 2);
        assert_eq!(s.bookmarks_for_thread("t1").len(), 1);
        assert!(s.is_msg_bookmarked("t1", "m42", 0));
        assert!(s.is_msg_bookmarked("t1", "", 12_345));
        assert!(!s.is_msg_bookmarked("t1", "m99", 99_999));
    }
}
