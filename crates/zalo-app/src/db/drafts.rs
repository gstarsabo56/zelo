//! Kho lưu nháp tin nhắn theo từng hội thoại (`thread_drafts`) trong SQLCipher.
//!
//! Lưu bền văn bản soạn dở, danh sách đính kèm chờ gửi, định dạng Rich Text (`Aa`),
//! kiểu chữ Zalo và tin nhắn đang trả lời (`reply_to`) qua mỗi lần khởi động lại ứng dụng.

use super::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedDraft {
    pub thread_id: String,
    pub text: String,
    pub attachments_json: String,
    pub fmt_json: String,
    pub rich_styles_json: Option<String>,
    pub reply_to_json: Option<String>,
    pub updated_at: i64,
}

impl Db {
    /// Nạp toàn bộ bản nháp hiện có của tài khoản đang mở (mới nhất trước).
    pub fn load_all_drafts(&self) -> Result<Vec<PersistedDraft>, String> {
        self.with_bg_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, text, attachments_json, fmt_json, rich_styles_json, reply_to_json, updated_at
                     FROM thread_drafts
                     ORDER BY updated_at DESC, thread_id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(PersistedDraft {
                        thread_id: r.get(0)?,
                        text: r.get(1)?,
                        attachments_json: r.get(2)?,
                        fmt_json: r.get(3)?,
                        rich_styles_json: r.get(4)?,
                        reply_to_json: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
            Ok(out)
        })?
    }

    /// Ghi mới hoặc cập nhật bản nháp của một hội thoại.
    pub fn upsert_draft(&self, draft: &PersistedDraft) -> Result<(), String> {
        let tid = draft.thread_id.trim();
        if tid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO thread_drafts (
                thread_id, text, attachments_json, fmt_json, rich_styles_json, reply_to_json, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(thread_id) DO UPDATE SET
                text = excluded.text,
                attachments_json = excluded.attachments_json,
                fmt_json = excluded.fmt_json,
                rich_styles_json = excluded.rich_styles_json,
                reply_to_json = excluded.reply_to_json,
                updated_at = excluded.updated_at",
            params![
                tid,
                &draft.text,
                &draft.attachments_json,
                &draft.fmt_json,
                &draft.rich_styles_json,
                &draft.reply_to_json,
                draft.updated_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Xoá bản nháp của một hội thoại.
    pub fn delete_draft(&self, thread_id: &str) -> Result<(), String> {
        let tid = thread_id.trim();
        if tid.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute("DELETE FROM thread_drafts WHERE thread_id = ?1", [tid])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Xoá sạch toàn bộ bản nháp trong DB hiện hành.
    pub fn clear_all_drafts(&self) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM thread_drafts", [])
            .map_err(|e| e.to_string())?;
        Ok(())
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
                "zalo-drafts-test-{tag}-{}-{n}",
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

    fn sample_draft(tid: &str, text: &str, updated_at: i64) -> PersistedDraft {
        PersistedDraft {
            thread_id: tid.to_string(),
            text: text.to_string(),
            attachments_json: "[]".to_string(),
            fmt_json: "{}".to_string(),
            rich_styles_json: None,
            reply_to_json: None,
            updated_at,
        }
    }

    #[test]
    fn drafts_upsert_update_load_delete_and_clear() {
        let dir = TempDir::new("crud");
        let db = Db::open(&dir.0).expect("open db");

        assert!(db.load_all_drafts().expect("load empty").is_empty());

        let mut d1 = sample_draft("t1", "ban nhap dau tien", 1_000);
        d1.rich_styles_json = Some(r#"[{"start":0,"len":3,"st":"b"}]"#.to_string());
        d1.reply_to_json = Some(r#"{"id":"m1","text":"xin chao"}"#.to_string());
        let d2 = sample_draft("t2", "hoi thoai thu hai", 2_000);

        db.upsert_draft(&d1).expect("upsert d1");
        db.upsert_draft(&d2).expect("upsert d2");

        let loaded = db.load_all_drafts().expect("load all");
        assert_eq!(loaded.len(), 2);
        // Sắp xếp theo updated_at giảm dần.
        assert_eq!(loaded[0], d2);
        assert_eq!(loaded[1], d1);

        // Cập nhật đè t1 với nội dung và mốc thời gian mới hơn.
        let mut d1_updated = sample_draft("t1", "ban nhap da sua", 3_000);
        d1_updated.attachments_json = r#"[{"path":"/tmp/a.png","is_image":true}]"#.to_string();
        db.upsert_draft(&d1_updated).expect("update d1");

        let loaded = db.load_all_drafts().expect("load after update");
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0], d1_updated);
        assert_eq!(loaded[1], d2);

        // Xoá riêng t2.
        db.delete_draft("t2").expect("delete t2");
        let loaded = db.load_all_drafts().expect("load after delete");
        assert_eq!(loaded, vec![d1_updated]);

        // Dọn sạch toàn bộ.
        db.clear_all_drafts().expect("clear all");
        assert!(db.load_all_drafts().expect("load after clear").is_empty());
    }

    #[test]
    fn drafts_empty_thread_id_is_noop() {
        let dir = TempDir::new("empty-tid");
        let db = Db::open(&dir.0).expect("open db");

        let blank = sample_draft("   ", "ignored", 500);
        db.upsert_draft(&blank).expect("upsert blank");
        assert!(db.load_all_drafts().expect("load").is_empty());

        db.delete_draft("").expect("delete blank");
    }
}
