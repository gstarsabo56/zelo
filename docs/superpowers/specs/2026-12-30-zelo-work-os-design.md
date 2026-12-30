# Zelo Work OS — Architectural Redesign & Work Productivity Spec

Date: 2026-12-30
Status: Approved by user ("Hướng A + Phần 1 chốt làm đi")
Target Repo: `/Users/loveminsu/.gemini/antigravity/scratch/zalux-r` (`feat/zalux-r-upgrade`)

## 1. Objective & Design Taste

Eliminate the legacy Zalux / Zalo PC visual silhouette (left 56px vertical icon rail + 3 glued columns + blue zigzag chat bubbles on wallpaper) and transform Zelo into a distinct, work-first desktop messaging OS for people running daily client, operations, and project workflows on Zalo.

```text
Domain:           Enterprise / Work Messaging OS (Zelo Work OS)
Audience & tone:  Knowledge workers, sales/CSKH, ops, and leads using Zalo 8+ hrs/day — calm, decisive, high-signal
Mood:             Architectural — flat matte paper/slate surfaces separated by spatial canvas gutters
Motion depth:     Subtle feedback (140-180ms transitions; strictly honoring cx.reduce_motion())
Layout family:    No-Rail Floating-Pane Canvas (8px gutters, 12px radii, 1px hairline frames):
                  [Work Sidebar 288px] + [Primary Stage: Chat / Tasks Hub / Contacts]
                  + optional [Split Chat Pane 44%] + optional [Work Dossier 320px]
Reference anchor: Arc Browser floating canvas + Linear workspace sidebar + Slack/Linear document message feed
```

## 2. Visual System & Signature Palette (`src/ui/theme.rs`)

### Named Palette Tokens (Zero Zalo Blue, Zero `#000`/`#fff`)
- **Light ("Warm Architectural Paper"):**
  - `canvas`: `#ECEAE4` (outer window background making panes float)
  - `surface` / `bg`: `#FAF9F6` (primary floating pane surface)
  - `surface2` / `bg2`: `#F3F1EB` (elevated group / sidebar hover / composer surface)
  - `pane_border`: `#DDD9CE` (1px hairline border around every floating pane)
  - `text`: `#18181B` | `muted`: `#63615A`
  - `accent` (**Deep Pine**): `#0F766E` (`accent2`: `#115E59`)
- **Dark ("Obsidian Slate"):**
  - `canvas`: `#090B0E` (OLED: `#000000`)
  - `surface` / `bg`: `#12151B` (OLED: `#0A0C0F`)
  - `surface2` / `bg2`: `#181C24` (OLED: `#11141B`)
  - `pane_border`: `#242934` (OLED: `#1F242D`)
  - `text`: `#F1F3F5` | `muted`: `#8E95A3`
  - `accent` (**Bright Pine**): `#14B8A6` (`accent2`: `#2DD4BF`)
- **Semantic Work Statuses:**
  - Needs Reply: Amber (`#B45309` Light / `#F59E0B` Dark)
  - Waiting: Cool Slate (`#64748B` Light / `#94A3B8` Dark)
  - Overdue / Danger: Crimson (`#DC2626` Light / `#F87171` Dark)
  - Done / Active: Deep Pine (`#0F766E` Light / `#2DD4BF` Dark)

### One-Time Upgrade Migration (`ShellSettings`)
- Add `work_os_v2_migrated: bool` and `message_layout: String` (`"stream"` default, `"bubbles"` optional) to `ShellSettings` in `src/system/window_state.rs`.
- On startup, if `!work_os_v2_migrated`, reset legacy cyan/cobalt primary color to `""` (Deep Pine default), set `message_layout = "stream"`, disable chat wallpaper (`wallpaper = "none"`), and mark `work_os_v2_migrated = true` so returning users immediately see the new Work OS identity while keeping full customization in Settings.

## 3. SQLCipher Work Data Layer (`crates/zalo-app/src/work.rs`, `db.rs`, `backup.rs`)

