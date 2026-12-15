use gpui::{Context, ParentElement, Styled, Window, div};
use dolphin_app_state::format_bytes;
use dolphin_components::RadioItem;
use dolphin_components::tokens::DesignTokens;
use dolphin_game_settings_ctrl::resolve_active_wuwa_quality;

use crate::popups::game_settings::SettingsFocusTarget;
use crate::popups::{focusable_toggle, GameSettingsModal};

impl GameSettingsModal {
    pub(crate) fn render_launch_tab(
        &mut self,
        t: &DesignTokens,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let game_id = {
            let lib_read = self.library.read(cx);
            lib_read
                .details
                .get(&self.ctrl.install_id)
                .map(|d| d.game_id.clone())
                .or_else(|| {
                    lib_read
                        .installs
                        .iter()
                        .find(|c| c.id == self.ctrl.install_id)
                        .map(|c| c.game_id.clone())
                })
                .unwrap_or_default()
        };

        let mut container = div().flex().flex_col().gap(t.scale.space_md());

        if game_id.eq_ignore_ascii_case("wuwa") {
            let active_tier = resolve_active_wuwa_quality(
                self.ctrl.active_wuwa_quality,
                &self.ctrl.installed_optional_packages,
            );
            let mut radio_list = div().flex().flex_col().gap(t.scale.space_xs());
            for (idx, tier) in dolphin_domain::WuwaQualityTier::ALL.into_iter().enumerate() {
                let tier_str = tier.as_str();
                let is_installed = self
                    .ctrl
                    .installed_optional_packages
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(tier_str));
                let (badge_label, badge_color) = if is_installed {
                    ("Installed", t.colors.success)
                } else {
                    ("Not Installed", t.colors.danger)
                };
                let mut item = RadioItem::new(format!("wuwa_quality_{tier_str}"), tier.label())
                    .selected(active_tier == Some(tier))
                    .status_badge(badge_label, badge_color)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_installed {
                            this.select_installed_wuwa_quality(tier, cx);
                        } else {
                            this.request_wuwa_quality_download(tier, cx);
                        }
                    }));
                if let Some(pkg) = self
                    .ctrl
                    .available_optional_packages
                    .iter()
                    .find(|p| p.id.eq_ignore_ascii_case(tier_str))
                {
                    item = item.trailing_text(format_bytes(pkg.download_size_bytes));
                }
                radio_list = radio_list.child(self.gamepad_focus_ring(
                    SettingsFocusTarget::WuwaQuality(idx),
                    t,
                    cx,
                    item,
                ));
            }

            container = container.child(
                div()
                    .p(t.scale.space_md())
                    .bg(t.colors.bg_surface)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .rounded(t.radius.md)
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
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(t.typography.body())
                                    .text_color(t.colors.text_primary)
                                    .child("Graphics Quality"),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(t.colors.text_muted)
                                    .child("Choose active texture quality for Wuthering Waves."),
                            ),
                    )
                    .child(radio_list),
            );
        }

        if dolphin_domain::supports_graphics_api_switch(&game_id) {
            let xxmi_forces_dx11 = self.session.read(cx).xxmi.is_game_active(&game_id)
                && self.active_graphics_api != dolphin_domain::GraphicsApi::Dx11
                && dolphin_domain::XxmiPackageId::from_game_id(&game_id)
                    .is_some_and(|pkg| pkg.requires_dx11_enforcement());

            let mut api_card = div()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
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
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_size(t.typography.body())
                                .text_color(t.colors.text_primary)
                                .child("Graphics API"),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child("Choose DirectX 11 or DirectX 12 renderer backend for this game."),
                        ),
                )
                .child(self.gamepad_focus_ring(
                    SettingsFocusTarget::GraphicsApiDropdown,
                    t,
                    cx,
                    self.graphics_api_dropdown.clone(),
                ));

            if xxmi_forces_dx11 {
                api_card = api_card.child(
                    div()
                        .text_size(t.typography.xs())
                        .text_color(t.colors.warning)
                        .child(
                            "XXMI requires DirectX 11 — DX11 will be used automatically while XXMI is enabled.",
                        ),
                );
            }

            container = container.child(api_card);
        }

        container.child(
            div()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
                .flex()
                .flex_col()
                .gap(t.scale.space_md())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.scale.space_xxs())
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_size(t.typography.body())
                                .text_color(t.colors.text_primary)
                                .child("Custom Launch Options"),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child("Optional command-line flags and environment overrides applied when launching this game."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.scale.space_xxs())
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(t.colors.text_secondary)
                                .child("Custom Launch Arguments"),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child("Extra flags passed to the game executable (e.g. -dx11, -windowed, -noborder)."),
                        )
                        .child(self.gamepad_focus_ring(
                            SettingsFocusTarget::LaunchArgs,
                            t,
                            cx,
                            self.launch_args_input.clone(),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.scale.space_xxs())
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(t.colors.text_secondary)
                                .child("Environment Variables"),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child("Space-separated KEY=VALUE overrides for Proton, DXVK, or Mesa."),
                        )
                        .child(self.gamepad_focus_ring(
                            SettingsFocusTarget::EnvVars,
                            t,
                            cx,
                            self.env_vars_input.clone(),
                        )),
                ),
        )
    }

    pub(crate) fn render_compat_tab(
        &mut self,
        t: &DesignTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
                div()
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .p(t.scale.space_md())
                            .bg(t.colors.bg_surface)
                            .border_1()
                            .border_color(t.colors.border_subtle)
                            .rounded(t.radius.md)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(t.typography.body())
                                    .text_color(t.colors.text_primary)
                                    .child("Enable MangoHud Overlay"),
                            )
                            .child(self.gamepad_focus_ring(
                                SettingsFocusTarget::Mangohud,
                                t,
                                cx,
                                focusable_toggle(
                                    "gs_mangohud_toggle",
                                    &self.mangohud_toggle_focus,
                                    self.mangohud_toggle.clone(),
                                    window,
                                    cx,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .p(t.scale.space_md())
                            .bg(t.colors.bg_surface)
                            .border_1()
                            .border_color(t.colors.border_subtle)
                            .rounded(t.radius.md)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(t.typography.body())
                                    .text_color(t.colors.text_primary)
                                    .child("Enable GameMode (Feral)"),
                            )
                            .child(self.gamepad_focus_ring(
                                SettingsFocusTarget::Gamemode,
                                t,
                                cx,
                                focusable_toggle(
                                    "gs_gamemode_toggle",
                                    &self.gamemode_toggle_focus,
                                    self.gamemode_toggle.clone(),
                                    window,
                                    cx,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .p(t.scale.space_md())
                            .bg(t.colors.bg_surface)
                            .border_1()
                            .border_color(t.colors.border_subtle)
                            .rounded(t.radius.md)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(t.typography.body())
                                    .text_color(t.colors.text_primary)
                                    .child("Enable Gamescope Micro-Compositor"),
                            )
                            .child(self.gamepad_focus_ring(
                                SettingsFocusTarget::Gamescope,
                                t,
                                cx,
                                focusable_toggle(
                                    "gs_gamescope_toggle",
                                    &self.gamescope_toggle_focus,
                                    self.gamescope_toggle.clone(),
                                    window,
                                    cx,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(t.scale.space_xxs())
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_secondary)
                                    .child("Gamescope Arguments"),
                            )
                            .child(self.gamepad_focus_ring(
                                SettingsFocusTarget::GamescopeArgs,
                                t,
                                cx,
                                self.gamescope_args_input.clone(),
                            )),
                    )
    }
}
