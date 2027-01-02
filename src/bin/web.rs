use std::{
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use perczakium_rts_trials::{
    example::{Config, TEAM_COUNT, TestWorld},
    game::Unit,
    sim_math::TICKS_PER_SECOND,
};

#[path = "web/api.rs"]
mod api;
#[path = "web/http.rs"]
mod http;
#[path = "web/snapshot.rs"]
mod snapshot;
use api::handle_api;
use snapshot::snapshot_json;

const DEFAULT_MAP_PRESET: usize = 2;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const STYLE_CSS: &str = include_str!("../../web/style.css");

struct SimulationMetrics {
    window_started: Instant,
    ticks_in_window: u32,
    update_time_ms: f64,
    peak_update_ms: f64,
    sim_tps: f64,
    tick_avg_ms: f64,
    tick_peak_ms: f64,
}

impl SimulationMetrics {
    fn new() -> Self {
        Self {
            window_started: Instant::now(),
            ticks_in_window: 0,
            update_time_ms: 0.0,
            peak_update_ms: 0.0,
            sim_tps: 0.0,
            tick_avg_ms: 0.0,
            tick_peak_ms: 0.0,
        }
    }

    fn record_tick(&mut self, elapsed: Duration) {
        let update_ms = elapsed.as_secs_f64() * 1000.0;
        self.ticks_in_window += 1;
        self.update_time_ms += update_ms;
        self.peak_update_ms = self.peak_update_ms.max(update_ms);

        let now = Instant::now();
        let window_seconds = now.duration_since(self.window_started).as_secs_f64();
        if window_seconds >= 1.0 {
            self.sim_tps = self.ticks_in_window as f64 / window_seconds;
            self.tick_avg_ms = self.update_time_ms / self.ticks_in_window as f64;
            self.tick_peak_ms = self.peak_update_ms;
            self.window_started = now;
            self.ticks_in_window = 0;
            self.update_time_ms = 0.0;
            self.peak_update_ms = 0.0;
        }
    }
}

struct ServerState {
    world: TestWorld,
    world_width: i32,
    world_height: i32,
    metrics: SimulationMetrics,
    sandbox: bool,
}

fn map_dimensions(map_preset: usize, portrait: bool) -> (i32, i32) {
    let (width, height) = match map_preset {
        0 => (960, 544),
        1 => (1360, 768),
        2 => (1920, 1080),
        3 => (2720, 1528),
        4 => (3840, 2160),
        _ => unreachable!("map preset is validated by the API"),
    };
    if portrait {
        (height, width)
    } else {
        (width, height)
    }
}

fn create_state(
    total_units: usize,
    map_preset: usize,
    portrait: bool,
    players: usize,
    sandbox: bool,
) -> ServerState {
    let (world_width, world_height) = map_dimensions(map_preset, portrait);
    let world = TestWorld::with_players(
        Config {
            width: world_width,
            height: world_height,
            units_per_team: i32::try_from(total_units / TEAM_COUNT).expect("unit count fits i32"),
        },
        players,
        perczakium_rts_trials::example::fresh_seed(),
    );
    eprintln!(
        "Web server simulation: {} units on a {}x{} map",
        world.game.entities.query::<&Unit>().iter().count(),
        world_width,
        world_height
    );
    ServerState {
        world,
        world_width,
        world_height,
        metrics: SimulationMetrics::new(),
        sandbox,
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    );
    http::write_all(stream, &[headers.as_bytes(), body])
}

fn serve_connection(
    mut stream: TcpStream,
    state: Arc<Mutex<ServerState>>,
    auth: Option<&str>,
) -> std::io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let request = match http::read_request(&mut stream, auth) {
        Ok(request) => request,
        Err(http::Rejection::Io(error)) => return Err(error),
        Err(http::Rejection::Status(status)) => {
            if status == "401 Unauthorized" {
                return http::write_all(&mut stream, &[b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"RTS\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
            }
            return write_response(
                &mut stream,
                status,
                "text/plain; charset=utf-8",
                status.as_bytes(),
            );
        }
    };
    let method = request.method.as_str();
    let path = request.path.as_str();
    let body = request.body;

    match (method, path) {
        ("GET", "/") => write_response(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
        ),
        ("GET", "/style.css") => write_response(
            &mut stream,
            "200 OK",
            "text/css; charset=utf-8",
            STYLE_CSS.as_bytes(),
        ),
        ("GET", "/keybinds.js") => {
            let json = perczakium_rts_trials::keybinds::Keybinds::configured_json()
                .map_err(|e| std::io::Error::other(format!("keybinds.json: {e}")))?;
            let script = format!(
                "const KEYBINDS = {json};\n{}",
                include_str!("../../web/keybinds.js")
            );
            write_response(
                &mut stream,
                "200 OK",
                "application/javascript; charset=utf-8",
                script.as_bytes(),
            )
        }
        ("GET", "/api/state") => {
            let result = state
                .lock()
                .map(|mut state| snapshot_json(&mut state))
                .unwrap_or_else(|_| "{\"error\":\"simulation state lock poisoned\"}".to_owned());
            write_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                result.as_bytes(),
            )
        }
        ("POST", path) if path.starts_with("/api/") => match handle_api(path, &body, &state) {
            Ok(result) => write_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                result.as_bytes(),
            ),
            Err(error) => {
                let result = serde_json::json!({"error": error}).to_string();
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    result.as_bytes(),
                )
            }
        },
        ("OPTIONS", _) => write_response(&mut stream, "204 No Content", "text/plain", b""),
        _ => write_response(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
        ),
    }
}

