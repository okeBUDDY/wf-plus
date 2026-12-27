//! The SDL3 implementation of the platform seam: window, keyboard, gamepads
//! (SDL_Gamepad) and audio output.

use super::{Device, Event, Finger, GamepadState, Key, MouseState, PadButton, RawInput};
use crate::config::WindowMode;
use crate::audio::{Mixer, OUTPUT_RATE};
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream, AudioStreamWithCallback};
use sdl3::event::{Event as SdlEvent, WindowEvent};
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::keyboard::Scancode;

pub struct Platform {
    sdl: sdl3::Sdl,
    video: sdl3::VideoSubsystem,
    gamepad_sys: Option<sdl3::GamepadSubsystem>,
    gamepads: Vec<Gamepad>,
    /// None on Android, where every controller is a gamepad.
    joystick_sys: Option<sdl3::JoystickSubsystem>,
    /// The sticks SDL does not know as gamepads.
    joysticks: Vec<Stick>,
    audio_sys: Option<sdl3::AudioSubsystem>,
    audio: Option<AudioStreamWithCallback<MixerCallback>>,
    events: sdl3::EventPump,
    pub window: sdl3::video::Window,
    fingers: Vec<Finger>,
    last_device: Device,
    /// The kind of the gamepad used last.
    pad_style: super::PadStyle,
    mouse_inside: bool,
    /// How far the mouse has moved since the last key or gamepad press.
    mouse_travel: f32,
    pointer_hidden: bool,
    /// As the game was last told.
    minimized: bool,
    /// The window has the focus, by its events.
    focused: bool,
    /// The screen is kept on (SDL's state from the start).
    keep_awake: bool,
    wheel: f32,
    /// Android's Back was pressed since the last input read.
    #[cfg(target_os = "android")]
    back_pressed: std::cell::Cell<bool>,
    /// The window's title as created (the FPS display appends to it).
    pub title: String,
    /// Files dropped on the window since the last [`Platform::take_dropped`].
    dropped: Vec<std::path::PathBuf>,
}

/// See [`Platform::lock_surface`].
pub struct SurfaceLock {
    /// The native window now: 0 when the window has none (an Android app
    /// in the background); on desktops always 1.
    pub window: usize,
    #[cfg(target_os = "android")]
    _lock: super::android::ActivityLock,
}

pub struct MixerCallback {
    mixer: Mixer,
    buffer: Vec<f32>,
}

impl AudioCallback<f32> for MixerCallback {
    fn callback(&mut self, stream: &mut AudioStream, requested: i32) {
        let n = (requested.max(0) as usize) & !1;
        self.buffer.resize(n, 0.0);
        self.mixer.mix(&mut self.buffer);
        let _ = stream.put_data_f32(&self.buffer);
    }
}

/// The user's first preferred language ("ja"), when SDL knows it (Android's
/// settings have no locale variables).
#[cfg(not(windows))]
pub fn language() -> Option<String> {
    use sdl3::sys::{locale::SDL_GetPreferredLocales, stdinc::SDL_free};
    let mut count = 0;
    // SAFETY: SDL returns null or `count` locale pointers in one allocation,
    // freed after the first one's language (a C string) is copied.
    unsafe {
        let list = SDL_GetPreferredLocales(&mut count);
        if list.is_null() {
            return None;
        }
        let first = if count > 0 { *list } else { std::ptr::null_mut() };
        let language = (!first.is_null() && !(*first).language.is_null())
            .then(|| std::ffi::CStr::from_ptr((*first).language).to_string_lossy().into_owned());
        SDL_free(list.cast());
        language
    }
}

