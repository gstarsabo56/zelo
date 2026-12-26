//! Quản lý đa hồ sơ tài khoản (Multi-Profile Sandbox — tối đa 3 hồ sơ độc lập).
//!
//! Thiết kế an toàn & tương thích ngược 100%:
//! - Hồ sơ `"default"` dùng nguyên thư mục dữ liệu gốc (`me.zalo.lite.unofficial`),
//!   khoá OS Keyring gốc (`master_key_v1` / `session`), và tên socket/mutex gốc.
//! - Hồ sơ bổ sung (`profile-2`, `profile-3`...) cách ly hoàn toàn trong
//!   `<base_data_dir>/profiles/<id>/` và dùng tên user Keyring `master_key_v1:<id>`.
//! - Giới hạn cứng `MAX_PROFILES = 3` (Cá nhân / Công việc). Không proxy riêng từng hồ sơ,
//!   không giả mạo fingerprint thiết bị, không hỗ trợ gửi hàng loạt xuyên tài khoản.
//! - Điều phối micro/camera liên tiến trình qua `media_device.lock` ở thư mục gốc.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

/// Mã hồ sơ mặc định (100% tương thích ngược với dữ liệu sẵn có).
pub const DEFAULT_PROFILE_ID: &str = "default";
/// Giới hạn tối đa số hồ sơ được phép tạo (Cá nhân / Công việc).
pub const MAX_PROFILES: usize = 3;

const PROFILES_FILE: &str = "profiles.json";
const MEDIA_LOCK_FILE: &str = "media_device.lock";
/// Thời gian tối đa giữ khoá thiết bị âm thanh/hình ảnh trước khi coi là mồ côi (6 giờ).
const MEDIA_LOCK_TTL_MS: i64 = 6 * 60 * 60 * 1000;
const MAX_LABEL_CHARS: usize = 40;

static ACTIVE_PROFILE_ID: OnceLock<String> = OnceLock::new();
static ACTIVE_PROFILE_LABEL: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn active_label_lock() -> &'static RwLock<Option<String>> {
    ACTIVE_PROFILE_LABEL.get_or_init(|| RwLock::new(None))
}

fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Chuẩn hoá và kiểm tra hợp lệ mã hồ sơ:
/// - Chỉ chấp nhận `[a-z0-9_-]`, tự chuyển chữ thường, độ dài `1..=32`.
/// - Từ chối mọi ký tự `.`, `..`, dấu phân cách đường dẫn (`/`, `\`), khoảng trắng bên trong.
pub fn sanitize_profile_id(raw: &str) -> Option<String> {
    let clean = raw.trim().to_ascii_lowercase();
    if !(1..=32).contains(&clean.len()) {
        return None;
    }
    if !clean
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(clean)
}

/// Khởi tạo mã hồ sơ đang hoạt động cho tiến trình hiện tại (chỉ gọi MỘT LẦN lúc khởi động).
pub fn init_active_profile(raw: Option<&str>) -> String {
    let chosen = raw
        .and_then(sanitize_profile_id)
        .unwrap_or_else(|| DEFAULT_PROFILE_ID.to_string());
    let _ = ACTIVE_PROFILE_ID.set(chosen);
    active_profile_id().to_string()
}

/// Mã hồ sơ hiện hành của tiến trình (`"default"` nếu chưa khởi tạo hoặc chạy mặc định).
pub fn active_profile_id() -> &'static str {
    ACTIVE_PROFILE_ID
        .get()
        .map(String::as_str)
        .unwrap_or(DEFAULT_PROFILE_ID)
}

/// `true` khi tiến trình đang chạy bằng hồ sơ mặc định.
pub fn is_default_profile() -> bool {
    active_profile_id() == DEFAULT_PROFILE_ID
}

/// Cập nhật nhãn hiển thị cache trong RAM cho hồ sơ hiện hành (tránh đọc đĩa trên luồng UI).
pub fn set_active_profile_label(label: impl Into<String>) {
    let trimmed = label.into().trim().to_string();
    if let Ok(mut g) = active_label_lock().write() {
        *g = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }
}

