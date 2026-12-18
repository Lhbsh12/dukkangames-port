use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use super::{LEFT_STICK, PADS, PadConnection, PadState, RIGHT_STICK};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Bind {
    Off,
    StickClicks,
    SteamGrip,
}

const UNREAD: u8 = u8::MAX;
static BIND: AtomicU8 = AtomicU8::new(UNREAD);

impl Bind {
    const ALL: [Self; 3] = [Self::Off, Self::StickClicks, Self::SteamGrip];

    fn from_choice(choice: u8) -> Option<Self> {
        Self::ALL.get(usize::from(choice)).copied()
    }

    fn choice(self) -> u8 {
        self as u8
    }

    fn from_text(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "stick_clicks" | "stickclicks" | "1" | "true" | "yes" => Self::StickClicks,
            "steam_grip" | "2" => Self::SteamGrip,
            _ => Self::Off,
        }
    }
}

pub(super) fn binding() -> Bind {
    if let Some(bind) = Bind::from_choice(BIND.load(Ordering::Relaxed)) {
        return bind;
    }
    let start = Bind::from_text(&std::env::var("LARP_PAD_FIRST_PERSON").unwrap_or_default());
    let _ = BIND.compare_exchange(UNREAD, start.choice(), Ordering::Relaxed, Ordering::Relaxed);
    Bind::from_choice(BIND.load(Ordering::Relaxed)).unwrap_or(start)
}

pub(super) fn set_binding(choice: u8) {
    if let Some(bind) = Bind::from_choice(choice) {
        BIND.store(bind.choice(), Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Edge {
    connection: Option<PadConnection>,
    held: bool,
}

impl Edge {
    fn step(&mut self, connection: Option<PadConnection>, down: bool, in_play: bool) -> bool {
        let fire =
            connection.is_some() && self.connection == connection && !self.held && down && in_play;
        self.connection = connection;
        self.held = down;
        fire
    }
}

fn held(bind: Bind, pad: PadState, grips: u8) -> bool {
    match bind {
        Bind::Off => false,
        Bind::StickClicks => {
            const TRIGGER_SUPPRESS: f32 = 30.0 / 255.0;
            pad.buttons & (LEFT_STICK | RIGHT_STICK) == (LEFT_STICK | RIGHT_STICK)
                && pad.left_trigger < TRIGGER_SUPPRESS
                && pad.right_trigger < TRIGGER_SUPPRESS
        }
        Bind::SteamGrip => grips & 1 != 0,
    }
}

/// VIEW and MENU are never changed. The independent bind fires once per press.
pub(super) fn poll(
    bind: Bind,
    connections: [Option<PadConnection>; PADS],
    pads: [Option<PadState>; PADS],
    grips: [u8; PADS],
    in_play: bool,
) -> bool {
    static EDGES: Mutex<[Edge; PADS]> = Mutex::new(
        [const {
            Edge {
                connection: None,
                held: false,
            }
        }; PADS],
    );
    let mut edges = super::lock(&EDGES);
    let mut toggled = false;
    for slot in 0..PADS {
        let down = pads[slot].is_some_and(|pad| held(bind, pad, grips[slot]));
        toggled |= edges[slot].step(connections[slot], down, in_play);
    }
    toggled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::gameinput::{MENU, VIEW};

    #[test]
    fn view_and_pause_go_through_immediately_and_only_the_separate_bind_toggles() {
        let mut edge = Edge::default();
        let id = Some(PadConnection::XInput);
        assert!(!edge.step(id, false, true));
        let tap = PadState {
            buttons: VIEW | MENU,
            ..PadState::default()
        };
        assert!(!edge.step(id, held(Bind::StickClicks, tap, 0), true));
        assert_eq!(tap.buttons, VIEW | MENU);
        let both = PadState {
            buttons: LEFT_STICK | RIGHT_STICK,
            ..PadState::default()
        };
        let down = held(Bind::StickClicks, both, 0);
        assert!(!edge.step(id, down, false));
        assert!(!edge.step(id, down, true));
        assert!(!edge.step(id, false, true));
        assert!(edge.step(id, down, true));
        assert!(!edge.step(id, down, true));
        assert!(held(Bind::SteamGrip, PadState::default(), 1));
        assert!(!held(Bind::SteamGrip, PadState::default(), 2));
    }

    #[test]
    fn the_camera_bind_follows_the_menu_without_a_restart() {
        for (choice, bind) in [(2, Bind::SteamGrip), (1, Bind::StickClicks), (0, Bind::Off)] {
            set_binding(choice);
            assert!(binding() == bind);
        }
        set_binding(9);
        assert!(binding() == Bind::Off);
        assert!(Bind::from_text(" Steam_Grip ") == Bind::SteamGrip);
        assert!(Bind::from_text("") == Bind::Off);
        assert!(Bind::from_text("unknown") == Bind::Off);
        assert!(Bind::from_text("stick_clicks") == Bind::StickClicks);
        for off in ["off", " OFF ", "0"] {
            assert!(Bind::from_text(off) == Bind::Off, "{off}");
        }
    }

    #[test]
    fn stick_clicks_are_suppressed_while_triggers_are_held() {
        let both = PadState {
            buttons: LEFT_STICK | RIGHT_STICK,
            ..PadState::default()
        };
        assert!(held(Bind::StickClicks, both, 0));
        assert!(!held(
            Bind::StickClicks,
            PadState {
                left_trigger: 30.0 / 255.0,
                ..both
            },
            0
        ));
        assert!(!held(
            Bind::StickClicks,
            PadState {
                right_trigger: 30.0 / 255.0,
                ..both
            },
            0
        ));
        assert!(held(
            Bind::StickClicks,
            PadState {
                left_trigger: 29.0 / 255.0,
                right_trigger: 29.0 / 255.0,
                ..both
            },
            0
        ));
    }
}
