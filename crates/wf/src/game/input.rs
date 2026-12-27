//! The pads (HLInput / HLInpDev): eight directions and eight logical
//! triggers per pad, built from the keyboard and SDL gamepads each frame.

use super::profile::scan_ints;
use crate::platform::{Key, PadButton, RawInput};
use wf_engine::input::{Action, ActionState};

pub const UP: u16 = 0x1;
pub const DOWN: u16 = 0x2;
pub const LEFT: u16 = 0x4;
pub const RIGHT: u16 = 0x8;
/// Logical trigger n is `TRIGGER << n`.
pub const TRIGGER: u16 = 0x100;
pub const MAX_TRIGGERS: usize = 8;

/// Trigger 0: shot, 1: slow move, 3: weapon select, 7: pause.
pub const SHOT: u16 = TRIGGER;
pub const SLOW: u16 = TRIGGER << 1;
pub const WEAPON_SELECT: u16 = TRIGGER << 3;
pub const PAUSE: u16 = TRIGGER << 7;

/// The keys a keyboard trigger can be assigned to, in the order of the
/// original's table (0x45d1d8); also the default keyboard map.
pub const TRIGGER_KEYS: [Key; MAX_TRIGGERS] = [Key::Z, Key::X, Key::S, Key::D, Key::A, Key::W, Key::E, Key::F];
/// Their DirectInput codes (DIK_Z...), which the original's wf.ini holds.
const DIK_CODES: [u8; MAX_TRIGGERS] = [44, 45, 31, 32, 30, 17, 18, 33];

/// Marks a gamepad button in a trigger code.
pub const PAD_CODE: i32 = 0x80;

/// The ship's speed per tick (PlayerControl::OnMove): normal and slow.
const SHIP_SPEED: [f32; 2] = [7.0, 2.0];

/// What the pointer and drag quantizing needs: the ship, and the drag not
/// yet turned into moves.
#[derive(Clone, Copy, Debug, Default)]
pub struct Steer {
    /// The player's ship (arena units) when one is in play.
    pub ship: Option<[f32; 2]>,
    residual: [f32; 2],
    /// Touch without a ship (see [`menu_touch`]): the swipe not yet
    /// turned into steps, the finger's travel and ticks down.
    swipe: [f32; 2],
    travel: f32,
    touch_ticks: u32,
    was_touching: bool,
    /// In play, a second finger (see [`play_extras`]): its id, ticks down,
    /// travel and last place.
    second: Option<(u64, u32, f32, [f32; 2])>,
    /// The mouse wheel: its total last tick, the turn not yet spent and
    /// the ticks until it can select again.
    wheel: Option<f32>,
    wheel_turn: f32,
    wheel_wait: u32,
    /// How touch aims (`settings::TOUCH_AIMS`), set by the game each tick.
    pub aim: u8,
    /// The FIRE button (arena units), when it is on screen.
    pub fire_button: Option<[f32; 4]>,
    /// The FIRE button turned the touch shot off.
    pub fire_off: bool,
    /// The finger that went down on the FIRE button (ignored otherwise).
    button_finger: Option<u64>,
    /// The fingers down last tick (a new one is a touch down).
    last_ids: [u64; 4],
    last_count: usize,
    /// The steering finger's ticks down, travel and place (for its taps).
    touch: (u32, f32, [f32; 2]),
    /// After a tap of the steering finger: the ticks left for the next
    /// touch to make it a double tap, and where it was. The steering
    /// finger is then a double-tap-and-hold (the slow move of the 2ND
    /// FINGER aim).
    tap_window: u32,
    tap_at: [f32; 2],
    double_hold: bool,
    /// The steering finger's speed (arena units a tick, smoothed).
    speed: f32,
}

