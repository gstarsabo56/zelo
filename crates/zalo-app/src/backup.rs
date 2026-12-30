//! Zero-knowledge encrypted backup and merge-restore engine (`.zalux-backup`).
//!
//! Security architecture:
//! - Key derivation: Argon2id v1.3 (`m = 64 MiB`, `t = 3`, `p = 1` in production) with a fresh
//!   16-byte CSPRNG salt per archive (`crate::vault::random_bytes`).
//! - Authenticated encryption: streaming 1 MiB AES-256-GCM chunks with per-chunk nonces
//!   (`base_nonce XOR [0, 0, 0, is_final, chunk_idx_be]`) and AAD binding the entire 84-byte
//!   header, `owner_uid`, `chunk_idx`, and `is_final` flag to defeat reordering, truncation,
//!   header tampering, and cross-account restore.
//! - Fast account check: 32-byte `owner_uid_tag = SHA-256(salt || "zalux-owner-v1:" || owner_uid)`
//!   verified in constant time without running Argon2id during header inspection.
//! - Zero secrets exported: never reads `session.json`, cookies, OS Keyring master key, App Lock
//!   PIN hashes, conversation PIN hashes, or any secret/token setting key.
//! - Atomic staging: backup files are written to a sibling `.tmp` file (`0600` on Unix) + `sync_all`
//!   + `rename`; restored media files are staged and only committed after full stream verification.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::Db;

/// Magic bytes identifying a Zalux encrypted backup v1 archive.
pub const BACKUP_MAGIC: [u8; 8] = *b"ZLUXBKP1";
/// Current archive container format version.
pub const BACKUP_VERSION: u16 = 1;
/// Plaintext chunk size (1 MiB) before AES-256-GCM authentication.
pub const CHUNK_SIZE: usize = 1_048_576;
/// Header flag bit indicating images were included in the archive.
pub const FLAG_IMAGES: u16 = 1;
/// Header flag bit indicating videos were included in the archive.
pub const FLAG_VIDEOS: u16 = 2;
/// Header flag bit indicating documents/other files were included in the archive.
pub const FLAG_DOCUMENTS: u16 = 4;
/// Minimum user backup password length (in Unicode scalar values).
pub const MIN_PASSWORD_LEN: usize = 8;
/// Fixed binary header size in bytes.
pub const HEADER_LEN: usize = 84;

const OWNER_TAG_DOMAIN: &[u8] = b"zalux-owner-v1:";
const CHUNK_AAD_DOMAIN: &[u8] = b"zalux-chunk-v1:";

const ENTRY_END_OF_ARCHIVE: u8 = 0;
const ENTRY_DB_SNAPSHOT: u8 = 1;
const ENTRY_MEDIA_FILE: u8 = 2;

const MAX_REL_PATH_BYTES: usize = 4096;
const MAX_DB_SNAPSHOT_BYTES: u64 = 512 * 1024 * 1024;
const STREAM_COPY_BUF_SIZE: usize = 65_536;

// Bounds preventing memory/CPU DoS when restoring untrusted files.
const MIN_ARGON2_M_COST: u32 = 256;
const MAX_ARGON2_M_COST: u32 = 524_288; // 512 MiB
const MIN_ARGON2_T_COST: u32 = 1;
const MAX_ARGON2_T_COST: u32 = 16;
const MIN_ARGON2_P_COST: u32 = 1;
const MAX_ARGON2_P_COST: u32 = 8;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Argon2Params {
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
}

const PROD_ARGON2: Argon2Params = Argon2Params {
    m_cost: 65_536, // 64 MiB
    t_cost: 3,
    p_cost: 1,
};

/// Options controlling which optional media categories and threads are included in a backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupOptions {
    pub include_images: bool,
    pub include_videos: bool,
    pub include_documents: bool,
    pub excluded_thread_ids: Vec<String>,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            include_images: true,
            include_videos: false,
            include_documents: true,
            excluded_thread_ids: Vec::new(),
        }
    }
}

/// Metadata parsed quickly from the 84-byte binary header without running Argon2id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupHeaderInfo {
    pub version: u16,
    pub include_images: bool,
    pub include_videos: bool,
    pub include_documents: bool,
    pub matches_owner: bool,
    pub file_size_bytes: u64,
}

/// Summary produced after successfully writing an encrypted `.zalux-backup` file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSummary {
    pub conversations: usize,
    pub messages: usize,
    pub todos: usize,
    pub drafts: usize,
    pub media_files: usize,
    pub total_bytes: u64,
}

/// Summary produced after decrypting and merging a `.zalux-backup` file into the active account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub conversations_merged: usize,
    pub messages_inserted: usize,
    pub todos_merged: usize,
    pub drafts_merged: usize,
    pub outbox_merged: usize,
    pub media_files_restored: usize,
    pub media_files_skipped: usize,
}

/// Coarse media classification based on file extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCategory {
    Image,
    Video,
    Document,
}

#[derive(Clone, Debug)]
struct ParsedHeader {
    raw: [u8; HEADER_LEN],
    version: u16,
    flags: u16,
    argon2: Argon2Params,
    salt: [u8; 16],
    base_nonce: [u8; 12],
    owner_uid_tag: [u8; 32],
}

