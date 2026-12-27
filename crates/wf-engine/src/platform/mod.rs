//! The platform seam. Everything the game needs from the operating system
//! comes through these types: a window to present into, the keys and
//! gamepad buttons held this frame, and an audio device that pulls from the
//! game's mixer. The SDL3 implementation is in `sdl`; game code never sees
//! SDL types.

#[cfg(not(target_arch = "wasm32"))]
pub mod sdl;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// Whether the system's language is Japanese: as the original asks Windows,
/// the browser's language, else the locale variables or what SDL knows.
#[cfg(windows)]
pub fn system_is_japanese() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        safe fn GetUserDefaultLangID() -> u16;
    }
    GetUserDefaultLangID() == 0x411
}

#[cfg(target_arch = "wasm32")]
pub fn system_is_japanese() -> bool {
    web_sys::window().and_then(|w| w.navigator().language()).is_some_and(|l| is_japanese(&l))
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
pub fn system_is_japanese() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .or_else(sdl::language)
        .is_some_and(|l| is_japanese(&l))
}

/// "ja", "ja-JP" or "ja_JP.UTF-8".
#[cfg(any(not(windows), test))]
fn is_japanese(locale: &str) -> bool {
    locale.split(['-', '_', '.']).next().is_some_and(|l| l.eq_ignore_ascii_case("ja"))
}

/// The display's refresh rate (Hz, f32 bits; 0 = unknown): on Android the
/// panel's highest, set by the activity (it picks that display mode); on
/// the desktop the window's display's desktop mode, at start-up and when
/// the window moves to another display. The options offer it as an FPS
/// cap (MAX).
static MAX_REFRESH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_max_refresh(hz: f32) {
    if hz.is_finite() && hz > 0.0 {
        MAX_REFRESH.store(hz.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// The panel's highest refresh rate, when known.
pub fn max_refresh() -> Option<f32> {
    let hz = f32::from_bits(MAX_REFRESH.load(std::sync::atomic::Ordering::Relaxed));
    (hz > 0.0).then_some(hz)
}

/// The window's display's resolution in pixels (width << 32 | height; 0 =
/// unknown): set by the SDL platform at start-up and when the window moves
/// to another display. Borderless and fullscreen windows take this size.
static DISPLAY_SIZE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_display_size(width: u32, height: u32) {
    if width > 0 && height > 0 {
        DISPLAY_SIZE.store((width as u64) << 32 | height as u64, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The window's display's resolution, when known.
pub fn display_size() -> Option<(u32, u32)> {
    let v = DISPLAY_SIZE.load(std::sync::atomic::Ordering::Relaxed);
    (v != 0).then_some(((v >> 32) as u32, v as u32))
}

/// The window's display's modes, as sizes in pixels, largest first and
/// each size once (SDL lists a size again for each refresh rate): set with
/// the display size. Empty when unknown (no window, or the platform has no
/// list).
static DISPLAY_MODES: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

pub fn set_display_modes(mut modes: Vec<(u32, u32)>) {
    modes.retain(|&(w, h)| w > 0 && h > 0);
    modes.sort_by_key(|&(w, h)| std::cmp::Reverse((w * h, w)));
    modes.dedup();
    *DISPLAY_MODES.lock().unwrap_or_else(|e| e.into_inner()) = modes;
}

/// The window's display's modes (see `set_display_modes`).
pub fn display_modes() -> Vec<(u32, u32)> {
    DISPLAY_MODES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Reads a whole file. On Android a relative path reads from the APK's
/// assets (through SDL's IO), so the bundled data.bin needs no unpacking.
pub fn read_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    #[cfg(target_os = "android")]
    return android::read_file(path);
    #[cfg(target_arch = "wasm32")]
    return web::read_file(path);
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    std::fs::read(path)
}

/// Opens `url` in the system's browser (a new tab in the browser build).
pub fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    return web::open_url(url);
    #[cfg(not(target_arch = "wasm32"))]
    sdl::open_url(url)
}

/// The platform's file dialog is showing (none in the browser build: the
/// page has its own file input).
pub fn file_dialog_open() -> bool {
    #[cfg(target_arch = "wasm32")]
    return false;
    #[cfg(not(target_arch = "wasm32"))]
    sdl::Platform::file_dialog_open()
}

/// What the platform lets the game change about its display. The options
/// screen offers only these (the rest of its rows are omitted).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Windowed, borderless and fullscreen can be switched.
    pub window_mode: bool,
    /// The window can be given a size (the options' RESOLUTION).
    pub window_size: bool,
    /// The display's own mode (its resolution or rate) can be switched.
    pub display_modes: bool,
}

impl Capabilities {
    /// A desktop: a window in any mode and size.
    pub const DESKTOP: Self = Capabilities { window_mode: true, window_size: true, display_modes: true };
    /// A phone or tablet: the game has the whole panel, in the panel's mode.
    pub const MOBILE: Self = Capabilities { window_mode: false, window_size: false, display_modes: false };

    /// By name: "desktop", or "android" / "mobile".
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "desktop" => Some(Self::DESKTOP),
            "android" | "mobile" | "ios" => Some(Self::MOBILE),
            _ => None,
        }
    }

    /// Resets what these capabilities do not let change to the defaults,
    /// so stale wf-plus.ini values (a window mode or size written on another
    /// platform) are not used.
    pub fn mask(&self, d: &mut crate::config::DisplayConfig) {
        let default = crate::config::DisplayConfig::default();
        if !self.window_mode {
            d.mode = default.mode;
        }
        if !self.window_size {
            (d.width, d.height) = (default.width, default.height);
        }
    }
}

/// This platform's display capabilities: Android and iOS give the game the
/// whole panel, and so does the browser (the page's canvas, its Escape a
/// phone's Back); desktops allow everything.
pub const fn capabilities() -> Capabilities {
    if cfg!(any(target_os = "android", target_os = "ios", target_arch = "wasm32")) { Capabilities::MOBILE } else { Capabilities::DESKTOP }
}

impl Default for Capabilities {
    fn default() -> Self {
        capabilities()
    }
}

/// Makes [`Key`] from its rows: the key, its name in bindings, and its
/// DirectInput code (DIK_...), which the original's wf.ini holds.
macro_rules! keys {
    ($($key:ident $name:literal $code:literal,)*) => {
        /// The keys the game reads: the menus' and the original's defaults
        /// first, then the others a hand-edited wf.ini can name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Key {
            $($key,)*
        }

        impl Key {
            pub const ALL: &[Key] = &[$(Key::$key,)*];
            pub const COUNT: usize = Key::ALL.len();

            /// Its name in bindings ("z", "up", "kp8", "esc").
            pub fn name(self) -> &'static str {
                match self {
                    $(Key::$key => $name,)*
                }
            }

            /// The key of a DirectInput code, if it has one.
            pub fn from_dik(code: u8) -> Option<Key> {
                match code {
                    $($code => Some(Key::$key),)*
                    _ => None,
                }
            }
        }
    };
}

