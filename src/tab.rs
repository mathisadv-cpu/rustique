//! Un onglet : une vue WebView2 et les événements qu'elle envoie.

use crate::{Cmd, Msg, Proxy, TabEvent, address, settings::Settings};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::Instant,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::*,
    core::{BOOL, HSTRING, Interface, PWSTR, Result},
};
use wry::{WebView, WebViewExtWindows};

type Save = (ICoreWebView2DownloadStartingEventArgs, ICoreWebView2Deferral);

/// Ce que les pages consultent au moment où elles agissent.
#[derive(Default)]
pub struct Shared {
    pub settings: RefCell<Settings>,
    /// Sites sans HTTPS, pour ne pas insister.
    pub no_https: RefCell<HashSet<String>>,
    /// Téléchargements en attente d'un emplacement.
    saves: RefCell<Vec<Option<Save>>>,
    /// Téléchargements lancés par chaque onglet.
    downloads: RefCell<HashMap<u32, Vec<ICoreWebView2DownloadOperation>>>,
    /// Onglets qui ont ouvert une fenêtre et peuvent en attendre une réponse.
    openers: RefCell<HashSet<u32>>,
}

impl Shared {
    /// Libérer cet onglet couperait-il un téléchargement ou une fenêtre de connexion ?
    pub fn is_busy(&self, id: u32) -> bool {
        let running = |op: &ICoreWebView2DownloadOperation| {
            let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
            unsafe { op.State(&mut state).is_ok() && state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS }
        };
        self.openers.borrow().contains(&id)
            || self.downloads.borrow().get(&id).is_some_and(|list| list.iter().any(running))
    }

    pub fn forget(&self, id: u32) {
        self.openers.borrow_mut().remove(&id);
        self.downloads.borrow_mut().remove(&id);
    }

    /// Reprend un téléchargement ; sans chemin, il est annulé.
    pub fn save_as(&self, index: usize, path: Option<PathBuf>) {
        let Some((args, deferral)) = self.saves.borrow_mut().get_mut(index).and_then(Option::take) else { return };
        unsafe {
            let _ = match path {
                Some(path) => args.SetResultFilePath(&HSTRING::from(path.as_path())),
                None => args.SetCancel(true),
            };
            let _ = deferral.Complete();
        }
    }
}

/// État d'une page juste avant sa mise en veille.
#[derive(Debug, Deserialize)]
pub struct Probe {
    pub media: bool,
    pub typed: bool,
    pub x: f64,
    pub y: f64,
    pub origin: String,
    /// `sessionStorage` en JSON ; `None` s'il est trop gros.
    pub store: Option<String>,
}

/// Ce qu'il faut remettre au réveil.
#[derive(Default)]
pub struct Asleep {
    pub x: f64,
    pub y: f64,
    pub origin: String,
    pub store: String,
}

impl Asleep {
    /// Remet la session du site avant que ses scripts ne la cherchent.
    pub fn script(&self) -> Option<String> {
        let text = |s: &str| serde_json::Value::from(s).to_string();
        (!self.store.is_empty()).then(|| {
            format!(
                "if(self===top&&location.origin==={}&&!sessionStorage.length)Object.entries(JSON.parse({})).forEach(([k,v])=>sessionStorage.setItem(k,v))",
                text(&self.origin),
                text(&self.store)
            )
        })
    }

    /// Revient à la même hauteur, même si la page se remplit petit à petit.
    pub fn scroll(&self) -> String {
        format!(
            "(()=>{{let n=0;addEventListener('wheel',()=>n=99,{{once:true,passive:true}});const f=()=>{{if(n<12){{scrollTo({},{});if(Math.abs(scrollY-{})>2){{n++;setTimeout(f,200)}}}}}};f()}})()",
            self.x, self.y, self.y
        )
    }
}

pub struct Tab {
    pub id: u32,
    /// `None` tant que l'onglet restauré n'a pas été affiché.
    pub view: Option<WebView>,
    pub title: String,
    pub url: String,
    pub icon: String,
    pub back: bool,
    pub forward: bool,
    pub loading: bool,
    /// Hôte dont on tente la version HTTPS.
    pub upgrading: Option<String>,
    /// Moment où l'onglet a été caché.
    pub hidden: Option<Instant>,
    /// Pas de nouvelle tentative de veille avant ce moment.
    pub retry: Option<Instant>,
    /// Présent de la mise en veille jusqu'à la fin du réveil.
    pub asleep: Option<Asleep>,
    pub restore_script: Rc<RefCell<String>>,
    /// Pages d'avant et d'après la veille, que la nouvelle vue ne connaît pas.
    pub past: Vec<String>,
    pub future: Vec<String>,
    /// Un « précédent » ou « suivant » est en cours.
    pub moving: bool,
}

