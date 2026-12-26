# Zalux (`zalux-r` v1.5.0) Master Upgrade Plan

> **Repository:** `/Users/loveminsu/.gemini/antigravity/scratch/zalux-r`
> **Goal:** Execute an end-to-end upgrade covering critical UX safety & flow bugs, persistent SQLCipher drafts/outbox + connection visibility, 120Hz performance & state hygiene, UI/UX design-system polish, productivity features (Command Palette, Chat `/snippets`, Chat Export), Multi-Profile Sandbox (up to 3 isolated accounts), and Zero-Knowledge Encrypted Backup/Restore (`.zalux-backup`).
> **Constraints:** 100% Pure Rust + GPUI; zero blocking I/O on GPUI UI thread; `session_gen`/`owner_uid` guards on all async writes; cross-platform (`linux`/`windows`/`macos`) `#[cfg]` discipline; zero emoji anywhere in UI/code/copy; strict privacy & anti-abuse boundaries (`MAX_PROFILES = 3`, zero secrets in backups).

---

## Mandatory Verification Gate (After Every Milestone)
```bash
cargo check
cargo test
cargo test -p zalo-app
cargo clippy --bin zalux-r -- -D clippy::correctness -D clippy::let_underscore_future
```

---

## Milestone 1 — Safety, Layered `Escape` Stack & OCR Edit Preservation
1. **Contacts destructive confirmation (`src/ui/contacts.rs`, `src/ui/modals.rs`):**
   - Extend `confirm_thread_act` in `modals.rs` to handle `"block_friend"` and `"unfriend"`.
   - Route `fmenu-block` and `fmenu-unfriend` in `contacts.rs:1659-1682` through `confirm_thread_act` instead of immediate server calls.
2. **Storage modal deletion confirmation (`src/ui/storage_modal.rs`):**
   - Add `confirm_clear: bool` to `StorageModalView` (reset on selection/tab change), show clear inline confirmation bar with item count + bytes + `Huỷ` / `Xác nhận xoá` before `clear_selected(cx)`.
   - Offload `std::fs::create_dir_all` at `L990` onto `crate::app::spawn_bg`.
3. **Layered `Escape` stack (`src/ui/mod.rs`, `src/app/store.rs`, `src/ui/contact_manager.rs`, `src/ui/storage_modal.rs`, `src/ui/settings.rs`):**
   - `SettingsModalView::handle_escape`: dismiss `self.hotkey_conflict` before closing Settings.
   - `ContactManagerModalView::handle_escape`: block Escape when `progress` is running (`!p.finished`) and show reminder toast; dismiss inner confirm before closing.
   - `StorageModalView::handle_escape`: dismiss `confirm_clear` first before closing modal.
   - `AppStore::dismiss_topmost_overlay(&mut self) -> bool`: dismiss strictly one topmost layer per Escape press (menus -> confirm/sub-dialogs -> primary modals -> lightbox -> select_mode); do not stop `playing_voice_url` when Escape closed a menu/modal.
4. **OCR Popup edit preservation (`src/ui/ocr_popup.rs`, `src/ui/screenshot_editor/mod.rs`):**
   - Add `OcrPopupState::current_text(&self, cx: &App) -> String` reading `textarea.read(cx).value()` (fallback to `res.full_text`).
   - Use `current_text` in both "Chép hết" and "Chèn vào chat".
5. **Tests:** Unit tests for `dismiss_topmost_overlay` precedence, `OcrPopupState::current_text` fallback/value behavior, and `ContactManager` running-queue guard.

## Milestone 2 — Persistent SQLCipher Drafts, Unified Outbox & Network Status Banner
1. **SQLCipher `thread_drafts` (`crates/zalo-app/src/db/drafts.rs`):**
   - Table `thread_drafts (thread_id TEXT PRIMARY KEY, text TEXT NOT NULL, attachments_json TEXT NOT NULL, fmt_json TEXT NOT NULL, rich_styles_json TEXT, reply_to_json TEXT, updated_at INTEGER NOT NULL)`.
   - `load_all_drafts`, `upsert_draft`, `delete_draft`, `clear_all_drafts` + unit tests.
