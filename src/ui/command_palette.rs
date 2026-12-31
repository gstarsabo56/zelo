//! Command Palette (`Cmd/Ctrl+K`) — quick switcher for conversations and app commands.
//!
//! - Uses `common::should_notify_gated` so the view performs zero work while closed.
//! - Uses `Palette` tokens and `zoom::px` exclusively; zero emoji anywhere.
//! - Prefix `>` filters Commands only; otherwise searches both Conversations and Commands
//!   with accent-insensitive Vietnamese folding, skipping locked hidden conversations.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, BoxShadow, Context, ElementId, Entity, FontWeight, KeyDownEvent, ScrollHandle,
    SharedString, Subscription, Window, div, point,
};
use gpui_component::input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use serde_json::json;

use crate::api;
use crate::app::{AppEvent, AppStore, chat_actions, profile_actions};
use crate::i18n::{Lang, t};
use crate::ui::common::{avatar_squircle, should_notify_gated, vertical_scrollbar_auto};
use crate::ui::icons::{IconKind, icon};
use crate::ui::sidebar::fold_vi_search;
use crate::ui::theme::{Palette, hexa, palette};
use crate::ui::zoom::px;

/// Action executed when selecting a Command Palette row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    SelectThread { thread_id: String },
    ToggleTheme,
    OpenSettings,
    LockApp,
    OpenCloud,
    ManageAccounts,
    LaunchProfile { profile_id: String, label: String },
    ExportChat(zalo_app::export::ExportFormat),
    OpenBackupModal,
    CreatePoll,
    CreateReminder,
    GlobalSearch,
    OpenTasksHub,
    ToggleSplitView,
    FilterNeedsReply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteCategory {
    Conversation,
    Command,
}

/// Pure searchable entry rendered inside the Command Palette list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    pub id: String,
    pub category: PaletteCategory,
    pub title: String,
    pub subtitle: String,
    pub keywords: String,
    pub avatar: String,
    pub unread: i64,
    pub is_group: bool,
    pub is_cloud: bool,
    pub action: PaletteAction,
}

/// Read-only snapshot of store state used to build and filter palette entries cleanly.
#[derive(Clone, Debug)]
pub struct PaletteContextSnapshot {
    pub lang: Lang,
    pub is_dark: bool,
    pub app_lock_enabled: bool,
    pub active_thread_id: Option<String>,
    pub active_is_group: bool,
    pub active_profile_id: String,
    pub profiles: Vec<zalo_app::profile::ProfileMeta>,
    pub threads: Vec<api::Thread>,
    pub unlocked_hidden: HashSet<String>,
    pub user_aliases: Arc<HashMap<String, String>>,
}

impl PaletteContextSnapshot {
    pub fn from_store(s: &AppStore) -> Self {
        let pal = palette(&s.shell_settings.theme);
        let active_is_group = s.active_thread().map(|t| t.group).unwrap_or(false);
        Self {
            lang: s.lang(),
            is_dark: pal.is_dark,
            app_lock_enabled: s.app_lock.enabled,
            active_thread_id: s.active.clone().filter(|t| !t.trim().is_empty()),
            active_is_group,
            active_profile_id: s.active_profile_id.clone(),
            profiles: s.profiles.clone(),
            threads: s.threads.clone(),
            unlocked_hidden: s.unlocked_hidden.clone(),
            user_aliases: s.user_aliases.clone(),
        }
    }
}