impl Tab {
    pub fn new(id: u32, title: String, url: String) -> Self {
        Self {
            id,
            view: None,
            title,
            url,
            icon: String::new(),
            back: false,
            forward: false,
            loading: false,
            upgrading: None,
            hidden: None,
            retry: None,
            asleep: None,
            restore_script: Rc::default(),
            past: vec![],
            future: vec![],
            moving: false,
        }
    }

    pub fn load(&mut self, url: String) {
        if let Some(view) = &self.view {
            let _ = view.load_url(&url);
        }
        self.url = url;
    }

    pub fn stop(&self) {
        if let Some(view) = &self.view {
            unsafe {
                let _ = view.webview().Stop();
            }
        }
    }
}

pub fn read(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut s = PWSTR::null();
    get(&mut s)?;
    Ok(take_pwstr(s))
}

pub fn watch(view: &WebView, id: u32, shared: &Rc<Shared>, proxy: &Proxy) -> Result<()> {
    let core = view.webview();
    let sender = || {
        let proxy = proxy.clone();
        move |e: TabEvent| {
            let _ = proxy.send_event(Msg::Tab(id, e));
        }
    };
    let mut token = 0;
    unsafe {
        let send = sender();
        core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    send(TabEvent::Url(read(|p| v.Source(p))?));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    send(TabEvent::Title(read(|p| v.DocumentTitle(p))?));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let (mut back, mut forward) = (BOOL(0), BOOL(0));
                    v.CanGoBack(&mut back)?;
                    v.CanGoForward(&mut forward)?;
                    send(TabEvent::History { back: back.as_bool(), forward: forward.as_bool() });
                }
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        let https = shared.clone();
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let url = read(|p| args.Uri(p))?;
                    if https.settings.borrow().https_first
                        && let Some(host) = address::insecure_host(&url)
                        && !https.no_https.borrow().contains(host)
                    {
                        args.SetCancel(true)?;
                        send(TabEvent::Insecure(url));
                        return Ok(());
                    }
                }
                send(TabEvent::Loading(true));
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let (mut ok, mut error) = (BOOL(1), COREWEBVIEW2_WEB_ERROR_STATUS::default());
                if let Some(args) = args {
                    args.IsSuccess(&mut ok)?;
                    args.WebErrorStatus(&mut error)?;
                }
                // Une page remplacée par une autre n'est pas une page en échec.
                if !ok.as_bool() && error == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                    return Ok(());
                }
                send(TabEvent::Loaded(ok.as_bool()));
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let mut on = BOOL(0);
                    v.ContainsFullScreenElement(&mut on)?;
                    send(TabEvent::Fullscreen(on.as_bool()));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                send(TabEvent::Close);
                Ok(())
            })),
            &mut token,
        )?;
        // Absent des très vieux WebView2 : on se passe alors d'icône.
        if let Ok(core) = core.cast::<ICoreWebView2_15>() {
            let send = sender();
            core.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v {
                        send(TabEvent::Icon(read(|p| v.cast::<ICoreWebView2_15>()?.FaviconUri(p))?));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    let focus = proxy.clone();
    unsafe {
        // Un clic dans la page ferme la fenêtre d'une extension.
        view.controller().add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = focus.send_event(Msg::PopupClosed);
                Ok(())
            })),
            &mut token,
        )?;
    }
    watch_requests(view, id, shared, proxy)?;
    watch_keys(view, false, proxy)
}

/// Fenêtres, autorisations et téléchargements demandés par une page.
pub fn watch_requests(view: &WebView, id: u32, shared: &Rc<Shared>, proxy: &Proxy) -> Result<()> {
    let core = view.webview();
    let mut token = 0;
    unsafe {
        let (state, sender) = (shared.clone(), proxy.clone());
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut clicked = BOOL(0);
                args.IsUserInitiated(&mut clicked)?;
                if !clicked.as_bool() && state.settings.borrow().block_popups {
                    args.SetHandled(true)?;
                    let _ = sender.send_event(Msg::PopupBlocked);
                    return Ok(());
                }
                // Les vraies pop-up (connexion Google, paiement…) ont besoin de leur page d'origine.
                let mut sized = BOOL(0);
                args.WindowFeatures()?.HasSize(&mut sized)?;
                if !sized.as_bool() {
                    args.SetHandled(true)?;
                    let _ = sender.send_event(Msg::Open(read(|p| args.Uri(p))?));
                } else {
                    state.openers.borrow_mut().insert(id);
                }
                Ok(())
            })),
            &mut token,
        )?;
        let state = shared.clone();
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                let s = state.settings.borrow();
                let blocked = match kind {
                    COREWEBVIEW2_PERMISSION_KIND_CAMERA => s.block_camera,
                    COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => s.block_microphone,
                    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => s.block_location,
                    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => s.block_notifications,
                    COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => s.block_clipboard,
                    _ => false,
                };
                if blocked {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    // Le blocage général ne doit pas devenir un choix mémorisé pour ce site.
                    if let Ok(args) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                        args.SetSavesInProfile(false)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        let (state, sender) = (shared.clone(), proxy.clone());
        if let Ok(core) = core.cast::<ICoreWebView2_4>() {
            core.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let operation = args.DownloadOperation()?;
                    state.downloads.borrow_mut().entry(id).or_default().push(operation);
                    if !state.settings.borrow().download_ask {
                        return Ok(());
                    }
                    let suggested = PathBuf::from(read(|p| args.ResultFilePath(p))?);
                    let deferral = args.GetDeferral()?;
                    let mut saves = state.saves.borrow_mut();
                    let index = saves.len();
                    saves.push(Some((args, deferral)));
                    let sender = sender.clone();
                    std::thread::spawn(move || {
                        let name = suggested.file_name().unwrap_or_default().to_string_lossy();
                        let mut dialog = rfd::FileDialog::new().set_file_name(name);
                        if let Some(dir) = suggested.parent() {
                            dialog = dialog.set_directory(dir);
                        }
                        let _ = sender.send_event(Msg::SaveAs(index, dialog.save_file()));
                    });
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    Ok(())
}

/// Ferme la fenêtre d'une extension quand on clique ailleurs ou qu'elle le demande.
pub fn watch_popup(view: &WebView, proxy: &Proxy) -> Result<()> {
    let mut token = 0;
    let (blur, close) = (proxy.clone(), proxy.clone());
    unsafe {
        view.controller().add_LostFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = blur.send_event(Msg::PopupClosed);
                Ok(())
            })),
            &mut token,
        )?;
        view.webview().add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                let _ = close.send_event(Msg::PopupClosed);
                Ok(())
            })),
            &mut token,
        )
    }
}

