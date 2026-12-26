//! Điều phối bất đồng bộ cho Đa hồ sơ tài khoản (Multi-Profile Sandbox — Milestone 6A).
//!
//! Toàn bộ I/O đĩa (`profiles.json`, xoá thư mục hồ sơ), OS Keyring, thăm dò tiến trình
//! và khởi chạy tiến trình con đều chạy nền qua `spawn_bg` + `tokio::task::spawn_blocking`,
//! tuyệt đối không chặn luồng UI GPUI.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity};
use zalo_app::profile::{self, MediaLockOwner, ProfileMeta};

use crate::app::{AppEvent, AppStore, spawn_bg};
use crate::i18n::{Lang, t};
use crate::system::{single_instance, tray};

fn load_profiles_snapshot_blocking() -> (Vec<ProfileMeta>, HashSet<String>) {
    let profiles = profile::list_profiles();
    profile::sync_active_profile_label_from(&profiles);
    let mut running = HashSet::new();
    for p in &profiles {
        if single_instance::is_profile_running(&p.id) {
            running.insert(p.id.clone());
        }
    }
    (profiles, running)
}

/// Nạp danh sách hồ sơ và trạng thái đang chạy từ đĩa/socket ở nền rồi cập nhật `AppStore`.
pub fn refresh_profiles_async(store: Entity<AppStore>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let Ok(Ok((profiles, running))) = spawn_bg(async {
            tokio::task::spawn_blocking(load_profiles_snapshot_blocking).await
        })
        .await
        else {
            return;
        };
        store.update(cx, |s, cx| {
            s.profiles = profiles;
            s.running_profile_ids = running;
            cx.notify();
        });
        tray::request_rebuild_menu();
    })
    .detach();
}

/// Đồng bộ thông tin tài khoản Zalo vừa đăng nhập/tải về (`uid`, `name`, `avatar`) vào `profiles.json`.
pub fn sync_active_profile_identity_async(
    store: Entity<AppStore>,
    uid: String,
    name: String,
    avatar: Option<String>,
    cx: &mut App,
) {
    if uid.trim().is_empty() && name.trim().is_empty() {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        let Ok(Ok(res)) = spawn_bg(async move {
            tokio::task::spawn_blocking(move || {
                let _ = profile::update_active_profile_account(&uid, &name, avatar.as_deref());
                load_profiles_snapshot_blocking()
            })
            .await
        })
        .await
        else {
            return;
        };
        let (profiles, running) = res;
        store.update(cx, |s, cx| {
            s.profiles = profiles;
            s.running_profile_ids = running;
            cx.notify();
        });
        tray::request_rebuild_menu();
    })
    .detach();
}

/// Tập trung vào cửa sổ hồ sơ nếu đang chạy, hoặc khởi chạy cửa sổ độc lập mới cho hồ sơ đó.
pub fn launch_or_focus_profile_async(
    store: Entity<AppStore>,
    profile_id: String,
    cx: &mut App,
) {
    if profile_id == profile::active_profile_id() {
        store.update(cx, |_, cx| {
            cx.emit(AppEvent::FocusMainWindow);
        });
        return;
    }

    let lang = store.read(cx).lang();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let pid = profile_id.clone();
        let res = spawn_bg(async move {
            tokio::task::spawn_blocking(move || single_instance::launch_or_activate_profile(&pid))
                .await
                .map_err(|e| e.to_string())
                .and_then(|inner| inner)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        match res {
            Ok(true) => {
                let st = store.clone();
                cx.update(|cx| refresh_profiles_async(st, cx));
            }
            Ok(false) => {
                store.update(cx, |s, cx| {
                    s.show_toast(
                        t(
                            lang,
                            "Đang mở cửa sổ hồ sơ tách biệt…",
                            "Opening isolated profile window…",
                        ),
                        false,
                        cx,
                    );
                });
                cx.background_executor()
                    .timer(Duration::from_millis(750))
                    .await;
                let st = store.clone();
                cx.update(|cx| refresh_profiles_async(st, cx));
            }
            Err(err) => {
                store.update(cx, |s, cx| {
                    s.show_toast(err, true, cx);
                });
            }
        }
    })
    .detach();
}

/// Tạo một hồ sơ mới (tôn trọng giới hạn cứng `MAX_PROFILES = 3`) và khởi chạy ngay cửa sổ đăng nhập QR.
pub fn create_and_launch_profile_async(
    store: Entity<AppStore>,
    label: Option<String>,
    cx: &mut App,
) {
    let lang = store.read(cx).lang();
    let label_raw = label.unwrap_or_default();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move {
            tokio::task::spawn_blocking(move || -> Result<(ProfileMeta, Vec<ProfileMeta>, HashSet<String>), String> {
                let created = profile::create_profile(&label_raw)?;
                single_instance::launch_or_activate_profile(&created.id)?;
                let (profiles, running) = load_profiles_snapshot_blocking();
                Ok((created, profiles, running))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|inner| inner)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        match res {
            Ok((created, profiles, running)) => {
                store.update(cx, |s, cx| {
                    s.profiles = profiles;
                    s.running_profile_ids = running;
                    let msg = if lang.is_en() {
                        format!("Opened new window for profile \"{}\"", created.label)
                    } else {
                        format!("Đã mở cửa sổ mới cho hồ sơ \"{}\"", created.label)
                    };
                    s.show_toast(msg, false, cx);
                });
                tray::request_rebuild_menu();
                cx.background_executor()
                    .timer(Duration::from_millis(850))
                    .await;
                let st = store.clone();
                cx.update(|cx| refresh_profiles_async(st, cx));
            }
            Err(err) => {
                let msg = if lang.is_en() && err.contains("giới hạn tối đa") {
                    format!(
                        "Reached maximum limit of {} profiles",
                        profile::MAX_PROFILES
                    )
                } else {
                    err
                };
                store.update(cx, |s, cx| {
                    s.show_toast(msg, true, cx);
                });
            }
        }
    })
    .detach();
}