keys! {
    Up "up" 200,
    Down "down" 208,
    Left "left" 203,
    Right "right" 205,
    Numpad1 "kp1" 79,
    Numpad2 "kp2" 80,
    Numpad3 "kp3" 81,
    Numpad4 "kp4" 75,
    Numpad6 "kp6" 77,
    Numpad7 "kp7" 71,
    Numpad8 "kp8" 72,
    Numpad9 "kp9" 73,
    Z "z" 44,
    X "x" 45,
    S "s" 31,
    D "d" 32,
    A "a" 30,
    W "w" 17,
    E "e" 18,
    F "f" 33,
    Escape "esc" 1,
    F12 "f12" 88,
    Return "return" 28,
    Space "space" 57,
    Q "q" 16,
    PageUp "pageup" 201,
    PageDown "pagedown" 209,
    Digit1 "1" 2,
    Digit2 "2" 3,
    Digit3 "3" 4,
    Digit4 "4" 5,
    Digit5 "5" 6,
    Digit6 "6" 7,
    Digit7 "7" 8,
    Digit8 "8" 9,
    Digit9 "9" 10,
    Digit0 "0" 11,
    Minus "minus" 12,
    Equals "equals" 13,
    Backspace "backspace" 14,
    Tab "tab" 15,
    R "r" 19,
    T "t" 20,
    Y "y" 21,
    U "u" 22,
    I "i" 23,
    O "o" 24,
    P "p" 25,
    LeftBracket "leftbracket" 26,
    RightBracket "rightbracket" 27,
    LeftCtrl "leftctrl" 29,
    G "g" 34,
    H "h" 35,
    J "j" 36,
    K "k" 37,
    L "l" 38,
    Semicolon "semicolon" 39,
    Apostrophe "apostrophe" 40,
    Grave "grave" 41,
    LeftShift "leftshift" 42,
    Backslash "backslash" 43,
    C "c" 46,
    V "v" 47,
    B "b" 48,
    N "n" 49,
    M "m" 50,
    Comma "comma" 51,
    Period "period" 52,
    Slash "slash" 53,
    RightShift "rightshift" 54,
    NumpadMultiply "kpmultiply" 55,
    LeftAlt "leftalt" 56,
    CapsLock "capslock" 58,
    F1 "f1" 59,
    F2 "f2" 60,
    F3 "f3" 61,
    F4 "f4" 62,
    F5 "f5" 63,
    F6 "f6" 64,
    F7 "f7" 65,
    F8 "f8" 66,
    F9 "f9" 67,
    F10 "f10" 68,
    NumLock "numlock" 69,
    ScrollLock "scrolllock" 70,
    NumpadMinus "kpminus" 74,
    Numpad5 "kp5" 76,
    NumpadPlus "kpplus" 78,
    Numpad0 "kp0" 82,
    NumpadPeriod "kpperiod" 83,
    NonUsBackslash "nonusbackslash" 86,
    F11 "f11" 87,
    F13 "f13" 100,
    F14 "f14" 101,
    F15 "f15" 102,
    Kana "kana" 112,
    Ro "ro" 115,
    Convert "convert" 121,
    NoConvert "noconvert" 123,
    Yen "yen" 125,
    NumpadEnter "kpenter" 156,
    RightCtrl "rightctrl" 157,
    NumpadDivide "kpdivide" 181,
    PrintScreen "printscreen" 183,
    RightAlt "rightalt" 184,
    Pause "pause" 197,
    Home "home" 199,
    End "end" 207,
    Insert "insert" 210,
    Delete "delete" 211,
    LeftWin "leftwin" 219,
    RightWin "rightwin" 220,
    Menu "menu" 221,
}

