//! Cơ chế chống mở trùng ứng dụng theo từng hồ sơ (per-profile single-instance guard)
//! và trình khởi chạy/chuyển đổi cửa sổ hồ sơ thuần Rust đa nền tảng:
//! - **Linux / macOS:** Unix domain socket cục bộ:
//!   - `"default"` -> `<runtime_or_base_data_dir>/zalux-r.sock` (tương thích ngược 100%).
//!   - Hồ sơ khác -> `<runtime_or_base_data_dir>/zalux-r-<id>.sock`.
//!   - Giao thức nhẹ: `PING\n` -> trả lời `PONG\n` (không kích hoạt cửa sổ);
//!     kết nối rỗng / `SHOW\n` / `ACTIVATE\n` -> nổi cửa sổ hồ sơ đó lên trước.
//! - **Windows:** Win32 Named Mutex + auto-reset Named Event theo từng hồ sơ:
//!   - `"default"` -> `Local\ZaluxSingleInstanceMutex_v1` / `Local\ZaluxShowMainEvent_v1`.
//!   - Hồ sơ khác -> `Local\ZaluxSingleInstanceMutex_v1_<id>` / `Local\ZaluxShowMainEvent_v1_<id>`.
//!
//! Có thể tắt khi test/debug nhiều bản song song bằng `ZALUX_ALLOW_MULTI_INSTANCE=1`.

use std::process::{Command, Stdio};

use tracing::{debug, info};
use zalo_app::profile::{DEFAULT_PROFILE_ID, active_profile_id, sanitize_profile_id};

/// Giữ tài nguyên khoá single-instance sống xuyên suốt vòng đời tiến trình chính.
pub struct InstanceGuard {
    #[cfg(unix)]
    socket_path: Option<std::path::PathBuf>,
    #[cfg(target_os = "windows")]
    _mutex_handle: usize,
    #[cfg(target_os = "windows")]
    _event_handle: usize,
}

#[cfg(unix)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(p) = self.socket_path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            if self._event_handle != 0 {
                let _ = CloseHandle(self._event_handle as _);
            }
            if self._mutex_handle != 0 {
                let _ = CloseHandle(self._mutex_handle as _);
            }
        }
    }
}

fn normalized_profile(profile_id: &str) -> String {
    sanitize_profile_id(profile_id).unwrap_or_else(|| DEFAULT_PROFILE_ID.to_string())
}

/// Tên tệp Unix socket theo mã hồ sơ (`zalux-r.sock` cho mặc định, `zalux-r-<id>.sock` cho hồ sơ phụ).
pub fn unix_socket_filename_for(profile_id: &str) -> String {
    let clean = normalized_profile(profile_id);
    if clean == DEFAULT_PROFILE_ID {
        "zalux-r.sock".to_string()
    } else {
        format!("zalux-r-{clean}.sock")
    }
}

/// Tên Win32 Named Mutex và Named Event theo mã hồ sơ (giữ nguyên tên cũ cho `"default"`).
#[allow(dead_code)]
pub fn windows_sync_names_for(profile_id: &str) -> (String, String) {
    let clean = normalized_profile(profile_id);
    if clean == DEFAULT_PROFILE_ID {
        (
            "Local\\ZaluxSingleInstanceMutex_v1".to_string(),
            "Local\\ZaluxShowMainEvent_v1".to_string(),
        )
    } else {
        (
            format!("Local\\ZaluxSingleInstanceMutex_v1_{clean}"),
            format!("Local\\ZaluxShowMainEvent_v1_{clean}"),
        )
    }
}

/// Thử chiếm quyền instance duy nhất cho hồ sơ hiện hành (`active_profile_id()`):
/// - `Some(guard)`: đây là instance chính của hồ sơ — giữ `guard` sống đến khi app thoát.
/// - `None`: đã có một instance Zalux của cùng hồ sơ đang chạy và đã được yêu cầu nổi cửa sổ lên;
///   caller nên thoát tiến trình hiện tại với mã 0.
pub fn acquire_or_activate() -> Option<InstanceGuard> {
    if std::env::var("ZALUX_ALLOW_MULTI_INSTANCE").ok().as_deref() == Some("1")
        || crate::selftest::is_headless_self_test()
    {
        return Some(InstanceGuard {
            #[cfg(unix)]
            socket_path: None,
            #[cfg(target_os = "windows")]
            _mutex_handle: 0,
            #[cfg(target_os = "windows")]
            _event_handle: 0,
        });
    }

    let profile_id = active_profile_id();
    #[cfg(unix)]
    {
        acquire_unix(profile_id)
    }
    #[cfg(target_os = "windows")]
    {
        acquire_windows(profile_id)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = profile_id;
        Some(InstanceGuard {})
    }
}

