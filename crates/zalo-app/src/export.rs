//! Chat history export (`TXT`, `JSON`, `HTML`) from the local encrypted SQLite archive.
//!
//! All formatters are pure functions with zero external network URLs and zero emoji.
//! File persistence uses atomic sibling temp-file write + rename.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::db::Db;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Supported export formats for conversation history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Txt,
    Json,
    Html,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Json => "json",
            Self::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Txt => "TXT",
            Self::Json => "JSON",
            Self::Html => "HTML",
        }
    }
}

/// Normalized message record produced for history export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportMessage {
    pub msg_id: String,
    pub ts: i64,
    pub sender_uid: String,
    pub sender_name: String,
    pub is_self: bool,
    pub kind: String,
    pub text: String,
    pub recalled: bool,
}

#[derive(Serialize)]
struct ExportJsonEnvelope<'a> {
    schema_version: u32,
    thread_id: &'a str,
    thread_name: &'a str,
    message_count: usize,
    messages: &'a [ExportMessage],
}

/// Sanitize a thread title into a safe single-segment filename stem.
///
/// Strips path separators, Windows/POSIX reserved characters, and control characters,
/// collapses consecutive spaces, trims leading/trailing dots and spaces, and caps length.
pub fn sanitize_export_filename(name: &str) -> String {
    const MAX_CHARS: usize = 64;
    let mut cleaned = String::with_capacity(name.len().min(MAX_CHARS * 4));
    let mut prev_space = true;
    for ch in name.chars() {
        let forbidden = ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
            );
        if forbidden || ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }
        cleaned.push(ch);
        prev_space = false;
    }
    let trimmed = cleaned.trim().trim_matches('.');
    let capped: String = trimmed.chars().take(MAX_CHARS).collect();
    let final_stem = capped.trim().trim_matches('.');
    if final_stem.is_empty() {
        "chat-history".to_string()
    } else {
        final_stem.to_string()
    }
}

/// Escape HTML special characters (`&`, `<`, `>`, `"`, `'`).
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Format a Unix millisecond timestamp as `YYYY-MM-DD HH:MM:SS UTC` using Howard Hinnant's
/// exact civil-from-days algorithm (zero external crate dependency).
fn format_utc_timestamp(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "1970-01-01 00:00:00 UTC".to_string();
    }
    let total_secs = ts_ms.div_euclid(1000);
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn display_message_body(m: &ExportMessage) -> String {
    if m.recalled {
        return "[Message recalled]".to_string();
    }
    let trimmed = m.text.trim();
    if !trimmed.is_empty() {
        return m.text.clone();
    }
    if !m.kind.trim().is_empty() {
        format!("[{}]", m.kind.trim())
    } else {
        "[Empty message]".to_string()
    }
}

fn display_sender_name(m: &ExportMessage) -> &str {
    let name = m.sender_name.trim();
    if !name.is_empty() {
        name
    } else if m.is_self {
        "Me"
    } else if !m.sender_uid.trim().is_empty() {
        m.sender_uid.trim()
    } else {
        "Unknown"
    }
}

/// Render conversation history as clean plain UTF-8 text.
pub fn format_export_txt(thread_name: &str, messages: &[ExportMessage]) -> String {
    let title = if thread_name.trim().is_empty() {
        "Conversation"
    } else {
        thread_name.trim()
    };
    let mut out = String::with_capacity(256 + messages.len() * 96);
    let _ = writeln!(out, "Chat History: {title}");
    let _ = writeln!(out, "Messages: {}", messages.len());
    let _ = writeln!(out, "============================================================");
    for m in messages {
        let stamp = format_utc_timestamp(m.ts);
        let sender = display_sender_name(m);
        let body = display_message_body(m);
        let _ = writeln!(out, "[{stamp}] {sender}: {body}");
    }
    out
}

/// Render conversation history as pretty-printed structured JSON.
pub fn format_export_json(
    thread_id: &str,
    thread_name: &str,
    messages: &[ExportMessage],
) -> Result<String, String> {
    let envelope = ExportJsonEnvelope {
        schema_version: 1,
        thread_id,
        thread_name,
        message_count: messages.len(),
        messages,
    };
    serde_json::to_string_pretty(&envelope).map_err(|e| format!("serialize export json: {e}"))
}

