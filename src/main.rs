#![windows_subsystem = "windows"]

mod address;
mod browser;
mod engine;
mod extensions;
mod instance;
mod settings;
mod store;
mod system;
mod tab;
mod update;

use browser::Browser;
use engine::{SitePermission, Wipe};
use extensions::Extension;
use serde::Deserialize;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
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
    CheckUpdate,
    Restart,
    OpenUrl { url: String },
    // Page des paramètres
    PageReady,
    OpenSettings { section: String },
    Set { key: String, value: serde_json::Value },
    ResetSettings,
    PickDownloads,
    Wipe { what: Wipe },
    DefaultBrowser,
    ForgetPermission { origin: String, kind: i32 },
    History { text: String },
    RemoveHistory { url: String },
    RemoveFavorite { url: String },
    RenameFavorite { url: String, title: String },
    ImportFavorites,
    ExportFavorites,
    // Extensions
    AddExtension { text: String },
    LoadExtension,
    AnswerExtension { accept: bool },
    RemoveExtension { id: String },
    EnableExtension { id: String, on: bool },
    ExtensionPopup { id: String },
    ExtensionOptions { id: String },
    UpdateExtensions,
}

/// Ce que les onglets signalent.
#[derive(Debug)]
pub enum TabEvent {
    Title(String),
    Url(String),
    Icon(String),
    History { back: bool, forward: bool },
    Loading(bool),
    /// Fin du chargement, réussi ou non.
    Loaded(bool),
    /// Page `http://` arrêtée pour essayer en HTTPS.
    Insecure(String),
    Close,
    /// Réponse de la page avant une mise en veille.
    Probed(tab::Probe),
    /// La même, avec les pages précédentes et suivantes.
    Visited(tab::Probe, String),
    /// Retour à une page d'avant la veille, avec les pages que la vue connaît.
    Rewind(String),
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
    /// Rustique a été relancé, avec ou sans adresse.
    Raise(String),
    Notice(String),
    PopupBlocked,
    SaveAs(usize, Option<PathBuf>),
    DownloadFolder(PathBuf),
    Imported(Vec<store::Page>),
    Permissions(Vec<SitePermission>),
    PermissionsChanged,
    /// Extension prête sur le disque, pas encore active.
    ExtensionFetched { manual: bool, result: Result<Option<Extension>, String> },
    ExtensionAdded(Result<Extension, String>),
    Extensions(Vec<(String, bool)>),
    ExtensionsChanged,
    PopupSize(f64, f64),
    PopupClosed,
    Exit,
}

fn main() {
    // Lu avant toute mise à jour, qui déplace l'exécutable en cours.
    let exe = std::env::current_exe().ok();
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|a| a == instance::AFTER).is_some() {
        if let Some(pid) = args.next().and_then(|p| p.parse().ok()) {
            instance::wait_for(pid);
        }
    } else if instance::hand_over(args.peek().map_or("", String::as_str)) {
        return;
    }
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

    instance::listen(proxy.clone());
    let mut running = Some(Browser::new(window, proxy, args.next()));
    let mut save_at: Option<Instant> = None;

    event_loop.run(move |event, _, flow| {
        // Des événements arrivent encore après la demande de sortie : on ne sort qu'une fois.
        let Some(browser) = &mut running else { return };
        match event {
            Event::UserEvent(msg) => browser.handle(msg),
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => browser.close_window(),
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => browser.layout(),
                WindowEvent::Focused(true) => browser.focus_default(),
                _ => {}
            },
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let now = Instant::now();
                if save_at.is_some_and(|t| now >= t) {
                    save_at = None;
                    browser.save();
                }
                if browser.next_sleep().is_some_and(|t| now >= t) {
                    browser.sleep_due();
                }
            }
            _ => {}
        }
        if browser.quit {
            browser.save();
            let restart = browser.restart;
            // Ferme les vues une à une : sinon des processus WebView2 peuvent rester en vie.
            drop(running.take());
            if restart
                && let Some(exe) = &exe
            {
                let _ = std::process::Command::new(exe)
                    .args([instance::AFTER, &std::process::id().to_string()])
                    .spawn();
            }
            *flow = ControlFlow::Exit;
            return;
        }
        // Les écritures sont regroupées : au plus une toutes les deux secondes.
        if browser.dirty && save_at.is_none() {
            save_at = Some(Instant::now() + Duration::from_secs(2));
        }
        let next = save_at.into_iter().chain(browser.next_sleep()).min();
        *flow = next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
    });
}