fn keymap(k: Key) -> Scancode {
    match k {
        Key::Up => Scancode::Up,
        Key::Down => Scancode::Down,
        Key::Left => Scancode::Left,
        Key::Right => Scancode::Right,
        Key::Numpad1 => Scancode::Kp1,
        Key::Numpad2 => Scancode::Kp2,
        Key::Numpad3 => Scancode::Kp3,
        Key::Numpad4 => Scancode::Kp4,
        Key::Numpad6 => Scancode::Kp6,
        Key::Numpad7 => Scancode::Kp7,
        Key::Numpad8 => Scancode::Kp8,
        Key::Numpad9 => Scancode::Kp9,
        Key::Z => Scancode::Z,
        Key::X => Scancode::X,
        Key::S => Scancode::S,
        Key::D => Scancode::D,
        Key::A => Scancode::A,
        Key::W => Scancode::W,
        Key::E => Scancode::E,
        Key::F => Scancode::F,
        Key::Escape => Scancode::Escape,
        Key::F12 => Scancode::F12,
        Key::Return => Scancode::Return,
        Key::Space => Scancode::Space,
        Key::Q => Scancode::Q,
        Key::PageUp => Scancode::PageUp,
        Key::PageDown => Scancode::PageDown,
        Key::Digit1 => Scancode::_1,
        Key::Digit2 => Scancode::_2,
        Key::Digit3 => Scancode::_3,
        Key::Digit4 => Scancode::_4,
        Key::Digit5 => Scancode::_5,
        Key::Digit6 => Scancode::_6,
        Key::Digit7 => Scancode::_7,
        Key::Digit8 => Scancode::_8,
        Key::Digit9 => Scancode::_9,
        Key::Digit0 => Scancode::_0,
        Key::Minus => Scancode::Minus,
        Key::Equals => Scancode::Equals,
        Key::Backspace => Scancode::Backspace,
        Key::Tab => Scancode::Tab,
        Key::R => Scancode::R,
        Key::T => Scancode::T,
        Key::Y => Scancode::Y,
        Key::U => Scancode::U,
        Key::I => Scancode::I,
        Key::O => Scancode::O,
        Key::P => Scancode::P,
        Key::LeftBracket => Scancode::LeftBracket,
        Key::RightBracket => Scancode::RightBracket,
        Key::LeftCtrl => Scancode::LCtrl,
        Key::G => Scancode::G,
        Key::H => Scancode::H,
        Key::J => Scancode::J,
        Key::K => Scancode::K,
        Key::L => Scancode::L,
        Key::Semicolon => Scancode::Semicolon,
        Key::Apostrophe => Scancode::Apostrophe,
        Key::Grave => Scancode::Grave,
        Key::LeftShift => Scancode::LShift,
        Key::Backslash => Scancode::Backslash,
        Key::C => Scancode::C,
        Key::V => Scancode::V,
        Key::B => Scancode::B,
        Key::N => Scancode::N,
        Key::M => Scancode::M,
        Key::Comma => Scancode::Comma,
        Key::Period => Scancode::Period,
        Key::Slash => Scancode::Slash,
        Key::RightShift => Scancode::RShift,
        Key::NumpadMultiply => Scancode::KpMultiply,
        Key::LeftAlt => Scancode::LAlt,
        Key::CapsLock => Scancode::CapsLock,
        Key::F1 => Scancode::F1,
        Key::F2 => Scancode::F2,
        Key::F3 => Scancode::F3,
        Key::F4 => Scancode::F4,
        Key::F5 => Scancode::F5,
        Key::F6 => Scancode::F6,
        Key::F7 => Scancode::F7,
        Key::F8 => Scancode::F8,
        Key::F9 => Scancode::F9,
        Key::F10 => Scancode::F10,
        Key::NumLock => Scancode::NumLockClear,
        Key::ScrollLock => Scancode::ScrollLock,
        Key::NumpadMinus => Scancode::KpMinus,
        Key::Numpad5 => Scancode::Kp5,
        Key::NumpadPlus => Scancode::KpPlus,
        Key::Numpad0 => Scancode::Kp0,
        Key::NumpadPeriod => Scancode::KpPeriod,
        Key::NonUsBackslash => Scancode::NonUsBackslash,
        Key::F11 => Scancode::F11,
        Key::F13 => Scancode::F13,
        Key::F14 => Scancode::F14,
        Key::F15 => Scancode::F15,
        Key::Kana => Scancode::International2,
        Key::Ro => Scancode::International1,
        Key::Convert => Scancode::International4,
        Key::NoConvert => Scancode::International5,
        Key::Yen => Scancode::International3,
        Key::NumpadEnter => Scancode::KpEnter,
        Key::RightCtrl => Scancode::RCtrl,
        Key::NumpadDivide => Scancode::KpDivide,
        Key::PrintScreen => Scancode::PrintScreen,
        Key::RightAlt => Scancode::RAlt,
        Key::Pause => Scancode::Pause,
        Key::Home => Scancode::Home,
        Key::End => Scancode::End,
        Key::Insert => Scancode::Insert,
        Key::Delete => Scancode::Delete,
        Key::LeftWin => Scancode::LGui,
        Key::RightWin => Scancode::RGui,
        Key::Menu => Scancode::Application,
    }
}

/// SDL's button of a pad button (the triggers are axes: none).
fn padmap(b: PadButton) -> Option<Button> {
    Some(match b {
        PadButton::South => Button::South,
        PadButton::East => Button::East,
        PadButton::West => Button::West,
        PadButton::North => Button::North,
        PadButton::LeftShoulder => Button::LeftShoulder,
        PadButton::RightShoulder => Button::RightShoulder,
        PadButton::Back => Button::Back,
        PadButton::Start => Button::Start,
        PadButton::LeftStick => Button::LeftStick,
        PadButton::RightStick => Button::RightStick,
        PadButton::DpadUp => Button::DPadUp,
        PadButton::DpadDown => Button::DPadDown,
        PadButton::DpadLeft => Button::DPadLeft,
        PadButton::DpadRight => Button::DPadRight,
        PadButton::LeftTrigger | PadButton::RightTrigger => return None,
    })
}

/// The family of a gamepad. The Steam Deck's own controls are an Xbox
/// pad to SDL: they are known by their name, or under Steam (which sets
/// SteamDeck=1 on a Deck) by its virtual gamepad's.
fn pad_style(pad: &Gamepad) -> super::PadStyle {
    use super::PadStyle as S;
    use sdl3::gamepad::GamepadType as T;
    let name = pad.name().unwrap_or_default().to_ascii_lowercase();
    let on_deck = std::env::var("SteamDeck").is_ok_and(|v| v == "1");
    if name.contains("steam deck") || (on_deck && name.contains("steam")) {
        return S::SteamDeck;
    }
    match pad.r#type() {
        T::Xbox360 | T::XboxOne => S::Xbox,
        T::PS3 | T::PS4 | T::PS5 => S::PlayStation,
        T::NintendoSwitchPro | T::NintendoSwitchJoyconLeft | T::NintendoSwitchJoyconRight | T::NintendoSwitchJoyconPair => S::Nintendo,
        _ => S::Generic,
    }
}

