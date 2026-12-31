//! The controller that is connected, and what is pressed on it. Only read while the page that shows
//! it is open, on a thread of its own, so that a slow driver never holds up the window.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::{vec2, Vec2};
use windows::Foundation::EventHandler;
use windows::Gaming::Input::{
    GameControllerSwitchPosition as Switch, Gamepad, GamepadButtons, RawGameController,
};

use crate::game_menu::PAD_BUTTONS;
use crate::win_shell::{self, InputDevice};

/// How often the buttons are read.
const EVERY: Duration = Duration::from_millis(12);
/// Windows names the controllers a moment after it is first asked for them.
const FIRST_LOOK: Duration = Duration::from_millis(700);
/// Sticks rarely rest exactly in the middle.
const STICK_REST: f32 = 0.15;

const MICROSOFT: u16 = 0x045e;
const SONY: u16 = 0x054c;
const NINTENDO: u16 = 0x057e;
const VALVE: u16 = 0x28de;

/// What a controller is, by its maker and model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// From Microsoft.
    Xbox,
    /// DualSense and DualSense Edge.
    Ps5,
    /// DualShock 4.
    Ps4,
    /// Another one from Sony.
    PlayStation,
    /// Any from Nintendo.
    Nintendo,
    /// The old and the new one, or its receiver.
    SteamController,
    /// The buttons built into the Deck.
    SteamDeck,
    /// Works like an Xbox controller. The name is the one Windows shows.
    XboxLike(String),
    /// Not one that can be read. The name is the one Windows shows.
    Unknown(String),
}

impl Kind {
    /// `gamepad`: Windows can read it as an Xbox controller.
    fn of(vendor: u16, product: u16, gamepad: bool, name: &str) -> Self {
        let name = match name.trim() {
            "" => "Controller",
            name => name,
        };
        match (vendor, product) {
            (SONY, 0x0ce6 | 0x0df2) => Self::Ps5,
            (SONY, 0x05c4 | 0x09cc | 0x0ba0) => Self::Ps4,
            (SONY, _) => Self::PlayStation,
            (NINTENDO, _) => Self::Nintendo,
            (VALVE, 0x1205) => Self::SteamDeck,
            (VALVE, 0x1102 | 0x1142 | 0x1302..=0x1305) => Self::SteamController,
            (MICROSOFT, _) if gamepad => Self::Xbox,
            _ if gamepad => Self::XboxLike(name.to_owned()),
            _ => Self::Unknown(name.to_owned()),
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Xbox => "Xbox controller",
            Self::Ps5 => "PS5 controller",
            Self::Ps4 => "PS4 controller",
            Self::PlayStation => "PlayStation controller",
            Self::Nintendo => "Nintendo controller",
            Self::SteamController => "Steam Controller",
            Self::SteamDeck => "Steam Deck",
            Self::XboxLike(name) | Self::Unknown(name) => name,
        }
    }

    pub(crate) fn is_playstation(&self) -> bool {
        matches!(self, Self::Ps5 | Self::Ps4 | Self::PlayStation)
    }

    /// What is printed on the button that Xbox controllers call `id` and `label`.
    pub(crate) fn button(&self, (id, label): (&'static str, &'static str)) -> &'static str {
        if !self.is_playstation() {
            return label;
        }
        match id {
            "LB" => "L1",
            "RB" => "R1",
            "Back" if *self == Self::Ps5 => "Create",
            "Back" => "Share",
            "Start" => "Options",
            "A" => "Cross",
            "B" => "Circle",
            "X" => "Square",
            "Y" => "Triangle",
            _ => label,
        }
    }

    /// FableExt reads controllers through XInput, which only knows Xbox controllers and those that
    /// pretend to be one, as all do with Steam Input.
    pub(crate) fn needs_steam_input(&self) -> bool {
        !matches!(self, Self::Xbox | Self::XboxLike(_))
    }

    /// Whether its buttons can be read without Steam.
    pub(crate) fn lights_up(&self) -> bool {
        !matches!(self, Self::SteamController | Self::SteamDeck | Self::Unknown(_))
    }
}