/// A second finger held this long (ticks) is the slow move (or the aim);
/// lifted sooner, having stayed put, it is a tap: the weapon select.
const SECOND_HOLD: u32 = 8;
/// After the wheel selects the weapon, it rests this many ticks (a
/// trackpad's scroll goes on long after the fingers lift).
const WHEEL_WAIT: u32 = 15;
/// A double tap: a tap (down at most `TAP_TICKS`, sliding less than
/// `TAP_TRAVEL`), then a touch within `DOUBLE_TAP` ticks of lifting and
/// `DOUBLE_TAP_REACH` arena units of it. Lifting a steering finger to put
/// it down elsewhere is none: it was down long, or slid.
const TAP_TICKS: u32 = 10;
const TAP_TRAVEL: f32 = 12.0;
const DOUBLE_TAP: u32 = 15;
const DOUBLE_TAP_REACH: f32 = 48.0;
/// The SLOW DRAG aim: a steering finger moving this fast (arena units a
/// tick, smoothed) is aiming, not shooting.
const AIM_SPEED: [f32; 2] = [0.4, 3.0];

/// In play, the triggers that touch and the mouse have no button for, and
/// the touch aim. `b` is the pad's bits so far; returns them changed.
///
/// - A turn of the wheel either way: the weapon select.
/// - A second finger, anywhere, tapped: the weapon select; held: the slow
///   move, or with the 2ND FINGER aim the shot held up (the cone turns as
///   the ship moves), the slow move then being the steering finger's
///   double-tap-and-hold.
/// - FIRE BUTTON aim: a finger down on the button turns the touch shot off
///   or on. SLOW DRAG aim: the steering finger moving slowly holds it up.
///
/// The shot is held up only where a finger alone holds it.
fn play_extras(a: &ActionState, steer: &mut Steer, mut b: u16) -> u16 {
    let total = a.raw.mouse.wheel;
    let turned = steer.wheel.map_or(0.0, |w| (total - w).abs());
    steer.wheel = Some(total);
    let fingers: Vec<(u64, [f32; 2])> = if a.touching { a.raw.fingers.iter().zip(&a.touches).map(|(f, &p)| (f.id, p)).collect() } else { Vec::new() };
    let (last_ids, last_count) = (steer.last_ids, steer.last_count);
    let is_new = |id: u64| !last_ids[..last_count].contains(&id);
    let new_ids: Vec<(u64, [f32; 2])> = fingers.iter().copied().filter(|&(id, _)| is_new(id)).collect();
    steer.last_count = fingers.len().min(4);
    for (i, (id, _)) in fingers.iter().take(4).enumerate() {
        steer.last_ids[i] = *id;
    }
    if steer.ship.is_none() {
        (steer.second, steer.wheel_turn, steer.wheel_wait, steer.button_finger, steer.double_hold, steer.speed) = (None, 0.0, 0, None, false, 0.0);
        (steer.tap_window, steer.touch) = (0, (0, 0.0, [0.0; 2]));
        return b;
    }
    if steer.wheel_wait > 0 {
        steer.wheel_wait -= 1;
        steer.wheel_turn = 0.0;
    } else {
        steer.wheel_turn += turned;
        if steer.wheel_turn >= 1.0 {
            b |= WEAPON_SELECT;
            (steer.wheel_turn, steer.wheel_wait) = (0.0, WHEEL_WAIT);
        }
    }
    let shot_by_touch = a.held_by_touch_only(Action::SHOT);
    // The FIRE button: a finger landing on it.
    if steer.aim == 0 {
        if let Some(r) = steer.fire_button
            && let Some(&(id, _)) = new_ids.iter().find(|(_, p)| p[0] >= r[0] && p[0] < r[2] && p[1] >= r[1] && p[1] < r[3])
        {
            steer.fire_off = !steer.fire_off;
            steer.button_finger = Some(id);
        }
    } else {
        steer.fire_off = false;
    }
    if steer.button_finger.is_some_and(|id| !fingers.iter().any(|f| f.0 == id)) {
        steer.button_finger = None;
    }
    let playing: Vec<(u64, [f32; 2])> = fingers.iter().copied().filter(|f| Some(f.0) != steer.button_finger).collect();
    // The steering finger (the first down, past one on the button), its
    // double tap and its speed.
    let primary_id = if a.primary.is_some() && a.primary == steer.button_finger { playing.first().map(|f| f.0) } else { a.primary };
    let primary = playing.iter().find(|f| Some(f.0) == primary_id);
    match primary {
        Some(&(id, p)) if is_new(id) => {
            let near = (p[0] - steer.tap_at[0]).abs() + (p[1] - steer.tap_at[1]).abs() < DOUBLE_TAP_REACH;
            steer.double_hold = steer.tap_window > 0 && near;
            steer.tap_window = 0;
            steer.touch = (1, 0.0, p);
        }
        Some(&(_, p)) => {
            let (ticks, travel, last) = steer.touch;
            steer.touch = (ticks + 1, travel + (p[0] - last[0]).abs() + (p[1] - last[1]).abs(), p);
        }
        None => {
            // The steering finger lifted: a tap opens the double tap window.
            let (ticks, travel, at) = steer.touch;
            if ticks > 0 {
                (steer.tap_window, steer.tap_at) = if ticks <= TAP_TICKS && travel < TAP_TRAVEL { (DOUBLE_TAP, at) } else { (0, at) };
            } else {
                steer.tap_window = steer.tap_window.saturating_sub(1);
            }
            steer.touch = (0, 0.0, at);
        }
    }
    if primary.is_none() {
        steer.double_hold = false;
        steer.speed = 0.0;
    } else {
        let d = (a.drag[0] * a.drag[0] + a.drag[1] * a.drag[1]).sqrt();
        steer.speed += (d - steer.speed) * 0.25;
    }
    let mut hold_shot = false;
    let other = playing.iter().copied().find(|f| Some(f.0) != primary_id);
    match (steer.second, other) {
        (Some((id, ticks, travel, last)), Some((now, p))) if now == id => {
            let moved = (p[0] - last[0]).abs() + (p[1] - last[1]).abs();
            steer.second = Some((id, ticks + 1, travel + moved, p));
            if ticks + 1 >= SECOND_HOLD {
                if steer.aim == 1 {
                    hold_shot = true;
                } else {
                    b |= SLOW;
                }
            }
        }
        (last, now) => {
            // Lifted soon and still (not just become the steering finger).
            if let Some((id, ticks, travel, _)) = last
                && ticks < SECOND_HOLD
                && travel < 12.0
                && primary_id != Some(id)
            {
                b |= WEAPON_SELECT;
            }
            steer.second = now.map(|(id, p)| (id, 1, 0.0, p));
        }
    }
    if steer.aim == 1 && steer.double_hold {
        b |= SLOW;
    }
    if steer.aim == 2 && primary.is_some() && (AIM_SPEED[0]..AIM_SPEED[1]).contains(&steer.speed) {
        hold_shot = true;
    }
    if steer.aim == 0 && steer.fire_off {
        hold_shot = true;
    }
    // Only the button finger down: no shot from it.
    if playing.is_empty() {
        hold_shot = true;
    }
    if hold_shot && shot_by_touch {
        b &= !SHOT;
    }
    b
}