impl Key {
    /// A key by its name in bindings (see [`Key::name`]).
    pub fn parse(s: &str) -> Option<Key> {
        match s {
            "escape" => Some(Key::Escape),
            "enter" => Some(Key::Return),
            _ => Key::ALL.iter().copied().find(|k| k.name() == s),
        }
    }
}

/// Whether each key is held, by `Key as usize`.
#[derive(Clone, Debug)]
pub struct Keys([bool; Key::COUNT]);

impl Default for Keys {
    fn default() -> Self {
        Keys([false; Key::COUNT])
    }
}

impl std::ops::Index<usize> for Keys {
    type Output = bool;
    fn index(&self, i: usize) -> &bool {
        &self.0[i]
    }
}

impl std::ops::IndexMut<usize> for Keys {
    fn index_mut(&mut self, i: usize) -> &mut bool {
        &mut self.0[i]
    }
}

/// Gamepad buttons, in the SDL standard (Xbox-style) layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    Back,
    Start,
    LeftStick,
    RightStick,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    /// The analog triggers, held past half way.
    LeftTrigger,
    RightTrigger,
}

impl PadButton {
    pub const COUNT: usize = PadButton::RightTrigger as usize + 1;

    /// A button by its name in bindings ("south", "start", "dpup").
    pub fn parse(s: &str) -> Option<PadButton> {
        Some(match s {
            "south" | "a" => PadButton::South,
            "east" | "b" => PadButton::East,
            "west" | "x" => PadButton::West,
            "north" | "y" => PadButton::North,
            "lb" | "leftshoulder" => PadButton::LeftShoulder,
            "rb" | "rightshoulder" => PadButton::RightShoulder,
            "back" | "select" => PadButton::Back,
            "start" => PadButton::Start,
            "ls" | "leftstick" => PadButton::LeftStick,
            "rs" | "rightstick" => PadButton::RightStick,
            "dpup" => PadButton::DpadUp,
            "dpdown" => PadButton::DpadDown,
            "dpleft" => PadButton::DpadLeft,
            "dpright" => PadButton::DpadRight,
            "lt" | "lefttrigger" => PadButton::LeftTrigger,
            "rt" | "righttrigger" => PadButton::RightTrigger,
            _ => return None,
        })
    }
    /// The button's name in bindings and on screen (upper-cased): the
    /// Xbox layout's.
    pub fn name(self) -> &'static str {
        match self {
            PadButton::South => "a",
            PadButton::East => "b",
            PadButton::West => "x",
            PadButton::North => "y",
            PadButton::LeftShoulder => "lb",
            PadButton::RightShoulder => "rb",
            PadButton::Back => "back",
            PadButton::Start => "start",
            PadButton::LeftStick => "ls",
            PadButton::RightStick => "rs",
            PadButton::DpadUp => "dpup",
            PadButton::DpadDown => "dpdown",
            PadButton::DpadLeft => "dpleft",
            PadButton::DpadRight => "dpright",
            PadButton::LeftTrigger => "lt",
            PadButton::RightTrigger => "rt",
        }
    }

    /// The button's name on a `style` gamepad, as the options and the
    /// prompts show it.
    pub fn label(self, style: PadStyle) -> &'static str {
        use PadButton::*;
        match (style, self) {
            (PadStyle::PlayStation, South) => "CROSS",
            (PadStyle::PlayStation, East) => "CIRCLE",
            (PadStyle::PlayStation, West) => "SQUARE",
            (PadStyle::PlayStation, North) => "TRIANGLE",
            (PadStyle::PlayStation, LeftShoulder) => "L1",
            (PadStyle::PlayStation, RightShoulder) => "R1",
            (PadStyle::PlayStation, LeftTrigger) => "L2",
            (PadStyle::PlayStation, RightTrigger) => "R2",
            (PadStyle::PlayStation, LeftStick) => "L3",
            (PadStyle::PlayStation, RightStick) => "R3",
            (PadStyle::PlayStation, Back) => "SHARE",
            (PadStyle::PlayStation, Start) => "OPTIONS",
            (PadStyle::Nintendo, South) => "B",
            (PadStyle::Nintendo, East) => "A",
            (PadStyle::Nintendo, West) => "Y",
            (PadStyle::Nintendo, North) => "X",
            (PadStyle::Nintendo, LeftShoulder) => "L",
            (PadStyle::Nintendo, RightShoulder) => "R",
            (PadStyle::Nintendo, LeftTrigger) => "ZL",
            (PadStyle::Nintendo, RightTrigger) => "ZR",
            (PadStyle::Nintendo, Back) => "-",
            (PadStyle::Nintendo, Start) => "+",
            (PadStyle::SteamDeck, LeftShoulder) => "L1",
            (PadStyle::SteamDeck, RightShoulder) => "R1",
            (PadStyle::SteamDeck, LeftTrigger) => "L2",
            (PadStyle::SteamDeck, RightTrigger) => "R2",
            (PadStyle::SteamDeck, LeftStick) => "L3",
            (PadStyle::SteamDeck, RightStick) => "R3",
            (PadStyle::SteamDeck, Back) => "VIEW",
            (PadStyle::SteamDeck, Start) => "MENU",
            (PadStyle::Generic, South) => "BOTTOM",
            (PadStyle::Generic, East) => "RIGHT",
            (PadStyle::Generic, West) => "LEFT",
            (PadStyle::Generic, North) => "TOP",
            (PadStyle::Generic, LeftShoulder) => "L1",
            (PadStyle::Generic, RightShoulder) => "R1",
            (PadStyle::Generic, LeftTrigger) => "L2",
            (PadStyle::Generic, RightTrigger) => "R2",
            (PadStyle::Generic, LeftStick) => "L3",
            (PadStyle::Generic, RightStick) => "R3",
            (PadStyle::Generic, Back) => "SELECT",
            (_, South) => "A",
            (_, East) => "B",
            (_, West) => "X",
            (_, North) => "Y",
            (_, LeftShoulder) => "LB",
            (_, RightShoulder) => "RB",
            (_, LeftTrigger) => "LT",
            (_, RightTrigger) => "RT",
            (_, LeftStick) => "LS",
            (_, RightStick) => "RS",
            (_, Back) => "BACK",
            (_, Start) => "START",
            (_, DpadUp) => "UP",
            (_, DpadDown) => "DOWN",
            (_, DpadLeft) => "LEFT",
            (_, DpadRight) => "RIGHT",
        }
    }

    /// The buttons a game action can be bound to (not the menus' D-pad,
    /// START or BACK).
    pub const BINDABLE: [PadButton; 10] = [
        PadButton::South,
        PadButton::East,
        PadButton::West,
        PadButton::North,
        PadButton::LeftShoulder,
        PadButton::RightShoulder,
        PadButton::LeftTrigger,
        PadButton::RightTrigger,
        PadButton::LeftStick,
        PadButton::RightStick,
    ];

    /// The buttons a trigger map indexes (physical button n), in order.
    pub const TRIGGERS: [PadButton; 10] = [
        PadButton::South,
        PadButton::East,
        PadButton::West,
        PadButton::North,
        PadButton::LeftShoulder,
        PadButton::RightShoulder,
        PadButton::Back,
        PadButton::Start,
        PadButton::LeftStick,
        PadButton::RightStick,
    ];
}