/// Mesure une page ; `script` renvoie `[largeur, hauteur]`.
pub fn measure(view: &WebView, script: &str, proxy: &Proxy) -> wry::Result<()> {
    let proxy = proxy.clone();
    view.evaluate_script_with_callback(script, move |json| {
        if let Ok((width, height)) = serde_json::from_str::<(f64, f64)>(&json) {
            let _ = proxy.send_event(Msg::PopupSize(width.max(1.0), height.max(1.0)));
        }
    })
}

/// Les raccourcis passent par WebView2 et non par la page : un site ne peut pas les imiter.
pub fn watch_keys(view: &WebView, toolbar: bool, proxy: &Proxy) -> Result<()> {
    let proxy = proxy.clone();
    let mut token = 0;
    unsafe {
        view.controller().add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                    return Ok(());
                }
                let mut key = 0;
                args.VirtualKey(&mut key)?;
                let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                if let Some(cmd) = shortcut(key as u16, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU), toolbar) {
                    args.SetHandled(true)?;
                    let _ = proxy.send_event(Msg::Cmd(cmd));
                }
                Ok(())
            })),
            &mut token,
        )
    }
}

fn shortcut(key: u16, ctrl: bool, shift: bool, alt: bool, toolbar: bool) -> Option<Cmd> {
    let vk = VIRTUAL_KEY(key);
    Some(match (ctrl, alt, shift) {
        (true, false, _) if vk == VK_TAB => if shift { Cmd::Prev } else { Cmd::Next },
        (true, false, true) if vk == VK_T => Cmd::Reopen,
        (true, false, false) => match vk {
            VK_T => Cmd::New,
            VK_W => Cmd::CloseActive,
            VK_L => Cmd::FocusAddress,
            VK_D => Cmd::Favorite,
            VK_R if toolbar => Cmd::Reload,
            _ if (VK_1.0..=VK_9.0).contains(&key) => Cmd::Index { n: (key - VK_1.0) as usize },
            _ => return None,
        },
        (false, true, false) => match vk {
            VK_HOME => Cmd::Home,
            VK_D => Cmd::FocusAddress,
            VK_LEFT => Cmd::Back,
            VK_RIGHT => Cmd::Forward,
            _ => return None,
        },
        (false, false, false) => match vk {
            VK_F6 => Cmd::FocusAddress,
            VK_F11 => Cmd::Fullscreen,
            VK_F5 if toolbar => Cmd::Reload,
            _ => return None,
        },
        _ => return None,
    })
}

pub fn label(tab: &Tab) -> &str {
    match (tab.url.starts_with(address::HOME), tab.title.is_empty()) {
        _ if address::is_settings(&tab.url) => "Paramètres",
        (true, _) => "Nouvel onglet",
        (_, true) => &tab.url,
        _ => &tab.title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        assert!(matches!(shortcut(VK_T.0, true, false, false, false), Some(Cmd::New)));
        assert!(matches!(shortcut(VK_T.0, true, true, false, false), Some(Cmd::Reopen)));
        assert!(matches!(shortcut(VK_9.0, true, false, false, false), Some(Cmd::Index { n: 8 })));
        // AltGr (Ctrl+Alt) sert à taper des caractères sur un clavier français.
        assert!(shortcut(VK_L.0, true, false, true, false).is_none());
        assert!(shortcut(VK_F5.0, false, false, false, false).is_none());
    }
}