/// A swipe this long (arena units) is one menu step.
const SWIPE_STEP: f32 = 48.0;

/// Touch where there is no ship (the title's menu, name entry): a vertical
/// swipe is a step up or down, and a short tap that stays put is the shot
/// (confirm), on release. A finger held down is not the shot here, so a
/// swipe never confirms. The options screen reads its taps itself.
fn menu_touch(a: &ActionState, steer: &mut Steer, mut b: u16) -> u16 {
    if steer.ship.is_some() {
        (steer.swipe, steer.travel, steer.touch_ticks, steer.was_touching) = ([0.0; 2], 0.0, 0, false);
        return b;
    }
    let fingers = !a.raw.fingers.is_empty();
    if fingers {
        b &= !SHOT;
        steer.swipe[0] += a.drag[0];
        steer.swipe[1] += a.drag[1];
        steer.travel += a.drag[0].abs() + a.drag[1].abs();
        steer.touch_ticks += 1;
        let [x, y] = steer.swipe;
        if y.abs() >= SWIPE_STEP && y.abs() > x.abs() {
            b |= if y < 0.0 { UP } else { DOWN };
            steer.swipe = [0.0; 2];
        }
    } else if steer.was_touching {
        if steer.touch_ticks < 30 && steer.travel < 12.0 {
            b |= SHOT;
        }
        (steer.swipe, steer.travel, steer.touch_ticks) = ([0.0; 2], 0.0, 0);
    }
    steer.was_touching = fingers;
    b
}