/// What is held down now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Held {
    /// One bit for each of `PAD_BUTTONS`.
    pub buttons: u16,
    /// Left and right, each -1 to 1, down and right are positive.
    pub sticks: [Vec2; 2],
    /// Left and right, 0 to 1.
    pub triggers: [f32; 2],
}

impl Held {
    /// Without what is too small to see, so that a stick at rest doesn't redraw the window.
    fn settled(mut self) -> Self {
        let coarse = |v: f32| (v * 24.0).round() / 24.0;
        for stick in &mut self.sticks {
            let far = stick.length();
            *stick = if far < STICK_REST { Vec2::ZERO } else { *stick / far.max(1.0) };
            *stick = vec2(coarse(stick.x), coarse(stick.y));
        }
        self.triggers = self.triggers.map(|t| coarse(t.clamp(0.0, 1.0)));
        self
    }

    fn is_used(&self) -> bool {
        *self != Self::default()
    }
}

/// A controller and its state.
#[derive(Debug, Clone, PartialEq)]
pub struct Connected {
    /// What it is.
    pub kind: Kind,
    /// What is pressed on it.
    pub held: Held,
    /// Another program keeps it from this one, so nothing is known to be pressed.
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum Seen {
    /// Windows was only just asked.
    #[default]
    Looking,
    Nothing,
    One(Connected),
}

/// Looks for controllers until it is dropped.
#[derive(Debug)]
pub(crate) struct Watch {
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
}

impl Watch {
    pub(crate) fn start(ctx: &egui::Context) -> Self {
        let watch = Self { seen: Arc::default(), stop: Arc::default() };
        // The tests decide for themselves what is connected.
        if cfg!(not(any(test, feature = "test-support"))) {
            let (seen, stop, ctx) = (watch.seen.clone(), watch.stop.clone(), ctx.clone());
            let thread = std::thread::Builder::new().name("controllers".to_owned());
            // Without the thread the page says that it found nothing.
            if thread.spawn(move || run(&seen, &stop, &ctx)).is_err() {
                watch.set(Seen::Nothing);
            }
        }
        watch
    }

    fn set(&self, now: Seen) {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = now;
    }