/// Đổi tên hiển thị của một hồ sơ đã đăng ký.
pub fn rename_profile_async(
    store: Entity<AppStore>,
    profile_id: String,
    new_label: String,
    cx: &mut App,
) {
    let lang = store.read(cx).lang();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move {
            tokio::task::spawn_blocking(move || -> Result<(ProfileMeta, Vec<ProfileMeta>, HashSet<String>), String> {
                let updated = profile::rename_profile(&profile_id, &new_label)?;
                let (profiles, running) = load_profiles_snapshot_blocking();
                Ok((updated, profiles, running))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|inner| inner)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        match res {
            Ok((updated, profiles, running)) => {
                store.update(cx, |s, cx| {
                    s.profiles = profiles;
                    s.running_profile_ids = running;
                    let msg = if lang.is_en() {
                        format!("Renamed profile to \"{}\"", updated.label)
                    } else {
                        format!("Đã đổi tên hồ sơ thành \"{}\"", updated.label)
                    };
                    s.show_toast(msg, false, cx);
                });
                tray::request_rebuild_menu();
            }
            Err(err) => {
                store.update(cx, |s, cx| {
                    s.show_toast(err, true, cx);
                });
            }
        }
    })
    .detach();
}

/// Xoá một hồ sơ phụ (chỉ cho phép khi không phải `"default"` và không đang chạy),
/// dọn sạch thư mục dữ liệu và khoá Keyring của hồ sơ đó.
pub fn delete_profile_async(store: Entity<AppStore>, profile_id: String, cx: &mut App) {
    let lang = store.read(cx).lang();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = spawn_bg(async move {
            tokio::task::spawn_blocking(move || -> Result<(Vec<ProfileMeta>, HashSet<String>), String> {
                if profile_id == profile::DEFAULT_PROFILE_ID {
                    return Err(t(
                        lang,
                        "Không thể xoá hồ sơ mặc định",
                        "Cannot delete the default profile",
                    )
                    .to_string());
                }
                if single_instance::is_profile_running(&profile_id) {
                    return Err(t(
                        lang,
                        "Hồ sơ đang mở — hãy đóng cửa sổ đó trước khi xoá",
                        "Profile is currently running — close its window before deleting",
                    )
                    .to_string());
                }
                profile::delete_profile(&profile_id)?;
                Ok(load_profiles_snapshot_blocking())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|inner| inner)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|inner| inner);

        match res {
            Ok((profiles, running)) => {
                store.update(cx, |s, cx| {
                    s.profiles = profiles;
                    s.running_profile_ids = running;
                    s.show_toast(
                        t(lang, "Đã xoá hồ sơ và dữ liệu cục bộ", "Profile and local data deleted"),
                        false,
                        cx,
                    );
                });
                tray::request_rebuild_menu();
            }
            Err(err) => {
                store.update(cx, |s, cx| {
                    s.show_toast(err, true, cx);
                });
            }
        }
    })
    .detach();
}

/// Thử chiếm khoá thiết bị micro/camera dùng chung giữa các tiến trình Zalux trên thread nền.
pub async fn try_acquire_media_lock_bg() -> Result<(), MediaLockOwner> {
    match spawn_bg(async {
        tokio::task::spawn_blocking(profile::try_acquire_media_lock).await
    })
    .await
    {
        Ok(Ok(res)) => res,
        _ => Ok(()),
    }
}

/// Nhả khoá thiết bị micro/camera dùng chung trên thread nền (không chặn UI).
pub fn release_media_lock_bg() {
    spawn_bg(async {
        let _ = tokio::task::spawn_blocking(profile::release_media_lock).await;
    });
}

/// Thông báo lỗi song ngữ khi một hồ sơ Zalux khác đang sử dụng micro/camera.
pub fn media_lock_conflict_message(lang: Lang, owner: &MediaLockOwner) -> String {
    let label = if owner.profile_label.trim().is_empty() {
        owner.profile_id.as_str()
    } else {
        owner.profile_label.as_str()
    };
    if lang.is_en() {
        format!(
            "Microphone/camera is currently in use by profile \"{label}\". End that call first."
        )
    } else {
        format!(
            "Micro/camera đang được hồ sơ \"{label}\" sử dụng trong một cuộc gọi khác. Hãy kết thúc cuộc gọi đó trước."
        )
    }
}