/// The eight-way direction bits of `v` (any length), or none when it is
/// shorter than `min`.
fn eight_way(v: [f32; 2], min: f32) -> u16 {
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if len <= min || len == 0.0 {
        return 0;
    }
    // sin(22.5 deg): the edge between a straight and a diagonal sector.
    const EDGE: f32 = 0.382_683_43;
    let (x, y) = (v[0] / len, v[1] / len);
    let mut b = 0;
    if x < -EDGE {
        b |= LEFT;
    } else if x > EDGE {
        b |= RIGHT;
    }
    if y < -EDGE {
        b |= UP;
    } else if y > EDGE {
        b |= DOWN;
    }
    b
}

/// The direction bits of the actions: the move vector, else the pointer
/// (the ship steers toward it, stopping within a step), else a touch drag
/// (spent a ship's step at a time).
pub fn quantize(a: &ActionState, steer: &mut Steer) -> u16 {
    let axis = eight_way(a.axis, 0.0);
    if axis != 0 {
        steer.residual = [0.0; 2];
        return axis;
    }
    let step = SHIP_SPEED[a.held(Action::SLOW) as usize];
    let Some(ship) = steer.ship else {
        steer.residual = [0.0; 2];
        return 0;
    };
    if let Some(p) = a.pointer {
        return eight_way([p[0] - ship[0], p[1] - ship[1]], step * 0.5);
    }
    steer.residual[0] += a.drag[0];
    steer.residual[1] += a.drag[1];
    let b = eight_way(steer.residual, step * 0.5);
    if b != 0 {
        let d = std::f32::consts::FRAC_1_SQRT_2;
        let diag = (b & (LEFT | RIGHT) != 0) && (b & (UP | DOWN) != 0);
        let k = if diag { step * d } else { step };
        let dx = if b & LEFT != 0 { -k } else if b & RIGHT != 0 { k } else { 0.0 };
        let dy = if b & UP != 0 { -k } else if b & DOWN != 0 { k } else { 0.0 };
        steer.residual = [steer.residual[0] - dx, steer.residual[1] - dy];
    }
    if !a.touching {
        steer.residual = [0.0; 2];
    }
    b
}

pub struct Pad {
    pub buttons: u16,
    pub pressed: u16,
    previous: u16,
    /// The keyboard key of each logical trigger, as its DirectInput code
    /// (trigger_map_). wf.ini can name any key; one with no key here (0,
    /// say) is a trigger without a key.
    key_codes: [u8; MAX_TRIGGERS],
    /// Gamepad button (index into `PadButton::TRIGGERS`) of each trigger.
    pub button_map: [u8; MAX_TRIGGERS],
    pub trigger_count: usize,
}

impl Default for Pad {
    fn default() -> Self {
        Pad {
            buttons: 0,
            pressed: 0,
            previous: 0,
            key_codes: DIK_CODES,
            button_map: [0, 1, 2, 3, 4, 5, 6, 7],
            trigger_count: MAX_TRIGGERS,
        }
    }
}

impl Pad {
    /// HLKeyboard::Poll (0x405c00) and HLJoystick::Poll (0x405ab0), now fed
    /// by the engine's actions: whatever device made them, they reduce to
    /// the original's eight directions and eight triggers, the bits a .rec
    /// stores. Analog and pointer input is quantized here, before the
    /// game sees it (see [`quantize`]).
    pub fn poll(&mut self, a: &ActionState, steer: &mut Steer) {
        let mut b = quantize(a, steer);
        for i in 0..self.trigger_count {
            if a.held(Action::Trigger(i as u8)) {
                b |= TRIGGER << i;
            }
        }
        let b = play_extras(a, steer, b);
        let b = menu_touch(a, steer, b);
        self.buttons = b;
        self.pressed = b & !self.previous;
        self.previous = b;
    }