const ALL_PAD: [PadButton; 14] = [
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
    PadButton::DpadUp,
    PadButton::DpadDown,
    PadButton::DpadLeft,
    PadButton::DpadRight,
];

/// A joystick SDL has no gamepad mapping for (an arcade or flight stick, an
/// old pad), read as the original read any (HLJoystick::Poll, 0x405ab0): the
/// first two axes, and the buttons in the device's order. The first hat
/// moves too.
struct Stick {
    joystick: sdl3::joystick::Joystick,
    /// The X and Y axes have been near their middle.
    centred: [bool; 2],
}

/// A joystick's buttons as a pad's, in the device's order: the usual one
/// of pads that name none.
const STICK_BUTTONS: [PadButton; 12] = [
    PadButton::South,
    PadButton::East,
    PadButton::West,
    PadButton::North,
    PadButton::LeftShoulder,
    PadButton::RightShoulder,
    PadButton::LeftTrigger,
    PadButton::RightTrigger,
    PadButton::Back,
    PadButton::Start,
    PadButton::LeftStick,
    PadButton::RightStick,
];

impl Stick {
    /// The X (0) or Y (1) axis. One that rests at an end (a pedal, a
    /// throttle) counts only after it has been near its middle, or the ship
    /// would drift by itself.
    fn axis(&self, i: u32) -> i16 {
        if i >= self.joystick.num_axes() {
            return 0;
        }
        let mut rest = 0;
        // SAFETY: an open joystick and a plain out-parameter on the stack.
        let known = unsafe { sdl3::sys::joystick::SDL_GetJoystickAxisInitialState(self.joystick.raw(), i as i32, &mut rest) };
        if known && rest.unsigned_abs() > 16000 && !self.centred[i as usize] {
            return 0;
        }
        self.joystick.axis(i).unwrap_or(0)
    }

    fn state(&self) -> GamepadState {
        use sdl3::sys::joystick::{SDL_HAT_DOWN, SDL_HAT_LEFT, SDL_HAT_RIGHT, SDL_HAT_UP};
        let mut g = GamepadState { stick: [self.axis(0), self.axis(1)].map(|v| v as f32 / 32767.0), ..Default::default() };
        for (i, &b) in STICK_BUTTONS.iter().enumerate().take(self.joystick.num_buttons() as usize) {
            g.buttons |= (self.joystick.button(i as u32).unwrap_or(false) as u32) << b as u32;
        }
        if self.joystick.num_hats() > 0 {
            let hat = self.joystick.hat(0).map_or(0, |h| h.to_raw());
            for (bit, b) in [
                (SDL_HAT_UP, PadButton::DpadUp),
                (SDL_HAT_DOWN, PadButton::DpadDown),
                (SDL_HAT_LEFT, PadButton::DpadLeft),
                (SDL_HAT_RIGHT, PadButton::DpadRight),
            ] {
                g.buttons |= ((hat as u32 & bit as u32 != 0) as u32) << b as u32;
            }
        }
        g
    }
}

/// Shows an error in the system's message box and waits until it is closed.
pub fn error_box(title: &str, msg: &str) {
    let msg = msg.replace('\0', " ");
    if let Err(e) = sdl3::messagebox::show_simple_message_box(sdl3::messagebox::MessageBoxFlag::ERROR, title, &msg, None) {
        crate::log::warn(&format!("no message box: {e}"));
    }
}

/// The first crash's message.
static PANIC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn panic_message() -> String {
    PANIC.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| "The game crashed.".into())
}

/// Keeps the message of a crash for the message box. A crash of another
/// thread than this one (the audio's), which may end the process at once,
/// is shown right away.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let msg = format!("The game crashed.\n\n{info}");
        PANIC.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| msg.clone());
        if std::thread::current().id() != main {
            error_box("ERROR", &msg);
        }
    }));
}