// ---------------------------------------------------------------------------
// Serializable DB snapshot structures
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct BackupDbSnapshot {
    schema_version: u32,
    conversations: Vec<ConversationRow>,
    messages: Vec<MessageRow>,
    user_names: Vec<(String, String)>,
    conv_msg_status: Vec<ConvMsgStatusRow>,
    local_todos: Vec<LocalTodoRow>,
    thread_drafts: Vec<ThreadDraftRow>,
    outbox: Vec<OutboxRow>,
    sync_watermarks: Vec<SyncWatermarkRow>,
    reaction_actions: Vec<ReactionActionRow>,
    local_files: Vec<LocalFileBackupRow>,
    deleted_tombstones: Vec<(String, i64)>,
    settings: Vec<(String, String)>,
    #[serde(default)]
    work_folders: Vec<crate::work::WorkFolder>,
    #[serde(default)]
    work_thread_meta: Vec<crate::work::WorkThreadMeta>,
    #[serde(default)]
    work_tasks: Vec<crate::work::WorkTask>,
    #[serde(default)]
    work_bookmarks: Vec<crate::work::WorkBookmark>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ConversationRow {
    id: String,
    name: String,
    avatar: String,
    conv_type: String,
    hidden: i64,
    muted: i64,
    pinned: i64,
    unread: i64,
    last_ts: i64,
    last_msg_id: String,
    last_cli_msg_id: String,
    last_text: String,
    last_msg_type: String,
    updated_at: i64,
    last_seen_ts: i64,
    last_seen_msg_id: String,
    member_count: i64,
    member_avatars: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct MessageRow {
    thread_id: String,
    direction: String,
    sender: Option<String>,
    sender_uid: String,
    text: String,
    ts: i64,
    msg_id: Option<String>,
    cli_msg_id: Option<String>,
    starred: i64,
    msg_type: Option<String>,
    content: Option<String>,
    reactions: Option<String>,
    hidden: i64,
    trashed: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ConvMsgStatusRow {
    thread_id: String,
    uid: String,
    seen_msg_id: i64,
    deliver_msg_id: i64,
    updated_ts: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct LocalTodoRow {
    id: String,
    content: String,
    done: i64,
    thread_id: String,
    due_ms: i64,
    created_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ThreadDraftRow {
    thread_id: String,
    text: String,
    attachments_json: String,
    fmt_json: String,
    rich_styles_json: Option<String>,
    reply_to_json: Option<String>,
    updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct OutboxRow {
    local_id: String,
    client_id: i64,
    thread_id: String,
    kind: String,
    payload_json: String,
    status: String,
    last_error: Option<String>,
    created_at_ms: i64,
    auto_retry_until_ms: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct SyncWatermarkRow {
    partition_key: String,
    thread_id: String,
    synced_min_ts: i64,
    synced_max_ts: i64,
    full_synced: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReactionActionRow {
    action_id: String,
    msg_id: String,
    cli_msg_id: String,
    icon: String,
    uid: String,
    removed: i64,
    ts: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct LocalFileBackupRow {
    file_key: String,
    thread_id: String,
    msg_id: String,
    kind: String,
    file_name: String,
    local_path: String,
    #[serde(default)]
    rel_path: Option<String>,
    size_bytes: i64,
    downloaded_at: i64,
    last_accessed_at: i64,
}

// ---------------------------------------------------------------------------
// Security filters & path hygiene
// ---------------------------------------------------------------------------

/// Returns `true` only for non-sensitive SQLite `settings` keys safe to export or restore.
///
/// Rejects empty keys and any key containing `pin`, `lock`, `secret`, `token`, `cookie`,
/// `key`, `session`, `password`, `auth`, or `credential` (case-insensitive).
pub fn is_safe_setting_key(key: &str) -> bool {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    const FORBIDDEN: &[&str] = &[
        "pin",
        "lock",
        "secret",
        "token",
        "cookie",
        "key",
        "session",
        "password",
        "auth",
        "credential",
    ];
    !FORBIDDEN.iter().any(|bad| low.contains(bad))
}

/// Strictly validates and converts an archive-relative path into a safe `PathBuf`.
///
/// Rejects empty paths, null bytes, control characters, leading `/` or `\`, Windows drive
/// prefixes (`C:`), NTFS stream colons, and `.` / `..` components.
pub fn sanitize_backup_rel_path(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() {
        return Err("Đường dẫn tệp trong bản sao lưu rỗng".to_string());
    }
    if rel.bytes().any(|b| b == 0 || b < 0x20) {
        return Err("Đường dẫn tệp chứa ký tự điều khiển không hợp lệ".to_string());
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err("Từ chối đường dẫn tuyệt đối trong bản sao lưu".to_string());
    }

    let mut out = PathBuf::new();
    for seg in rel.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err("Từ chối đường dẫn chứa thành phần duyệt thư mục không hợp lệ".to_string());
        }
        if seg.contains(':') {
            return Err("Từ chối tiền tố ổ đĩa trong đường dẫn bản sao lưu".to_string());
        }
        out.push(seg);
    }

    if out.as_os_str().is_empty() || out.is_absolute() {
        return Err("Đường dẫn tệp trong bản sao lưu không hợp lệ".to_string());
    }
    for comp in out.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err("Đường dẫn tệp trong bản sao lưu chứa thành phần không an toàn".to_string());
        }
    }
    Ok(out)
}

/// Classifies a media file path into `Image`, `Video`, or `Document` by extension.
pub fn classify_media_ext(path: &Path) -> MediaCategory {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "jxl"
        | "svg" | "ico" | "tif" | "tiff" => MediaCategory::Image,
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "3gp" | "flv" | "wmv" | "ts" => {
            MediaCategory::Video
        }
        _ => MediaCategory::Document,
    }
}

fn should_include_media_category(cat: MediaCategory, opts: &BackupOptions) -> bool {
    match cat {
        MediaCategory::Image => opts.include_images,
        MediaCategory::Video => opts.include_videos,
        MediaCategory::Document => opts.include_documents,
    }
}

fn is_forbidden_media_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low == "session.json"
        || low.starts_with("session.")
        || low.starts_with("app_lock")
        || low.contains(".db")
        || low.ends_with(".zelo-backup")
        || low.ends_with(".zalux-backup")
        || low.ends_with(".tmp")
        || low.starts_with(".zelo-restore-")
        || low.starts_with(".zalux-restore-")
        || low.contains("cookie")
        || low.contains("keyring")
}

// ---------------------------------------------------------------------------
// Cryptography primitives
// ---------------------------------------------------------------------------

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn zero_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // Volatile write prevents dead-store elimination of key material scrubbing.
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

fn compute_owner_uid_tag(salt: &[u8; 16], owner_uid: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(OWNER_TAG_DOMAIN);
    hasher.update(owner_uid.trim().as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn derive_backup_key(
    password: &str,
    salt: &[u8; 16],
    params: Argon2Params,
) -> Result<[u8; 32], String> {
    let a2_params = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(32))
        .map_err(|e| format!("Thông số Argon2id không hợp lệ: {e}"))?;
    let engine = Argon2::new(Algorithm::Argon2id, Version::V0x13, a2_params);
    let mut key = [0u8; 32];
    engine
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| format!("Dẫn xuất khoá Argon2id thất bại: {e}"))?;
    Ok(key)
}

fn derive_chunk_nonce(base_nonce: &[u8; 12], chunk_idx: u64, is_final: bool) -> [u8; 12] {
    let mut mask = [0u8; 12];
    mask[3] = u8::from(is_final);
    mask[4..12].copy_from_slice(&chunk_idx.to_be_bytes());
    let mut out = *base_nonce;
    for i in 0..12 {
        out[i] ^= mask[i];
    }
    out
}

fn build_chunk_aad(
    header_raw: &[u8; HEADER_LEN],
    owner_uid: &str,
    chunk_idx: u64,
    is_final: u8,
) -> Vec<u8> {
    let uid_bytes = owner_uid.trim().as_bytes();
    let mut aad = Vec::with_capacity(HEADER_LEN + CHUNK_AAD_DOMAIN.len() + 4 + uid_bytes.len() + 9);
    aad.extend_from_slice(header_raw);
    aad.extend_from_slice(CHUNK_AAD_DOMAIN);
    aad.extend_from_slice(&(uid_bytes.len() as u32).to_be_bytes());
    aad.extend_from_slice(uid_bytes);
    aad.extend_from_slice(&chunk_idx.to_be_bytes());
    aad.push(is_final);
    aad
}

fn encode_header(
    flags: u16,
    argon2: Argon2Params,
    salt: &[u8; 16],
    base_nonce: &[u8; 12],
    owner_uid_tag: &[u8; 32],
) -> [u8; HEADER_LEN] {
    let mut raw = [0u8; HEADER_LEN];
    raw[0..8].copy_from_slice(&BACKUP_MAGIC);
    raw[8..10].copy_from_slice(&BACKUP_VERSION.to_be_bytes());
    raw[10..12].copy_from_slice(&flags.to_be_bytes());
    raw[12..16].copy_from_slice(&argon2.m_cost.to_be_bytes());
    raw[16..20].copy_from_slice(&argon2.t_cost.to_be_bytes());
    raw[20..24].copy_from_slice(&argon2.p_cost.to_be_bytes());
    raw[24..40].copy_from_slice(salt);
    raw[40..52].copy_from_slice(base_nonce);
    raw[52..84].copy_from_slice(owner_uid_tag);
    raw
}

fn parse_header(raw: [u8; HEADER_LEN]) -> Result<ParsedHeader, String> {
    if raw[0..8] != BACKUP_MAGIC {
        return Err(
            "Tệp không phải định dạng sao lưu Zelo (.zelo-backup / .zalux-backup)".to_string(),
        );
    }
    let version = u16::from_be_bytes([raw[8], raw[9]]);
    if version != BACKUP_VERSION {
        return Err(format!(
            "Phiên bản bản sao lưu không được hỗ trợ (v{version})"
        ));
    }
    let flags = u16::from_be_bytes([raw[10], raw[11]]);
    let m_cost = u32::from_be_bytes([raw[12], raw[13], raw[14], raw[15]]);
    let t_cost = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
    let p_cost = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
    if !(MIN_ARGON2_M_COST..=MAX_ARGON2_M_COST).contains(&m_cost)
        || !(MIN_ARGON2_T_COST..=MAX_ARGON2_T_COST).contains(&t_cost)
        || !(MIN_ARGON2_P_COST..=MAX_ARGON2_P_COST).contains(&p_cost)
    {
        return Err("Thông số bảo mật trong tiêu đề bản sao lưu không hợp lệ".to_string());
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&raw[24..40]);
    let mut base_nonce = [0u8; 12];
    base_nonce.copy_from_slice(&raw[40..52]);
    let mut owner_uid_tag = [0u8; 32];
    owner_uid_tag.copy_from_slice(&raw[52..84]);

    Ok(ParsedHeader {
        raw,
        version,
        flags,
        argon2: Argon2Params {
            m_cost,
            t_cost,
            p_cost,
        },
        salt,
        base_nonce,
        owner_uid_tag,
    })
}

// ---------------------------------------------------------------------------
// Streaming AEAD chunk writer & reader
// ---------------------------------------------------------------------------

struct ChunkedEncryptWriter<W: Write> {
    inner: W,
    cipher: Aes256Gcm,
    header_raw: [u8; HEADER_LEN],
    base_nonce: [u8; 12],
    owner_uid: String,
    chunk_idx: u64,
    buf: Vec<u8>,
    finished: bool,
}

impl<W: Write> ChunkedEncryptWriter<W> {
    fn new(
        inner: W,
        cipher: Aes256Gcm,
        header_raw: [u8; HEADER_LEN],
        base_nonce: [u8; 12],
        owner_uid: String,
    ) -> Self {
        Self {
            inner,
            cipher,
            header_raw,
            base_nonce,
            owner_uid,
            chunk_idx: 0,
            buf: Vec::with_capacity(CHUNK_SIZE),
            finished: false,
        }
    }

    fn emit_chunk(&mut self, is_final: bool) -> io::Result<()> {
        let is_final_byte = u8::from(is_final);
        let nonce_bytes = derive_chunk_nonce(&self.base_nonce, self.chunk_idx, is_final);
        let aad = build_chunk_aad(&self.header_raw, &self.owner_uid, self.chunk_idx, is_final_byte);
        let ct = self
            .cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &self.buf,
                    aad: &aad,
                },
            )
            .map_err(|e| io::Error::other(format!("AES-256-GCM mã hoá thất bại: {e}")))?;
        let ct_len = u32::try_from(ct.len())
            .map_err(|_| io::Error::other("Kích thước khối mã hoá vượt giới hạn"))?;
        self.inner.write_all(&[is_final_byte])?;
        self.inner.write_all(&ct_len.to_be_bytes())?;
        self.inner.write_all(&ct)?;
        self.buf.clear();
        self.chunk_idx = self
            .chunk_idx
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Số khối sao lưu vượt giới hạn"))?;
        Ok(())
    }

    fn finish(mut self) -> io::Result<W> {
        if !self.finished {
            self.emit_chunk(true)?;
            self.inner.flush()?;
            self.finished = true;
        }
        Ok(self.inner)
    }
}

impl<W: Write> Write for ChunkedEncryptWriter<W> {
    fn write(&mut self, mut input: &[u8]) -> io::Result<usize> {
        if self.finished {
            return Err(io::Error::other("Không thể ghi sau khi đã kết thúc luồng mã hoá"));
        }
        let total = input.len();
        while !input.is_empty() {
            if self.buf.len() == CHUNK_SIZE {
                self.emit_chunk(false)?;
            }
            let space = CHUNK_SIZE - self.buf.len();
            let take = space.min(input.len());
            self.buf.extend_from_slice(&input[..take]);
            input = &input[take..];
        }
        Ok(total)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

struct ChunkedDecryptReader<R: Read> {
    inner: R,
    cipher: Aes256Gcm,
    header_raw: [u8; HEADER_LEN],
    base_nonce: [u8; 12],
    owner_uid: String,
    chunk_idx: u64,
    plain_buf: Vec<u8>,
    plain_pos: usize,
    saw_final: bool,
    verified_no_trailing: bool,
}

impl<R: Read> ChunkedDecryptReader<R> {
    fn new(
        inner: R,
        cipher: Aes256Gcm,
        header_raw: [u8; HEADER_LEN],
        base_nonce: [u8; 12],
        owner_uid: String,
    ) -> Self {
        Self {
            inner,
            cipher,
            header_raw,
            base_nonce,
            owner_uid,
            chunk_idx: 0,
            plain_buf: Vec::new(),
            plain_pos: 0,
            saw_final: false,
            verified_no_trailing: false,
        }
    }

    fn read_next_chunk(&mut self) -> io::Result<bool> {
        if self.saw_final {
            return Ok(false);
        }
        let mut frame_hdr = [0u8; 5];
        if let Err(e) = self.inner.read_exact(&mut frame_hdr) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("Tệp sao lưu bị cắt cụt hoặc thiếu khối cuối: {e}"),
            ));
        }
        let is_final_byte = frame_hdr[0];
        if is_final_byte != 0 && is_final_byte != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Cờ khối mã hoá không hợp lệ",
            ));
        }
        let is_final = is_final_byte == 1;
        let ct_len =
            u32::from_be_bytes([frame_hdr[1], frame_hdr[2], frame_hdr[3], frame_hdr[4]]) as usize;
        if !(16..=CHUNK_SIZE + 16).contains(&ct_len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Kích thước khối mã hoá không hợp lệ",
            ));
        }

        let mut ct = vec![0u8; ct_len];
        self.inner.read_exact(&mut ct).map_err(|_| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Tệp sao lưu bị cắt cụt giữa khối dữ liệu",
            )
        })?;

        let nonce_bytes = derive_chunk_nonce(&self.base_nonce, self.chunk_idx, is_final);
        let aad = build_chunk_aad(&self.header_raw, &self.owner_uid, self.chunk_idx, is_final_byte);
        let plain = self
            .cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Giải mã thất bại: sai mật khẩu, sai tài khoản hoặc tệp sao lưu đã bị chỉnh sửa",
                )
            })?;

        self.chunk_idx = self
            .chunk_idx
            .checked_add(1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Số khối vượt giới hạn"))?;
        self.plain_buf = plain;
        self.plain_pos = 0;

        if is_final {
            self.saw_final = true;
            let mut extra = [0u8; 1];
            let trailing = self.inner.read(&mut extra)?;
            if trailing != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Tệp sao lưu có dữ liệu thừa sau khối cuối cùng",
                ));
            }
            self.verified_no_trailing = true;
        }

        Ok(true)
    }

    fn verify_eof(&mut self) -> Result<(), String> {
        if self.plain_pos < self.plain_buf.len() {
            return Err("Dữ liệu thừa chưa được đọc trong khối giải mã".to_string());
        }
        while !self.saw_final {
            self.read_next_chunk().map_err(|e| e.to_string())?;
            if !self.plain_buf.is_empty() {
                return Err("Tệp sao lưu chứa dữ liệu thừa sau điểm kết thúc kho".to_string());
            }
        }
        if !self.verified_no_trailing {
            let mut extra = [0u8; 1];
            let trailing = self.inner.read(&mut extra).map_err(|e| e.to_string())?;
            if trailing != 0 {
                return Err("Tệp sao lưu có dữ liệu thừa sau khối cuối cùng".to_string());
            }
            self.verified_no_trailing = true;
        }
        Ok(())
    }
}