fn build_command_entries(ctx: &PaletteContextSnapshot) -> Vec<PaletteEntry> {
    let lang = ctx.lang;
    let mut cmds = Vec::new();

    // 1. Toggle Light / Dark Theme
    let theme_sub = if ctx.is_dark {
        t(lang, "Chuyển sang giao diện Sáng", "Switch to Light theme")
    } else {
        t(lang, "Chuyển sang giao diện Tối", "Switch to Dark theme")
    };
    cmds.push(PaletteEntry {
        id: "cmd-toggle-theme".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Đổi giao diện Sáng / Tối", "Toggle Light / Dark Theme").into(),
        subtitle: theme_sub.into(),
        keywords: "theme dark light sang toi giao dien appearance".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::ToggleTheme,
    });

    // 2. Open Settings
    cmds.push(PaletteEntry {
        id: "cmd-open-settings".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Mở Thiết lập", "Open Settings").into(),
        subtitle: t(lang, "Cấu hình chung, giao diện và phím tắt", "General, theme and shortcuts")
            .into(),
        keywords: "settings preferences thiet lap cai dat tuy chon".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::OpenSettings,
    });

    // 3. Lock App (only if app lock PIN is configured)
    if ctx.app_lock_enabled {
        cmds.push(PaletteEntry {
            id: "cmd-lock-app".into(),
            category: PaletteCategory::Command,
            title: t(lang, "Khoá ứng dụng", "Lock App").into(),
            subtitle: t(lang, "Khoá màn hình bằng mã PIN đã thiết lập", "Lock screen with your PIN")
                .into(),
            keywords: "lock pin security khoa ung dung bao mat".into(),
            avatar: String::new(),
            unread: 0,
            is_group: false,
            is_cloud: false,
            action: PaletteAction::LockApp,
        });
    }

    // 4. Open My Documents / Cloud
    cmds.push(PaletteEntry {
        id: "cmd-open-cloud".into(),
        category: PaletteCategory::Command,
        title: t(
            lang,
            "Mở Tài liệu của tôi (Cloud)",
            "Open My Documents (Cloud)",
        )
        .into(),
        subtitle: t(lang, "Chuyển nhanh sang Cloud của tôi", "Jump to My Documents chat").into(),
        keywords: "cloud my documents tai lieu cua toi truyen file".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: true,
        action: PaletteAction::OpenCloud,
    });

    // 5. Switch / Manage Accounts
    cmds.push(PaletteEntry {
        id: "cmd-manage-accounts".into(),
        category: PaletteCategory::Command,
        title: t(
            lang,
            "Quản lý tài khoản (Đa hồ sơ)",
            "Manage Accounts (Multi-Profile)",
        )
        .into(),
        subtitle: t(
            lang,
            "Mở Thiết lập -> Hệ thống để quản lý hồ sơ",
            "Open Settings -> System to manage profiles",
        )
        .into(),
        keywords: "account profile multi switch tai khoan ho so quan ly".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::ManageAccounts,
    });

    // 6. Launch another registered profile
    for p in &ctx.profiles {
        if p.id == ctx.active_profile_id || p.id.trim().is_empty() {
            continue;
        }
        let last_name = p.last_name.as_deref().unwrap_or("").trim();
        let last_avatar = p.last_avatar.as_deref().unwrap_or("").trim();
        let label = if !p.label.trim().is_empty() {
            p.label.trim().to_string()
        } else if !last_name.is_empty() {
            last_name.to_string()
        } else {
            p.id.clone()
        };
        let subtitle = if !last_name.is_empty() && last_name != label {
            last_name.to_string()
        } else {
            t(lang, "Mở cửa sổ hồ sơ độc lập", "Open isolated profile window").into()
        };
        cmds.push(PaletteEntry {
            id: format!("cmd-profile-{}", p.id),
            category: PaletteCategory::Command,
            title: format!("{}: {label}", t(lang, "Mở tài khoản", "Launch account")),
            subtitle,
            keywords: format!(
                "profile account launch switch tai khoan ho so {label} {last_name}"
            ),
            avatar: last_avatar.to_string(),
            unread: 0,
            is_group: false,
            is_cloud: false,
            action: PaletteAction::LaunchProfile {
                profile_id: p.id.clone(),
                label,
            },
        });
    }

    // 7. Export Active Chat as TXT / JSON / HTML
    if ctx.active_thread_id.is_some() {
        for fmt in [
            zalo_app::export::ExportFormat::Txt,
            zalo_app::export::ExportFormat::Json,
            zalo_app::export::ExportFormat::Html,
        ] {
            let lbl = fmt.label();
            cmds.push(PaletteEntry {
                id: format!("cmd-export-{}", fmt.extension()),
                category: PaletteCategory::Command,
                title: if lang.is_en() {
                    format!("Export Active Chat ({lbl})")
                } else {
                    format!("Xuất lịch sử chat ({lbl})")
                },
                subtitle: t(
                    lang,
                    "Lưu toàn bộ tin nhắn hội thoại đang mở ra tệp",
                    "Save active conversation messages to file",
                )
                .into(),
                keywords: format!(
                    "export history backup save xuat lich su chat {lbl} {}",
                    fmt.extension()
                ),
                avatar: String::new(),
                unread: 0,
                is_group: false,
                is_cloud: false,
                action: PaletteAction::ExportChat(fmt),
            });
        }
    }

    // 7b. Zero-Knowledge Encrypted Backup & Restore (.zelo-backup / .zalux-backup)
    cmds.push(PaletteEntry {
        id: "cmd-open-backup-modal".into(),
        category: PaletteCategory::Command,
        title: t(
            lang,
            "Sao lưu & Khôi phục dữ liệu (.zelo-backup)",
            "Encrypted Backup & Restore (.zelo-backup)",
        )
        .into(),
        subtitle: t(
            lang,
            "Sao lưu mã hoá AES-256-GCM + Argon2id hoặc khôi phục bản sao lưu",
            "Create or restore an AES-256-GCM + Argon2id encrypted backup",
        )
        .into(),
        keywords: "backup restore encrypted sao luu khoi phuc ma hoa zelo-backup zalux-backup archive".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::OpenBackupModal,
    });

    // 8. Create Poll (when active thread is a group)
    if ctx.active_thread_id.is_some() && ctx.active_is_group {
        cmds.push(PaletteEntry {
            id: "cmd-create-poll".into(),
            category: PaletteCategory::Command,
            title: t(lang, "Tạo bình chọn", "Create Poll").into(),
            subtitle: t(lang, "Tạo khảo sát nhanh trong nhóm hiện tại", "Start a poll in this group")
                .into(),
            keywords: "poll vote survey tao binh chon khao sat nhom".into(),
            avatar: String::new(),
            unread: 0,
            is_group: true,
            is_cloud: false,
            action: PaletteAction::CreatePoll,
        });
    }

    // 9. Create Reminder (when active thread exists)
    if ctx.active_thread_id.is_some() {
        cmds.push(PaletteEntry {
            id: "cmd-create-reminder".into(),
            category: PaletteCategory::Command,
            title: t(lang, "Tạo nhắc hẹn", "Create Reminder").into(),
            subtitle: t(lang, "Đặt lịch nhắc trong hội thoại đang mở", "Schedule a reminder here")
                .into(),
            keywords: "reminder schedule alarm tao nhac hen lich".into(),
            avatar: String::new(),
            unread: 0,
            is_group: false,
            is_cloud: false,
            action: PaletteAction::CreateReminder,
        });
    }

    // 10. Global Search
    cmds.push(PaletteEntry {
        id: "cmd-global-search".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Tìm kiếm tin nhắn toàn cục", "Global Message Search").into(),
        subtitle: t(
            lang,
            "Mở khung tìm kiếm toàn bộ hội thoại ở thanh bên",
            "Open full sidebar message search",
        )
        .into(),
        keywords: "search find global messages tim kiem tin nhan toan cuc".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::GlobalSearch,
    });

    // 11. Open Work Tasks Hub
    cmds.push(PaletteEntry {
        id: "cmd-open-tasks-hub".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Mở bảng Đầu việc & Nhắc lịch", "Open Tasks & Follow-ups Hub").into(),
        subtitle: t(
            lang,
            "Xem toàn bộ đầu việc quá hạn, hôm nay và sắp tới (Cmd+Shift+T)",
            "View all open, overdue and upcoming tasks (Cmd+Shift+T)",
        )
        .into(),
        keywords: "tasks todo work dau viec nhac lich follow up hub".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::OpenTasksHub,
    });

    // 12. Toggle Split-View
    cmds.push(PaletteEntry {
        id: "cmd-toggle-split-view".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Bật / tắt khung chat song song (Split-View)", "Toggle Split-View Chat").into(),
        subtitle: t(
            lang,
            "Mở đồng thời 2 cuộc hội thoại cạnh nhau (Cmd+\\)",
            "View and reply to 2 conversations side-by-side (Cmd+\\)",
        )
        .into(),
        keywords: "split view dual pane song song chia doi khung chat".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::ToggleSplitView,
    });

    // 13. Filter Needs Reply
    cmds.push(PaletteEntry {
        id: "cmd-filter-needs-reply".into(),
        category: PaletteCategory::Command,
        title: t(lang, "Lọc hội thoại Cần phản hồi", "Filter Needs Reply Inbox").into(),
        subtitle: t(
            lang,
            "Chỉ hiển thị các cuộc trò chuyện đang chờ bạn xử lý",
            "Show only conversations waiting on your reply",
        )
        .into(),
        keywords: "inbox triage needs reply can phan hoi chua tra loi".into(),
        avatar: String::new(),
        unread: 0,
        is_group: false,
        is_cloud: false,
        action: PaletteAction::FilterNeedsReply,
    });

    cmds
}