2. **SQLCipher `outbox` (`crates/zalo-app/src/db/outbox.rs`):**
   - Table `outbox (local_id TEXT PRIMARY KEY, client_id INTEGER NOT NULL, thread_id TEXT NOT NULL, kind TEXT NOT NULL, payload_json TEXT NOT NULL, status TEXT NOT NULL, last_error TEXT, created_at_ms INTEGER NOT NULL, auto_retry_until_ms INTEGER NOT NULL)`.
   - `load_outbox_for_thread`, `load_all_outbox`, `upsert_outbox_item`, `mark_outbox_failed`, `delete_outbox_item`, `mark_in_flight_failed_on_boot` + unit tests.
3. **Realtime Connection State (`crates/zalo-app/src/live.rs`, `src/app/types.rs`, `src/app/store.rs`, `src/app/events.rs`):**
   - Emit `ws_connecting` and `ws_disconnected { retry_in_secs }` from `live.rs` loop alongside `ws_reconnected`.
   - Track `ConnectionState` (`Connected`, `Connecting`, `Disconnected { retry_in_secs }`) in `AppStore`; render subtle non-shifting status bar in `chat.rs` using `Palette` tokens.
4. **Outbox Coordinator (`src/app/outbox_actions.rs`, `src/app/chat_actions.rs`, `src/app/media_actions.rs`, `src/ui/bubbles.rs`):**
   - Persist `thread_drafts` debounced off UI thread via `spawn_bg` (`spawn_blocking`) with `session_gen`/`owner_uid` guards; hydrate on login.
   - Persist text, attachment (image/file), and sticker sends to `outbox`; fix `settle_text_send` so failures ALWAYS update `outbox` + `AppStore.outbox_by_thread` even after switching threads.
   - Smart auto-retry on `ws_reconnected`: auto-retry ONLY in-session items with `now_ms <= auto_retry_until_ms` (3-minute window); stale/post-restart items stay `Failed` for manual Retry or Discard. Validate local attachment path exists on disk before retrying.
   - Show Retry + Discard controls on ALL failed outgoing bubbles (`bubbles.rs`), not only `retry_text`.
5. **Tests:** DB roundtrip tests (`drafts.rs`, `outbox.rs`), smart-window retry eligibility & restart-stays-failed unit tests.

## Milestone 3 — Chat Scroll, Search, Mobile Shortcuts, Cloud Exit & Unified Hotkeys
1. **Chat scroll & overlay clearance (`src/ui/chat.rs`):**
   - Fix `prev_first_msg_id` key mismatch (`L441` vs `L650`) so prepending older messages preserves anchor.
   - Fix `ScrollChatToIndex` to resolve target directly from `self.cached_entries` (accounting for `GroupGreeting`/`LoadOlder`) and center target cleanly.
   - Compute dynamic `TopPad` height accounting for active `pinned_bar`, `search_bar`, and network status banner.
   - Align `chat-srch-prev` / `chat-srch-next` chevron button deltas with keyboard Up/Down.
2. **Navigation & Unified Hotkey Dispatch (`src/ui/mod.rs`, `src/main.rs`, `src/ui/rail.rs`, `src/ui/sidebar.rs`):**
   - Fix `Cmd/Ctrl+K` and `Cmd/Ctrl+Shift+F` on `< 900px` mobile mode to exit active chat via `mobile_back_to_list(cx)` and emit `AppEvent::FocusGlobalSearch` (even when `search_open` is already true).
   - Fix `rail-tab-chat` click when `cloud_active == true` to exit Cloud back to Messages list.
   - Unify `AppQuit` (double-press confirmation) and `OpenSettings` (consistent toggle) across `main.rs` and `mod.rs` Hotkey Studio, removing hardcoded `ctrl/cmd+shift+p` conflict.
   - Add `Cmd/Ctrl+1..4` tab switching, `Alt+Up/Down` thread switching, and auto-scroll for `search_cursor` in `sidebar.rs`.

## Milestone 4 — 120Hz Performance, State Hygiene & Render-Path Optimization
1. **Bubble hover isolation & pre-parsed metadata (`src/ui/bubbles.rs`, `src/ui/chat.rs`, `src/api.rs`):**
   - Move `hovered_msg_idx` out of global `AppStore` into a dedicated `Entity<ChatHoverState>` observed only by `ChatPaneView` (and lightbox rail) to eliminate full-app re-render storms on mouse hover.
   - Pre-parse/cache `decor_class`, `quote_checked`, `voice_duration_ms`, and `voice_waveform` on `Message` ingestion so visible bubbles stop reparsing `m.raw` JSON 2-6x per 120Hz frame.
