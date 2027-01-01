//! Native launcher. CLI and menu both produce the same session request.
use std::net::{SocketAddr, ToSocketAddrs};

use macroquad::prelude::*;
use perczakium_rts_trials::{example::TEAM_COUNT, net::DEFAULT_PORT};

pub const USAGE: &str = "usage: [--offline | --sandbox | --host [players] | --join address[:port]]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Offline,
    Sandbox,
    Host(usize),
    Join(String),
}

impl Launch {
    pub fn from_args(args: &[&str]) -> Result<Option<Self>, String> {
        let launch = match args {
            [] => return Ok(None),
            ["--offline"] => Self::Offline,
            ["--sandbox"] => Self::Sandbox,
            ["--host", rest @ ..] if rest.len() <= 1 => {
                let players = rest.first().map_or(Ok(2), |n| n.parse());
                let players = players
                    .ok()
                    .filter(|n| (1..=TEAM_COUNT).contains(n))
                    .ok_or(USAGE)?;
                Self::Host(players)
            }
            ["--join", address] => Self::Join(address.to_string()),
            _ => return Err(USAGE.into()),
        };
        Ok(Some(launch))
    }
}

pub fn resolve_address(address: &str) -> Result<SocketAddr, String> {
    address
        .to_socket_addrs()
        .or_else(|_| (address, DEFAULT_PORT).to_socket_addrs())
        .map_err(|e| e.to_string())?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| "no IPv4 address".into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Offline,
    Sandbox,
    Host,
    Join,
}

const MODES: [Mode; 4] = [Mode::Offline, Mode::Sandbox, Mode::Host, Mode::Join];

pub struct MainMenu {
    mode: Mode,
    players: usize,
    address: String,
    select_address: bool,
    pub error: Option<String>,
}

impl Default for MainMenu {
    fn default() -> Self {
        Self {
            mode: Mode::Offline,
            players: 2,
            address: String::new(),
            select_address: false,
            error: None,
        }
    }
}

impl MainMenu {
    fn select(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.select_address = false;
        self.error = None;
    }

    fn launch(&self) -> Result<Launch, String> {
        match self.mode {
            Mode::Offline => Ok(Launch::Offline),
            Mode::Sandbox => Ok(Launch::Sandbox),
            Mode::Host => Ok(Launch::Host(self.players)),
            Mode::Join if self.address.trim().is_empty() => Err("Enter a server address.".into()),
            Mode::Join => Ok(Launch::Join(self.address.trim().into())),
        }
    }

    fn edit_address(&mut self) {
        let ctrl = is_key_down(KeyCode::LeftControl)
            || is_key_down(KeyCode::RightControl)
            || is_key_down(KeyCode::LeftSuper)
            || is_key_down(KeyCode::RightSuper);
        if ctrl && is_key_pressed(KeyCode::A) {
            self.select_address = true;
        }
        if ctrl && is_key_pressed(KeyCode::V) {
            if let Some(value) = macroquad::miniquad::window::clipboard_get() {
                self.address = value
                    .trim()
                    .chars()
                    .filter(|c| c.is_ascii_graphic())
                    .take(300)
                    .collect();
                self.select_address = false;
                self.error = None;
            }
        }
        if is_key_pressed(KeyCode::Backspace) {
            if self.select_address {
                self.address.clear();
            } else {
                self.address.pop();
            }
            self.select_address = false;
            self.error = None;
        }
        while let Some(c) = get_char_pressed() {
            if ctrl || !c.is_ascii_graphic() {
                continue;
            }
            if self.select_address {
                self.address.clear();
                self.select_address = false;
            }
            if self.address.len() < 300 {
                self.address.push(c);
                self.error = None;
            }
        }
    }

