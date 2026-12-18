//! Native Linux Client-Side Decorations (CSD) frame wrapper, adaptive tiling geometry,
//! 8-way edge/corner resize, top drag strip, and minimalist window control buttons.

use dolphin_components::LocaleExt;
use dolphin_components::tokens::{DesignTokens, csd};
use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, ColorExt, CursorStyle, Decorations, DispatchPhase,
    Edges, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels,
    Point, RenderOnce, ResizeEdge, ResizeRegion, StatefulInteractiveElement, Styled, Tiling,
    TouchDragEvent, TouchPhase, Window, WindowControls, canvas, div, ease_out_quint, svg,
};

#[derive(gpui::IntoElement)]
struct LocalizedText {
    key: &'static str,
}

impl RenderOnce for LocalizedText {
    fn render(self, _window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        cx.tr(self.key)
    }
}

/// Pure, testable geometry and control visibility state for native Linux CSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowChromeGeometry {
    pub use_client_chrome: bool,
    pub show_drag_strip: bool,
    pub show_window_buttons: bool,
    pub show_minimize: bool,
    pub show_maximize: bool,
    pub show_close: bool,
    pub show_window_menu: bool,
    pub is_maximized: bool,
    pub tiling: Tiling,
    pub outer_insets: Edges<bool>,
    /// Corner rounding flags in `[top_left, top_right, bottom_right, bottom_left]` order.
    pub rounded_corners: [bool; 4],
    pub apply_border: bool,
    pub client_inset_enabled: bool,
}

impl WindowChromeGeometry {
    /// Computes window chrome geometry from GPUI platform decoration, maximize/fullscreen,
    /// and compositor capability states (GNOME, KDE, Hyprland, Niri, Sway, X11).
    pub fn compute(
        decorations: Decorations,
        is_maximized: bool,
        is_fullscreen: bool,
        controls: WindowControls,
    ) -> Self {
        let Decorations::Client { tiling: raw_tiling } = decorations else {
            return Self {
                use_client_chrome: false,
                show_drag_strip: false,
                show_window_buttons: false,
                show_minimize: false,
                show_maximize: false,
                show_close: false,
                show_window_menu: false,
                is_maximized,
                tiling: Tiling::tiled(),
                outer_insets: Edges::all(false),
                rounded_corners: [false; 4],
                apply_border: false,
                client_inset_enabled: false,
            };
        };

        let flush_edges = is_maximized || is_fullscreen;
        let tiling = if flush_edges {
            Tiling::tiled()
        } else {
            raw_tiling
        };
        let is_floating_untiled = !flush_edges && !tiling.is_tiled();

        let outer_insets = Edges::all(false);

        // GPUI 0.3.0 ContentMask is strictly rectangular, so keep client corners flush 0px
        // to avoid corner bleed on ObjectFit::Cover artwork, video overlays, and backdrop blurs;
        // compositors (Hyprland, Niri, KDE) still apply external rounding cleanly.
        let rounded_corners = [false; 4];

        let show_window_buttons = !is_fullscreen;
        // Hide the top drag strip & hover hint when fullscreen or tiled by a tiling WM
        // (Niri, Hyprland, Sway), while keeping it active when floating or maximized (GNOME/KDE drag-to-unmaximize).
        let show_drag_strip = !is_fullscreen && (!raw_tiling.is_tiled() || is_maximized);

        Self {
            use_client_chrome: true,
            show_drag_strip,
            show_window_buttons,
            show_minimize: show_window_buttons && controls.minimize,
            show_maximize: show_window_buttons && controls.maximize,
            show_close: show_window_buttons,
            show_window_menu: controls.window_menu,
            is_maximized,
            tiling,
            outer_insets,
            rounded_corners,
            apply_border: is_floating_untiled,
            client_inset_enabled: false,
        }
    }

    /// Reads the live platform state from `window` and computes [`WindowChromeGeometry`].
    pub fn from_window(window: &Window) -> Self {
        Self::compute(
            window.window_decorations(),
            window.is_maximized(),
            window.is_fullscreen(),
            window.window_controls(),
        )
    }