fn main() -> std::io::Result<()> {
    let mut bind = "127.0.0.1:8080".to_owned();
    let mut sandbox = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!(
                "Usage: cargo run --release --bin web -- [--bind ADDRESS] [--sandbox]\nDefault address: 127.0.0.1:8080"
            );
            return Ok(());
        }
        if arg == "--sandbox" {
            sandbox = true;
        } else if arg == "--bind" {
            bind = args.next().unwrap_or_else(|| "127.0.0.1:8080".to_owned());
        } else if let Some(value) = arg.strip_prefix("--bind=") {
            bind = value.to_owned();
        }
    }

    perczakium_rts_trials::keybinds::Keybinds::configured_json()
        .map_err(|e| std::io::Error::other(format!("keybinds.json: {e}")))?;
    let listener = TcpListener::bind(bind.as_str())?;
    let password = std::env::var("PERCZAKIUM_WEB_TOKEN").ok();
    let auth = match password {
        Some(password) if password.len() >= 16 => {
            use base64::Engine;
            Some(format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("rts:{password}"))
            ))
        }
        None if listener.local_addr()?.ip().is_loopback() => None,
        _ => {
            return Err(std::io::Error::other(
                "set PERCZAKIUM_WEB_TOKEN to at least 16 characters for non-loopback access",
            ));
        }
    };
    let auth = Arc::new(auth);
    let state = Arc::new(Mutex::new(create_state(
        Config::default().units_per_team as usize * TEAM_COUNT,
        DEFAULT_MAP_PRESET,
        false,
        TEAM_COUNT,
        sandbox,
    )));
    let simulation_state = Arc::clone(&state);
    thread::spawn(move || {
        let tick_duration = Duration::from_secs_f64(1.0 / TICKS_PER_SECOND as f64);
        let mut deadline = Instant::now();
        loop {
            match simulation_state.lock() {
                Ok(mut state) => {
                    let tick_started = Instant::now();
                    state.world.game.update();
                    state.metrics.record_tick(tick_started.elapsed());
                }
                Err(_) => return,
            }
            deadline += tick_duration;
            let now = Instant::now();
            if deadline > now {
                thread::sleep(deadline - now);
            } else {
                deadline = now;
            }
        }
    });

    let browser_address = if bind.starts_with("0.0.0.0:") {
        bind.replacen("0.0.0.0", "127.0.0.1", 1)
    } else {
        bind.clone()
    };
    println!("RTS browser viewer: http://{browser_address}");
    println!("Listening on {bind}. Press Ctrl+C to stop.");
    let active = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                if active.load(Ordering::Relaxed) >= 16 {
                    continue;
                }
                active.fetch_add(1, Ordering::Relaxed);
                let active = Arc::clone(&active);
                let state = Arc::clone(&state);
                let auth = Arc::clone(&auth);
                let slot = http::ConnectionSlot(active);
                if let Err(error) = thread::Builder::new().spawn(move || {
                    let _slot = slot;
                    if let Err(error) = serve_connection(stream, state, auth.as_deref()) {
                        eprintln!("HTTP connection failed: {error}");
                    }
                }) {
                    eprintln!("HTTP worker failed: {error}");
                }
            }
            Err(error) => eprintln!("HTTP accept failed: {error}"),
        }
    }
    Ok(())
}