impl<R: Read> Read for ChunkedDecryptReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.plain_pos < self.plain_buf.len() {
                let avail = self.plain_buf.len() - self.plain_pos;
                let take = avail.min(out.len());
                out[..take].copy_from_slice(&self.plain_buf[self.plain_pos..self.plain_pos + take]);
                self.plain_pos += take;
                return Ok(take);
            }
            if !self.read_next_chunk()? {
                return Ok(0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Temp file & staging directory RAII guards
// ---------------------------------------------------------------------------

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct StagingDirGuard {
    path: PathBuf,
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn next_unique_suffix() -> String {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", std::process::id())
}

fn sibling_temp_path(dest: &Path) -> PathBuf {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("backup");
    parent.join(format!(".{stem}.zalux-tmp-{}", next_unique_suffix()))
}

fn create_private_file(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    }
    #[cfg(not(unix))]
    {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

fn replace_file_atomically(tmp_path: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(tmp_path, dest)
}

// ---------------------------------------------------------------------------
// Media collection & safe restoration helpers
// ---------------------------------------------------------------------------

fn collect_media_entries(
    root: &Path,
    opts: &BackupOptions,
    excluded: &HashSet<&str>,
) -> Result<Vec<(String, PathBuf, u64)>, String> {
    if !(opts.include_images || opts.include_videos || opts.include_documents) {
        return Ok(Vec::new());
    }
    let root_md = match fs::symlink_metadata(root) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được thư mục media: {e}")),
    };
    if !root_md.is_dir() || root_md.file_type().is_symlink() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root.to_path_buf(), Vec::new())];

    while let Some((dir_path, rel_segs)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir_path) else {
            continue;
        };
        for entry in rd.flatten() {
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            if is_forbidden_media_filename(name) {
                continue;
            }
            if rel_segs.is_empty() && excluded.contains(name) {
                continue;
            }
            let path = entry.path();
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }
            let mut next_segs = rel_segs.clone();
            next_segs.push(name.to_string());
            if md.is_dir() {
                stack.push((path, next_segs));
            } else if md.is_file() {
                let cat = classify_media_ext(&path);
                if !should_include_media_category(cat, opts) {
                    continue;
                }
                let rel_str = next_segs.join("/");
                if sanitize_backup_rel_path(&rel_str).is_err() {
                    continue;
                }
                out.push((rel_str, path, md.len()));
            }
        }
    }

    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn compute_rel_path_under(root: Option<&Path>, local_path: &str) -> Option<String> {
    let root = root?;
    let p = Path::new(local_path);
    let stripped = p.strip_prefix(root).ok()?;
    let mut segs = Vec::new();
    for comp in stripped.components() {
        match comp {
            Component::Normal(s) => segs.push(s.to_str()?.to_string()),
            _ => return None,
        }
    }
    if segs.is_empty() {
        return None;
    }
    let rel = segs.join("/");
    sanitize_backup_rel_path(&rel).ok()?;
    Some(rel)
}

fn ensure_no_symlink_components(root: &Path, rel: &Path) -> Result<(), String> {
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    return Err("Từ chối ghi đè qua liên kết tượng trưng (symlink)".to_string());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("Kiểm tra đường dẫn khôi phục thất bại: {e}")),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// SQLite snapshot & transactional merge helpers
// ---------------------------------------------------------------------------

fn read_db_snapshot(
    db: &Db,
    media_root: Option<&Path>,
    excluded: &HashSet<&str>,
) -> Result<BackupDbSnapshot, String> {
    db.with_bg_read(|conn| -> Result<BackupDbSnapshot, String> {
        let mut conversations = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, avatar, conv_type, hidden, muted, pinned, unread,
                            last_ts, last_msg_id, last_cli_msg_id, last_text, last_msg_type,
                            updated_at, last_seen_ts, last_seen_msg_id, member_count, member_avatars
                     FROM conversations",
                )
                .map_err(|e| format!("đọc conversations: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ConversationRow {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        avatar: r.get(2)?,
                        conv_type: r.get(3)?,
                        hidden: r.get(4)?,
                        muted: r.get(5)?,
                        pinned: r.get(6)?,
                        unread: r.get(7)?,
                        last_ts: r.get(8)?,
                        last_msg_id: r.get(9)?,
                        last_cli_msg_id: r.get(10)?,
                        last_text: r.get(11)?,
                        last_msg_type: r.get(12)?,
                        updated_at: r.get(13)?,
                        last_seen_ts: r.get(14)?,
                        last_seen_msg_id: r.get(15)?,
                        member_count: r.get(16)?,
                        member_avatars: r.get(17)?,
                    })
                })
                .map_err(|e| format!("truy vấn conversations: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.id.as_str()) {
                    conversations.push(row);
                }
            }
        }

        let mut messages = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, direction, sender, sender_uid, text, ts,
                            msg_id, cli_msg_id, starred, msg_type, content, reactions,
                            hidden, trashed
                     FROM messages
                     ORDER BY ts ASC, id ASC",
                )
                .map_err(|e| format!("đọc messages: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(MessageRow {
                        thread_id: r.get(0)?,
                        direction: r.get(1)?,
                        sender: r.get(2)?,
                        sender_uid: r.get(3)?,
                        text: r.get(4)?,
                        ts: r.get(5)?,
                        msg_id: r.get(6)?,
                        cli_msg_id: r.get(7)?,
                        starred: r.get(8)?,
                        msg_type: r.get(9)?,
                        content: r.get(10)?,
                        reactions: r.get(11)?,
                        hidden: r.get(12)?,
                        trashed: r.get(13)?,
                    })
                })
                .map_err(|e| format!("truy vấn messages: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    messages.push(row);
                }
            }
        }

        let mut user_names = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT uid, name FROM user_names")
                .map_err(|e| format!("đọc user_names: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| format!("truy vấn user_names: {e}"))?;
            for row in rows {
                user_names.push(row.map_err(|e| e.to_string())?);
            }
        }

        let mut conv_msg_status = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, uid, seen_msg_id, deliver_msg_id, updated_ts
                     FROM conv_msg_status",
                )
                .map_err(|e| format!("đọc conv_msg_status: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ConvMsgStatusRow {
                        thread_id: r.get(0)?,
                        uid: r.get(1)?,
                        seen_msg_id: r.get(2)?,
                        deliver_msg_id: r.get(3)?,
                        updated_ts: r.get(4)?,
                    })
                })
                .map_err(|e| format!("truy vấn conv_msg_status: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    conv_msg_status.push(row);
                }
            }
        }

        let mut local_todos = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, content, done, thread_id, due_ms, created_at
                     FROM local_todos",
                )
                .map_err(|e| format!("đọc local_todos: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(LocalTodoRow {
                        id: r.get(0)?,
                        content: r.get(1)?,
                        done: r.get(2)?,
                        thread_id: r.get(3)?,
                        due_ms: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })
                .map_err(|e| format!("truy vấn local_todos: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if row.thread_id.is_empty() || !excluded.contains(row.thread_id.as_str()) {
                    local_todos.push(row);
                }
            }
        }

        let mut thread_drafts = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, text, attachments_json, fmt_json, rich_styles_json,
                            reply_to_json, updated_at
                     FROM thread_drafts",
                )
                .map_err(|e| format!("đọc thread_drafts: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ThreadDraftRow {
                        thread_id: r.get(0)?,
                        text: r.get(1)?,
                        attachments_json: r.get(2)?,
                        fmt_json: r.get(3)?,
                        rich_styles_json: r.get(4)?,
                        reply_to_json: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                })
                .map_err(|e| format!("truy vấn thread_drafts: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    thread_drafts.push(row);
                }
            }
        }

        let mut outbox = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT local_id, client_id, thread_id, kind, payload_json, status,
                            last_error, created_at_ms, auto_retry_until_ms
                     FROM outbox",
                )
                .map_err(|e| format!("đọc outbox: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(OutboxRow {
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
                })
                .map_err(|e| format!("truy vấn outbox: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    outbox.push(row);
                }
            }
        }

        let mut sync_watermarks = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT partition_key, thread_id, synced_min_ts, synced_max_ts,
                            full_synced, updated_at
                     FROM sync_watermarks",
                )
                .map_err(|e| format!("đọc sync_watermarks: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(SyncWatermarkRow {
                        partition_key: r.get(0)?,
                        thread_id: r.get(1)?,
                        synced_min_ts: r.get(2)?,
                        synced_max_ts: r.get(3)?,
                        full_synced: r.get(4)?,
                        updated_at: r.get(5)?,
                    })
                })
                .map_err(|e| format!("truy vấn sync_watermarks: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if row.thread_id.is_empty() || !excluded.contains(row.thread_id.as_str()) {
                    sync_watermarks.push(row);
                }
            }
        }

        let mut reaction_actions = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT action_id, msg_id, cli_msg_id, icon, uid, removed, ts
                     FROM reaction_actions",
                )
                .map_err(|e| format!("đọc reaction_actions: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(ReactionActionRow {
                        action_id: r.get(0)?,
                        msg_id: r.get(1)?,
                        cli_msg_id: r.get(2)?,
                        icon: r.get(3)?,
                        uid: r.get(4)?,
                        removed: r.get(5)?,
                        ts: r.get(6)?,
                    })
                })
                .map_err(|e| format!("truy vấn reaction_actions: {e}"))?;
            for row in rows {
                reaction_actions.push(row.map_err(|e| e.to_string())?);
            }
        }

        let mut local_files = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT file_key, thread_id, msg_id, kind, file_name, local_path,
                            size_bytes, downloaded_at, last_accessed_at
                     FROM local_files",
                )
                .map_err(|e| format!("đọc local_files: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    let local_path: String = r.get(5)?;
                    let rel_path = compute_rel_path_under(media_root, &local_path);
                    Ok(LocalFileBackupRow {
                        file_key: r.get(0)?,
                        thread_id: r.get(1)?,
                        msg_id: r.get(2)?,
                        kind: r.get(3)?,
                        file_name: r.get(4)?,
                        local_path,
                        rel_path,
                        size_bytes: r.get(6)?,
                        downloaded_at: r.get(7)?,
                        last_accessed_at: r.get(8)?,
                    })
                })
                .map_err(|e| format!("truy vấn local_files: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if row.thread_id.is_empty() || !excluded.contains(row.thread_id.as_str()) {
                    local_files.push(row);
                }
            }
        }

        let mut deleted_tombstones = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT tomb_key, deleted_at FROM deleted_tombstones")
                .map_err(|e| format!("đọc deleted_tombstones: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .map_err(|e| format!("truy vấn deleted_tombstones: {e}"))?;
            for row in rows {
                deleted_tombstones.push(row.map_err(|e| e.to_string())?);
            }
        }

        let mut settings = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT key, value FROM settings")
                .map_err(|e| format!("đọc settings: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| format!("truy vấn settings: {e}"))?;
            for row in rows {
                let (k, v) = row.map_err(|e| e.to_string())?;
                if is_safe_setting_key(&k) {
                    settings.push((k, v));
                }
            }
        }

        let mut work_folders = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, color_key, sort_order, created_at_ms
                     FROM work_folders",
                )
                .map_err(|e| format!("đọc work_folders: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(crate::work::WorkFolder {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        color_key: r.get(2)?,
                        sort_order: r.get(3)?,
                        created_at_ms: r.get(4)?,
                    })
                })
                .map_err(|e| format!("truy vấn work_folders: {e}"))?;
            for row in rows {
                work_folders.push(row.map_err(|e| e.to_string())?);
            }
        }

        let mut work_thread_meta = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, triage, folder_id, snooze_until_ms, private_note,
                            tags_json, updated_at_ms
                     FROM work_thread_meta",
                )
                .map_err(|e| format!("đọc work_thread_meta: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(crate::work::WorkThreadMeta {
                        thread_id: r.get(0)?,
                        triage: r.get(1)?,
                        folder_id: r.get(2)?,
                        snooze_until_ms: r.get(3)?,
                        private_note: r.get(4)?,
                        tags_json: r.get(5)?,
                        updated_at_ms: r.get(6)?,
                    })
                })
                .map_err(|e| format!("truy vấn work_thread_meta: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    work_thread_meta.push(row);
                }
            }
        }

        let mut work_tasks = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, thread_id, thread_name, msg_id, msg_ts, msg_preview,
                            title, priority, due_at_ms, done, created_at_ms, updated_at_ms
                     FROM work_tasks",
                )
                .map_err(|e| format!("đọc work_tasks: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    let done_i: i64 = r.get(9)?;
                    Ok(crate::work::WorkTask {
                        id: r.get(0)?,
                        thread_id: r.get(1)?,
                        thread_name: r.get(2)?,
                        msg_id: r.get(3)?,
                        msg_ts: r.get(4)?,
                        msg_preview: r.get(5)?,
                        title: r.get(6)?,
                        priority: r.get(7)?,
                        due_at_ms: r.get(8)?,
                        done: done_i != 0,
                        created_at_ms: r.get(10)?,
                        updated_at_ms: r.get(11)?,
                    })
                })
                .map_err(|e| format!("truy vấn work_tasks: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if row.thread_id.is_empty() || !excluded.contains(row.thread_id.as_str()) {
                    work_tasks.push(row);
                }
            }
        }

        let mut work_bookmarks = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, thread_id, msg_id, msg_ts, sender_name, preview, note, created_at_ms
                     FROM work_bookmarks",
                )
                .map_err(|e| format!("đọc work_bookmarks: {e}"))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(crate::work::WorkBookmark {
                        id: r.get(0)?,
                        thread_id: r.get(1)?,
                        msg_id: r.get(2)?,
                        msg_ts: r.get(3)?,
                        sender_name: r.get(4)?,
                        preview: r.get(5)?,
                        note: r.get(6)?,
                        created_at_ms: r.get(7)?,
                    })
                })
                .map_err(|e| format!("truy vấn work_bookmarks: {e}"))?;
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if !excluded.contains(row.thread_id.as_str()) {
                    work_bookmarks.push(row);
                }
            }
        }

        Ok(BackupDbSnapshot {
            schema_version: 1,
            conversations,
            messages,
            user_names,
            conv_msg_status,
            local_todos,
            thread_drafts,
            outbox,
            sync_watermarks,
            reaction_actions,
            local_files,
            deleted_tombstones,
            settings,
            work_folders,
            work_thread_meta,
            work_tasks,
            work_bookmarks,
        })
    })?
}