fn thread_display_name(t_item: &api::Thread, aliases: &HashMap<String, String>) -> (String, String) {
    let alias_map = aliases.get(&t_item.id).map(String::as_str).unwrap_or("").trim();
    let alias_inline = t_item.alias.trim();
    let alias = if !alias_map.is_empty() {
        alias_map
    } else {
        alias_inline
    };
    let base = t_item.name.trim();
    if !alias.is_empty() && alias != base {
        (alias.to_string(), base.to_string())
    } else if !base.is_empty() {
        (base.to_string(), String::new())
    } else {
        (t_item.id.clone(), String::new())
    }
}

/// Pure filter function for the Command Palette.
///
/// - Leading `>` restricts results to Commands only.
/// - Accent-insensitive Vietnamese matching via `fold_vi_search`.
/// - Locked hidden conversations (`t.hidden && !unlocked_hidden.contains(&t.id)`) are NEVER returned.
pub fn filter_palette_entries(query: &str, ctx: &PaletteContextSnapshot) -> Vec<PaletteEntry> {
    let trimmed = query.trim();
    let (commands_only, raw_q) = if let Some(rest) = trimmed.strip_prefix('>') {
        (true, rest.trim())
    } else {
        (false, trimmed)
    };
    let q = fold_vi_search(raw_q);
    let q_tokens: Vec<&str> = q.split_whitespace().filter(|tok| !tok.is_empty()).collect();

    let match_score = |title: &str, extra: &str| -> Option<u8> {
        if q_tokens.is_empty() {
            return Some(0);
        }
        let tf = fold_vi_search(title);
        let combined = format!("{tf} {}", fold_vi_search(extra));
        if !q_tokens.iter().all(|tok| combined.contains(tok)) {
            return None;
        }
        if tf.starts_with(&q) {
            Some(0)
        } else if tf.contains(&q) {
            Some(1)
        } else {
            Some(2)
        }
    };

    let mut ranked_threads: Vec<(u8, usize, PaletteEntry)> = Vec::new();
    if !commands_only {
        for (idx, th) in ctx.threads.iter().enumerate() {
            if th.id.trim().is_empty() {
                continue;
            }
            if th.hidden && !ctx.unlocked_hidden.contains(&th.id) {
                continue;
            }
            let (display, orig) = thread_display_name(th, &ctx.user_aliases);
            let kind_label = if th.cloud {
                t(ctx.lang, "Cloud của tôi", "My Documents")
            } else if th.group {
                t(ctx.lang, "Nhóm", "Group")
            } else {
                t(ctx.lang, "Trò chuyện", "Direct chat")
            };
            let subtitle = if !orig.is_empty() {
                format!("{kind_label} · {orig}")
            } else {
                kind_label.to_string()
            };
            let searchable_extra = format!("{orig} {} {}", th.alias, th.id);
            if let Some(score) = match_score(&display, &searchable_extra) {
                ranked_threads.push((
                    score,
                    idx,
                    PaletteEntry {
                        id: format!("thr-{}", th.id),
                        category: PaletteCategory::Conversation,
                        title: display,
                        subtitle,
                        keywords: searchable_extra,
                        avatar: th.avatar.clone(),
                        unread: th.unread,
                        is_group: th.group,
                        is_cloud: th.cloud,
                        action: PaletteAction::SelectThread {
                            thread_id: th.id.clone(),
                        },
                    },
                ));
            }
        }
        ranked_threads.sort_by_key(|(score, idx, _)| (*score, *idx));
        let max_threads = if q_tokens.is_empty() { 8 } else { 25 };
        ranked_threads.truncate(max_threads);
    }

    let commands = build_command_entries(ctx);
    let mut ranked_cmds: Vec<(u8, usize, PaletteEntry)> = Vec::new();
    for (idx, cmd) in commands.into_iter().enumerate() {
        let extra = format!("{} {}", cmd.subtitle, cmd.keywords);
        if let Some(score) = match_score(&cmd.title, &extra) {
            ranked_cmds.push((score, idx, cmd));
        }
    }
    ranked_cmds.sort_by_key(|(score, idx, _)| (*score, *idx));

    let mut out = Vec::with_capacity(ranked_threads.len() + ranked_cmds.len());
    if commands_only {
        out.extend(ranked_cmds.into_iter().map(|(_, _, e)| e));
    } else if q_tokens.is_empty() {
        out.extend(ranked_threads.into_iter().map(|(_, _, e)| e));
        out.extend(ranked_cmds.into_iter().map(|(_, _, e)| e));
    } else {
        let mut combined: Vec<(u8, u8, usize, PaletteEntry)> = Vec::new();
        for (score, idx, e) in ranked_threads {
            combined.push((score, 0, idx, e));
        }
        for (score, idx, e) in ranked_cmds {
            combined.push((score, 1, idx, e));
        }
        combined.sort_by_key(|(score, cat, idx, _)| (*score, *cat, *idx));
        out.extend(combined.into_iter().map(|(_, _, _, e)| e));
    }
    out
}