impl Platform {
    /// Opens a resizable window of `width` x `height`.
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
        #[cfg(target_os = "android")]
        {
            // Touch is its own input (relative drag); no synthetic mouse,
            // which would steer the ship to the finger instead.
            sdl3::hint::set("SDL_TOUCH_MOUSE_EVENTS", "0");
            // The Back button is a key (Escape), not "finish the activity".
            sdl3::hint::set("SDL_ANDROID_TRAP_BACK_BUTTON", "1");
            // Relied on (SDL's default, set so it stays): while paused the
            // event pump blocks and SDL pauses the audio devices.
            sdl3::hint::set("SDL_ANDROID_BLOCK_ON_PAUSE", "1");
        }
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let video = sdl.video().map_err(|e| e.to_string())?;
        let mut builder = video.window(title, width, height);
        builder.resizable().high_pixel_density();
        // Android: the whole screen, system bars hidden (immersive).
        #[cfg(target_os = "android")]
        builder.fullscreen();
        let window = builder.build().map_err(|e| e.to_string())?;
        // Gamepads and audio are optional: the game runs without them.
        let gamepad_sys = sdl.gamepad().ok();
        let joystick_sys = if cfg!(target_os = "android") { None } else { sdl.joystick().ok() };
        let audio_sys = sdl.audio().ok();
        let events = sdl.event_pump().map_err(|e| e.to_string())?;
        // Android: the panel's top refresh rate, unless the activity gave
        // it (it also picks that display mode). The desktop's comes from
        // the display mode in use, below.
        #[cfg(target_os = "android")]
        if super::max_refresh().is_none()
            && let Ok(display) = window.get_display()
        {
            let current = display.get_mode().map(|m| m.refresh_rate).unwrap_or(0.0);
            let modes = display.get_fullscreen_modes().unwrap_or_default();
            super::set_max_refresh(modes.iter().map(|m| m.refresh_rate).fold(current, f32::max));
        }
        note_display_size(&window);
        let (pw, ph) = window.size_in_pixels();
        crate::log::breadcrumb(&format!("platform: window {pw}x{ph}, panel max {:?} Hz", super::max_refresh()));
        Ok(Platform {
            title: title.to_string(),
            sdl,
            video,
            gamepad_sys,
            gamepads: Vec::new(),
            joystick_sys,
            joysticks: Vec::new(),
            audio_sys,
            audio: None,
            events,
            window,
            fingers: Vec::new(),
            dropped: Vec::new(),
            // A phone's first input is a finger (the prompts say so).
            last_device: if cfg!(target_os = "android") { Device::Touch } else { Device::Keyboard },
            pad_style: Default::default(),
            mouse_inside: false,
            mouse_travel: 0.0,
            pointer_hidden: false,
            minimized: false,
            focused: true,
            keep_awake: true,
            wheel: 0.0,
            #[cfg(target_os = "android")]
            back_pressed: Default::default(),
        })
    }

    /// Starts audio output pulling from `mixer`. Returns false without an
    /// audio device.
    pub fn start_audio(&mut self, mixer: Mixer) -> bool {
        let Some(audio) = &self.audio_sys else { return false };
        let spec = AudioSpec { freq: Some(OUTPUT_RATE as i32), channels: Some(2), format: Some(AudioFormat::f32_sys()) };
        match audio.open_playback_stream(&spec, MixerCallback { mixer, buffer: Vec::new() }) {
            Ok(stream) => {
                let ok = stream.resume().is_ok();
                self.audio = Some(stream);
                ok
            }
            Err(_) => false,
        }
    }

    /// Locks the window's native surface against the OS for the time the
    /// returned guard lives (Android: SDL's activity mutex, so the Java
    /// thread cannot release the ANativeWindow meanwhile; elsewhere no
    /// lock). Hold it around every use of a GPU surface, never across
    /// `poll`.
    pub fn lock_surface(&self) -> SurfaceLock {
        #[cfg(target_os = "android")]
        {
            let lock = super::android::ActivityLock::new();
            let window = super::android::native_window(&self.window);
            SurfaceLock { window, _lock: lock }
        }
        #[cfg(not(target_os = "android"))]
        SurfaceLock { window: 1 }
    }

    /// Pauses (true) or resumes the audio output.
    pub fn set_audio_paused(&self, paused: bool) {
        if let Some(stream) = &self.audio {
            let ok = if paused { stream.pause().is_ok() } else { stream.resume().is_ok() };
            crate::log::breadcrumb(&format!("audio {} ({})", if paused { "paused" } else { "resumed" }, if ok { "ok" } else { "failed" }));
        }
    }

    /// The window's size in pixels.
    pub fn drawable_size(&self) -> (u32, u32) {
        self.window.size_in_pixels()
    }

    /// Handles pending events; returns them for the game.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut joystick_used = false;
        for event in self.events.poll_iter() {
            match event {
                SdlEvent::DropFile { filename, .. } => self.dropped.push(std::path::PathBuf::from(filename)),
                SdlEvent::Quit { .. } => {
                    crate::log::breadcrumb("SDL quit");
                    out.push(Event::Quit);
                }
                SdlEvent::AppWillEnterBackground { .. } => {
                    crate::log::breadcrumb("SDL will enter background");
                    out.push(Event::Background);
                }
                SdlEvent::AppDidEnterBackground { .. } => crate::log::breadcrumb("SDL did enter background"),
                SdlEvent::AppWillEnterForeground { .. } => crate::log::breadcrumb("SDL will enter foreground"),
                SdlEvent::AppDidEnterForeground { .. } => {
                    crate::log::breadcrumb("SDL did enter foreground");
                    out.push(Event::Foreground);
                }
                SdlEvent::AppTerminating { .. } => crate::log::breadcrumb("SDL terminating"),
                SdlEvent::AppLowMemory { .. } => crate::log::breadcrumb("SDL low memory"),
                SdlEvent::Window { win_event, .. } => match win_event {
                    WindowEvent::DisplayChanged(_) => note_display_size(&self.window),
                    WindowEvent::FocusGained => {
                        self.focused = true;
                        out.push(Event::Focus(true));
                    }
                    WindowEvent::FocusLost => {
                        self.focused = false;
                        out.push(Event::Focus(false));
                    }
                    WindowEvent::PixelSizeChanged(w, h) | WindowEvent::Resized(w, h) => {
                        let _ = (w, h);
                        let (w, h) = self.window.size_in_pixels();
                        out.push(Event::Resized(w, h));
                    }
                    _ => {}
                },
                SdlEvent::GamepadAdded { which, .. } => {
                    if let Some(sys) = &self.gamepad_sys
                        && !self.gamepads.iter().any(|p| p.id().ok() == Some(which))
                        && let Ok(pad) = sys.open(which) {
                            self.pad_style = pad_style(&pad);
                            self.gamepads.push(pad);
                            self.last_device = Device::Gamepad;
                        }
                }
                SdlEvent::GamepadRemoved { which, .. } => {
                    self.gamepads.retain(|p| p.id().ok() != Some(which));
                }
                SdlEvent::JoyDeviceAdded { which, .. } => {
                    if let Some(sys) = &self.joystick_sys
                        && !self.gamepad_sys.as_ref().is_some_and(|s| s.is_gamepad(which))
                        && !self.joysticks.iter().any(|s| s.joystick.id() == which)
                        && let Ok(joystick) = sys.open(which)
                    {
                        crate::log::breadcrumb(&format!(
                            "joystick {:?}: {} axes, {} buttons, {} hats",
                            joystick.name(),
                            joystick.num_axes(),
                            joystick.num_buttons(),
                            joystick.num_hats()
                        ));
                        self.joysticks.push(Stick { joystick, centred: [false; 2] });
                    }
                }
                SdlEvent::JoyDeviceRemoved { which, .. } => self.joysticks.retain(|s| s.joystick.id() != which),
                // (A gamepad's come as joystick events too.)
                SdlEvent::JoyButtonDown { which, .. } | SdlEvent::JoyHatMotion { which, .. } => {
                    if self.joysticks.iter().any(|s| s.joystick.id() == which) {
                        joystick_used = true;
                    }
                }
                SdlEvent::JoyAxisMotion { which, axis_idx, value, .. } if axis_idx < 2 => {
                    if let Some(s) = self.joysticks.iter_mut().find(|s| s.joystick.id() == which) {
                        s.centred[axis_idx as usize] |= value.unsigned_abs() < 8000;
                        if s.axis(axis_idx as u32).unsigned_abs() > 16000 {
                            joystick_used = true;
                        }
                    }
                }
                // The last-used device: whatever the player touched last.
                // Android's Back (a button, a gesture): its press and
                // release can come in one batch, so the press is kept for
                // the next input read.
                #[cfg(target_os = "android")]
                SdlEvent::KeyDown { scancode: Some(Scancode::AcBack), .. } => self.back_pressed.set(true),
                SdlEvent::KeyDown { repeat: false, .. } => {
                    self.last_device = Device::Keyboard;
                    self.mouse_travel = 0.0;
                }
                SdlEvent::MouseMotion { xrel, yrel, .. } => {
                    self.mouse_inside = true;
                    self.mouse_travel += xrel.abs() + yrel.abs();
                    if xrel.abs() + yrel.abs() > 2.0 {
                        self.last_device = Device::Mouse;
                    }
                }
                SdlEvent::MouseButtonDown { .. } => {
                    self.last_device = Device::Mouse;
                    self.mouse_travel = f32::MAX;
                }
                SdlEvent::MouseWheel { y, .. } => {
                    self.wheel += y;
                    self.last_device = Device::Mouse;
                }
                SdlEvent::GamepadButtonDown { which, .. } => {
                    self.last_device = Device::Gamepad;
                    self.mouse_travel = 0.0;
                    if let Some(pad) = self.gamepads.iter().find(|p| p.id().ok() == Some(which)) {
                        self.pad_style = pad_style(pad);
                    }
                }
                SdlEvent::GamepadTouchpadDown { .. } => self.last_device = Device::Gamepad,
                SdlEvent::GamepadAxisMotion { value, .. } if value.unsigned_abs() > 16000 => {
                    self.last_device = Device::Gamepad;
                    self.mouse_travel = 0.0;
                }
                SdlEvent::FingerDown { finger_id, x, y, .. } => {
                    self.last_device = Device::Touch;
                    self.fingers.retain(|f| f.id != finger_id);
                    self.fingers.push(Finger { id: finger_id, pos: [x, y] });
                }
                SdlEvent::FingerMotion { finger_id, x, y, .. } => {
                    if let Some(f) = self.fingers.iter_mut().find(|f| f.id == finger_id) {
                        f.pos = [x, y];
                    }
                }
                SdlEvent::FingerUp { finger_id, .. } | SdlEvent::FingerCanceled { finger_id, .. } => {
                    self.fingers.retain(|f| f.id != finger_id);
                }
                _ => {}
            }
        }
        if joystick_used {
            self.last_device = Device::Gamepad;
            self.mouse_travel = 0.0;
            self.pad_style = super::PadStyle::Generic;
        }
        // The state rather than its events: a window comes back restored,
        // maximised or fullscreen. (Android has its background events.)
        let minimized = cfg!(not(target_os = "android")) && self.window.is_minimized();
        if minimized != self.minimized {
            self.minimized = minimized;
            out.push(Event::Minimized(minimized));
        }
        self.update_awake();
        out
    }

    /// Keeps the screen on only while the window is active, as 1.08 did
    /// (WM_SYSCOMMAND, 0x40cf30). Android does this by itself.
    fn update_awake(&mut self) {
        let awake = cfg!(target_os = "android") || (self.focused && !self.minimized);
        if awake != self.keep_awake {
            self.keep_awake = awake;
            let done = if awake { self.video.disable_screen_saver() } else { self.video.enable_screen_saver() };
            let what = if awake { "kept on" } else { "may sleep" };
            crate::log::breadcrumb(&format!("screen {what} ({})", if done.is_ok() { "ok" } else { "failed" }));
        }
    }

    /// Hides the mouse pointer over a fullscreen or borderless window while
    /// a game is `playing`, as 1.08 did (Graphics::ClipCursor 0x405350),
    /// until the mouse moves; the next key or gamepad press hides it again.
    /// Unlike 1.08 it is never kept inside the window: the menus use it.
    pub fn update_pointer(&mut self, playing: bool) {
        let fullscreen = self.window.fullscreen_state() != sdl3::video::FullscreenType::Off;
        let hide = playing && fullscreen && self.mouse_travel <= 2.0;
        if hide != self.pointer_hidden {
            self.pointer_hidden = hide;
            self.sdl.mouse().show_cursor(!hide);
        }
    }

    /// Where the window is, to reopen it there; None when it is not a
    /// plain window, or the system does not tell (Wayland, Android).
    pub fn position(&self) -> Option<(i32, i32)> {
        let w = &self.window;
        let plain = w.fullscreen_state() == sdl3::video::FullscreenType::Off && !w.is_minimized() && !w.is_maximized();
        (plain && self.places_windows()).then(|| w.position())
    }

    /// Moves the window to `x`, `y`, unless its title bar would be out of
    /// reach there (a display that is gone).
    pub fn set_position(&mut self, x: i32, y: i32) {
        let (w, _) = self.window.size();
        let displays = self.video.displays().unwrap_or_default();
        let areas: Vec<[i32; 4]> = displays.iter().filter_map(|d| d.get_usable_bounds().ok()).map(|r| [r.x(), r.y(), r.width() as i32, r.height() as i32]).collect();
        if self.places_windows() && reachable(x, y, w as i32, &areas) {
            self.window.set_position(sdl3::video::WindowPos::Positioned(x), sdl3::video::WindowPos::Positioned(y));
        }
    }

    fn places_windows(&self) -> bool {
        cfg!(not(target_os = "android")) && self.video.current_video_driver() != "wayland"
    }

    /// The keys and gamepads held now.
    pub fn input(&self) -> RawInput {
        let state = self.events.keyboard_state();
        let mut raw = RawInput::default();
        for &k in Key::ALL {
            raw.keys[k as usize] = state.is_scancode_pressed(keymap(k));
        }
        // Android's Back is Escape.
        #[cfg(target_os = "android")]
        {
            raw.keys[Key::Escape as usize] |= state.is_scancode_pressed(Scancode::AcBack) || self.back_pressed.take();
        }
        for pad in &self.gamepads {
            let mut g = GamepadState::default();
            for b in ALL_PAD {
                if padmap(b).is_some_and(|b| pad.button(b)) {
                    g.buttons |= 1 << b as u32;
                }
            }
            for (axis, b) in [(Axis::TriggerLeft, PadButton::LeftTrigger), (Axis::TriggerRight, PadButton::RightTrigger)] {
                if pad.axis(axis) > 16384 {
                    g.buttons |= 1 << b as u32;
                }
            }
            g.stick = [pad.axis(Axis::LeftX) as f32 / 32767.0, pad.axis(Axis::LeftY) as f32 / 32767.0];
            g.touchpad = touchpad_finger(pad);
            raw.gamepads.push(g);
        }
        raw.gamepads.extend(self.joysticks.iter().map(Stick::state));
        let ms = self.events.mouse_state();
        // SDL gives the mouse in window points; the renderer works in pixels.
        let (pw, _) = self.window.size_in_pixels();
        let (lw, _) = self.window.size();
        let density = if lw > 0 { pw as f32 / lw as f32 } else { 1.0 };
        raw.mouse = MouseState {
            pos: [ms.x() * density, ms.y() * density],
            buttons: (ms.left() as u32) | (ms.middle() as u32) << 1 | (ms.right() as u32) << 2 | (ms.x1() as u32) << 3 | (ms.x2() as u32) << 4,
            inside: self.mouse_inside,
            wheel: self.wheel,
        };
        raw.fingers = self.fingers.clone();
        raw.last_device = self.last_device;
        raw.pad_style = self.pad_style;
        raw.window = self.window.size_in_pixels();
        raw
    }
}