    pub(crate) fn seen(&self, ctx: &egui::Context) -> Seen {
        #[cfg(any(test, feature = "test-support"))]
        self.set(match ctx.data(|d| d.get_temp::<Option<Connected>>(pretend_id())) {
            Some(Some(one)) => Seen::One(one),
            _ => Seen::Nothing,
        });
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = ctx;
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Not waited for: it ends by itself in a moment.
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(any(test, feature = "test-support"))]
fn pretend_id() -> egui::Id {
    egui::Id::unique("pretend controller")
}

/// Tests only: connects a controller that isn't there, or takes it away.
#[cfg(any(test, feature = "test-support"))]
pub fn pretend(ctx: &egui::Context, connected: Option<Connected>) {
    ctx.data_mut(|d| d.insert_temp(pretend_id(), connected));
}

fn run(seen: &Mutex<Seen>, stop: &AtomicBool, ctx: &egui::Context) {
    // Windows only keeps its list up to date while someone listens.
    let listener = RawGameController::RawGameControllerAdded(
        &EventHandler::<RawGameController>::new(|_, _| Ok(())),
    );
    let started = Instant::now();
    let mut last_used = None;
    let mut devices = Vec::new();
    let mut asked: Option<Instant> = None;
    let mut sony = HashMap::new();
    let mut hidden = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        // Asking for every device is slower, and they don't come and go often.
        if asked.is_none_or(|asked| asked.elapsed() > Duration::from_secs(1)) {
            asked = Some(Instant::now());
            devices = win_shell::input_devices();
            hidden = follow_sony(&mut sony, &devices);
        }
        let direct = sony.iter().filter_map(|(path, pad): (&PathBuf, &SonyPad)| {
            Some((path.to_string_lossy().into_owned(), pad.now()?))
        });
        let all = combine(direct.collect(), &hidden, read_all());
        let mut now = one_of(all, &mut last_used).map_or(Seen::Nothing, Seen::One);
        if now == Seen::Nothing {
            now = match from_steam(&devices) {
                Some(kind) => Seen::One(Connected { kind, held: Held::default(), hidden: false }),
                None if started.elapsed() < FIRST_LOOK => Seen::Looking,
                None => Seen::Nothing,
            };
        }
        let mut shown = seen.lock().unwrap_or_else(PoisonError::into_inner);
        if *shown != now {
            *shown = now;
            drop(shown);
            ctx.request_repaint();
        } else {
            drop(shown);
        }
        std::thread::sleep(EVERY);
    }
    if let Ok(token) = listener {
        let _ = RawGameController::RemoveRawGameControllerAdded(token);
    }
}

/// Without Steam, its own controllers are a mouse and a keyboard to Windows.
fn from_steam(devices: &[InputDevice]) -> Option<Kind> {
    devices
        .iter()
        .map(|device| Kind::of(device.vendor, device.product, false, ""))
        .find(|kind| matches!(kind, Kind::SteamController | Kind::SteamDeck))
}

/// A PS4 or PS5 controller, read without help from Windows. What Windows can read from it depends on
/// how Steam and other programs have set it up. This does not.
#[derive(Debug)]
struct SonyPad {
    kind: Kind,
    /// `None` until it first sends something.
    held: Arc<Mutex<Option<Held>>>,
    stop: Arc<AtomicBool>,
}

impl SonyPad {
    fn open(kind: Kind, path: &Path) -> std::io::Result<Self> {
        // Shared for reading and writing, since Steam and games have it open too.
        let file = OpenOptions::new().read(true).share_mode(1 | 2).open(path)?;
        let pad = Self { kind, held: Arc::default(), stop: Arc::default() };
        let (ps5, held, stop) = (pad.kind == Kind::Ps5, pad.held.clone(), pad.stop.clone());
        // Waiting for a report blocks, so every controller has a thread. They send all the time.
        let thread = std::thread::Builder::new().name("controller".to_owned());
        thread.spawn(move || follow_reports(file, ps5, &held, &stop))?;
        Ok(pad)
    }

