use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Pixels, StatefulInteractiveElement,
    Styled, StyledImage, Window, div, img, svg,
};
use dolphin_app_state::format_bytes;
use dolphin_components::{Button, ButtonSize, ButtonTone, LocaleExt, RadioItem};
use dolphin_components::tokens::DesignTokens;
use dolphin_domain::DolphinHudHealth;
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
                    (cx.tr("common.installed"), t.colors.success)
                } else {
                    (cx.tr("common.not_installed"), t.colors.danger)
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
                                    .child(cx.tr("game_settings.launch_quality_title")),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.xs())
                                    .text_color(t.colors.text_muted)
                                    .child(cx.tr("game_settings.launch_quality_wuwa_desc")),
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
                                .child(cx.tr("game_settings.launch_graphics_api")),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(cx.tr("game_settings.launch_graphics_api_desc")),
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
                        .child(cx.tr("game_settings.launch_graphics_api_xxmi_note")),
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
                                .child(cx.tr("game_settings.launch_options_title")),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(cx.tr("game_settings.launch_options_desc")),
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
                                .child(cx.tr("game_settings.launch_args")),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(cx.tr("game_settings.launch_args_desc")),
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
                                .child(cx.tr("game_settings.launch_env_vars")),
                        )
                        .child(
                            div()
                                .text_size(t.typography.xs())
                                .text_color(t.colors.text_muted)
                                .child(cx.tr("game_settings.launch_env_vars_desc")),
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

    pub(crate) fn open_dolphin_hud_settings_from_compat(&mut self, cx: &mut Context<Self>) {
        self.edit_state.reset();
        let embedded = self.embedded_mode;
        self.navigation.update(cx, |nav, cx| {
            if !embedded {
                nav.close_popup();
            }
            nav.request_open_dolphin_hud_settings();
            cx.notify();
        });
    }

    pub(crate) fn render_compat_tab(
        &mut self,
        t: &DesignTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let hud = self.session.read(cx).dolphin_hud.clone();
        let is_healthy = hud.health == DolphinHudHealth::Healthy;
        let is_corrupted = hud.health == DolphinHudHealth::Corrupted;

        let title = if is_healthy {
            cx.tr("game_settings.compat_hud_enable")
        } else {
            "Dolphin HUD"
        };
        let subtitle_el: gpui::AnyElement = if is_healthy {
            let keycap = |label: &'static str| {
                div()
                    .px(t.scale.space_xs())
                    .py(t.scale.space_xxs())
                    .rounded(t.radius.sm)
                    .bg(t.colors.accent_soft)
                    .border_1()
                    .border_color(t.colors.accent_primary)
                    .text_size(t.typography.xs())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.accent_primary)
                    .child(label)
            };
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(t.scale.space_xxs())
                .text_size(t.typography.xs())
                .text_color(t.colors.text_muted)
                .child(cx.tr("game_settings.compat_hud_hint_prefix"))
                .child(keycap("Insert"))
                .child(cx.tr("game_settings.compat_hud_hint_middle"))
                .child(keycap("Alt + Insert"))
                .child(cx.tr("game_settings.compat_hud_hint_suffix"))
                .into_any_element()
        } else if is_corrupted {
            div()
                .text_size(t.typography.xs())
                .text_color(t.colors.danger)
                .child(cx.tr("game_settings.compat_hud_corrupted"))
                .into_any_element()
        } else {
            div()
                .text_size(t.typography.xs())
                .text_color(t.colors.text_muted)
                .child(cx.tr("game_settings.compat_hud_not_installed"))
                .into_any_element()
        };

        let trailing = if is_healthy {
            self.gamepad_focus_ring(
                SettingsFocusTarget::DolphinHud,
                t,
                cx,
                focusable_toggle(
                    "gs_dolphin_hud_toggle",
                    &self.dolphin_hud_toggle_focus,
                    self.dolphin_hud_toggle.clone(),
                    window,
                    cx,
                ),
            )
        } else {
            let btn_label = if is_corrupted {
                cx.tr("common.repair")
            } else {
                cx.tr("common.download")
            };
            let tone = if is_corrupted {
                ButtonTone::Danger
            } else {
                ButtonTone::Primary
            };
            self.gamepad_focus_ring(
                SettingsFocusTarget::DolphinHud,
                t,
                cx,
                Button::new(btn_label)
                    .id("gs_dolphin_hud_download_btn")
                    .tone(tone)
                    .size(ButtonSize::Sm)
                    .icon(
                        svg()
                            .path(if is_corrupted {
                                "icons/sliders.svg"
                            } else {
                                "icons/download.svg"
                            })
                            .size(t.scale.icon_sm())
                            .text_color(t.colors.text_on_accent),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_dolphin_hud_settings_from_compat(cx);
                    })),
            )
        };

        div().flex().flex_col().gap(t.scale.space_md()).child(
            div()
                .p(t.scale.space_md())
                .bg(t.colors.bg_surface)
                .border_1()
                .border_color(t.colors.border_subtle)
                .rounded(t.radius.md)
                .flex()
                .items_center()
                .justify_between()
                .gap(t.scale.space_md())
                .child(self.gamepad_focus_ring(
                    SettingsFocusTarget::DolphinHudPreview,
                    t,
                    cx,
                    div()
                        .id("gs_compat_hud_preview_thumb")
                        .w(Pixels::from(128.0))
                        .h(Pixels::from(72.0))
                        .flex_shrink_0()
                        .rounded(t.radius.sm)
                        .bg(t.colors.bg_surface_elevated)
                        .border_1()
                        .border_color(t.colors.border_subtle)
                        .hover(|s| s.border_color(t.colors.accent_primary))
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigation.update(cx, |nav, cx| {
                                nav.request_open_hud_preview_lightbox();
                                cx.notify();
                            });
                        }))
                        .child(
                            img("previews/dolphin-hud-preview.png")
                                .size_full()
                                .rounded(t.radius.sm)
                                .object_fit(gpui::ObjectFit::Cover),
                        ),
                ))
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
                                        .text_size(t.typography.body())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_primary)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .px(t.scale.space_xs())
                                        .py(t.scale.space_xxs())
                                        .rounded(t.radius.sm)
                                        .bg(t.colors.bg_surface_elevated)
                                        .border_1()
                                        .border_color(t.colors.warning)
                                        .text_size(t.typography.xs())
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(t.colors.warning)
                                        .child(cx.tr("game_settings.compat_beta_feature")),
                                ),
                        )
                        .child(subtitle_el),
                )
                .child(trailing),
        )
    }
}