/// One gamepad's state.
#[derive(Clone, Copy, Debug, Default)]
pub struct GamepadState {
    pub buttons: u32,
    /// Left stick, -1..1, y down.
    pub stick: [f32; 2],
    /// The first finger on the first touchpad (DualSense and the like):
    /// 0..1, y down, when touching.
    pub touchpad: Option<[f32; 2]>,
}

/// The mouse: where it is (window pixels) and the buttons held (bit 0
/// left, 1 middle, 2 right, 3 back (X1), 4 forward (X2)).
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseState {
    pub pos: [f32; 2],
    pub buttons: u32,
    /// Inside the window.
    pub inside: bool,
    /// The wheel's travel since the start, in notches (up is positive):
    /// a running total, so any tick can tell how far it moved.
    pub wheel: f32,
}

/// A finger on a touch screen: 0..1 of the window, y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finger {
    pub id: u64,
    pub pos: [f32; 2],
}

/// A kind of input device, for the last-used switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Keyboard,
    Mouse,
    Gamepad,
    Touch,
}

impl GamepadState {
    pub fn held(&self, b: PadButton) -> bool {
        self.buttons & (1 << b as u32) != 0
    }
}

/// What the player holds this frame.
#[derive(Clone, Debug, Default)]
pub struct RawInput {
    pub keys: Keys,
    pub gamepads: Vec<GamepadState>,
    pub mouse: MouseState,
    pub fingers: Vec<Finger>,
    /// The device the player used last (a key or button pressed, the
    /// mouse moved or clicked, a finger down, a stick pushed).
    pub last_device: Device,
    /// The kind of the gamepad used last, for its buttons' names.
    pub pad_style: PadStyle,
    /// The window's size in pixels, for pointer positions.
    pub window: (u32, u32),
}