/// Đồng bộ nhãn hồ sơ hiện hành từ danh sách `ProfileMeta` đã tải.
pub fn sync_active_profile_label_from(profiles: &[ProfileMeta]) {
    let active = active_profile_id();
    if let Some(found) = profiles.iter().find(|p| p.id == active) {
        set_active_profile_label(found.label.clone());
    }
}

/// Đọc `profiles.json` một lần (nên gọi lúc khởi động trước khi vào event loop UI hoặc trên thread nền)
/// để nạp sẵn nhãn của hồ sơ hiện hành vào cache RAM.
pub fn refresh_active_profile_label_from_disk() {
    let profiles = list_profiles();
    sync_active_profile_label_from(&profiles);
}

/// Nhãn hiển thị của hồ sơ hiện hành (không chạm đĩa — an toàn gọi từ luồng UI/tray).
pub fn active_profile_label() -> String {
    if let Ok(g) = active_label_lock().read() {
        if let Some(lbl) = g.as_deref().filter(|s| !s.trim().is_empty()) {
            return lbl.to_string();
        }
    }
    let id = active_profile_id();
    if id == DEFAULT_PROFILE_ID {
        "Mặc định".to_string()
    } else {
        id.to_string()
    }
}

/// Thư mục dữ liệu gốc của hệ điều hành (`me.zalo.lite.unofficial`), chưa áp dụng nhánh `profiles/<id>`.
pub fn base_data_dir() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Ok(p.join("me.zalo.lite.unofficial"));
        }
        if let Some(h) = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Ok(h
                .join("AppData")
                .join("Roaming")
                .join("me.zalo.lite.unofficial"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(h) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Ok(h
                .join("Library")
                .join("Application Support")
                .join("me.zalo.lite.unofficial"));
        }
    }
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    crate::core::data_dir_from(xdg, home)
}

/// Thư mục dữ liệu riêng cho hồ sơ `profile_id`:
/// - `"default"` -> `base` (tương thích ngược 100%).
/// - Hồ sơ khác -> `base/profiles/<clean_id>`.
pub fn profile_data_dir(base: &Path, profile_id: &str) -> PathBuf {
    let Some(clean) = sanitize_profile_id(profile_id) else {
        return base.to_path_buf();
    };
    if clean == DEFAULT_PROFILE_ID {
        base.to_path_buf()
    } else {
        base.join("profiles").join(clean)
    }
}

/// Tên user trong OS Keyring theo hồ sơ:
/// - `"default"` -> `base_user` giữ nguyên (tương thích ngược 100%).
/// - Hồ sơ khác -> `<base_user>:<clean_id>`.
pub fn keyring_user_for_profile(base_user: &str, profile_id: &str) -> String {
    let Some(clean) = sanitize_profile_id(profile_id) else {
        return base_user.to_string();
    };
    if clean == DEFAULT_PROFILE_ID {
        base_user.to_string()
    } else {
        format!("{base_user}:{clean}")
    }
}

// ---------------------------------------------------------------------------
// Sổ đăng ký hồ sơ (`profiles.json`)
// ---------------------------------------------------------------------------

/// Thông tin mô tả một hồ sơ tài khoản đã đăng ký.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub last_uid: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub last_avatar: Option<String>,
    #[serde(default)]
    pub created_at_ms: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProfileRegistryFile {
    #[serde(default = "default_registry_version")]
    version: u32,
    #[serde(default)]
    profiles: Vec<ProfileMeta>,
}

fn default_registry_version() -> u32 {
    1
}

fn default_profile_meta() -> ProfileMeta {
    ProfileMeta {
        id: DEFAULT_PROFILE_ID.to_string(),
        label: "Mặc định".to_string(),
        last_uid: None,
        last_name: None,
        last_avatar: None,
        created_at_ms: 0,
    }
}

fn sanitize_label(raw: &str) -> String {
    let collapsed: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect();
    collapsed.trim().to_string()
}