All Work OS data is stored encrypted in the account's SQLCipher database and included in `.zelo-backup` export/smart-merge restore (with `#[serde(default)]` backwards compatibility).

### Tables
1. `work_folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, color_key TEXT NOT NULL DEFAULT 'pine', sort_order INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL DEFAULT 0)`
   - Seeded once per account with 4 defaults: `clients` ("Khách hàng", `pine`), `projects` ("Dự án", `indigo`), `internal` ("Nội bộ", `slate`), `vip` ("VIP", `amber`).
2. `work_thread_meta (thread_id TEXT PRIMARY KEY, triage TEXT NOT NULL DEFAULT 'none', folder_id TEXT, snooze_until_ms INTEGER, private_note TEXT NOT NULL DEFAULT '', tags_json TEXT NOT NULL DEFAULT '[]', updated_at_ms INTEGER NOT NULL DEFAULT 0)`
3. `work_tasks (id TEXT PRIMARY KEY, thread_id TEXT NOT NULL DEFAULT '', thread_name TEXT NOT NULL DEFAULT '', msg_id TEXT NOT NULL DEFAULT '', msg_ts INTEGER NOT NULL DEFAULT 0, msg_preview TEXT NOT NULL DEFAULT '', title TEXT NOT NULL, priority INTEGER NOT NULL DEFAULT 0, due_at_ms INTEGER, done INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL DEFAULT 0, updated_at_ms INTEGER NOT NULL DEFAULT 0)`
4. `work_bookmarks (id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, msg_id TEXT NOT NULL DEFAULT '', msg_ts INTEGER NOT NULL DEFAULT 0, sender_name TEXT NOT NULL DEFAULT '', preview TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', created_at_ms INTEGER NOT NULL DEFAULT 0)`

### Pure Business Logic (`zalo_app::work`)
- `WorkTriageState`: `None | NeedsReply | Waiting | Done`
- `effective_triage(unread: i64, muted: bool, is_cloud: bool, meta: Option<&WorkThreadMeta>, now_ms: i64) -> WorkTriageState`
- `is_snoozed_active(meta: Option<&WorkThreadMeta>, now_ms: i64) -> bool`
- `is_snooze_due(meta: Option<&WorkThreadMeta>, now_ms: i64) -> bool`
- `expand_template_variables(template: &str, recipient_name: &str, date_ddmmyyyy: &str, time_hhmm: &str) -> String`

## 4. Shell & Module Architecture

### 4.1 No-Rail Floating Panes Shell (`src/ui/mod.rs`)
- Remove desktop `rail::render_rail` and top `WorkspaceBarView`.
- Root window paints `pal.canvas` with `8px` outer padding and `8px` inter-pane gaps.
- Each pane wraps in a floating container: `rounded(px(12.0))`, `border_1().border_color(pal.pane_border)`, `bg(pal.surface)`, `overflow_hidden()`.
- On macOS, the Work Sidebar header reserves safe left clearance for window traffic lights (`pl(px(74.0))` on top drag strip) so panes rise all the way to `8px` below the window edge.
- Responsive thresholds:
  - `>= 1200px`: docked Work Sidebar + Primary Pane + optional Split Pane + optional Work Dossier (if both Split and Dossier are open below `1360px`, Dossier opens as clean overlay drawer so chat panes never crush).
  - `< 900px`: mobile single floating pane + existing mobile dock preserved cleanly.

### 4.2 Unified Work Sidebar (`src/ui/sidebar.rs`)
- Top Workspace Header: active account avatar + Multi-Profile Switcher popover (accounts 1-3, lock, theme toggle) + `Cmd+K` search pill + collapse toggle.
- Compact Work Triage Nav: `Tất cả`, `Cần phản hồi` (Amber live count), `Đang chờ`, `Đầu việc` (Tasks Hub + open/overdue count), `Hẹn nhắc` (Snoozed count).
- Collapsible `Thư mục công việc` section with `+` inline folder creator and 1-click filtering.
- Conversation list with squircle avatars, Work Folder chip, Triage status dot, open-task badge, and hover 1-click **Split-View** action button.
- Slim Utility Footer: `Danh bạ` | `Cloud` | `Sao lưu` | `Thiết lập`.