2. **Observer gating & clone elimination (`src/ui/settings.rs`, `src/ui/info.rs`, `src/ui/picker.rs`, `src/ui/contacts.rs`, `src/ui/modals.rs`, `src/ui/composer.rs`, `src/ui/chat.rs`, `src/ui/lightbox.rs`):**
   - Gate `cx.observe(&store)` notifications when Settings/Info/Picker/Modals are closed or Contacts tab is inactive.
   - Gate `ComposerView` `group_members`/`user_aliases` cloning behind `is_group && draft.contains('@')`.
   - Remove render-time `store.update` mutations in `LightboxView::render`.
   - Fix `chat.rs` tail splice to splice only newly appended tail entries rather than `0..old_len`.
3. **Offload blocking DB/raster & batch event pump (`src/api.rs`, `src/app/events.rs`, `src/ui/screenshot_editor/mod.rs`):**
   - Replace `is_thread_muted_in_db` full-table scan with targeted single-row query via `spawn_blocking`; offload `save_lightbox_window_bounds` to `spawn_blocking`.
   - Coalesce burst events inside `start_event_pump` (`events.rs`) in a single `cx.update` drain loop and remove redundant double-hop unbounded channel.
   - Cache & debounce blur preview rasterization off UI thread in `screenshot_editor/mod.rs`.

## Milestone 5 — UI/UX Polish, Design System Parity & Keyboard/Composer Ergonomics
1. **Design tokens & Palette caching (`src/ui/theme.rs`, `src/ui/mod.rs`, `src/ui/app_lock.rs`, `src/ui/rail.rs`, `src/ui/mobile_dock.rs`, `src/ui/sidebar_edge.rs`, `src/ui/call_window.rs`, `src/ui/active_call_window.rs`):**
   - Cache `Palette` per `(theme, oled_dark, primary_rgb)` and add missing semantic tokens (`danger_soft`, `danger_border`, `amber_soft`, `amber_border`, `online_dot`, `scrim`, `dock_bg`, `dock_border`, `stage_bg`, `stage_surface`, `stage_text`).
   - Track `oled_dark` and `ui_font` in `RootShell` theme sync.
   - Replace hardcoded hex/hexa bypasses in `app_lock.rs`, `rail.rs`, `mobile_dock.rs`, `call_window.rs`, `active_call_window.rs` with `Palette` tokens.
2. **`DESIGN_PHILOSOPHY.md` compliance:**
   - Align `MobileDockView` tab order (`0, 1, 2, 4`), icons, labels, subtle Trash badge, Cloud shortcut, and bottom sync-strip clearance with `DesktopRail`.
   - Replace raw `−/+` steppers in `render_sidebar_config_popup` and 4-button `seg_btn` auto-lock in `render_privacy_tab` with `SteppedSlider`; add `FocusHandle` + keyboard arrow/Home/End & `reduce_motion` support to `SteppedSlider`.
   - Remove infinite `.repeat()` loops in `rail.rs`, `app_lock.rs`, `call_window.rs` and respect `cx.reduce_motion()`.
   - Shorten `"Âm thanh & Cuộc gọi"` tab label to `"Âm thanh"` and demote UI Display Scale below daily preferences in `General`.
3. **Composer, Menus, Voice, Calls, Modals & Login ergonomics:**
   - Cursor-aware `@mention` and `:shortcode` triggers in `composer.rs`; `Escape` cancels active `reply_to`.
   - Promote Reply, Pin, Recall, Delete to top level in right-click `menu::menu_items` (`menu.rs`).
   - Add voice playback speed toggle (`1x` / `1.5x` / `2x`) and click-to-seek waveform in `bubbles.rs`.
   - Auto-focus primary inputs on modal open in `modals.rs`.
   - Add keyboard shortcuts (`M`, `V`, `Esc`) in call windows + clickable quick-reply toggle in `call_window.rs`.
   - Add Light/Dark theme switch and `R` refresh shortcut to `login.rs`.

