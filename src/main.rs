#![windows_subsystem = "windows"]

mod address;
mod browser;
mod store;
mod tab;
mod update;

use browser::Browser;
use serde::Deserialize;
use std::time::{Duration, Instant};
use tao::{
    dpi::LogicalSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::IconExtWindows,
    window::{Icon, WindowBuilder},
};

pub type Proxy = EventLoopProxy<Msg>;

/// Actions demandées par la barre d'outils ou par un raccourci clavier.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
pub enum Cmd {
    Ready,
    New,
    Close { id: u32 },
    CloseActive,
    Reopen,
    Select { id: u32 },
    Next,
    Prev,
    Index { n: usize },
    Go { text: String },
    Suggest { text: String },
    Back,
    Forward,
    Reload,
    Stop,
    Home,
    Favorite,
    FocusAddress,
    Fullscreen,
    Menu { open: bool },
    ClearData,
    CheckUpdate,
    Restart,
}

/// Ce que les onglets signalent.
#[derive(Debug)]
pub enum TabEvent {
    Title(String),
    Url(String),
    Icon(String),
    History { back: bool, forward: bool },
    Loading(bool),
    Fullscreen(bool),
}

#[derive(Debug)]
pub enum Msg {
    Cmd(Cmd),
    Tab(u32, TabEvent),
    Open(String),
    /// `manual` : l'utilisateur a cliqué, il attend une réponse même négative.
    Update { manual: bool, result: Result<Option<semver::Version>, String> },
    AutoUpdate,
}

fn main() {
    // Lu avant toute mise à jour, qui déplace l'exécutable en cours.
    let exe = std::env::current_exe().ok();
    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Rustique")
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .with_min_inner_size(LogicalSize::new(480.0, 320.0))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .expect("création de la fenêtre");

    let ticker = proxy.clone();
    std::thread::spawn(move || {
        while ticker.send_event(Msg::AutoUpdate).is_ok() {
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });

    let mut browser = Browser::new(window, proxy, std::env::args().nth(1));
    let mut save_at: Option<Instant> = None;
    let mut closing = false;

    event_loop.run(move |event, _, flow| {
        // Des événements arrivent encore après la demande de sortie : on ne sort qu'une fois.
        if closing {
            return;
        }
        match event {
            Event::UserEvent(msg) => browser.handle(msg),
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => browser.quit = true,
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => browser.layout(),
                WindowEvent::Focused(true) => browser.focus_default(),
                _ => {}
            },
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                save_at = None;
                browser.save();
            }
            _ => {}
        }
        if browser.quit {
            closing = true;
            browser.save();
            if browser.restart
                && let Some(exe) = &exe
            {
                let _ = std::process::Command::new(exe).spawn();
            }
            *flow = ControlFlow::Exit;
            return;
        }
        // Les écritures sont regroupées : au plus une toutes les deux secondes.
        if browser.dirty && save_at.is_none() {
            save_at = Some(Instant::now() + Duration::from_secs(2));
        }
        *flow = save_at.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
    });
}