### 4.3 Work Stream Message Feed (`src/ui/bubbles.rs` + `src/ui/chat.rs`)
- Chat header gains inline Work Controls: **Triage selector** (`Cần phản hồi` / `Đang chờ` / `Hoàn tất`), **Folder selector**, **Snooze quick menu**, **Split-View toggle (`Cmd+\`)**, and **Work Dossier toggle (`Cmd+I`)**.
- Default `MessageLayout::WorkStream`: left-aligned editorial message rows (`max_w 760px`), 30px squircle avatar, sender name + `Bạn` badge + inline timestamp, whisper-subtle Pine tint on own messages, full compatibility with all Zalo media/file/voice/reply/reaction bodies via `render_bubble_body`.
- Hovering any message mounts a floating **Work Action Pill**: `+ Việc` (creates linked `WorkTask`), `Đánh dấu` (toggles `WorkBookmark`), `Trả lời`, `Phản ứng`, `...`.
- Setting toggle `"Luồng công việc | Bong bóng gọn"` preserved in Settings -> Chung.

### 4.4 Unified Work Tasks Hub (`src/ui/tasks_hub.rs`)
- Full center floating pane showing all `WorkTask` items across all conversations.
- Filter tabs: `Đang mở`, `Hôm nay & Quá hạn`, `Đã xong`, `Tất cả`.
- Inline quick-add form (title + priority + due preset: Hôm nay / Ngày mai / Tuần này / Không hạn).
- Grouped lists (`Quá hạn`, `Hôm nay`, `Sắp tới`, `Hoàn tất`) with checkbox completion, source thread pill, message snippet, and 1-click **Đi tới tin nhắn** jump.

### 4.5 Live Split-View (`src/ui/split_pane.rs`)
- Floating secondary chat pane bound to `store.split_thread_id` and `store.split_messages`.
- Live WebSocket event updates in `src/app/events.rs` update `split_messages` whenever an event matches `split_thread_id`.
- Includes Work Stream message rendering, 1-click `+ Việc`, **Trích dẫn sang khung chính (Quote to Primary)**, **Hoán đổi khung chính/phụ (Swap)**, and an inline GPUI `TextInput` quick-reply composer sending real messages directly to `split_thread_id`.

### 4.6 Work Dossier (`src/ui/info.rs`) & Variable Templates (`src/ui/composer.rs`)
- Tab 0 in `InfoPanelView` becomes **Công việc (Work Dossier)**:
  1. Triage segmented bar + Folder picker + Snooze quick presets (`+1 giờ`, `17:00 hôm nay`, `08:30 sáng mai`, `Bỏ hẹn`).
  2. Autosaved encrypted **Ghi chú riêng (Private Note)** per conversation.
  3. Thread-scoped **Đầu việc** with inline quick-add, checkbox toggle, and jump-to-message.
  4. **Tin đã đánh dấu cục bộ (Local Bookmarks)** with jump-to-message and remove.
- Composer upgrades `ChatSnippet` with `category` and variable expansion (`{ten}`, `{ngay}`, `{gio}`), plus a visual **Kho mẫu câu (Work Templates Drawer)** toggled from the composer toolbar.

## 5. Verification & Non-Negotiables
- Zero emoji anywhere in code, UI strings, comments, or commit messages.
- All pixel sizing in `src/ui/` via `crate::ui::zoom::px`; all colors from `Palette`.
- No thick colored one-sided borders on cards/alerts/callouts.
- Unit tests for `zalo_app::work` (triage inference, snooze due/resurface, template variable expansion), SQLCipher CRUD + backup merge round-trip, and UI state transitions (`cargo test`, `cargo test -p zalo-app`, `cargo clippy --bin zelo`).
- Full macOS release build + install to `/Applications/Zelo.app` + DMG update + Windows x64 CI (`gstarsabo56/zelo`) download into `dist/`.
