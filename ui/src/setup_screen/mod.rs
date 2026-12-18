//! First-run setup screen shown before entering the main launcher when `setup_completed == false`.

use std::sync::Arc;

use gpui::{
    App, AppContext, ColorExt, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder, svg,
};
use dolphin_backend_api::LauncherBackend;
use dolphin_components::{
    ActiveLocale, Button, ButtonSize, ButtonTone, DesignTokens, LocaleExt, PathInput, ThemeExt,
    TooltipWrapper,
};
use dolphin_gamepad::{Direction, GamepadCommand, InputMode};
use dolphin_setup_wizard::{SetupSubmitInput, validate_and_build_setup_patch};

use crate::entities::SessionEntity;
use crate::gamepad::{TwoStageEditState, current_input_mode, cycle_index, scroll_handle_by_gamepad};

fn make_setup_info_badge(
    tooltip_text: impl Into<SharedString>,
    cx: &mut Context<SetupScreen>,
) -> Entity<TooltipWrapper> {
    cx.new(|_| {
        TooltipWrapper::new(
            |_, cx| {
                let t = cx.tokens();
                div()
                    .size(t.scale.icon_md())
                    .rounded(t.radius.full)
                    .bg(t.colors.bg_surface_elevated)
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(t.typography.xs())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .cursor_pointer()
                    .child("i")
            },
            tooltip_text,
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupFocusTarget {
    InstallDirText,
    InstallDirBrowse,
    PrefixDirText,
    PrefixDirBrowse,
    CompleteSetup,
}

fn setup_focus_targets() -> Vec<SetupFocusTarget> {
    vec![
        SetupFocusTarget::InstallDirText,
        SetupFocusTarget::InstallDirBrowse,
        SetupFocusTarget::PrefixDirText,
        SetupFocusTarget::PrefixDirBrowse,
        SetupFocusTarget::CompleteSetup,
    ]
}

/// First-run onboarding view configuring default install and prefix storage paths.
pub struct SetupScreen {
    backend: Arc<dyn LauncherBackend>,
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    focused_target_idx: Option<usize>,
    edit_state: TwoStageEditState,
    default_install_dir_input: Entity<PathInput>,
    default_prefix_dir_input: Entity<PathInput>,
    info_install_dir: Entity<TooltipWrapper>,
    info_prefix_dir: Entity<TooltipWrapper>,
    submitting: bool,
    validation_error: Option<String>,
}

impl SetupScreen {
    pub fn new(
        backend: Arc<dyn LauncherBackend>,
        session: Entity<SessionEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_global = session.read(cx).global_settings.clone();
        let default_install_dir_input = cx.new(|cx| {
            let mut input = PathInput::new(true, cx);
            input.set_path(&initial_global.default_install_dir, cx);
            input
        });
        let default_prefix_dir_input = cx.new(|cx| {
            let mut input = PathInput::new(true, cx);
            input.set_path(&initial_global.default_prefix_dir, cx);
            input
        });

        let info_install_dir =
            make_setup_info_badge(cx.tr("setup.install_dir_tooltip"), cx);
        let info_prefix_dir =
            make_setup_info_badge(cx.tr("setup.prefix_dir_tooltip"), cx);

        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<DesignTokens>(|_, cx| cx.notify())
            .detach();
        cx.observe_global::<ActiveLocale>(|this, cx| {
            let install_tip = cx.tr("setup.install_dir_tooltip");
            this.info_install_dir
                .update(cx, |tip, cx| tip.set_text(install_tip, cx));
            let prefix_tip = cx.tr("setup.prefix_dir_tooltip");
            this.info_prefix_dir
                .update(cx, |tip, cx| tip.set_text(prefix_tip, cx));
            cx.notify();
        })
        .detach();

        Self {
            backend,
            focus_handle: cx.focus_handle(),
            scroll_handle: ScrollHandle::new(),
            focused_target_idx: None,
            edit_state: TwoStageEditState::default(),
            default_install_dir_input,
            default_prefix_dir_input,
            info_install_dir,
            info_prefix_dir,
            submitting: false,
            validation_error: None,
        }
    }

    /// Returns `true` when a text input in the setup screen is in two-stage edit mode.
    pub fn is_editing_text(&self) -> bool {
        self.edit_state.is_editing()
    }

    /// Handles gamepad commands for the first-run setup screen.
    pub fn handle_gamepad_command(
        &mut self,
        cmd: GamepadCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let t = *cx.tokens();
        match cmd {
            GamepadCommand::ScrollY(delta_y) => {
                scroll_handle_by_gamepad(&self.scroll_handle, delta_y, t.scale.gamepad_scroll_step());
                cx.notify();
                true
            }
            GamepadCommand::Back => {
                if self.edit_state.exit() {
                    self.focus_handle.focus(window, cx);
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            GamepadCommand::Submit => {
                self.submit_setup(cx);
                true
            }
            GamepadCommand::Navigate(dir) => {
                if self.edit_state.is_editing() {
                    return false;
                }
                let targets = setup_focus_targets();
                let delta = match dir {
                    Direction::Up | Direction::Left => -1,
                    Direction::Down | Direction::Right => 1,
                };
                self.focused_target_idx = cycle_index(self.focused_target_idx, targets.len(), delta);
                cx.notify();
                true
            }
            GamepadCommand::Confirm => {
                if self.edit_state.is_editing() {
                    return false;
                }
                let targets = setup_focus_targets();
                let Some(idx) = self.focused_target_idx else {
                    self.focused_target_idx = Some(0);
                    cx.notify();
                    return true;
                };
                let Some(target) = targets.get(idx).copied() else {
                    return false;
                };
                match target {
                    SetupFocusTarget::InstallDirText => {
                        self.edit_state.enter();
                        self.default_install_dir_input
                            .read(cx)
                            .focus_handle(cx)
                            .focus(window, cx);
                        cx.notify();
                    }
                    SetupFocusTarget::InstallDirBrowse => {
                        self.default_install_dir_input
                            .update(cx, |p, cx| p.browse(cx));
                    }
                    SetupFocusTarget::PrefixDirText => {
                        self.edit_state.enter();
                        self.default_prefix_dir_input
                            .read(cx)
                            .focus_handle(cx)
                            .focus(window, cx);
                        cx.notify();
                    }
                    SetupFocusTarget::PrefixDirBrowse => {
                        self.default_prefix_dir_input
                            .update(cx, |p, cx| p.browse(cx));
                    }
                    SetupFocusTarget::CompleteSetup => {
                        self.submit_setup(cx);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn submit_setup(&mut self, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let input = SetupSubmitInput {
            default_install_dir: self.default_install_dir_input.read(cx).path(cx).to_string(),
            default_prefix_dir: self.default_prefix_dir_input.read(cx).path(cx).to_string(),
        };

        let validated = match validate_and_build_setup_patch(&input) {
            Ok(res) => res,
            Err(err) => {
                self.validation_error = Some(err);
                cx.notify();
                return;
            }
        };

        self.validation_error = None;
        self.submitting = true;
        cx.notify();

        let backend = Arc::clone(&self.backend);
        let patch = validated.global_settings_patch;
        cx.spawn(async move |this, cx| {
            if let Err(err) = backend.update_global_settings(patch).await {
                let _ = this.update(cx, |view, cx| {
                    view.submitting = false;
                    view.validation_error = Some(err.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Focusable for SetupScreen {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SetupScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.tokens();

        let gamepad_active = current_input_mode(cx) == InputMode::Gamepad;
        let targets = setup_focus_targets();
        let active_target = if gamepad_active {
            self.focused_target_idx
                .and_then(|idx| targets.get(idx).copied())
        } else {
            None
        };

        let logo_w = gpui::Pixels::from(f32::from(t.scale.home_brand_logo_width()) * 0.85);
        let logo_h = gpui::Pixels::from(f32::from(t.scale.home_brand_logo_height()) * 0.85);

        let hero_header = div().flex().items_center().justify_center().child(
            img("logo/logo-horizontal.png")
                .w(logo_w)
                .h(logo_h)
                .object_fit(ObjectFit::Contain)
                .flex_shrink_0(),
        );

        let card = div()
            .id("setup_screen_card")
            .w(t.scale.modal_max_width())
            .max_w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .p(t.scale.space_xl())
            .rounded(t.radius.xl)
            .bg(t.colors.bg_canvas.opacity(0.88))
            .border_1()
            .border_color(t.colors.border_strong.opacity(0.65))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(t.scale.space_md())
            .child(
                div()
                    .text_center()
                    .text_size(t.typography.sm())
                    .text_color(t.colors.text_secondary)
                    .child(cx.tr("setup.subtitle")),
            )
            .child(
                div()
                    .p(t.scale.space_md())
                    .rounded(t.radius.lg)
                    .bg(t.colors.bg_surface.opacity(0.78))
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xs())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .child(
                                svg()
                                    .path("icons/folder.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(t.colors.accent_primary)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .child(cx.tr("setup.install_dir_label")),
                            )
                            .child(self.info_install_dir.clone()),
                    )
                    .child({
                        self.default_install_dir_input.read(cx).set_focus_rings(
                            active_target == Some(SetupFocusTarget::InstallDirText),
                            active_target == Some(SetupFocusTarget::InstallDirBrowse),
                        );
                        self.default_install_dir_input.clone()
                    }),
            )
            .child(
                div()
                    .p(t.scale.space_md())
                    .rounded(t.radius.lg)
                    .bg(t.colors.bg_surface.opacity(0.78))
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(t.scale.space_xs())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.scale.space_xs())
                            .child(
                                svg()
                                    .path("icons/layers.svg")
                                    .size(t.scale.icon_sm())
                                    .text_color(t.colors.accent_primary)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(t.typography.sm())
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_primary)
                                    .child(cx.tr("setup.prefix_dir_label")),
                            )
                            .child(self.info_prefix_dir.clone()),
                    )
                    .child({
                        self.default_prefix_dir_input.read(cx).set_focus_rings(
                            active_target == Some(SetupFocusTarget::PrefixDirText),
                            active_target == Some(SetupFocusTarget::PrefixDirBrowse),
                        );
                        self.default_prefix_dir_input.clone()
                    }),
            )
            .children(self.validation_error.as_ref().map(|err| {
                div()
                    .text_size(t.typography.xs())
                    .text_color(t.colors.danger)
                    .child(err.clone())
            }))
            .child(
                div()
                    .w_full()
                    .pt(t.scale.space_xs())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(t.scale.space_md())
                    .child(
                        div()
                            .text_size(t.typography.xs())
                            .text_color(t.colors.text_muted)
                            .child(cx.tr("setup.footer_hint")),
                    )
                    .child(
                        div()
                            .rounded(t.radius.md)
                            .when(
                                active_target == Some(SetupFocusTarget::CompleteSetup),
                                |s| s.border_2().border_color(t.colors.border_focus),
                            )
                            .child(
                                Button::primary(if self.submitting {
                                    cx.tr("setup.starting_ellipsis")
                                } else {
                                    cx.tr("common.continue")
                                })
                                .tone(ButtonTone::Primary)
                                .size(ButtonSize::Md)
                                .disabled(self.submitting)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_setup(cx);
                                })),
                            ),
                    ),
            );

        div()
            .id("setup_screen_root")
            .track_focus(&self.focus_handle)
            .relative()
            .overflow_hidden()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(t.scale.space_xl())
            .bg(t.colors.bg_canvas)
            .child(
                img("backgrounds/setup-wall.jpg")
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                div()
                    .relative()
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(t.scale.space_lg())
                    .child(hero_header)
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_focus_targets_cycle_and_two_stage_edit_exits_before_noop() {
        let targets = setup_focus_targets();
        assert_eq!(targets.len(), 5);
        assert_eq!(targets.first().copied(), Some(SetupFocusTarget::InstallDirText));
        assert_eq!(targets.last().copied(), Some(SetupFocusTarget::CompleteSetup));
        assert_eq!(cycle_index(None, targets.len(), 1), Some(0));
        assert_eq!(cycle_index(Some(0), targets.len(), -1), Some(targets.len() - 1));

        let mut edit = TwoStageEditState::default();
        assert!(!edit.is_editing());
        edit.enter();
        assert!(edit.is_editing());
        assert!(edit.exit());
        assert!(!edit.is_editing());
        assert!(!edit.exit());
    }
}