/// Kiểm tra xem một hồ sơ có đang chạy ở tiến trình hiện tại hoặc tiến trình khác không
/// (không làm nổi cửa sổ của hồ sơ đó).
pub fn is_profile_running(profile_id: &str) -> bool {
    let clean = normalized_profile(profile_id);
    if clean == active_profile_id() {
        return true;
    }

    #[cfg(unix)]
    {
        probe_unix_profile(&clean)
    }
    #[cfg(target_os = "windows")]
    {
        probe_windows_profile(&clean)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        false
    }
}

/// Gửi tín hiệu nổi cửa sổ nếu hồ sơ `profile_id` đang chạy. Trả về `true` nếu kích hoạt thành công.
pub fn activate_profile_if_running(profile_id: &str) -> bool {
    let clean = normalized_profile(profile_id);
    if clean == active_profile_id() {
        super::tray::request_show_main();
        return true;
    }

    #[cfg(unix)]
    {
        activate_unix_profile(&clean)
    }
    #[cfg(target_os = "windows")]
    {
        activate_windows_profile(&clean)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        false
    }
}

/// Kích hoạt cửa sổ hồ sơ nếu đang chạy, hoặc khởi chạy một tiến trình Zalux tách rời mới
/// với tham số `--profile <id>`.
/// - `Ok(true)`: đã kích hoạt cửa sổ của tiến trình đang chạy sẵn.
/// - `Ok(false)`: vừa khởi chạy tiến trình mới cho hồ sơ.
pub fn launch_or_activate_profile(profile_id: &str) -> Result<bool, String> {
    let clean =
        sanitize_profile_id(profile_id).ok_or_else(|| "Mã hồ sơ không hợp lệ".to_string())?;
    if activate_profile_if_running(&clean) {
        return Ok(true);
    }

    let exe = std::env::current_exe()
        .map_err(|e| format!("không xác định được tệp thực thi hiện tại: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg("--profile")
        .arg(&clean)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    cmd.spawn()
        .map_err(|e| format!("không thể khởi chạy hồ sơ '{clean}': {e}"))?;
    Ok(false)
}

#[cfg(unix)]
fn unix_socket_path_for(profile_id: &str) -> std::path::PathBuf {
    let fname = unix_socket_filename_for(profile_id);
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let p = std::path::PathBuf::from(dir);
        if p.is_dir() {
            return p.join(fname);
        }
    }
    let dir = zalo_app::profile::base_data_dir()
        .unwrap_or_else(|_| super::window_state::shell_data_dir());
    let _ = std::fs::create_dir_all(&dir);
    dir.join(fname)
}

#[cfg(unix)]
fn probe_unix_profile(profile_id: &str) -> bool {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let sock_path = unix_socket_path_for(profile_id);
    let Ok(mut stream) = UnixStream::connect(&sock_path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    if stream.write_all(b"PING\n").is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut buf = [0u8; 16];
    let n = stream.read(&mut buf).unwrap_or(0);
    let reply = std::str::from_utf8(&buf[..n]).unwrap_or("").trim();
    reply.eq_ignore_ascii_case("PONG")
}

#[cfg(unix)]
fn activate_unix_profile(profile_id: &str) -> bool {
    use std::io::Write as _;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let sock_path = unix_socket_path_for(profile_id);
    let Ok(mut stream) = UnixStream::connect(&sock_path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    if stream.write_all(b"ACTIVATE\n").is_err() {
        return false;
    }
    let _ = stream.flush();
    true
}

#[cfg(unix)]
fn acquire_unix(profile_id: &str) -> Option<InstanceGuard> {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    let sock_path = unix_socket_path_for(profile_id);

    // 1) Nếu đã có instance của cùng hồ sơ đang lắng nghe -> gửi lệnh ACTIVATE và thoát gọn.
    if activate_unix_profile(profile_id) {
        info!(
            "[single-instance] Đã gửi tín hiệu kích hoạt tới tiến trình Zalux đang chạy (profile={profile_id})"
        );
        return None;
    }

    // 2) Không kết nối được (socket cũ mồ côi sau crash) -> dọn và bind mới.
    if sock_path.exists() {
        let _ = std::fs::remove_file(&sock_path);
    }
    let listener = match UnixListener::bind(&sock_path) {
        Ok(l) => l,
        Err(e) => {
            debug!(
                "[single-instance] Không bind được socket {:?}: {e} — bỏ qua guard",
                sock_path
            );
            return Some(InstanceGuard { socket_path: None });
        }
    };
    let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));

    std::thread::Builder::new()
        .name(format!("zalux-single-instance-{profile_id}"))
        .spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
                let mut buf = [0u8; 32];
                let n = stream.read(&mut buf).unwrap_or(0);
                let cmd = std::str::from_utf8(&buf[..n]).unwrap_or("").trim();
                if cmd.eq_ignore_ascii_case("PING") {
                    let _ = stream.write_all(b"PONG\n");
                    let _ = stream.flush();
                } else if cmd.is_empty()
                    || cmd.eq_ignore_ascii_case("SHOW")
                    || cmd.eq_ignore_ascii_case("ACTIVATE")
                {
                    super::tray::request_show_main();
                }
            }
        })
        .ok();

    Some(InstanceGuard {
        socket_path: Some(sock_path),
    })
}

