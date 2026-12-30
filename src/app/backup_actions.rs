//! Async actions for zero-knowledge encrypted `.zalux-backup` creation, inspection, and restore.
//!
//! All file dialogs, Argon2id key derivation, AES-256-GCM encryption/decryption, and SQLite
//! backup/merge work run exclusively inside `spawn_bg` + `tokio::task::spawn_blocking`.
//! Every post-await `AppStore` write validates `logged_in`, `session_gen`, and `my_uid`.

use std::path::PathBuf;

use gpui::{App, AsyncApp, Entity};
use zalo_app::backup::{BackupOptions, MIN_PASSWORD_LEN};

use crate::api;
use crate::app::{AppStore, chat_actions, outbox_actions, spawn_bg};
use crate::i18n::t;

/// Default suggested archive filename: `zelo-backup-YYYY-MM-DD.zelo-backup`.
pub fn default_backup_filename() -> String {
    let dt = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!(
        "zelo-backup-{:04}-{:02}-{:02}.zelo-backup",
        dt.year(),
        dt.month() as u8,
        dt.day()
    )
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Validates password, prompts the native Save dialog, and writes an encrypted `.zalux-backup`
/// off the GPUI UI thread.
pub fn run_backup_with_dialog(
    store: Entity<AppStore>,
    password: String,
    opts: BackupOptions,
    cx: &mut App,
) {
    let (logged_in, sess_gen, owner_uid, busy, lang) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen, s.my_uid.clone(), s.backup_busy, s.lang())
    };
    if !logged_in || owner_uid.trim().is_empty() || busy {
        return;
    }
    if password.chars().count() < MIN_PASSWORD_LEN {
        store.update(cx, |s, cx| {
            s.backup_error = Some(
                t(
                    lang,
                    "Mật khẩu sao lưu phải có ít nhất 8 ký tự.",
                    "Backup password must be at least 8 characters.",
                )
                .to_string(),
            );
            s.backup_result = None;
            cx.notify();
        });
        return;
    }

    store.update(cx, |s, cx| {
        s.backup_busy = true;
        s.backup_error = None;
        s.backup_result = None;
        s.backup_restore_report = None;
        cx.notify();
    });

    let suggested = default_backup_filename();
    let dlg_title = t(
        lang,
        "Lưu bản sao lưu mã hoá (.zelo-backup)",
        "Save encrypted backup (.zelo-backup)",
    )
    .to_string();

    cx.spawn(async move |cx: &mut AsyncApp| {
        let picked = spawn_bg(async move {
            let default_dir = crate::system::window_state::effective_download_dir();
            let mut dlg = rfd::AsyncFileDialog::new()
                .set_title(&dlg_title)
                .set_file_name(&suggested)
                .add_filter("Zelo Encrypted Backup", &["zelo-backup", "zalux-backup"]);
            if default_dir.is_dir() {
                dlg = dlg.set_directory(&default_dir);
            }
            dlg.save_file().await.map(|h| {
                let mut p = h.path().to_path_buf();
                if p.extension().is_none() {
                    p.set_extension("zelo-backup");
                }
                p
            })
        })
        .await
        .ok()
        .flatten();

        let Some(dest) = picked else {
            store.update(cx, |s, cx| {
                if s.logged_in && s.session_gen == sess_gen && s.my_uid == owner_uid {
                    s.backup_busy = false;
                    cx.notify();
                }
            });
            return;
        };

        let still_same = store.read_with(cx, |s, _| {
            s.logged_in && s.session_gen == sess_gen && s.my_uid == owner_uid
        });
        if !still_same {
            return;
        }

        let uid_bg = owner_uid.clone();
        let res = spawn_bg(async move {
            api::create_backup_async(uid_bg, password, opts, dest).await
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                return;
            }
            s.backup_busy = false;
            let l = s.lang();
            match res {
                Ok(summary) => {
                    let size_str = format_bytes(summary.total_bytes);
                    let detail = if l.is_en() {
                        format!(
                            "Backup complete ({size_str}): {} conversations, {} messages, {} drafts, {} todos, {} media files.",
                            summary.conversations,
                            summary.messages,
                            summary.drafts,
                            summary.todos,
                            summary.media_files,
                        )
                    } else {
                        format!(
                            "Sao lưu hoàn tất ({size_str}): {} hội thoại, {} tin nhắn, {} bản nháp, {} việc cần làm, {} tệp media.",
                            summary.conversations,
                            summary.messages,
                            summary.drafts,
                            summary.todos,
                            summary.media_files,
                        )
                    };
                    s.backup_error = None;
                    s.backup_result = Some(detail.clone());
                    s.show_toast(
                        t(l, "Đã tạo bản sao lưu mã hoá thành công", "Encrypted backup created"),
                        false,
                        cx,
                    );
                }
                Err(err) => {
                    s.backup_error = Some(err.clone());
                    s.backup_result = None;
                    let toast = if l.is_en() {
                        format!("Backup failed: {err}")
                    } else {
                        format!("Sao lưu thất bại: {err}")
                    };
                    s.show_toast(toast, true, cx);
                }
            }
        });
    })
    .detach();
}