fn normalize_profiles(raw_list: Vec<ProfileMeta>) -> Vec<ProfileMeta> {
    let mut default_entry: Option<ProfileMeta> = None;
    let mut others: Vec<ProfileMeta> = Vec::new();

    for mut item in raw_list {
        let Some(clean_id) = sanitize_profile_id(&item.id) else {
            continue;
        };
        item.id = clean_id;
        let lbl = sanitize_label(&item.label);
        item.label = if lbl.is_empty() {
            if item.id == DEFAULT_PROFILE_ID {
                "Mặc định".to_string()
            } else {
                item.id.clone()
            }
        } else {
            lbl
        };

        if item.id == DEFAULT_PROFILE_ID {
            if default_entry.is_none() {
                default_entry = Some(item);
            }
        } else if !others.iter().any(|p| p.id == item.id) {
            others.push(item);
        }
    }

    let mut out = Vec::with_capacity(MAX_PROFILES);
    out.push(default_entry.unwrap_or_else(default_profile_meta));
    for p in others.into_iter().take(MAX_PROFILES.saturating_sub(1)) {
        out.push(p);
    }
    out
}

fn atomic_write_json(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("tạo thư mục {}: {e}", parent.display()))?;
        crate::vault::set_dir_mode_0700(parent);
    }
    let tmp = path.with_extension(format!(
        "json.tmp.{}.{}",
        std::process::id(),
        unix_now_ms()
    ));
    let mut opts = fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp)
        .map_err(|e| format!("mở tệp tạm {}: {e}", tmp.display()))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("ghi {}: {e}", tmp.display()))?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("đổi tên {}: {e}", path.display())
    })?;
    crate::vault::set_file_mode_0600(path);
    Ok(())
}

