pub mod api;
pub mod app;
pub mod branding;
pub mod command;
pub mod components;
pub mod context;
pub mod event;
pub mod file_index;
pub mod hooks;
pub mod memory;
pub mod router;
pub mod terminal;
pub mod theme;
pub mod trace;
pub mod ui;

pub use api::ApiClient;
pub use app::App;
pub use event::Event;
pub use router::{Route, Router};
pub use terminal::{reset_title, set_session_title, set_title};
pub use theme::Theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TuiExit {
    Exit {
        session_id: Option<String>,
    },
    Detach {
        session_id: Option<String>,
    },
    /// The local server stopped answering after a successful connection, most
    /// likely because it was killed (for example by the OOM killer). The CLI
    /// prints a resume hint so the session can be reopened by id.
    ServerLost {
        session_id: Option<String>,
    },
}

fn setup_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::event::DisableMouseCapture,
        );
        eprintln!("\n\nPANIC: {}", panic_info);
    }));
}

/// Background `--continue` resolution state shared between the CLI and TUI
/// (`BUG-143` stage C).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionResolution {
    Pending,
    Resolved(Option<String>),
    Failed(String),
}

/// Server readiness resolved asynchronously by the CLI (`BUG-143` stage B).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerReadiness {
    Connecting,
    Ready,
    Failed(String),
}

pub type SharedServerReadiness = std::sync::Arc<std::sync::Mutex<ServerReadiness>>;

#[derive(Clone, Debug, Default)]
pub struct TuiLaunch {
    pub base_url: String,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub agent: Option<String>,
    pub session: Option<String>,
    /// When set, the CLI is resolving `--continue` in the background while the
    /// prompt is already interactive.
    pub continue_resolution: Option<std::sync::Arc<std::sync::Mutex<SessionResolution>>>,
    /// When set (local spawned server), readiness is monitored asynchronously
    /// and the TUI starts before `/health` succeeds.
    pub server_readiness: Option<SharedServerReadiness>,
}

pub fn run_tui(launch: TuiLaunch) -> anyhow::Result<TuiExit> {
    setup_panic_hook();
    trace::startup_phase("tui_start");
    trace::init();

    let mut app = App::new(launch)?;
    app.run()
}