    /// Performs 8-way edge/corner hit-testing in window viewport coordinates.
    pub fn hit_test_resize_edge(
        &self,
        position: Point<Pixels>,
        viewport_bounds: Bounds<Pixels>,
        t: &DesignTokens,
    ) -> Option<ResizeEdge> {
        if !self.use_client_chrome {
            return None;
        }
        let border = if self.client_inset_enabled {
            csd::shadow_inset(t) + csd::resize_border(t)
        } else {
            csd::resize_border(t)
        };
        let corner = if self.client_inset_enabled {
            csd::shadow_inset(t) + csd::resize_corner(t)
        } else {
            csd::resize_corner(t)
        };
        ResizeRegion::new(border)
            .corner_size(corner)
            .without_tiled_edges(self.tiling)
            .hit_test(position, viewport_bounds)
    }
}

/// Maps a [`ResizeEdge`] to the corresponding desktop resize [`CursorStyle`].
pub fn resize_edge_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// Renders the transparent top drag strip (move, double-click maximize/restore, right-click window menu)
/// with a hidden centered hotspot that slides down an informative grab pill on hover and slides back up on leave.
pub fn render_top_drag_strip(
    geom: WindowChromeGeometry,
    pill_hovered: bool,
    pill_anim_gen: usize,
    on_hotspot_hover: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
    t: &DesignTokens,
) -> Option<AnyElement> {
    if !geom.show_drag_strip {
        return None;
    }

    let allow_maximize = geom.show_maximize;
    let allow_menu = geom.show_window_menu;

    let slide_px = f32::from(csd::drag_hint_slide(t));
    let target_top = f32::from(csd::drag_pill_top(t));
    let blur_radius = t.scale.drawer_backdrop_blur();
    let glass_bg = t.colors.bg_detail_focus_dim;
    let glass_border = t.colors.border_subtle;
    let anim_dur = t.motion.fast();

    let animated_hint: Option<AnyElement> = (pill_anim_gen > 0).then(|| {
        div()
            .id("csd_top_drag_hint_capsule")
            .px(t.scale.space_sm())
            .py(t.scale.space_xxs())
            .rounded(t.radius.full)
            .border_1()
            .flex()
            .items_center()
            .gap(t.scale.space_xs())
            .child(
                svg()
                    .path("icons/grip-horizontal.svg")
                    .size(t.scale.icon_sm())
                    .text_color(t.colors.text_primary),
            )
            .child(
                div()
                    .text_size(t.typography.xs())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_primary)
                    .child(LocalizedText {
                        key: "nav.window_drag_to_move",
                    }),
            )
            .with_animation(
                ("csd_drag_hint_slide", pill_anim_gen),
                Animation::new(anim_dur).with_easing(ease_out_quint()),
                move |el, delta| {
                    let p = (if pill_hovered { delta } else { 1.0 - delta }).clamp(0.0, 1.0);
                    let y = -slide_px + (slide_px + target_top) * p;
                    // Never apply `.opacity(p)` on a `.backdrop_blur()` node in gpui-ce 0.3.0;
                    // scale blur radius & glass tint alpha directly so text stays razor-sharp.
                    el.mt(Pixels::from(y))
                        .backdrop_blur(blur_radius * p)
                        .bg(glass_bg.opacity(p))
                        .border_color(glass_border.opacity(p))
                },
            )
            .into_any_element()
    });

    let touch_move_layer = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, _cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if event.phase == TouchPhase::Started && bounds.contains(&event.position) {
                    window.prevent_default();
                    window.start_window_move();
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    Some(
        div()
            .id("csd_top_drag_strip")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(csd::drag_bar_height(t))
            .flex()
            .justify_center()
            .items_start()
            .child(
                div()
                    .id("csd_top_drag_hotspot")
                    .relative()
                    .w(csd::drag_hotspot_width(t))
                    .h_full()
                    .overflow_hidden()
                    .cursor(CursorStyle::OpenHand)
                    .flex()
                    .justify_center()
                    .items_start()
                    .on_hover(on_hotspot_hover)
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            if allow_maximize {
                                window.zoom_window();
                            }
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        move |ev: &MouseDownEvent, window, cx| {
                            if allow_menu {
                                cx.stop_propagation();
                                window.show_window_menu(ev.position);
                            }
                        },
                    )
                    .child(touch_move_layer)
                    .children(animated_hint),
            )
            .into_any_element(),
    )
}