/// Render conversation history as a self-contained UTF-8 HTML5 document.
///
/// Uses a readable system font stack, respects `prefers-color-scheme`, escapes all user
/// content, and contains zero external URLs and zero emoji.
pub fn format_export_html(thread_name: &str, messages: &[ExportMessage]) -> String {
    let title_raw = if thread_name.trim().is_empty() {
        "Conversation"
    } else {
        thread_name.trim()
    };
    let title_esc = escape_html(title_raw);
    let mut out = String::with_capacity(2048 + messages.len() * 240);
    let _ = write!(
        out,
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title_esc} - Chat History</title>
<style>
:root {{
  --bg: #f6f8fb;
  --surface: #ffffff;
  --surface-self: #e6f0ff;
  --border: #d8e0ec;
  --border-self: #b3cef8;
  --text: #151b26;
  --muted: #5a667a;
  --accent: #0068ff;
}}
@media (prefers-color-scheme: dark) {{
  :root {{
    --bg: #080c13;
    --surface: #111622;
    --surface-self: #173e73;
    --border: #243045;
    --border-self: #2f5b96;
    --text: #eef3fb;
    --muted: #8a97ad;
    --accent: #7cb9ff;
  }}
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  padding: 24px 16px 48px;
  background: var(--bg);
  color: var(--text);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, Helvetica, Arial, sans-serif;
  line-height: 1.5;
}}
main {{
  max-width: 820px;
  margin: 0 auto;
}}
header {{
  padding: 16px 20px;
  margin-bottom: 20px;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 12px;
}}
header h1 {{
  margin: 0 0 4px;
  font-size: 20px;
  font-weight: 600;
}}
header p {{
  margin: 0;
  font-size: 13px;
  color: var(--muted);
}}
.timeline {{
  display: flex;
  flex-direction: column;
  gap: 10px;
}}
.msg {{
  display: flex;
  flex-direction: column;
  max-width: 78%;
  padding: 10px 14px;
  border-radius: 12px;
  background: var(--surface);
  border: 1px solid var(--border);
  align-self: flex-start;
}}
.msg.self {{
  align-self: flex-end;
  background: var(--surface-self);
  border-color: var(--border-self);
}}
.msg.recalled .body {{
  font-style: italic;
  color: var(--muted);
}}
.meta {{
  display: flex;
  align-items: baseline;
  gap: 10px;
  margin-bottom: 4px;
  font-size: 12px;
}}
.sender {{
  font-weight: 600;
  color: var(--accent);
}}
.ts {{
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}}
.body {{
  font-size: 14px;
  white-space: pre-wrap;
  word-break: break-word;
}}
</style>
</head>
<body>
<main>
<header>
  <h1>{title_esc}</h1>
  <p>Exported messages: {count}</p>
</header>
<section class="timeline">
"#,
        title_esc = title_esc,
        count = messages.len()
    );

    for m in messages {
        let sender_esc = escape_html(display_sender_name(m));
        let stamp_esc = escape_html(&format_utc_timestamp(m.ts));
        let body_esc = escape_html(&display_message_body(m)).replace('\n', "<br>");
        let mut classes = String::from("msg");
        if m.is_self {
            classes.push_str(" self");
        }
        if m.recalled {
            classes.push_str(" recalled");
        }
        let _ = writeln!(
            out,
            "<article class=\"{classes}\"><div class=\"meta\"><span class=\"sender\">{sender_esc}</span><time class=\"ts\">{stamp_esc}</time></div><div class=\"body\">{body_esc}</div></article>"
        );
    }

    out.push_str("</section>\n</main>\n</body>\n</html>\n");
    out
}

fn sibling_tmp_path(dest: &Path) -> Result<PathBuf, String> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    Ok(parent.join(format!(".{stem}.{}.{seq}.tmp", std::process::id())))
}