fn save_profiles_in(base: &Path, profiles: &[ProfileMeta]) -> Result<(), String> {
    let payload = ProfileRegistryFile {
        version: 1,
        profiles: profiles.to_vec(),
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
    atomic_write_json(&base.join(PROFILES_FILE), &bytes)
}

/// Tải danh sách hồ sơ từ `<base>/profiles.json`. Luôn bảo đảm `"default"` ở vị trí 0.
pub fn load_profiles_in(base: &Path) -> Vec<ProfileMeta> {
    let path = base.join(PROFILES_FILE);
    let raw = match fs::read(&path) {
        Ok(b) => b,
        Err(_) => return vec![default_profile_meta()],
    };
    if let Ok(parsed) = serde_json::from_slice::<ProfileRegistryFile>(&raw) {
        return normalize_profiles(parsed.profiles);
    }
    if let Ok(arr) = serde_json::from_slice::<Vec<ProfileMeta>>(&raw) {
        return normalize_profiles(arr);
    }
    vec![default_profile_meta()]
}

/// Tạo một hồ sơ mới trong `<base>/profiles.json` (giới hạn cứng `MAX_PROFILES = 3`).
pub fn create_profile_in(base: &Path, label: &str) -> Result<ProfileMeta, String> {
    let mut profiles = load_profiles_in(base);
    if profiles.len() >= MAX_PROFILES {
        return Err(format!("Đã đạt giới hạn tối đa {MAX_PROFILES} hồ sơ"));
    }

    let mut chosen_num = 2usize;
    while profiles
        .iter()
        .any(|p| p.id == format!("profile-{chosen_num}"))
    {
        chosen_num += 1;
    }
    let id = format!("profile-{chosen_num}");
    let clean_label = sanitize_label(label);
    let final_label = if clean_label.is_empty() {
        format!("Tài khoản {chosen_num}")
    } else {
        clean_label
    };

    let dir = profile_data_dir(base, &id);
    fs::create_dir_all(&dir).map_err(|e| format!("tạo thư mục hồ sơ {}: {e}", dir.display()))?;
    crate::vault::set_dir_mode_0700(&dir);

    let meta = ProfileMeta {
        id,
        label: final_label,
        last_uid: None,
        last_name: None,
        last_avatar: None,
        created_at_ms: unix_now_ms(),
    };
    profiles.push(meta.clone());
    save_profiles_in(base, &profiles)?;
    Ok(meta)
}

/// Đổi nhãn hiển thị của hồ sơ `id`.
pub fn rename_profile_in(base: &Path, id: &str, new_label: &str) -> Result<ProfileMeta, String> {
    let clean_id =
        sanitize_profile_id(id).ok_or_else(|| "Mã hồ sơ không hợp lệ".to_string())?;
    let clean_label = sanitize_label(new_label);
    if clean_label.is_empty() {
        return Err("Tên hồ sơ không được để trống".to_string());
    }
    let mut profiles = load_profiles_in(base);
    let target = profiles
        .iter_mut()
        .find(|p| p.id == clean_id)
        .ok_or_else(|| format!("Không tìm thấy hồ sơ '{clean_id}'"))?;
    target.label = clean_label;
    let updated = target.clone();
    save_profiles_in(base, &profiles)?;
    Ok(updated)
}

/// Cập nhật thông tin tài khoản Zalo đăng nhập gần nhất (`uid`, `name`, `avatar`) cho hồ sơ `id`.
pub fn update_profile_account_in(
    base: &Path,
    id: &str,
    uid: &str,
    name: &str,
    avatar: Option<&str>,
) -> Result<(), String> {
    let clean_id =
        sanitize_profile_id(id).ok_or_else(|| "Mã hồ sơ không hợp lệ".to_string())?;
    let mut profiles = load_profiles_in(base);
    let idx = match profiles.iter().position(|p| p.id == clean_id) {
        Some(i) => i,
        None => {
            if profiles.len() >= MAX_PROFILES {
                return Ok(());
            }
            profiles.push(ProfileMeta {
                id: clean_id.clone(),
                label: clean_id,
                last_uid: None,
                last_name: None,
                last_avatar: None,
                created_at_ms: unix_now_ms(),
            });
            profiles.len() - 1
        }
    };

    let uid_trim = uid.trim();
    let name_trim = name.trim();
    let avatar_trim = avatar.map(str::trim).filter(|s| !s.is_empty());

    let entry = &mut profiles[idx];
    let mut changed = false;
    if !uid_trim.is_empty() && entry.last_uid.as_deref() != Some(uid_trim) {
        entry.last_uid = Some(uid_trim.to_string());
        changed = true;
    }
    if !name_trim.is_empty() && entry.last_name.as_deref() != Some(name_trim) {
        entry.last_name = Some(name_trim.to_string());
        changed = true;
    }
    if let Some(av) = avatar_trim {
        if entry.last_avatar.as_deref() != Some(av) {
            entry.last_avatar = Some(av.to_string());
            changed = true;
        }
    }
    if changed {
        save_profiles_in(base, &profiles)?;
    }
    Ok(())
}

/// Xoá một hồ sơ phụ khỏi `<base>/profiles.json` và xoá thư mục `<base>/profiles/<id>`.
/// Cấm tuyệt đối việc xoá hồ sơ `"default"`.
pub fn delete_profile_in(base: &Path, id: &str) -> Result<(), String> {
    let clean_id =
        sanitize_profile_id(id).ok_or_else(|| "Mã hồ sơ không hợp lệ".to_string())?;
    if clean_id == DEFAULT_PROFILE_ID {
        return Err("Không thể xoá hồ sơ mặc định".to_string());
    }
    let mut profiles = load_profiles_in(base);
    let before = profiles.len();
    profiles.retain(|p| p.id != clean_id);
    if profiles.len() == before {
        return Err(format!("Không tìm thấy hồ sơ '{clean_id}'"));
    }
    let dir = profile_data_dir(base, &clean_id);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|e| format!("không thể xoá thư mục {}: {e}", dir.display()))?;
    }
    save_profiles_in(base, &profiles)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Hàm tiện ích dùng `base_data_dir()`
// ---------------------------------------------------------------------------

pub fn list_profiles() -> Vec<ProfileMeta> {
    match base_data_dir() {
        Ok(base) => load_profiles_in(&base),
        Err(_) => vec![default_profile_meta()],
    }
}

pub fn create_profile(label: &str) -> Result<ProfileMeta, String> {
    let base = base_data_dir()?;
    create_profile_in(&base, label)
}

pub fn rename_profile(id: &str, new_label: &str) -> Result<ProfileMeta, String> {
    let base = base_data_dir()?;
    let updated = rename_profile_in(&base, id, new_label)?;
    if updated.id == active_profile_id() {
        set_active_profile_label(updated.label.clone());
    }
    Ok(updated)
}