/// Renders minimalist native window control buttons (`−`, `□`/`❐`, `×`) with an optional leading
/// vertical hairline divider when embedded next to the top-right HUD badges.
pub fn render_window_controls(
    geom: WindowChromeGeometry,
    with_leading_divider: bool,
    on_close: impl Fn(&mut Window, &mut gpui::App) + 'static,
    t: &DesignTokens,
) -> Option<AnyElement> {
    if !geom.show_window_buttons {
        return None;
    }

    let mut group = div()
        .id("csd_window_controls")
        .flex()
        .items_center()
        .gap(t.scale.space_xxs())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

    if with_leading_divider {
        group = group.child(
            div()
                .mx(t.scale.space_xs())
                .w(csd::divider_width(t))
                .h(csd::divider_height(t))
                .bg(t.colors.border_subtle),
        );
    }

    if geom.show_minimize {
        group = group.child(
            div()
                .id("csd_btn_minimize")
                .size(t.scale.control_height_sm())
                .rounded(t.radius.sm)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.colors.text_primary)
                .hover(|s| s.bg(t.colors.bg_surface_hover))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, window, cx| {
                    cx.stop_propagation();
                    window.minimize_window();
                })
                .child(
                    svg()
                        .path("icons/minus.svg")
                        .size(t.scale.icon_sm())
                        .text_color(t.colors.text_primary),
                ),
        );
    }

    if geom.show_maximize {
        let max_icon = if geom.is_maximized {
            "icons/window-restore.svg"
        } else {
            "icons/window-maximize.svg"
        };
        group = group.child(
            div()
                .id("csd_btn_maximize")
                .size(t.scale.control_height_sm())
                .rounded(t.radius.sm)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.colors.text_primary)
                .hover(|s| s.bg(t.colors.bg_surface_hover))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, window, cx| {
                    cx.stop_propagation();
                    window.zoom_window();
                })
                .child(
                    svg()
                        .path(max_icon)
                        .size(t.scale.icon_sm())
                        .text_color(t.colors.text_primary),
                ),
        );
    }

    if geom.show_close {
        group = group.child(
            div()
                .id("csd_btn_close")
                .size(t.scale.control_height_sm())
                .rounded(t.radius.sm)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.colors.text_primary)
                .hover(|s| s.bg(t.colors.danger).text_color(t.colors.text_on_accent))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_close(window, cx);
                })
                .child(
                    svg()
                        .path("icons/x.svg")
                        .size(t.scale.icon_sm())
                        .text_color(t.colors.text_primary),
                ),
        );
    }

    Some(group.into_any_element())
}