/// Export all non-deleted messages of `thread_id` into `dest` using an atomic write.
/// Returns the number of exported messages.
pub fn export_thread_to_file(
    db: &Db,
    thread_id: &str,
    thread_name: &str,
    my_uid: &str,
    format: ExportFormat,
    dest: &Path,
) -> Result<usize, String> {
    let messages = db.load_messages_for_export(thread_id, my_uid)?;
    let payload = match format {
        ExportFormat::Txt => format_export_txt(thread_name, &messages),
        ExportFormat::Json => format_export_json(thread_id, thread_name, &messages)?,
        ExportFormat::Html => format_export_html(thread_name, &messages),
    };

    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("create export dir: {e}"))?;
    }

    let tmp_path = sibling_tmp_path(dest)?;
    let write_res = (|| -> Result<(), String> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("create temp export file: {e}"))?;
        f.write_all(payload.as_bytes())
            .map_err(|e| format!("write temp export file: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("sync temp export file: {e}"))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("commit export file: {err}"));
    }

    Ok(messages.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "zalux-export-test-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).expect("create temp dir");
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_messages() -> Vec<ExportMessage> {
        vec![
            ExportMessage {
                msg_id: "101".into(),
                ts: 1_700_000_000_000,
                sender_uid: "u_alice".into(),
                sender_name: "Alice".into(),
                is_self: false,
                kind: "chat.text".into(),
                text: "Hello <script>alert(\"x\")</script> & 'friends'".into(),
                recalled: false,
            },
            ExportMessage {
                msg_id: "102".into(),
                ts: 1_700_000_060_000,
                sender_uid: "u_me".into(),
                sender_name: "Me".into(),
                is_self: true,
                kind: "chat.undo".into(),
                text: "secret".into(),
                recalled: true,
            },
        ]
    }

    #[test]
    fn sanitize_export_filename_strips_unsafe_chars_and_caps_len() {
        assert_eq!(
            sanitize_export_filename("  Team / Alpha: Q4*Report?\n\t  "),
            "Team Alpha Q4 Report"
        );
        assert_eq!(sanitize_export_filename("///..."), "chat-history");
        let long = "a".repeat(120);
        assert_eq!(sanitize_export_filename(&long).chars().count(), 64);
    }

    #[test]
    fn escape_html_escapes_all_special_characters() {
        assert_eq!(
            escape_html("<script>&\"'"),
            "&lt;script&gt;&amp;&quot;&#39;"
        );
    }

    #[test]
    fn format_export_txt_outputs_header_and_messages() {
        let txt = format_export_txt("Project Group", &sample_messages());
        assert!(txt.contains("Chat History: Project Group"));
        assert!(txt.contains("Messages: 2"));
        assert!(txt.contains("[2023-11-14 22:13:20 UTC] Alice: Hello <script>"));
        assert!(txt.contains("[2023-11-14 22:14:20 UTC] Me: [Message recalled]"));
    }

    #[test]
    fn format_export_json_roundtrips_payload() {
        let msgs = sample_messages();
        let raw = format_export_json("t_1", "Project Group", &msgs).expect("json");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["thread_id"], "t_1");
        assert_eq!(parsed["thread_name"], "Project Group");
        assert_eq!(parsed["message_count"], 2);
        assert_eq!(parsed["messages"][0]["sender_name"], "Alice");
        assert_eq!(parsed["messages"][1]["recalled"], true);
    }

    #[test]
    fn format_export_html_escapes_xss_and_stays_offline() {
        let html = format_export_html("Group <One> & \"Two\"", &sample_messages());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("Group &lt;One&gt; &amp; &quot;Two&quot;"));
        assert!(html.contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;friends&#39;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("prefers-color-scheme: dark"));
        assert!(!html.contains("http://"));
        assert!(!html.contains("https://"));
    }

    #[test]
    fn db_load_messages_for_export_and_export_thread_to_file_roundtrip() {
        let dir = TempDir::new("db-roundtrip");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_user("1001", "Nguyen Van An");
        db.remember_user("9999", "Minh");

        // Insert messages out of timestamp order, plus one recalled and one tombstoned.
        db.cache_message(
            "t_exp",
            "me",
            "9999",
            "Second message",
            2_000,
            Some("m2"),
            Some("c2"),
            "chat.text",
            "",
        );
        db.cache_message(
            "t_exp",
            "them",
            "1001",
            "First <hello>",
            1_000,
            Some("m1"),
            Some("c1"),
            "chat.text",
            "",
        );
        db.cache_message(
            "t_exp",
            "them",
            "1001",
            "Deleted msg",
            1_500,
            Some("m_del"),
            Some("c_del"),
            "chat.text",
            "",
        );
        db.cache_message(
            "t_exp",
            "them",
            "1001",
            "Old text",
            3_000,
            Some("m3"),
            Some("c3"),
            "chat.undo",
            "{\"recalled\":true}",
        );
        db.insert_test_tombstone("m_del");

        let loaded = db
            .load_messages_for_export("t_exp", "9999")
            .expect("load export messages");
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].msg_id, "m1");
        assert_eq!(loaded[0].sender_name, "Nguyen Van An");
        assert!(!loaded[0].is_self);
        assert!(!loaded[0].recalled);

        assert_eq!(loaded[1].msg_id, "m2");
        assert_eq!(loaded[1].sender_name, "Minh");
        assert!(loaded[1].is_self);

        assert_eq!(loaded[2].msg_id, "m3");
        assert!(loaded[2].recalled);

        for fmt in [ExportFormat::Txt, ExportFormat::Json, ExportFormat::Html] {
            let dest = dir.0.join(format!("out.{}", fmt.extension()));
            let count = export_thread_to_file(&db, "t_exp", "Test Thread", "9999", fmt, &dest)
                .expect("export to file");
            assert_eq!(count, 3);
            assert!(dest.is_file());
            let content = fs::read_to_string(&dest).expect("read exported file");
            assert!(content.contains("Nguyen Van An"));
            assert!(!content.contains("Deleted msg"));
        }

        // Verify no leftover .tmp files exist in the temp directory.
        let leftover_tmps: Vec<_> = fs::read_dir(&dir.0)
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());
    }
}
