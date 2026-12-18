#![forbid(unsafe_code)]

pub mod config;
mod gilrs_worker;
pub mod state_machine;
pub mod types;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

pub use config::GamepadConfig;
pub use state_machine::GamepadStateMachine;
pub use types::{
    Direction, GamepadAxis, GamepadButton, GamepadCommand, GamepadServiceEvent, InputMode,
};

pub fn detect_gamescope_session_from_env(
    gamescope_wayland_display: Option<&str>,
    steam_gamepad_ui: Option<&str>,
    xdg_current_desktop: Option<&str>,
) -> bool {
    let has_gamescope_display =
        gamescope_wayland_display.is_some_and(|value| !value.trim().is_empty());
    let has_steam_gamepad_ui = steam_gamepad_ui.is_some_and(|value| value.trim() == "1");
    let has_gamescope_desktop = xdg_current_desktop
        .is_some_and(|value| value.to_ascii_lowercase().contains("gamescope"));

    has_gamescope_display || has_steam_gamepad_ui || has_gamescope_desktop
}

pub fn is_gamescope_session() -> bool {
    let gamescope_wayland_display = std::env::var("GAMESCOPE_WAYLAND_DISPLAY").ok();
    let steam_gamepad_ui = std::env::var("STEAM_GAMEPADUI").ok();
    let xdg_current_desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();

    detect_gamescope_session_from_env(
        gamescope_wayland_display.as_deref(),
        steam_gamepad_ui.as_deref(),
        xdg_current_desktop.as_deref(),
    )
}

#[derive(Debug)]
pub struct GamepadFocusGate {
    window_active: AtomicBool,
    game_focus_active: AtomicBool,
    allow_before_first_activation: AtomicBool,
    seen_window_active: AtomicBool,
}

impl GamepadFocusGate {
    pub fn new(window_active: bool, game_focus_active: bool) -> Self {
        Self {
            window_active: AtomicBool::new(window_active),
            game_focus_active: AtomicBool::new(game_focus_active),
            allow_before_first_activation: AtomicBool::new(false),
            seen_window_active: AtomicBool::new(false),
        }
    }

    pub fn set_allow_before_first_activation(&self, allow: bool) {
        self.allow_before_first_activation
            .store(allow, Ordering::Release);
    }

    pub fn set_window_active(&self, active: bool) {
        if active {
            self.seen_window_active.store(true, Ordering::Release);
        }
        self.window_active.store(active, Ordering::Release);
    }

    pub fn set_game_focus_active(&self, active: bool) {
        self.game_focus_active.store(active, Ordering::Release);
    }

    pub fn is_input_allowed(&self) -> bool {
        let startup_latch = self.allow_before_first_activation.load(Ordering::Acquire)
            && !self.seen_window_active.load(Ordering::Acquire);
        let win_ok = self.window_active.load(Ordering::Acquire) || startup_latch;
        win_ok && !self.game_focus_active.load(Ordering::Acquire)
    }
}

pub struct GamepadServiceHandle {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl Drop for GamepadServiceHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

pub struct GamepadService;

impl GamepadService {
    pub fn start(
        config: GamepadConfig,
    ) -> (
        GamepadServiceHandle,
        async_channel::Receiver<GamepadServiceEvent>,
        Arc<GamepadFocusGate>,
    ) {
        let (sender, receiver) = async_channel::bounded(64);
        let gate = Arc::new(GamepadFocusGate::new(true, false));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let worker_gate = Arc::clone(&gate);
        let worker_stop = Arc::clone(&stop_flag);
        let join_handle = std::thread::Builder::new()
            .name("dolphin-gamepad-worker".to_string())
            .spawn(move || {
                gilrs_worker::run_worker(config, sender, worker_gate, worker_stop);
            })
            .ok();

        let handle = GamepadServiceHandle {
            stop_flag,
            join_handle,
        };
        (handle, receiver, gate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn focus_gate_blocks_when_game_running_or_window_inactive_and_resets_repeats() {
        let gate = GamepadFocusGate::new(true, false);
        assert!(gate.is_input_allowed());

        gate.set_game_focus_active(true);
        assert!(!gate.is_input_allowed());

        gate.set_game_focus_active(false);
        assert!(gate.is_input_allowed());

        gate.set_window_active(false);
        assert!(!gate.is_input_allowed());

        let mut sm = GamepadStateMachine::new(GamepadConfig::default());
        let t0 = Instant::now();
        assert_eq!(
            sm.handle_button_pressed(GamepadButton::DPadDown, t0),
            Some(GamepadCommand::Navigate(Direction::Down))
        );
        sm.reset_held_inputs();
        assert_eq!(
            sm.tick_repeats(t0 + Duration::from_millis(500)),
            [None, None]
        );
    }

    #[test]
    fn service_handle_drops_cleanly_and_channel_is_bounded_64() {
        let (handle, rx, _gate) = GamepadService::start(GamepadConfig::default());
        assert_eq!(rx.capacity(), Some(64));
        drop(handle);
    }

    #[test]
    fn detect_gamescope_session_from_env_matches_steamos_and_gamescope_vars() {
        assert!(!detect_gamescope_session_from_env(None, None, None));
        assert!(!detect_gamescope_session_from_env(
            Some("   "),
            Some("0"),
            Some("KDE")
        ));
        assert!(detect_gamescope_session_from_env(
            Some("gamescope-0"),
            None,
            None
        ));
        assert!(detect_gamescope_session_from_env(
            None,
            Some(" 1 "),
            None
        ));
        assert!(detect_gamescope_session_from_env(
            None,
            None,
            Some("GameScope")
        ));
        assert!(detect_gamescope_session_from_env(
            None,
            None,
            Some("steam:gamescope")
        ));
    }

    #[test]
    fn focus_gate_gamescope_startup_latch_allows_initial_inactive_but_blocks_after_activation_loss()
    {
        // Sequence 1: GamepadFocusGate::new(false, false)
        let gate = GamepadFocusGate::new(false, false);
        assert!(!gate.is_input_allowed());

        gate.set_allow_before_first_activation(true);
        assert!(gate.is_input_allowed());

        gate.set_game_focus_active(true);
        assert!(!gate.is_input_allowed());

        gate.set_game_focus_active(false);
        assert!(gate.is_input_allowed());

        gate.set_window_active(true);
        assert!(gate.is_input_allowed());

        gate.set_window_active(false);
        assert!(!gate.is_input_allowed());

        // Sequence 2: GamepadService::start initializes with new(true, false)
        let service_gate = GamepadFocusGate::new(true, false);
        service_gate.set_allow_before_first_activation(true);
        service_gate.set_window_active(false);
        assert!(service_gate.is_input_allowed());

        service_gate.set_game_focus_active(true);
        assert!(!service_gate.is_input_allowed());

        service_gate.set_game_focus_active(false);
        assert!(service_gate.is_input_allowed());

        service_gate.set_window_active(true);
        assert!(service_gate.is_input_allowed());

        service_gate.set_window_active(false);
        assert!(!service_gate.is_input_allowed());
    }
}