    /// HLInpDev::trigger: the device code of trigger `index` (0 past the
    /// last). Keyboard keys are their index in `TRIGGER_KEYS`, -1 for any
    /// other; gamepad buttons are `PAD_CODE | button`.
    pub fn trigger(&self, index: usize) -> i32 {
        if index >= MAX_TRIGGERS {
            return 0;
        }
        DIK_CODES.iter().position(|&c| c == self.key_codes[index]).map_or(-1, |i| i as i32)
    }

    /// The keyboard key of each trigger.
    pub fn key_map(&self) -> [Option<Key>; MAX_TRIGGERS] {
        self.key_codes.map(Key::from_dik)
    }

    /// The name of trigger `index`'s key, as the options and the guide
    /// show it.
    pub fn key_name(&self, index: usize) -> String {
        self.key_map()[index].map_or("NONE".into(), |k| k.name().to_uppercase())
    }

    /// HLInpDev::set_trigger.
    pub fn set_trigger(&mut self, index: usize, code: i32) {
        if index >= MAX_TRIGGERS {
            return;
        }
        if code & PAD_CODE != 0 {
            self.button_map[index] = (code & 0x7f) as u8;
        } else if let Some(&c) = DIK_CODES.get(code as usize) {
            self.key_codes[index] = c;
        }
    }

    /// The original's keys.
    pub fn reset_keys(&mut self) {
        self.key_codes = DIK_CODES;
    }

    /// GetPressed: the code of a trigger key or button held now, if any.
    pub fn get_pressed(&self, raw: &RawInput) -> Option<i32> {
        if let Some(i) = TRIGGER_KEYS.iter().position(|&k| raw.key(k)) {
            return Some(i as i32);
        }
        for g in &raw.gamepads {
            if let Some(b) = PadButton::TRIGGERS.iter().position(|&b| g.held(b)) {
                return Some(PAD_CODE | b as i32);
            }
        }
        None
    }

    /// The trigger maps as the profile keeps them ("%d %d ..."), for the
    /// keyboard (as DirectInput codes, the original's own entry) and the
    /// gamepads.
    pub fn trigger_maps(&self) -> (String, String) {
        let keys: Vec<String> = self.key_codes.iter().map(|c| c.to_string()).collect();
        let buttons: Vec<String> = self.button_map.iter().map(|b| b.to_string()).collect();
        (keys.join(" "), buttons.join(" "))
    }

    /// HLInpDev::LoadTriggerMap: reads the maps written by `trigger_maps`
    /// or by the original. WF+ up to 1.2.0 wrote the keys as indices into
    /// `TRIGGER_KEYS`; a map of only those is still read as such.
    pub fn set_trigger_maps(&mut self, keys: &str, buttons: &str) {
        // Like sscanf's "%d %d ...": up to the first thing that is no
        // number. The original keeps a code's low byte.
        let codes: Vec<u8> = scan_ints(keys.as_bytes()).take(MAX_TRIGGERS).map(|c| c as u8).collect();
        let indices = codes.iter().all(|&c| (c as usize) < MAX_TRIGGERS);
        for (i, &c) in codes.iter().enumerate() {
            self.key_codes[i] = if indices { DIK_CODES[c as usize] } else { c };
        }
        for (i, v) in buttons.split_whitespace().take(MAX_TRIGGERS).enumerate() {
            if let Ok(b) = v.parse::<u8>()
                && (b as usize) < PadButton::TRIGGERS.len() {
                    self.button_map[i] = b;
                }
        }
    }

    /// The pad as a replay would feed it.
    pub fn set(&mut self, buttons: u16) {
        self.buttons = buttons;
        self.pressed = buttons & !self.previous;
        self.previous = buttons;
    }
}

/// The game's input (one pad, as WinMain sets it up).
#[derive(Default)]
pub struct Input {
    pub pads: [Pad; 1],
    /// Escape and F12 (the system keys), pressed this frame.
    pub quit_pressed: bool,
    pub reset_pressed: bool,
    /// Buttons of pad 0 that stop and restart the time (HLInput's
    /// time_stop_mask_).
    pub time_stop_mask: u16,
    /// The devices as polled last, for GetPressed.
    pub raw: RawInput,
    held_quit: bool,
    held_reset: bool,
    /// The pointer and drag quantizing (not game state: a .rec keeps only
    /// the bits it makes).
    pub steer: Steer,
}