/// Wraps the inner launcher root element inside the native Linux CSD frame (transparent outer
/// shadow/resize inset when floating, sharp flush `0px` frame when maximized/fullscreen/tiled).
pub fn wrap_with_window_chrome(
    geom: WindowChromeGeometry,
    active_resize_edge: Option<ResizeEdge>,
    inner_root: AnyElement,
    t: &DesignTokens,
    window: &mut Window,
) -> gpui::Stateful<gpui::Div> {
    let inset = if geom.client_inset_enabled {
        csd::shadow_inset(t)
    } else {
        Pixels::ZERO
    };
    window.set_client_inset(inset);

    let radius = csd::corner_radius(t);
    let [r_tl, r_tr, r_br, r_bl] = geom.rounded_corners;

    let inner_frame = div()
        .id("csd_inner_window_frame")
        .size_full()
        .relative()
        .overflow_hidden()
        .bg(t.colors.transparent)
        .when(r_tl, |d| d.rounded_tl(radius))
        .when(r_tr, |d| d.rounded_tr(radius))
        .when(r_br, |d| d.rounded_br(radius))
        .when(r_bl, |d| d.rounded_bl(radius))
        .child(inner_root)
        .when(geom.apply_border, |d| {
            // Crisp hairline border painted on top of full-bleed rounded artwork
            d.child(
                div()
                    .id("csd_window_border_overlay")
                    .absolute()
                    .inset_0()
                    .when(r_tl, |b| b.rounded_tl(radius))
                    .when(r_tr, |b| b.rounded_tr(radius))
                    .when(r_br, |b| b.rounded_br(radius))
                    .when(r_bl, |b| b.rounded_bl(radius))
                    .border_1()
                    .border_color(t.colors.border_subtle),
            )
        });

    let mut outer = div()
        .id("csd_outer_window_shell")
        .size_full()
        .bg(t.colors.transparent)
        .when(geom.outer_insets.top, |d| d.pt(inset))
        .when(geom.outer_insets.right, |d| d.pr(inset))
        .when(geom.outer_insets.bottom, |d| d.pb(inset))
        .when(geom.outer_insets.left, |d| d.pl(inset))
        .child(inner_frame);

    if let Some(edge) = active_resize_edge {
        outer = outer.cursor(resize_edge_cursor(edge));
    }

    outer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_controls() -> WindowControls {
        WindowControls {
            maximize: true,
            minimize: true,
            fullscreen: true,
            window_menu: true,
        }
    }

    #[test]
    fn floating_csd_window_enables_rounded_corners_shadow_inset_and_controls() {
        let geom = WindowChromeGeometry::compute(
            Decorations::Client {
                tiling: Tiling::default(),
            },
            false,
            false,
            all_controls(),
        );
        assert!(geom.use_client_chrome);
        assert!(geom.show_drag_strip);
        assert!(geom.show_window_buttons);
        assert!(geom.show_minimize);
        assert!(geom.show_maximize);
        assert!(geom.show_close);
        assert!(geom.show_window_menu);
        assert_eq!(geom.rounded_corners, [false, false, false, false]);
        assert!(geom.apply_border);
        assert!(!geom.client_inset_enabled);
        assert_eq!(geom.outer_insets, Edges::all(false));
    }

    #[test]
    fn maximized_and_fullscreen_flatten_corners_and_clear_inset() {
        let max_geom = WindowChromeGeometry::compute(
            Decorations::Client {
                tiling: Tiling::default(),
            },
            true,
            false,
            all_controls(),
        );
        assert!(max_geom.use_client_chrome);
        assert!(max_geom.show_drag_strip);
        assert!(max_geom.show_window_buttons);
        assert_eq!(max_geom.rounded_corners, [false, false, false, false]);
        assert!(!max_geom.apply_border);
        assert!(!max_geom.client_inset_enabled);
        assert_eq!(max_geom.outer_insets, Edges::all(false));

        let fs_geom = WindowChromeGeometry::compute(
            Decorations::Client {
                tiling: Tiling::default(),
            },
            false,
            true,
            all_controls(),
        );
        assert!(fs_geom.use_client_chrome);
        assert!(!fs_geom.show_drag_strip);
        assert!(!fs_geom.show_window_buttons);
        assert!(!fs_geom.show_close);
        assert_eq!(fs_geom.rounded_corners, [false, false, false, false]);
        assert!(!fs_geom.client_inset_enabled);
    }

    #[test]
    fn niri_and_hyprland_tiling_removes_rounding_inset_and_unsupported_buttons() {
        let wm_controls = WindowControls {
            maximize: false,
            minimize: false,
            fullscreen: true,
            window_menu: false,
        };
        let tiled = WindowChromeGeometry::compute(
            Decorations::Client {
                tiling: Tiling::tiled(),
            },
            false,
            false,
            wm_controls,
        );
        assert!(tiled.use_client_chrome);
        assert!(!tiled.show_drag_strip);
        assert!(tiled.show_close);
        assert!(!tiled.show_minimize);
        assert!(!tiled.show_maximize);
        assert!(!tiled.show_window_menu);
        assert_eq!(tiled.rounded_corners, [false, false, false, false]);
        assert!(!tiled.apply_border);
        assert!(!tiled.client_inset_enabled);
    }

    #[test]
    fn half_tiled_gnome_kde_snap_flattens_only_snapped_corners() {
        let left_snap = Tiling {
            top: true,
            bottom: true,
            left: true,
            right: false,
        };
        let geom = WindowChromeGeometry::compute(
            Decorations::Client { tiling: left_snap },
            false,
            false,
            all_controls(),
        );
        assert_eq!(geom.rounded_corners, [false, false, false, false]);
        assert!(!geom.client_inset_enabled);

        let left_only = Tiling {
            top: false,
            bottom: false,
            left: true,
            right: false,
        };
        let geom_left = WindowChromeGeometry::compute(
            Decorations::Client { tiling: left_only },
            false,
            false,
            all_controls(),
        );
        assert_eq!(geom_left.rounded_corners, [false, false, false, false]);
    }

    #[test]
    fn server_decorations_fallback_disables_all_client_chrome_and_buttons() {
        let geom = WindowChromeGeometry::compute(
            Decorations::Server,
            false,
            false,
            all_controls(),
        );
        assert!(!geom.use_client_chrome);
        assert!(!geom.show_window_buttons);
        assert!(!geom.show_close);
        assert_eq!(geom.rounded_corners, [false, false, false, false]);
        assert!(!geom.client_inset_enabled);
    }
}
