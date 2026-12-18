//! Split-pane 2-zone Settings panel shared across Classic Mode and Gamepad Mode.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Pixels, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    relative, svg,
};
use dolphin_app_state::format_bytes_compact;
use dolphin_backend_api::LauncherBackend;
use dolphin_components::text_input::TextInput;
use dolphin_components::{Button, ButtonSize, ButtonTone, DesignTokens, ThemeExt, ToggleSwitch};
use dolphin_domain::{
    AfterLaunchAction, AppUpdateOperationState, AppUpdateStatus, DolphinHudHealth,
    DolphinHudOperationState, DolphinHudStatus, GlobalSettings, GlobalSettingsPatch,
    NativeProtonStatus, ProtonHealth, ProtonOperationState, ReleaseChangelogEntry, RunningState,
    UpdateChannel, XxmiDeleteMode,
};
use dolphin_gamepad::{Direction, GamepadCommand};
use dolphin_launcher_settings::{
    LauncherSettingsState, XxmiDeletePrompt, after_launch_options,
    delete_dolphin_hud_warning_message, delete_game_in_prefix_warning_message,
    delete_prefix_warning_message, delete_xxmi_package_warning_message,
    delete_xxmi_warning_message, format_speed_limit_label, step_download_workers,
    step_speed_limit_kbps, xxmi_existing_data_reinstall_message,
};

use crate::entities::{LibraryEntity, SessionEntity};
use crate::gamepad::{
    FocusBoundsMap, TwoStageEditState, focus_glow_shadow, new_focus_bounds_map,
    record_focus_bounds, scroll_handle_by_gamepad, scroll_rect_into_view, should_show_focus_ring,
};

use super::top_bar::{
    app_update_badge_count, hud_update_badge_count, proton_update_badge_count,
};

/// Hardcoded SteamGridDB API key preferences URL opened in the default browser via `xdg-open`.
pub const STEAMGRIDDB_API_PREFS_URL: &str =
    "https://www.steamgriddb.com/profile/preferences/api";
/// Dolphin Proton GitHub Releases page opened via `xdg-open`.
pub const PROTON_RELEASES_URL: &str = "https://github.com/budicuy/dolphin-proton/releases";
/// Dolphin HUD GitHub Releases page opened via `xdg-open`.
pub const HUD_RELEASES_URL: &str = "https://github.com/budicuy/dolphin-hud/releases";
/// Dolphin Launcher GitHub Releases page opened via `xdg-open`.
pub const LAUNCHER_RELEASES_URL: &str = "https://github.com/budicuy/dolphin-launcher/releases";
/// Direct GitHub Issue form URL for Bug Reports.
pub const BUG_REPORT_ISSUE_URL: &str =
    "https://github.com/budicuy/dolphin-launcher/issues/new?template=bug_report.yml";
/// Direct GitHub Issue form URL for Game Requests.
pub const GAME_REQUEST_ISSUE_URL: &str =
    "https://github.com/budicuy/dolphin-launcher/issues/new?template=game_request.yml";
/// Official Dolphin Launcher website URL.
pub const ABOUT_WEBSITE_URL: &str = "https://dolphinlauncher.vercel.app/";
/// Official Dolphin Launcher GitHub repository URL.
pub const ABOUT_GITHUB_URL: &str = "https://github.com/budicuy/dolphin-launcher";
/// Official Dolphin Proton GitHub repository URL.
pub const ABOUT_PROTON_REPO_URL: &str = "https://github.com/budicuy/dolphin-proton";
/// Official Dolphin HUD GitHub repository URL.
pub const ABOUT_HUD_REPO_URL: &str = "https://github.com/budicuy/dolphin-hud";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChangelogLine {
    Heading(String),
    Bullet(String),
    Text(String),
}

fn strip_inline_markdown(raw: &str) -> String {
    raw.replace("**", "").replace('`', "").trim().to_string()
}

fn parse_changelog_lines(body: &str) -> Vec<ChangelogLine> {
    let mut out = Vec::new();
    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty()
            || trimmed.chars().all(|c| c == '-' || c == '=' || c == '*')
        {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            let clean = strip_inline_markdown(rest);
            if !clean.is_empty() {
                out.push(ChangelogLine::Heading(clean));
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            let clean = strip_inline_markdown(rest);
            if !clean.is_empty() {
                out.push(ChangelogLine::Bullet(clean));
            }
        } else {
            let clean = strip_inline_markdown(trimmed);
            if !clean.is_empty() {
                out.push(ChangelogLine::Text(clean));
            }
        }
    }
    out
}

fn format_release_date(published_at: &str) -> String {
    let trimmed = published_at.trim();
    if trimmed.len() >= 10 && trimmed.as_bytes()[4] == b'-' && trimmed.as_bytes()[7] == b'-' {
        trimmed[..10].to_string()
    } else {
        trimmed.to_string()
    }
}

fn open_external_url(url: &str) {
    if !url.trim().is_empty() {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn open_launcher_logs_dir() {
    let cache_dir = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .map(|h| h.join(".cache"))
        })
        .map(|base| base.join("dolphin-launcher"));
    if let Some(dir) = cache_dir {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
}

fn format_system_info_for_bug_report(
    launcher_version: &str,
    launcher_commit: &str,
    proton_version: Option<&str>,
    hud_version: Option<&str>,
) -> String {
    let distro = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|raw| {
            raw.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string());
    let session_type = std::env::var("XDG_SESSION_TYPE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let launcher_line = if launcher_commit.trim().is_empty() {
        format!("v{launcher_version}")
    } else {
        format!("v{launcher_version} ({launcher_commit})")
    };
    let proton_line = proton_version.unwrap_or("Not installed");
    let hud_line = hud_version.unwrap_or("Not installed");
    format!(
        "Dolphin Launcher: {launcher_line}\nDolphin Proton: {proton_line}\nDolphin HUD: {hud_line}\nOS: {distro} ({session_type})"
    )
}

fn download_size_badge_label(size_bytes: Option<u64>) -> Option<String> {
    size_bytes.filter(|&b| b > 0).map(format_bytes_compact)
}

fn render_download_size_badge(size_bytes: Option<u64>, t: &DesignTokens) -> Option<AnyElement> {
    let label = download_size_badge_label(size_bytes)?;
    Some(
        div()
            .px(t.scale.space_xs())
            .py(t.scale.space_xxs())
            .rounded(t.radius.sm)
            .bg(t.colors.bg_surface_elevated)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .items_center()
            .gap(t.scale.space_xxs())
            .child(
                svg()
                    .path("icons/download.svg")
                    .size(t.scale.icon_sm())
                    .text_color(t.colors.text_secondary),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(t.colors.text_secondary)
                    .child(label),
            )
            .into_any_element(),
    )
}

fn resolve_existing_game_prefix_dir(prefix_path: &str, game_id: &str) -> String {
    let resolved = dolphin_wine_prefix::resolve_game_prefix_data_path(
        std::path::Path::new(prefix_path),
        game_id,
    );
    if resolved.is_dir() {
        resolved.to_string_lossy().to_string()
    } else {
        prefix_path.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangelogScope {
    Launcher,
    Proton,
    DolphinHud,
}

/// Returns the update badge counter (`0` or `1`) for a left-rail Settings category.
pub(crate) fn settings_category_badge_count(
    cat: SettingsCategory,
    proton: &NativeProtonStatus,
    hud: &DolphinHudStatus,
    app_update: &AppUpdateStatus,
) -> usize {
    match cat {
        SettingsCategory::Proton => proton_update_badge_count(proton),
        SettingsCategory::DolphinHud => hud_update_badge_count(hud),
        SettingsCategory::Updates => app_update_badge_count(app_update),
        SettingsCategory::General
        | SettingsCategory::Downloads
        | SettingsCategory::Storage
        | SettingsCategory::Prefixes
        | SettingsCategory::Xxmi
        | SettingsCategory::About => 0,
    }
}

/// Category tabs displayed in the sticky left rail of [`SettingsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    General,
    Downloads,
    Storage,
    Proton,
    DolphinHud,
    Prefixes,
    Xxmi,
    Updates,
    About,
}

impl SettingsCategory {
    /// Ordered list of all settings categories in the left rail.
    pub const ALL: [Self; 9] = [
        Self::General,
        Self::Downloads,
        Self::Storage,
        Self::Proton,
        Self::DolphinHud,
        Self::Prefixes,
        Self::Xxmi,
        Self::Updates,
        Self::About,
    ];

    /// Display label for the category rail item and content header.
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General & UI",
            Self::Downloads => "Downloads",
            Self::Storage => "Paths & Storage",
            Self::Proton => "Dolphin Proton",
            Self::DolphinHud => "Dolphin HUD",
            Self::Prefixes => "Prefix Management",
            Self::Xxmi => "XXMI Mods",
            Self::Updates => "Launcher Updates",
            Self::About => "About",
        }
    }

    /// Short subtitle shown under the category header.
    pub const fn description(self) -> &'static str {
        match self {
            Self::General => "Interface, audio cues, and launch behavior.",
            Self::Downloads => "Concurrent workers, bandwidth limit, and background downloads.",
            Self::Storage => "Default game installation and Wine prefix directories.",
            Self::Proton => "Managed Wine/Proton runtime status and updates.",
            Self::DolphinHud => "In-game FPS, hardware telemetry overlay, and updates.",
            Self::Prefixes => "Shared prefix overview and per-game Wine data cleanup.",
            Self::Xxmi => "Official GitHub 3DMigoto mod loader packages and per-game toggles.",
            Self::Updates => "Update channel, startup check, and in-place launcher updates.",
            Self::About => "Project links, bug reports, game requests, and system info.",
        }
    }

    /// Embedded vector SVG icon path for this category.
    pub const fn icon_path(self) -> &'static str {
        match self {
            Self::General => "icons/sliders.svg",
            Self::Downloads => "icons/download.svg",
            Self::Storage => "icons/folder.svg",
            Self::Proton => "icons/cpu.svg",
            Self::DolphinHud => "icons/monitor.svg",
            Self::Prefixes => "icons/layers.svg",
            Self::Xxmi => "icons/sliders.svg",
            Self::Updates => "icons/refresh.svg",
            Self::About => "icons/globe.svg",
        }
    }
}

/// Active focus zone within [`SettingsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsFocusZone {
    Rail,
    Content,
}

/// Interactive focusable rows in the right-hand content pane of [`SettingsPanel`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingsRow {
    GamepadModeUi,
    UiSoundEffects,
    StartupVideo,
    NavigationGuide,
    BrandLogo,
    AfterLaunch,
    SteamGridDbApiKey,
    SteamGridDbApiHelpLink,
    DownloadWorkers,
    SpeedLimit,
    AllowWhilePlaying,
    DefaultInstallDir,
    DefaultPrefixDir,
    ProtonCheckUpdate,
    ProtonInstallOrUpdate,
    ProtonRepair,
    HudPreviewOverview,
    HudCheckUpdate,
    HudInstallOrUpdate,
    HudRepair,
    HudDelete,
    UpdateChannel,
    AutoCheckUpdates,
    CheckForUpdates,
    InstallOrRestart,
    RepairLauncher,
    OpenSharedPrefix(String),
    OpenGameInPrefix(String, String),
    DeleteGameInPrefix(String, String),
    OpenLegacyPrefix(String),
    DeleteLegacyPrefix(String),
    XxmiMasterToggle,
    XxmiCheckUpdates,
    XxmiDelete,
    XxmiDownloadPackage(dolphin_domain::XxmiPackageId),
    XxmiUpdatePackage(dolphin_domain::XxmiPackageId),
    XxmiGameToggle(dolphin_domain::XxmiPackageId),
    XxmiOpenModsDir(dolphin_domain::XxmiPackageId),
    XxmiDeletePackage(dolphin_domain::XxmiPackageId),
    NrmmDownloadOrUpdate,
    NrmmLaunch,
    NrmmAutoLaunchToggle,
    AboutBugReport,
    AboutGameRequest,
    AboutCopySystemInfo,
    AboutOpenLogs,
    AboutWebsite,
    AboutGithubRepo,
    AboutDolphinProton,
    AboutDolphinHud,
}

impl SettingsRow {
    fn is_horizontal_control(&self) -> bool {
        matches!(
            self,
            Self::GamepadModeUi
                | Self::AfterLaunch
                | Self::DownloadWorkers
                | Self::SpeedLimit
        )
    }
}

/// Dedicated 2-zone split-pane Settings panel shared across Classic Mode and Gamepad Mode.
pub struct SettingsPanel {
    backend: Arc<dyn LauncherBackend>,
    library: Entity<LibraryEntity>,
    session: Entity<SessionEntity>,
    state: LauncherSettingsState,

    active_category: SettingsCategory,
    active_zone: SettingsFocusZone,
    focused_row: Option<SettingsRow>,
    inline_prompt_choice: usize,

    gamepad_mode_ui_toggle: Entity<ToggleSwitch>,
    ui_sound_effects_toggle: Entity<ToggleSwitch>,
    startup_video_toggle: Entity<ToggleSwitch>,
    navigation_guide_toggle: Entity<ToggleSwitch>,
    brand_logo_toggle: Entity<ToggleSwitch>,
    steamgriddb_api_key_input: Entity<TextInput>,
    allow_downloads_while_playing_toggle: Entity<ToggleSwitch>,
    auto_check_updates_toggle: Entity<ToggleSwitch>,
    xxmi_master_toggle: Entity<ToggleSwitch>,
    xxmi_game_toggles: std::collections::HashMap<dolphin_domain::XxmiPackageId, Entity<ToggleSwitch>>,
    nrmm_auto_launch_toggle: Entity<ToggleSwitch>,

    focus_bounds: FocusBoundsMap<SettingsRow>,
    scroll_handle: ScrollHandle,
    pending_scroll_to_focus: bool,
    text_edit: TwoStageEditState,
    expanded_proton_changelog: Option<String>,
    expanded_hud_changelog: Option<String>,
    expanded_launcher_changelog: Option<String>,
    hud_preview_lightbox_open: bool,
    system_info_copied: bool,
}