fn entry_icon(action: &PaletteAction, is_group: bool, is_cloud: bool) -> IconKind {
    match action {
        PaletteAction::SelectThread { .. } => {
            if is_cloud {
                IconKind::Cloud
            } else if is_group {
                IconKind::Users
            } else {
                IconKind::Chat
            }
        }
        PaletteAction::ToggleTheme => IconKind::Contrast,
        PaletteAction::OpenSettings => IconKind::Settings,
        PaletteAction::LockApp => IconKind::Lock,
        PaletteAction::OpenCloud => IconKind::Cloud,
        PaletteAction::ManageAccounts => IconKind::Users,
        PaletteAction::LaunchProfile { .. } => IconKind::ExternalLink,
        PaletteAction::ExportChat(_) => IconKind::Download,
        PaletteAction::OpenBackupModal => IconKind::Shield,
        PaletteAction::CreatePoll => IconKind::Poll,
        PaletteAction::CreateReminder => IconKind::Clock,
        PaletteAction::GlobalSearch => IconKind::Search,
        PaletteAction::OpenTasksHub => IconKind::CheckSquare,
        PaletteAction::ToggleSplitView => IconKind::SplitPane,
        PaletteAction::FilterNeedsReply => IconKind::Inbox,
    }
}

pub struct CommandPaletteModalView {
    store: Entity<AppStore>,
    query_input: Entity<InputState>,
    selected_idx: usize,
    last_query: String,
    was_open: bool,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl CommandPaletteModalView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = store.read(cx).lang();
        let query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                lang,
                "Chuyển hội thoại hoặc gõ > để chạy lệnh…",
                "Jump to a conversation or type > for commands…",
            ))
        });

        let mut subs = Vec::new();
        let mut obs_was_open = store.read(cx).command_palette_open;
        subs.push(cx.observe_in(&store, window, move |this, store, window, cx| {
            let is_open = store.read(cx).command_palette_open;
            let was_open_before = obs_was_open;
            if !should_notify_gated(is_open, &mut obs_was_open) {
                return;
            }
            if is_open && !was_open_before {
                this.on_opened(window, cx);
            } else if !is_open && was_open_before {
                this.was_open = false;
            }
            cx.notify();
        }));

        subs.push(cx.subscribe_in(
            &query_input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    if this.last_query != q {
                        this.last_query = q;
                        this.selected_idx = 0;
                        this.scroll.scroll_to_item(0);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.execute_selected(window, cx);
                }
                _ => {}
            },
        ));

        Self {
            store,
            query_input,
            selected_idx: 0,
            last_query: String::new(),
            was_open: false,
            scroll: ScrollHandle::new(),
            _subs: subs,
        }
    }

    fn on_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.was_open = true;
        self.selected_idx = 0;
        self.last_query.clear();
        let lang = self.store.read(cx).lang();
        let ph = t(
            lang,
            "Chuyển hội thoại hoặc gõ > để chạy lệnh…",
            "Jump to a conversation or type > for commands…",
        );
        self.query_input.update(cx, |inp, cx| {
            inp.set_placeholder(ph, window, cx);
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        self.scroll.scroll_to_item(0);
        profile_actions::refresh_profiles_async(self.store.clone(), cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.was_open = false;
        self.store.update(cx, |s, cx| {
            if s.command_palette_open {
                s.command_palette_open = false;
                cx.notify();
            }
        });
    }

    fn current_entries(&self, cx: &App) -> Vec<PaletteEntry> {
        let query = self.query_input.read(cx).value().to_string();
        let snap = PaletteContextSnapshot::from_store(self.store.read(cx));
        filter_palette_entries(&query, &snap)
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.current_entries(cx).len();
        if total == 0 {
            self.selected_idx = 0;
            return;
        }
        let cur = self.selected_idx.min(total - 1);
        self.selected_idx = if delta < 0 {
            if cur == 0 { total - 1 } else { cur - 1 }
        } else {
            (cur + 1) % total
        };
        self.scroll.scroll_to_item(self.selected_idx);
        cx.notify();
    }

    fn execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.current_entries(cx);
        if entries.is_empty() {
            return;
        }
        let idx = self.selected_idx.min(entries.len() - 1);
        let action = entries[idx].action.clone();
        self.execute_action(action, window, cx);
    }

    fn execute_action(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        match action {
            PaletteAction::SelectThread { thread_id } => {
                self.store.update(cx, |s, cx| {
                    s.rail_tab = 0;
                    if matches!(
                        s.work_nav,
                        crate::app::WorkNavView::TasksHub | crate::app::WorkNavView::Contacts
                    ) {
                        s.work_nav = crate::app::WorkNavView::AllChats;
                    }
                    s.chat_menu = false;
                    s.show_info = false;
                    cx.notify();
                });
                chat_actions::select_thread(self.store.clone(), thread_id, cx);
            }
            PaletteAction::ToggleTheme => {
                let is_dark = palette(&self.store.read(cx).shell_settings.theme).is_dark;
                let next_theme = if is_dark { "light" } else { "dark" };
                crate::ui::settings::apply_shell_patch(
                    &self.store,
                    json!({ "theme": next_theme }),
                    Some(window),
                    cx,
                );
            }
            PaletteAction::OpenSettings => {
                self.store.update(cx, |s, cx| {
                    s.close_popovers();
                    s.settings_target_tab = None;
                    s.settings_open = true;
                    cx.notify();
                });
            }
            PaletteAction::LockApp => {
                self.store.update(cx, |s, cx| {
                    if s.app_lock.enabled {
                        s.app_lock.shortcut();
                        if s.app_lock.locked() {
                            s.emit_incoming_call_window(cx);
                        }
                        cx.notify();
                    }
                });
            }
            PaletteAction::OpenCloud => match chat_actions::resolve_cloud_id(self.store.read(cx)) {
                Some(cid) => {
                    self.store.update(cx, |s, cx| {
                        if let Some(cur) =
                            s.active.as_ref().filter(|id| id.as_str() != cid.as_str())
                        {
                            let cur_is_cloud = s.threads.iter().any(|t| t.id == *cur && t.cloud);
                            if !cur_is_cloud {
                                s.last_non_cloud_thread = Some(cur.clone());
                            }
                        }
                        s.chat_menu = false;
                        s.show_info = false;
                        s.rail_tab = 0;
                        cx.notify();
                    });
                    chat_actions::select_thread(self.store.clone(), cid, cx);
                }
                None => {
                    self.store.update(cx, |s, cx| {
                        let l = s.lang();
                        s.show_toast(
                            t(
                                l,
                                "Chưa tìm thấy hội thoại Cloud / Tài liệu của tôi",
                                "Cloud / My Documents chat not found",
                            ),
                            true,
                            cx,
                        );
                    });
                }
            },
            PaletteAction::ManageAccounts => {
                self.store.update(cx, |s, cx| {
                    s.close_popovers();
                    s.settings_target_tab = Some(4);
                    s.settings_open = true;
                    cx.notify();
                });
                profile_actions::refresh_profiles_async(self.store.clone(), cx);
            }
            PaletteAction::LaunchProfile { profile_id, .. } => {
                profile_actions::launch_or_focus_profile_async(self.store.clone(), profile_id, cx);
            }
            PaletteAction::ExportChat(fmt) => {
                chat_actions::export_active_thread_now(self.store.clone(), fmt, cx);
            }
            PaletteAction::OpenBackupModal => {
                self.store.update(cx, |s, cx| {
                    s.close_popovers();
                    s.backup_error = None;
                    s.backup_result = None;
                    s.backup_restore_report = None;
                    s.backup_modal_open = true;
                    cx.notify();
                });
            }
            PaletteAction::CreatePoll => {
                self.store.update(cx, |s, cx| {
                    if s.active_thread().is_some_and(|t| t.group) {
                        s.poll_modal_open = true;
                        cx.notify();
                    }
                });
            }
            PaletteAction::CreateReminder => {
                self.store.update(cx, |s, cx| {
                    if s.active.is_some() {
                        s.reminder_modal_open = true;
                        cx.notify();
                    }
                });
            }
            PaletteAction::GlobalSearch => {
                self.store.update(cx, |s, cx| {
                    s.rail_tab = 0;
                    if matches!(
                        s.work_nav,
                        crate::app::WorkNavView::TasksHub | crate::app::WorkNavView::Contacts
                    ) {
                        s.work_nav = crate::app::WorkNavView::AllChats;
                    }
                    s.search_open = true;
                    if s.mobile_layout || s.desktop_sidebar_collapsed {
                        s.show_info = false;
                    }
                    if !s.mobile_layout && (s.compact_layout || s.desktop_sidebar_collapsed) {
                        s.collapsed_drawer_open = true;
                        s.unread_peek_open = false;
                    }
                    cx.notify();
                    cx.emit(AppEvent::FocusGlobalSearch);
                });
            }
            PaletteAction::OpenTasksHub => {
                crate::app::work_actions::set_work_nav(
                    self.store.clone(),
                    crate::app::WorkNavView::TasksHub,
                    cx,
                );
            }
            PaletteAction::ToggleSplitView => {
                let target = {
                    let s = self.store.read(cx);
                    if s.split_thread_id.is_some() {
                        None
                    } else {
                        let ids = crate::ui::sidebar::visible_thread_ids_in_order(s);
                        ids.into_iter()
                            .find(|id| Some(id.as_str()) != s.active.as_deref())
                            .or_else(|| s.active.clone())
                    }
                };
                match target {
                    Some(tid) => crate::app::work_actions::open_split_thread(self.store.clone(), tid, cx),
                    None => crate::app::work_actions::close_split_thread(self.store.clone(), cx),
                }
            }
            PaletteAction::FilterNeedsReply => {
                crate::app::work_actions::set_work_nav(
                    self.store.clone(),
                    crate::app::WorkNavView::NeedsReply,
                    cx,
                );
            }
        }
    }

    fn handle_capture_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        if key.eq_ignore_ascii_case("escape") {
            self.close(cx);
            window.prevent_default();
            cx.stop_propagation();
        } else if key.eq_ignore_ascii_case("up") {
            self.move_selection(-1, cx);
            window.prevent_default();
            cx.stop_propagation();
        } else if key.eq_ignore_ascii_case("down") {
            self.move_selection(1, cx);
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

impl Render for CommandPaletteModalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (is_open, theme_name, lang) = {
            let s = self.store.read(cx);
            (
                s.command_palette_open,
                s.shell_settings.theme.clone(),
                s.lang(),
            )
        };
        if !is_open {
            return div().into_any_element();
        }
        if !self.was_open {
            self.on_opened(window, cx);
        }

        let pal: Palette = palette(&theme_name);
        let query = self.query_input.read(cx).value().to_string();
        let commands_only = query.trim_start().starts_with('>');
        let snap = PaletteContextSnapshot::from_store(self.store.read(cx));
        let entries = filter_palette_entries(&query, &snap);

        if !entries.is_empty() && self.selected_idx >= entries.len() {
            self.selected_idx = 0;
        }
        let selected_idx = self.selected_idx;

        let mut list = div()
            .id("cmd-palette-list")
            .w_full()
            .max_h(px(400.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(3.0));

        if entries.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .py(px(34.0))
                    .px(px(20.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text2)
                            .child(t(lang, "Không tìm thấy kết quả phù hợp", "No matching results")),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(pal.muted)
                            .child(t(
                                lang,
                                "Thử từ khoá khác hoặc gõ > để xem danh sách lệnh",
                                "Try another query or type > to list commands",
                            )),
                    ),
            );
        } else {
            for (idx, item) in entries.iter().enumerate() {
                let is_sel = idx == selected_idx;
                let act = item.action.clone();
                let kind_tag = match item.category {
                    PaletteCategory::Command => t(lang, "Lệnh", "Command"),
                    PaletteCategory::Conversation => {
                        if item.is_cloud {
                            "Cloud"
                        } else if item.is_group {
                            t(lang, "Nhóm", "Group")
                        } else {
                            t(lang, "Chat", "Chat")
                        }
                    }
                };
                let leading: AnyElement = match item.category {
                    PaletteCategory::Conversation if !item.avatar.trim().is_empty() => {
                        avatar_squircle(&self.store, &item.avatar, &item.title, 32.0, 9.0, false, pal, cx)
                    }
                    _ => {
                        let ic = entry_icon(&item.action, item.is_group, item.is_cloud);
                        div()
                            .size(px(32.0))
                            .rounded(px(9.0))
                            .bg(if is_sel { pal.accent_soft } else { pal.surface2 })
                            .border_1()
                            .border_color(if is_sel { pal.accent_border } else { pal.border })
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(icon(
                                ic,
                                16.0,
                                if is_sel { pal.accent_fg } else { pal.muted },
                            ))
                            .into_any_element()
                    }
                };

                let unread = item.unread;
                list = list.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "cmd-pal-row-{idx}-{}",
                            item.id
                        ))))
                        .w_full()
                        .px(px(14.0))
                        .py(px(11.0))
                        .rounded(px(11.0))
                        .bg(if is_sel {
                            pal.accent_soft
                        } else {
                            gpui::transparent_black()
                        })
                        .border_1()
                        .border_color(if is_sel {
                            pal.accent_border
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(if is_sel { pal.accent_soft } else { pal.surface2 })
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.execute_action(act.clone(), window, cx);
                        }))
                        .child(leading)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.5))
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(if is_sel {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(pal.text)
                                        .truncate()
                                        .child(item.title.clone()),
                                )
                                .when(!item.subtitle.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(pal.muted)
                                            .truncate()
                                            .child(item.subtitle.clone()),
                                    )
                                }),
                        )
                        .when(unread > 0, |d| {
                            d.child(
                                div()
                                    .px(px(7.5))
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(pal.badge)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(gpui::white())
                                    .child(if unread > 99 {
                                        "99+".to_string()
                                    } else {
                                        unread.to_string()
                                    }),
                            )
                        })
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(7.0))
                                .bg(pal.surface2)
                                .border_1()
                                .border_color(pal.border)
                                .flex_shrink_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.muted)
                                .child(kind_tag),
                        ),
                );
            }
        }

        let kbd_pill = |label: &'static str| {
            div()
                .px(px(6.5))
                .py(px(2.0))
                .rounded(px(6.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text2)
                .child(label)
        };

        let card = div()
            .id("cmd-palette-card")
            .occlude()
            .w_full()
            .max_w(px(620.0))
            .mx(px(16.0))
            .rounded(px(16.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow(vec![
                BoxShadow {
                    color: hexa(0x000000, if pal.is_dark { 0.48 } else { 0.14 }),
                    offset: point(px(0.0), px(18.0)),
                    blur_radius: px(42.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ])
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(Self::handle_capture_key_down))
            .capture_action(cx.listener(|this, _: &MoveUp, _window, cx| {
                this.move_selection(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _window, cx| {
                this.move_selection(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                this.execute_selected(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Escape, _window, cx| {
                this.close(cx);
                cx.stop_propagation();
            }))
            // Top search bar
            .child(
                div()
                    .w_full()
                    .h(px(50.0))
                    .px(px(18.0))
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .gap(px(11.0))
                    .child(icon(IconKind::Search, 18.0, pal.accent_fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(15.5))
                            .child(
                                Input::new(&self.query_input)
                                    .appearance(false)
                                    .w_full()
                                    .text_size(px(15.5)),
                            ),
                    )
                    .when(commands_only, |d| {
                        d.child(
                            div()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(7.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_fg)
                                .child(t(lang, "Chỉ lệnh", "Commands")),
                        )
                    }),
            )
            // Scrollable result list with scrollbar overlay
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(list)
                    .child(vertical_scrollbar_auto("cmd-palette-sb", &self.scroll, pal)),
            )
            // Footer keyboard hints
            .child(
                div()
                    .w_full()
                    .px(px(18.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(pal.border)
                    .bg(pal.bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(kbd_pill("Up/Down"))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(pal.muted)
                                            .child(t(lang, "di chuyển", "navigate")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(kbd_pill("Enter"))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(pal.muted)
                                            .child(t(lang, "chọn", "run")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(kbd_pill("Esc"))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(pal.muted)
                                            .child(t(lang, "đóng", "close")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(kbd_pill(">"))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(pal.muted)
                                    .child(t(lang, "lọc lệnh", "commands")),
                            ),
                    ),
            );

        div()
            .id("cmd-palette-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(pal.overlay)
            .pt(px(80.0))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.close(cx);
                cx.stop_propagation();
            }))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
            .into_any_element()
    }
}

pub fn render_command_palette(view: &Entity<CommandPaletteModalView>) -> AnyElement {
    view.clone().into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_thread(id: &str, name: &str, group: bool, hidden: bool) -> api::Thread {
        api::Thread {
            id: id.into(),
            name: name.into(),
            group,
            hidden,
            is_friend: true,
            ..api::Thread::default()
        }
    }

    fn base_snapshot() -> PaletteContextSnapshot {
        PaletteContextSnapshot {
            lang: Lang::Vi,
            is_dark: true,
            app_lock_enabled: true,
            active_thread_id: Some("t_group".into()),
            active_is_group: true,
            active_profile_id: "default".into(),
            profiles: vec![
                zalo_app::profile::ProfileMeta {
                    id: "default".into(),
                    label: "Ca nhan".into(),
                    last_uid: Some("1".into()),
                    last_name: Some("Minh".into()),
                    last_avatar: None,
                    created_at_ms: 0,
                },
                zalo_app::profile::ProfileMeta {
                    id: "work".into(),
                    label: "Cong viec".into(),
                    last_uid: Some("2".into()),
                    last_name: Some("Minh Work".into()),
                    last_avatar: None,
                    created_at_ms: 0,
                },
            ],
            threads: vec![
                mk_thread("t_vn", "Nguyễn Văn Đạt", false, false),
                mk_thread("t_group", "Nhóm Thiết Kế", true, false),
                mk_thread("t_secret", "Hội Thoại Bí Mật", false, true),
            ],
            unlocked_hidden: HashSet::new(),
            user_aliases: Arc::new(HashMap::new()),
        }
    }

    #[test]
    fn filter_palette_entries_command_only_prefix_excludes_conversations() {
        let snap = base_snapshot();
        let entries = filter_palette_entries(">", &snap);
        assert!(!entries.is_empty());
        assert!(
            entries
                .iter()
                .all(|e| e.category == PaletteCategory::Command)
        );
        // Must include LaunchProfile for "work", NOT "default".
        assert!(entries.iter().any(|e| matches!(
            &e.action,
            PaletteAction::LaunchProfile { profile_id, .. } if profile_id == "work"
        )));
        assert!(!entries.iter().any(|e| matches!(
            &e.action,
            PaletteAction::LaunchProfile { profile_id, .. } if profile_id == "default"
        )));
    }

    #[test]
    fn filter_palette_entries_matches_vietnamese_threads_without_accents() {
        let snap = base_snapshot();
        let entries = filter_palette_entries("nguyen van dat", &snap);
        assert!(entries.iter().any(|e| matches!(
            &e.action,
            PaletteAction::SelectThread { thread_id } if thread_id == "t_vn"
        )));
    }

    #[test]
    fn filter_palette_entries_skips_locked_hidden_threads() {
        let mut snap = base_snapshot();
        let locked = filter_palette_entries("bi mat", &snap);
        assert!(!locked.iter().any(|e| matches!(
            &e.action,
            PaletteAction::SelectThread { thread_id } if thread_id == "t_secret"
        )));

        // Once unlocked in session, the hidden thread becomes searchable.
        snap.unlocked_hidden.insert("t_secret".into());
        let unlocked = filter_palette_entries("bi mat", &snap);
        assert!(unlocked.iter().any(|e| matches!(
            &e.action,
            PaletteAction::SelectThread { thread_id } if thread_id == "t_secret"
        )));
    }

    #[test]
    fn filter_palette_entries_gates_contextual_commands() {
        let mut snap = base_snapshot();
        snap.app_lock_enabled = false;
        snap.active_thread_id = None;
        snap.active_is_group = false;

        let cmds = filter_palette_entries(">", &snap);
        assert!(!cmds.iter().any(|e| e.action == PaletteAction::LockApp));
        assert!(!cmds.iter().any(|e| matches!(e.action, PaletteAction::ExportChat(_))));
        assert!(!cmds.iter().any(|e| e.action == PaletteAction::CreatePoll));
        assert!(!cmds.iter().any(|e| e.action == PaletteAction::CreateReminder));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::ToggleTheme));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::OpenSettings));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::OpenCloud));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::ManageAccounts));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::OpenBackupModal));
        assert!(cmds.iter().any(|e| e.action == PaletteAction::GlobalSearch));
    }
}