fn non_empty_id(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty() && *s != "0")
}

fn merge_db_snapshot(
    db: &Db,
    snap: &BackupDbSnapshot,
    media_restore_root: Option<&Path>,
    report: &mut RestoreReport,
) -> Result<(), String> {
    let mut conn = db
        .conn
        .lock()
        .map_err(|e| format!("khoá SQLite bị lỗi: {e}"))?;

    let has_fts_table: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'messages_fts'",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    let has_fts_insert_trigger: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = 'messages_ai'",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    let fts_ready_setting: bool = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'fts5_ready_v2'",
            [],
            |r| r.get::<_, String>(0),
        )
        .map(|v| v == "1")
        .unwrap_or(false);

    let tx = conn
        .transaction()
        .map_err(|e| format!("bắt đầu transaction khôi phục: {e}"))?;

    // 1. Conversations: INSERT OR IGNORE + update preview fields only when incoming last_ts > existing.last_ts
    {
        let mut ins_conv = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO conversations (
                    id, name, avatar, conv_type, hidden, muted, pinned, unread,
                    last_ts, last_msg_id, last_cli_msg_id, last_text, last_msg_type,
                    updated_at, last_seen_ts, last_seen_msg_id, member_count,
                    pin_salt, pin_hash, member_avatars
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                    ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17,
                    '', '', ?18
                 )",
            )
            .map_err(|e| e.to_string())?;
        let mut upd_conv = tx
            .prepare_cached(
                "UPDATE conversations
                 SET last_ts = ?2,
                     last_msg_id = ?3,
                     last_cli_msg_id = ?4,
                     last_text = ?5,
                     last_msg_type = ?6,
                     updated_at = MAX(updated_at, ?7),
                     name = CASE WHEN name = '' AND ?8 != '' THEN ?8 ELSE name END,
                     avatar = CASE WHEN avatar = '' AND ?9 != '' THEN ?9 ELSE avatar END
                 WHERE id = ?1 AND last_ts < ?2",
            )
            .map_err(|e| e.to_string())?;
        for c in &snap.conversations {
            let inserted = ins_conv
                .execute(params![
                    &c.id,
                    &c.name,
                    &c.avatar,
                    &c.conv_type,
                    c.hidden,
                    c.muted,
                    c.pinned,
                    c.unread,
                    c.last_ts,
                    &c.last_msg_id,
                    &c.last_cli_msg_id,
                    &c.last_text,
                    &c.last_msg_type,
                    c.updated_at,
                    c.last_seen_ts,
                    &c.last_seen_msg_id,
                    c.member_count,
                    &c.member_avatars,
                ])
                .map_err(|e| format!("hợp nhất conversations: {e}"))?;
            if inserted > 0 {
                report.conversations_merged += 1;
            } else {
                let updated = upd_conv
                    .execute(params![
                        &c.id,
                        c.last_ts,
                        &c.last_msg_id,
                        &c.last_cli_msg_id,
                        &c.last_text,
                        &c.last_msg_type,
                        c.updated_at,
                        &c.name,
                        &c.avatar,
                    ])
                    .map_err(|e| format!("cập nhật conversations: {e}"))?;
                if updated > 0 {
                    report.conversations_merged += 1;
                }
            }
        }
    }

    // 2. Messages: deduplicate by msg_id, cli_msg_id, or (thread_id, direction, ts, text)
    {
        let mut exists_mid = tx
            .prepare_cached("SELECT 1 FROM messages WHERE msg_id = ?1 LIMIT 1")
            .map_err(|e| e.to_string())?;
        let mut exists_cid = tx
            .prepare_cached("SELECT 1 FROM messages WHERE cli_msg_id = ?1 LIMIT 1")
            .map_err(|e| e.to_string())?;
        let mut exists_tuple = tx
            .prepare_cached(
                "SELECT 1 FROM messages
                 WHERE thread_id = ?1 AND direction = ?2 AND ts = ?3 AND text = ?4
                 LIMIT 1",
            )
            .map_err(|e| e.to_string())?;
        let mut ins_msg = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO messages (
                    thread_id, direction, sender, sender_uid, text, ts,
                    msg_id, cli_msg_id, starred, msg_type, content, reactions,
                    hidden, trashed
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14
                 )",
            )
            .map_err(|e| e.to_string())?;
        let mut ins_fts = if has_fts_table && !has_fts_insert_trigger && fts_ready_setting {
            Some(
                tx.prepare_cached(
                    "INSERT INTO messages_fts(rowid, text, thread_id) VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };

        for m in &snap.messages {
            let mut is_dup = false;
            if let Some(mid) = non_empty_id(m.msg_id.as_deref()) {
                is_dup = exists_mid.exists([mid]).unwrap_or(false);
            }
            if !is_dup {
                if let Some(cid) = non_empty_id(m.cli_msg_id.as_deref()) {
                    is_dup = exists_cid.exists([cid]).unwrap_or(false);
                }
            }
            if !is_dup {
                is_dup = exists_tuple
                    .exists(params![&m.thread_id, &m.direction, m.ts, &m.text])
                    .unwrap_or(false);
            }
            if is_dup {
                continue;
            }
            let changed = ins_msg
                .execute(params![
                    &m.thread_id,
                    &m.direction,
                    &m.sender,
                    &m.sender_uid,
                    &m.text,
                    m.ts,
                    &m.msg_id,
                    &m.cli_msg_id,
                    m.starred,
                    &m.msg_type,
                    &m.content,
                    &m.reactions,
                    m.hidden,
                    m.trashed,
                ])
                .map_err(|e| format!("chèn tin nhắn khôi phục: {e}"))?;
            if changed > 0 {
                report.messages_inserted += 1;
                if let Some(ref mut fts_stmt) = ins_fts {
                    let rowid = tx.last_insert_rowid();
                    fts_stmt
                        .execute(params![rowid, &m.text, &m.thread_id])
                        .map_err(|e| format!("cập nhật FTS5 khôi phục: {e}"))?;
                }
            }
        }
    }

    // 3. user_names
    {
        let mut stmt = tx
            .prepare_cached("INSERT OR IGNORE INTO user_names (uid, name) VALUES (?1, ?2)")
            .map_err(|e| e.to_string())?;
        for (uid, name) in &snap.user_names {
            stmt.execute(params![uid, name])
                .map_err(|e| format!("hợp nhất user_names: {e}"))?;
        }
    }

    // 4. conv_msg_status
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO conv_msg_status (
                    thread_id, uid, seen_msg_id, deliver_msg_id, updated_ts
                 ) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.conv_msg_status {
            stmt.execute(params![
                &row.thread_id,
                &row.uid,
                row.seen_msg_id,
                row.deliver_msg_id,
                row.updated_ts,
            ])
            .map_err(|e| format!("hợp nhất conv_msg_status: {e}"))?;
        }
    }

    // 5. local_todos
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO local_todos (
                    id, content, done, thread_id, due_ms, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.local_todos {
            let changed = stmt
                .execute(params![
                    &row.id,
                    &row.content,
                    row.done,
                    &row.thread_id,
                    row.due_ms,
                    row.created_at,
                ])
                .map_err(|e| format!("hợp nhất local_todos: {e}"))?;
            if changed > 0 {
                report.todos_merged += 1;
            }
        }
    }

    // 6. thread_drafts: keep whichever has newer updated_at
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO thread_drafts (
                    thread_id, text, attachments_json, fmt_json, rich_styles_json,
                    reply_to_json, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(thread_id) DO UPDATE SET
                    text = excluded.text,
                    attachments_json = excluded.attachments_json,
                    fmt_json = excluded.fmt_json,
                    rich_styles_json = excluded.rich_styles_json,
                    reply_to_json = excluded.reply_to_json,
                    updated_at = excluded.updated_at
                 WHERE excluded.updated_at > thread_drafts.updated_at",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.thread_drafts {
            let changed = stmt
                .execute(params![
                    &row.thread_id,
                    &row.text,
                    &row.attachments_json,
                    &row.fmt_json,
                    &row.rich_styles_json,
                    &row.reply_to_json,
                    row.updated_at,
                ])
                .map_err(|e| format!("hợp nhất thread_drafts: {e}"))?;
            if changed > 0 {
                report.drafts_merged += 1;
            }
        }
    }

    // 7. outbox: INSERT OR IGNORE, forcing status='failed' and auto_retry_until_ms=0
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO outbox (
                    local_id, client_id, thread_id, kind, payload_json,
                    status, last_error, created_at_ms, auto_retry_until_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'failed', ?6, ?7, 0)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.outbox {
            let err_note = row
                .last_error
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Khôi phục từ bản sao lưu (tạm dừng gửi tự động)");
            let changed = stmt
                .execute(params![
                    &row.local_id,
                    row.client_id,
                    &row.thread_id,
                    &row.kind,
                    &row.payload_json,
                    err_note,
                    row.created_at_ms,
                ])
                .map_err(|e| format!("hợp nhất outbox: {e}"))?;
            if changed > 0 {
                report.outbox_merged += 1;
            }
        }
    }

    // 8. sync_watermarks
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO sync_watermarks (
                    partition_key, thread_id, synced_min_ts, synced_max_ts,
                    full_synced, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.sync_watermarks {
            stmt.execute(params![
                &row.partition_key,
                &row.thread_id,
                row.synced_min_ts,
                row.synced_max_ts,
                row.full_synced,
                row.updated_at,
            ])
            .map_err(|e| format!("hợp nhất sync_watermarks: {e}"))?;
        }
    }

    // 9. reaction_actions
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO reaction_actions (
                    action_id, msg_id, cli_msg_id, icon, uid, removed, ts
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.reaction_actions {
            stmt.execute(params![
                &row.action_id,
                &row.msg_id,
                &row.cli_msg_id,
                &row.icon,
                &row.uid,
                row.removed,
                row.ts,
            ])
            .map_err(|e| format!("hợp nhất reaction_actions: {e}"))?;
        }
    }

    // 10. local_files (remap local_path into target media_restore_root when rel_path is safe)
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO local_files (
                    file_key, thread_id, msg_id, kind, file_name, local_path,
                    size_bytes, downloaded_at, last_accessed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.local_files {
            let resolved_path = match (media_restore_root, row.rel_path.as_deref()) {
                (Some(root), Some(rel)) => match sanitize_backup_rel_path(rel) {
                    Ok(safe_rel) => root.join(safe_rel).to_string_lossy().into_owned(),
                    Err(_) => row.local_path.clone(),
                },
                _ => row.local_path.clone(),
            };
            stmt.execute(params![
                &row.file_key,
                &row.thread_id,
                &row.msg_id,
                &row.kind,
                &row.file_name,
                resolved_path,
                row.size_bytes,
                row.downloaded_at,
                row.last_accessed_at,
            ])
            .map_err(|e| format!("hợp nhất local_files: {e}"))?;
        }
    }

    // 11. deleted_tombstones
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO deleted_tombstones (tomb_key, deleted_at) VALUES (?1, ?2)",
            )
            .map_err(|e| e.to_string())?;
        for (tomb_key, deleted_at) in &snap.deleted_tombstones {
            stmt.execute(params![tomb_key, deleted_at])
                .map_err(|e| format!("hợp nhất deleted_tombstones: {e}"))?;
        }
    }

    // 12. Safe settings only (defense-in-depth re-filter on restore)
    {
        let mut stmt = tx
            .prepare_cached("INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)")
            .map_err(|e| e.to_string())?;
        for (key, value) in &snap.settings {
            if is_safe_setting_key(key) {
                stmt.execute(params![key, value])
                    .map_err(|e| format!("hợp nhất settings: {e}"))?;
            }
        }
    }

    // 13. work_folders: INSERT OR IGNORE
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO work_folders (
                    id, name, color_key, sort_order, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.work_folders {
            let id = row.id.trim();
            let name = row.name.trim();
            if id.is_empty() || name.is_empty() {
                continue;
            }
            let color = if row.color_key.trim().is_empty() {
                "pine"
            } else {
                row.color_key.trim()
            };
            stmt.execute(params![id, name, color, row.sort_order, row.created_at_ms])
                .map_err(|e| format!("hợp nhất work_folders: {e}"))?;
        }
    }

    // 14. work_thread_meta: keep whichever has newer updated_at_ms
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO work_thread_meta (
                    thread_id, triage, folder_id, snooze_until_ms, private_note,
                    tags_json, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(thread_id) DO UPDATE SET
                    triage = excluded.triage,
                    folder_id = excluded.folder_id,
                    snooze_until_ms = excluded.snooze_until_ms,
                    private_note = excluded.private_note,
                    tags_json = excluded.tags_json,
                    updated_at_ms = excluded.updated_at_ms
                 WHERE excluded.updated_at_ms > work_thread_meta.updated_at_ms",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.work_thread_meta {
            let tid = row.thread_id.trim();
            if tid.is_empty() {
                continue;
            }
            let triage = crate::work::WorkTriageState::from_str(&row.triage).as_str();
            let tags_json = if row.tags_json.trim().is_empty() {
                "[]"
            } else {
                row.tags_json.as_str()
            };
            stmt.execute(params![
                tid,
                triage,
                &row.folder_id,
                row.snooze_until_ms,
                &row.private_note,
                tags_json,
                row.updated_at_ms,
            ])
            .map_err(|e| format!("hợp nhất work_thread_meta: {e}"))?;
        }
    }

    // 15. work_tasks: keep whichever has newer updated_at_ms
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO work_tasks (
                    id, thread_id, thread_name, msg_id, msg_ts, msg_preview,
                    title, priority, due_at_ms, done, created_at_ms, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    thread_id = excluded.thread_id,
                    thread_name = excluded.thread_name,
                    msg_id = excluded.msg_id,
                    msg_ts = excluded.msg_ts,
                    msg_preview = excluded.msg_preview,
                    title = excluded.title,
                    priority = excluded.priority,
                    due_at_ms = excluded.due_at_ms,
                    done = excluded.done,
                    updated_at_ms = excluded.updated_at_ms
                 WHERE excluded.updated_at_ms > work_tasks.updated_at_ms",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.work_tasks {
            let id = row.id.trim();
            let title = row.title.trim();
            if id.is_empty() || title.is_empty() {
                continue;
            }
            stmt.execute(params![
                id,
                &row.thread_id,
                &row.thread_name,
                &row.msg_id,
                row.msg_ts,
                &row.msg_preview,
                title,
                row.priority,
                row.due_at_ms,
                i64::from(row.done),
                row.created_at_ms,
                row.updated_at_ms,
            ])
            .map_err(|e| format!("hợp nhất work_tasks: {e}"))?;
        }
    }

    // 16. work_bookmarks: INSERT OR IGNORE
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO work_bookmarks (
                    id, thread_id, msg_id, msg_ts, sender_name, preview, note, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .map_err(|e| e.to_string())?;
        for row in &snap.work_bookmarks {
            let id = row.id.trim();
            let tid = row.thread_id.trim();
            if id.is_empty() || tid.is_empty() {
                continue;
            }
            stmt.execute(params![
                id,
                tid,
                &row.msg_id,
                row.msg_ts,
                &row.sender_name,
                &row.preview,
                &row.note,
                row.created_at_ms,
            ])
            .map_err(|e| format!("hợp nhất work_bookmarks: {e}"))?;
        }
    }

    tx.commit()
        .map_err(|e| format!("lưu transaction khôi phục thất bại: {e}"))?;

    db.refresh_runtime_caches_from_conn(&conn);
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Inspects the 84-byte `.zalux-backup` header without running Argon2id.
///
/// Verifies magic bytes, format version, Argon2 parameter bounds, and compares the
/// authenticated `owner_uid_tag` in constant time against `expected_owner_uid`.
pub fn inspect_backup_header(path: &Path, expected_owner_uid: &str) -> Result<BackupHeaderInfo, String> {
    let md = fs::metadata(path).map_err(|e| format!("Không đọc được tệp sao lưu: {e}"))?;
    let file_size_bytes = md.len();
    if file_size_bytes < HEADER_LEN as u64 {
        return Err("Tệp sao lưu quá nhỏ hoặc không đúng định dạng".to_string());
    }
    let mut file = File::open(path).map_err(|e| format!("Không mở được tệp sao lưu: {e}"))?;
    let mut raw = [0u8; HEADER_LEN];
    file.read_exact(&mut raw)
        .map_err(|e| format!("Không đọc được tiêu đề bản sao lưu: {e}"))?;
    let parsed = parse_header(raw)?;
    let expected_tag = compute_owner_uid_tag(&parsed.salt, expected_owner_uid);
    let matches_owner =
        !expected_owner_uid.trim().is_empty() && ct_eq(&parsed.owner_uid_tag, &expected_tag);

    Ok(BackupHeaderInfo {
        version: parsed.version,
        include_images: (parsed.flags & FLAG_IMAGES) != 0,
        include_videos: (parsed.flags & FLAG_VIDEOS) != 0,
        include_documents: (parsed.flags & FLAG_DOCUMENTS) != 0,
        matches_owner,
        file_size_bytes,
    })
}