/// Opens the native file picker for `.zalux-backup` and quickly inspects its 84-byte binary header
/// (zero Argon2id cost) to verify account match before decryption.
pub fn pick_restore_file_and_inspect(store: Entity<AppStore>, cx: &mut App) {
    let (logged_in, sess_gen, owner_uid, busy, lang) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen, s.my_uid.clone(), s.backup_busy, s.lang())
    };
    if !logged_in || owner_uid.trim().is_empty() || busy {
        return;
    }

    let dlg_title = t(
        lang,
        "Chọn tệp sao lưu (.zelo-backup / .zalux-backup)",
        "Select backup archive (.zelo-backup / .zalux-backup)",
    )
    .to_string();

    cx.spawn(async move |cx: &mut AsyncApp| {
        let picked = spawn_bg(async move {
            let default_dir = crate::system::window_state::effective_download_dir();
            let mut dlg = rfd::AsyncFileDialog::new()
                .set_title(&dlg_title)
                .add_filter("Zelo Encrypted Backup", &["zelo-backup", "zalux-backup"]);
            if default_dir.is_dir() {
                dlg = dlg.set_directory(&default_dir);
            }
            dlg.pick_file().await.map(|h| h.path().to_path_buf())
        })
        .await
        .ok()
        .flatten();

        let Some(path) = picked else {
            return;
        };

        let still_same = store.read_with(cx, |s, _| {
            s.logged_in && s.session_gen == sess_gen && s.my_uid == owner_uid
        });
        if !still_same {
            return;
        }

        let path_bg = path.clone();
        let uid_bg = owner_uid.clone();
        let res = spawn_bg(async move {
            api::inspect_backup_header_async(path_bg, uid_bg).await
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                return;
            }
            s.backup_restore_report = None;
            s.backup_result = None;
            match res {
                Ok(info) => {
                    s.backup_selected_file = Some((path, info));
                    s.backup_error = None;
                }
                Err(err) => {
                    s.backup_selected_file = None;
                    s.backup_error = Some(err);
                }
            }
            cx.notify();
        });
    })
    .detach();
}

/// Decrypts and merges the selected `.zalux-backup` file off the UI thread, then refreshes
/// conversations, drafts, and outbox immediately when complete.
pub fn run_restore_now(
    store: Entity<AppStore>,
    src_path: PathBuf,
    password: String,
    cx: &mut App,
) {
    let (logged_in, sess_gen, owner_uid, busy, lang) = {
        let s = store.read(cx);
        (s.logged_in, s.session_gen, s.my_uid.clone(), s.backup_busy, s.lang())
    };
    if !logged_in || owner_uid.trim().is_empty() || busy {
        return;
    }
    if password.is_empty() {
        store.update(cx, |s, cx| {
            s.backup_error = Some(
                t(
                    lang,
                    "Vui lòng nhập mật khẩu để giải mã bản sao lưu.",
                    "Please enter the password to decrypt this backup.",
                )
                .to_string(),
            );
            cx.notify();
        });
        return;
    }

    store.update(cx, |s, cx| {
        s.backup_busy = true;
        s.backup_error = None;
        s.backup_result = None;
        s.backup_restore_report = None;
        cx.notify();
    });

    cx.spawn(async move |cx: &mut AsyncApp| {
        let uid_bg = owner_uid.clone();
        let res = spawn_bg(async move {
            api::restore_backup_async(uid_bg, password, src_path).await
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        let restored_ok = store.update(cx, |s, cx| {
            if !s.logged_in || s.session_gen != sess_gen || s.my_uid != owner_uid {
                return false;
            }
            s.backup_busy = false;
            let l = s.lang();
            match res {
                Ok(report) => {
                    let msg = if l.is_en() {
                        format!(
                            "Restore merged {} conversations, {} messages, {} drafts, {} todos, {} media files.",
                            report.conversations_merged,
                            report.messages_inserted,
                            report.drafts_merged,
                            report.todos_merged,
                            report.media_files_restored,
                        )
                    } else {
                        format!(
                            "Đã hợp nhất {} hội thoại, {} tin nhắn, {} bản nháp, {} việc cần làm, {} tệp media.",
                            report.conversations_merged,
                            report.messages_inserted,
                            report.drafts_merged,
                            report.todos_merged,
                            report.media_files_restored,
                        )
                    };
                    s.backup_error = None;
                    s.backup_result = Some(msg);
                    s.backup_restore_report = Some(report);
                    s.show_toast(
                        t(l, "Khôi phục và hợp nhất dữ liệu thành công", "Backup restored and merged"),
                        false,
                        cx,
                    );
                    true
                }
                Err(err) => {
                    s.backup_error = Some(err.clone());
                    s.backup_result = None;
                    s.backup_restore_report = None;
                    let toast = if l.is_en() {
                        format!("Restore failed: {err}")
                    } else {
                        format!("Khôi phục thất bại: {err}")
                    };
                    s.show_toast(toast, true, cx);
                    false
                }
            }
        });

        if restored_ok {
            let still_same = store.read_with(cx, |s, _| {
                s.logged_in && s.session_gen == sess_gen && s.my_uid == owner_uid
            });
            if still_same {
                cx.update(|cx| {
                    outbox_actions::hydrate_drafts_and_outbox_on_login(store.clone(), cx);
                    crate::app::work_actions::hydrate_work_os_on_login(store.clone(), cx);
                });
                chat_actions::load_threads_async(store.clone(), cx).await;
            }
        }
    })
    .detach();
}