pub fn update_active_profile_account(
    uid: &str,
    name: &str,
    avatar: Option<&str>,
) -> Result<(), String> {
    let base = base_data_dir()?;
    update_profile_account_in(&base, active_profile_id(), uid, name, avatar)
}

pub fn delete_profile(id: &str) -> Result<(), String> {
    let clean_id =
        sanitize_profile_id(id).ok_or_else(|| "Mã hồ sơ không hợp lệ".to_string())?;
    let base = base_data_dir()?;
    delete_profile_in(&base, &clean_id)?;
    crate::vault::clear_master_key_for_profile(&clean_id);
    crate::session::clear_session_keyring_for_profile(&clean_id);
    Ok(())
}

// ---------------------------------------------------------------------------
// Khoá điều phối micro/camera liên tiến trình (`media_device.lock`)
// ---------------------------------------------------------------------------

/// Thông tin tiến trình/hồ sơ đang nắm giữ thiết bị micro/camera cho cuộc gọi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaLockOwner {
    pub profile_id: String,
    pub profile_label: String,
    pub pid: u32,
    pub acquired_at_ms: i64,
}

fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    {
        // `kill(pid, 0)` không gửi tín hiệu, chỉ kiểm tra tiến trình có còn tồn tại hay không.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn read_media_lock(path: &Path) -> Option<MediaLockOwner> {
    let raw = fs::read(path).ok()?;
    serde_json::from_slice::<MediaLockOwner>(&raw).ok()
}

fn write_media_lock_atomic(path: &Path, owner: &MediaLockOwner) -> Result<(), String> {
    let bytes = serde_json::to_vec(owner).map_err(|e| e.to_string())?;
    atomic_write_json(path, &bytes)
}

/// Thử chiếm khoá micro/camera dùng chung giữa các tiến trình Zalux.
/// - Nếu khoá trống, thuộc chính tiến trình/hồ sơ này, quá hạn (> 6 giờ) hoặc PID chủ cũ đã chết:
///   giành khoá và trả về `Ok(())`.
/// - Nếu hồ sơ khác đang gọi thật sự: trả về `Err(owner)` để UI hiện thông báo rõ ràng.
pub fn try_acquire_media_lock_in(
    base: &Path,
    profile_id: &str,
    profile_label: &str,
) -> Result<(), MediaLockOwner> {
    let lock_path = base.join(MEDIA_LOCK_FILE);
    let _ = fs::create_dir_all(base);
    let now = unix_now_ms();
    let me = MediaLockOwner {
        profile_id: profile_id.to_string(),
        profile_label: if profile_label.trim().is_empty() {
            profile_id.to_string()
        } else {
            profile_label.trim().to_string()
        },
        pid: std::process::id(),
        acquired_at_ms: now,
    };

    // Thử tạo tệp độc quyền trước để tránh race condition khi 2 cửa sổ bấm gọi cùng lúc.
    let mut create_opts = fs::OpenOptions::new();
    create_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        create_opts.mode(0o600);
    }
    if let Ok(mut f) = create_opts.open(&lock_path) {
        if let Ok(bytes) = serde_json::to_vec(&me) {
            let _ = f.write_all(&bytes);
            let _ = f.sync_all();
        }
        return Ok(());
    }

    if let Some(existing) = read_media_lock(&lock_path) {
        let same_owner =
            existing.pid == std::process::id() || existing.profile_id == me.profile_id;
        let expired = now.saturating_sub(existing.acquired_at_ms) > MEDIA_LOCK_TTL_MS;
        let alive = pid_is_alive(existing.pid);
        if !same_owner && !expired && alive {
            return Err(existing);
        }
    }

    let _ = write_media_lock_atomic(&lock_path, &me);
    Ok(())
}

/// Nhả khoá micro/camera nếu đang thuộc hồ sơ hoặc PID hiện tại.
pub fn release_media_lock_in(base: &Path, profile_id: &str) {
    let lock_path = base.join(MEDIA_LOCK_FILE);
    if !lock_path.exists() {
        return;
    }
    let should_remove = match read_media_lock(&lock_path) {
        Some(existing) => {
            existing.profile_id == profile_id || existing.pid == std::process::id()
        }
        None => true,
    };
    if should_remove {
        let _ = fs::remove_file(&lock_path);
    }
}