/// Creates a zero-knowledge AES-256-GCM + Argon2id encrypted `.zalux-backup` archive.
pub fn create_backup(
    db: &Db,
    media_root: Option<&Path>,
    owner_uid: &str,
    password: &str,
    opts: &BackupOptions,
    dest: &Path,
) -> Result<BackupSummary, String> {
    create_backup_with_params(db, media_root, owner_uid, password, opts, dest, PROD_ARGON2)
}

fn create_backup_with_params(
    db: &Db,
    media_root: Option<&Path>,
    owner_uid: &str,
    password: &str,
    opts: &BackupOptions,
    dest: &Path,
    argon2_params: Argon2Params,
) -> Result<BackupSummary, String> {
    let clean_uid = owner_uid.trim();
    if clean_uid.is_empty() {
        return Err("Thiếu mã tài khoản Zalo (owner_uid)".to_string());
    }
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(format!(
            "Mật khẩu sao lưu phải có ít nhất {MIN_PASSWORD_LEN} ký tự"
        ));
    }

    let excluded: HashSet<&str> = opts
        .excluded_thread_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    let snapshot = read_db_snapshot(db, media_root, &excluded)?;
    let snapshot_json = serde_json::to_vec(&snapshot)
        .map_err(|e| format!("Tuần tự hoá dữ liệu sao lưu thất bại: {e}"))?;

    let media_entries = match media_root {
        Some(root) => collect_media_entries(root, opts, &excluded)?,
        None => Vec::new(),
    };

    let mut flags: u16 = 0;
    if opts.include_images {
        flags |= FLAG_IMAGES;
    }
    if opts.include_videos {
        flags |= FLAG_VIDEOS;
    }
    if opts.include_documents {
        flags |= FLAG_DOCUMENTS;
    }

    let salt = crate::vault::random_bytes::<16>()?;
    let base_nonce = crate::vault::random_bytes::<12>()?;
    let owner_uid_tag = compute_owner_uid_tag(&salt, clean_uid);
    let header_raw = encode_header(flags, argon2_params, &salt, &base_nonce, &owner_uid_tag);

    let mut key = derive_backup_key(password, &salt, argon2_params)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Khởi tạo AES-256-GCM thất bại: {e}"))?;
    zero_bytes(&mut key);

    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không tạo được thư mục đích: {e}"))?;
    }

    let tmp_path = sibling_temp_path(dest);
    let mut tmp_guard = TempFileGuard::new(tmp_path.clone());
    let file = create_private_file(&tmp_path)
        .map_err(|e| format!("Không tạo được tệp sao lưu tạm: {e}"))?;
    let mut writer = BufWriter::with_capacity(STREAM_COPY_BUF_SIZE, file);
    writer
        .write_all(&header_raw)
        .map_err(|e| format!("Ghi tiêu đề bản sao lưu thất bại: {e}"))?;

    let enc_writer = ChunkedEncryptWriter::new(
        writer,
        cipher,
        header_raw,
        base_nonce,
        clean_uid.to_string(),
    );
    let mut gz = GzEncoder::new(enc_writer, Compression::default());

    // 1. Write DB snapshot framed entry
    gz.write_all(&[ENTRY_DB_SNAPSHOT])
        .map_err(|e| format!("Ghi khối dữ liệu DB thất bại: {e}"))?;
    gz.write_all(&(snapshot_json.len() as u64).to_be_bytes())
        .map_err(|e| format!("Ghi độ dài DB thất bại: {e}"))?;
    gz.write_all(&snapshot_json)
        .map_err(|e| format!("Nén dữ liệu DB thất bại: {e}"))?;

    // 2. Stream optional media file entries
    let mut copy_buf = vec![0u8; STREAM_COPY_BUF_SIZE];
    let mut media_count = 0usize;
    for (rel_str, file_path, expected_len) in &media_entries {
        let rel_bytes = rel_str.as_bytes();
        if rel_bytes.len() > MAX_REL_PATH_BYTES {
            continue;
        }
        let mut src = match File::open(file_path) {
            Ok(f) => f,
            Err(_) => continue,
        };
        let actual_len = src.metadata().map(|m| m.len()).unwrap_or(*expected_len);

        gz.write_all(&[ENTRY_MEDIA_FILE])
            .map_err(|e| format!("Ghi tiêu đề media thất bại: {e}"))?;
        gz.write_all(&(rel_bytes.len() as u32).to_be_bytes())
            .map_err(|e| format!("Ghi độ dài đường dẫn media thất bại: {e}"))?;
        gz.write_all(rel_bytes)
            .map_err(|e| format!("Ghi đường dẫn media thất bại: {e}"))?;
        gz.write_all(&actual_len.to_be_bytes())
            .map_err(|e| format!("Ghi độ dài tệp media thất bại: {e}"))?;

        let mut remaining = actual_len;
        while remaining > 0 {
            let want = (remaining as usize).min(copy_buf.len());
            let n = src
                .read(&mut copy_buf[..want])
                .map_err(|e| format!("Đọc tệp media thất bại: {e}"))?;
            if n == 0 {
                return Err(format!(
                    "Tệp media thay đổi kích thước trong khi sao lưu: {rel_str}"
                ));
            }
            gz.write_all(&copy_buf[..n])
                .map_err(|e| format!("Nén tệp media thất bại: {e}"))?;
            remaining -= n as u64;
        }
        media_count += 1;
    }

    // 3. Explicit archive end marker
    gz.write_all(&[ENTRY_END_OF_ARCHIVE])
        .map_err(|e| format!("Ghi dấu kết thúc sao lưu thất bại: {e}"))?;

    let enc_writer = gz
        .finish()
        .map_err(|e| format!("Hoàn tất nén gzip thất bại: {e}"))?;
    let mut writer = enc_writer
        .finish()
        .map_err(|e| format!("Hoàn tất mã hoá khối cuối thất bại: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("Xả bộ đệm ghi tệp thất bại: {e}"))?;
    let file = writer
        .into_inner()
        .map_err(|e| format!("Hoàn tất tệp sao lưu thất bại: {e}"))?;
    file.sync_all()
        .map_err(|e| format!("Đồng bộ tệp sao lưu xuống ổ đĩa thất bại: {e}"))?;
    drop(file);

    crate::vault::set_file_mode_0600(&tmp_path);
    replace_file_atomically(&tmp_path, dest)
        .map_err(|e| format!("Lưu tệp sao lưu đích thất bại: {e}"))?;
    tmp_guard.disarm();
    crate::vault::set_file_mode_0600(dest);

    let total_bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    Ok(BackupSummary {
        conversations: snapshot.conversations.len(),
        messages: snapshot.messages.len(),
        todos: snapshot.local_todos.len(),
        drafts: snapshot.thread_drafts.len(),
        media_files: media_count,
        total_bytes,
    })
}

/// Decrypts, authenticates, and merges a `.zalux-backup` archive into the target account DB
/// and optional media directory.
pub fn restore_backup(
    db: &Db,
    media_restore_root: Option<&Path>,
    owner_uid: &str,
    password: &str,
    src: &Path,
) -> Result<RestoreReport, String> {
    let clean_uid = owner_uid.trim();
    if clean_uid.is_empty() {
        return Err("Thiếu mã tài khoản Zalo (owner_uid)".to_string());
    }
    if password.is_empty() {
        return Err("Vui lòng nhập mật khẩu giải mã bản sao lưu".to_string());
    }

    let file = File::open(src).map_err(|e| format!("Không mở được tệp sao lưu: {e}"))?;
    let mut reader = BufReader::with_capacity(STREAM_COPY_BUF_SIZE, file);

    let mut raw_header = [0u8; HEADER_LEN];
    reader
        .read_exact(&mut raw_header)
        .map_err(|_| "Tệp sao lưu quá ngắn hoặc bị hỏng tiêu đề".to_string())?;
    let header = parse_header(raw_header)?;

    let expected_tag = compute_owner_uid_tag(&header.salt, clean_uid);
    if !ct_eq(&header.owner_uid_tag, &expected_tag) {
        return Err("Bản sao lưu này thuộc tài khoản Zalo khác".to_string());
    }

    let mut key = derive_backup_key(password, &header.salt, header.argon2)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Khởi tạo AES-256-GCM thất bại: {e}"))?;
    zero_bytes(&mut key);

    let dec_reader = ChunkedDecryptReader::new(
        reader,
        cipher,
        header.raw,
        header.base_nonce,
        clean_uid.to_string(),
    );
    let mut gz = GzDecoder::new(dec_reader);

    let mut snapshot: Option<BackupDbSnapshot> = None;
    let mut staged_guard: Option<StagingDirGuard> = None;
    let mut staged_files: Vec<(PathBuf, PathBuf, u64)> = Vec::new();
    let mut media_skipped_no_root: usize = 0;
    let mut copy_buf = vec![0u8; STREAM_COPY_BUF_SIZE];

    loop {
        let mut kind = [0u8; 1];
        gz.read_exact(&mut kind)
            .map_err(|e| format!("Đọc khối kho sao lưu thất bại: {e}"))?;

        match kind[0] {
            ENTRY_END_OF_ARCHIVE => {
                break;
            }
            ENTRY_DB_SNAPSHOT => {
                if snapshot.is_some() {
                    return Err("Bản sao lưu chứa nhiều hơn một ảnh chụp CSDL".to_string());
                }
                let mut len_buf = [0u8; 8];
                gz.read_exact(&mut len_buf)
                    .map_err(|e| format!("Đọc độ dài ảnh chụp CSDL thất bại: {e}"))?;
                let payload_len = u64::from_be_bytes(len_buf);
                if payload_len == 0 || payload_len > MAX_DB_SNAPSHOT_BYTES {
                    return Err("Kích thước ảnh chụp CSDL không hợp lệ".to_string());
                }
                let mut payload = vec![0u8; payload_len as usize];
                gz.read_exact(&mut payload)
                    .map_err(|e| format!("Đọc dữ liệu ảnh chụp CSDL thất bại: {e}"))?;
                let parsed: BackupDbSnapshot = serde_json::from_slice(&payload)
                    .map_err(|e| format!("Giải mã JSON CSDL thất bại: {e}"))?;
                snapshot = Some(parsed);
            }
            ENTRY_MEDIA_FILE => {
                let mut path_len_buf = [0u8; 4];
                gz.read_exact(&mut path_len_buf)
                    .map_err(|e| format!("Đọc độ dài đường dẫn media thất bại: {e}"))?;
                let path_len = u32::from_be_bytes(path_len_buf) as usize;
                if path_len == 0 || path_len > MAX_REL_PATH_BYTES {
                    return Err("Độ dài đường dẫn media trong bản sao lưu không hợp lệ".to_string());
                }
                let mut rel_bytes = vec![0u8; path_len];
                gz.read_exact(&mut rel_bytes)
                    .map_err(|e| format!("Đọc đường dẫn media thất bại: {e}"))?;
                let rel_str = std::str::from_utf8(&rel_bytes)
                    .map_err(|_| "Đường dẫn media không phải UTF-8 hợp lệ".to_string())?;
                let safe_rel = sanitize_backup_rel_path(rel_str)?;

                let mut file_len_buf = [0u8; 8];
                gz.read_exact(&mut file_len_buf)
                    .map_err(|e| format!("Đọc kích thước tệp media thất bại: {e}"))?;
                let file_len = u64::from_be_bytes(file_len_buf);

                if let Some(root) = media_restore_root {
                    if staged_guard.is_none() {
                        fs::create_dir_all(root).map_err(|e| {
                            format!("Không tạo được thư mục khôi phục media: {e}")
                        })?;
                        let stage_dir = root.join(format!(".zalux-restore-{}", next_unique_suffix()));
                        fs::create_dir_all(&stage_dir).map_err(|e| {
                            format!("Không tạo được thư mục tạm khôi phục: {e}")
                        })?;
                        staged_guard = Some(StagingDirGuard { path: stage_dir });
                    }
                    let stage_root = &staged_guard.as_ref().unwrap().path;
                    let stage_file_path = stage_root.join(format!("item-{}", staged_files.len()));
                    let mut out_file = create_private_file(&stage_file_path)
                        .map_err(|e| format!("Không tạo được tệp tạm khôi phục: {e}"))?;

                    let mut remaining = file_len;
                    while remaining > 0 {
                        let want = (remaining as usize).min(copy_buf.len());
                        let n = gz
                            .read(&mut copy_buf[..want])
                            .map_err(|e| format!("Giải nén tệp media thất bại: {e}"))?;
                        if n == 0 {
                            return Err("Tệp sao lưu bị cắt cụt giữa tệp media".to_string());
                        }
                        out_file
                            .write_all(&copy_buf[..n])
                            .map_err(|e| format!("Ghi tệp tạm khôi phục thất bại: {e}"))?;
                        remaining -= n as u64;
                    }
                    out_file
                        .flush()
                        .map_err(|e| format!("Xả bộ đệm tệp tạm thất bại: {e}"))?;
                    staged_files.push((stage_file_path, safe_rel, file_len));
                } else {
                    // Drain and verify bytes even when caller opted out of media extraction.
                    let mut remaining = file_len;
                    while remaining > 0 {
                        let want = (remaining as usize).min(copy_buf.len());
                        let n = gz
                            .read(&mut copy_buf[..want])
                            .map_err(|e| format!("Giải nén tệp media thất bại: {e}"))?;
                        if n == 0 {
                            return Err("Tệp sao lưu bị cắt cụt giữa tệp media".to_string());
                        }
                        remaining -= n as u64;
                    }
                    media_skipped_no_root += 1;
                }
            }
            other => {
                return Err(format!("Loại mục không xác định trong bản sao lưu: {other}"));
            }
        }
    }

    // Verify gzip CRC32/ISIZE trailer and confirm zero trailing uncompressed bytes.
    let mut extra_plain = [0u8; 1];
    let extra_n = gz
        .read(&mut extra_plain)
        .map_err(|e| format!("Kiểm tra toàn vẹn luồng nén gzip thất bại: {e}"))?;
    if extra_n != 0 {
        return Err("Phát hiện dữ liệu thừa sau dấu kết thúc bản sao lưu".to_string());
    }

    // Verify AEAD final chunk flag and zero trailing bytes in the encrypted container.
    let mut dec_reader = gz.into_inner();
    dec_reader.verify_eof()?;

    let snap = snapshot
        .ok_or_else(|| "Bản sao lưu không chứa ảnh chụp cơ sở dữ liệu".to_string())?;

    // Full cryptographic & archive verification has succeeded — now commit DB merge & media files.
    let mut report = RestoreReport {
        media_files_skipped: media_skipped_no_root,
        ..RestoreReport::default()
    };
    merge_db_snapshot(db, &snap, media_restore_root, &mut report)?;

    if let Some(root) = media_restore_root {
        for (stage_path, safe_rel, expected_len) in staged_files {
            ensure_no_symlink_components(root, &safe_rel)?;
            let dest_path = root.join(&safe_rel);
            if let Ok(md) = fs::symlink_metadata(&dest_path) {
                if md.file_type().is_symlink() {
                    return Err("Từ chối ghi đè tệp qua symlink".to_string());
                }
                if md.is_file() && md.len() == expected_len {
                    report.media_files_skipped += 1;
                    continue;
                }
            }
            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Không tạo được thư mục media đích: {e}"))?;
            }
            replace_file_atomically(&stage_path, &dest_path)
                .map_err(|e| format!("Không thể hoàn tất tệp media khôi phục: {e}"))?;
            report.media_files_restored += 1;
        }
    }

    drop(staged_guard);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::drafts::PersistedDraft;
    use crate::db::outbox::OutboxRecord;

    const TEST_ARGON2: Argon2Params = Argon2Params {
        m_cost: 1024,
        t_cost: 1,
        p_cost: 1,
    };

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "zalux-backup-test-{tag}-{}",
                next_unique_suffix()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed_conversation(db: &Db, id: &str, name: &str, last_ts: i64, last_text: &str) {
        let conn = db.conn.lock().expect("lock db");
        conn.execute(
            "INSERT INTO conversations (id, name, conv_type, last_ts, last_text, updated_at)
             VALUES (?1, ?2, 'user', ?3, ?4, ?3)",
            params![id, name, last_ts, last_text],
        )
        .expect("insert conversation");
    }

    fn seed_todo(db: &Db, id: &str, content: &str, thread_id: &str) {
        let conn = db.conn.lock().expect("lock db");
        conn.execute(
            "INSERT INTO local_todos (id, content, done, thread_id, due_ms, created_at)
             VALUES (?1, ?2, 0, ?3, 0, 1000)",
            params![id, content, thread_id],
        )
        .expect("insert todo");
    }

    #[test]
    fn backup_restore_roundtrip_db_and_media() {
        let dir = TestDir::new("roundtrip");
        let src_db_dir = dir.0.join("src-db");
        let dst_db_dir = dir.0.join("dst-db");
        let src_media = dir.0.join("src-media");
        let dst_media = dir.0.join("dst-media");
        let archive = dir.0.join("out.zalux-backup");
        fs::create_dir_all(src_media.join("thread-1")).expect("media dir");

        let db_src = Db::open(&src_db_dir).expect("open src db");
        seed_conversation(&db_src, "thread-1", "Nguyễn Minh Anh", 2_000, "Báo cáo quý 4");
        db_src.cache_message(
            "thread-1",
            "them",
            "Nguyễn Minh Anh",
            "Chào bạn, đã gửi báo cáo tiếng Việt có dấu rồi nhé",
            1_500,
            Some("mid-1001"),
            Some("cid-1001"),
            "webchat",
            "",
        );
        db_src.cache_message(
            "thread-1",
            "me",
            "Me",
            "Cảm ơn nhiều, mình đã nhận được tài liệu",
            2_000,
            Some("mid-1002"),
            Some("cid-1002"),
            "webchat",
            "",
        );
        seed_todo(&db_src, "todo-1", "Duyệt báo cáo tuần", "thread-1");
        db_src
            .upsert_draft(&PersistedDraft {
                thread_id: "thread-1".into(),
                text: "Nháp trả lời sáng mai".into(),
                attachments_json: "[]".into(),
                fmt_json: "{}".into(),
                rich_styles_json: None,
                reply_to_json: None,
                updated_at: 3_000,
            })
            .expect("upsert draft");

        let img_bytes = b"fake-png-binary-content-0123456789";
        let doc_bytes = b"PDF document payload";
        let vid_bytes = b"MP4 video payload";
        fs::write(src_media.join("thread-1/photo.png"), img_bytes).expect("write img");
        fs::write(src_media.join("thread-1/report.pdf"), doc_bytes).expect("write doc");
        fs::write(src_media.join("thread-1/clip.mp4"), vid_bytes).expect("write vid");
        // Sensitive file accidentally sitting in media dir must never be archived.
        fs::write(src_media.join("session.json"), b"{\"secret_key\":\"nope\"}")
            .expect("write session");

        let opts = BackupOptions {
            include_images: true,
            include_videos: false,
            include_documents: true,
            excluded_thread_ids: Vec::new(),
        };
        let summary = create_backup_with_params(
            &db_src,
            Some(&src_media),
            "1638179590741156401",
            "CorrectHorseBattery1!",
            &opts,
            &archive,
            TEST_ARGON2,
        )
        .expect("create backup");
        assert_eq!(summary.conversations, 1);
        assert_eq!(summary.messages, 2);
        assert_eq!(summary.todos, 1);
        assert_eq!(summary.drafts, 1);
        assert_eq!(summary.media_files, 2); // photo.png + report.pdf (mp4 & session.json excluded)
        assert!(summary.total_bytes > HEADER_LEN as u64);

        let info = inspect_backup_header(&archive, "1638179590741156401").expect("inspect");
        assert_eq!(info.version, BACKUP_VERSION);
        assert!(info.include_images);
        assert!(!info.include_videos);
        assert!(info.include_documents);
        assert!(info.matches_owner);

        let db_dst = Db::open(&dst_db_dir).expect("open dst db");
        let report = restore_backup(
            &db_dst,
            Some(&dst_media),
            "1638179590741156401",
            "CorrectHorseBattery1!",
            &archive,
        )
        .expect("restore backup");
        assert_eq!(report.conversations_merged, 1);
        assert_eq!(report.messages_inserted, 2);
        assert_eq!(report.todos_merged, 1);
        assert_eq!(report.drafts_merged, 1);
        assert_eq!(report.media_files_restored, 2);
        assert_eq!(report.media_files_skipped, 0);

        // Verify restored files match byte-for-byte and excluded files were not created.
        assert_eq!(
            fs::read(dst_media.join("thread-1/photo.png")).expect("read restored img"),
            img_bytes
        );
        assert_eq!(
            fs::read(dst_media.join("thread-1/report.pdf")).expect("read restored doc"),
            doc_bytes
        );
        assert!(!dst_media.join("thread-1/clip.mp4").exists());
        assert!(!dst_media.join("session.json").exists());

        // Verify drafts and Vietnamese FTS5 search work immediately after restore.
        let restored_drafts = db_dst.load_all_drafts().expect("load drafts");
        assert_eq!(restored_drafts.len(), 1);
        assert_eq!(restored_drafts[0].text, "Nháp trả lời sáng mai");

        let hits = db_dst
            .search_messages(None, "bao cao tieng viet", 10)
            .expect("fts5 search");
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("báo cáo tiếng Việt")
        );
    }

    #[test]
    fn restore_merge_preserves_newer_messages_and_deduplicates() {
        let dir = TestDir::new("merge");
        let old_dir = dir.0.join("old-db");
        let new_dir = dir.0.join("new-db");
        let archive = dir.0.join("older.zalux-backup");

        let db_old = Db::open(&old_dir).expect("open old db");
        seed_conversation(&db_old, "t1", "An", 2_000, "Tin cu 2");
        db_old.cache_message("t1", "them", "An", "Tin cu 1", 1_000, Some("m1"), None, "webchat", "");
        db_old.cache_message("t1", "me", "Me", "Tin cu 2", 2_000, Some("m2"), None, "webchat", "");
        db_old
            .upsert_draft(&PersistedDraft {
                thread_id: "t1".into(),
                text: "Old draft".into(),
                attachments_json: "[]".into(),
                fmt_json: "{}".into(),
                rich_styles_json: None,
                reply_to_json: None,
                updated_at: 1_000,
            })
            .expect("old draft");
        db_old
            .upsert_outbox_item(&OutboxRecord {
                local_id: "outbox-1".into(),
                client_id: 99,
                thread_id: "t1".into(),
                kind: "text".into(),
                payload_json: r#"{"text":"unsent"}"#.into(),
                status: "pending".into(),
                last_error: None,
                created_at_ms: 2_500,
                auto_retry_until_ms: 999_999,
            })
            .expect("old outbox");

        create_backup_with_params(
            &db_old,
            None,
            "uid-merge",
            "StrongPass#2026",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create old backup");

        // Target DB already has overlapping m2 + a newer m3 + newer conversation preview + newer draft.
        let db_new = Db::open(&new_dir).expect("open new db");
        seed_conversation(&db_new, "t1", "An", 5_000, "Tin moi nhat");
        db_new.cache_message("t1", "me", "Me", "Tin cu 2", 2_000, Some("m2"), None, "webchat", "");
        db_new.cache_message("t1", "them", "An", "Tin moi nhat", 5_000, Some("m3"), None, "webchat", "");
        db_new
            .upsert_draft(&PersistedDraft {
                thread_id: "t1".into(),
                text: "Newer draft kept".into(),
                attachments_json: "[]".into(),
                fmt_json: "{}".into(),
                rich_styles_json: None,
                reply_to_json: None,
                updated_at: 9_000,
            })
            .expect("new draft");

        let report = restore_backup(&db_new, None, "uid-merge", "StrongPass#2026", &archive)
            .expect("restore merge");
        assert_eq!(report.messages_inserted, 1); // only m1 inserted; m2 deduplicated; m3 preserved
        assert_eq!(report.conversations_merged, 0); // target last_ts 5000 > backup last_ts 2000
        assert_eq!(report.drafts_merged, 0); // target draft updated_at 9000 > backup 1000
        assert_eq!(report.outbox_merged, 1);
        assert_eq!(db_new.message_count(), 3);

        // Conversation preview must still hold the newer timestamp/text.
        let (last_ts, last_text): (i64, String) = db_new
            .with_bg_read(|c| {
                c.query_row(
                    "SELECT last_ts, last_text FROM conversations WHERE id = 't1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .expect("read conv")
            })
            .expect("bg read");
        assert_eq!(last_ts, 5_000);
        assert_eq!(last_text, "Tin moi nhat");

        // Draft must still be the newer draft.
        let drafts = db_new.load_all_drafts().expect("drafts");
        assert_eq!(drafts[0].text, "Newer draft kept");

        // Restored outbox row MUST be forced to failed + auto_retry_until_ms = 0.
        let outbox = db_new.load_all_outbox().expect("outbox");
        assert_eq!(outbox.len(), 1);
        assert_eq!(outbox[0].status, "failed");
        assert_eq!(outbox[0].auto_retry_until_ms, 0);

        // Running restore a second time must insert zero duplicates.
        let report2 = restore_backup(&db_new, None, "uid-merge", "StrongPass#2026", &archive)
            .expect("second restore");
        assert_eq!(report2.messages_inserted, 0);
        assert_eq!(report2.outbox_merged, 0);
        assert_eq!(db_new.message_count(), 3);
    }

    #[test]
    fn restore_rejects_wrong_owner_uid_header_and_aad() {
        let dir = TestDir::new("wrong-owner");
        let src_dir = dir.0.join("src");
        let dst_dir = dir.0.join("dst");
        let archive = dir.0.join("owner-a.zalux-backup");

        let db_src = Db::open(&src_dir).expect("open src");
        db_src.cache_message("t1", "me", "Me", "Private note", 1_000, Some("m1"), None, "webchat", "");
        create_backup_with_params(
            &db_src,
            None,
            "uid-account-A",
            "MySecretPass123",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create backup");

        // 1. Header check flags mismatch immediately.
        let info = inspect_backup_header(&archive, "uid-account-B").expect("inspect");
        assert!(!info.matches_owner);

        // 2. Restore rejects wrong owner before Argon2id.
        let db_dst = Db::open(&dst_dir).expect("open dst");
        let err = restore_backup(&db_dst, None, "uid-account-B", "MySecretPass123", &archive)
            .expect_err("must reject wrong owner");
        assert!(err.contains("tài khoản Zalo khác"));
        assert_eq!(db_dst.message_count(), 0);

        // 3. Even if an attacker forges owner_uid_tag in the header to match uid-account-B,
        //    AES-256-GCM AAD verification MUST still reject decryption.
        let mut forged = fs::read(&archive).expect("read archive");
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&forged[24..40]);
        let forged_tag = compute_owner_uid_tag(&salt, "uid-account-B");
        forged[52..84].copy_from_slice(&forged_tag);
        let forged_path = dir.0.join("forged.zalux-backup");
        fs::write(&forged_path, &forged).expect("write forged");

        let forged_info = inspect_backup_header(&forged_path, "uid-account-B").expect("inspect");
        assert!(forged_info.matches_owner);

        let aead_err =
            restore_backup(&db_dst, None, "uid-account-B", "MySecretPass123", &forged_path)
                .expect_err("AAD must reject forged header owner_uid_tag");
        assert!(!aead_err.is_empty());
        assert_eq!(db_dst.message_count(), 0);
    }

    #[test]
    fn restore_rejects_wrong_password() {
        let dir = TestDir::new("wrong-pass");
        let src_dir = dir.0.join("src");
        let dst_dir = dir.0.join("dst");
        let archive = dir.0.join("pass.zalux-backup");

        let db_src = Db::open(&src_dir).expect("open src");
        db_src.cache_message("t1", "me", "Me", "Top secret", 1_000, Some("m1"), None, "webchat", "");
        create_backup_with_params(
            &db_src,
            None,
            "uid-pass",
            "RightPassword99",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create backup");

        let db_dst = Db::open(&dst_dir).expect("open dst");
        let res = restore_backup(&db_dst, None, "uid-pass", "WrongPassword99", &archive);
        assert!(res.is_err());
        assert_eq!(db_dst.message_count(), 0);
    }

    #[test]
    fn restore_rejects_tampered_ciphertext_and_truncation() {
        let dir = TestDir::new("tamper");
        let src_dir = dir.0.join("src");
        let dst_dir = dir.0.join("dst");
        let archive = dir.0.join("good.zalux-backup");

        let db_src = Db::open(&src_dir).expect("open src");
        db_src.cache_message("t1", "me", "Me", "Important data", 1_000, Some("m1"), None, "webchat", "");
        create_backup_with_params(
            &db_src,
            None,
            "uid-tamper",
            "TamperProof#1",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create backup");

        let raw = fs::read(&archive).expect("read");
        let db_dst = Db::open(&dst_dir).expect("open dst");

        // 1. Flip a byte inside ciphertext.
        let mut flipped = raw.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        let flipped_path = dir.0.join("flipped.zalux-backup");
        fs::write(&flipped_path, &flipped).expect("write flipped");
        assert!(
            restore_backup(&db_dst, None, "uid-tamper", "TamperProof#1", &flipped_path).is_err()
        );

        // 2. Truncate final bytes.
        let trunc_path = dir.0.join("truncated.zalux-backup");
        fs::write(&trunc_path, &raw[..raw.len() - 10]).expect("write truncated");
        assert!(
            restore_backup(&db_dst, None, "uid-tamper", "TamperProof#1", &trunc_path).is_err()
        );

        // 3. Append trailing garbage byte after valid final chunk.
        let mut trailing = raw.clone();
        trailing.push(0xAA);
        let trailing_path = dir.0.join("trailing.zalux-backup");
        fs::write(&trailing_path, &trailing).expect("write trailing");
        assert!(
            restore_backup(&db_dst, None, "uid-tamper", "TamperProof#1", &trailing_path).is_err()
        );

        assert_eq!(db_dst.message_count(), 0);
    }

    #[test]
    fn sanitize_backup_rel_path_rejects_traversal() {
        for bad in [
            "",
            "../x",
            "..",
            ".",
            "/abs",
            "/abs/file.png",
            "\\abs\\file.png",
            "a/../../b",
            "a\\..\\..\\b",
            "C:\\x",
            "C:foo/bar",
            "dir/file\0name.png",
            "dir//file.png",
            "./file.png",
            "file.png:ads",
        ] {
            assert!(
                sanitize_backup_rel_path(bad).is_err(),
                "expected traversal rejection for {bad:?}"
            );
        }

        let ok = sanitize_backup_rel_path("thread_123/sub/anh-dep.png").expect("valid path");
        assert_eq!(ok, PathBuf::from("thread_123").join("sub").join("anh-dep.png"));
    }

    #[test]
    fn backup_excludes_secrets_and_sensitive_settings() {
        assert!(!is_safe_setting_key("pin_hash"));
        assert!(!is_safe_setting_key("session_token"));
        assert!(!is_safe_setting_key("app_lock_secret"));
        assert!(!is_safe_setting_key("cookie_store"));
        assert!(!is_safe_setting_key("master_key"));
        assert!(!is_safe_setting_key("backup_password"));
        assert!(!is_safe_setting_key("oauth_credential"));
        assert!(!is_safe_setting_key("auth_header"));
        assert!(is_safe_setting_key("theme"));
        assert!(is_safe_setting_key("ui_density"));

        let dir = TestDir::new("secrets");
        let src_dir = dir.0.join("src");
        let dst_dir = dir.0.join("dst");
        let archive = dir.0.join("clean.zalux-backup");

        let db_src = Db::open(&src_dir).expect("open src");
        {
            let conn = db_src.conn.lock().expect("lock src");
            for (k, v) in [
                ("pin_hash", "argon2id$secret"),
                ("session_token", "tok_live_12345"),
                ("app_lock_secret", "super_secret"),
                ("user_cookie", "zpw_sek=xyz"),
                ("ui_accent_pref", "emerald"),
                ("sidebar_compact", "1"),
            ] {
                conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                    params![k, v],
                )
                .expect("insert setting");
            }
        }

        create_backup_with_params(
            &db_src,
            None,
            "uid-secrets",
            "CleanExport#2026",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create backup");

        let db_dst = Db::open(&dst_dir).expect("open dst");
        restore_backup(&db_dst, None, "uid-secrets", "CleanExport#2026", &archive)
            .expect("restore");

        let dst_settings: std::collections::HashMap<String, String> = db_dst
            .with_bg_read(|c| {
                let mut stmt = c.prepare("SELECT key, value FROM settings").expect("prep");
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .expect("query")
                    .filter_map(Result::ok)
                    .collect()
            })
            .expect("read settings");

        assert!(!dst_settings.contains_key("pin_hash"));
        assert!(!dst_settings.contains_key("session_token"));
        assert!(!dst_settings.contains_key("app_lock_secret"));
        assert!(!dst_settings.contains_key("user_cookie"));
        assert_eq!(dst_settings.get("ui_accent_pref").map(String::as_str), Some("emerald"));
        assert_eq!(dst_settings.get("sidebar_compact").map(String::as_str), Some("1"));
    }

    #[test]
    fn work_os_backup_roundtrip_smart_merge_and_legacy_json_compat() {
        use crate::work::{WorkBookmark, WorkFolder, WorkTask, WorkThreadMeta};

        // 1. Legacy backup JSON without Work OS fields must deserialize cleanly.
        let legacy_json = r#"{
            "schema_version": 1,
            "conversations": [],
            "messages": [],
            "user_names": [],
            "conv_msg_status": [],
            "local_todos": [],
            "thread_drafts": [],
            "outbox": [],
            "sync_watermarks": [],
            "reaction_actions": [],
            "local_files": [],
            "deleted_tombstones": [],
            "settings": []
        }"#;
        let legacy: BackupDbSnapshot =
            serde_json::from_str(legacy_json).expect("legacy snapshot without work_* fields");
        assert!(legacy.work_folders.is_empty());
        assert!(legacy.work_thread_meta.is_empty());
        assert!(legacy.work_tasks.is_empty());
        assert!(legacy.work_bookmarks.is_empty());

        // 2. Round-trip + newest-wins smart merge for Work OS tables.
        let dir = TestDir::new("work-os-merge");
        let src_dir = dir.0.join("src");
        let dst_dir = dir.0.join("dst");
        let archive = dir.0.join("work.zalux-backup");

        let db_src = Db::open(&src_dir).expect("open src");
        let _ = db_src.load_work_snapshot(1_000).expect("seed src");
        db_src
            .upsert_work_folder(&WorkFolder {
                id: "partners".into(),
                name: "Đối tác".into(),
                color_key: "amber".into(),
                sort_order: 5,
                created_at_ms: 1_500,
            })
            .expect("src folder");
        db_src
            .upsert_work_thread_meta(&WorkThreadMeta {
                thread_id: "t_old".into(),
                triage: "needs_reply".into(),
                folder_id: Some("partners".into()),
                snooze_until_ms: None,
                private_note: "Ghi chú cũ từ backup".into(),
                tags_json: "[]".into(),
                updated_at_ms: 2_000,
            })
            .expect("src meta old");
        db_src
            .upsert_work_thread_meta(&WorkThreadMeta {
                thread_id: "t_newer_in_backup".into(),
                triage: "waiting".into(),
                folder_id: Some("clients".into()),
                snooze_until_ms: Some(90_000),
                private_note: "Bản mới hơn trong backup".into(),
                tags_json: r#"["vip"]"#.into(),
                updated_at_ms: 8_000,
            })
            .expect("src meta newer");
        db_src
            .upsert_work_task(&WorkTask {
                id: "wt-keep-target".into(),
                thread_id: "t_old".into(),
                thread_name: "Khách A".into(),
                msg_id: "m1".into(),
                msg_ts: 1_000,
                msg_preview: "Preview".into(),
                title: "Bản cũ trong backup".into(),
                priority: 0,
                due_at_ms: None,
                done: false,
                created_at_ms: 1_000,
                updated_at_ms: 2_000,
            })
            .expect("src task old");
        db_src
            .upsert_work_task(&WorkTask {
                id: "wt-from-backup".into(),
                thread_id: "t_newer_in_backup".into(),
                thread_name: "Khách B".into(),
                msg_id: "m2".into(),
                msg_ts: 2_000,
                msg_preview: "Hợp đồng".into(),
                title: "Gửi hợp đồng bản mềm".into(),
                priority: 2,
                due_at_ms: Some(50_000),
                done: true,
                created_at_ms: 2_000,
                updated_at_ms: 7_000,
            })
            .expect("src task new");
        db_src
            .upsert_work_bookmark(&WorkBookmark {
                id: "wb-1".into(),
                thread_id: "t_old".into(),
                msg_id: "m1".into(),
                msg_ts: 1_000,
                sender_name: "Minh".into(),
                preview: "Thông tin xuất hoá đơn".into(),
                note: "MST".into(),
                created_at_ms: 2_500,
            })
            .expect("src bm");

        create_backup_with_params(
            &db_src,
            None,
            "uid-work",
            "WorkPass#2026",
            &BackupOptions::default(),
            &archive,
            TEST_ARGON2,
        )
        .expect("create work backup");

        // Target DB has newer t_old meta and newer wt-keep-target task, plus older t_newer_in_backup meta.
        let db_dst = Db::open(&dst_dir).expect("open dst");
        let _ = db_dst.load_work_snapshot(1_000).expect("seed dst");
        db_dst
            .upsert_work_thread_meta(&WorkThreadMeta {
                thread_id: "t_old".into(),
                triage: "done".into(),
                folder_id: Some("vip".into()),
                snooze_until_ms: None,
                private_note: "Ghi chú mới hơn trên máy đích".into(),
                tags_json: "[]".into(),
                updated_at_ms: 9_000,
            })
            .expect("dst meta newer");
        db_dst
            .upsert_work_thread_meta(&WorkThreadMeta {
                thread_id: "t_newer_in_backup".into(),
                triage: "none".into(),
                folder_id: None,
                snooze_until_ms: None,
                private_note: "Ghi chú cũ trên máy đích".into(),
                tags_json: "[]".into(),
                updated_at_ms: 1_000,
            })
            .expect("dst meta older");
        db_dst
            .upsert_work_task(&WorkTask {
                id: "wt-keep-target".into(),
                thread_id: "t_old".into(),
                thread_name: "Khách A".into(),
                msg_id: "m1".into(),
                msg_ts: 1_000,
                msg_preview: "Preview".into(),
                title: "Bản mới trên máy đích".into(),
                priority: 1,
                due_at_ms: None,
                done: true,
                created_at_ms: 1_000,
                updated_at_ms: 9_500,
            })
            .expect("dst task newer");

        restore_backup(&db_dst, None, "uid-work", "WorkPass#2026", &archive)
            .expect("restore work backup");

        let snap = db_dst.load_work_snapshot(10_000).expect("load merged snapshot");
        assert!(snap.folders.iter().any(|f| f.id == "partners" && f.name == "Đối tác"));
        let m_old = snap.meta.iter().find(|m| m.thread_id == "t_old").expect("m_old");
        assert_eq!(m_old.private_note, "Ghi chú mới hơn trên máy đích");
        assert_eq!(m_old.triage, "done");

        let m_new = snap
            .meta
            .iter()
            .find(|m| m.thread_id == "t_newer_in_backup")
            .expect("m_new");
        assert_eq!(m_new.private_note, "Bản mới hơn trong backup");
        assert_eq!(m_new.triage, "waiting");
        assert_eq!(m_new.snooze_until_ms, Some(90_000));

        let t_keep = snap.tasks.iter().find(|t| t.id == "wt-keep-target").expect("t_keep");
        assert_eq!(t_keep.title, "Bản mới trên máy đích");
        assert!(t_keep.done);

        let t_added = snap.tasks.iter().find(|t| t.id == "wt-from-backup").expect("t_added");
        assert_eq!(t_added.title, "Gửi hợp đồng bản mềm");
        assert_eq!(t_added.priority, 2);

        assert_eq!(snap.bookmarks.len(), 1);
        assert_eq!(snap.bookmarks[0].id, "wb-1");
    }
}