## Milestone 6 — Multi-Profile Sandbox (2-3 Accounts), Command Palette, Chat `/snippets` & Chat Export
1. **Multi-Profile Sandbox (`crates/zalo-app/src/profile.rs`, `crates/zalo-app/src/vault.rs`, `crates/zalo-app/src/session.rs`, `src/system/single_instance.rs`, `src/system/tray.rs`, `src/main.rs`, `src/ui/profile.rs`, `src/ui/login.rs`, `src/ui/settings.rs`):**
   - `ProfileRegistry` in `base_data_dir()/profiles.json` with hard cap `MAX_PROFILES = 3`.
   - CLI `--profile <id>`: `"default"` preserves legacy `base_data_dir()`; non-default uses `base_data_dir()/profiles/<id>`, namespaced OS Keyring entries, and namespaced `single_instance` socket/mutex (`zalux-r-<id>.sock`).
   - `activate_or_spawn_profile(id)` raises existing window if running or launches `current_exe() --profile <id>`.
   - Cross-process media-device lock file coordination (`media_device.lock`) to prevent mic/cam conflicts.
   - UI in Tray menu, Profile modal, Login screen, and Settings -> Hệ thống to view, switch/open, create (up to 3), rename, or delete secondary profiles; secondary windows show profile label in title.
2. **Command Palette Modal (`src/ui/command_palette.rs`, `src/ui/mod.rs`):**
   - Upgrade `Cmd/Ctrl+K` into a dedicated fuzzy-search Command Palette modal for switching threads (with unread badges) and executing commands (Theme toggle, Lock App, Open Settings, Switch/Add Account, Backup/Restore, Export Chat, Create Poll/Reminder).
3. **Chat Quick Replies `/snippet` (`src/ui/composer.rs`, `src/system/window_state.rs`, `src/ui/settings.rs`):**
   - Add `chat_snippets: Vec<ChatSnippet>` (`shortcut`, `content`) persisted in `ShellSettings`.
   - Typing `/` at start of composer opens filterable snippet popup (Up/Down/Tab/Enter inserts template); manage snippets inside `SettingsTab::QuickReply` alongside Call-Decline quick replies.
4. **Chat Export (`crates/zalo-app/src/export.rs`, `src/app/chat_actions.rs`, `src/ui/info.rs`):**
   - Export full conversation from SQLCipher `read_conn` on `spawn_blocking` to `.txt`, `.json`, or `.html` via native file picker.

## Milestone 7 — Encrypted Backup & Restore (`.zalux-backup` Zero-Knowledge) + Final Verification
1. **Zero-Knowledge Encrypted Backup Engine (`crates/zalo-app/src/backup.rs`):**
   - Container `ZLUXBKP1`: authenticated header (`magic`, `version`, `salt`, `argon2_params`, `base_nonce`, `owner_uid_tag`), Argon2id key derivation, chunked 1 MiB gzip + AES-256-GCM streaming with `owner_uid` bound in AAD.
   - Exports safe SQLCipher tables (`conversations`, `messages`, `user_names`, `conv_msg_status`, `local_todos`, `thread_drafts`, `outbox`, `sync_watermarks`, `reaction_actions`, `local_files`, `deleted_tombstones`, filtered safe `settings`) + optional Images / Videos / Documents.
   - Strictly excludes `session.json`, cookies, App Lock PIN, and master key.
   - Restore enforces exact logged-in `owner_uid` match, decrypts on Tokio `spawn_blocking`, performs deduplicating merge into target SQLCipher DB + path-safe media restore + FTS5 re-index, returning `RestoreReport`.
2. **Backup & Restore UI (`src/ui/backup_modal.rs`, `src/ui/settings.rs`, `src/app/backup_actions.rs`):**
   - Accessible from Settings -> Hệ thống and Command Palette.
   - Two tabs: **Sao lưu** (scope checkboxes, password + confirm + strength feedback, save picker, progress) and **Khôi phục** (file picker, account match check, password, progress, merge summary).
3. **Comprehensive Tests & Full Verification Gate:**
   - Unit tests for backup/restore roundtrip, dedupe merge, wrong `owner_uid`, wrong password, tamper detection, path traversal, and zero secrets.
   - Full `cargo check`, `cargo test`, `cargo test -p zalo-app`, `cargo test -p zalo-core`, `cargo clippy --bin zalux-r -- -D clippy::correctness -D clippy::let_underscore_future`, zero-emoji scan, and release/dev build verification.