pub fn try_acquire_media_lock() -> Result<(), MediaLockOwner> {
    let Ok(base) = base_data_dir() else {
        return Ok(());
    };
    try_acquire_media_lock_in(&base, active_profile_id(), &active_profile_label())
}

pub fn release_media_lock() {
    if let Ok(base) = base_data_dir() {
        release_media_lock_in(&base, active_profile_id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zalux-profile-test-{tag}-{}-{}",
            std::process::id(),
            unix_now_ms()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn sanitize_profile_id_validates_and_normalizes() {
        assert_eq!(sanitize_profile_id("default").as_deref(), Some("default"));
        assert_eq!(
            sanitize_profile_id("  Work_01-Main ").as_deref(),
            Some("work_01-main")
        );
        assert_eq!(sanitize_profile_id("a").as_deref(), Some("a"));
        assert_eq!(
            sanitize_profile_id(&"x".repeat(32)).as_deref(),
            Some("x".repeat(32).as_str())
        );

        // Từ chối rỗng, quá dài, traversal, dấu phân cách đường dẫn, ký tự lạ.
        assert_eq!(sanitize_profile_id(""), None);
        assert_eq!(sanitize_profile_id("   "), None);
        assert_eq!(sanitize_profile_id(&"x".repeat(33)), None);
        assert_eq!(sanitize_profile_id("."), None);
        assert_eq!(sanitize_profile_id(".."), None);
        assert_eq!(sanitize_profile_id("../etc"), None);
        assert_eq!(sanitize_profile_id("a/b"), None);
        assert_eq!(sanitize_profile_id(r"a\b"), None);
        assert_eq!(sanitize_profile_id("work profile"), None);
        assert_eq!(sanitize_profile_id("work.2"), None);
    }

    #[test]
    fn profile_data_dir_preserves_default_and_isolates_secondary() {
        let base = PathBuf::from("/tmp/zalux-base/me.zalo.lite.unofficial");
        assert_eq!(profile_data_dir(&base, DEFAULT_PROFILE_ID), base);
        assert_eq!(profile_data_dir(&base, "DEFAULT"), base);
        assert_eq!(
            profile_data_dir(&base, "profile-2"),
            base.join("profiles").join("profile-2")
        );
        assert_eq!(
            profile_data_dir(&base, "Work_3"),
            base.join("profiles").join("work_3")
        );
        // Đường dẫn độc hại fallback an toàn về base (không thoát khỏi thư mục dữ liệu).
        assert_eq!(profile_data_dir(&base, "../../etc"), base);
    }

    #[test]
    fn keyring_user_for_profile_keeps_default_and_namespaces_others() {
        assert_eq!(
            keyring_user_for_profile("master_key_v1", DEFAULT_PROFILE_ID),
            "master_key_v1"
        );
        assert_eq!(
            keyring_user_for_profile("session", DEFAULT_PROFILE_ID),
            "session"
        );
        assert_eq!(
            keyring_user_for_profile("master_key_v1", "profile-2"),
            "master_key_v1:profile-2"
        );
        assert_eq!(
            keyring_user_for_profile("session", "Work_3"),
            "session:work_3"
        );
    }

    #[test]
    fn profile_registry_crud_enforces_cap_and_protects_default() {
        let base = temp_base("registry");

        // Khi chưa có file, luôn có hồ sơ mặc định ở chỉ số 0.
        let initial = load_profiles_in(&base);
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].id, DEFAULT_PROFILE_ID);

        // Tạo hồ sơ thứ 2 và thứ 3.
        let p2 = create_profile_in(&base, "Công việc").expect("create p2");
        assert_eq!(p2.id, "profile-2");
        assert_eq!(p2.label, "Công việc");
        assert!(profile_data_dir(&base, &p2.id).is_dir());

        let p3 = create_profile_in(&base, "").expect("create p3 with default label");
        assert_eq!(p3.id, "profile-3");
        assert_eq!(p3.label, "Tài khoản 3");

        // Chặn tạo hồ sơ thứ 4 (cáp cứng MAX_PROFILES = 3).
        assert!(create_profile_in(&base, "Extra").is_err());

        // Đổi tên + cập nhật danh tính tài khoản.
        let renamed = rename_profile_in(&base, "profile-3", "Cá nhân phụ").expect("rename p3");
        assert_eq!(renamed.label, "Cá nhân phụ");

        update_profile_account_in(
            &base,
            "profile-2",
            "123456789",
            "Nguyễn Văn A",
            Some("https://example.invalid/av.jpg"),
        )
        .expect("update account");
        let loaded = load_profiles_in(&base);
        assert_eq!(loaded.len(), 3);
        let found2 = loaded.iter().find(|p| p.id == "profile-2").unwrap();
        assert_eq!(found2.last_uid.as_deref(), Some("123456789"));
        assert_eq!(found2.last_name.as_deref(), Some("Nguyễn Văn A"));
        assert_eq!(
            found2.last_avatar.as_deref(),
            Some("https://example.invalid/av.jpg")
        );

        // Cấm xoá mặc định.
        assert!(delete_profile_in(&base, DEFAULT_PROFILE_ID).is_err());

        // Xoá hồ sơ 2 phải xoá luôn thư mục con và giải phóng slot.
        let p2_dir = profile_data_dir(&base, "profile-2");
        assert!(p2_dir.exists());
        delete_profile_in(&base, "profile-2").expect("delete p2");
        assert!(!p2_dir.exists());
        assert_eq!(load_profiles_in(&base).len(), 2);

        // Sau khi xoá 1 slot, có thể tạo lại slot thứ 3.
        let p2_new = create_profile_in(&base, "Dự án").expect("recreate slot");
        assert_eq!(p2_new.id, "profile-2");
        assert_eq!(load_profiles_in(&base).len(), 3);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn media_device_lock_acquire_conflict_and_release_roundtrip() {
        let base = temp_base("media-lock");
        let lock_path = base.join(MEDIA_LOCK_FILE);

        // 1) Chiếm khoá thành công lần đầu và re-entrant cùng hồ sơ.
        try_acquire_media_lock_in(&base, "default", "Mặc định").expect("first acquire");
        assert!(lock_path.exists());
        try_acquire_media_lock_in(&base, "default", "Mặc định").expect("re-entrant acquire");

        // 2) Giả lập một tiến trình khác đang sống nắm giữ khoá (PID 1 trên Unix luôn tồn tại).
        #[cfg(unix)]
        {
            let other = MediaLockOwner {
                profile_id: "profile-2".to_string(),
                profile_label: "Công việc".to_string(),
                pid: 1,
                acquired_at_ms: unix_now_ms(),
            };
            write_media_lock_atomic(&lock_path, &other).expect("seed active other owner");
            let conflict = try_acquire_media_lock_in(&base, "default", "Mặc định")
                .expect_err("must detect conflict with alive other process");
            assert_eq!(conflict.profile_id, "profile-2");
            assert_eq!(conflict.profile_label, "Công việc");

            // release từ hồ sơ không sở hữu không được xoá nhầm khoá của tiến trình khác.
            release_media_lock_in(&base, "default");
            assert!(lock_path.exists());

            // 3) Khoá đã hết hạn TTL (> 6h) phải được thu hồi tự động.
            let stale = MediaLockOwner {
                profile_id: "profile-2".to_string(),
                profile_label: "Công việc".to_string(),
                pid: 1,
                acquired_at_ms: unix_now_ms() - MEDIA_LOCK_TTL_MS - 10_000,
            };
            write_media_lock_atomic(&lock_path, &stale).expect("seed expired owner");
            try_acquire_media_lock_in(&base, "default", "Mặc định")
                .expect("stale expired lock must be reclaimed");
        }

        // 4) Nhả khoá từ đúng hồ sơ sở hữu sẽ dọn sạch tệp lock.
        release_media_lock_in(&base, "default");
        assert!(!lock_path.exists());

        let _ = fs::remove_dir_all(&base);
    }
}
