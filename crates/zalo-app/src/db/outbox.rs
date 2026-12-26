//! Hàng đợi gửi tin bền vững (`outbox`) trong SQLCipher cho văn bản, tệp/ảnh và sticker.
//!
//! Mọi tin đang gửi (`pending`) bị ngắt do thoát app hoặc sự cố sẽ được chuyển sang `failed`
//! với `auto_retry_until_ms = 0` khi khởi động lại (`mark_in_flight_failed_on_boot`) để không
//! bao giờ tự động gửi ngoài ý muốn ở phiên sau.

use super::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxRecord {
    pub local_id: String,
    pub client_id: i64,
    pub thread_id: String,
    pub kind: String,
    pub payload_json: String,
    pub status: String,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub auto_retry_until_ms: i64,
}

fn map_outbox_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRecord> {
    Ok(OutboxRecord {
        local_id: r.get(0)?,
        client_id: r.get(1)?,
        thread_id: r.get(2)?,
        kind: r.get(3)?,
        payload_json: r.get(4)?,
        status: r.get(5)?,
        last_error: r.get(6)?,
        created_at_ms: r.get(7)?,
        auto_retry_until_ms: r.get(8)?,
    })
}

impl Db {
    /// Nạp toàn bộ bản ghi `outbox` hiện có của tài khoản (cũ trước, mới sau).
    pub fn load_all_outbox(&self) -> Result<Vec<OutboxRecord>, String> {
        self.with_bg_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT local_id, client_id, thread_id, kind, payload_json, status, last_error, created_at_ms, auto_retry_until_ms
                     FROM outbox
                     ORDER BY created_at_ms ASC, client_id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], map_outbox_row)
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            Ok(out)
        })?
    }

    /// Nạp danh sách bản ghi `outbox` của một hội thoại cụ thể.
    pub fn load_outbox_for_thread(&self, thread_id: &str) -> Result<Vec<OutboxRecord>, String> {
        let tid = thread_id.trim();
        if tid.is_empty() {
            return Ok(Vec::new());
        }
        self.with_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT local_id, client_id, thread_id, kind, payload_json, status, last_error, created_at_ms, auto_retry_until_ms
                     FROM outbox
                     WHERE thread_id = ?1
                     ORDER BY created_at_ms ASC, client_id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([tid], map_outbox_row)
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            Ok(out)
        })?
    }

    /// Ghi mới hoặc cập nhật một mục `outbox`.
    pub fn upsert_outbox_item(&self, item: &OutboxRecord) -> Result<(), String> {
        let lid = item.local_id.trim();
        let tid = item.thread_id.trim();
        if lid.is_empty() || tid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO outbox (
                local_id, client_id, thread_id, kind, payload_json, status, last_error, created_at_ms, auto_retry_until_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(local_id) DO UPDATE SET
                client_id = excluded.client_id,
                thread_id = excluded.thread_id,
                kind = excluded.kind,
                payload_json = excluded.payload_json,
                status = excluded.status,
                last_error = excluded.last_error,
                created_at_ms = excluded.created_at_ms,
                auto_retry_until_ms = excluded.auto_retry_until_ms",
            params![
                lid,
                item.client_id,
                tid,
                &item.kind,
                &item.payload_json,
                &item.status,
                &item.last_error,
                item.created_at_ms,
                item.auto_retry_until_ms,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Đánh dấu một mục `outbox` gửi thất bại kèm thông điệp lỗi.
    pub fn mark_outbox_failed(&self, local_id: &str, err: &str) -> Result<(), String> {
        let lid = local_id.trim();
        if lid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "UPDATE outbox SET status = 'failed', last_error = ?2 WHERE local_id = ?1",
            params![lid, err],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Đánh dấu một mục `outbox` trở lại trạng thái đang gửi (`pending`) và xoá lỗi cũ.
    pub fn mark_outbox_pending(&self, local_id: &str) -> Result<(), String> {
        let lid = local_id.trim();
        if lid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "UPDATE outbox SET status = 'pending', last_error = NULL WHERE local_id = ?1",
            [lid],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Xoá một mục `outbox` (khi đã gửi thành công hoặc người dùng huỷ bỏ).
    pub fn delete_outbox_item(&self, local_id: &str) -> Result<(), String> {
        let lid = local_id.trim();
        if lid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute("DELETE FROM outbox WHERE local_id = ?1", [lid])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Chuyển mọi dòng `"pending"` còn sót từ phiên trước (crash/thoát đột ngột) sang `"failed"`
    /// với `auto_retry_until_ms = 0` để phiên mới KHÔNG BAO GIỜ tự gửi lại tin cũ.
    pub fn mark_in_flight_failed_on_boot(&self, err_msg: &str) -> Result<usize, String> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE outbox
                 SET status = 'failed',
                     last_error = ?1,
                     auto_retry_until_ms = 0
                 WHERE status = 'pending'",
                [err_msg],
            )
            .map_err(|e| e.to_string())?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "zalo-outbox-test-{tag}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample_record(
        local_id: &str,
        client_id: i64,
        thread_id: &str,
        status: &str,
        created_at_ms: i64,
        auto_retry_until_ms: i64,
    ) -> OutboxRecord {
        OutboxRecord {
            local_id: local_id.to_string(),
            client_id,
            thread_id: thread_id.to_string(),
            kind: "text".to_string(),
            payload_json: r#"{"Text":{"text":"hello","quote":null,"mentions":null,"styles":null}}"#
                .to_string(),
            status: status.to_string(),
            last_error: None,
            created_at_ms,
            auto_retry_until_ms,
        }
    }

    #[test]
    fn outbox_crud_and_thread_filtering() {
        let dir = TempDir::new("crud");
        let db = Db::open(&dir.0).expect("open db");

        let r1 = sample_record("pending-1", 1, "t1", "pending", 1_000, 181_000);
        let r2 = sample_record("outbox-2", 2, "t2", "pending", 1_500, 181_500);
        let r3 = sample_record("pending-3", 3, "t1", "pending", 2_000, 182_000);

        db.upsert_outbox_item(&r1).expect("upsert r1");
        db.upsert_outbox_item(&r2).expect("upsert r2");
        db.upsert_outbox_item(&r3).expect("upsert r3");

        let all = db.load_all_outbox().expect("load all");
        assert_eq!(all, vec![r1.clone(), r2.clone(), r3.clone()]);

        let t1_only = db.load_outbox_for_thread("t1").expect("load t1");
        assert_eq!(t1_only, vec![r1.clone(), r3.clone()]);

        db.mark_outbox_failed("pending-1", "network timeout")
            .expect("mark failed");
        let t1_after_fail = db.load_outbox_for_thread("t1").expect("load t1 after fail");
        assert_eq!(t1_after_fail[0].status, "failed");
        assert_eq!(
            t1_after_fail[0].last_error.as_deref(),
            Some("network timeout")
        );

        db.mark_outbox_pending("pending-1").expect("mark pending");
        let t1_after_retry = db.load_outbox_for_thread("t1").expect("load t1 after retry");
        assert_eq!(t1_after_retry[0].status, "pending");
        assert_eq!(t1_after_retry[0].last_error, None);

        db.delete_outbox_item("pending-1").expect("delete r1");
        let t1_after_del = db.load_outbox_for_thread("t1").expect("load t1 after del");
        assert_eq!(t1_after_del, vec![r3]);
    }

    #[test]
    fn outbox_mark_in_flight_failed_on_boot_converts_only_pending() {
        let dir = TempDir::new("boot");
        let db = Db::open(&dir.0).expect("open db");

        let in_flight_1 = sample_record("pending-10", 10, "t1", "pending", 1_000, 181_000);
        let in_flight_2 = sample_record("outbox-11", 11, "t2", "pending", 2_000, 182_000);
        let mut already_failed = sample_record("pending-12", 12, "t1", "failed", 3_000, 183_000);
        already_failed.last_error = Some("existing error".to_string());

        db.upsert_outbox_item(&in_flight_1).expect("upsert 1");
        db.upsert_outbox_item(&in_flight_2).expect("upsert 2");
        db.upsert_outbox_item(&already_failed).expect("upsert 3");

        let converted = db
            .mark_in_flight_failed_on_boot("Interrupted by app restart")
            .expect("mark on boot");
        assert_eq!(converted, 2);

        let all = db.load_all_outbox().expect("load all");
        assert_eq!(all.len(), 3);

        assert_eq!(all[0].local_id, "pending-10");
        assert_eq!(all[0].status, "failed");
        assert_eq!(all[0].auto_retry_until_ms, 0);
        assert_eq!(
            all[0].last_error.as_deref(),
            Some("Interrupted by app restart")
        );

        assert_eq!(all[1].local_id, "outbox-11");
        assert_eq!(all[1].status, "failed");
        assert_eq!(all[1].auto_retry_until_ms, 0);
        assert_eq!(
            all[1].last_error.as_deref(),
            Some("Interrupted by app restart")
        );

        // Bản ghi đã failed trước đó giữ nguyên thông tin cũ.
        assert_eq!(all[2].local_id, "pending-12");
        assert_eq!(all[2].status, "failed");
        assert_eq!(all[2].last_error.as_deref(), Some("existing error"));
        assert_eq!(all[2].auto_retry_until_ms, 183_000);
    }
}