impl Input {
    /// Reads this tick's actions (the window must be active; see
    /// InputTask::IsProtected).
    pub fn poll(&mut self, a: &ActionState) {
        for pad in &mut self.pads {
            pad.poll(a, &mut self.steer);
        }
        let raw = &a.raw;
        let quit = a.held(Action::Quit);
        let reset = a.held(Action::Reset);
        self.quit_pressed = quit && !self.held_quit;
        self.reset_pressed = reset && !self.held_reset;
        self.held_quit = quit;
        self.held_reset = reset;
        self.raw = raw.clone();
    }

    /// Escape and F12 count for one tick, also when the next is not polled
    /// (the window lost the focus).
    pub fn release_system_keys(&mut self) {
        self.quit_pressed = false;
        self.reset_pressed = false;
    }

    /// GetPressed of pad 0.
    pub fn get_pressed(&self) -> Option<i32> {
        self.pads[0].get_pressed(&self.raw)
    }

    pub fn pad(&self, i: usize) -> &Pad {
        &self.pads[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Finger;

    /// wf.ini's Keyboard entry is the original's: DirectInput codes.
    #[test]
    fn keyboard_map_is_the_originals() {
        let load = |keys: &str| {
            let mut p = Pad::default();
            p.set_trigger_maps(keys, "");
            p
        };
        assert_eq!(Pad::default().trigger_maps().0, "44 45 31 32 30 17 18 33");
        // The original with shot on X and slow on Z.
        let mut p = load("45 44 31 32 30 17 18 33");
        assert_eq!(p.key_map()[..3], [Some(Key::X), Some(Key::Z), Some(Key::S)]);
        assert_eq!(p.trigger_maps().0, "45 44 31 32 30 17 18 33");
        // The same, as WF+ 1.2.0 wrote it.
        assert_eq!(load("1 0 2 3 4 5 6 7").key_map(), p.key_map());
        // Any other key by its code, 0 (or a code without a key) for none.
        p = load("57 29 31 0 30 17 18 255");
        assert_eq!(p.key_map()[..4], [Some(Key::Space), Some(Key::LeftCtrl), Some(Key::S), None]);
        assert_eq!((p.key_name(0), p.key_name(3), p.trigger(0)), ("SPACE".into(), "NONE".into(), -1));
        assert_eq!(p.trigger_maps().0, "57 29 31 0 30 17 18 255");
        p.set_trigger(0, 7);
        assert_eq!(p.trigger_maps().0, "33 29 31 0 30 17 18 255");
        // Read as the original's sscanf does, one byte of each code.
        assert_eq!(load("300 45,44 31").key_map()[..3], [Some(Key::Z), Some(Key::X), Some(Key::S)]);
    }

    /// The keys that can be assigned in the options are the original's.
    #[test]
    fn trigger_keys_have_their_codes() {
        assert_eq!(DIK_CODES.map(Key::from_dik), TRIGGER_KEYS.map(Some));
    }

    fn touch(at: Option<[f32; 2]>, drag: [f32; 2]) -> ActionState {
        let mut a = ActionState::default();
        (a.drag, a.touching) = (drag, at.is_some());
        if let Some(pos) = at {
            a.raw.fingers.push(Finger { id: 1, pos });
        }
        a
    }

    /// Fingers (id, place) down this tick, the first one steering (and
    /// shooting, as the Touch binding does).
    fn fingers(f: &[(u64, [f32; 2])]) -> ActionState {
        let mut a = ActionState::default();
        a.touching = !f.is_empty();
        a.primary = f.first().map(|f| f.0);
        for &(id, pos) in f {
            a.raw.fingers.push(Finger { id, pos: [0.5; 2] });
            a.touches.push(pos);
        }
        if a.touching {
            a.hold_by_touch(Action::SHOT);
        }
        a
    }

    fn playing(aim: u8) -> Steer {
        Steer { ship: Some([320.0, 400.0]), aim, ..Default::default() }
    }

    /// The bits `play_extras` makes of the pad's `b` (the touch shot when
    /// a finger is down).
    fn run(a: &ActionState, steer: &mut Steer) -> u16 {
        let b = if a.touching { SHOT } else { 0 };
        play_extras(a, steer, b)
    }

    const ONE: [(u64, [f32; 2]); 1] = [(1, [100.0, 100.0])];
    const TWO: [(u64, [f32; 2]); 2] = [(1, [100.0, 100.0]), (2, [300.0, 200.0])];

    #[test]
    fn second_finger_holds_slow_and_taps_weapon() {
        let mut steer = playing(0);
        let (one, two) = (fingers(&ONE), fingers(&TWO));
        assert_eq!(run(&one, &mut steer), SHOT);
        // A quick tap: nothing while down, the weapon select on release.
        for _ in 0..3 {
            assert_eq!(run(&two, &mut steer), SHOT);
        }
        assert_eq!(run(&one, &mut steer), SHOT | WEAPON_SELECT);
        assert_eq!(run(&one, &mut steer), SHOT);
        // Held: the slow move from SECOND_HOLD ticks on, no select on release.
        let held: Vec<u16> = (0..SECOND_HOLD + 2).map(|_| run(&two, &mut steer)).collect();
        assert!(held[..SECOND_HOLD as usize - 1].iter().all(|&b| b == SHOT));
        assert!(held[SECOND_HOLD as usize..].iter().all(|&b| b == SHOT | SLOW));
        assert_eq!(run(&one, &mut steer), SHOT);
        // A tap that slides is not a select.
        run(&two, &mut steer);
        run(&fingers(&[(1, [100.0, 100.0]), (2, [340.0, 200.0])]), &mut steer);
        assert_eq!(run(&one, &mut steer), SHOT);
        // The steering finger lifts and the other takes over: not a select.
        run(&two, &mut steer);
        assert_eq!(run(&fingers(&[(2, [300.0, 200.0])]), &mut steer), SHOT);
    }

    #[test]
    fn fire_button_turns_the_touch_shot_off_and_on() {
        let mut steer = playing(0);
        steer.fire_button = Some([500.0, 400.0, 600.0, 440.0]);
        let one = fingers(&ONE);
        let on_button = fingers(&[(1, [100.0, 100.0]), (3, [550.0, 420.0])]);
        assert_eq!(run(&one, &mut steer), SHOT);
        // A finger lands on the button: off, and it is no second finger.
        for _ in 0..SECOND_HOLD + 2 {
            assert_eq!(run(&on_button, &mut steer), 0);
        }
        assert_eq!(run(&one, &mut steer), 0);
        // A shot that is not the finger's alone (a key's) still shoots.
        let mut k = ActionState::default();
        k.touching = true;
        k.primary = Some(1);
        k.raw.fingers.push(Finger { id: 1, pos: [0.5; 2] });
        k.touches.push([100.0, 100.0]);
        assert_eq!(play_extras(&k, &mut steer, SHOT), SHOT);
        // Tapped again: on.
        run(&on_button, &mut steer);
        assert_eq!(run(&one, &mut steer), SHOT);
        // A first finger on the button alone does not shoot.
        assert_eq!(run(&fingers(&[(4, [550.0, 420.0])]), &mut steer), 0);
    }

    #[test]
    fn second_finger_aim_holds_the_shot_and_double_tap_is_slow() {
        let mut steer = playing(1);
        let (one, two) = (fingers(&ONE), fingers(&TWO));
        run(&one, &mut steer);
        let held: Vec<u16> = (0..SECOND_HOLD + 2).map(|_| run(&two, &mut steer)).collect();
        assert!(held[SECOND_HOLD as usize..].iter().all(|&b| b == 0));
        assert_eq!(run(&one, &mut steer), SHOT);
        let none = fingers(&[]);
        // Lifted after steering a while, and down again at once (moving
        // the finger): no slow move.
        run(&none, &mut steer);
        assert_eq!(run(&one, &mut steer), SHOT);
        for _ in 0..TAP_TICKS {
            run(&one, &mut steer);
        }
        // A tap, and down again soon at the same place: the slow move while
        // it stays down.
        run(&none, &mut steer);
        run(&none, &mut steer);
        assert_eq!(run(&one, &mut steer), SHOT);
        run(&none, &mut steer);
        assert_eq!(run(&one, &mut steer), SHOT | SLOW);
        assert_eq!(run(&one, &mut steer), SHOT | SLOW);
        run(&none, &mut steer);
        // A tap, then down again late, or far away: no slow move.
        run(&one, &mut steer);
        for _ in 0..=DOUBLE_TAP {
            run(&none, &mut steer);
        }
        assert_eq!(run(&one, &mut steer), SHOT);
        run(&none, &mut steer);
        assert_eq!(run(&fingers(&[(1, [300.0, 100.0])]), &mut steer), SHOT);
    }

    #[test]
    fn slow_drag_aims() {
        let mut steer = playing(2);
        let mut one = fingers(&ONE);
        assert_eq!(run(&one, &mut steer), SHOT);
        // A slow drag: the shot held up once the speed settles.
        one.drag = [1.0, 0.5];
        let b: Vec<u16> = (0..20).map(|_| run(&one, &mut steer)).collect();
        assert_eq!(*b.last().unwrap(), 0);
        // A fast one (dodging): shooting.
        one.drag = [12.0, 0.0];
        let b: Vec<u16> = (0..20).map(|_| run(&one, &mut steer)).collect();
        assert_eq!(*b.last().unwrap(), SHOT);
        // Still: shooting.
        one.drag = [0.0, 0.0];
        let b: Vec<u16> = (0..20).map(|_| run(&one, &mut steer)).collect();
        assert_eq!(*b.last().unwrap(), SHOT);
    }

    #[test]
    fn wheel_selects_the_weapon_once_per_turn() {
        let mut steer = playing(0);
        let wheel = |w: f32| {
            let mut a = ActionState::default();
            a.raw.mouse.wheel = w;
            a
        };
        assert_eq!(run(&wheel(5.0), &mut steer), 0);
        assert_eq!(run(&wheel(5.5), &mut steer), 0);
        assert_eq!(run(&wheel(4.5), &mut steer), WEAPON_SELECT);
        // A trackpad's long scroll: one select, then a rest.
        let after: Vec<u16> = (0..WHEEL_WAIT).map(|i| run(&wheel(5.0 + i as f32), &mut steer)).collect();
        assert!(after.iter().all(|&b| b == 0));
        assert_eq!(run(&wheel(30.0), &mut steer), WEAPON_SELECT);
        // No ship (the menus have their own wheel): nothing.
        steer.ship = None;
        assert_eq!(run(&wheel(40.0), &mut steer), 0);
    }

    #[test]
    fn menu_tap_confirms_on_release_and_swipe_steps() {
        let mut steer = Steer::default();
        // A finger held down is not the shot in a menu.
        assert_eq!(menu_touch(&touch(Some([0.5; 2]), [0.0; 2]), &mut steer, SHOT), 0);
        // Released soon and still: the shot, once.
        assert_eq!(menu_touch(&touch(None, [0.0; 2]), &mut steer, 0), SHOT);
        assert_eq!(menu_touch(&touch(None, [0.0; 2]), &mut steer, 0), 0);
        // A swipe down: one step, then no shot on release.
        assert_eq!(menu_touch(&touch(Some([0.5; 2]), [0.0, 30.0]), &mut steer, 0), 0);
        assert_eq!(menu_touch(&touch(Some([0.5; 2]), [0.0, 30.0]), &mut steer, 0), DOWN);
        assert_eq!(menu_touch(&touch(None, [0.0; 2]), &mut steer, 0), 0);
        // With a ship, touch is play: nothing changes.
        steer.ship = Some([320.0, 400.0]);
        assert_eq!(menu_touch(&touch(Some([0.5; 2]), [0.0, 99.0]), &mut steer, SHOT), SHOT);
    }
}