/// The top edge of a window `w` wide at `x`, `y` is in one of `areas` (left,
/// top, width, height), with enough of it to take hold of.
fn reachable(x: i32, y: i32, w: i32, areas: &[[i32; 4]]) -> bool {
    const GRIP: i32 = 64;
    areas.iter().any(|&[ax, ay, aw, ah]| {
        let seen = x.saturating_add(w).min(ax + aw).saturating_sub(x.max(ax));
        seen >= GRIP && y >= ay && y <= ay + ah - GRIP
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_reopens_only_where_it_can_be_moved() {
        let areas = [[0, 0, 1920, 1080], [-1280, 0, 1280, 1024]];
        let ok = |x, y| super::reachable(x, y, 1280, &areas);
        assert!(ok(100, 100) && ok(-1200, 40) && ok(1800, 900));
        assert!(!ok(1900, 100) && !ok(100, 1060) && !ok(100, -40) && !ok(4000, 100) && !ok(-32000, -32000));
        assert!(!super::reachable(100, 100, 1280, &[]));
    }

    /// A stick SDL knows no gamepad mapping for still plays.
    #[test]
    fn an_unmapped_joystick_is_a_pad() {
        use super::{Device, PadButton as B, Platform};
        use sdl3::gamepad::{Axis, Button};
        use sdl3::joystick::{HatState, JoystickType, VirtualJoystickDescription};
        // No window system or focus needed.
        sdl3::hint::set("SDL_VIDEO_DRIVER", "dummy");
        sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        let mut p = Platform::new("test", 64, 64).unwrap();
        let desc = VirtualJoystickDescription::new()
            .name("Arcade stick")
            .joystick_type(JoystickType::ArcadeStick)
            .with_axes([Axis::LeftX, Axis::LeftY])
            .with_buttons([Button::South, Button::RightShoulder])
            .num_hats(1);
        let sys = p.sdl.joystick().unwrap();
        let stick = sys.attach_virtual_joystick(desc).unwrap();
        p.poll();
        assert_eq!((p.gamepads.len(), p.joysticks.len()), (0, 1));
        assert!(p.last_device != Device::Gamepad);

        let j = &p.joysticks[0].joystick;
        j.set_virtual_axis(0, -32768).unwrap();
        j.set_virtual_button(5, true).unwrap();
        j.set_virtual_hat(0, HatState::RightUp).unwrap();
        // The state is read at one poll and its events come with the next.
        p.poll();
        p.poll();
        let raw = p.input();
        assert!(raw.last_device == Device::Gamepad);
        let g = raw.gamepads[0];
        assert!(g.stick[0] < -0.9 && g.stick[1] == 0.0, "{:?}", g.stick);
        for b in super::ALL_PAD {
            assert_eq!(g.held(b), [B::RightShoulder, B::DpadUp, B::DpadRight].contains(&b), "{b:?}");
        }
        drop(stick);
        p.poll();
        p.poll();
        assert!(p.joysticks.is_empty() && p.input().gamepads.is_empty());
    }
}

/// SDL_GetGamepadTouchpadFinger of finger 0 on touchpad 0.
fn touchpad_finger(pad: &Gamepad) -> Option<[f32; 2]> {
    if pad.touchpads_count() == 0 {
        return None;
    }
    let (mut down, mut x, mut y, mut p) = (false, 0.0f32, 0.0f32, 0.0f32);
    // SAFETY: an open gamepad and plain out-parameters on the stack.
    let ok = unsafe { sdl3::sys::gamepad::SDL_GetGamepadTouchpadFinger(pad.raw(), 0, 0, &mut down, &mut x, &mut y, &mut p) };
    (ok && down).then_some([x, y])
}

impl Platform {
    /// Resizes the window (windowed mode), in pixels.
    pub fn set_window_size(&mut self, width: u32, height: u32) {
        let (pw, _) = self.window.size_in_pixels();
        let (lw, _) = self.window.size();
        let density = if lw > 0 { pw as f32 / lw as f32 } else { 1.0 };
        let _ = self.window.set_size((width as f32 / density) as u32, (height as f32 / density) as u32);
    }

    /// The window's icon, from straight RGBA pixels (row by row).
    pub fn set_icon(&mut self, width: u32, height: u32, rgba: &[u8]) {
        let mut pixels = rgba.to_vec();
        if let Ok(surface) =
            sdl3::surface::Surface::from_data(&mut pixels, width, height, width * 4, sdl3::pixels::PixelFormat::RGBA32)
        {
            self.window.set_icon(surface);
        }
    }

    /// The files dropped on the window or chosen in the file dialog since
    /// the last call.
    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        let mut out = std::mem::take(&mut self.dropped);
        out.append(&mut CHOSEN.lock().unwrap_or_else(|e| e.into_inner()));
        out
    }

    /// Opens the system's file dialog for one file of `pattern`'s
    /// extensions ("zip;bin"), unless one is open already; the choice
    /// arrives through [`Platform::take_dropped`] (on Android, a content://
    /// URI). Call it from the main thread, as SDL requires.
    ///
    /// Threads: SDL calls the callback once, from wherever the platform
    /// delivers the result: the dialog's own thread (Windows, zenity), the
    /// main thread while events are pumped (the desktop portal, macOS) or
    /// the Java UI thread (Android). The callback only moves the paths into
    /// [`CHOSEN`] under its lock and clears [`DIALOG_OPEN`]; it never
    /// touches the window, the renderer or the game, which stay on the main
    /// thread, so nothing waits on the dialog and the dialog waits on
    /// nothing but that lock (held for a Vec append). The game keeps
    /// rendering while the dialog is up; the dialog is modal to the window.
    pub fn open_file_dialog(&self, name: &str, pattern: &str) {
        use std::sync::atomic::Ordering;
        if DIALOG_OPEN.swap(true, Ordering::AcqRel) {
            return;
        }
        let filters = [sdl3::dialog::DialogFileFilter { name, pattern }, sdl3::dialog::DialogFileFilter { name: "All files", pattern: "*" }];
        let callback: sdl3::dialog::DialogCallback = Box::new(|result, _| {
            if let Ok(paths) = result {
                CHOSEN.lock().unwrap_or_else(|e| e.into_inner()).extend(paths);
            }
            DIALOG_OPEN.store(false, Ordering::Release);
        });
        // An error here means SDL never took the callback.
        if sdl3::dialog::show_open_file_dialog(&filters, None::<&std::path::Path>, false, &self.window, callback).is_err() {
            DIALOG_OPEN.store(false, Ordering::Release);
        }
    }

    /// A file dialog is open (its result not in yet).
    pub fn file_dialog_open() -> bool {
        DIALOG_OPEN.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn set_title(&mut self, title: &str) {
        let _ = self.window.set_title(title);
    }

    /// Shows the window windowed, exclusive fullscreen (at the display's
    /// mode of `fullscreen_size` pixels, else the desktop's) or borderless
    /// over the display.
    pub fn set_window_mode(&mut self, mode: WindowMode, fullscreen_size: Option<(u32, u32)>) {
        use sdl3::sys::video::{SDL_GetDesktopDisplayMode, SDL_GetDisplayForWindow, SDL_SetWindowFullscreenMode};
        let raw = self.window.raw();
        // The display's mode of that size, the first SDL lists (its best
        // refresh rate).
        let picked = fullscreen_size.filter(|_| mode == WindowMode::Fullscreen).and_then(|size| {
            let modes = self.window.get_display().ok()?.get_fullscreen_modes().ok()?;
            modes.into_iter().find(|m| mode_pixels(m) == size)
        });
        if let Some(m) = picked {
            let _ = self.window.set_display_mode(Some(m));
            let _ = self.window.set_fullscreen(true);
            return;
        }
        match mode {
            WindowMode::Windowed => {
                let _ = self.window.set_fullscreen(false);
            }
            WindowMode::Borderless => {
                // SAFETY: a live window; a null mode is borderless desktop.
                unsafe { SDL_SetWindowFullscreenMode(raw, std::ptr::null()) };
                let _ = self.window.set_fullscreen(true);
            }
            WindowMode::Fullscreen => {
                // SAFETY: a live window; the desktop mode SDL returns lives
                // as long as the display.
                unsafe {
                    let mode = SDL_GetDesktopDisplayMode(SDL_GetDisplayForWindow(raw));
                    SDL_SetWindowFullscreenMode(raw, mode);
                }
                let _ = self.window.set_fullscreen(true);
            }
        }
    }
}

/// Notes the window's display's modes (the options' RESOLUTION list) and
/// its desktop mode: its size, and on the desktop
/// its refresh rate, the one the window is shown at (windowed, borderless
/// and fullscreen all use the desktop mode), not the fastest mode the
/// panel could be switched to.
fn note_display_size(window: &sdl3::video::Window) {
    let Ok(display) = window.get_display() else { return };
    let px = mode_pixels;
    if let Ok(mode) = display.get_mode() {
        let (w, h) = px(&mode);
        super::set_display_size(w, h);
        #[cfg(not(target_os = "android"))]
        super::set_max_refresh(mode.refresh_rate);
    }
    // The sizes the display offers (the options' RESOLUTION list), its
    // desktop size among them.
    let mut modes: Vec<(u32, u32)> = display.get_fullscreen_modes().unwrap_or_default().iter().map(px).collect();
    modes.extend(super::display_size());
    super::set_display_modes(modes);
}

/// A display mode's size in pixels (SDL gives points and the density).
fn mode_pixels(m: &sdl3::video::DisplayMode) -> (u32, u32) {
    let px = |v: i32| (v as f32 * m.pixel_density.max(1.0)).round() as u32;
    (px(m.w), px(m.h))
}

/// The window's display connection, owned so a GPU instance can keep it.
#[derive(Debug)]
pub struct DisplayHandle(raw_window_handle::RawDisplayHandle);

// SAFETY: the handle is only an address of the display connection, which
// SDL keeps open for as long as the Platform (and so the window) lives; the
// renderer is dropped before the Platform.
unsafe impl Send for DisplayHandle {}
unsafe impl Sync for DisplayHandle {}

impl raw_window_handle::HasDisplayHandle for DisplayHandle {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: see above.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.0) })
    }
}