#[cfg(target_os = "windows")]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn probe_windows_profile(profile_id: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;

    const SYNCHRONIZE: u32 = 0x0010_0000;
    let (mutex_str, _) = windows_sync_names_for(profile_id);
    let mutex_name = to_wide(&mutex_str);
    let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, mutex_name.as_ptr()) };
    if !h.is_null() {
        unsafe {
            let _ = CloseHandle(h);
        }
        true
    } else {
        false
    }
}

#[cfg(target_os = "windows")]
fn activate_windows_profile(profile_id: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};

    let (_, event_str) = windows_sync_names_for(profile_id);
    let event_name = to_wide(&event_str);
    let ev = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr()) };
    if !ev.is_null() {
        unsafe {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
        true
    } else {
        false
    }
}

#[cfg(target_os = "windows")]
fn acquire_windows(profile_id: &str) -> Option<InstanceGuard> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, WaitForSingleObject,
    };

    let (mutex_str, event_str) = windows_sync_names_for(profile_id);
    let mutex_name = to_wide(&mutex_str);
    let event_name = to_wide(&event_str);

    let mutex = unsafe { CreateMutexW(ptr::null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() {
        debug!("[single-instance] CreateMutexW thất bại — bỏ qua guard");
        return Some(InstanceGuard {
            _mutex_handle: 0,
            _event_handle: 0,
        });
    }

    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        let _ = activate_windows_profile(profile_id);
        unsafe {
            let _ = CloseHandle(mutex);
        }
        info!(
            "[single-instance] Đã kích hoạt cửa sổ Zalux đang chạy sẵn (profile={profile_id})"
        );
        return None;
    }

    let event = unsafe { CreateEventW(ptr::null(), 0, 0, event_name.as_ptr()) };
    if !event.is_null() {
        let ev_raw = event as usize;
        let _ = std::thread::Builder::new()
            .name(format!("zalux-single-instance-{profile_id}"))
            .spawn(move || loop {
                let r = unsafe { WaitForSingleObject(ev_raw as _, INFINITE) };
                if r == WAIT_OBJECT_0 {
                    super::tray::request_show_main();
                } else {
                    break;
                }
            });
    }

    Some(InstanceGuard {
        _mutex_handle: mutex as usize,
        _event_handle: event as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_and_windows_names_preserve_default_and_namespace_secondary() {
        assert_eq!(unix_socket_filename_for("default"), "zalux-r.sock");
        assert_eq!(unix_socket_filename_for("profile-2"), "zalux-r-profile-2.sock");
        assert_eq!(unix_socket_filename_for("Work_3"), "zalux-r-work_3.sock");

        let (m_def, e_def) = windows_sync_names_for("default");
        assert_eq!(m_def, "Local\\ZaluxSingleInstanceMutex_v1");
        assert_eq!(e_def, "Local\\ZaluxShowMainEvent_v1");

        let (m2, e2) = windows_sync_names_for("profile-2");
        assert_eq!(m2, "Local\\ZaluxSingleInstanceMutex_v1_profile-2");
        assert_eq!(e2, "Local\\ZaluxShowMainEvent_v1_profile-2");
    }

    #[test]
    fn active_profile_always_reports_running() {
        assert!(is_profile_running(active_profile_id()));
    }
}