/// A family of gamepads, whose buttons have their own names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadStyle {
    /// A gamepad of no known family: the buttons by place.
    Generic,
    /// Xbox (and the many that pass for one): A B X Y, LB LT. Also the
    /// names before any gamepad is seen.
    #[default]
    Xbox,
    /// The Steam Deck: A B X Y, L1 L2, VIEW and MENU.
    SteamDeck,
    /// DualShock and DualSense: CROSS CIRCLE SQUARE TRIANGLE, L1 L2.
    PlayStation,
    /// Switch: B A Y X at the south, east, west and north, L ZL.
    Nintendo,
}

impl RawInput {
    pub fn key(&self, k: Key) -> bool {
        self.keys[k as usize]
    }
}

/// Window and application events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Quit,
    /// The window lost or got the focus.
    Focus(bool),
    /// The window was minimised or restored (desktop).
    Minimized(bool),
    /// The drawable size changed.
    Resized(u32, u32),
    /// The app is going to the background (mobile): its window surface is
    /// about to go away. Rendering must stop until [`Event::Foreground`].
    Background,
    /// The app is back in the foreground with a new window surface.
    Foreground,
}

#[cfg(test)]
mod tests {
    #[test]
    fn japanese_locales() {
        for l in ["ja", "ja-JP", "ja_JP.UTF-8", "JA"] {
            assert!(super::is_japanese(l), "{l}");
        }
        for l in ["", "en-US", "C.UTF-8", "jav"] {
            assert!(!super::is_japanese(l), "{l}");
        }
    }
}