impl SettingsPanel {
    /// Creates a new [`SettingsPanel`] bound to `backend`, `library`, and `session`.
    pub fn new(
        backend: Arc<dyn LauncherBackend>,
        library: Entity<LibraryEntity>,
        session: Entity<SessionEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_settings = session.read(cx).global_settings.clone();

        let gamepad_mode_ui_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.gamepad_mode_ui));
        let ui_sound_effects_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.ui_sound_effects));
        let startup_video_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.startup_video_enabled));
        let navigation_guide_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.show_navigation_guide));
        let brand_logo_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.show_brand_logo));
        let steamgriddb_api_key_input = cx.new(|cx| {
            let mut input =
                TextInput::new(cx).placeholder("Optional — Steam Store works without a key");
            input.set_text(initial_settings.steamgriddb_api_key.clone(), cx);
            input
        });
        let allow_downloads_while_playing_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.allow_downloads_while_playing));
        let auto_check_updates_toggle =
            cx.new(|_| ToggleSwitch::new(initial_settings.auto_check_updates));

        let initial_xxmi = session.read(cx).xxmi.clone();
        let panel_weak = cx.entity().downgrade();
        let xxmi_master_toggle = cx.new(|_| {
            let weak = panel_weak.clone();
            ToggleSwitch::new(initial_xxmi.enabled).on_toggle(move |checked, _window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.set_xxmi_enabled(checked, cx);
                });
            })
        });
        let mut xxmi_game_toggles = std::collections::HashMap::new();
        for pkg_id in dolphin_domain::XxmiPackageId::GAME_PACKAGES {
            let pkg_state = initial_xxmi.package(pkg_id);
            let installed = pkg_state.is_some_and(|p| p.installed);
            let enabled = pkg_state.is_some_and(|p| p.installed && p.enabled);
            let weak = panel_weak.clone();
            let game_id = pkg_id.game_id().unwrap_or_default().to_string();
            let toggle = cx.new(|_| {
                let mut sw = ToggleSwitch::new(enabled).on_toggle(move |checked, _window, cx| {
                    let gid = game_id.clone();
                    let _ = weak.update(cx, |this, cx| {
                        this.set_xxmi_game_enabled(gid, checked, cx);
                    });
                });
                sw.disabled = !installed;
                sw
            });
            xxmi_game_toggles.insert(pkg_id, toggle);
        }
        let nrmm_auto_launch_toggle = cx.new(|_| {
            let weak = panel_weak.clone();
            let mut sw = ToggleSwitch::new(initial_xxmi.nrmm.installed && initial_xxmi.nrmm.auto_launch)
                .on_toggle(move |checked, _window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.set_nrmm_auto_launch(checked, cx);
                    });
                });
            sw.disabled = !initial_xxmi.nrmm.installed;
            sw
        });

        cx.observe(&gamepad_mode_ui_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().gamepad_mode_ui {
                this.set_gamepad_mode_ui(checked, cx);
            }
        })
        .detach();

        cx.observe(&ui_sound_effects_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().ui_sound_effects {
                this.set_ui_sound_effects(checked, cx);
            }
        })
        .detach();

        cx.observe(&startup_video_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().startup_video_enabled {
                this.set_startup_video_enabled(checked, cx);
            }
        })
        .detach();

        cx.observe(&navigation_guide_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().show_navigation_guide {
                this.set_show_navigation_guide(checked, cx);
            }
        })
        .detach();

        cx.observe(&brand_logo_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().show_brand_logo {
                this.set_show_brand_logo(checked, cx);
            }
        })
        .detach();

        cx.observe(&allow_downloads_while_playing_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.last_synced_settings().allow_downloads_while_playing {
                this.set_allow_downloads_while_playing(checked, cx);
            }
        })
        .detach();

        cx.observe(&auto_check_updates_toggle, |this, toggle, cx| {
            let checked = toggle.read(cx).checked;
            if checked != this.state.auto_check_updates() {
                this.set_auto_check_updates(checked, cx);
            }
        })
        .detach();

        cx.observe(&session, |this, sess, cx| {
            let next_settings = sess.read(cx).global_settings.clone();
            this.sync_from_session(&next_settings, cx);
            this.sync_xxmi_toggles_from_session(cx);
        })
        .detach();

        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<DesignTokens>(|_, cx| cx.notify())
            .detach();

        Self {
            backend,
            library,
            session,
            state: LauncherSettingsState::new(initial_settings),
            active_category: SettingsCategory::General,
            active_zone: SettingsFocusZone::Rail,
            focused_row: None,
            inline_prompt_choice: 0,
            gamepad_mode_ui_toggle,
            ui_sound_effects_toggle,
            startup_video_toggle,
            navigation_guide_toggle,
            brand_logo_toggle,
            steamgriddb_api_key_input,
            allow_downloads_while_playing_toggle,
            auto_check_updates_toggle,
            xxmi_master_toggle,
            xxmi_game_toggles,
            nrmm_auto_launch_toggle,
            focus_bounds: new_focus_bounds_map(),
            scroll_handle: ScrollHandle::new(),
            pending_scroll_to_focus: false,
            text_edit: TwoStageEditState::default(),
            expanded_proton_changelog: None,
            expanded_hud_changelog: None,
            expanded_launcher_changelog: None,
            hud_preview_lightbox_open: false,
            system_info_copied: false,
        }
    }

    /// Returns the currently selected category in the left rail.
    pub fn active_category(&self) -> SettingsCategory {
        self.active_category
    }

    /// Returns the currently active focus zone (`Rail` or `Content`).
    pub fn active_zone(&self) -> SettingsFocusZone {
        self.active_zone
    }

    /// Returns `true` while a settings text input is in two-stage edit mode.
    pub fn is_editing_text(&self) -> bool {
        self.text_edit.is_editing()
    }

    /// Exits two-stage text editing mode if active and blurs the input.
    pub fn exit_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_editing = self.text_edit.exit();
        let was_focused = self
            .steamgriddb_api_key_input
            .focus_handle(cx)
            .is_focused(window);
        if was_editing || was_focused {
            window.blur(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns focus handles of all embedded text inputs for stale-focus cleanup on drawer close.
    pub fn text_input_focus_handles(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.steamgriddb_api_key_input.focus_handle(cx)]
    }

    /// Returns `true` when an inline destructive confirmation or choice banner is active.
    pub fn has_inline_confirmation(&self) -> bool {
        self.state.has_any_delete_or_reinstall_prompt()
    }

    fn inline_prompt_choice_count(&self, cx: &App) -> usize {
        if self.state.xxmi_reinstall_prompt().is_some() {
            3
        } else if self.state.xxmi_delete_prompt() == Some(XxmiDeletePrompt::ChooseMode) {
            if self.session.read(cx).xxmi.has_any_installed_runtime() {
                3
            } else {
                2
            }
        } else if matches!(
            self.state.xxmi_package_delete_prompt(),
            Some((_, XxmiDeletePrompt::ChooseMode))
        ) {
            3
        } else if self.has_inline_confirmation() {
            2
        } else {
            0
        }
    }

    /// Returns `true` when `Back` (`B` / `Esc`) should be captured by the panel rather than closing the drawer.
    pub fn is_capturing_back(&self) -> bool {
        self.hud_preview_lightbox_open
            || self.is_editing_text()
            || self.has_inline_confirmation()
            || self.active_zone == SettingsFocusZone::Content
    }

    /// Returns `true` when the Dolphin HUD overview preview lightbox is open.
    pub fn is_hud_preview_lightbox_open(&self) -> bool {
        self.hud_preview_lightbox_open
    }

    /// Opens the frameless Dolphin HUD overview preview lightbox.
    pub fn open_hud_preview_lightbox(&mut self, cx: &mut Context<Self>) {
        if !self.hud_preview_lightbox_open {
            self.hud_preview_lightbox_open = true;
            cx.notify();
        }
    }

    /// Closes the frameless Dolphin HUD overview preview lightbox.
    pub fn close_hud_preview_lightbox(&mut self, cx: &mut Context<Self>) {
        if self.hud_preview_lightbox_open {
            self.hud_preview_lightbox_open = false;
            cx.notify();
        }
    }

    /// Dismisses active text-edit state, an inline confirmation banner, or steps back from `Content` to `Rail`.
    pub fn dismiss_back_capture(&mut self, cx: &mut Context<Self>) -> bool {
        if self.text_edit.exit() {
            cx.notify();
            return true;
        }
        if self.cancel_inline_confirmation(cx) {
            return true;
        }
        if self.active_zone == SettingsFocusZone::Content {
            self.active_zone = SettingsFocusZone::Rail;
            self.focused_row = None;
            self.pending_scroll_to_focus = false;
            cx.notify();
            return true;
        }
        false
    }

    /// Places initial focus cleanly in the left rail and resets scroll when the drawer opens.
    pub fn on_drawer_opened(&mut self, cx: &mut Context<Self>) {
        self.active_zone = SettingsFocusZone::Rail;
        self.focused_row = None;
        self.inline_prompt_choice = 0;
        self.hud_preview_lightbox_open = false;
        self.pending_scroll_to_focus = false;
        self.text_edit.reset();
        self.state.clear_all_delete_prompts();
        self.reset_content_scroll();
        cx.notify();
    }

    /// Focuses `General & UI` → `SteamGridDbApiKey` inside the content pane and queues
    /// scroll-into-view.
    ///
    /// Must be called after `GlobalHud::open_drawer(GlobalDrawer::Settings, cx)` so
    /// `on_drawer_opened()` does not overwrite `active_zone` and `focused_row`.
    pub fn focus_steamgriddb_api_key(&mut self, cx: &mut Context<Self>) {
        self.active_category = SettingsCategory::General;
        self.active_zone = SettingsFocusZone::Content;
        self.focused_row = Some(SettingsRow::SteamGridDbApiKey);
        self.inline_prompt_choice = 0;
        self.text_edit.reset();
        self.state.clear_all_delete_prompts();
        self.pending_scroll_to_focus = true;
        cx.notify();
    }

    /// Switches directly to the `Dolphin HUD` settings category and focuses its first action row.
    pub fn focus_dolphin_hud(&mut self, cx: &mut Context<Self>) {
        self.active_category = SettingsCategory::DolphinHud;
        self.active_zone = SettingsFocusZone::Content;
        self.focused_row = self.focus_rows(cx).into_iter().next();
        self.inline_prompt_choice = 0;
        self.text_edit.reset();
        self.state.clear_all_delete_prompts();
        self.pending_scroll_to_focus = true;
        cx.notify();
    }

    /// Resets category, focus zone, inline confirmation, text-edit state, and cached bounds.
    pub fn reset_state(&mut self) {
        self.active_category = SettingsCategory::General;
        self.active_zone = SettingsFocusZone::Rail;
        self.focused_row = None;
        self.inline_prompt_choice = 0;
        self.hud_preview_lightbox_open = false;
        self.pending_scroll_to_focus = false;
        self.text_edit.reset();
        self.state.clear_all_delete_prompts();
        self.focus_bounds.borrow_mut().clear();
        self.reset_content_scroll();
    }

    /// Returns the ordered focusable rows for the currently active category.
    pub fn focus_rows(&self, cx: &App) -> Vec<SettingsRow> {
        match self.active_category {
            SettingsCategory::General => {
                let mut rows = vec![
                    SettingsRow::GamepadModeUi,
                    SettingsRow::UiSoundEffects,
                    SettingsRow::StartupVideo,
                    SettingsRow::NavigationGuide,
                    SettingsRow::BrandLogo,
                    SettingsRow::AfterLaunch,
                    SettingsRow::SteamGridDbApiKey,
                ];
                if self
                    .session
                    .read(cx)
                    .global_settings
                    .steamgriddb_api_key
                    .trim()
                    .is_empty()
                {
                    rows.push(SettingsRow::SteamGridDbApiHelpLink);
                }
                rows
            }
            SettingsCategory::Downloads => vec![
                SettingsRow::DownloadWorkers,
                SettingsRow::SpeedLimit,
                SettingsRow::AllowWhilePlaying,
            ],
            SettingsCategory::Storage => vec![
                SettingsRow::DefaultInstallDir,
                SettingsRow::DefaultPrefixDir,
            ],
            SettingsCategory::Proton => {
                let sess = self.session.read(cx);
                let op_active = Self::proton_operation_active(&sess.native_proton);
                let disabled =
                    Self::proton_actions_disabled(&sess.native_proton, sess.running_state);
                let show_repair = Self::proton_show_repair(&sess.native_proton);
                let mut rows = Vec::new();
                if !op_active {
                    rows.push(SettingsRow::ProtonCheckUpdate);
                }
                if !disabled {
                    rows.push(SettingsRow::ProtonInstallOrUpdate);
                    if show_repair {
                        rows.push(SettingsRow::ProtonRepair);
                    }
                }
                rows
            }
            SettingsCategory::DolphinHud => {
                let sess = self.session.read(cx);
                let op_active = Self::hud_operation_active(&sess.dolphin_hud);
                let disabled = Self::hud_actions_disabled(&sess.dolphin_hud, sess.running_state);
                let show_repair = Self::hud_show_repair(&sess.dolphin_hud);
                let mut rows = vec![SettingsRow::HudPreviewOverview];
                if !op_active {
                    rows.push(SettingsRow::HudCheckUpdate);
                }
                if !disabled {
                    rows.push(SettingsRow::HudInstallOrUpdate);
                    if show_repair {
                        rows.push(SettingsRow::HudRepair);
                    }
                    if Self::hud_show_delete(&sess.dolphin_hud) {
                        rows.push(SettingsRow::HudDelete);
                    }
                }
                rows
            }
            SettingsCategory::Prefixes => {
                let prefixes = &self.session.read(cx).prefixes;
                let mut rows = Vec::new();
                for pfx in prefixes {
                    if pfx.is_shared {
                        rows.push(SettingsRow::OpenSharedPrefix(pfx.name.clone()));
                    }
                }
                for pfx in prefixes {
                    if pfx.is_shared {
                        for install_id in &pfx.used_by_install_ids {
                            rows.push(SettingsRow::OpenGameInPrefix(
                                pfx.name.clone(),
                                install_id.clone(),
                            ));
                            rows.push(SettingsRow::DeleteGameInPrefix(
                                pfx.name.clone(),
                                install_id.clone(),
                            ));
                        }
                    }
                }
                for pfx in prefixes {
                    if !pfx.is_shared {
                        rows.push(SettingsRow::OpenLegacyPrefix(pfx.name.clone()));
                        rows.push(SettingsRow::DeleteLegacyPrefix(pfx.name.clone()));
                    }
                }
                rows
            }
            SettingsCategory::Xxmi => {
                let sess = self.session.read(cx);
                let overview = &sess.xxmi;
                let any_busy = overview.packages.iter().any(|p| p.busy) || overview.nrmm.busy;
                let delete_disabled = overview.checking_updates
                    || any_busy
                    || sess.running_state != RunningState::Idle;
                let mut rows = vec![SettingsRow::XxmiMasterToggle];
                if !overview.checking_updates && !any_busy {
                    rows.push(SettingsRow::XxmiCheckUpdates);
                }
                if let Some(libs) = overview.libs()
                    && libs.update_available
                    && !any_busy
                    && !overview.checking_updates
                {
                    rows.push(SettingsRow::XxmiUpdatePackage(
                        dolphin_domain::XxmiPackageId::Libs,
                    ));
                }
                if !overview.nrmm.installed {
                    if !overview.nrmm.busy {
                        rows.push(SettingsRow::NrmmDownloadOrUpdate);
                    }
                } else {
                    rows.push(SettingsRow::NrmmLaunch);
                    if overview.nrmm.update_available
                        && !overview.nrmm.busy
                        && !overview.checking_updates
                    {
                        rows.push(SettingsRow::NrmmDownloadOrUpdate);
                    }
                    rows.push(SettingsRow::NrmmAutoLaunchToggle);
                }
                if overview.can_delete_anything() && !delete_disabled {
                    rows.push(SettingsRow::XxmiDelete);
                }
                for pkg_id in dolphin_domain::XxmiPackageId::GAME_PACKAGES {
                    let state = overview.package(pkg_id);
                    let installed = state.is_some_and(|p| p.installed);
                    let update_available = state.is_some_and(|p| p.update_available);
                    let has_old_data = state.is_some_and(|p| p.has_existing_user_data);
                    if !installed {
                        if !any_busy {
                            rows.push(SettingsRow::XxmiDownloadPackage(pkg_id));
                        }
                        if has_old_data && !delete_disabled {
                            rows.push(SettingsRow::XxmiDeletePackage(pkg_id));
                        }
                    } else {
                        rows.push(SettingsRow::XxmiGameToggle(pkg_id));
                        rows.push(SettingsRow::XxmiOpenModsDir(pkg_id));
                        if update_available && !any_busy && !overview.checking_updates {
                            rows.push(SettingsRow::XxmiUpdatePackage(pkg_id));
                        }
                        if !delete_disabled {
                            rows.push(SettingsRow::XxmiDeletePackage(pkg_id));
                        }
                    }
                }
                rows
            }
            SettingsCategory::Updates => {
                let app_update = &self.session.read(cx).app_update;
                let op_active = Self::app_update_operation_active(app_update);
                let mut rows = vec![
                    SettingsRow::UpdateChannel,
                    SettingsRow::AutoCheckUpdates,
                ];
                if !op_active {
                    rows.push(SettingsRow::CheckForUpdates);
                }
                if Self::app_update_install_enabled(app_update) {
                    rows.push(SettingsRow::InstallOrRestart);
                }
                if Self::app_update_show_repair(app_update) {
                    rows.push(SettingsRow::RepairLauncher);
                }
                rows
            }
            SettingsCategory::About => vec![
                SettingsRow::AboutBugReport,
                SettingsRow::AboutGameRequest,
                SettingsRow::AboutCopySystemInfo,
                SettingsRow::AboutOpenLogs,
                SettingsRow::AboutWebsite,
                SettingsRow::AboutGithubRepo,
                SettingsRow::AboutDolphinProton,
                SettingsRow::AboutDolphinHud,
            ],
        }
    }

    /// Handles gamepad navigation, value stepping, activation, and back capture.
    pub fn handle_gamepad_command(
        &mut self,
        cmd: GamepadCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.hud_preview_lightbox_open {
            if matches!(cmd, GamepadCommand::Back | GamepadCommand::Confirm) {
                self.close_hud_preview_lightbox(cx);
            }
            return true;
        }
        if self.text_edit.is_editing() {
            if matches!(cmd, GamepadCommand::Back) {
                return self.exit_text_edit(window, cx);
            }
            return false;
        }

        if self.has_inline_confirmation() {
            let count = self.inline_prompt_choice_count(cx).max(2);
            return match cmd {
                GamepadCommand::Navigate(Direction::Left) => {
                    self.inline_prompt_choice = (self.inline_prompt_choice + count - 1) % count;
                    cx.notify();
                    true
                }
                GamepadCommand::Navigate(Direction::Right) => {
                    self.inline_prompt_choice = (self.inline_prompt_choice + 1) % count;
                    cx.notify();
                    true
                }
                GamepadCommand::Confirm => {
                    if self.inline_prompt_choice == 0 {
                        self.cancel_inline_confirmation(cx);
                    } else {
                        self.execute_inline_confirmation(cx);
                    }
                    true
                }
                GamepadCommand::Back => {
                    self.cancel_inline_confirmation(cx);
                    true
                }
                GamepadCommand::Navigate(_) => true,
                _ => false,
            };
        }

        match self.active_zone {
            SettingsFocusZone::Rail => match cmd {
                GamepadCommand::Navigate(Direction::Up) => {
                    self.step_category(-1, cx);
                    true
                }
                GamepadCommand::Navigate(Direction::Down) => {
                    self.step_category(1, cx);
                    true
                }
                GamepadCommand::Navigate(Direction::Right) | GamepadCommand::Confirm => {
                    let rows = self.focus_rows(cx);
                    if let Some(first) = rows.first().cloned() {
                        self.active_zone = SettingsFocusZone::Content;
                        self.focused_row = Some(first.clone());
                        self.pending_scroll_to_focus = true;
                        let _ = self.ensure_focused_visible(&first, cx);
                        cx.notify();
                    }
                    true
                }
                GamepadCommand::ScrollY(delta) => {
                    let step = cx.global::<DesignTokens>().scale.gamepad_scroll_step();
                    scroll_handle_by_gamepad(&self.scroll_handle, delta, step);
                    cx.notify();
                    true
                }
                GamepadCommand::Back => false,
                _ => false,
            },
            SettingsFocusZone::Content => match cmd {
                GamepadCommand::ScrollY(delta) => {
                    let step = cx.global::<DesignTokens>().scale.gamepad_scroll_step();
                    scroll_handle_by_gamepad(&self.scroll_handle, delta, step);
                    cx.notify();
                    true
                }
                GamepadCommand::Navigate(Direction::Up) => {
                    self.move_content_row(-1, cx);
                    true
                }
                GamepadCommand::Navigate(Direction::Down) => {
                    self.move_content_row(1, cx);
                    true
                }
                GamepadCommand::Navigate(Direction::Left) => {
                    let row = self.current_content_row(cx);
                    if let Some(row) = row {
                        if row.is_horizontal_control() {
                            self.step_horizontal_row(&row, -1, cx);
                            cx.notify();
                        } else {
                            self.active_zone = SettingsFocusZone::Rail;
                            self.focused_row = None;
                            self.pending_scroll_to_focus = false;
                            cx.notify();
                        }
                    } else {
                        self.active_zone = SettingsFocusZone::Rail;
                        self.focused_row = None;
                        self.pending_scroll_to_focus = false;
                        cx.notify();
                    }
                    true
                }
                GamepadCommand::Navigate(Direction::Right) => {
                    if let Some(row) = self.current_content_row(cx)
                        && row.is_horizontal_control()
                    {
                        self.step_horizontal_row(&row, 1, cx);
                        cx.notify();
                    }
                    true
                }
                GamepadCommand::Confirm => {
                    if let Some(row) = self.current_content_row(cx) {
                        self.focused_row = Some(row.clone());
                        self.activate_row(row, window, cx);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                }
                GamepadCommand::Back => {
                    self.active_zone = SettingsFocusZone::Rail;
                    self.focused_row = None;
                    self.pending_scroll_to_focus = false;
                    cx.notify();
                    true
                }
                _ => false,
            },
        }
    }

    fn reset_content_scroll(&self) {
        let mut offset = self.scroll_handle.offset();
        offset.y = Pixels::from(0.0);
        self.scroll_handle.set_offset(offset);
    }

    fn select_category(&mut self, category: SettingsCategory, cx: &mut Context<Self>) {
        if self.active_category != category {
            self.active_category = category;
            self.focused_row = None;
            self.pending_scroll_to_focus = false;
            self.text_edit.reset();
            self.state.clear_all_delete_prompts();
            self.inline_prompt_choice = 0;
            self.reset_content_scroll();
        }
        self.active_zone = SettingsFocusZone::Rail;
        cx.notify();
    }

    fn step_category(&mut self, delta: isize, cx: &mut Context<Self>) {
        let current_idx = SettingsCategory::ALL
            .iter()
            .position(|&c| c == self.active_category)
            .unwrap_or(0) as isize;
        let max_idx = (SettingsCategory::ALL.len() - 1) as isize;
        let next_idx = (current_idx + delta).clamp(0, max_idx) as usize;
        let next_cat = SettingsCategory::ALL[next_idx];
        if next_cat != self.active_category {
            self.active_category = next_cat;
            self.focused_row = None;
            self.pending_scroll_to_focus = false;
            self.text_edit.reset();
            self.state.clear_all_delete_prompts();
            self.inline_prompt_choice = 0;
            self.reset_content_scroll();
            cx.notify();
        }
    }

    fn current_content_row(&self, cx: &App) -> Option<SettingsRow> {
        let rows = self.focus_rows(cx);
        if rows.is_empty() {
            return None;
        }
        self.focused_row
            .as_ref()
            .filter(|r| rows.contains(r))
            .cloned()
            .or_else(|| rows.first().cloned())
    }

    fn move_content_row(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.focus_rows(cx);
        if rows.is_empty() {
            self.active_zone = SettingsFocusZone::Rail;
            self.focused_row = None;
            self.pending_scroll_to_focus = false;
            cx.notify();
            return;
        }
        let current_idx = self
            .focused_row
            .as_ref()
            .and_then(|r| rows.iter().position(|item| item == r))
            .unwrap_or(0) as isize;
        let max_idx = (rows.len() - 1) as isize;
        let next_idx = (current_idx + delta).clamp(0, max_idx) as usize;
        let next = rows[next_idx].clone();
        self.focused_row = Some(next.clone());
        self.pending_scroll_to_focus = true;
        let _ = self.ensure_focused_visible(&next, cx);
        cx.notify();
    }

    fn ensure_focused_visible(&mut self, row: &SettingsRow, cx: &App) -> bool {
        let bounds_map = self.focus_bounds.borrow();
        let Some(rect) = bounds_map.get(row) else {
            return false;
        };
        let rows = self.focus_rows(cx);
        let is_first = rows.first() == Some(row);
        let is_last = rows.last() == Some(row);
        if scroll_rect_into_view(&self.scroll_handle, *rect, is_first, is_last, 28.0) {
            self.pending_scroll_to_focus = false;
            true
        } else {
            false
        }
    }

    fn is_row_focused(&self, row: &SettingsRow, cx: &App) -> bool {
        should_show_focus_ring(cx)
            && self.active_zone == SettingsFocusZone::Content
            && !self.has_inline_confirmation()
            && self.focused_row.as_ref() == Some(row)
    }

    fn step_horizontal_row(
        &mut self,
        row: &SettingsRow,
        delta: i8,
        cx: &mut Context<Self>,
    ) {
        match row {
            SettingsRow::AfterLaunch => {
                let options = after_launch_options();
                let current = self.state.after_launch();
                let idx = options
                    .iter()
                    .position(|&(_, _, action)| action == current)
                    .unwrap_or(0) as isize;
                let next_idx = (idx + isize::from(delta)).clamp(0, options.len() as isize - 1);
                let (_, _, next_action) = options[next_idx as usize];
                self.set_after_launch(next_action, cx);
            }
            SettingsRow::DownloadWorkers => {
                let current = self.session.read(cx).global_settings.download_workers;
                let next = step_download_workers(current, delta);
                self.set_download_workers(next, cx);
            }
            SettingsRow::SpeedLimit => {
                let current = self.session.read(cx).global_settings.max_download_speed_kbps;
                let next = step_speed_limit_kbps(current, delta);
                self.set_speed_limit_kbps(next, cx);
            }
            SettingsRow::GamepadModeUi => {
                let next = delta > 0;
                if self.gamepad_mode_ui_toggle.read(cx).checked != next {
                    self.gamepad_mode_ui_toggle.update(cx, |t, cx| {
                        t.checked = next;
                        cx.notify();
                    });
                    self.set_gamepad_mode_ui(next, cx);
                }
            }
            SettingsRow::UpdateChannel => {
                // Stable channel is Coming Soon; keep channel on Beta.
                if self.state.update_channel() != UpdateChannel::Beta {
                    self.set_update_channel(UpdateChannel::Beta, cx);
                }
            }
            _ => {}
        }
    }

    fn activate_row(&mut self, row: SettingsRow, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            SettingsRow::GamepadModeUi => {
                let next = !self.gamepad_mode_ui_toggle.read(cx).checked;
                self.gamepad_mode_ui_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_gamepad_mode_ui(next, cx);
            }
            SettingsRow::UiSoundEffects => {
                let next = !self.ui_sound_effects_toggle.read(cx).checked;
                self.ui_sound_effects_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_ui_sound_effects(next, cx);
            }
            SettingsRow::StartupVideo => {
                let next = !self.startup_video_toggle.read(cx).checked;
                self.startup_video_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_startup_video_enabled(next, cx);
            }
            SettingsRow::NavigationGuide => {
                let next = !self.navigation_guide_toggle.read(cx).checked;
                self.navigation_guide_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_show_navigation_guide(next, cx);
            }
            SettingsRow::BrandLogo => {
                let next = !self.brand_logo_toggle.read(cx).checked;
                self.brand_logo_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_show_brand_logo(next, cx);
            }
            SettingsRow::AfterLaunch => {
                let options = after_launch_options();
                let current = self.state.after_launch();
                let idx = options
                    .iter()
                    .position(|&(_, _, action)| action == current)
                    .unwrap_or(0);
                let next_idx = (idx + 1) % options.len();
                self.set_after_launch(options[next_idx].2, cx);
            }
            SettingsRow::SteamGridDbApiKey => {
                self.text_edit.enter();
                self.steamgriddb_api_key_input
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            SettingsRow::SteamGridDbApiHelpLink => {
                Self::open_steamgriddb_api_prefs_url();
            }
            SettingsRow::DownloadWorkers => {
                let current = self.session.read(cx).global_settings.download_workers;
                let next = if current >= 8 {
                    1
                } else {
                    step_download_workers(current, 1)
                };
                self.set_download_workers(next, cx);
            }
            SettingsRow::SpeedLimit => {
                let current = self.session.read(cx).global_settings.max_download_speed_kbps;
                let max_preset = *dolphin_launcher_settings::SPEED_LIMIT_PRESETS_KBPS
                    .last()
                    .unwrap_or(&102_400);
                let next = if current >= max_preset {
                    0
                } else {
                    step_speed_limit_kbps(current, 1)
                };
                self.set_speed_limit_kbps(next, cx);
            }
            SettingsRow::AllowWhilePlaying => {
                let next = !self.allow_downloads_while_playing_toggle.read(cx).checked;
                self.allow_downloads_while_playing_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_allow_downloads_while_playing(next, cx);
            }
            SettingsRow::DefaultInstallDir => {
                self.browse_directory(true, cx);
            }
            SettingsRow::DefaultPrefixDir => {
                self.browse_directory(false, cx);
            }
            SettingsRow::ProtonCheckUpdate => {
                self.check_proton_update(cx);
            }
            SettingsRow::ProtonInstallOrUpdate => {
                let proton = self.session.read(cx).native_proton.clone();
                if !Self::proton_update_disabled(&proton) {
                    self.install_or_update_proton(cx);
                }
            }
            SettingsRow::ProtonRepair => {
                self.repair_proton(cx);
            }
            SettingsRow::HudPreviewOverview => {
                self.open_hud_preview_lightbox(cx);
            }
            SettingsRow::HudCheckUpdate => {
                self.check_dolphin_hud_update(cx);
            }
            SettingsRow::HudInstallOrUpdate => {
                let hud = self.session.read(cx).dolphin_hud.clone();
                if !Self::hud_update_disabled(&hud) {
                    self.install_or_update_dolphin_hud(cx);
                }
            }
            SettingsRow::HudRepair => {
                self.repair_dolphin_hud(cx);
            }
            SettingsRow::HudDelete => {
                self.state.request_delete_hud();
                self.inline_prompt_choice = 0;
                self.pending_scroll_to_focus = true;
            }
            SettingsRow::XxmiMasterToggle => {
                let next = !self.session.read(cx).xxmi.enabled;
                self.xxmi_master_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_xxmi_enabled(next, cx);
            }
            SettingsRow::XxmiCheckUpdates => {
                self.check_xxmi_updates(cx);
            }
            SettingsRow::XxmiDelete => {
                self.state.request_xxmi_delete_menu();
                self.inline_prompt_choice = 0;
                self.pending_scroll_to_focus = true;
            }
            SettingsRow::XxmiDownloadPackage(pkg) => {
                self.request_or_download_xxmi_package(pkg, cx);
            }
            SettingsRow::XxmiUpdatePackage(pkg) => {
                self.download_or_update_xxmi_package(pkg, cx);
            }
            SettingsRow::XxmiGameToggle(pkg) => {
                if let Some(game_id) = pkg.game_id() {
                    let current = self
                        .session
                        .read(cx)
                        .xxmi
                        .package(pkg)
                        .is_some_and(|p| p.enabled);
                    let next = !current;
                    if let Some(toggle) = self.xxmi_game_toggles.get(&pkg) {
                        toggle.update(cx, |t, cx| {
                            t.checked = next;
                            cx.notify();
                        });
                    }
                    self.set_xxmi_game_enabled(game_id.to_string(), next, cx);
                }
            }
            SettingsRow::XxmiOpenModsDir(pkg) => {
                if let Some(game_id) = pkg.game_id() {
                    self.open_xxmi_mods_dir(game_id.to_string(), cx);
                }
            }
            SettingsRow::XxmiDeletePackage(pkg) => {
                let (installed, has_old_data, can_delete) = {
                    let sess = self.session.read(cx);
                    let overview = &sess.xxmi;
                    let any_busy = overview.packages.iter().any(|p| p.busy) || overview.nrmm.busy;
                    let state = overview.package(pkg);
                    let installed = state.is_some_and(|p| p.installed);
                    let has_old_data = state.is_some_and(|p| p.has_existing_user_data);
                    let can_delete = !overview.checking_updates
                        && !any_busy
                        && sess.running_state == RunningState::Idle
                        && (installed || has_old_data);
                    (installed, has_old_data, can_delete)
                };
                if can_delete {
                    if installed {
                        self.state.request_xxmi_package_delete_menu(pkg);
                    } else if has_old_data {
                        self.state
                            .request_xxmi_package_delete_confirm(pkg, XxmiDeleteMode::CleanRemove);
                    }
                    self.inline_prompt_choice = 0;
                    self.pending_scroll_to_focus = true;
                }
            }
            SettingsRow::NrmmDownloadOrUpdate => {
                self.download_or_update_nrmm(cx);
            }
            SettingsRow::NrmmLaunch => {
                self.launch_nrmm(cx);
            }
            SettingsRow::NrmmAutoLaunchToggle => {
                let nrmm = &self.session.read(cx).xxmi.nrmm;
                if nrmm.installed {
                    let next = !nrmm.auto_launch;
                    self.nrmm_auto_launch_toggle.update(cx, |t, cx| {
                        t.checked = next;
                        cx.notify();
                    });
                    self.set_nrmm_auto_launch(next, cx);
                }
            }
            SettingsRow::UpdateChannel => {
                // Stable channel is Coming Soon; ensure channel stays on Beta.
                if self.state.update_channel() != UpdateChannel::Beta {
                    self.set_update_channel(UpdateChannel::Beta, cx);
                }
            }
            SettingsRow::AutoCheckUpdates => {
                let next = !self.auto_check_updates_toggle.read(cx).checked;
                self.auto_check_updates_toggle.update(cx, |t, cx| {
                    t.checked = next;
                    cx.notify();
                });
                self.set_auto_check_updates(next, cx);
            }
            SettingsRow::CheckForUpdates => {
                self.check_app_update(cx);
            }
            SettingsRow::InstallOrRestart => {
                self.install_or_restart_app_update(cx);
            }
            SettingsRow::RepairLauncher => {
                self.repair_app_update(cx);
            }
            SettingsRow::OpenSharedPrefix(prefix_name) => {
                if let Some(path) = self
                    .session
                    .read(cx)
                    .prefixes
                    .iter()
                    .find(|p| p.name == prefix_name && p.is_shared)
                    .map(|p| p.path.clone())
                {
                    self.open_external_dir(path, cx);
                }
            }
            SettingsRow::OpenGameInPrefix(prefix_name, install_id) => {
                if let Some(prefix_path) = self
                    .session
                    .read(cx)
                    .prefixes
                    .iter()
                    .find(|p| p.name == prefix_name && p.is_shared)
                    .map(|p| p.path.clone())
                {
                    let game_id = self
                        .library
                        .read(cx)
                        .installs
                        .iter()
                        .find(|c| c.id == install_id)
                        .map(|c| c.game_id.clone())
                        .unwrap_or(install_id);
                    let dir = resolve_existing_game_prefix_dir(&prefix_path, &game_id);
                    self.open_external_dir(dir, cx);
                }
            }
            SettingsRow::DeleteGameInPrefix(prefix_name, install_id) => {
                self.state
                    .request_delete_game_in_prefix(prefix_name, install_id);
                self.inline_prompt_choice = 0;
                self.pending_scroll_to_focus = true;
            }
            SettingsRow::OpenLegacyPrefix(prefix_name) => {
                if let Some(path) = self
                    .session
                    .read(cx)
                    .prefixes
                    .iter()
                    .find(|p| p.name == prefix_name && !p.is_shared)
                    .map(|p| p.path.clone())
                {
                    self.open_external_dir(path, cx);
                }
            }
            SettingsRow::DeleteLegacyPrefix(prefix_name) => {
                if let Some(pfx) = self
                    .session
                    .read(cx)
                    .prefixes
                    .iter()
                    .find(|p| p.name == prefix_name && !p.is_shared)
                    .cloned()
                {
                    self.state.request_delete_prefix(pfx);
                    self.inline_prompt_choice = 0;
                    self.pending_scroll_to_focus = true;
                }
            }
            SettingsRow::AboutBugReport => open_external_url(BUG_REPORT_ISSUE_URL),
            SettingsRow::AboutGameRequest => open_external_url(GAME_REQUEST_ISSUE_URL),
            SettingsRow::AboutCopySystemInfo => self.copy_system_info(cx),
            SettingsRow::AboutOpenLogs => open_launcher_logs_dir(),
            SettingsRow::AboutWebsite => open_external_url(ABOUT_WEBSITE_URL),
            SettingsRow::AboutGithubRepo => open_external_url(ABOUT_GITHUB_URL),
            SettingsRow::AboutDolphinProton => open_external_url(ABOUT_PROTON_REPO_URL),
            SettingsRow::AboutDolphinHud => {
                self.open_external_url_via_backend(ABOUT_HUD_REPO_URL, cx);
            }
        }
    }

    fn cancel_inline_confirmation(&mut self, cx: &mut Context<Self>) -> bool {
        let mut cancelled = false;
        if self.state.step_back_xxmi_delete_prompt() {
            cancelled = true;
        } else if let Some((pkg, prompt)) = self.state.xxmi_package_delete_prompt() {
            let installed = self
                .session
                .read(cx)
                .xxmi
                .package(pkg)
                .is_some_and(|p| p.installed);
            if matches!(prompt, XxmiDeletePrompt::Confirm(_)) && !installed {
                self.state.cancel_xxmi_package_delete();
            } else {
                self.state.step_back_xxmi_package_delete_prompt();
            }
            cancelled = true;
        } else if self.state.has_any_delete_or_reinstall_prompt() {
            self.state.clear_all_delete_prompts();
            cancelled = true;
        }
        if cancelled {
            self.inline_prompt_choice = 0;
            cx.notify();
        }
        cancelled
    }

    fn execute_inline_confirmation(&mut self, cx: &mut Context<Self>) {
        let choice = self.inline_prompt_choice;
        self.inline_prompt_choice = 0;
        if let Some(target) = self.state.confirm_delete_prefix().cloned() {
            self.delete_prefix_confirmed(target.name, cx);
        } else if let Some((pfx, install_id)) = self.state.confirm_delete_game_in_prefix().cloned()
        {
            self.delete_game_data_in_prefix_confirmed(pfx, install_id, cx);
        } else if self.state.consume_delete_hud_confirmation() {
            self.delete_dolphin_hud_confirmed(cx);
        } else if let Some(prompt) = self.state.xxmi_delete_prompt() {
            match prompt {
                XxmiDeletePrompt::ChooseMode => {
                    let has_runtime = self.session.read(cx).xxmi.has_any_installed_runtime();
                    let mode = match (has_runtime, choice) {
                        (true, 1) => Some(XxmiDeleteMode::RuntimeOnly),
                        (true, 2) | (false, 1) => Some(XxmiDeleteMode::CleanRemove),
                        _ => None,
                    };
                    if let Some(mode) = mode {
                        self.state.select_xxmi_delete_mode(mode);
                        self.pending_scroll_to_focus = true;
                        cx.notify();
                    }
                }
                XxmiDeletePrompt::Confirm(mode) => {
                    if self.state.consume_xxmi_delete_confirmation().is_some() {
                        self.delete_xxmi_confirmed(mode, cx);
                    }
                }
            }
        } else if let Some((_pkg, prompt)) = self.state.xxmi_package_delete_prompt() {
            match prompt {
                XxmiDeletePrompt::ChooseMode => {
                    let mode = match choice {
                        1 => Some(XxmiDeleteMode::RuntimeOnly),
                        2 => Some(XxmiDeleteMode::CleanRemove),
                        _ => None,
                    };
                    if let Some(mode) = mode {
                        self.state.choose_xxmi_package_delete_mode(mode);
                        self.pending_scroll_to_focus = true;
                        cx.notify();
                    }
                }
                XxmiDeletePrompt::Confirm(_) => {
                    if let Some((confirmed_pkg, mode)) =
                        self.state.take_confirmed_xxmi_package_delete()
                    {
                        self.delete_xxmi_package_confirmed(confirmed_pkg, mode, cx);
                    }
                }
            }
        } else if let Some(pkg) = self.state.consume_xxmi_reinstall_prompt() {
            let clean = choice == 2;
            self.download_or_update_xxmi_package_with_options(pkg, clean, cx);
        }
    }

    fn sync_from_session(&mut self, next: &GlobalSettings, cx: &mut Context<Self>) {
        let sgdb_changed =
            self.state.last_synced_settings().steamgriddb_api_key != next.steamgriddb_api_key;
        if let Some(diff) = self.state.sync_from_session(next) {
            if let Some(allow) = diff.allow_downloads_while_playing {
                self.allow_downloads_while_playing_toggle.update(cx, |t, cx| {
                    t.checked = allow;
                    cx.notify();
                });
            }
            if let Some(gamepad_mode) = diff.gamepad_mode_ui {
                self.gamepad_mode_ui_toggle.update(cx, |t, cx| {
                    t.checked = gamepad_mode;
                    cx.notify();
                });
            }
            if let Some(ui_sfx) = diff.ui_sound_effects {
                self.ui_sound_effects_toggle.update(cx, |t, cx| {
                    t.checked = ui_sfx;
                    cx.notify();
                });
            }
            if let Some(startup_video) = diff.startup_video_enabled {
                self.startup_video_toggle.update(cx, |t, cx| {
                    t.checked = startup_video;
                    cx.notify();
                });
            }
            if let Some(show_guide) = diff.show_navigation_guide {
                self.navigation_guide_toggle.update(cx, |t, cx| {
                    t.checked = show_guide;
                    cx.notify();
                });
            }
            if let Some(show_logo) = diff.show_brand_logo {
                self.brand_logo_toggle.update(cx, |t, cx| {
                    t.checked = show_logo;
                    cx.notify();
                });
            }
            if let Some(auto_check) = diff.auto_check_updates {
                self.auto_check_updates_toggle.update(cx, |t, cx| {
                    t.checked = auto_check;
                    cx.notify();
                });
            }
        }
        if sgdb_changed {
            self.steamgriddb_api_key_input
                .update(cx, |ti, cx| ti.set_text(next.steamgriddb_api_key.clone(), cx));
            if !next.steamgriddb_api_key.trim().is_empty()
                && self.focused_row == Some(SettingsRow::SteamGridDbApiHelpLink)
            {
                self.focused_row = Some(SettingsRow::SteamGridDbApiKey);
            }
        }
        cx.notify();
    }

    fn spawn_update_global_settings(
        &self,
        patch: GlobalSettingsPatch,
        error_title: &'static str,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend.update_global_settings(patch).await {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        error_title,
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn set_gamepad_mode_ui(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_gamepad_mode_ui(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.gamepad_mode_ui = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update Gamepad Mode UI setting", cx);
        cx.notify();
    }

    fn set_ui_sound_effects(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_ui_sound_effects(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.ui_sound_effects = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update UI sound effects setting", cx);
        cx.notify();
    }

    fn set_startup_video_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_startup_video_enabled(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.startup_video_enabled = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update startup video setting", cx);
        cx.notify();
    }

    fn set_show_navigation_guide(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_show_navigation_guide(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.show_navigation_guide = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update navigation guide setting", cx);
        cx.notify();
    }

    fn set_show_brand_logo(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_show_brand_logo(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.show_brand_logo = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update launcher logo setting", cx);
        cx.notify();
    }

    fn set_after_launch(&mut self, action: AfterLaunchAction, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_after_launch(action) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.after_launch = action;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update After Launch setting", cx);
        cx.notify();
    }

    fn open_steamgriddb_api_prefs_url() {
        let _ = std::process::Command::new("xdg-open")
            .arg(STEAMGRIDDB_API_PREFS_URL)
            .spawn();
    }

    /// Saves or clears the optional SteamGridDB API key in `config.json`.
    pub fn save_steamgriddb_api_key(&mut self, clear: bool, cx: &mut Context<Self>) {
        let key = if clear {
            self.steamgriddb_api_key_input
                .update(cx, |ti, cx| ti.set_text(String::new(), cx));
            String::new()
        } else {
            self.steamgriddb_api_key_input
                .read(cx)
                .text()
                .trim()
                .to_string()
        };

        self.session.update(cx, |sess, cx| {
            sess.global_settings.steamgriddb_api_key = key.clone();
            cx.notify();
        });

        if !key.is_empty() && self.focused_row == Some(SettingsRow::SteamGridDbApiHelpLink) {
            self.focused_row = Some(SettingsRow::SteamGridDbApiKey);
        }

        let patch = GlobalSettingsPatch {
            steamgriddb_api_key: Some(key),
            ..Default::default()
        };

        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_this, cx| match backend.update_global_settings(patch).await {
            Ok(()) => {
                session.update(cx, |sess, cx| {
                    sess.push_toast(
                        if clear {
                            "SteamGridDB API key cleared."
                        } else {
                            "SteamGridDB API key saved."
                        },
                        false,
                    );
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to save SteamGridDB API key",
                        true,
                        Some(err.to_string()),
                        "ui::settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn set_download_workers(&mut self, workers: u8, cx: &mut Context<Self>) {
        let clamped = workers.clamp(1, 8);
        if self.session.read(cx).global_settings.download_workers == clamped {
            return;
        }
        self.session.update(cx, |sess, cx| {
            sess.global_settings.download_workers = clamped;
            cx.notify();
        });
        let patch = GlobalSettingsPatch {
            download_workers: Some(clamped),
            ..Default::default()
        };
        self.spawn_update_global_settings(patch, "Failed to update download workers", cx);
        cx.notify();
    }

    fn set_speed_limit_kbps(&mut self, kbps: u64, cx: &mut Context<Self>) {
        if self.session.read(cx).global_settings.max_download_speed_kbps == kbps {
            return;
        }
        self.session.update(cx, |sess, cx| {
            sess.global_settings.max_download_speed_kbps = kbps;
            cx.notify();
        });
        let patch = GlobalSettingsPatch {
            max_download_speed_kbps: Some(kbps),
            ..Default::default()
        };
        self.spawn_update_global_settings(patch, "Failed to update speed limit", cx);
        cx.notify();
    }

    fn set_allow_downloads_while_playing(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_allow_downloads_while_playing(allow) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.allow_downloads_while_playing = allow;
            cx.notify();
        });
        self.spawn_update_global_settings(
            patch,
            "Failed to update download-while-playing setting",
            cx,
        );
        cx.notify();
    }

    fn browse_directory(&self, is_install_dir: bool, cx: &mut Context<Self>) {
        let prompt_label = if is_install_dir {
            "Select Default Install Directory"
        } else {
            "Select Default Prefix Directory"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt_label.into()),
        });
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Some(path_str) = rx
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .and_then(|paths| paths.first().map(|p| p.to_string_lossy().to_string()))
            {
                let (install_dir, prefix_dir) = session.update(cx, |sess, cx| {
                    if is_install_dir {
                        sess.global_settings.default_install_dir = path_str;
                    } else {
                        sess.global_settings.default_prefix_dir = path_str;
                    }
                    cx.notify();
                    (
                        sess.global_settings.default_install_dir.clone(),
                        sess.global_settings.default_prefix_dir.clone(),
                    )
                });
                let patch = LauncherSettingsState::build_file_paths_patch(&install_dir, &prefix_dir);
                if let Err(err) = backend.update_global_settings(patch).await {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            "Failed to save folder paths",
                            true,
                            Some(err.to_string()),
                            "ui::gamepad_settings",
                        );
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn sync_xxmi_toggles_from_session(&mut self, cx: &mut Context<Self>) {
        let overview = self.session.read(cx).xxmi.clone();
        self.xxmi_master_toggle.update(cx, |t, cx| {
            if t.checked != overview.enabled {
                t.checked = overview.enabled;
                cx.notify();
            }
        });
        for (&pkg_id, toggle) in &self.xxmi_game_toggles {
            let state = overview.package(pkg_id);
            let installed = state.is_some_and(|p| p.installed);
            let enabled = state.is_some_and(|p| p.installed && p.enabled);
            toggle.update(cx, |t, cx| {
                let mut changed = false;
                if t.disabled != !installed {
                    t.disabled = !installed;
                    changed = true;
                }
                if t.checked != enabled {
                    t.checked = enabled;
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
        }
        let nrmm_installed = overview.nrmm.installed;
        let nrmm_auto = nrmm_installed && overview.nrmm.auto_launch;
        self.nrmm_auto_launch_toggle.update(cx, |t, cx| {
            let mut changed = false;
            if t.disabled != !nrmm_installed {
                t.disabled = !nrmm_installed;
                changed = true;
            }
            if t.checked != nrmm_auto {
                t.checked = nrmm_auto;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
    }

    fn set_xxmi_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.set_xxmi_enabled(enabled).await {
            Ok(overview) => {
                session.update(cx, |sess, cx| {
                    sess.set_xxmi(overview);
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to update XXMI master toggle",
                        true,
                        Some(err.to_string()),
                        "ui::settings_xxmi",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn set_xxmi_game_enabled(&mut self, game_id: String, enabled: bool, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            match backend.set_xxmi_game_enabled(&game_id, enabled).await {
                Ok(overview) => {
                    session.update(cx, |sess, cx| {
                        sess.set_xxmi(overview);
                        cx.notify();
                    });
                }
                Err(err) => {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            format!("Cannot update XXMI for {game_id}: {err}"),
                            true,
                            Some(err.to_string()),
                            "ui::settings_xxmi",
                        );
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn check_xxmi_updates(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.check_xxmi_updates().await {
            Ok(overview) => {
                session.update(cx, |sess, cx| {
                    sess.set_xxmi(overview);
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to check XXMI updates",
                        true,
                        Some(err.to_string()),
                        "ui::settings_xxmi",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn request_or_download_xxmi_package(
        &mut self,
        pkg: dolphin_domain::XxmiPackageId,
        cx: &mut Context<Self>,
    ) {
        let has_old_data = self
            .session
            .read(cx)
            .xxmi
            .package(pkg)
            .is_some_and(|p| !p.installed && p.has_existing_user_data);
        if has_old_data {
            self.state.request_xxmi_reinstall_prompt(pkg);
            self.inline_prompt_choice = 0;
            self.pending_scroll_to_focus = true;
            cx.notify();
        } else {
            self.download_or_update_xxmi_package_with_options(pkg, false, cx);
        }
    }

    fn download_or_update_xxmi_package(
        &mut self,
        pkg: dolphin_domain::XxmiPackageId,
        cx: &mut Context<Self>,
    ) {
        self.download_or_update_xxmi_package_with_options(pkg, false, cx);
    }

    fn download_or_update_xxmi_package_with_options(
        &mut self,
        pkg: dolphin_domain::XxmiPackageId,
        clean_existing_user_data: bool,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            match backend
                .download_or_update_xxmi_package_with_options(pkg, clean_existing_user_data)
                .await
            {
                Ok(overview) => {
                    session.update(cx, |sess, cx| {
                        sess.set_xxmi(overview);
                        cx.notify();
                    });
                }
                Err(err) => {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            format!(
                                "Failed to download {} ({})",
                                pkg.display_name(),
                                pkg.short_code()
                            ),
                            true,
                            Some(err.to_string()),
                            "ui::settings_xxmi",
                        );
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn delete_xxmi_confirmed(&mut self, mode: XxmiDeleteMode, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.delete_xxmi(mode).await {
            Ok(overview) => {
                session.update(cx, |sess, cx| {
                    sess.set_xxmi(overview);
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to delete XXMI Mods",
                        true,
                        Some(err.to_string()),
                        "ui::settings_xxmi",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn delete_xxmi_package_confirmed(
        &mut self,
        pkg: dolphin_domain::XxmiPackageId,
        mode: XxmiDeleteMode,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(
            async move |_, cx| match backend.delete_xxmi_package(pkg, mode).await {
                Ok(overview) => {
                    session.update(cx, |sess, cx| {
                        sess.set_xxmi(overview);
                        cx.notify();
                    });
                }
                Err(err) => {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            format!("Failed to delete {} ({})", pkg.display_name(), pkg.short_code()),
                            true,
                            Some(err.to_string()),
                            "ui::settings_xxmi",
                        );
                        cx.notify();
                    });
                }
            },
        )
        .detach();
    }

    fn open_xxmi_mods_dir(&mut self, game_id: String, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend.open_xxmi_mods_dir(&game_id).await {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to open XXMI Mods folder",
                        true,
                        Some(err.to_string()),
                        "ui::settings_xxmi",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn download_or_update_nrmm(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.download_or_update_nrmm().await {
            Ok(overview) => {
                session.update(cx, |sess, cx| {
                    sess.set_xxmi(overview);
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to download No Reload Mod Manager",
                        true,
                        Some(err.to_string()),
                        "ui::settings_nrmm",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn launch_nrmm(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend.launch_nrmm().await {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to launch No Reload Mod Manager",
                        true,
                        Some(err.to_string()),
                        "ui::settings_nrmm",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn set_nrmm_auto_launch(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.set_nrmm_auto_launch(enabled).await {
            Ok(overview) => {
                session.update(cx, |sess, cx| {
                    sess.set_xxmi(overview);
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        format!("Cannot update NRMM Auto-Launch: {err}"),
                        true,
                        Some(err.to_string()),
                        "ui::settings_nrmm",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn check_proton_update(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.check_proton_update().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.native_proton = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to check for Dolphin Proton updates",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn install_or_update_proton(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.install_or_update_proton().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.native_proton = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to install/update Dolphin Proton",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn repair_proton(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.repair_proton().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.native_proton = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to repair Dolphin Proton",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn proton_operation_active(proton: &NativeProtonStatus) -> bool {
        matches!(
            proton.operation,
            ProtonOperationState::Checking
                | ProtonOperationState::Downloading { .. }
                | ProtonOperationState::Verifying
                | ProtonOperationState::Extracting
        )
    }

    fn proton_show_repair(proton: &NativeProtonStatus) -> bool {
        proton.installed
            || proton.health == ProtonHealth::Corrupted
            || matches!(proton.operation, ProtonOperationState::Failed(_))
    }

    fn proton_actions_disabled(
        proton: &NativeProtonStatus,
        running_state: RunningState,
    ) -> bool {
        let op_active = Self::proton_operation_active(proton);
        let game_running = running_state != RunningState::Idle;
        let env_managed = proton.externally_managed
            && proton.path.as_deref() != Some("/usr/share/dolphin-proton");
        op_active || game_running || env_managed
    }

    fn proton_update_disabled(proton: &NativeProtonStatus) -> bool {
        proton.installed
            && proton.health == ProtonHealth::Healthy
            && !proton.update_available
    }

    fn check_dolphin_hud_update(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.check_dolphin_hud_update().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.dolphin_hud = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to check for Dolphin HUD updates",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn install_or_update_dolphin_hud(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.install_or_update_dolphin_hud().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.dolphin_hud = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to install/update Dolphin HUD",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn repair_dolphin_hud(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.repair_dolphin_hud().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.dolphin_hud = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to repair Dolphin HUD",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn delete_dolphin_hud_confirmed(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.delete_dolphin_hud().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.dolphin_hud = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to delete Dolphin HUD",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn hud_operation_active(hud: &DolphinHudStatus) -> bool {
        matches!(
            hud.operation,
            DolphinHudOperationState::Checking
                | DolphinHudOperationState::Downloading { .. }
                | DolphinHudOperationState::Verifying
                | DolphinHudOperationState::Extracting
        )
    }

    fn hud_show_repair(hud: &DolphinHudStatus) -> bool {
        hud.installed
            || hud.health == DolphinHudHealth::Corrupted
            || matches!(hud.operation, DolphinHudOperationState::Failed(_))
    }

    fn hud_show_delete(hud: &DolphinHudStatus) -> bool {
        hud.installed || hud.health == DolphinHudHealth::Corrupted
    }

    fn hud_actions_disabled(hud: &DolphinHudStatus, running_state: RunningState) -> bool {
        Self::hud_operation_active(hud) || running_state != RunningState::Idle
    }

    fn hud_update_disabled(hud: &DolphinHudStatus) -> bool {
        hud.installed
            && hud.health == DolphinHudHealth::Healthy
            && !hud.update_available
    }

    fn set_update_channel(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_update_channel(channel) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.update_channel = channel;
            sess.app_update.channel = channel;
            cx.notify();
        });
        self.spawn_update_global_settings(patch, "Failed to update launcher update channel", cx);
        cx.notify();
    }

    fn set_auto_check_updates(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(patch) = self.state.set_auto_check_updates(enabled) else {
            return;
        };
        self.session.update(cx, |sess, cx| {
            sess.global_settings.auto_check_updates = enabled;
            cx.notify();
        });
        self.spawn_update_global_settings(
            patch,
            "Failed to update startup update check setting",
            cx,
        );
        cx.notify();
    }

    fn app_update_operation_active(status: &AppUpdateStatus) -> bool {
        matches!(
            status.operation,
            AppUpdateOperationState::Checking
                | AppUpdateOperationState::Downloading { .. }
                | AppUpdateOperationState::Verifying
                | AppUpdateOperationState::Applying
        )
    }

    fn app_update_install_label(status: &AppUpdateStatus) -> &'static str {
        if status.operation == AppUpdateOperationState::ReadyToRestart {
            "Restart Now"
        } else if status.is_channel_switch {
            match status.channel {
                UpdateChannel::Beta => "Switch to Beta & Restart",
                UpdateChannel::Stable => "Switch to Stable & Restart",
            }
        } else {
            "Update & Restart"
        }
    }

    fn app_update_install_enabled(status: &AppUpdateStatus) -> bool {
        status.managed_install
            && !Self::app_update_operation_active(status)
            && (status.operation == AppUpdateOperationState::ReadyToRestart
                || status.update_available)
    }

    fn app_update_show_repair(status: &AppUpdateStatus) -> bool {
        status.managed_install
            && !Self::app_update_operation_active(status)
            && status.operation != AppUpdateOperationState::ReadyToRestart
    }

    fn check_app_update(&mut self, cx: &mut Context<Self>) {
        if Self::app_update_operation_active(&self.session.read(cx).app_update) {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.check_app_update().await {
            Ok(status) => {
                session.update(cx, |sess, cx| {
                    sess.app_update = status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to check for launcher updates",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn install_or_restart_app_update(&mut self, cx: &mut Context<Self>) {
        let status = self.session.read(cx).app_update.clone();
        if !Self::app_update_install_enabled(&status) {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        if status.operation == AppUpdateOperationState::ReadyToRestart {
            cx.spawn(async move |_, cx| {
                if let Err(err) = backend.request_restart_for_update().await {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            "Update ready — close active game or downloads to restart",
                            false,
                            Some(err.to_string()),
                            "ui::gamepad_settings",
                        );
                        cx.notify();
                    });
                }
            })
            .detach();
            return;
        }

        cx.spawn(async move |_, cx| match backend.install_app_update().await {
            Ok(next_status) => {
                let ready = next_status.operation == AppUpdateOperationState::ReadyToRestart;
                session.update(cx, |sess, cx| {
                    sess.app_update = next_status;
                    cx.notify();
                });
                if ready && let Err(err) = backend.request_restart_for_update().await {
                    session.update(cx, |sess, cx| {
                        sess.push_notification(
                            "Update ready — close active game or downloads to restart",
                            false,
                            Some(err.to_string()),
                            "ui::gamepad_settings",
                        );
                        cx.notify();
                    });
                }
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to install launcher update",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn repair_app_update(&mut self, cx: &mut Context<Self>) {
        let status = self.session.read(cx).app_update.clone();
        if !Self::app_update_show_repair(&status) {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| match backend.repair_app_update().await {
            Ok(next_status) => {
                session.update(cx, |sess, cx| {
                    sess.app_update = next_status;
                    cx.notify();
                });
            }
            Err(err) => {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to repair launcher",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_external_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend
                .open_external(dolphin_domain::ExternalTarget::OpenDir(dir))
                .await
            {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to open folder",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_external_url_via_backend(&mut self, url: &'static str, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend
                .open_external(dolphin_domain::ExternalTarget::Url(url.to_string()))
                .await
            {
                session.update(cx, |sess, cx| {
                    sess.push_notification(
                        "Failed to open link",
                        true,
                        Some(err.to_string()),
                        "ui::gamepad_settings",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn delete_prefix_confirmed(&mut self, prefix_name: String, cx: &mut Context<Self>) {
        self.state.cancel_delete_prefix();
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend.delete_prefix(&prefix_name).await {
                session.update(cx, |s, cx| {
                    s.push_notification(err.to_string(), true, None, "ui::gamepad_settings");
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn delete_game_data_in_prefix_confirmed(
        &mut self,
        prefix_name: String,
        install_id: String,
        cx: &mut Context<Self>,
    ) {
        self.state.cancel_delete_game_in_prefix();
        let backend = Arc::clone(&self.backend);
        let session = self.session.clone();
        cx.spawn(async move |_, cx| {
            if let Err(err) = backend
                .delete_game_data_in_prefix(&prefix_name, &install_id)
                .await
            {
                session.update(cx, |s, cx| {
                    s.push_notification(err.to_string(), true, None, "ui::gamepad_settings");
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn row_container(
        &self,
        id: impl Into<ElementId>,
        row: SettingsRow,
        cx: &App,
        t: &DesignTokens,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = self.is_row_focused(&row, cx);
        let bounds_map = Rc::clone(&self.focus_bounds);
        let mut el = div()
            .id(id)
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_2()
            .border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.border_subtle
            });
        if focused {
            el = el.shadow(focus_glow_shadow(t));
        }
        el.on_prepaint(move |info, _, _| {
            record_focus_bounds(&bounds_map, row.clone(), info.bounds);
        })
    }

    fn dual_row_container(
        &self,
        id: impl Into<ElementId>,
        primary_row: SettingsRow,
        secondary_row: Option<SettingsRow>,
        cx: &App,
        t: &DesignTokens,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = self.is_row_focused(&primary_row, cx)
            || secondary_row
                .as_ref()
                .is_some_and(|r| self.is_row_focused(r, cx));
        let bounds_map = Rc::clone(&self.focus_bounds);
        div()
            .id(id)
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_2()
            .border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.border_subtle
            })
            .on_prepaint(move |info, _, _| {
                record_focus_bounds(&bounds_map, primary_row.clone(), info.bounds);
                if let Some(ref sec) = secondary_row {
                    record_focus_bounds(&bounds_map, sec.clone(), info.bounds);
                }
            })
    }

    fn focus_button_wrap(&self, row: &SettingsRow, t: &DesignTokens, cx: &App) -> gpui::Div {
        let focused = self.is_row_focused(row, cx);
        let mut wrap = div()
            .rounded(t.radius.sm)
            .border_2()
            .border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
        if focused {
            wrap = wrap.shadow(focus_glow_shadow(t));
        }
        wrap
    }

    #[allow(clippy::too_many_arguments)]
    fn render_interface_mode_card(
        &self,
        id: &'static str,
        icon_path: &'static str,
        title: &'static str,
        subtitle: &'static str,
        active: bool,
        target_gamepad_mode: bool,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(t.scale.space_sm())
            .p(t.scale.space_sm())
            .rounded(t.radius.md)
            .bg(if active {
                t.colors.bg_surface_elevated
            } else {
                t.colors.bg_input
            })
            .border_1()
            .border_color(if active {
                t.colors.accent_primary
            } else {
                t.colors.border_subtle
            })
            .cursor_pointer()
            .hover(|s| s.bg(t.colors.bg_surface_elevated))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.gamepad_mode_ui_toggle.read(cx).checked != target_gamepad_mode {
                    this.gamepad_mode_ui_toggle.update(cx, |t, cx| {
                        t.checked = target_gamepad_mode;
                        cx.notify();
                    });
                    this.set_gamepad_mode_ui(target_gamepad_mode, cx);
                }
            }))
            .child(
                div()
                    .p(t.scale.space_xs())
                    .flex_shrink_0()
                    .rounded(t.radius.sm)
                    .bg(if active {
                        t.colors.accent_primary
                    } else {
                        t.colors.bg_surface
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(icon_path)
                            .size(t.scale.icon_md())
                            .text_color(if active {
                                t.colors.text_on_accent
                            } else {
                                t.colors.text_secondary
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .into_any_element()
    }

    fn render_toggle_row(
        &self,
        id: impl Into<ElementId>,
        row: SettingsRow,
        title: &'static str,
        subtitle: &'static str,
        toggle: &Entity<ToggleSwitch>,
        cx: &App,
    ) -> AnyElement {
        let t = cx.tokens();
        self.row_container(id, row, cx, t)
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child(subtitle),
                    ),
            )
            .child(toggle.clone())
            .into_any_element()
    }

    fn render_general_category(&self, t: &DesignTokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut items = Vec::new();
        let gamepad_active = self.gamepad_mode_ui_toggle.read(cx).checked;
        items.push(
            self.row_container(
                "gp_set_row_gamepad_mode_ui",
                SettingsRow::GamepadModeUi,
                cx,
                t,
            )
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Interface Mode"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Switch between desktop sidebar and full-screen controller layout"),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap(t.scale.space_sm())
                    .child(self.render_interface_mode_card(
                        "gp_set_mode_card_classic",
                        "icons/monitor.svg",
                        "Classic Mode",
                        "Desktop sidebar & mouse",
                        !gamepad_active,
                        false,
                        t,
                        cx,
                    ))
                    .child(self.render_interface_mode_card(
                        "gp_set_mode_card_gamepad",
                        "icons/gamepad.svg",
                        "Gamepad Mode",
                        "Full-screen carousel",
                        gamepad_active,
                        true,
                        t,
                        cx,
                    )),
            )
            .into_any_element(),
        );
        items.push(self.render_toggle_row(
            "gp_set_row_ui_sfx",
            SettingsRow::UiSoundEffects,
            "UI Sound Effects",
            "Navigation and confirmation audio cues",
            &self.ui_sound_effects_toggle,
            cx,
        ));
        items.push(self.render_toggle_row(
            "gp_set_row_startup_video",
            SettingsRow::StartupVideo,
            "Startup Video",
            "Play intro animation when launching",
            &self.startup_video_toggle,
            cx,
        ));
        items.push(self.render_toggle_row(
            "gp_set_row_navigation_guide",
            SettingsRow::NavigationGuide,
            "Navigation Guide Bar",
            "Show keyboard and controller button prompts at the bottom",
            &self.navigation_guide_toggle,
            cx,
        ));
        items.push(self.render_toggle_row(
            "gp_set_row_brand_logo",
            SettingsRow::BrandLogo,
            "Launcher Logo",
            "Show the Dolphin Launcher logo in the top-left corner",
            &self.brand_logo_toggle,
            cx,
        ));

        let mut lifecycle_pill = div()
            .p(t.scale.space_xxs())
            .rounded(t.radius.md)
            .bg(t.colors.bg_input)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .items_center()
            .self_start()
            .gap(t.scale.space_xxs());
        for &(label, id, action) in after_launch_options() {
            let active = self.state.after_launch() == action;
            lifecycle_pill = lifecycle_pill.child(
                Button::new(label)
                    .id(format!("gp_{id}"))
                    .tone(if active {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_after_launch(action, cx);
                    })),
            );
        }
        items.push(
            self.row_container(
                "gp_set_row_after_launch",
                SettingsRow::AfterLaunch,
                cx,
                t,
            )
            .flex()
            .flex_col()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .text_size(t.typography.sm())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_primary)
                    .child("After Launch"),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("Hide to system tray while playing to free VRAM/CPU and reopen on exit."),
            )
            .child(lifecycle_pill)
            .into_any_element(),
        );

        items.push(
            self.row_container(
                "global_set_row_steamgriddb_api_key",
                SettingsRow::SteamGridDbApiKey,
                cx,
                t,
            )
            .flex()
            .flex_col()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_xs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("SteamGridDB API Key (Optional)"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xxs())
                            .child(
                                Button::new("Clear")
                                    .id("global_settings_sgdb_clear")
                                    .tone(ButtonTone::Ghost)
                                    .size(ButtonSize::Sm)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_steamgriddb_api_key(true, cx);
                                        this.exit_text_edit(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("Save")
                                    .id("global_settings_sgdb_save")
                                    .tone(ButtonTone::Secondary)
                                    .size(ButtonSize::Sm)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_steamgriddb_api_key(false, cx);
                                        this.exit_text_edit(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(self.steamgriddb_api_key_input.clone())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("Stored locally in config.json. Leave blank to use Steam Store search without a key."),
            )
            .into_any_element(),
        );

        let sgdb_key_empty = self
            .session
            .read(cx)
            .global_settings
            .steamgriddb_api_key
            .trim()
            .is_empty();
        if sgdb_key_empty {
            items.push(
                self.row_container(
                    "global_set_row_steamgriddb_api_help_link",
                    SettingsRow::SteamGridDbApiHelpLink,
                    cx,
                    t,
                )
                .flex()
                .flex_col()
                .gap(t.scale.space_xs())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child("How to get a free SteamGridDB API Key (HD Artwork)"),
                )
                .child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.text_secondary)
                        .child("1. Sign in to SteamGridDB  2. Open Preferences → API  3. Generate your API key, paste it above, and click Save (activates immediately without restart)."),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_sm())
                        .child(
                            div()
                                .id("global_settings_sgdb_api_url_link")
                                .flex_1()
                                .min_w_0()
                                .cursor_pointer()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.accent_primary)
                                .truncate()
                                .on_click(cx.listener(|_this, _, _, _cx| {
                                    Self::open_steamgriddb_api_prefs_url();
                                }))
                                .child(STEAMGRIDDB_API_PREFS_URL),
                        )
                        .child(
                            Button::new("Get API Key")
                                .id("global_settings_sgdb_open_api_prefs")
                                .tone(ButtonTone::Secondary)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(|_this, _, _, _cx| {
                                    Self::open_steamgriddb_api_prefs_url();
                                })),
                        ),
                )
                .into_any_element(),
            );
        }

        items
    }

    fn render_downloads_category(
        &self,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let settings = &self.session.read(cx).global_settings;
        let workers = settings.download_workers.clamp(1, 8);
        let speed_kbps = settings.max_download_speed_kbps;
        let speed_label = format_speed_limit_label(speed_kbps);

        let workers_stepper = div()
            .flex()
            .items_center()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .id("gp_set_workers_minus")
                    .cursor_pointer()
                    .p(t.scale.space_xs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .hover(|s| s.bg(t.colors.bg_surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_download_workers(step_download_workers(workers, -1), cx);
                    }))
                    .child(
                        svg()
                            .path("icons/minus.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    ),
            )
            .child(
                div()
                    .px(t.scale.space_sm())
                    .text_size(t.typography.sm())
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(t.colors.text_primary)
                    .child(workers.to_string()),
            )
            .child(
                div()
                    .id("gp_set_workers_plus")
                    .cursor_pointer()
                    .p(t.scale.space_xs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .hover(|s| s.bg(t.colors.bg_surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_download_workers(step_download_workers(workers, 1), cx);
                    }))
                    .child(
                        svg()
                            .path("icons/plus.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    ),
            );

        let speed_selector = div()
            .flex()
            .items_center()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .id("gp_set_speed_prev")
                    .cursor_pointer()
                    .p(t.scale.space_xs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .hover(|s| s.bg(t.colors.bg_surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_speed_limit_kbps(step_speed_limit_kbps(speed_kbps, -1), cx);
                    }))
                    .child(
                        svg()
                            .path("icons/chevron-left.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    ),
            )
            .child(
                div()
                    .px(t.scale.space_sm())
                    .text_size(t.typography.sm())
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(t.colors.text_primary)
                    .child(speed_label),
            )
            .child(
                div()
                    .id("gp_set_speed_next")
                    .cursor_pointer()
                    .p(t.scale.space_xs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .hover(|s| s.bg(t.colors.bg_surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_speed_limit_kbps(step_speed_limit_kbps(speed_kbps, 1), cx);
                    }))
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    ),
            );

        vec![
            self.row_container(
                "gp_set_row_download_workers",
                SettingsRow::DownloadWorkers,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Download Workers"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Parallel download connections (1-8)"),
                    ),
            )
            .child(workers_stepper)
            .into_any_element(),
            self.row_container(
                "gp_set_row_speed_limit",
                SettingsRow::SpeedLimit,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Speed Limit"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Maximum download bandwidth preset"),
                    ),
            )
            .child(speed_selector)
            .into_any_element(),
            self.render_toggle_row(
                "gp_set_row_allow_while_playing",
                SettingsRow::AllowWhilePlaying,
                "Download while playing",
                "Keep background downloads active while a game is running",
                &self.allow_downloads_while_playing_toggle,
                cx,
            ),
        ]
    }

    fn render_storage_category(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = &self.session.read(cx).global_settings;
        let install_dir = if settings.default_install_dir.trim().is_empty() {
            "(Not configured)".to_string()
        } else {
            settings.default_install_dir.clone()
        };
        let prefix_dir = if settings.default_prefix_dir.trim().is_empty() {
            "(Not configured)".to_string()
        } else {
            settings.default_prefix_dir.clone()
        };

        vec![
            self.render_path_row(
                "gp_set_row_install_dir",
                SettingsRow::DefaultInstallDir,
                "Default Install Directory",
                install_dir,
                true,
                cx,
            ),
            self.render_path_row(
                "gp_set_row_prefix_dir",
                SettingsRow::DefaultPrefixDir,
                "Default Prefix Directory",
                prefix_dir,
                false,
                cx,
            ),
        ]
    }

    fn render_path_row(
        &self,
        id: &'static str,
        row: SettingsRow,
        title: &'static str,
        path_value: String,
        is_install_dir: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *cx.tokens();
        self.row_container(id, row, cx, &t)
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .truncate()
                            .child(path_value),
                    ),
            )
            .child(
                Button::new("Browse")
                    .id(format!("{id}_browse"))
                    .tone(ButtonTone::Secondary)
                    .size(ButtonSize::Sm)
                    .icon(
                        svg()
                            .path("icons/folder.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browse_directory(is_install_dir, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_proton_category(&self, t: &DesignTokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (native_proton, running_state) = {
            let sess = self.session.read(cx);
            (sess.native_proton.clone(), sess.running_state)
        };
        let op_active = Self::proton_operation_active(&native_proton);
        let actions_disabled = Self::proton_actions_disabled(&native_proton, running_state);
        let show_repair = Self::proton_show_repair(&native_proton);
        let is_env_managed = native_proton.externally_managed
            && native_proton.path.as_deref() != Some("/usr/share/dolphin-proton");

        let (badge_text, badge_color) = match &native_proton.operation {
            ProtonOperationState::Checking => ("Checking", t.colors.accent_primary),
            ProtonOperationState::Downloading { .. } => ("Downloading", t.colors.accent_primary),
            ProtonOperationState::Verifying => ("Verifying", t.colors.accent_primary),
            ProtonOperationState::Extracting => ("Extracting", t.colors.accent_primary),
            ProtonOperationState::Failed(_) => ("Failed", t.colors.danger),
            ProtonOperationState::Idle => match native_proton.health {
                ProtonHealth::Corrupted => ("Needs Repair", t.colors.danger),
                ProtonHealth::NotInstalled => ("Not Installed", t.colors.warning),
                ProtonHealth::Healthy if native_proton.update_available => {
                    ("Update Available", t.colors.accent_primary)
                }
                ProtonHealth::Healthy => ("Up to Date", t.colors.success),
            },
        };

        let version_line = match (
            native_proton.version.as_deref(),
            native_proton.latest_version.as_deref(),
        ) {
            (Some(installed), Some(latest)) if native_proton.update_available => {
                format!("Installed: {installed} · Latest: {latest}")
            }
            (Some(installed), Some(latest)) => {
                format!("Version: {installed} (Latest: {latest})")
            }
            (Some(installed), None) => format!("Version: {installed}"),
            (None, Some(latest)) => format!("Latest version available: {latest}"),
            (None, None) => "No version installed yet".to_string(),
        };

        let mut status_card = div()
            .id("gp_set_proton_status_card")
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .flex_col()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_sm())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Runtime Status"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .children(render_download_size_badge(
                                native_proton.latest_download_size_bytes,
                                t,
                            ))
                            .child(
                                div()
                                    .px(t.scale.space_xs())
                                    .py(t.scale.space_xxs())
                                    .rounded(t.radius.sm)
                                    .bg(t.colors.bg_surface_elevated)
                                    .text_size(t.typography.xs())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_color)
                                    .child(badge_text),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(version_line),
            );

        if let Some(ref path) = native_proton.path {
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .truncate()
                    .child(format!("Location: {path}")),
            );
        }

        if is_env_managed {
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.warning)
                    .child("Manually managed via DOLPHIN_PROTON_PATH (read-only)."),
            );
        }

        match &native_proton.operation {
            ProtonOperationState::Downloading {
                bytes_downloaded,
                total_bytes,
                speed_bps,
            } => {
                let ratio = if *total_bytes > 0 {
                    (*bytes_downloaded as f64 / *total_bytes as f64).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let pct = (ratio * 100.0).round() as u8;
                let mb_done = *bytes_downloaded as f64 / (1024.0 * 1024.0);
                let mb_total = *total_bytes as f64 / (1024.0 * 1024.0);
                let mb_speed = *speed_bps as f64 / (1024.0 * 1024.0);
                let progress_label = if *total_bytes > 0 {
                    format!("{pct}% · {mb_done:.1} MB / {mb_total:.1} MB · {mb_speed:.1} MB/s")
                } else {
                    format!("{mb_done:.1} MB · {mb_speed:.1} MB/s")
                };
                status_card = status_card.child(Self::render_progress_block(progress_label, ratio, t));
            }
            ProtonOperationState::Verifying => {
                status_card = status_card.child(Self::render_progress_block(
                    "Verifying SHA256 checksum...".to_string(),
                    1.0,
                    t,
                ));
            }
            ProtonOperationState::Extracting => {
                status_card = status_card.child(Self::render_progress_block(
                    "Extracting Dolphin Proton atomically...".to_string(),
                    1.0,
                    t,
                ));
            }
            _ => {}
        }

        let mut items = vec![status_card.into_any_element()];

        if !op_active {
            items.push(
                self.row_container(
                    "gp_set_row_proton_check",
                    SettingsRow::ProtonCheckUpdate,
                    cx,
                    t,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child("Check for Updates"),
                )
                .child(
                    Button::new("Check Update")
                        .id("gp_set_proton_check_btn")
                        .tone(ButtonTone::Secondary)
                        .size(ButtonSize::Sm)
                        .icon(
                            svg()
                                .path("icons/refresh.svg")
                                .size(t.scale.icon_sm())
                                .text_color(t.colors.text_primary),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_proton_update(cx);
                        })),
                )
                .into_any_element(),
            );
        }

        if !actions_disabled {
            let install_label = if !native_proton.installed {
                "Install"
            } else {
                "Update"
            };
            let primary = !native_proton.installed || native_proton.update_available;
            let update_disabled = Self::proton_update_disabled(&native_proton);
            items.push(
                self.row_container(
                    "gp_set_row_proton_install_update",
                    SettingsRow::ProtonInstallOrUpdate,
                    cx,
                    t,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child(if !native_proton.installed {
                            "Install Dolphin Proton"
                        } else {
                            "Update Dolphin Proton"
                        }),
                )
                .child(
                    Button::new(install_label)
                        .id("gp_set_proton_update_btn")
                        .tone(if primary {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Secondary
                        })
                        .size(ButtonSize::Sm)
                        .disabled(update_disabled)
                        .icon(
                            svg()
                                .path("icons/download.svg")
                                .size(t.scale.icon_sm())
                                .text_color(if update_disabled {
                                    t.colors.text_muted
                                } else if primary {
                                    t.colors.text_on_accent
                                } else {
                                    t.colors.text_primary
                                }),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_or_update_proton(cx);
                        })),
                )
                .into_any_element(),
            );

            if show_repair {
                let repair_danger = native_proton.health == ProtonHealth::Corrupted
                    || matches!(native_proton.operation, ProtonOperationState::Failed(_));
                items.push(
                    self.row_container(
                        "gp_set_row_proton_repair",
                        SettingsRow::ProtonRepair,
                        cx,
                        t,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Repair Runtime"),
                    )
                    .child(
                        Button::new("Repair")
                            .id("gp_set_proton_repair_btn")
                            .tone(if repair_danger {
                                ButtonTone::Danger
                            } else {
                                ButtonTone::Secondary
                            })
                            .size(ButtonSize::Sm)
                            .icon(
                                svg()
                                    .path("icons/sliders.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(if repair_danger {
                                        t.colors.text_on_accent
                                    } else {
                                        t.colors.text_primary
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.repair_proton(cx);
                            })),
                    )
                    .into_any_element(),
                );
            }
        }

        if running_state != RunningState::Idle {
            items.push(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.warning)
                    .child("Close the game to Install/Update/Repair.")
                    .into_any_element(),
            );
        }

        items.push(self.render_changelog_section(
            "proton",
            &native_proton.changelog_history,
            PROTON_RELEASES_URL,
            ChangelogScope::Proton,
            t,
            cx,
        ));

        items
    }

    fn render_dolphin_hud_category(
        &self,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (hud, running_state) = {
            let sess = self.session.read(cx);
            (sess.dolphin_hud.clone(), sess.running_state)
        };
        let op_active = Self::hud_operation_active(&hud);
        let actions_disabled = Self::hud_actions_disabled(&hud, running_state);
        let show_repair = Self::hud_show_repair(&hud);

        let (badge_text, badge_color) = match &hud.operation {
            DolphinHudOperationState::Checking => ("Checking...", t.colors.text_secondary),
            DolphinHudOperationState::Downloading { .. } => {
                ("Downloading...", t.colors.accent_primary)
            }
            DolphinHudOperationState::Verifying => ("Verifying...", t.colors.accent_primary),
            DolphinHudOperationState::Extracting => ("Extracting...", t.colors.accent_primary),
            DolphinHudOperationState::Failed(_) => ("Failed", t.colors.danger),
            DolphinHudOperationState::Idle => match hud.health {
                DolphinHudHealth::NotInstalled => ("Not Installed", t.colors.text_muted),
                DolphinHudHealth::Corrupted => ("Corrupted", t.colors.danger),
                DolphinHudHealth::Healthy if hud.update_available => {
                    ("Update Available", t.colors.accent_primary)
                }
                DolphinHudHealth::Healthy => ("Up to Date", t.colors.success),
            },
        };

        let version_line = match (hud.version.as_deref(), hud.latest_version.as_deref()) {
            (Some(installed), Some(latest)) if hud.update_available => {
                format!("Installed: {installed} · Latest: {latest}")
            }
            (Some(installed), Some(latest)) => format!("Version: {installed} (Latest: {latest})"),
            (Some(installed), None) => format!("Version: {installed}"),
            (None, Some(latest)) => format!("Latest version available: {latest}"),
            (None, None) => "No version installed yet".to_string(),
        };

        let mut items: Vec<AnyElement> = Vec::new();

        // 0. Beta / Experimental Feature Warning Banner
        items.push(
            div()
                .id("gp_set_hud_beta_banner")
                .w_full()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.warning)
                .rounded(t.radius.md)
                .flex()
                .flex_col()
                .gap(t.scale.space_xxs())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.warning)
                        .child("Beta · Experimental Feature"),
                )
                .child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.text_secondary)
                        .child(
                            "Dolphin HUD is in early beta. Some games or drivers may show quirks. Press Insert in-game to open the HUD menu, or Alt + Insert to hide and show the overlay.",
                        ),
                )
                .into_any_element(),
        );

        // 1. Overview Preview Card (keyboard & gamepad focusable)
        items.push(
            self.row_container(
                "gp_set_row_hud_preview",
                SettingsRow::HudPreviewOverview,
                cx,
                t,
            )
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Overlay Overview"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Click or press Enter to enlarge"),
                    ),
            )
            .child(
                div()
                    .id("gp_set_hud_preview_thumb")
                    .w_full()
                    .h(Pixels::from(240.0))
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .hover(|s| s.border_color(t.colors.accent_primary))
                    .overflow_hidden()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_hud_preview_lightbox(cx);
                    }))
                    .child(
                        img("previews/dolphin-hud-preview.png")
                            .size_full()
                            .rounded(t.radius.sm)
                            .object_fit(gpui::ObjectFit::Contain),
                    ),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("Enable per game in Game Settings → Compatibility once installed."),
            )
            .into_any_element(),
        );

        // 2. Runtime Status Card
        let mut status_card = div()
            .id("gp_set_hud_status_card")
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .flex_col()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_sm())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Overlay Status"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .children(render_download_size_badge(
                                hud.latest_download_size_bytes,
                                t,
                            ))
                            .child(
                                div()
                                    .px(t.scale.space_xs())
                                    .py(t.scale.space_xxs())
                                    .rounded(t.radius.sm)
                                    .bg(t.colors.bg_surface_elevated)
                                    .text_size(t.typography.xs())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_color)
                                    .child(badge_text),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(version_line),
            );

        if let Some(ref path) = hud.path {
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .truncate()
                    .child(format!("Location: {path}")),
            );
        }

        if let Some(ref detail) = hud.issue_detail {
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.danger)
                    .child(detail.clone()),
            );
        }

        match &hud.operation {
            DolphinHudOperationState::Downloading {
                bytes_downloaded,
                total_bytes,
                speed_bps,
            } => {
                let ratio = if *total_bytes > 0 {
                    (*bytes_downloaded as f64 / *total_bytes as f64).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let pct = (ratio * 100.0).round() as u8;
                let kb_done = *bytes_downloaded as f64 / 1024.0;
                let kb_total = *total_bytes as f64 / 1024.0;
                let mb_speed = *speed_bps as f64 / (1024.0 * 1024.0);
                let progress_label = if *total_bytes > 0 {
                    format!("{pct}% · {kb_done:.0} KB / {kb_total:.0} KB · {mb_speed:.1} MB/s")
                } else {
                    format!("{kb_done:.0} KB · {mb_speed:.1} MB/s")
                };
                status_card =
                    status_card.child(Self::render_progress_block(progress_label, ratio, t));
            }
            DolphinHudOperationState::Verifying => {
                status_card = status_card.child(Self::render_progress_block(
                    "Verifying SHA256 checksum...".to_string(),
                    1.0,
                    t,
                ));
            }
            DolphinHudOperationState::Extracting => {
                status_card = status_card.child(Self::render_progress_block(
                    "Installing Dolphin HUD atomically...".to_string(),
                    1.0,
                    t,
                ));
            }
            DolphinHudOperationState::Failed(msg) => {
                status_card = status_card.child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.danger)
                        .child(msg.clone()),
                );
            }
            _ => {}
        }

        items.push(status_card.into_any_element());

        // 3. Action Rows
        if !op_active {
            items.push(
                self.row_container(
                    "gp_set_row_hud_check",
                    SettingsRow::HudCheckUpdate,
                    cx,
                    t,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child("Check for Updates"),
                )
                .child(
                    Button::new("Check Update")
                        .id("gp_set_hud_check_btn")
                        .tone(ButtonTone::Secondary)
                        .size(ButtonSize::Sm)
                        .icon(
                            svg()
                                .path("icons/refresh.svg")
                                .size(t.scale.icon_sm())
                                .text_color(t.colors.text_primary),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_dolphin_hud_update(cx);
                        })),
                )
                .into_any_element(),
            );
        }

        if !actions_disabled {
            let install_label = if !hud.installed { "Install" } else { "Update" };
            let primary = !hud.installed || hud.update_available;
            let update_disabled = Self::hud_update_disabled(&hud);
            items.push(
                self.row_container(
                    "gp_set_row_hud_install_update",
                    SettingsRow::HudInstallOrUpdate,
                    cx,
                    t,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child(if !hud.installed {
                            "Install Dolphin HUD"
                        } else {
                            "Update Dolphin HUD"
                        }),
                )
                .child(
                    Button::new(install_label)
                        .id("gp_set_hud_update_btn")
                        .tone(if primary {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Secondary
                        })
                        .size(ButtonSize::Sm)
                        .disabled(update_disabled)
                        .icon(
                            svg()
                                .path("icons/download.svg")
                                .size(t.scale.icon_sm())
                                .text_color(if update_disabled {
                                    t.colors.text_muted
                                } else if primary {
                                    t.colors.text_on_accent
                                } else {
                                    t.colors.text_primary
                                }),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_or_update_dolphin_hud(cx);
                        })),
                )
                .into_any_element(),
            );

            if show_repair {
                let repair_danger = hud.health == DolphinHudHealth::Corrupted
                    || matches!(hud.operation, DolphinHudOperationState::Failed(_));
                items.push(
                    self.row_container(
                        "gp_set_row_hud_repair",
                        SettingsRow::HudRepair,
                        cx,
                        t,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Repair Dolphin HUD"),
                    )
                    .child(
                        Button::new("Repair")
                            .id("gp_set_hud_repair_btn")
                            .tone(if repair_danger {
                                ButtonTone::Danger
                            } else {
                                ButtonTone::Secondary
                            })
                            .size(ButtonSize::Sm)
                            .icon(
                                svg()
                                    .path("icons/sliders.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(if repair_danger {
                                        t.colors.text_on_accent
                                    } else {
                                        t.colors.text_primary
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.repair_dolphin_hud(cx);
                            })),
                    )
                    .into_any_element(),
                );
            }

            if Self::hud_show_delete(&hud) {
                items.push(
                    self.row_container(
                        "gp_set_row_hud_delete",
                        SettingsRow::HudDelete,
                        cx,
                        t,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(t.scale.space_xxs())
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .child("Delete Dolphin HUD"),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(t.colors.text_muted)
                                    .child("Remove installed Dolphin HUD files and Vulkan layer manifest."),
                            ),
                    )
                    .child(
                        Button::new("Delete")
                            .id("gp_set_hud_delete_btn")
                            .tone(ButtonTone::Danger)
                            .size(ButtonSize::Sm)
                            .icon(
                                svg()
                                    .path("icons/trash.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(t.colors.text_on_accent),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.request_delete_hud();
                                this.inline_prompt_choice = 0;
                                this.pending_scroll_to_focus = true;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                );

                if self.state.confirm_delete_hud() {
                    items.push(self.render_confirm_banner(
                        "gp_set_confirm_delete_hud_banner",
                        delete_dolphin_hud_warning_message().to_string(),
                        "Yes, Delete Dolphin HUD",
                        t.colors.danger,
                        t,
                        cx,
                    ));
                }
            }
        }

        if running_state != RunningState::Idle {
            items.push(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.warning)
                    .child("Close the game to Install/Update/Repair/Delete.")
                    .into_any_element(),
            );
        }

        // 4. Last 5 Releases Changelog Card
        items.push(self.render_changelog_section(
            "dolphin-hud",
            &hud.changelog_history,
            HUD_RELEASES_URL,
            ChangelogScope::DolphinHud,
            t,
            cx,
        ));

        items
    }

    fn render_changelog_section(
        &self,
        scope: &'static str,
        entries: &[ReleaseChangelogEntry],
        repo_releases_url: &'static str,
        changelog_scope: ChangelogScope,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_expanded = match changelog_scope {
            ChangelogScope::Proton => self.expanded_proton_changelog.as_deref(),
            ChangelogScope::DolphinHud => self.expanded_hud_changelog.as_deref(),
            ChangelogScope::Launcher => self.expanded_launcher_changelog.as_deref(),
        };

        let mut card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_1()
            .border_color(t.colors.border_subtle)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_sm())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(t.scale.space_xxs())
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .child("Release Changelog"),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(t.colors.text_muted)
                                    .child("Last 5 releases from GitHub"),
                            ),
                    )
                    .child(
                        Button::new("GitHub Releases")
                            .id(format!("gp_set_changelog_repo_{scope}"))
                            .tone(ButtonTone::Secondary)
                            .size(ButtonSize::Sm)
                            .icon(
                                svg()
                                    .path("icons/external-link.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(t.colors.text_primary),
                            )
                            .on_click(move |_, _, _| {
                                open_external_url(repo_releases_url);
                            }),
                    ),
            );

        if entries.is_empty() {
            card = card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("No release notes loaded yet. Click Check Update or open GitHub Releases."),
            );
            return card.into_any_element();
        }

        for (idx, entry) in entries.iter().enumerate() {
            let is_expanded = match active_expanded {
                None => idx == 0,
                Some("") => false,
                Some(ver) => ver == entry.version,
            };
            let ver_for_toggle = entry.version.clone();
            let release_url = if entry.html_url.trim().is_empty() {
                repo_releases_url.to_string()
            } else {
                entry.html_url.clone()
            };
            let date_str = format_release_date(&entry.published_at);

            let mut header_left = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(t.scale.space_xs())
                .child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.text_muted)
                        .child(if is_expanded { "▾" } else { "▸" }),
                )
                .child(
                    div()
                        .text_size(t.typography.xs())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_primary)
                        .child(entry.version.clone()),
                );

            if !date_str.is_empty() {
                header_left = header_left.child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.text_muted)
                        .child(format!("· {date_str}")),
                );
            }

            if idx == 0 {
                header_left = header_left.child(
                    div()
                        .px(t.scale.space_xs())
                        .py(t.scale.space_xxs())
                        .rounded(t.radius.sm)
                        .bg(t.colors.bg_surface)
                        .text_size(t.typography.xs())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.accent_primary)
                        .child("Latest"),
                );
            }

            let mut item_box = div()
                .w_full()
                .flex()
                .flex_col()
                .rounded(t.radius.sm)
                .bg(t.colors.bg_surface_elevated)
                .border_1()
                .border_color(if is_expanded {
                    t.colors.accent_primary
                } else {
                    t.colors.border_subtle
                })
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "gp_set_changelog_hdr_{scope}_{idx}"
                        )))
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_sm())
                        .px(t.scale.space_sm())
                        .py(t.scale.space_xs())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let slot = match changelog_scope {
                                ChangelogScope::Proton => &mut this.expanded_proton_changelog,
                                ChangelogScope::DolphinHud => &mut this.expanded_hud_changelog,
                                ChangelogScope::Launcher => &mut this.expanded_launcher_changelog,
                            };
                            if is_expanded {
                                *slot = Some(String::new());
                            } else {
                                *slot = Some(ver_for_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(header_left)
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "gp_set_changelog_link_{scope}_{idx}"
                                )))
                                .p(t.scale.space_xxs())
                                .rounded(t.radius.sm)
                                .cursor_pointer()
                                .hover(|s| s.bg(t.colors.bg_surface))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    open_external_url(&release_url);
                                })
                                .child(
                                    svg()
                                        .path("icons/external-link.svg")
                                        .size(t.scale.icon_sm())
                                        .text_color(t.colors.text_secondary),
                                ),
                        ),
                );

            if is_expanded {
                let parsed = parse_changelog_lines(&entry.body);
                let mut body_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .px(t.scale.space_sm())
                    .pb(t.scale.space_sm())
                    .pt(t.scale.space_xxs())
                    .border_t_1()
                    .border_color(t.colors.border_subtle);

                if parsed.is_empty() {
                    body_box = body_box.child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("No release notes provided."),
                    );
                } else {
                    for line in parsed {
                        match line {
                            ChangelogLine::Heading(h) => {
                                body_box = body_box.child(
                                    div()
                                        .pt(t.scale.space_xxs())
                                        .text_size(t.typography.xs())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_primary)
                                        .child(h),
                                );
                            }
                            ChangelogLine::Bullet(b) => {
                                body_box = body_box.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_start()
                                        .gap(t.scale.space_xs())
                                        .child(
                                            div()
                                                .text_size(t.typography.xs())
                                                .text_color(t.colors.accent_primary)
                                                .child("•"),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(t.typography.xs())
                                                .text_color(t.colors.text_secondary)
                                                .child(b),
                                        ),
                                );
                            }
                            ChangelogLine::Text(txt) => {
                                body_box = body_box.child(
                                    div()
                                        .text_size(t.typography.xs())
                                        .text_color(t.colors.text_secondary)
                                        .child(txt),
                                );
                            }
                        }
                    }
                }
                item_box = item_box.child(body_box);
            }

            card = card.child(item_box);
        }

        card.into_any_element()
    }

    fn render_progress_block(label: String, ratio: f32, t: &DesignTokens) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(t.scale.space_xxs())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(label),
            )
            .child(
                div()
                    .w_full()
                    .h(t.scale.space_xs())
                    .rounded(t.radius.full)
                    .bg(t.colors.bg_input)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded(t.radius.full)
                            .bg(t.colors.accent_primary),
                    ),
            )
            .into_any_element()
    }

    fn render_prefixes_category(
        &self,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let prefixes = self.session.read(cx).prefixes.clone();
        let installs = self.library.read(cx).installs.clone();
        let confirm_game_target = self.state.confirm_delete_game_in_prefix().cloned();
        let confirm_prefix_target = self.state.confirm_delete_prefix().cloned();
        let mut rendered_confirm = false;
        let mut items = Vec::new();

        if prefixes.is_empty() {
            items.push(
                div()
                    .w_full()
                    .p(t.scale.space_md())
                    .rounded(t.radius.md)
                    .bg(t.colors.bg_surface)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("No prefix directories yet.")
                    .into_any_element(),
            );
        } else {
            let shared_prefixes: Vec<_> = prefixes.iter().filter(|p| p.is_shared).collect();
            let legacy_prefixes: Vec<_> = prefixes.iter().filter(|p| !p.is_shared).collect();

            for pfx in &shared_prefixes {
                let pfx_path_open = pfx.path.clone();
                items.push(
                    self.row_container(
                        SharedString::from(format!("gp_set_shared_prefix_overview_{}", pfx.name)),
                        SettingsRow::OpenSharedPrefix(pfx.name.clone()),
                        cx,
                        t,
                    )
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xs())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(t.scale.space_sm())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(t.scale.space_xs())
                                    .child(
                                        svg()
                                            .path("icons/layers.svg")
                                            .size(t.scale.icon_sm())
                                            .text_color(t.colors.accent_primary),
                                    )
                                    .child(
                                        div()
                                            .text_size(t.typography.sm())
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(t.colors.text_primary)
                                            .child(pfx.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(t.scale.space_xs())
                                    .child(
                                        div()
                                            .px(t.scale.space_xs())
                                            .py(t.scale.space_xxs())
                                            .rounded(t.radius.sm)
                                            .bg(t.colors.bg_surface_elevated)
                                            .text_size(t.typography.xs())
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(t.colors.text_secondary)
                                            .child(format!(
                                                "{} Games · {}",
                                                pfx.used_by_install_ids.len(),
                                                format_bytes_compact(pfx.size_bytes)
                                            )),
                                    )
                                    .child(
                                        Button::new("Open Folder")
                                            .id(format!("gp_set_open_shared_pfx_{}", pfx.name))
                                            .tone(ButtonTone::Secondary)
                                            .size(ButtonSize::Sm)
                                            .icon(
                                                svg()
                                                    .path("icons/folder.svg")
                                                    .size(t.scale.icon_sm())
                                                    .text_color(t.colors.text_primary),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_external_dir(pfx_path_open.clone(), cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .truncate()
                            .child(pfx.path.clone()),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_secondary)
                            .child("Shared Wine prefix (protected). Delete individual game data below."),
                    )
                    .into_any_element(),
                );
            }

            if !shared_prefixes.is_empty() {
                items.push(
                    div()
                        .pt(t.scale.space_xs())
                        .text_size(t.typography.xs())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.colors.text_muted)
                        .child("PER-GAME PREFIX DATA")
                        .into_any_element(),
                );

                let mut has_per_game_rows = false;
                for pfx in &shared_prefixes {
                    for install_id in &pfx.used_by_install_ids {
                        has_per_game_rows = true;
                        let matched_card = installs.iter().find(|c| c.id == *install_id);
                        let game_name = matched_card
                            .map(|c| c.display_name.clone())
                            .unwrap_or_else(|| install_id.clone());
                        let game_id = matched_card
                            .map(|c| c.game_id.clone())
                            .unwrap_or_else(|| install_id.clone());
                        let open_dir = resolve_existing_game_prefix_dir(&pfx.path, &game_id);
                        let pfx_name = pfx.name.clone();
                        let iid = install_id.clone();
                        let game_size = pfx
                            .per_game_sizes
                            .get(install_id)
                            .copied()
                            .unwrap_or(0);
                        let open_row =
                            SettingsRow::OpenGameInPrefix(pfx.name.clone(), install_id.clone());
                        let delete_row =
                            SettingsRow::DeleteGameInPrefix(pfx.name.clone(), install_id.clone());

                        items.push(
                            self.dual_row_container(
                                SharedString::from(format!(
                                    "gp_set_row_del_game_{}_{}",
                                    pfx.name, install_id
                                )),
                                open_row.clone(),
                                Some(delete_row.clone()),
                                cx,
                                t,
                            )
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(t.scale.space_md())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .truncate()
                                    .child(game_name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(t.scale.space_sm())
                                    .child(
                                        div()
                                            .px(t.scale.space_xs())
                                            .py(t.scale.space_xxs())
                                            .rounded(t.radius.sm)
                                            .bg(t.colors.bg_surface_elevated)
                                            .text_size(t.typography.xs())
                                            .text_color(t.colors.text_secondary)
                                            .child(format_bytes_compact(game_size)),
                                    )
                                    .child(
                                        self.focus_button_wrap(&open_row, t, cx).child(
                                            Button::new("Open Folder")
                                                .id(format!(
                                                    "gp_set_open_game_{}_{}",
                                                    pfx.name, install_id
                                                ))
                                                .tone(ButtonTone::Secondary)
                                                .size(ButtonSize::Sm)
                                                .icon(
                                                    svg()
                                                        .path("icons/folder.svg")
                                                        .size(t.scale.icon_sm())
                                                        .text_color(t.colors.text_primary),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_external_dir(open_dir.clone(), cx);
                                                })),
                                        ),
                                    )
                                    .child(
                                        self.focus_button_wrap(&delete_row, t, cx).child(
                                            Button::new("Delete Data")
                                                .id(format!(
                                                    "gp_set_del_game_{}_{}",
                                                    pfx.name, install_id
                                                ))
                                                .tone(ButtonTone::Danger)
                                                .size(ButtonSize::Sm)
                                                .icon(
                                                    svg()
                                                        .path("icons/trash.svg")
                                                        .size(t.scale.icon_sm())
                                                        .text_color(t.colors.text_on_accent),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state.request_delete_game_in_prefix(
                                                        pfx_name.clone(),
                                                        iid.clone(),
                                                    );
                                                    this.inline_prompt_choice = 0;
                                                    this.pending_scroll_to_focus = true;
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            )
                            .into_any_element(),
                        );

                        if confirm_game_target
                            .as_ref()
                            .is_some_and(|(c_pfx, c_iid)| c_pfx == &pfx.name && c_iid == install_id)
                        {
                            let game_name = installs
                                .iter()
                                .find(|c| c.id == *install_id)
                                .map(|c| c.display_name.clone())
                                .unwrap_or_else(|| install_id.clone());
                            let warning_msg =
                                delete_game_in_prefix_warning_message(&pfx.name, &game_name);
                            items.push(self.render_confirm_banner(
                                "gp_set_confirm_delete_game_banner",
                                warning_msg,
                                "Yes, Delete Data",
                                t.colors.warning,
                                t,
                                cx,
                            ));
                            rendered_confirm = true;
                        }
                    }
                }

                if !has_per_game_rows {
                    items.push(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("No per-game prefix data recorded yet.")
                            .into_any_element(),
                    );
                }
            }

            if !legacy_prefixes.is_empty() {
                items.push(
                    div()
                        .pt(t.scale.space_xs())
                        .text_size(t.typography.xs())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.colors.text_muted)
                        .child("LEGACY PREFIXES")
                        .into_any_element(),
                );
                for pfx in legacy_prefixes {
                    let pfx_clone = (*pfx).clone();
                    let pfx_path_open = pfx.path.clone();
                    let open_row = SettingsRow::OpenLegacyPrefix(pfx.name.clone());
                    let delete_row = SettingsRow::DeleteLegacyPrefix(pfx.name.clone());
                    items.push(
                        self.dual_row_container(
                            SharedString::from(format!("gp_set_row_legacy_pfx_{}", pfx.name)),
                            open_row.clone(),
                            Some(delete_row.clone()),
                            cx,
                            t,
                        )
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_md())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(t.scale.space_xxs())
                                .child(
                                    div()
                                        .text_size(t.typography.sm())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_primary)
                                        .child(pfx.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(t.typography.xs())
                                        .text_color(t.colors.text_muted)
                                        .child(format_bytes_compact(pfx.size_bytes)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.scale.space_xs())
                                .child(
                                    self.focus_button_wrap(&open_row, t, cx).child(
                                        Button::new("Open Folder")
                                            .id(format!("gp_set_open_legacy_pfx_{}", pfx.name))
                                            .tone(ButtonTone::Secondary)
                                            .size(ButtonSize::Sm)
                                            .icon(
                                                svg()
                                                    .path("icons/folder.svg")
                                                    .size(t.scale.icon_sm())
                                                    .text_color(t.colors.text_primary),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_external_dir(pfx_path_open.clone(), cx);
                                            })),
                                    ),
                                )
                                .child(
                                    self.focus_button_wrap(&delete_row, t, cx).child(
                                        Button::new("Delete")
                                            .id(format!("gp_set_del_legacy_pfx_{}", pfx.name))
                                            .tone(ButtonTone::Danger)
                                            .size(ButtonSize::Sm)
                                            .icon(
                                                svg()
                                                    .path("icons/trash.svg")
                                                    .size(t.scale.icon_sm())
                                                    .text_color(t.colors.text_on_accent),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.state.request_delete_prefix(pfx_clone.clone());
                                                this.inline_prompt_choice = 0;
                                                this.pending_scroll_to_focus = true;
                                                cx.notify();
                                            })),
                                    ),
                                ),
                        )
                        .into_any_element(),
                    );

                    if let Some(ref target) = confirm_prefix_target
                        && target.name == pfx.name
                    {
                        let warning_msg = delete_prefix_warning_message(target);
                        items.push(self.render_confirm_banner(
                            "gp_set_confirm_delete_prefix_banner",
                            warning_msg,
                            "Yes, Delete Prefix",
                            t.colors.danger,
                            t,
                            cx,
                        ));
                        rendered_confirm = true;
                    }
                }
            }
        }

        if !rendered_confirm {
            if let Some((pfx_name, install_id)) = confirm_game_target {
                let game_name = installs
                    .iter()
                    .find(|c| c.id == install_id)
                    .map(|c| c.display_name.clone())
                    .unwrap_or_else(|| install_id.clone());
                let warning_msg = delete_game_in_prefix_warning_message(&pfx_name, &game_name);
                items.push(self.render_confirm_banner(
                    "gp_set_confirm_delete_game_banner",
                    warning_msg,
                    "Yes, Delete Data",
                    t.colors.warning,
                    t,
                    cx,
                ));
            } else if let Some(target) = confirm_prefix_target {
                let warning_msg = delete_prefix_warning_message(&target);
                items.push(self.render_confirm_banner(
                    "gp_set_confirm_delete_prefix_banner",
                    warning_msg,
                    "Yes, Delete Prefix",
                    t.colors.danger,
                    t,
                    cx,
                ));
            }
        }

        items
    }

    fn render_updates_category(&self, t: &DesignTokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let app_update = self.session.read(cx).app_update.clone();
        let op_active = Self::app_update_operation_active(&app_update);
        let install_enabled = Self::app_update_install_enabled(&app_update);
        let active_channel = self.state.update_channel();

        let (badge_text, badge_color): (SharedString, _) = match &app_update.operation {
            AppUpdateOperationState::Checking => ("Checking".into(), t.colors.accent_primary),
            AppUpdateOperationState::Downloading {
                bytes_downloaded,
                total_bytes,
                ..
            } => {
                let label = if *total_bytes > 0 {
                    let pct = ((*bytes_downloaded as f64 / *total_bytes as f64) * 100.0)
                        .clamp(0.0, 100.0)
                        .round() as u8;
                    format!("Downloading {pct}%")
                } else {
                    "Downloading".to_string()
                };
                (label.into(), t.colors.accent_primary)
            }
            AppUpdateOperationState::Verifying => ("Verifying".into(), t.colors.accent_primary),
            AppUpdateOperationState::Applying => ("Applying".into(), t.colors.accent_primary),
            AppUpdateOperationState::ReadyToRestart => {
                ("Ready to Restart".into(), t.colors.success)
            }
            AppUpdateOperationState::Failed(_) => ("Failed".into(), t.colors.danger),
            AppUpdateOperationState::Idle => {
                if !app_update.managed_install {
                    ("Managed Externally".into(), t.colors.warning)
                } else if app_update.update_available {
                    ("Update Available".into(), t.colors.accent_primary)
                } else {
                    ("Up to Date".into(), t.colors.success)
                }
            }
        };

        let cur_ver = if app_update.current_version.is_empty() {
            env!("CARGO_PKG_VERSION")
        } else {
            app_update.current_version.as_str()
        };
        let version_line = if app_update.current_commit.is_empty() {
            format!("v{cur_ver}")
        } else {
            format!("v{cur_ver} · {}", app_update.current_commit)
        };

        let mut status_card = div()
            .id("gp_set_updates_status_card")
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .flex_col()
            .gap(t.scale.space_xs())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_sm())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Launcher Version"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .children(render_download_size_badge(
                                app_update.latest_download_size_bytes,
                                t,
                            ))
                            .child(
                                div()
                                    .px(t.scale.space_xs())
                                    .py(t.scale.space_xxs())
                                    .rounded(t.radius.sm)
                                    .bg(t.colors.bg_surface_elevated)
                                    .text_size(t.typography.xs())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_color)
                                    .child(badge_text),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(version_line),
            );

        if app_update.update_available
            && let Some(ref latest) = app_update.latest_version
        {
            let latest_line = match app_update.latest_commit.as_deref() {
                Some(commit) if !commit.is_empty() => format!("Available: v{latest} · {commit}"),
                _ => format!("Available: v{latest}"),
            };
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.accent_primary)
                    .child(latest_line),
            );
        }

        if !app_update.managed_install {
            let reason = app_update
                .unmanaged_reason
                .as_deref()
                .unwrap_or("Self-updates are disabled for externally managed installations.");
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.warning)
                    .child(reason.to_string()),
            );
        }

        if let AppUpdateOperationState::Failed(ref err_msg) = app_update.operation {
            status_card = status_card.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.danger)
                    .child(err_msg.clone()),
            );
        }

        match &app_update.operation {
            AppUpdateOperationState::Downloading {
                bytes_downloaded,
                total_bytes,
                speed_bps,
            } => {
                let ratio = if *total_bytes > 0 {
                    (*bytes_downloaded as f64 / *total_bytes as f64).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let pct = (ratio * 100.0).round() as u8;
                let mb_done = *bytes_downloaded as f64 / (1024.0 * 1024.0);
                let mb_total = *total_bytes as f64 / (1024.0 * 1024.0);
                let mb_speed = *speed_bps as f64 / (1024.0 * 1024.0);
                let progress_label = if *total_bytes > 0 {
                    format!("{pct}% · {mb_done:.1} MB / {mb_total:.1} MB · {mb_speed:.1} MB/s")
                } else {
                    format!("{mb_done:.1} MB · {mb_speed:.1} MB/s")
                };
                status_card = status_card.child(Self::render_progress_block(progress_label, ratio, t));
            }
            AppUpdateOperationState::Verifying => {
                status_card = status_card.child(Self::render_progress_block(
                    "Verifying SHA256 checksum...".to_string(),
                    1.0,
                    t,
                ));
            }
            AppUpdateOperationState::Applying => {
                status_card = status_card.child(Self::render_progress_block(
                    "Applying launcher update atomically...".to_string(),
                    1.0,
                    t,
                ));
            }
            _ => {}
        }

        let mut channel_pill = div()
            .p(t.scale.space_xxs())
            .rounded(t.radius.md)
            .bg(t.colors.bg_input)
            .border_1()
            .border_color(t.colors.border_subtle)
            .flex()
            .items_center()
            .gap(t.scale.space_xxs());
        let beta_active = active_channel == UpdateChannel::Beta;
        channel_pill = channel_pill
            .child(
                Button::new(UpdateChannel::Beta.label())
                    .id("gp_set_update_channel_beta")
                    .tone(if beta_active {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_update_channel(UpdateChannel::Beta, cx);
                    })),
            )
            .child(
                Button::new("Stable · Coming Soon")
                    .id("gp_set_update_channel_stable")
                    .tone(ButtonTone::Ghost)
                    .size(ButtonSize::Sm)
                    .disabled(true),
            );

        let install_label = Self::app_update_install_label(&app_update);
        let install_primary = install_enabled;
        let show_repair = Self::app_update_show_repair(&app_update);
        let repair_danger = matches!(app_update.operation, AppUpdateOperationState::Failed(_));

        let mut items = vec![
            status_card.into_any_element(),
            self.row_container(
                "gp_set_row_update_channel",
                SettingsRow::UpdateChannel,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Update Channel"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Beta is active now · Stable channel is coming soon"),
                    ),
            )
            .child(channel_pill)
            .into_any_element(),
            self.render_toggle_row(
                "gp_set_row_auto_check_updates",
                SettingsRow::AutoCheckUpdates,
                "Check on Startup",
                "Automatically check for launcher updates when opening",
                &self.auto_check_updates_toggle,
                cx,
            ),
            self.row_container(
                "gp_set_row_app_check_update",
                SettingsRow::CheckForUpdates,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .text_size(t.typography.sm())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_primary)
                    .child("Check for Updates"),
            )
            .child(
                Button::new("Check Update")
                    .id("gp_set_app_check_btn")
                    .tone(ButtonTone::Secondary)
                    .size(ButtonSize::Sm)
                    .disabled(op_active)
                    .icon(
                        svg()
                            .path("icons/refresh.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.check_app_update(cx);
                    })),
            )
            .into_any_element(),
            self.row_container(
                "gp_set_row_app_install_restart",
                SettingsRow::InstallOrRestart,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .text_size(t.typography.sm())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_primary)
                    .child(install_label),
            )
            .child(
                Button::new(install_label)
                    .id("gp_set_app_install_restart_btn")
                    .tone(if install_primary {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    })
                    .size(ButtonSize::Sm)
                    .disabled(!install_enabled)
                    .icon(
                        svg()
                            .path("icons/download.svg")
                            .size(t.scale.icon_sm())
                            .text_color(if install_primary {
                                t.colors.text_on_accent
                            } else {
                                t.colors.text_primary
                            }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.install_or_restart_app_update(cx);
                    })),
            )
            .into_any_element(),
        ];

        items.push(
            self.row_container(
                "gp_set_row_app_repair",
                SettingsRow::RepairLauncher,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Repair Launcher"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Re-download and verify the current launcher binary and desktop assets"),
                    ),
            )
            .child(
                Button::new("Repair")
                    .id("gp_set_app_repair_btn")
                    .tone(if repair_danger && show_repair {
                        ButtonTone::Danger
                    } else {
                        ButtonTone::Secondary
                    })
                    .size(ButtonSize::Sm)
                    .disabled(!show_repair)
                    .icon(
                        svg()
                            .path("icons/sliders.svg")
                            .size(t.scale.icon_sm())
                            .text_color(if !show_repair {
                                t.colors.text_muted
                            } else if repair_danger {
                                t.colors.text_on_accent
                            } else {
                                t.colors.text_primary
                            }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.repair_app_update(cx);
                    })),
            )
            .into_any_element(),
        );

        items.push(self.render_changelog_section(
            "launcher",
            &app_update.changelog_history,
            LAUNCHER_RELEASES_URL,
            ChangelogScope::Launcher,
            t,
            cx,
        ));

        items
    }

    fn copy_system_info(&mut self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        let text = format_system_info_for_bug_report(
            &sess.app_update.current_version,
            &sess.app_update.current_commit,
            sess.native_proton.version.as_deref(),
            sess.dolphin_hud.version.as_deref(),
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.system_info_copied = true;
        cx.notify();
    }

    fn render_xxmi_category(&self, t: &DesignTokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (overview, running_state) = {
            let sess = self.session.read(cx);
            (sess.xxmi.clone(), sess.running_state)
        };
        let any_busy = overview.packages.iter().any(|p| p.busy) || overview.nrmm.busy;
        let checking = overview.checking_updates;
        let delete_disabled = checking || any_busy || running_state != RunningState::Idle;

        let libs = overview.libs().cloned();
        let libs_installed = libs.as_ref().is_some_and(|p| p.installed);
        let libs_update_available = libs.as_ref().is_some_and(|p| p.update_available);
        let libs_busy = libs.as_ref().is_some_and(|p| p.busy);
        let libs_status = if libs_busy {
            "Downloading...".to_string()
        } else if libs_update_available {
            let latest = libs
                .as_ref()
                .and_then(|p| p.latest_version.as_deref())
                .unwrap_or("new");
            format!("Update v{latest}")
        } else if libs_installed {
            let ver = libs
                .as_ref()
                .and_then(|p| p.installed_version.as_deref())
                .unwrap_or("installed");
            format!("v{ver}")
        } else {
            "Not Installed".to_string()
        };

        let mut items: Vec<AnyElement> = Vec::new();

        // 0. Experimental Feature Warning Banner
        items.push(
            div()
                .id("gp_set_xxmi_experimental_banner")
                .w_full()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.warning)
                .rounded(t.radius.md)
                .flex()
                .flex_col()
                .gap(t.scale.space_xxs())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.warning)
                        .child("Experimental Feature"),
                )
                .child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.text_secondary)
                        .child(
                            "XXMI Mod Loader on Linux/Proton is still experimental and unstable. Expect frequent bugs, visual glitches, game crashes, or broken mods after game updates. Use at your own risk.",
                        ),
                )
                .into_any_element(),
        );

        // 1. Master Toggle Row
        let master_enabled = overview.enabled;
        items.push(
            self.row_container(
                "gp_set_row_xxmi_master",
                SettingsRow::XxmiMasterToggle,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Enable XXMI Mod Loader"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child(
                                "Opt-in 3DMigoto mod injection from official GitHub packages. Isolated from game folders; requires DirectX 11.",
                            ),
                    ),
            )
            .child(self.xxmi_master_toggle.clone())
            .into_any_element(),
        );

        // 2. Manual Check Updates Row + Core Libs Status
        let check_row = if !checking && !any_busy {
            self.row_container(
                "gp_set_row_xxmi_check",
                SettingsRow::XxmiCheckUpdates,
                cx,
                t,
            )
        } else {
            div()
                .id("gp_set_row_xxmi_check_busy")
                .w_full()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
        };
        items.push(
            check_row
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(t.scale.space_xxs())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.scale.space_xs())
                                .child(
                                    div()
                                        .text_size(t.typography.sm())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_primary)
                                        .child("XXMI Core Libraries (Official GitHub)"),
                                )
                                .child(
                                    div()
                                        .px(t.scale.space_xs())
                                        .py(t.scale.space_xxs())
                                        .rounded(t.radius.sm)
                                        .bg(t.colors.bg_surface_elevated)
                                        .text_size(t.typography.xs())
                                        .text_color(if libs_update_available {
                                            t.colors.warning
                                        } else if libs_installed {
                                            t.colors.success
                                        } else {
                                            t.colors.text_muted
                                        })
                                        .child(libs_status),
                                ),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child("SpectrumQT/XXMI-Libs-Package · Manual update checks only."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(t.scale.space_xs())
                        .child(
                            Button::new(if checking { "Checking..." } else { "Check Update" })
                                .id("gp_set_xxmi_check_btn")
                                .tone(ButtonTone::Secondary)
                                .size(ButtonSize::Sm)
                                .disabled(checking || any_busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.check_xxmi_updates(cx);
                                })),
                        )
                        .child(
                            Button::new(if libs_busy { "Updating..." } else { "Update Libs" })
                                .id("gp_set_xxmi_update_libs_btn")
                                .tone(if libs_update_available {
                                    ButtonTone::Primary
                                } else {
                                    ButtonTone::Secondary
                                })
                                .size(ButtonSize::Sm)
                                .disabled(!libs_update_available || checking || any_busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.download_or_update_xxmi_package(
                                        dolphin_domain::XxmiPackageId::Libs,
                                        cx,
                                    );
                                })),
                        ),
                )
                .into_any_element(),
        );

        // If libs update is available, expose a dedicated focusable Update Libs row for keyboard/gamepad nav
        if libs_update_available && !checking && !any_busy {
            items.push(
                self.row_container(
                    "gp_set_row_xxmi_update_libs",
                    SettingsRow::XxmiUpdatePackage(dolphin_domain::XxmiPackageId::Libs),
                    cx,
                    t,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .text_size(t.typography.sm())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.warning)
                        .child("Update XXMI Core Libraries"),
                )
                .child(
                    Button::new("Update Now")
                        .id("gp_set_xxmi_update_libs_row_btn")
                        .tone(ButtonTone::Primary)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.download_or_update_xxmi_package(
                                dolphin_domain::XxmiPackageId::Libs,
                                cx,
                            );
                        })),
                )
                .into_any_element(),
            );
        }

        // 2.5 No Reload Mod Manager (Companion AppImage)
        let nrmm = overview.nrmm.clone();
        let nrmm_status = if nrmm.busy {
            "Downloading...".to_string()
        } else if nrmm.update_available {
            let latest = nrmm.latest_version.as_deref().unwrap_or("new");
            format!("Update v{latest}")
        } else if nrmm.installed {
            let ver = nrmm.installed_version.as_deref().unwrap_or("installed");
            format!("v{ver}")
        } else {
            "Not Downloaded".to_string()
        };
        let nrmm_card = if !nrmm.installed && !nrmm.busy {
            self.row_container(
                "gp_set_row_nrmm_download",
                SettingsRow::NrmmDownloadOrUpdate,
                cx,
                t,
            )
        } else if nrmm.installed {
            self.row_container("gp_set_row_nrmm_launch", SettingsRow::NrmmLaunch, cx, t)
        } else {
            div()
                .id("gp_set_row_nrmm_busy")
                .w_full()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
        };
        let mut nrmm_info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(t.scale.space_xxs())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.scale.space_xs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("No Reload Mod Manager (NRMM)"),
                    )
                    .child(
                        div()
                            .px(t.scale.space_xs())
                            .py(t.scale.space_xxs())
                            .rounded(t.radius.sm)
                            .bg(t.colors.bg_surface_elevated)
                            .text_size(t.typography.xs())
                            .text_color(if nrmm.update_available {
                                t.colors.warning
                            } else if nrmm.installed {
                                t.colors.success
                            } else {
                                t.colors.text_muted
                            })
                            .child(nrmm_status),
                    ),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_muted)
                    .child("Aglglg/No-Reload-Mod-Manager · Auto-syncs XXMI Mods folders; press Alt+W in-game or open from System Tray."),
            );
        if let Some(err) = nrmm.error.as_deref() {
            nrmm_info = nrmm_info.child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.danger)
                    .child(err.to_string()),
            );
        }
        let mut nrmm_actions = div().flex().items_center().gap(t.scale.space_xs());
        if !nrmm.installed {
            nrmm_actions = nrmm_actions.child(
                Button::new(if nrmm.busy { "Downloading..." } else { "Download" })
                    .id("gp_set_nrmm_download_btn")
                    .tone(ButtonTone::Primary)
                    .size(ButtonSize::Sm)
                    .disabled(nrmm.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.download_or_update_nrmm(cx);
                    })),
            );
        } else {
            nrmm_actions = nrmm_actions
                .child(
                    Button::new("Launch")
                        .id("gp_set_nrmm_launch_btn")
                        .tone(ButtonTone::Primary)
                        .size(ButtonSize::Sm)
                        .disabled(nrmm.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.launch_nrmm(cx);
                        })),
                )
                .child(
                    Button::new(if nrmm.busy { "Updating..." } else { "Update" })
                        .id("gp_set_nrmm_update_btn")
                        .tone(if nrmm.update_available {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Secondary
                        })
                        .size(ButtonSize::Sm)
                        .disabled(!nrmm.update_available || checking || nrmm.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.download_or_update_nrmm(cx);
                        })),
                );
        }
        items.push(
            nrmm_card
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(nrmm_info)
                .child(nrmm_actions)
                .into_any_element(),
        );

        let nrmm_auto_row = if nrmm.installed {
            self.row_container(
                "gp_set_row_nrmm_auto_launch",
                SettingsRow::NrmmAutoLaunchToggle,
                cx,
                t,
            )
        } else {
            div()
                .id("gp_set_row_nrmm_auto_launch_disabled")
                .w_full()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
        };
        items.push(
            nrmm_auto_row
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(t.scale.space_xxs())
                        .child(
                            div()
                                .text_size(t.typography.sm())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if nrmm.installed {
                                    t.colors.text_primary
                                } else {
                                    t.colors.text_muted
                                })
                                .child("Auto-launch NRMM with XXMI"),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(if nrmm.installed {
                                    "Automatically sync Mods paths and start NRMM in the background when launching a game with XXMI active."
                                } else {
                                    "Download No Reload Mod Manager above to enable auto-launch."
                                }),
                        ),
                )
                .child(self.nrmm_auto_launch_toggle.clone())
                .into_any_element(),
        );

        // 2.8 Single Delete XXMI Control (2-step inline flow: ChooseMode -> Confirm)
        if overview.can_delete_anything() {
            let preserved_codes = overview.preserved_user_data_codes();
            let delete_subtitle = if overview.has_any_installed_runtime() {
                "Remove XXMI runtime (Core Libs, NRMM, game importers) with option to keep or wipe mod data.".to_string()
            } else {
                format!(
                    "Preserved mod data found on disk ({}). Use Clean Remove to delete it.",
                    preserved_codes.join(", ")
                )
            };
            let delete_row = if !delete_disabled {
                self.row_container("gp_set_row_xxmi_delete", SettingsRow::XxmiDelete, cx, t)
            } else {
                div()
                    .id("gp_set_row_xxmi_delete_disabled")
                    .w_full()
                    .p(t.scale.space_md())
                    .bg(t.colors.bg_surface)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .rounded(t.radius.md)
            };
            items.push(
                delete_row
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(t.scale.space_xxs())
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .child("Delete XXMI"),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(if overview.has_any_installed_runtime() {
                                        t.colors.text_muted
                                    } else {
                                        t.colors.warning
                                    })
                                    .child(delete_subtitle),
                            ),
                    )
                    .child(
                        Button::new("Delete")
                            .id("gp_set_xxmi_delete_btn")
                            .tone(ButtonTone::Danger)
                            .size(ButtonSize::Sm)
                            .disabled(delete_disabled)
                            .icon(
                                svg()
                                    .path("icons/trash.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(t.colors.text_on_accent),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.request_xxmi_delete_menu();
                                this.inline_prompt_choice = 0;
                                this.pending_scroll_to_focus = true;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );

            match self.state.xxmi_delete_prompt() {
                Some(XxmiDeletePrompt::ChooseMode) => {
                    items.push(self.render_xxmi_mode_picker_banner(
                        overview.has_any_installed_runtime(),
                        t,
                        cx,
                    ));
                }
                Some(XxmiDeletePrompt::Confirm(mode)) => {
                    let (label, accent) = match mode {
                        XxmiDeleteMode::RuntimeOnly => ("Yes, Delete XXMI Only", t.colors.warning),
                        XxmiDeleteMode::CleanRemove => ("Yes, Clean Remove", t.colors.danger),
                    };
                    items.push(self.render_confirm_banner(
                        "gp_set_confirm_delete_xxmi_banner",
                        delete_xxmi_warning_message(mode, &preserved_codes),
                        label,
                        accent,
                        t,
                        cx,
                    ));
                }
                None => {}
            }

            if running_state != RunningState::Idle {
                items.push(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.warning)
                        .child("Close the running game before deleting XXMI.")
                        .into_any_element(),
                );
            }
        }

        // 3. Per-Game Official Importer Cards (6 Games)
        for pkg_id in dolphin_domain::XxmiPackageId::GAME_PACKAGES {
            let state = overview.package(pkg_id);
            let installed = state.is_some_and(|p| p.installed);
            let enabled = state.is_some_and(|p| p.enabled);
            let update_available = state.is_some_and(|p| p.update_available);
            let pkg_busy = state.is_some_and(|p| p.busy);
            let err_msg = state.and_then(|p| p.error.clone());

            let status_text = if pkg_busy {
                "Downloading...".to_string()
            } else if update_available {
                let latest = state
                    .and_then(|p| p.latest_version.as_deref())
                    .unwrap_or("new");
                format!("Update v{latest}")
            } else if installed {
                let ver = state
                    .and_then(|p| p.installed_version.as_deref())
                    .unwrap_or("installed");
                format!("v{ver}")
            } else {
                "Not Installed".to_string()
            };

            let code = pkg_id.short_code();
            let game_name = pkg_id.display_name();
            let repo = pkg_id.repo();
            let game_id = pkg_id.game_id().unwrap_or_default().to_string();

            let mut header = div()
                .w_full()
                .pt(t.scale.space_xs())
                .flex()
                .flex_col()
                .gap(t.scale.space_xxs())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_sm())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.scale.space_xs())
                                .child(
                                    div()
                                        .text_size(t.typography.sm())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_primary)
                                        .child(format!("{game_name} · {code}")),
                                )
                                .child(
                                    div()
                                        .px(t.scale.space_xs())
                                        .py(t.scale.space_xxs())
                                        .rounded(t.radius.sm)
                                        .bg(t.colors.bg_surface_elevated)
                                        .text_size(t.typography.xs())
                                        .text_color(if update_available {
                                            t.colors.warning
                                        } else if installed {
                                            t.colors.success
                                        } else {
                                            t.colors.text_muted
                                        })
                                        .child(status_text),
                                ),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(repo),
                        ),
                );
            if let Some(err) = err_msg {
                header = header.child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.danger)
                        .child(err),
                );
            }
            items.push(header.into_any_element());

            if !installed {
                let has_old_data = state.is_some_and(|p| p.has_existing_user_data);
                let del_row = (has_old_data && !delete_disabled)
                    .then_some(SettingsRow::XxmiDeletePackage(pkg_id));
                let dl_row = if !any_busy {
                    self.dual_row_container(
                        format!("gp_set_row_xxmi_dl_{code}"),
                        SettingsRow::XxmiDownloadPackage(pkg_id),
                        del_row.clone(),
                        cx,
                        t,
                    )
                } else {
                    div()
                        .id(SharedString::from(format!("gp_set_row_xxmi_dl_busy_{code}")))
                        .w_full()
                        .p(t.scale.space_md())
                        .bg(t.colors.bg_surface)
                        .border_1()
                        .border_color(t.colors.border_subtle)
                        .rounded(t.radius.md)
                };
                let mut dl_info = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Download required before enabling XXMI for this game."),
                    );
                if has_old_data {
                    dl_info = dl_info.child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.warning)
                            .child("Old mod data detected (Mods/, ShaderFixes/, d3dx_user.ini)."),
                    );
                }
                let dl_btn = Button::new(if pkg_busy {
                    "Downloading..."
                } else {
                    "Download"
                })
                .id(SharedString::from(format!("gp_set_xxmi_dl_btn_{code}")))
                .tone(ButtonTone::Primary)
                .size(ButtonSize::Sm)
                .disabled(any_busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_or_download_xxmi_package(pkg_id, cx);
                }));
                let mut dl_actions = div()
                    .flex()
                    .items_center()
                    .gap(t.scale.space_sm())
                    .children(self.xxmi_game_toggles.get(&pkg_id).cloned())
                    .child(if del_row.is_some() {
                        self.focus_button_wrap(&SettingsRow::XxmiDownloadPackage(pkg_id), t, cx)
                            .child(dl_btn)
                            .into_any_element()
                    } else {
                        dl_btn.into_any_element()
                    });
                if has_old_data {
                    dl_actions = dl_actions.child(
                        self.focus_button_wrap(&SettingsRow::XxmiDeletePackage(pkg_id), t, cx)
                            .child(
                                Button::new("Delete Data")
                                    .id(SharedString::from(format!(
                                        "gp_set_xxmi_del_data_btn_{code}"
                                    )))
                                    .tone(ButtonTone::Danger)
                                    .size(ButtonSize::Sm)
                                    .disabled(delete_disabled)
                                    .icon(
                                        svg()
                                            .path("icons/trash.svg")
                                            .size(t.scale.icon_sm())
                                            .text_color(t.colors.text_on_accent),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.request_xxmi_package_delete_confirm(
                                            pkg_id,
                                            XxmiDeleteMode::CleanRemove,
                                        );
                                        this.inline_prompt_choice = 0;
                                        this.pending_scroll_to_focus = true;
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                items.push(
                    dl_row
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_md())
                        .child(dl_info)
                        .child(dl_actions)
                        .into_any_element(),
                );

                if self.state.xxmi_reinstall_prompt() == Some(pkg_id) {
                    items.push(self.render_xxmi_reinstall_prompt_banner(pkg_id, t, cx));
                }
            } else {
                items.push(
                    self.row_container(
                        format!("gp_set_row_xxmi_toggle_{code}"),
                        SettingsRow::XxmiGameToggle(pkg_id),
                        cx,
                        t,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(t.scale.space_xxs())
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(t.colors.text_primary)
                                    .child(format!("Enable {code}")),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(t.colors.text_muted)
                                    .child(if !master_enabled && enabled {
                                        "Turn on the master XXMI switch above to inject on launch."
                                    } else {
                                        "Inject 3DMigoto mods when launching this game."
                                    }),
                            ),
                    )
                    .children(self.xxmi_game_toggles.get(&pkg_id).cloned())
                    .into_any_element(),
                );

                let gid_for_mods = game_id.clone();
                let del_row = (!delete_disabled)
                    .then_some(SettingsRow::XxmiDeletePackage(pkg_id));
                items.push(
                    self.dual_row_container(
                        format!("gp_set_row_xxmi_mods_{code}"),
                        SettingsRow::XxmiOpenModsDir(pkg_id),
                        del_row.clone(),
                        cx,
                        t,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_secondary)
                            .child(format!("{code} Mods Folder & Package Actions")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .child(
                                self.focus_button_wrap(
                                    &SettingsRow::XxmiOpenModsDir(pkg_id),
                                    t,
                                    cx,
                                )
                                .child(
                                    Button::new("Open Mods Folder")
                                        .id(SharedString::from(format!(
                                            "gp_set_xxmi_mods_btn_{code}"
                                        )))
                                        .tone(ButtonTone::Secondary)
                                        .size(ButtonSize::Sm)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_xxmi_mods_dir(gid_for_mods.clone(), cx);
                                        })),
                                ),
                            )
                            .child(
                                Button::new(if pkg_busy { "Updating..." } else { "Update" })
                                    .id(SharedString::from(format!("gp_set_xxmi_upd_btn_{code}")))
                                    .tone(if update_available {
                                        ButtonTone::Primary
                                    } else {
                                        ButtonTone::Secondary
                                    })
                                    .size(ButtonSize::Sm)
                                    .disabled(!update_available || checking || any_busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.download_or_update_xxmi_package(pkg_id, cx);
                                    })),
                            )
                            .child(
                                self.focus_button_wrap(
                                    &SettingsRow::XxmiDeletePackage(pkg_id),
                                    t,
                                    cx,
                                )
                                .child(
                                    Button::new("Delete")
                                        .id(SharedString::from(format!(
                                            "gp_set_xxmi_del_btn_{code}"
                                        )))
                                        .tone(ButtonTone::Danger)
                                        .size(ButtonSize::Sm)
                                        .disabled(delete_disabled)
                                        .icon(
                                            svg()
                                                .path("icons/trash.svg")
                                                .size(t.scale.icon_sm())
                                                .text_color(t.colors.text_on_accent),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.request_xxmi_package_delete_menu(pkg_id);
                                            this.inline_prompt_choice = 0;
                                            this.pending_scroll_to_focus = true;
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )
                    .into_any_element(),
                );

                if update_available && !checking && !any_busy {
                    items.push(
                        self.row_container(
                            format!("gp_set_row_xxmi_upd_{code}"),
                            SettingsRow::XxmiUpdatePackage(pkg_id),
                            cx,
                            t,
                        )
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(t.scale.space_md())
                        .child(
                            div()
                                .text_size(t.typography.sm())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(t.colors.warning)
                                .child(format!("Update {code} Package (preserves Mods/)")),
                        )
                        .child(
                            Button::new("Update Now")
                                .id(SharedString::from(format!("gp_set_xxmi_upd_row_btn_{code}")))
                                .tone(ButtonTone::Primary)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_or_update_xxmi_package(pkg_id, cx);
                                })),
                        )
                        .into_any_element(),
                    );
                }
            }

            if let Some((prompt_pkg, prompt_stage)) = self.state.xxmi_package_delete_prompt()
                && prompt_pkg == pkg_id
            {
                match prompt_stage {
                    XxmiDeletePrompt::ChooseMode => {
                        items.push(self.render_xxmi_package_mode_picker_banner(pkg_id, t, cx));
                    }
                    XxmiDeletePrompt::Confirm(mode) => {
                        let (label, accent) = match mode {
                            XxmiDeleteMode::RuntimeOnly => {
                                (format!("Yes, Delete {code} Only"), t.colors.warning)
                            }
                            XxmiDeleteMode::CleanRemove => {
                                (format!("Yes, Clean Remove {code}"), t.colors.danger)
                            }
                        };
                        items.push(self.render_confirm_banner(
                            SharedString::from(format!("gp_set_confirm_del_xxmi_pkg_{code}")),
                            delete_xxmi_package_warning_message(pkg_id, mode),
                            label,
                            accent,
                            t,
                            cx,
                        ));
                    }
                }
            }
        }

        items
    }

    fn render_about_category(&self, t: &DesignTokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let app_update = self.session.read(cx).app_update.clone();
        let version_badge = if app_update.current_version.trim().is_empty() {
            "Dev".to_string()
        } else {
            format!("v{}", app_update.current_version)
        };

        let logo_w = gpui::Pixels::from(f32::from(t.scale.home_brand_logo_width()) * 0.72);
        let logo_h = gpui::Pixels::from(f32::from(t.scale.home_brand_logo_height()) * 0.72);
        let hero_card = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.scale.space_sm())
            .py(t.scale.space_md())
            .child(
                img("logo/logo-horizontal.png")
                    .w(logo_w)
                    .h(logo_h)
                    .object_fit(gpui::ObjectFit::Contain)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_center()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_secondary)
                            .child("Native Linux game launcher built with Rust & GPUI."),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Author: budicuy · License: MIT"),
                    ),
            )
            .child(
                div()
                    .px(t.scale.space_sm())
                    .py(t.scale.space_xxs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.bg_surface_elevated)
                    .text_size(t.typography.xs())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.accent_primary)
                    .child(version_badge),
            )
            .into_any_element();

        let support_header = div()
            .pt(t.scale.space_xs())
            .text_size(t.typography.xs())
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(t.colors.text_muted)
            .child("FEEDBACK & SUPPORT")
            .into_any_element();

        let links_header = div()
            .pt(t.scale.space_xs())
            .text_size(t.typography.xs())
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(t.colors.text_muted)
            .child("LINKS")
            .into_any_element();

        let copy_label = if self.system_info_copied {
            "Copied"
        } else {
            "Copy Info"
        };

        vec![
            hero_card,
            support_header,
            self.render_about_link_row(
                "gp_set_row_about_bug",
                "gp_set_btn_about_bug",
                SettingsRow::AboutBugReport,
                "Bug Report",
                "Report a crash, download error, or UI issue on GitHub",
                "Report a Bug",
                "icons/external-link.svg",
                BUG_REPORT_ISSUE_URL,
                t,
                cx,
            ),
            self.render_about_link_row(
                "gp_set_row_about_game_req",
                "gp_set_btn_about_game_req",
                SettingsRow::AboutGameRequest,
                "Game Request",
                "Suggest a new Windows PC game to support in Dolphin Launcher",
                "Request a Game",
                "icons/external-link.svg",
                GAME_REQUEST_ISSUE_URL,
                t,
                cx,
            ),
            self.row_container(
                "gp_set_row_about_copy_sys",
                SettingsRow::AboutCopySystemInfo,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Copy System Info"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Copy launcher, Proton, OS, and session details for bug reports"),
                    ),
            )
            .child(
                Button::new(copy_label)
                    .id("gp_set_btn_about_copy_sys")
                    .tone(if self.system_info_copied {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    })
                    .size(ButtonSize::Sm)
                    .icon(
                        svg()
                            .path(if self.system_info_copied {
                                "icons/check.svg"
                            } else {
                                "icons/copy.svg"
                            })
                            .size(t.scale.icon_sm())
                            .text_color(if self.system_info_copied {
                                t.colors.text_on_accent
                            } else {
                                t.colors.text_primary
                            }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_system_info(cx);
                    })),
            )
            .into_any_element(),
            self.row_container(
                "gp_set_row_about_logs",
                SettingsRow::AboutOpenLogs,
                cx,
                t,
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child("Game Session Logs"),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child("Open ~/.cache/dolphin-launcher/ to attach session logs"),
                    ),
            )
            .child(
                Button::new("Open Folder")
                    .id("gp_set_btn_about_logs")
                    .tone(ButtonTone::Secondary)
                    .size(ButtonSize::Sm)
                    .icon(
                        svg()
                            .path("icons/folder.svg")
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    )
                    .on_click(|_, _, _| {
                        open_launcher_logs_dir();
                    }),
            )
            .into_any_element(),
            links_header,
            self.render_about_link_row(
                "gp_set_row_about_website",
                "gp_set_btn_about_website",
                SettingsRow::AboutWebsite,
                "Official Website",
                "dolphinlauncher.vercel.app",
                "Open Website",
                "icons/globe.svg",
                ABOUT_WEBSITE_URL,
                t,
                cx,
            ),
            self.render_about_link_row(
                "gp_set_row_about_github",
                "gp_set_btn_about_github",
                SettingsRow::AboutGithubRepo,
                "GitHub Repository",
                "github.com/budicuy/dolphin-launcher",
                "Open GitHub",
                "icons/github.svg",
                ABOUT_GITHUB_URL,
                t,
                cx,
            ),
            self.render_about_link_row(
                "gp_set_row_about_proton",
                "gp_set_btn_about_proton",
                SettingsRow::AboutDolphinProton,
                "Dolphin Proton",
                "github.com/budicuy/dolphin-proton",
                "Open Repo",
                "icons/cpu.svg",
                ABOUT_PROTON_REPO_URL,
                t,
                cx,
            ),
            self.render_about_link_row(
                "gp_set_row_about_hud",
                "gp_set_btn_about_hud",
                SettingsRow::AboutDolphinHud,
                "Dolphin HUD",
                "github.com/budicuy/dolphin-hud",
                "Open Repo",
                "icons/monitor.svg",
                ABOUT_HUD_REPO_URL,
                t,
                cx,
            ),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn render_about_link_row(
        &self,
        row_id: &'static str,
        btn_id: &'static str,
        row: SettingsRow,
        title: &'static str,
        subtitle: &'static str,
        button_label: &'static str,
        icon_path: &'static str,
        url: &'static str,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.row_container(row_id, row, cx, t)
            .flex()
            .items_center()
            .justify_between()
            .gap(t.scale.space_md())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.sm())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .child(
                Button::new(button_label)
                    .id(btn_id)
                    .tone(ButtonTone::Secondary)
                    .size(ButtonSize::Sm)
                    .icon(
                        svg()
                            .path(icon_path)
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_primary),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if url == ABOUT_HUD_REPO_URL {
                            this.open_external_url_via_backend(url, cx);
                        } else {
                            open_external_url(url);
                        }
                    })),
            )
            .into_any_element()
    }

    fn render_xxmi_mode_picker_banner(
        &self,
        has_runtime: bool,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_ring = should_show_focus_ring(cx);
        let choice_wrap = |focused: bool| {
            let mut w = div().rounded(t.radius.sm).border_2().border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
            if focused {
                w = w.shadow(focus_glow_shadow(t));
            }
            w
        };

        let mut actions = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(t.scale.space_xs())
            .child(
                choice_wrap(show_ring && self.inline_prompt_choice == 0).child(
                    Button::new("Cancel")
                        .id("gp_set_xxmi_mode_cancel_btn")
                        .tone(ButtonTone::Ghost)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_inline_confirmation(cx);
                        })),
                ),
            );

        if has_runtime {
            actions = actions.child(
                choice_wrap(show_ring && self.inline_prompt_choice == 1).child(
                    Button::new("Delete XXMI Only")
                        .id("gp_set_xxmi_mode_runtime_btn")
                        .tone(ButtonTone::Secondary)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state
                                .select_xxmi_delete_mode(XxmiDeleteMode::RuntimeOnly);
                            this.inline_prompt_choice = 0;
                            this.pending_scroll_to_focus = true;
                            cx.notify();
                        })),
                ),
            );
        }

        let clean_idx = if has_runtime { 2 } else { 1 };
        actions = actions.child(
            choice_wrap(show_ring && self.inline_prompt_choice == clean_idx).child(
                Button::new("Clean Remove")
                    .id("gp_set_xxmi_mode_clean_btn")
                    .tone(ButtonTone::Danger)
                    .size(ButtonSize::Sm)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state
                            .select_xxmi_delete_mode(XxmiDeleteMode::CleanRemove);
                        this.inline_prompt_choice = 0;
                        this.pending_scroll_to_focus = true;
                        cx.notify();
                    })),
            ),
        );

        let desc = if has_runtime {
            "Choose how to remove XXMI:\n• Delete XXMI Only — Removes Core Libs, NRMM & game importers; keeps Mods/, ShaderFixes/, and d3dx_user.ini.\n• Clean Remove — Permanently deletes all XXMI files including Mods/, ShaderFixes/, and d3dx_user.ini."
        } else {
            "Only preserved mod data remains on disk. Choose Clean Remove to permanently delete all saved XXMI mod data."
        };

        div()
            .id("gp_set_xxmi_mode_picker_banner")
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface_elevated)
            .border_1()
            .border_color(t.colors.warning)
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(desc),
            )
            .child(actions)
            .into_any_element()
    }

    fn render_xxmi_reinstall_prompt_banner(
        &self,
        pkg: dolphin_domain::XxmiPackageId,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_ring = should_show_focus_ring(cx);
        let choice_wrap = |focused: bool| {
            let mut w = div().rounded(t.radius.sm).border_2().border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
            if focused {
                w = w.shadow(focus_glow_shadow(t));
            }
            w
        };

        div()
            .id(SharedString::from(format!(
                "gp_set_xxmi_reinstall_banner_{}",
                pkg.short_code()
            )))
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface_elevated)
            .border_1()
            .border_color(t.colors.warning)
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.warning)
                    .child(xxmi_existing_data_reinstall_message(pkg)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(t.scale.space_xs())
                    .child(
                        choice_wrap(show_ring && self.inline_prompt_choice == 0).child(
                            Button::new("Cancel")
                                .id("gp_set_xxmi_reinstall_cancel_btn")
                                .tone(ButtonTone::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_inline_confirmation(cx);
                                })),
                        ),
                    )
                    .child(
                        choice_wrap(show_ring && self.inline_prompt_choice == 1).child(
                            Button::new("Use Existing Data")
                                .id("gp_set_xxmi_reinstall_keep_btn")
                                .tone(ButtonTone::Primary)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.cancel_xxmi_reinstall_prompt();
                                    this.inline_prompt_choice = 0;
                                    this.download_or_update_xxmi_package_with_options(
                                        pkg, false, cx,
                                    );
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        choice_wrap(show_ring && self.inline_prompt_choice == 2).child(
                            Button::new("Clean Install")
                                .id("gp_set_xxmi_reinstall_clean_btn")
                                .tone(ButtonTone::Danger)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.cancel_xxmi_reinstall_prompt();
                                    this.inline_prompt_choice = 0;
                                    this.download_or_update_xxmi_package_with_options(
                                        pkg, true, cx,
                                    );
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_xxmi_package_mode_picker_banner(
        &self,
        pkg: dolphin_domain::XxmiPackageId,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let code = pkg.short_code();
        let name = pkg.display_name();
        let show_ring = should_show_focus_ring(cx);
        let choice_wrap = |focused: bool| {
            let mut w = div().rounded(t.radius.sm).border_2().border_color(if focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
            if focused {
                w = w.shadow(focus_glow_shadow(t));
            }
            w
        };

        let actions = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(t.scale.space_xs())
            .child(
                choice_wrap(show_ring && self.inline_prompt_choice == 0).child(
                    Button::new("Cancel")
                        .id(SharedString::from(format!(
                            "gp_set_xxmi_pkg_mode_cancel_{code}"
                        )))
                        .tone(ButtonTone::Ghost)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_inline_confirmation(cx);
                        })),
                ),
            )
            .child(
                choice_wrap(show_ring && self.inline_prompt_choice == 1).child(
                    Button::new(format!("Delete {code} Only"))
                        .id(SharedString::from(format!(
                            "gp_set_xxmi_pkg_mode_runtime_{code}"
                        )))
                        .tone(ButtonTone::Secondary)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state
                                .choose_xxmi_package_delete_mode(XxmiDeleteMode::RuntimeOnly);
                            this.inline_prompt_choice = 0;
                            this.pending_scroll_to_focus = true;
                            cx.notify();
                        })),
                ),
            )
            .child(
                choice_wrap(show_ring && self.inline_prompt_choice == 2).child(
                    Button::new(format!("Clean Remove {code}"))
                        .id(SharedString::from(format!(
                            "gp_set_xxmi_pkg_mode_clean_{code}"
                        )))
                        .tone(ButtonTone::Danger)
                        .size(ButtonSize::Sm)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state
                                .choose_xxmi_package_delete_mode(XxmiDeleteMode::CleanRemove);
                            this.inline_prompt_choice = 0;
                            this.pending_scroll_to_focus = true;
                            cx.notify();
                        })),
                ),
            );

        let desc = format!(
            "Choose how to remove {name} ({code}):\n• Delete {code} Only — Removes importer runtime files and disables {code}; keeps Mods/, ShaderFixes/, and d3dx_user.ini.\n• Clean Remove {code} — Permanently deletes the {code} package directory including Mods/, ShaderFixes/, and d3dx_user.ini, and removes its NRMM path entry."
        );

        div()
            .id(SharedString::from(format!(
                "gp_set_xxmi_pkg_mode_picker_{code}"
            )))
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface_elevated)
            .border_1()
            .border_color(t.colors.warning)
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.text_secondary)
                    .child(desc),
            )
            .child(actions)
            .into_any_element()
    }

    fn render_confirm_banner(
        &self,
        id: impl Into<ElementId>,
        warning_msg: String,
        confirm_label: impl Into<SharedString>,
        border_accent: gpui::Hsla,
        t: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_ring = should_show_focus_ring(cx);
        let cancel_focused = show_ring && self.inline_prompt_choice == 0;
        let confirm_focused = show_ring && self.inline_prompt_choice == 1;

        let mut cancel_wrap = div()
            .rounded(t.radius.sm)
            .border_2()
            .border_color(if cancel_focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
        if cancel_focused {
            cancel_wrap = cancel_wrap.shadow(focus_glow_shadow(t));
        }

        let mut confirm_wrap = div()
            .rounded(t.radius.sm)
            .border_2()
            .border_color(if confirm_focused {
                t.colors.border_focus
            } else {
                t.colors.transparent
            });
        if confirm_focused {
            confirm_wrap = confirm_wrap.shadow(focus_glow_shadow(t));
        }

        div()
            .id(id)
            .w_full()
            .p(t.scale.space_md())
            .rounded(t.radius.md)
            .bg(t.colors.bg_surface_elevated)
            .border_1()
            .border_color(border_accent)
            .flex()
            .flex_col()
            .gap(t.scale.space_sm())
            .child(
                div()
                    .text_size(t.typography.xs())
                    .text_color(border_accent)
                    .child(warning_msg),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(t.scale.space_xs())
                    .child(
                        cancel_wrap.child(
                            Button::new("Cancel")
                                .id("gp_set_confirm_cancel_btn")
                                .tone(ButtonTone::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_inline_confirmation(cx);
                                })),
                        ),
                    )
                    .child(
                        confirm_wrap.child(
                            Button::new(confirm_label)
                                .id("gp_set_confirm_exec_btn")
                                .tone(ButtonTone::Danger)
                                .size(ButtonSize::Sm)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.execute_inline_confirmation(cx);
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input_focused = self.active_category == SettingsCategory::General
            && self
                .steamgriddb_api_key_input
                .focus_handle(cx)
                .is_focused(window);
        if input_focused {
            self.text_edit.enter();
        } else {
            self.text_edit.exit();
        }
        if self.pending_scroll_to_focus {
            if self.active_zone == SettingsFocusZone::Content
                && let Some(row) = self.focused_row.clone()
            {
                let _ = self.ensure_focused_visible(&row, cx);
            } else {
                self.pending_scroll_to_focus = false;
            }
        }
        let t = *cx.tokens();
        self.focus_bounds.borrow_mut().clear();

        let show_ring = should_show_focus_ring(cx);
        let mut rail = div()
            .id("gamepad-settings-rail")
            .w(t.scale.gamepad_settings_rail_width())
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(t.colors.border_divider)
            .p(t.scale.space_md())
            .flex()
            .flex_col()
            .gap(t.scale.space_xs());

        let (proton_status, hud_status, app_update_status) = {
            let sess = self.session.read(cx);
            (
                sess.native_proton.clone(),
                sess.dolphin_hud.clone(),
                sess.app_update.clone(),
            )
        };

        for cat in SettingsCategory::ALL {
            let is_active = cat == self.active_category;
            let badge_count = settings_category_badge_count(
                cat,
                &proton_status,
                &hud_status,
                &app_update_status,
            );
            let is_focused = show_ring
                && !self.has_inline_confirmation()
                && self.active_zone == SettingsFocusZone::Rail
                && is_active;
            let mut item = div()
                .id(SharedString::from(format!(
                    "gp_set_rail_{}",
                    cat.label().to_lowercase().replace(' ', "_")
                )))
                .cursor_pointer()
                .w_full()
                .px(t.scale.space_sm())
                .py(t.scale.space_sm())
                .rounded(t.radius.md)
                .flex()
                .items_center()
                .gap(t.scale.space_sm())
                .bg(if is_focused {
                    t.colors.accent_primary
                } else if is_active {
                    t.colors.accent_soft
                } else {
                    t.colors.transparent
                })
                .hover(|s| {
                    if is_active {
                        s
                    } else {
                        s.bg(t.colors.bg_surface_hover)
                    }
                });

            if is_focused || is_active {
                item = item.border_1().border_color(t.colors.accent_primary);
            } else {
                item = item.border_1().border_color(t.colors.transparent);
            }

            item = item
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_category(cat, cx);
                }))
                .child(
                    svg()
                        .path(cat.icon_path())
                        .size(t.scale.icon_sm())
                        .text_color(if is_focused {
                            t.colors.text_on_accent
                        } else if is_active {
                            t.colors.accent_primary
                        } else {
                            t.colors.text_secondary
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(t.typography.sm())
                        .font_weight(if is_active {
                            gpui::FontWeight::BOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(if is_focused {
                            t.colors.text_on_accent
                        } else if is_active {
                            t.colors.text_primary
                        } else {
                            t.colors.text_secondary
                        })
                        .child(cat.label()),
                );

            if badge_count > 0 {
                item = item.child(
                    div()
                        .flex_shrink_0()
                        .px(t.scale.space_xxs())
                        .min_w(t.scale.badge_size())
                        .h(t.scale.badge_size())
                        .rounded(t.radius.full)
                        .bg(t.colors.accent_primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(t.typography.xs())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.colors.text_on_accent)
                        .child(badge_count.to_string()),
                );
            }

            rail = rail.child(item);
        }

        let category_header = div()
            .w_full()
            .pb(t.scale.space_sm())
            .border_b_1()
            .border_color(t.colors.border_divider)
            .flex()
            .items_center()
            .gap(t.scale.space_sm())
            .child(
                svg()
                    .path(self.active_category.icon_path())
                    .size(t.scale.icon_md())
                    .text_color(t.colors.accent_primary),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xxs())
                    .child(
                        div()
                            .text_size(t.typography.lg())
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(t.colors.text_primary)
                            .child(self.active_category.label()),
                    )
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child(self.active_category.description()),
                    ),
            );

        let category_rows = match self.active_category {
            SettingsCategory::General => self.render_general_category(&t, cx),
            SettingsCategory::Downloads => self.render_downloads_category(&t, cx),
            SettingsCategory::Storage => self.render_storage_category(cx),
            SettingsCategory::Proton => self.render_proton_category(&t, cx),
            SettingsCategory::DolphinHud => self.render_dolphin_hud_category(&t, cx),
            SettingsCategory::Prefixes => self.render_prefixes_category(&t, cx),
            SettingsCategory::Xxmi => self.render_xxmi_category(&t, cx),
            SettingsCategory::Updates => self.render_updates_category(&t, cx),
            SettingsCategory::About => self.render_about_category(&t, cx),
        };

        let mut content = div()
            .id("gamepad-settings-content-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .p(t.scale.space_lg())
            .flex()
            .flex_col()
            .gap(t.scale.space_md())
            .child(category_header);

        for el in category_rows {
            content = content.child(el);
        }

        div()
            .id("gamepad-settings-panel-root")
            .size_full()
            .flex()
            .flex_row()
            .min_h_0()
            .child(rail)
            .child(content)
    }
}

#[cfg(test)]
pub(super) fn test_mock_backend() -> Arc<dyn LauncherBackend> {
    Arc::new(tests::MockSettingsBackend::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    use gpui::{AppContext, WindowOptions};
    use dolphin_backend_api::BackendFuture;
    use dolphin_domain::{
        AppUpdateOperationState, AppUpdateStatus, BackendError, BackendEvent, BootstrapSnapshot,
        CreateInstallRequest, ExternalTarget, GameAction, GamePreflightInfo, InstallCard,
        InstallDetails, InstallId, InstallSettingPatch, OptionalPackAction, PrefixEntryInfo,
        QueueCommand, ShaderCacheInfo, UninstallOptions, UpdateChannel, VerifyScope,
    };

    use crate::assets::DolphinAssets;

    #[test]
    fn settings_category_badge_count_marks_only_proton_hud_and_updates_categories() {
        let proton = NativeProtonStatus {
            update_available: true,
            ..NativeProtonStatus::default()
        };
        let hud = DolphinHudStatus {
            installed: true,
            update_available: true,
            ..DolphinHudStatus::default()
        };
        let app_update = AppUpdateStatus {
            update_available: true,
            ..AppUpdateStatus::default()
        };
        let app_ready = AppUpdateStatus {
            update_available: false,
            operation: AppUpdateOperationState::ReadyToRestart,
            ..AppUpdateStatus::default()
        };

        for cat in SettingsCategory::ALL {
            let expected = match cat {
                SettingsCategory::Proton
                | SettingsCategory::DolphinHud
                | SettingsCategory::Updates => 1,
                SettingsCategory::General
                | SettingsCategory::Downloads
                | SettingsCategory::Storage
                | SettingsCategory::Prefixes
                | SettingsCategory::Xxmi
                | SettingsCategory::About => 0,
            };
            assert_eq!(
                settings_category_badge_count(cat, &proton, &hud, &app_update),
                expected
            );
            assert_eq!(
                settings_category_badge_count(cat, &proton, &hud, &app_ready),
                expected
            );
            assert_eq!(
                settings_category_badge_count(
                    cat,
                    &NativeProtonStatus::default(),
                    &DolphinHudStatus::default(),
                    &AppUpdateStatus::default()
                ),
                0
            );
        }
    }

    pub(super) struct MockSettingsBackend {
        patches: Mutex<Vec<GlobalSettingsPatch>>,
        check_app_update_calls: Mutex<usize>,
        install_app_update_calls: Mutex<usize>,
        request_restart_calls: Mutex<usize>,
        check_app_update_result: Mutex<Result<AppUpdateStatus, BackendError>>,
        install_app_update_result: Mutex<Result<AppUpdateStatus, BackendError>>,
        request_restart_result: Mutex<Result<(), BackendError>>,
        delete_dolphin_hud_calls: Mutex<usize>,
        delete_xxmi_calls: Mutex<Vec<dolphin_domain::XxmiDeleteMode>>,
        delete_xxmi_package_calls: Mutex<Vec<(dolphin_domain::XxmiPackageId, dolphin_domain::XxmiDeleteMode)>>,
        xxmi_download_options_calls: Mutex<Vec<(dolphin_domain::XxmiPackageId, bool)>>,
        repair_app_update_calls: Mutex<usize>,
        repair_app_update_result: Mutex<Result<AppUpdateStatus, BackendError>>,
        open_external_calls: Mutex<Vec<ExternalTarget>>,
    }

    impl MockSettingsBackend {
        pub(super) fn new() -> Self {
            Self {
                patches: Mutex::new(Vec::new()),
                check_app_update_calls: Mutex::new(0),
                install_app_update_calls: Mutex::new(0),
                request_restart_calls: Mutex::new(0),
                check_app_update_result: Mutex::new(Ok(AppUpdateStatus::default())),
                install_app_update_result: Mutex::new(Ok(AppUpdateStatus::default())),
                request_restart_result: Mutex::new(Ok(())),
                delete_dolphin_hud_calls: Mutex::new(0),
                delete_xxmi_calls: Mutex::new(Vec::new()),
                delete_xxmi_package_calls: Mutex::new(Vec::new()),
                xxmi_download_options_calls: Mutex::new(Vec::new()),
                repair_app_update_calls: Mutex::new(0),
                repair_app_update_result: Mutex::new(Ok(AppUpdateStatus::default())),
                open_external_calls: Mutex::new(Vec::new()),
            }
        }

        fn repair_app_update_count(&self) -> usize {
            *self
                .repair_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }

        fn recorded_open_external(&self) -> Vec<ExternalTarget> {
            self.open_external_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }

        fn recorded_delete_xxmi_packages(
            &self,
        ) -> Vec<(dolphin_domain::XxmiPackageId, dolphin_domain::XxmiDeleteMode)> {
            self.delete_xxmi_package_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }

        fn delete_dolphin_hud_count(&self) -> usize {
            *self
                .delete_dolphin_hud_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }

        fn recorded_delete_xxmi(&self) -> Vec<dolphin_domain::XxmiDeleteMode> {
            self.delete_xxmi_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }

        fn recorded_xxmi_downloads(&self) -> Vec<(dolphin_domain::XxmiPackageId, bool)> {
            self.xxmi_download_options_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }

        fn recorded_patches(&self) -> Vec<GlobalSettingsPatch> {
            self.patches
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }

        fn check_app_update_count(&self) -> usize {
            *self
                .check_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }

        fn install_app_update_count(&self) -> usize {
            *self
                .install_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }

        fn request_restart_count(&self) -> usize {
            *self
                .request_restart_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }
    }

    fn ready<T: Send + 'static>(value: T) -> BackendFuture<T> {
        Box::pin(async move { value })
    }

    impl LauncherBackend for MockSettingsBackend {
        fn bootstrap(&self) -> BackendFuture<Result<BootstrapSnapshot, BackendError>> {
            ready(Err(BackendError::Validation("unused".into())))
        }
        fn select_install(&self, _id: &str) -> BackendFuture<Result<InstallDetails, BackendError>> {
            ready(Err(BackendError::Validation("unused".into())))
        }
        fn add_install(
            &self,
            _req: CreateInstallRequest,
        ) -> BackendFuture<Result<InstallId, BackendError>> {
            ready(Err(BackendError::Validation("unused".into())))
        }
        fn reorder_installs(
            &self,
            _ordered_ids: Vec<InstallId>,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn update_install_setting(
            &self,
            _id: &str,
            _patch: InstallSettingPatch,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn remove_install(
            &self,
            _id: &str,
            _opts: UninstallOptions,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn resolve_game_preflight(
            &self,
            _game_id: &str,
            _install_dir: &str,
        ) -> BackendFuture<Result<GamePreflightInfo, BackendError>> {
            ready(Err(BackendError::Validation("unused".into())))
        }
        fn verify_install(
            &self,
            _install_id: &str,
            _scope: VerifyScope,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn manage_optional_package(
            &self,
            _install_id: &str,
            _package_id: &str,
            _action: OptionalPackAction,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn trigger_game_action(
            &self,
            _install_id: &str,
            _action: GameAction,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn queue_command(&self, _cmd: QueueCommand) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn delete_prefix(&self, _prefix_name: &str) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn delete_game_data_in_prefix(
            &self,
            _prefix_name: &str,
            _install_id: &str,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn update_global_settings(
            &self,
            patch: GlobalSettingsPatch,
        ) -> BackendFuture<Result<(), BackendError>> {
            self.patches
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(patch);
            ready(Ok(()))
        }
        fn open_external(
            &self,
            target: ExternalTarget,
        ) -> BackendFuture<Result<(), BackendError>> {
            self.open_external_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(target);
            ready(Ok(()))
        }
        fn get_shader_cache_info(
            &self,
            _install_id: &str,
        ) -> BackendFuture<Result<ShaderCacheInfo, BackendError>> {
            ready(Ok(ShaderCacheInfo::default()))
        }
        fn open_shader_cache_dir(
            &self,
            _install_id: &str,
        ) -> BackendFuture<Result<(), BackendError>> {
            ready(Ok(()))
        }
        fn clear_shader_cache(
            &self,
            _install_id: &str,
        ) -> BackendFuture<Result<ShaderCacheInfo, BackendError>> {
            ready(Ok(ShaderCacheInfo::default()))
        }
        fn check_proton_update(&self) -> BackendFuture<Result<NativeProtonStatus, BackendError>> {
            ready(Ok(NativeProtonStatus::default()))
        }
        fn install_or_update_proton(
            &self,
        ) -> BackendFuture<Result<NativeProtonStatus, BackendError>> {
            ready(Ok(NativeProtonStatus::default()))
        }
        fn repair_proton(&self) -> BackendFuture<Result<NativeProtonStatus, BackendError>> {
            ready(Ok(NativeProtonStatus::default()))
        }
        fn check_app_update(&self) -> BackendFuture<Result<AppUpdateStatus, BackendError>> {
            *self
                .check_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner()) += 1;
            let res = self
                .check_app_update_result
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            ready(res)
        }
        fn install_app_update(&self) -> BackendFuture<Result<AppUpdateStatus, BackendError>> {
            *self
                .install_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner()) += 1;
            let res = self
                .install_app_update_result
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            ready(res)
        }
        fn request_restart_for_update(&self) -> BackendFuture<Result<(), BackendError>> {
            *self
                .request_restart_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner()) += 1;
            let res = self
                .request_restart_result
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            ready(res)
        }
        fn repair_app_update(&self) -> BackendFuture<Result<AppUpdateStatus, BackendError>> {
            *self
                .repair_app_update_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner()) += 1;
            let res = self
                .repair_app_update_result
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            ready(res)
        }
        fn delete_dolphin_hud(&self) -> BackendFuture<Result<DolphinHudStatus, BackendError>> {
            *self
                .delete_dolphin_hud_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner()) += 1;
            ready(Ok(DolphinHudStatus::default()))
        }
        fn delete_xxmi(
            &self,
            mode: dolphin_domain::XxmiDeleteMode,
        ) -> BackendFuture<Result<dolphin_domain::XxmiOverview, BackendError>> {
            self.delete_xxmi_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(mode);
            ready(Ok(dolphin_domain::XxmiOverview::default()))
        }
        fn delete_xxmi_package(
            &self,
            pkg: dolphin_domain::XxmiPackageId,
            mode: dolphin_domain::XxmiDeleteMode,
        ) -> BackendFuture<Result<dolphin_domain::XxmiOverview, BackendError>> {
            self.delete_xxmi_package_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push((pkg, mode));
            ready(Ok(dolphin_domain::XxmiOverview::default()))
        }
        fn download_or_update_xxmi_package_with_options(
            &self,
            pkg: dolphin_domain::XxmiPackageId,
            clean_existing_user_data: bool,
        ) -> BackendFuture<Result<dolphin_domain::XxmiOverview, BackendError>> {
            self.xxmi_download_options_calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push((pkg, clean_existing_user_data));
            ready(Ok(dolphin_domain::XxmiOverview::default()))
        }
        fn subscribe_events(&self) -> async_channel::Receiver<BackendEvent> {
            async_channel::unbounded().1
        }
    }

    fn open_test_panel(
        cx: &mut App,
        backend: Arc<dyn LauncherBackend>,
        prefixes: Vec<PrefixEntryInfo>,
        installs: Vec<InstallCard>,
    ) -> (gpui::WindowHandle<SettingsPanel>, Entity<SessionEntity>) {
        cx.set_global(DesignTokens::default());
        let library = cx.new(|_| {
            LibraryEntity(dolphin_app_state::LibraryState {
                installs,
                details: HashMap::new(),
                ..Default::default()
            })
        });
        let session = cx.new(|_| {
            SessionEntity(dolphin_app_state::SessionState {
                prefixes,
                ..Default::default()
            })
        });
        let lib_c = library.clone();
        let sess_c = session.clone();
        let win = cx
            .open_window(WindowOptions::default(), move |_window, cx| {
                cx.new(|cx| SettingsPanel::new(backend, lib_c, sess_c, cx))
            })
            .expect("headless SettingsPanel window opens");
        (win, session)
    }

    #[test]
    fn rail_navigation_switches_categories_and_blocks_entering_empty_prefix_content() {
        let backend = Arc::new(MockSettingsBackend::new());
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, _) = open_test_panel(cx, backend, Vec::new(), Vec::new());
                    win.update(cx, |panel, window, cx| {
                        assert_eq!(panel.active_category(), SettingsCategory::General);
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                        assert!(!panel.is_capturing_back());

                        for expected in [
                            SettingsCategory::Downloads,
                            SettingsCategory::Storage,
                            SettingsCategory::Proton,
                            SettingsCategory::DolphinHud,
                            SettingsCategory::Prefixes,
                            SettingsCategory::Xxmi,
                            SettingsCategory::Updates,
                            SettingsCategory::About,
                        ] {
                            assert!(panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx
                            ));
                            assert_eq!(panel.active_category(), expected);
                        }

                        // Clamp at bottom of rail
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert_eq!(panel.active_category(), SettingsCategory::About);

                        // Step back up to Prefixes (About -> Updates -> Xxmi -> Prefixes)
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Up),
                            window,
                            cx
                        ));
                        assert_eq!(panel.active_category(), SettingsCategory::Updates);
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Up),
                            window,
                            cx
                        ));
                        assert_eq!(panel.active_category(), SettingsCategory::Xxmi);
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Up),
                            window,
                            cx
                        ));
                        assert_eq!(panel.active_category(), SettingsCategory::Prefixes);

                        // Empty Prefixes category must stay in Rail when Right or Confirm is pressed
                        assert!(panel.focus_rows(cx).is_empty());
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                    })
                    .expect("panel update succeeds");
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn content_back_returns_to_rail_and_inline_confirm_traps_navigation() {
        let backend = Arc::new(MockSettingsBackend::new());
        let shared = PrefixEntryInfo {
            name: "SHARED".into(),
            path: "/prefixes/SHARED".into(),
            size_bytes: 1_024_000,
            is_shared: true,
            used_by_install_ids: vec!["genshin".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, _) = open_test_panel(
                        cx,
                        backend,
                        vec![shared],
                        vec![InstallCard {
                            id: "genshin".into(),
                            game_id: "genshin".into(),
                            display_name: "Genshin Impact".into(),
                            icon_path: None,
                            background_image_path: None,
                            installed_version: "1.0.0".into(),
                            latest_version: "1.0.0".into(),
                            sort_order: 0,
                            is_local_game: false,
                            has_custom_background: false,
                            last_played_at: None,
                        }],
                    );
                    win.update(cx, |panel, window, cx| {
                        // Move to Downloads, enter Content, then Back returns to Rail
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        assert_eq!(panel.active_category(), SettingsCategory::Downloads);
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);
                        assert!(panel.is_capturing_back());
                        assert!(panel.handle_gamepad_command(GamepadCommand::Back, window, cx));
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                        assert!(!panel.is_capturing_back());

                        // Navigate to Prefixes, enter Content, trigger inline confirmation
                        for _ in 0..4 {
                            panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx,
                            );
                        }
                        assert_eq!(panel.active_category(), SettingsCategory::Prefixes);
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);
                        // Step from OpenSharedPrefix -> OpenGameInPrefix -> DeleteGameInPrefix
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert!(panel.has_inline_confirmation());
                        assert!(panel.is_capturing_back());

                        // Up/Down must be trapped and not leave confirmation or change zone
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Up),
                            window,
                            cx
                        ));
                        assert!(panel.has_inline_confirmation());

                        // Right switches from Cancel to Confirm, Left switches back to Cancel
                        assert_eq!(panel.inline_prompt_choice, 0);
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert_eq!(panel.inline_prompt_choice, 1);
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Left),
                            window,
                            cx
                        ));
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Back cancels inline confirmation without leaving Content
                        assert!(panel.handle_gamepad_command(GamepadCommand::Back, window, cx));
                        assert!(!panel.has_inline_confirmation());
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);
                    })
                    .expect("panel update succeeds");
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn shared_prefix_has_no_full_delete_target_only_per_game_delete() {
        let backend = Arc::new(MockSettingsBackend::new());
        let shared = PrefixEntryInfo {
            name: "SHARED".into(),
            path: "/prefixes/SHARED".into(),
            size_bytes: 2_048_000,
            is_shared: true,
            used_by_install_ids: vec!["genshin".into(), "hsr".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };
        let legacy = PrefixEntryInfo {
            name: "legacy-wuwa".into(),
            path: "/prefixes/legacy-wuwa".into(),
            size_bytes: 512_000,
            is_shared: false,
            used_by_install_ids: vec!["wuwa".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, _) = open_test_panel(cx, backend, vec![shared, legacy], Vec::new());
                    win.update(cx, |panel, window, cx| {
                        for _ in 0..5 {
                            panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx,
                            );
                        }
                        assert_eq!(panel.active_category(), SettingsCategory::Prefixes);
                        let rows = panel.focus_rows(cx);
                        assert_eq!(
                            rows,
                            vec![
                                SettingsRow::OpenSharedPrefix("SHARED".into()),
                                SettingsRow::OpenGameInPrefix("SHARED".into(), "genshin".into()),
                                SettingsRow::DeleteGameInPrefix("SHARED".into(), "genshin".into()),
                                SettingsRow::OpenGameInPrefix("SHARED".into(), "hsr".into()),
                                SettingsRow::DeleteGameInPrefix("SHARED".into(), "hsr".into()),
                                SettingsRow::OpenLegacyPrefix("legacy-wuwa".into()),
                                SettingsRow::DeleteLegacyPrefix("legacy-wuwa".into()),
                            ]
                        );
                        assert!(!rows.contains(&SettingsRow::DeleteLegacyPrefix("SHARED".into())));
                    })
                    .expect("panel update succeeds");
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn horizontal_controls_step_workers_and_speed_limit_and_persist() {
        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let (win, session) = cx.update(|cx| {
                    open_test_panel(cx, backend_c, Vec::new(), Vec::new())
                });
                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        // Move to Downloads and enter Content
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert_eq!(panel.active_category(), SettingsCategory::Downloads);
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);

                        let initial_workers = session.read(cx).global_settings.download_workers;
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        let stepped_workers = session.read(cx).global_settings.download_workers;
                        assert_eq!(
                            stepped_workers,
                            step_download_workers(initial_workers, 1)
                        );

                        // Move down to SpeedLimit and step right (0 -> 5120)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert_eq!(
                            session.read(cx).global_settings.max_download_speed_kbps,
                            5_120
                        );
                    })
                    .expect("panel update succeeds");
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                let patches = backend.recorded_patches();
                assert!(
                    patches.iter().any(|p| p.download_workers.is_some()),
                    "expected download_workers patch to be persisted"
                );
                assert!(
                    patches
                        .iter()
                        .any(|p| p.max_download_speed_kbps == Some(5_120)),
                    "expected speed limit patch 5120 KB/s to be persisted"
                );
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn all_settings_svg_icons_exist_and_have_no_text_tags() {
        let mut required_icons = vec![
            "icons/minus.svg",
            "icons/plus.svg",
            "icons/chevron-left.svg",
            "icons/chevron-right.svg",
            "icons/refresh.svg",
            "icons/trash.svg",
            "icons/folder.svg",
            "icons/download.svg",
            "icons/sliders.svg",
            "icons/cpu.svg",
            "icons/layers.svg",
        ];
        for cat in SettingsCategory::ALL {
            required_icons.push(cat.icon_path());
        }

        for path in required_icons {
            let asset = DolphinAssets::get(path)
                .unwrap_or_else(|| panic!("missing embedded SVG asset: {path}"));
            let content = std::str::from_utf8(&asset.data)
                .unwrap_or_else(|_| panic!("invalid UTF-8 in SVG asset: {path}"));
            assert!(
                content.contains("<svg"),
                "asset {path} must contain <svg element"
            );
            assert!(
                !content.contains("<text") && !content.contains("<tspan"),
                "asset {path} must be pure vector without <text> or <tspan> tags"
            );
        }
    }

    #[test]
    fn on_drawer_opened_clears_inline_confirmation_and_resets_to_rail() {
        let backend = Arc::new(MockSettingsBackend::new());
        let shared = PrefixEntryInfo {
            name: "SHARED".into(),
            path: "/prefixes/SHARED".into(),
            size_bytes: 1_024_000,
            is_shared: true,
            used_by_install_ids: vec!["genshin".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, _) = open_test_panel(cx, backend, vec![shared], Vec::new());
                    win.update(cx, |panel, window, cx| {
                        for _ in 0..5 {
                            panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx,
                            );
                        }
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert!(panel.has_inline_confirmation());
                        assert_eq!(panel.inline_prompt_choice, 1);

                        // Simulate closing via mouse/backdrop and reopening the drawer
                        panel.on_drawer_opened(cx);
                        assert!(!panel.has_inline_confirmation());
                        assert_eq!(panel.inline_prompt_choice, 0);
                        assert!(!panel.is_capturing_back());
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                    })
                    .expect("panel update succeeds");
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn startup_video_row_in_general_category_toggles_and_persists() {
        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let (win, session) = cx.update(|cx| {
                    open_test_panel(cx, backend_c, Vec::new(), Vec::new())
                });
                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        assert_eq!(panel.active_category(), SettingsCategory::General);
                        let rows = panel.focus_rows(cx);
                        assert_eq!(
                            rows,
                            vec![
                                SettingsRow::GamepadModeUi,
                                SettingsRow::UiSoundEffects,
                                SettingsRow::StartupVideo,
                                SettingsRow::NavigationGuide,
                                SettingsRow::BrandLogo,
                                SettingsRow::AfterLaunch,
                                SettingsRow::SteamGridDbApiKey,
                                SettingsRow::SteamGridDbApiHelpLink,
                            ]
                        );
                        assert!(panel.startup_video_toggle.read(cx).checked);

                        // Enter Content -> GamepadModeUi -> Down -> UiSoundEffects -> Down -> StartupVideo
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::StartupVideo)
                        );

                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Confirm,
                            window,
                            cx
                        ));
                        assert!(!panel.startup_video_toggle.read(cx).checked);
                        assert!(!session.read(cx).global_settings.startup_video_enabled);
                    })
                    .expect("panel update succeeds");
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                let patches = backend.recorded_patches();
                assert!(
                    patches
                        .iter()
                        .any(|p| p.startup_video_enabled == Some(false)),
                    "expected startup_video_enabled: Some(false) patch, got {patches:?}"
                );

                // Sync back from SessionEntity
                cx.update(|cx| {
                    session.update(cx, |sess, cx| {
                        sess.global_settings.startup_video_enabled = true;
                        cx.notify();
                    });
                });
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(10))
                    .await;
                cx.update(|cx| {
                    win.update(cx, |panel, _window, cx| {
                        assert!(panel.startup_video_toggle.read(cx).checked);
                    })
                    .expect("panel read succeeds");
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn gamepad_settings_launcher_updates_rows_and_action_labels() {
        let backend = Arc::new(MockSettingsBackend::new());
        *backend.install_app_update_result.lock().unwrap() = Ok(AppUpdateStatus {
            managed_install: true,
            operation: AppUpdateOperationState::ReadyToRestart,
            ..Default::default()
        });
        let backend_c = Arc::clone(&backend);
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let (win, session) =
                    cx.update(|cx| open_test_panel(cx, backend_c, Vec::new(), Vec::new()));
                cx.update(|cx| {
                    session.update(cx, |sess, cx| {
                        sess.app_update = AppUpdateStatus {
                            current_version: "1.0.0".into(),
                            current_commit: "abc1234".into(),
                            current_channel: "stable".into(),
                            channel: UpdateChannel::Stable,
                            latest_version: Some("1.1.0".into()),
                            update_available: true,
                            is_channel_switch: false,
                            managed_install: true,
                            operation: AppUpdateOperationState::Idle,
                            ..Default::default()
                        };
                        cx.notify();
                    });
                });

                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        // Navigate rail down to Updates (7 steps from General)
                        for _ in 0..7 {
                            panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx,
                            );
                        }
                        assert_eq!(panel.active_category(), SettingsCategory::Updates);

                        let rows = panel.focus_rows(cx);
                        assert_eq!(
                            rows,
                            vec![
                                SettingsRow::UpdateChannel,
                                SettingsRow::AutoCheckUpdates,
                                SettingsRow::CheckForUpdates,
                                SettingsRow::InstallOrRestart,
                                SettingsRow::RepairLauncher,
                            ]
                        );

                        // Verify action labels across states
                        assert_eq!(
                            SettingsPanel::app_update_install_label(
                                &session.read(cx).app_update
                            ),
                            "Update & Restart"
                        );
                        assert_eq!(
                            SettingsPanel::app_update_install_label(&AppUpdateStatus {
                                channel: UpdateChannel::Beta,
                                update_available: true,
                                is_channel_switch: true,
                                managed_install: true,
                                ..Default::default()
                            }),
                            "Switch to Beta & Restart"
                        );
                        assert_eq!(
                            SettingsPanel::app_update_install_label(&AppUpdateStatus {
                                channel: UpdateChannel::Stable,
                                update_available: true,
                                is_channel_switch: true,
                                managed_install: true,
                                ..Default::default()
                            }),
                            "Switch to Stable & Restart"
                        );
                        assert_eq!(
                            SettingsPanel::app_update_install_label(&AppUpdateStatus {
                                managed_install: true,
                                operation: AppUpdateOperationState::ReadyToRestart,
                                ..Default::default()
                            }),
                            "Restart Now"
                        );
                        assert!(!SettingsPanel::app_update_install_enabled(
                            &AppUpdateStatus {
                                managed_install: false,
                                update_available: true,
                                ..Default::default()
                            }
                        ));

                        // Enter Content -> UpdateChannel -> Right does NOT switch to disabled Stable (Coming Soon)
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::UpdateChannel)
                        );
                        let _ = panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        );
                        assert_eq!(
                            session.read(cx).global_settings.update_channel,
                            UpdateChannel::Beta
                        );

                        // Down -> AutoCheckUpdates -> Confirm toggles OFF
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::AutoCheckUpdates)
                        );
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(!session.read(cx).global_settings.auto_check_updates);

                        // Down -> CheckForUpdates -> Confirm triggers check_app_update
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::CheckForUpdates)
                        );
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));

                        // Down -> InstallOrRestart -> Confirm triggers install + restart
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx
                        ));
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::InstallOrRestart)
                        );
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                    })
                    .expect("panel update succeeds");
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                let patches = backend.recorded_patches();
                assert!(
                    !patches
                        .iter()
                        .any(|p| p.update_channel == Some(UpdateChannel::Stable)),
                    "Stable channel is Coming Soon and must not be patched, got {patches:?}"
                );
                assert!(
                    patches.iter().any(|p| p.auto_check_updates == Some(false)),
                    "expected auto_check_updates: Some(false), got {patches:?}"
                );
                assert_eq!(backend.check_app_update_count(), 1);
                assert_eq!(backend.install_app_update_count(), 1);
                assert_eq!(backend.request_restart_count(), 1);

                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn steamgriddb_api_key_two_stage_edit_save_and_clear_work() {
        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);

        gpui_platform::headless().run(move |cx| {
            cx.spawn(async move |cx| {
                let (win, session) = cx.update(|cx| {
                    open_test_panel(cx, backend_c, Vec::new(), Vec::new())
                });
                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        assert_eq!(panel.active_category(), SettingsCategory::General);
                        assert!(!panel.is_editing_text());
                        assert_eq!(panel.text_input_focus_handles(cx).len(), 1);

                        // Navigate to SteamGridDbApiKey (index 6 in General)
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        for _ in 0..6 {
                            assert!(panel.handle_gamepad_command(
                                GamepadCommand::Navigate(Direction::Down),
                                window,
                                cx
                            ));
                        }
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::SteamGridDbApiKey)
                        );

                        // Confirm enters two-stage text edit mode
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.is_editing_text());
                        assert!(panel.is_capturing_back());

                        // Back exits text edit mode without leaving Content zone
                        assert!(panel.handle_gamepad_command(GamepadCommand::Back, window, cx));
                        assert!(!panel.is_editing_text());
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);

                        // Set text with whitespace, save trims and persists
                        panel.steamgriddb_api_key_input.update(cx, |ti, cx| {
                            ti.set_text("  sgdb-secret-key  ", cx);
                        });
                        panel.save_steamgriddb_api_key(false, cx);
                        assert_eq!(
                            session.read(cx).global_settings.steamgriddb_api_key,
                            "sgdb-secret-key"
                        );

                        // Clear resets input and persists empty string
                        panel.save_steamgriddb_api_key(true, cx);
                        assert_eq!(panel.steamgriddb_api_key_input.read(cx).text(), "");
                        assert_eq!(session.read(cx).global_settings.steamgriddb_api_key, "");
                    })
                    .expect("panel update succeeds");
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                let patches = backend.recorded_patches();
                assert!(
                    patches
                        .iter()
                        .any(|p| p.steamgriddb_api_key.as_deref() == Some("sgdb-secret-key")),
                    "expected saved steamgriddb_api_key patch, got {patches:?}"
                );
                assert!(
                    patches
                        .iter()
                        .any(|p| p.steamgriddb_api_key.as_deref() == Some("")),
                    "expected cleared steamgriddb_api_key patch, got {patches:?}"
                );

                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn steamgriddb_text_edit_resets_on_category_switch_and_save_clear_exit() {
        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);

        gpui_platform::headless().run(move |cx| {
            cx.spawn(async move |cx| {
                let (win, _session) = cx.update(|cx| {
                    open_test_panel(cx, backend_c, Vec::new(), Vec::new())
                });
                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        // Enter SteamGridDbApiKey two-stage edit mode
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::SteamGridDbApiKey);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.is_editing_text());

                        // Switching category via select_category resets text_edit immediately
                        panel.select_category(SettingsCategory::Downloads, cx);
                        assert_eq!(panel.active_category(), SettingsCategory::Downloads);
                        assert!(!panel.is_editing_text());

                        // Return to General, re-enter text edit, then step_category resets it too
                        panel.select_category(SettingsCategory::General, cx);
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::SteamGridDbApiKey);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.is_editing_text());

                        panel.step_category(1, cx);
                        assert_eq!(panel.active_category(), SettingsCategory::Downloads);
                        assert!(!panel.is_editing_text());

                        // Return to General, enter text edit, save + exit_text_edit exits cleanly
                        panel.select_category(SettingsCategory::General, cx);
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::SteamGridDbApiKey);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.is_editing_text());

                        panel.steamgriddb_api_key_input.update(cx, |ti, cx| {
                            ti.set_text("key-123", cx);
                        });
                        panel.save_steamgriddb_api_key(false, cx);
                        assert!(panel.exit_text_edit(window, cx));
                        assert!(!panel.is_editing_text());

                        // Re-enter text edit, clear + exit_text_edit exits cleanly
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.is_editing_text());
                        panel.save_steamgriddb_api_key(true, cx);
                        assert!(panel.exit_text_edit(window, cx));
                        assert!(!panel.is_editing_text());
                    })
                    .expect("panel update succeeds");
                });

                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn steamgriddb_help_link_hides_when_key_saved_and_focus_helper_targets_key_row() {
        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);

        gpui_platform::headless().run(move |cx| {
            cx.spawn(async move |cx| {
                let (win, _session) =
                    cx.update(|cx| open_test_panel(cx, backend_c, Vec::new(), Vec::new()));
                cx.update(|cx| {
                    win.update(cx, |panel, _window, cx| {
                        // (a) When API key is empty, focus_rows() includes SteamGridDbApiHelpLink
                        assert_eq!(panel.active_category(), SettingsCategory::General);
                        assert!(
                            panel
                                .focus_rows(cx)
                                .contains(&SettingsRow::SteamGridDbApiHelpLink),
                            "help link row must be focusable when API key is empty"
                        );

                        // Focus the help link row, then save a non-empty API key
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::SteamGridDbApiHelpLink);
                        panel.steamgriddb_api_key_input.update(cx, |ti, cx| {
                            ti.set_text("sgdb-valid-key", cx);
                        });
                        panel.save_steamgriddb_api_key(false, cx);

                        // (b) Help link disappears and focused_row stays valid (not stuck on help link)
                        let rows_after_save = panel.focus_rows(cx);
                        assert!(
                            !rows_after_save.contains(&SettingsRow::SteamGridDbApiHelpLink),
                            "help link row must hide immediately when API key is saved"
                        );
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::SteamGridDbApiKey),
                            "focused_row must fall back safely to SteamGridDbApiKey"
                        );

                        // (c) Clearing the key restores SteamGridDbApiHelpLink
                        panel.save_steamgriddb_api_key(true, cx);
                        assert!(
                            panel
                                .focus_rows(cx)
                                .contains(&SettingsRow::SteamGridDbApiHelpLink),
                            "help link row must reappear when API key is cleared"
                        );

                        // (d) focus_steamgriddb_api_key() jumps from another category/rail directly to key row
                        panel.select_category(SettingsCategory::Downloads, cx);
                        assert_eq!(panel.active_category(), SettingsCategory::Downloads);
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);

                        panel.focus_steamgriddb_api_key(cx);
                        assert_eq!(panel.active_category(), SettingsCategory::General);
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);
                        assert_eq!(
                            panel.focused_row.as_ref(),
                            Some(&SettingsRow::SteamGridDbApiKey)
                        );
                        assert!(panel.pending_scroll_to_focus);
                    })
                    .expect("panel update succeeds");
                });

                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn parse_changelog_lines_formats_headings_bullets_and_strips_markdown_noise() {
        let body = "### Added\n- **Aniimo (Global)** support with `7z` extraction\n---\n* Fixed `G:` drive mapping\nPlain note line\n";
        let lines = parse_changelog_lines(body);
        assert_eq!(
            lines,
            vec![
                ChangelogLine::Heading("Added".to_string()),
                ChangelogLine::Bullet("Aniimo (Global) support with 7z extraction".to_string()),
                ChangelogLine::Bullet("Fixed G: drive mapping".to_string()),
                ChangelogLine::Text("Plain note line".to_string()),
            ]
        );
        assert_eq!(format_release_date("2026-12-14T08:53:39Z"), "2026-12-14");
    }

    #[test]
    fn xxmi_category_rows_gate_enable_and_update_until_downloaded_and_outdated() {
        assert_eq!(SettingsCategory::ALL.len(), 9);
        assert!(SettingsCategory::ALL.contains(&SettingsCategory::DolphinHud));
        assert!(SettingsCategory::ALL.contains(&SettingsCategory::Xxmi));

        let backend = Arc::new(MockSettingsBackend::new());
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, backend, Vec::new(), Vec::new());

                    // 1. No packages installed: master toggle OFF, Update disabled, per-game Enable absent (Download shown).
                    session.update(cx, |s, _| {
                        s.xxmi = dolphin_domain::XxmiOverview {
                            enabled: false,
                            nrmm: dolphin_domain::NrmmState::default(),
                            checking_updates: false,
                            last_checked_at: None,
                            packages: dolphin_domain::XxmiPackageId::ALL
                                .into_iter()
                                .map(|id| dolphin_domain::XxmiPackageState {
                                    id,
                                    game_id: id.game_id().map(str::to_string),
                                    display_name: id.display_name().to_string(),
                                    short_code: id.short_code().to_string(),
                                    repo: id.repo().to_string(),
                                    installed: false,
                                    installed_version: None,
                                    latest_version: None,
                                    update_available: false,
                                    enabled: false,
                                    busy: false,
                                    error: None,
                                    has_existing_user_data: false,
                                })
                                .collect(),
                        };
                    });

                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Xxmi, cx);
                        assert_eq!(panel.active_category(), SettingsCategory::Xxmi);
                        let rows = panel.focus_rows(cx);
                        assert!(rows.contains(&SettingsRow::XxmiMasterToggle));
                        assert!(rows.contains(&SettingsRow::XxmiCheckUpdates));
                        assert!(
                            !rows.contains(&SettingsRow::XxmiUpdatePackage(
                                dolphin_domain::XxmiPackageId::Libs
                            )),
                            "Update Libs must be disabled when update_available == false"
                        );
                        assert!(rows.contains(&SettingsRow::XxmiDownloadPackage(
                            dolphin_domain::XxmiPackageId::Wwmi
                        )));
                        assert!(
                            !rows.contains(&SettingsRow::XxmiGameToggle(
                                dolphin_domain::XxmiPackageId::Wwmi
                            )),
                            "Per-game Enable must not be focusable before download"
                        );

                        // Navigate right into Content and step down through rows
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        ));
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Content);
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Down),
                            window,
                            cx,
                        ));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Left),
                            window,
                            cx,
                        ));
                        assert_eq!(panel.active_zone(), SettingsFocusZone::Rail);
                    })
                    .expect("panel update 1");

                    // 2. Installed with update_available == false vs true
                    session.update(cx, |s, _| {
                        for pkg in &mut s.xxmi.packages {
                            if pkg.id == dolphin_domain::XxmiPackageId::Libs {
                                pkg.installed = true;
                                pkg.installed_version = Some("1.4.6".into());
                            }
                            if pkg.id == dolphin_domain::XxmiPackageId::Wwmi {
                                pkg.installed = true;
                                pkg.installed_version = Some("1.2.2".into());
                                pkg.update_available = false;
                            }
                        }
                    });
                    win.update(cx, |panel, _window, cx| {
                        let rows = panel.focus_rows(cx);
                        assert!(rows.contains(&SettingsRow::XxmiGameToggle(
                            dolphin_domain::XxmiPackageId::Wwmi
                        )));
                        assert!(rows.contains(&SettingsRow::XxmiOpenModsDir(
                            dolphin_domain::XxmiPackageId::Wwmi
                        )));
                        assert!(
                            !rows.contains(&SettingsRow::XxmiUpdatePackage(
                                dolphin_domain::XxmiPackageId::Wwmi
                            )),
                            "Update must stay disabled when update_available == false"
                        );
                    })
                    .expect("panel update 2");

                    session.update(cx, |s, _| {
                        if let Some(wwmi) = s
                            .xxmi
                            .packages
                            .iter_mut()
                            .find(|p| p.id == dolphin_domain::XxmiPackageId::Wwmi)
                        {
                            wwmi.latest_version = Some("1.3.0".into());
                            wwmi.update_available = true;
                        }
                    });
                    win.update(cx, |panel, _window, cx| {
                        let rows = panel.focus_rows(cx);
                        assert!(
                            rows.contains(&SettingsRow::XxmiUpdatePackage(
                                dolphin_domain::XxmiPackageId::Wwmi
                            )),
                            "Update must become enabled/focusable when update_available == true"
                        );
                    })
                    .expect("panel update 3");

                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn hud_category_exposes_delete_row_when_installed_or_corrupted_and_confirms_delete() {
        let mock = Arc::new(MockSettingsBackend::new());
        let mock_check = mock.clone();
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, mock, Vec::new(), Vec::new());

                    // NotInstalled -> no HudDelete
                    win.update(cx, |panel, _window, cx| {
                        panel.select_category(SettingsCategory::DolphinHud, cx);
                        assert!(!panel.focus_rows(cx).contains(&SettingsRow::HudDelete));
                    })
                    .unwrap();

                    // Corrupted -> HudDelete visible
                    session.update(cx, |s, _| {
                        s.dolphin_hud.installed = false;
                        s.dolphin_hud.health = DolphinHudHealth::Corrupted;
                    });
                    win.update(cx, |panel, _window, cx| {
                        assert!(panel.focus_rows(cx).contains(&SettingsRow::HudDelete));
                    })
                    .unwrap();

                    // Running -> HudDelete hidden
                    session.update(cx, |s, _| {
                        s.running_state = RunningState::Running;
                    });
                    win.update(cx, |panel, _window, cx| {
                        assert!(!panel.focus_rows(cx).contains(&SettingsRow::HudDelete));
                    })
                    .unwrap();

                    // Healthy + Idle -> activate HudDelete -> Right -> Confirm -> backend called
                    session.update(cx, |s, _| {
                        s.running_state = RunningState::Idle;
                        s.dolphin_hud.installed = true;
                        s.dolphin_hud.health = DolphinHudHealth::Healthy;
                    });
                    win.update(cx, |panel, window, cx| {
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::HudDelete);
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert!(panel.state.confirm_delete_hud());
                        assert_eq!(panel.inline_prompt_choice, 0);
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        assert_eq!(panel.inline_prompt_choice, 1);
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert!(!panel.state.confirm_delete_hud());
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                let _ = cx.update(|cx| {
                    assert_eq!(mock_check.delete_dolphin_hud_count(), 1);
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn xxmi_category_two_step_delete_flow_and_preserved_only_mode() {
        let mock = Arc::new(MockSettingsBackend::new());
        let mock_check = mock.clone();
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, mock, Vec::new(), Vec::new());

                    // 1. Runtime installed -> 3 choices in ChooseMode
                    session.update(cx, |s, _| {
                        s.xxmi = dolphin_domain::XxmiOverview {
                            enabled: true,
                            nrmm: dolphin_domain::NrmmState::default(),
                            checking_updates: false,
                            last_checked_at: None,
                            packages: dolphin_domain::XxmiPackageId::ALL
                                .into_iter()
                                .map(|id| dolphin_domain::XxmiPackageState {
                                    id,
                                    game_id: id.game_id().map(str::to_string),
                                    display_name: id.display_name().to_string(),
                                    short_code: id.short_code().to_string(),
                                    repo: id.repo().to_string(),
                                    installed: id == dolphin_domain::XxmiPackageId::Libs
                                        || id == dolphin_domain::XxmiPackageId::Gimi,
                                    installed_version: Some("1.0.0".into()),
                                    latest_version: None,
                                    update_available: false,
                                    enabled: false,
                                    busy: false,
                                    error: None,
                                    has_existing_user_data: id
                                        == dolphin_domain::XxmiPackageId::Gimi,
                                })
                                .collect(),
                        };
                    });

                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Xxmi, cx);
                        assert!(panel.focus_rows(cx).contains(&SettingsRow::XxmiDelete));
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::XxmiDelete);

                        // Open Step 1 (ChooseMode)
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(
                            panel.state.xxmi_delete_prompt(),
                            Some(dolphin_launcher_settings::XxmiDeletePrompt::ChooseMode)
                        );
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Right -> choice 1 (Delete XXMI Only) -> Confirm -> Step 2 Confirm(RuntimeOnly)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(
                            panel.state.xxmi_delete_prompt(),
                            Some(dolphin_launcher_settings::XxmiDeletePrompt::Confirm(
                                dolphin_domain::XxmiDeleteMode::RuntimeOnly
                            ))
                        );

                        // Back -> returns to Step 1 (ChooseMode)
                        panel.handle_gamepad_command(GamepadCommand::Back, window, cx);
                        assert_eq!(
                            panel.state.xxmi_delete_prompt(),
                            Some(dolphin_launcher_settings::XxmiDeletePrompt::ChooseMode)
                        );

                        // Right x2 -> choice 2 (Clean Remove) -> Confirm -> Step 2 Confirm(CleanRemove)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(
                            panel.state.xxmi_delete_prompt(),
                            Some(dolphin_launcher_settings::XxmiDeletePrompt::Confirm(
                                dolphin_domain::XxmiDeleteMode::CleanRemove
                            ))
                        );

                        // Right -> Confirm -> triggers delete_xxmi(CleanRemove)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(panel.state.xxmi_delete_prompt(), None);
                    })
                    .unwrap();

                    // 2. Preserved-only mode (no runtime installed, GIMI has existing user data)
                    session.update(cx, |s, _| {
                        for pkg in &mut s.xxmi.packages {
                            pkg.installed = false;
                            pkg.has_existing_user_data =
                                pkg.id == dolphin_domain::XxmiPackageId::Gimi;
                        }
                        s.xxmi.nrmm.installed = false;
                    });
                    win.update(cx, |panel, window, cx| {
                        assert!(panel.focus_rows(cx).contains(&SettingsRow::XxmiDelete));
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::XxmiDelete);
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        // Only 2 choices (Cancel=0, Clean Remove=1)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(
                            panel.state.xxmi_delete_prompt(),
                            Some(dolphin_launcher_settings::XxmiDeletePrompt::Confirm(
                                dolphin_domain::XxmiDeleteMode::CleanRemove
                            ))
                        );
                        // Step category clears active prompt
                        panel.step_category(-1, cx);
                        assert!(!panel.has_inline_confirmation());
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                let _ = cx.update(|cx| {
                    assert_eq!(
                        mock_check.recorded_delete_xxmi(),
                        vec![dolphin_domain::XxmiDeleteMode::CleanRemove]
                    );
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn xxmi_download_with_existing_user_data_prompts_keep_or_clean() {
        let mock = Arc::new(MockSettingsBackend::new());
        let mock_check = mock.clone();
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, mock, Vec::new(), Vec::new());
                    session.update(cx, |s, _| {
                        s.xxmi = dolphin_domain::XxmiOverview {
                            enabled: false,
                            nrmm: dolphin_domain::NrmmState::default(),
                            checking_updates: false,
                            last_checked_at: None,
                            packages: dolphin_domain::XxmiPackageId::ALL
                                .into_iter()
                                .map(|id| dolphin_domain::XxmiPackageState {
                                    id,
                                    game_id: id.game_id().map(str::to_string),
                                    display_name: id.display_name().to_string(),
                                    short_code: id.short_code().to_string(),
                                    repo: id.repo().to_string(),
                                    installed: false,
                                    installed_version: None,
                                    latest_version: None,
                                    update_available: false,
                                    enabled: false,
                                    busy: false,
                                    error: None,
                                    has_existing_user_data: id
                                        == dolphin_domain::XxmiPackageId::Gimi,
                                })
                                .collect(),
                        };
                    });

                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Xxmi, cx);
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::XxmiDownloadPackage(
                            dolphin_domain::XxmiPackageId::Gimi,
                        ));

                        // Activate Download -> opens reinstall prompt, does NOT download yet
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(
                            panel.state.xxmi_reinstall_prompt(),
                            Some(dolphin_domain::XxmiPackageId::Gimi)
                        );
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Choice 1 -> Use Existing Data (clean = false)
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        assert_eq!(panel.state.xxmi_reinstall_prompt(), None);

                        // Re-open -> Choice 2 -> Clean Install (clean = true)
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx,
                        );
                        panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx);
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                let _ = cx.update(|cx| {
                    assert_eq!(
                        mock_check.recorded_xxmi_downloads(),
                        vec![
                            (dolphin_domain::XxmiPackageId::Gimi, false),
                            (dolphin_domain::XxmiPackageId::Gimi, true),
                        ]
                    );
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn size_badge_renders_only_when_download_size_known() {
        let t = DesignTokens::default();
        assert!(render_download_size_badge(None, &t).is_none());
        assert!(render_download_size_badge(Some(0), &t).is_none());
        assert!(render_download_size_badge(Some(1_150_000), &t).is_some());

        assert_eq!(download_size_badge_label(None), None);
        assert_eq!(download_size_badge_label(Some(0)), None);
        assert_eq!(
            download_size_badge_label(Some(1_150_000)).as_deref(),
            Some("1.1 MB")
        );
        assert_eq!(
            download_size_badge_label(Some(412 * 1024 * 1024)).as_deref(),
            Some("412.0 MB")
        );

        let backend = Arc::new(MockSettingsBackend::new());
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, backend, Vec::new(), Vec::new());
                    session.update(cx, |s, _| {
                        s.native_proton.latest_download_size_bytes = Some(412 * 1024 * 1024);
                        s.dolphin_hud.latest_download_size_bytes = Some(1_150_000);
                        s.app_update.latest_download_size_bytes = Some(0);
                    });
                    win.update(cx, |panel, _window, cx| {
                        let t = *cx.tokens();
                        let _proton_items = panel.render_proton_category(&t, cx);
                        let _hud_items = panel.render_dolphin_hud_category(&t, cx);
                        let _update_items = panel.render_updates_category(&t, cx);
                    })
                    .unwrap();
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn updates_tab_exposes_repair_launcher_row_when_managed_and_triggers_backend() {
        assert!(!SettingsPanel::app_update_show_repair(&AppUpdateStatus {
            managed_install: false,
            operation: AppUpdateOperationState::Idle,
            ..Default::default()
        }));
        assert!(SettingsPanel::app_update_show_repair(&AppUpdateStatus {
            managed_install: true,
            update_available: false,
            operation: AppUpdateOperationState::Idle,
            ..Default::default()
        }));
        assert!(SettingsPanel::app_update_show_repair(&AppUpdateStatus {
            managed_install: true,
            operation: AppUpdateOperationState::Failed("checksum mismatch".into()),
            ..Default::default()
        }));
        assert!(!SettingsPanel::app_update_show_repair(&AppUpdateStatus {
            managed_install: true,
            operation: AppUpdateOperationState::ReadyToRestart,
            ..Default::default()
        }));
        assert!(!SettingsPanel::app_update_show_repair(&AppUpdateStatus {
            managed_install: true,
            operation: AppUpdateOperationState::Downloading {
                bytes_downloaded: 10,
                total_bytes: 100,
                speed_bps: 10,
            },
            ..Default::default()
        }));

        let backend = Arc::new(MockSettingsBackend::new());
        *backend.repair_app_update_result.lock().unwrap() = Ok(AppUpdateStatus {
            managed_install: true,
            update_available: false,
            operation: AppUpdateOperationState::ReadyToRestart,
            ..Default::default()
        });
        let backend_c = Arc::clone(&backend);

        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let (win, session) =
                    cx.update(|cx| open_test_panel(cx, backend_c, Vec::new(), Vec::new()));
                cx.update(|cx| {
                    session.update(cx, |sess, _| {
                        sess.app_update = AppUpdateStatus {
                            managed_install: true,
                            update_available: false,
                            operation: AppUpdateOperationState::Idle,
                            ..Default::default()
                        };
                    });
                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Updates, cx);
                        assert!(panel.focus_rows(cx).contains(&SettingsRow::RepairLauncher));

                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::RepairLauncher);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                cx.update(|cx| {
                    assert_eq!(backend.repair_app_update_count(), 1);
                    assert_eq!(
                        session.read(cx).app_update.operation,
                        AppUpdateOperationState::ReadyToRestart
                    );
                    win.update(cx, |panel, _window, cx| {
                        assert!(!panel.focus_rows(cx).contains(&SettingsRow::RepairLauncher));
                    })
                    .unwrap();
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn prefixes_tab_exposes_open_folder_rows_and_opens_resolved_dirs() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "dolphin-settings-prefix-open-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let shared_dir = tmp_dir.join("SHARED");
        let genshin_data = shared_dir
            .join("pfx/drive_c/users/steamuser/AppData/LocalLow/miHoYo/Genshin Impact");
        let legacy_dir = tmp_dir.join("legacy-wuwa");
        std::fs::create_dir_all(&genshin_data).unwrap();
        std::fs::create_dir_all(&legacy_dir).unwrap();

        let shared_path = shared_dir.to_string_lossy().to_string();
        let genshin_path = genshin_data.to_string_lossy().to_string();
        let legacy_path = legacy_dir.to_string_lossy().to_string();

        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);
        let shared = PrefixEntryInfo {
            name: "SHARED".into(),
            path: shared_path.clone(),
            size_bytes: 2_048_000,
            is_shared: true,
            used_by_install_ids: vec!["genshin".into(), "hsr".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };
        let legacy = PrefixEntryInfo {
            name: "legacy-wuwa".into(),
            path: legacy_path.clone(),
            size_bytes: 512_000,
            is_shared: false,
            used_by_install_ids: vec!["wuwa".into()],
            per_game_sizes: std::collections::HashMap::new(),
        };

        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                let (win, _) = cx.update(|cx| {
                    open_test_panel(
                        cx,
                        backend_c,
                        vec![shared, legacy],
                        vec![InstallCard {
                            id: "genshin".into(),
                            game_id: "genshin".into(),
                            display_name: "Genshin Impact".into(),
                            icon_path: None,
                            background_image_path: None,
                            installed_version: "1.0.0".into(),
                            latest_version: "1.0.0".into(),
                            sort_order: 0,
                            is_local_game: false,
                            has_custom_background: false,
                            last_played_at: None,
                        }],
                    )
                });
                cx.update(|cx| {
                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Prefixes, cx);
                        assert_eq!(
                            panel.focus_rows(cx),
                            vec![
                                SettingsRow::OpenSharedPrefix("SHARED".into()),
                                SettingsRow::OpenGameInPrefix("SHARED".into(), "genshin".into()),
                                SettingsRow::DeleteGameInPrefix("SHARED".into(), "genshin".into()),
                                SettingsRow::OpenGameInPrefix("SHARED".into(), "hsr".into()),
                                SettingsRow::DeleteGameInPrefix("SHARED".into(), "hsr".into()),
                                SettingsRow::OpenLegacyPrefix("legacy-wuwa".into()),
                                SettingsRow::DeleteLegacyPrefix("legacy-wuwa".into()),
                            ]
                        );

                        panel.active_zone = SettingsFocusZone::Content;
                        for row in [
                            SettingsRow::OpenSharedPrefix("SHARED".into()),
                            SettingsRow::OpenGameInPrefix("SHARED".into(), "genshin".into()),
                            SettingsRow::OpenGameInPrefix("SHARED".into(), "hsr".into()),
                            SettingsRow::OpenLegacyPrefix("legacy-wuwa".into()),
                        ] {
                            panel.focused_row = Some(row);
                            assert!(panel.handle_gamepad_command(
                                GamepadCommand::Confirm,
                                window,
                                cx
                            ));
                        }
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;

                let opened = backend.recorded_open_external();
                assert_eq!(
                    opened,
                    vec![
                        ExternalTarget::OpenDir(shared_path.clone()),
                        ExternalTarget::OpenDir(genshin_path),
                        ExternalTarget::OpenDir(shared_path),
                        ExternalTarget::OpenDir(legacy_path),
                    ]
                );

                let _ = std::fs::remove_dir_all(&tmp_dir);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn xxmi_per_game_delete_two_step_prompt_invokes_delete_xxmi_package() {
        let mock = Arc::new(MockSettingsBackend::new());
        let mock_check = mock.clone();
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, session) = open_test_panel(cx, mock, Vec::new(), Vec::new());
                    session.update(cx, |s, _| {
                        s.xxmi = dolphin_domain::XxmiOverview {
                            enabled: true,
                            nrmm: dolphin_domain::NrmmState::default(),
                            checking_updates: false,
                            last_checked_at: None,
                            packages: dolphin_domain::XxmiPackageId::ALL
                                .into_iter()
                                .map(|id| dolphin_domain::XxmiPackageState {
                                    id,
                                    game_id: id.game_id().map(str::to_string),
                                    display_name: id.display_name().to_string(),
                                    short_code: id.short_code().to_string(),
                                    repo: id.repo().to_string(),
                                    installed: id == dolphin_domain::XxmiPackageId::Libs
                                        || id == dolphin_domain::XxmiPackageId::Gimi,
                                    installed_version: (id == dolphin_domain::XxmiPackageId::Libs
                                        || id == dolphin_domain::XxmiPackageId::Gimi)
                                        .then(|| "1.0.0".into()),
                                    latest_version: None,
                                    update_available: false,
                                    enabled: false,
                                    busy: false,
                                    error: None,
                                    has_existing_user_data: id
                                        == dolphin_domain::XxmiPackageId::Gimi
                                        || id == dolphin_domain::XxmiPackageId::Srmi,
                                })
                                .collect(),
                        };
                    });

                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::Xxmi, cx);
                        let rows = panel.focus_rows(cx);
                        assert!(rows.contains(&SettingsRow::XxmiDeletePackage(
                            dolphin_domain::XxmiPackageId::Gimi
                        )));
                        assert!(rows.contains(&SettingsRow::XxmiDeletePackage(
                            dolphin_domain::XxmiPackageId::Srmi
                        )));
                        assert!(!rows.contains(&SettingsRow::XxmiDeletePackage(
                            dolphin_domain::XxmiPackageId::Zzmi
                        )));

                        // 1. Installed package (GIMI) -> ChooseMode -> Confirm(RuntimeOnly) -> Back -> CleanRemove -> execute
                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::XxmiDeletePackage(
                            dolphin_domain::XxmiPackageId::Gimi,
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(
                            panel.state.xxmi_package_delete_prompt(),
                            Some((
                                dolphin_domain::XxmiPackageId::Gimi,
                                dolphin_launcher_settings::XxmiDeletePrompt::ChooseMode
                            ))
                        );
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Right -> Delete GIMI Only (choice 1) -> Confirm
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(
                            panel.state.xxmi_package_delete_prompt(),
                            Some((
                                dolphin_domain::XxmiPackageId::Gimi,
                                dolphin_launcher_settings::XxmiDeletePrompt::Confirm(
                                    dolphin_domain::XxmiDeleteMode::RuntimeOnly
                                )
                            ))
                        );
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Back -> returns to ChooseMode
                        assert!(panel.handle_gamepad_command(GamepadCommand::Back, window, cx));
                        assert_eq!(
                            panel.state.xxmi_package_delete_prompt(),
                            Some((
                                dolphin_domain::XxmiPackageId::Gimi,
                                dolphin_launcher_settings::XxmiDeletePrompt::ChooseMode
                            ))
                        );

                        // Right x2 -> Clean Remove GIMI -> Confirm -> Right -> Confirm
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(panel.state.xxmi_package_delete_prompt(), None);

                        // 2. Uninstalled package with old data (SRMI) -> direct Confirm(CleanRemove)
                        panel.focused_row = Some(SettingsRow::XxmiDeletePackage(
                            dolphin_domain::XxmiPackageId::Srmi,
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(
                            panel.state.xxmi_package_delete_prompt(),
                            Some((
                                dolphin_domain::XxmiPackageId::Srmi,
                                dolphin_launcher_settings::XxmiDeletePrompt::Confirm(
                                    dolphin_domain::XxmiDeleteMode::CleanRemove
                                )
                            ))
                        );
                        assert_eq!(panel.inline_prompt_choice, 0);

                        // Back closes prompt directly (not ChooseMode) because SRMI is not installed
                        assert!(panel.handle_gamepad_command(GamepadCommand::Back, window, cx));
                        assert_eq!(panel.state.xxmi_package_delete_prompt(), None);

                        // Re-open -> Right -> Confirm executes CleanRemove for SRMI
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert!(panel.handle_gamepad_command(
                            GamepadCommand::Navigate(Direction::Right),
                            window,
                            cx
                        ));
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                        assert_eq!(panel.state.xxmi_package_delete_prompt(), None);
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                cx.update(|cx| {
                    assert_eq!(
                        mock_check.recorded_delete_xxmi_packages(),
                        vec![
                            (
                                dolphin_domain::XxmiPackageId::Gimi,
                                dolphin_domain::XxmiDeleteMode::CleanRemove
                            ),
                            (
                                dolphin_domain::XxmiPackageId::Srmi,
                                dolphin_domain::XxmiDeleteMode::CleanRemove
                            ),
                        ]
                    );
                    cx.quit();
                });
            })
            .detach();
        });
    }

    #[test]
    fn about_tab_includes_dolphin_hud_link_and_system_info() {
        let report_with_hud = format_system_info_for_bug_report(
            "0.14.0",
            "abc1234",
            Some("10.0-1"),
            Some("0.9.2"),
        );
        assert!(report_with_hud.contains("Dolphin Launcher: v0.14.0 (abc1234)"));
        assert!(report_with_hud.contains("Dolphin Proton: 10.0-1"));
        assert!(report_with_hud.contains("Dolphin HUD: 0.9.2"));

        let report_without_hud =
            format_system_info_for_bug_report("0.14.0", "", None, None);
        assert!(report_without_hud.contains("Dolphin HUD: Not installed"));

        let backend = Arc::new(MockSettingsBackend::new());
        let backend_c = Arc::clone(&backend);
        gpui_platform::headless().run(move |cx: &mut App| {
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let (win, _) = open_test_panel(cx, backend_c, Vec::new(), Vec::new());
                    win.update(cx, |panel, window, cx| {
                        panel.select_category(SettingsCategory::About, cx);
                        let rows = panel.focus_rows(cx);
                        let proton_idx = rows
                            .iter()
                            .position(|r| *r == SettingsRow::AboutDolphinProton)
                            .expect("AboutDolphinProton present");
                        let hud_idx = rows
                            .iter()
                            .position(|r| *r == SettingsRow::AboutDolphinHud)
                            .expect("AboutDolphinHud present");
                        assert_eq!(hud_idx, proton_idx + 1);

                        panel.active_zone = SettingsFocusZone::Content;
                        panel.focused_row = Some(SettingsRow::AboutDolphinHud);
                        assert!(panel.handle_gamepad_command(GamepadCommand::Confirm, window, cx));
                    })
                    .unwrap();
                });

                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                cx.update(|cx| {
                    assert_eq!(
                        backend.recorded_open_external(),
                        vec![ExternalTarget::Url(ABOUT_HUD_REPO_URL.to_string())]
                    );
                    cx.quit();
                });
            })
            .detach();
        });
    }
}