    pub async fn show(&mut self, fullscreen: &mut bool) -> Option<Launch> {
        loop {
            if is_quit_requested() || is_key_pressed(KeyCode::Escape) {
                return None;
            }
            toggle_fullscreen(fullscreen);
            let ui = Panel::new();
            ui.draw("Perczakium", "Choose a game mode");
            if is_key_pressed(KeyCode::Tab) {
                let i = MODES.iter().position(|m| *m == self.mode).unwrap();
                let step = if is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift) {
                    MODES.len() - 1
                } else {
                    1
                };
                self.select(MODES[(i + step) % MODES.len()]);
            }
            for (i, (mode, label)) in MODES
                .into_iter()
                .zip(["Offline", "Sandbox", "Host game", "Join game"])
                .enumerate()
            {
                if ui.button(
                    24.0 + (i % 2) as f32 * 220.0,
                    112.0 + (i / 2) as f32 * 54.0,
                    212.0,
                    46.0,
                    label,
                    self.mode == mode,
                ) {
                    self.select(mode);
                }
            }
            let description = match self.mode {
                Mode::Offline => "Local game. Control all four teams.",
                Mode::Sandbox => "Local game with wall editing and debug tools.",
                Mode::Host => "Start a multiplayer game on this device.",
                Mode::Join => "Connect to an existing multiplayer game.",
            };
            ui.label(description, 24.0, 250.0, 18.0, MUTED);
            if self.mode != Mode::Join {
                while get_char_pressed().is_some() {}
            }
            match self.mode {
                Mode::Host => {
                    ui.label("Players (including you)", 24.0, 284.0, 18.0, WHITE);
                    for n in 1..=TEAM_COUNT {
                        let w = 432.0 / TEAM_COUNT as f32;
                        if ui.button(
                            24.0 + (n - 1) as f32 * w,
                            296.0,
                            w - 6.0,
                            42.0,
                            &n.to_string(),
                            self.players == n,
                        ) {
                            self.players = n;
                            self.error = None;
                        }
                    }
                    if is_key_pressed(KeyCode::Left) {
                        self.players = self.players.saturating_sub(1).max(1);
                        self.error = None;
                    }
                    if is_key_pressed(KeyCode::Right) {
                        self.players = (self.players + 1).min(TEAM_COUNT);
                        self.error = None;
                    }
                    ui.label(
                        &format!("UDP port {DEFAULT_PORT}"),
                        24.0,
                        360.0,
                        16.0,
                        MUTED,
                    );
                }
                Mode::Join => {
                    self.edit_address();
                    ui.label("Server address", 24.0, 284.0, 18.0, WHITE);
                    let r = ui.rect(24.0, 296.0, 432.0, 42.0);
                    ui.fill(r, SURFACE);
                    ui.outline(r, ACCENT);
                    let shown = if self.address.is_empty() {
                        "192.168.1.10:5000"
                    } else {
                        &self.address
                    };
                    if self.select_address && !self.address.is_empty() {
                        ui.fill(ui.rect(30.0, 301.0, 420.0, 32.0), ACTIVE);
                    }
                    // Keep the end of long addresses visible without drawing outside the field.
                    let max_width = r.w - 24.0 * ui.scale;
                    let mut visible = shown;
                    while measure_text(visible, None, (20.0 * ui.scale).max(1.0) as u16, 1.0).width
                        > max_width
                        && !visible.is_empty()
                    {
                        visible = &visible[1..];
                    }
                    ui.label(
                        visible,
                        36.0,
                        323.0,
                        20.0,
                        if self.address.is_empty() {
                            MUTED
                        } else {
                            WHITE
                        },
                    );
                    if !self.select_address && (get_time() * 2.0) as u64 % 2 == 0 {
                        let width = if self.address.is_empty() {
                            0.0
                        } else {
                            measure_text(visible, None, (20.0 * ui.scale).max(1.0) as u16, 1.0)
                                .width
                        };
                        let x = r.x + 12.0 * ui.scale + width;
                        draw_line(
                            x,
                            r.y + 10.0 * ui.scale,
                            x,
                            r.y + 32.0 * ui.scale,
                            ui.scale.max(1.0),
                            ACCENT,
                        );
                    }
                    ui.label(
                        &format!("Hostname or IPv4, port optional (default {DEFAULT_PORT})"),
                        24.0,
                        360.0,
                        16.0,
                        MUTED,
                    );
                }
                _ => {}
            }
            if let Some(error) = &self.error {
                ui.label(error, 24.0, 391.0, 17.0, ERROR);
            }
            let start = ui.button(
                24.0,
                404.0,
                320.0,
                48.0,
                match self.mode {
                    Mode::Host => "Host",
                    Mode::Join => "Connect",
                    _ => "Play",
                },
                true,
            );
            if ui.button(352.0, 404.0, 104.0, 48.0, "Quit", false) {
                return None;
            }
            ui.label(
                "Tab: mode   Enter: start   F11: fullscreen",
                24.0,
                478.0,
                15.0,
                MUTED,
            );
            if start || is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::KpEnter) {
                match self.launch() {
                    Ok(launch) => {
                        self.error = None;
                        next_frame().await;
                        return Some(launch);
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            next_frame().await;
        }
    }
}

pub fn toggle_fullscreen(fullscreen: &mut bool) {
    if is_key_pressed(KeyCode::F11) {
        *fullscreen = !*fullscreen;
        macroquad::miniquad::window::set_fullscreen(*fullscreen);
    }
}

// Returns true if the user requests cancellation. Called while connection work is in flight.
pub fn waiting(title: &str, message: &str, fullscreen: &mut bool) -> bool {
    toggle_fullscreen(fullscreen);
    while get_char_pressed().is_some() {}
    let ui = Panel::new();
    ui.draw(title, message);
    ui.label("Escape to cancel", 24.0, 478.0, 15.0, MUTED);
    ui.button(24.0, 404.0, 432.0, 48.0, "Cancel", false) || is_key_pressed(KeyCode::Escape)
}

const BG: Color = Color::new(0.055, 0.075, 0.082, 1.0);
const PANEL: Color = Color::new(0.10, 0.13, 0.14, 1.0);
const SURFACE: Color = Color::new(0.14, 0.18, 0.19, 1.0);
const HOVER: Color = Color::new(0.20, 0.25, 0.25, 1.0);
const ACTIVE: Color = Color::new(0.19, 0.34, 0.30, 1.0);
const ACCENT: Color = Color::new(0.45, 0.79, 0.65, 1.0);
const MUTED: Color = Color::new(0.64, 0.71, 0.71, 1.0);
const ERROR: Color = Color::new(1.0, 0.50, 0.48, 1.0);

struct Panel {
    origin: Vec2,
    scale: f32,
}

impl Panel {
    fn new() -> Self {
        let size = vec2(screen_width(), screen_height());
        let scale = (size.x / 512.0).min(size.y / 520.0).min(1.25).max(0.01);
        Self {
            origin: (size - vec2(480.0, 496.0) * scale) / 2.0,
            scale,
        }
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(
            self.origin.x + x * self.scale,
            self.origin.y + y * self.scale,
            w * self.scale,
            h * self.scale,
        )
    }
    fn fill(&self, r: Rect, color: Color) {
        draw_rectangle(r.x, r.y, r.w, r.h, color);
    }
    fn outline(&self, r: Rect, color: Color) {
        draw_rectangle_lines(r.x, r.y, r.w, r.h, self.scale.max(1.0), color);
    }
    fn label(&self, label: &str, x: f32, y: f32, size: f32, color: Color) {
        super::draw_fit_text(
            label,
            self.origin.x + x * self.scale,
            self.origin.y + y * self.scale,
            (456.0 - x) * self.scale,
            size * self.scale,
            color,
        );
    }
    fn draw(&self, title: &str, subtitle: &str) {
        clear_background(BG);
        self.fill(self.rect(0.0, 0.0, 480.0, 496.0), PANEL);
        self.outline(self.rect(0.0, 0.0, 480.0, 496.0), SURFACE);
        self.fill(self.rect(0.0, 0.0, 480.0, 3.0), ACCENT);
        self.label(title, 24.0, 54.0, 36.0, WHITE);
        self.label(subtitle, 24.0, 82.0, 19.0, MUTED);
    }
    fn button(&self, x: f32, y: f32, w: f32, h: f32, label: &str, active: bool) -> bool {
        let r = self.rect(x, y, w, h);
        let hover = r.contains(mouse_position().into());
        self.fill(
            r,
            if hover {
                HOVER
            } else if active {
                ACTIVE
            } else {
                SURFACE
            },
        );
        self.outline(r, if active { ACCENT } else { HOVER });
        let size = 21.0 * self.scale;
        let measured = measure_text(label, None, size.max(1.0) as u16, 1.0);
        draw_text(
            label,
            r.x + (r.w - measured.width) / 2.0,
            r.y + r.h / 2.0 + size * 0.25,
            size,
            WHITE,
        );
        hover && is_mouse_button_pressed(MouseButton::Left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_modes_remain_available() {
        for (args, expected) in [
            (vec![], None),
            (vec!["--offline"], Some(Launch::Offline)),
            (vec!["--sandbox"], Some(Launch::Sandbox)),
            (vec!["--host"], Some(Launch::Host(2))),
            (vec!["--host", "1"], Some(Launch::Host(1))),
            (vec!["--host", "4"], Some(Launch::Host(4))),
            (
                vec!["--join", "localhost:5050"],
                Some(Launch::Join("localhost:5050".into())),
            ),
        ] {
            assert_eq!(Launch::from_args(&args), Ok(expected));
        }
        for args in [
            vec!["--host", "0"],
            vec!["--host", "5"],
            vec!["--host", "x"],
            vec!["--join"],
            vec!["--sandbox", "extra"],
        ] {
            assert!(Launch::from_args(&args).is_err());
        }
    }

    #[test]
    fn address_accepts_default_and_explicit_ports() {
        assert_eq!(
            resolve_address("127.0.0.1"),
            Ok(([127, 0, 0, 1], DEFAULT_PORT).into())
        );
        assert_eq!(
            resolve_address("127.0.0.1:5050"),
            Ok(([127, 0, 0, 1], 5050).into())
        );
    }

    #[test]
    fn menu_produces_the_same_requests() {
        let mut menu = MainMenu::default();
        assert_eq!(menu.launch(), Ok(Launch::Offline));
        menu.select(Mode::Sandbox);
        assert_eq!(menu.launch(), Ok(Launch::Sandbox));
        menu.select(Mode::Host);
        assert_eq!(menu.launch(), Ok(Launch::Host(2)));
        menu.players = TEAM_COUNT;
        assert_eq!(menu.launch(), Ok(Launch::Host(TEAM_COUNT)));
        menu.select(Mode::Join);
        assert!(menu.launch().is_err());
        menu.address = " localhost:5050 ".into();
        assert_eq!(menu.launch(), Ok(Launch::Join("localhost:5050".into())));
    }
}