impl Platform {
    pub fn display_handle(&self) -> Result<DisplayHandle, String> {
        use raw_window_handle::HasDisplayHandle;
        Ok(DisplayHandle(self.window.display_handle().map_err(|e| e.to_string())?.as_raw()))
    }
}

/// Seconds east of UTC of the local time zone, from SDL's clock.
pub fn local_utc_offset() -> i32 {
    use sdl3::sys::time::{SDL_DateTime, SDL_GetCurrentTime, SDL_TimeToDateTime};
    let mut now = 0;
    let mut dt: SDL_DateTime = unsafe { std::mem::zeroed() };
    // SAFETY: plain out-parameters on the stack.
    let ok = unsafe { SDL_GetCurrentTime(&mut now) && SDL_TimeToDateTime(now, &mut dt, true) };
    if ok { dt.utc_offset } else { 0 }
}

/// The files chosen in the file dialog (its callback may run on another
/// thread), until [`Platform::take_dropped`] takes them.
static CHOSEN: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A file dialog is open: set by [`Platform::open_file_dialog`], cleared by
/// its callback (chosen, cancelled or failed), so only one is ever open.
static DIALOG_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Opens `url` in the system's browser.
pub fn open_url(url: &str) -> Result<(), String> {
    sdl3::url::open_url(url).map_err(|e| e.to_string())
}