    fn now(&self) -> Option<Connected> {
        let held = (*self.held.lock().unwrap_or_else(PoisonError::into_inner))?;
        Some(Connected { kind: self.kind.clone(), held, hidden: false })
    }
}

impl Drop for SonyPad {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Opens the PS4 and PS5 controllers that are new, and lets go of those that are gone. Returns those
/// that are there but can't be opened. HidHide does that, and programs that want one for themselves.
fn follow_sony(open: &mut HashMap<PathBuf, SonyPad>, devices: &[InputDevice]) -> Vec<Kind> {
    let mut hidden = Vec::new();
    // One that stopped sending has let go of its state, and is opened again.
    open.retain(|path, pad| {
        Arc::strong_count(&pad.held) > 1 && devices.iter().any(|device| device.path == *path)
    });
    for device in devices {
        let kind = Kind::of(device.vendor, device.product, false, "");
        if matches!(kind, Kind::Ps4 | Kind::Ps5) && !open.contains_key(&device.path) {
            match SonyPad::open(kind.clone(), &device.path) {
                Ok(pad) => {
                    open.insert(device.path.clone(), pad);
                }
                // It was unplugged just now.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => hidden.push(kind),
            }
        }
    }
    hidden
}

fn follow_reports(mut file: File, ps5: bool, held: &Mutex<Option<Held>>, stop: &AtomicBool) {
    // Windows refuses to read into less than a whole report. These are the lengths for a cable, and
    // for PS5 and PS4 controllers over Bluetooth.
    let mut lengths = [64, 78, 547].into_iter();
    let mut report = vec![0; lengths.next().unwrap_or(64)];
    while !stop.load(Ordering::Relaxed) {
        match file.read(&mut report) {
            Ok(length) => {
                if let Some(now) = from_sony(ps5, &report[..length]) {
                    *held.lock().unwrap_or_else(PoisonError::into_inner) = Some(now.settled());
                }
            }
            Err(_) => match lengths.next() {
                Some(length) => report = vec![0; length],
                None => return,
            },
        }
    }
}

/// What a report from a PS4 or PS5 controller says. `None` when it is about something else.
fn from_sony(ps5: bool, report: &[u8]) -> Option<Held> {
    let (id, rest) = report.split_first()?;
    // Where the sticks begin, and whether the triggers come before the buttons.
    let (start, triggers_first) = match (ps5, id) {
        (true, 0x01) => (0, report.len() == 64),
        (true, 0x31) => (1, true),
        (false, 0x01) => (0, false),
        (false, 0x11..=0x19) => (2, false),
        _ => return None,
    };
    let state: &[u8; 10] = rest.get(start..)?.first_chunk()?;
    let [left_x, left_y, right_x, right_y, ..] = *state;
    let (triggers, [first, second]) = if triggers_first {
        ([state[4], state[5]], [state[7], state[8]])
    } else {
        ([state[7], state[8]], [state[4], state[5]])
    };
    // The D-pad counts clockwise from up in steps of an eighth. 8 is nothing.
    let way = |ways: [u8; 3]| ways.contains(&(first & 15));
    let stick = |x: u8, y: u8| vec2(f32::from(x), f32::from(y)) / 127.5 - Vec2::splat(1.0);
    Some(Held {
        buttons: bits([
            second & 0x01 != 0,
            second & 0x02 != 0,
            second & 0x10 != 0,
            second & 0x20 != 0,
            second & 0x40 != 0,
            second & 0x80 != 0,
            way([7, 0, 1]),
            way([3, 4, 5]),
            way([5, 6, 7]),
            way([1, 2, 3]),
            first & 0x20 != 0,
            first & 0x40 != 0,
            first & 0x10 != 0,
            first & 0x80 != 0,
        ]),
        sticks: [stick(left_x, left_y), stick(right_x, right_y)],
        triggers: triggers.map(|pulled| f32::from(pulled) / 255.0),
    })
}

/// The real ones go first: with several and none in use, the first is shown, and an Xbox controller
/// that a program makes up should not be it.
fn combine(
    direct: Vec<(String, Connected)>,
    hidden: &[Kind],
    mut listed: Vec<(String, Connected)>,
) -> Vec<(String, Connected)> {
    listed.retain(|(_, one)| direct.iter().all(|(_, own)| own.kind != one.kind));
    let hidden = hidden.iter().filter(|kind| listed.iter().all(|(_, one)| one.kind != **kind));
    let hidden = hidden.map(|kind| {
        (String::new(), Connected { kind: kind.clone(), held: Held::default(), hidden: true })
    });
    direct.into_iter().chain(hidden.collect::<Vec<_>>()).chain(listed).collect()
}

/// Of several controllers, the one in use: where something is held, or was last.
fn one_of(all: Vec<(String, Connected)>, last_used: &mut Option<String>) -> Option<Connected> {
    let of_last = all.iter().position(|(id, _)| Some(id) == last_used.as_ref());
    let still_used = of_last.filter(|i| all[*i].1.held.is_used());
    let used = still_used.or_else(|| all.iter().position(|(_, one)| one.held.is_used()));
    let (id, one) = all.into_iter().nth(used.or(of_last).unwrap_or(0))?;
    if used.is_some() {
        *last_used = Some(id);
    }
    Some(one)
}

/// Every controller Windows lists, with an id. One that can't be read is left out.
fn read_all() -> Vec<(String, Connected)> {
    let Ok(all) = RawGameController::RawGameControllers() else {
        return Vec::new();
    };
    (0..all.Size().unwrap_or(0))
        .filter_map(|i| {
            let raw = all.GetAt(i).ok()?;
            let id = raw.NonRoamableId().map(|id| id.to_string()).unwrap_or_default();
            Some((id, read(&raw).ok()?))
        })
        .collect()
}

fn read(raw: &RawGameController) -> windows::core::Result<Connected> {
    let (vendor, product) = (raw.HardwareVendorId()?, raw.HardwareProductId()?);
    let gamepad = Gamepad::FromGameController(raw).ok();
    let name = raw.DisplayName().map(|name| name.to_string()).unwrap_or_default();
    let kind = Kind::of(vendor, product, gamepad.is_some(), &name);
    let held = match gamepad {
        Some(gamepad) => {
            let now = gamepad.GetCurrentReading()?;
            Held {
                buttons: from_gamepad(now.Buttons),
                sticks: [
                    vec2(now.LeftThumbstickX as f32, -now.LeftThumbstickY as f32),
                    vec2(now.RightThumbstickX as f32, -now.RightThumbstickY as f32),
                ],
                triggers: [now.LeftTrigger as f32, now.RightTrigger as f32],
            }
        }
        None if kind.lights_up() => {
            let mut buttons = vec![false; usize::try_from(raw.ButtonCount()?).unwrap_or(0)];
            let mut switches = vec![Switch::Center; usize::try_from(raw.SwitchCount()?).unwrap_or(0)];
            let mut axes = vec![0.5; usize::try_from(raw.AxisCount()?).unwrap_or(0)];
            let time = raw.GetCurrentReading(&mut buttons, &mut switches, &mut axes)?;
            // All zeros until it first sends something, which would be sticks in a corner.
            if time == 0 {
                Held::default()
            } else {
                from_raw(kind.is_playstation(), &buttons, switches.first().copied(), &axes)
            }
        }
        None => Held::default(),
    };
    Ok(Connected { kind, held: held.settled(), hidden: false })
}

fn from_gamepad(held: GamepadButtons) -> u16 {
    // In the order of `PAD_BUTTONS`.
    const ORDER: [GamepadButtons; PAD_BUTTONS.len()] = [
        GamepadButtons::LeftShoulder,
        GamepadButtons::RightShoulder,
        GamepadButtons::View,
        GamepadButtons::Menu,
        GamepadButtons::LeftThumbstick,
        GamepadButtons::RightThumbstick,
        GamepadButtons::DPadUp,
        GamepadButtons::DPadDown,
        GamepadButtons::DPadLeft,
        GamepadButtons::DPadRight,
        GamepadButtons::A,
        GamepadButtons::B,
        GamepadButtons::X,
        GamepadButtons::Y,
    ];
    bits(ORDER.map(|button| held.contains(button)))
}

fn bits(held: [bool; PAD_BUTTONS.len()]) -> u16 {
    held.iter().enumerate().fold(0, |mask, (bit, on)| mask | (u16::from(*on) << bit))
}

/// Controllers from Sony and Nintendo number their buttons in the same order, except for the four
/// on the right. Those go by where they are, as in games: the lowest one is A.
fn from_raw(playstation: bool, buttons: &[bool], pad: Option<Switch>, axes: &[f64]) -> Held {
    let on = |i: usize| buttons.get(i).copied().unwrap_or(false);
    let axis = |i: usize, rest: f64| axes.get(i).copied().unwrap_or(rest) as f32;
    let stick = |x: usize, y: usize| vec2(axis(x, 0.5), axis(y, 0.5)) * 2.0 - Vec2::splat(1.0);
    let pad = pad.unwrap_or(Switch::Center);
    let points = |ways: [Switch; 3]| ways.contains(&pad);
    let [a, b, x, y] = if playstation { [1, 2, 0, 3] } else { [0, 1, 2, 3] };
    Held {
        buttons: bits([
            on(4),
            on(5),
            on(8),
            on(9),
            on(10),
            on(11),
            points([Switch::Up, Switch::UpLeft, Switch::UpRight]),
            points([Switch::Down, Switch::DownLeft, Switch::DownRight]),
            points([Switch::Left, Switch::UpLeft, Switch::DownLeft]),
            points([Switch::Right, Switch::UpRight, Switch::DownRight]),
            on(a),
            on(b),
            on(x),
            on(y),
        ]),
        sticks: [stick(0, 1), if playstation { stick(2, 5) } else { stick(2, 3) }],
        triggers: if playstation {
            [axis(3, 0.0), axis(4, 0.0)]
        } else {
            [f32::from(on(6)), f32::from(on(7))]
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(held: Held) -> Vec<&'static str> {
        let on = |bit: usize| held.buttons & (1 << bit) != 0;
        PAD_BUTTONS.iter().enumerate().filter(|(bit, _)| on(*bit)).map(|(_, (id, _))| *id).collect()
    }

    fn pressed(numbers: &[usize]) -> Vec<bool> {
        (0..14).map(|i| numbers.contains(&i)).collect()
    }

    #[test]
    fn controllers_are_told_apart() {
        for (vendor, product, gamepad, expected) in [
            (MICROSOFT, 0x0b12, true, "Xbox controller"),
            (SONY, 0x0ce6, false, "PS5 controller"),
            (SONY, 0x0df2, true, "PS5 controller"),
            (SONY, 0x09cc, false, "PS4 controller"),
            (NINTENDO, 0x2009, false, "Nintendo controller"),
            (VALVE, 0x1142, false, "Steam Controller"),
            (VALVE, 0x1302, false, "Steam Controller"),
            (0x2dc8, 0x3106, true, "Pad X"),
            (0x1234, 1, false, "Pad X"),
        ] {
            let kind = Kind::of(vendor, product, gamepad, " Pad X ");
            assert_eq!(kind.name(), expected);
            let xbox_way = matches!(vendor, MICROSOFT | 0x2dc8);
            assert_eq!(kind.needs_steam_input(), !xbox_way, "{expected}");
        }
        assert_eq!(Kind::of(0x1234, 1, true, "").name(), "Controller");
    }

    #[test]
    fn a_steam_controller_is_found_among_all_devices() {
        let devices = |all: [(u16, u16); 2]| {
            all.map(|(vendor, product)| InputDevice { vendor, product, path: PathBuf::new() })
        };
        let found = from_steam(&devices([(MICROSOFT, 1), (VALVE, 0x1102)]));
        assert_eq!(found, Some(Kind::SteamController));
        // A headset from the same maker, and a mouse.
        assert_eq!(from_steam(&devices([(VALVE, 0x2102), (0x046d, 0xc08b)])), None);
    }

    #[test]
    fn buttons_are_read_the_same_from_every_controller() {
        let xbox = from_gamepad(
            GamepadButtons::LeftShoulder | GamepadButtons::View | GamepadButtons::A,
        );
        assert_eq!(names(Held { buttons: xbox, ..Held::default() }), ["LB", "Back", "A"]);
        let rest = [0.5, 0.5, 0.5, 0.0, 1.0, 0.0];
        let sony = from_raw(true, &pressed(&[1, 4, 8]), Some(Switch::DownLeft), &rest);
        assert_eq!(names(sony), ["LB", "Back", "Down", "Left", "A"]);
        assert_eq!(sony.sticks, [Vec2::ZERO, vec2(0.0, -1.0)]);
        assert_eq!(sony.triggers, [0.0, 1.0]);
        let nintendo = from_raw(false, &pressed(&[0, 5, 7, 9]), Some(Switch::Up), &[0.5; 4]);
        assert_eq!(names(nintendo), ["RB", "Start", "Up", "A"]);
        assert_eq!(nintendo.triggers, [0.0, 1.0]);
        // One that reports less than expected.
        assert_eq!(from_raw(true, &[], None, &[]), Held::default());
    }

    #[test]
    fn reports_from_sony_controllers_are_read() {
        // Sticks: left all the way right, right all the way up. Down and left, Cross, L1, Create.
        let sticks = [255, 128, 128, 0];
        let (first, second) = (0x20 | 5, 0x01 | 0x10);
        let report = |id: &[u8], state: &[u8], length: usize| {
            let mut all = [id, &sticks, state].concat();
            all.resize(length, 0);
            all
        };
        let [triggers_first, buttons_first] = [[0, 255, 9, first, second], [first, second, 0, 0, 255]];
        for (name, ps5, bytes) in [
            ("PS5, cable", true, report(&[0x01], &triggers_first, 64)),
            ("PS5, Bluetooth", true, report(&[0x01], &buttons_first, 78)),
            ("PS5, Bluetooth with Steam", true, report(&[0x31, 0x10], &triggers_first, 78)),
            ("PS4, cable", false, report(&[0x01], &buttons_first, 64)),
            ("PS4, Bluetooth", false, report(&[0x01], &buttons_first, 547)),
            ("PS4, Bluetooth with Steam", false, report(&[0x11, 0xc0, 0], &buttons_first, 547)),
        ] {
            let held = from_sony(ps5, &bytes).expect(name).settled();
            assert_eq!(names(held), ["LB", "Back", "Down", "Left", "A"], "{name}");
            assert_eq!(held.sticks, [vec2(1.0, 0.0), vec2(0.0, -1.0)], "{name}");
            assert_eq!(held.triggers, [0.0, 1.0], "{name}");
        }
        assert_eq!(from_sony(true, &[0x05; 64]), None);
        assert_eq!(from_sony(true, &[0x31, 0]), None, "cut short");
        assert_eq!(from_sony(false, &[]), None);
    }

    #[test]
    fn the_real_controller_is_shown_and_not_a_made_up_one() {
        let one = |id: &str, kind, buttons| {
            let held = Held { buttons, ..Held::default() };
            (id.to_owned(), Connected { kind, held, hidden: false })
        };
        let shown = |direct, listed| one_of(combine(direct, &[], listed), &mut None).unwrap();
        let made_up = || vec![one("x", Kind::Xbox, 0), one("same", Kind::Ps5, 0)];
        assert_eq!(shown(vec![one("p", Kind::Ps5, 0)], made_up()).kind, Kind::Ps5);
        assert_eq!(shown(vec![one("p", Kind::Ps5, 4)], made_up()).held.buttons, 4);
        // A second, real one from Xbox still gets its turn.
        assert_eq!(shown(vec![one("p", Kind::Ps5, 0)], vec![one("x", Kind::Xbox, 1)]).kind, Kind::Xbox);
        assert_eq!(shown(Vec::new(), made_up()).kind, Kind::Xbox);
        // Hidden by another program, until the made up one is used in its place.
        let hidden = |xbox| {
            let all = combine(Vec::new(), &[Kind::Ps5], vec![one("x", Kind::Xbox, xbox)]);
            one_of(all, &mut None).map(|one| (one.kind, one.hidden))
        };
        assert_eq!(hidden(0), Some((Kind::Ps5, true)));
        assert_eq!(hidden(1), Some((Kind::Xbox, false)));
    }

    #[test]
    fn a_stick_at_rest_changes_nothing() {
        let nearly = Held { sticks: [vec2(0.06, -0.09); 2], triggers: [0.01, 0.0], buttons: 0 };
        assert!(!nearly.settled().is_used());
        let corner = Held { sticks: [vec2(1.0, 1.0); 2], ..Held::default() }.settled();
        assert!(corner.sticks[0].length() < 1.03, "{corner:?}");
    }

    #[test]
    fn the_controller_in_use_is_shown() {
        let pads = |held: [u16; 2]| {
            let one = |kind, buttons| Connected {
                kind,
                held: Held { buttons, ..Held::default() },
                hidden: false,
            };
            vec![
                ("a".to_owned(), one(Kind::Xbox, held[0])),
                ("b".to_owned(), one(Kind::Ps5, held[1])),
            ]
        };
        let mut last = None;
        let mut shown = |held| one_of(pads(held), &mut last).unwrap().kind;
        assert_eq!(shown([0, 0]), Kind::Xbox);
        assert_eq!(shown([0, 1]), Kind::Ps5);
        assert_eq!(shown([0, 0]), Kind::Ps5, "stays after letting go");
        assert_eq!(shown([1, 1]), Kind::Ps5);
        assert_eq!(shown([1, 0]), Kind::Xbox);
        assert!(one_of(Vec::new(), &mut last).is_none());
    }

    #[test]
    fn asking_windows_works_without_a_controller() {
        // Whatever is connected to this PC, it must not fail or hang.
        let _ = (read_all(), from_steam(&win_shell::input_devices()));
        let (seen, stop) = (Mutex::default(), AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| run(&seen, &stop, &egui::Context::default()));
            let started = Instant::now();
            while *seen.lock().unwrap() == Seen::Looking {
                assert!(started.elapsed() < Duration::from_secs(20));
                std::thread::sleep(EVERY);
            }
            stop.store(true, Ordering::Relaxed);
        });
    }
}
