//! La fenêtre : barre d'outils, onglets et réactions aux messages.

use crate::{
    Cmd, Msg, Proxy, TabEvent, address,
    store::{self, Data, Page},
    tab::{self, Tab},
    update,
};
use semver::Version;
use serde_json::json;
use std::borrow::Cow;
use tao::window::{Fullscreen, Window};
use wry::{
    NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    dpi::{LogicalPosition, LogicalSize},
    http::Response,
};

const UI: &str = "https://rustique-ui.local/";
const BAR: f64 = 86.0;
const MENU: f64 = 48.0;
/// Les options par défaut de wry, sauf qu'on garde SmartScreen actif.
const ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";

pub struct Browser {
    // Les vues sont détruites avant la fenêtre qui les contient.
    tabs: Vec<Tab>,
    ui: WebView,
    context: WebContext,
    window: Window,
    proxy: Proxy,
    data: Data,
    active: usize,
    next_id: u32,
    closed: Vec<Page>,
    menu: bool,
    fullscreen: bool,
    installed: Version,
    updating: bool,
    update_ready: bool,
    notice: String,
    pub dirty: bool,
    pub quit: bool,
    pub restart: bool,
}

impl Browser {
    pub fn new(window: Window, proxy: Proxy, open: Option<String>) -> Self {
        let mut context = WebContext::new(Some(store::dir().join("WebView2")));
        let ipc = proxy.clone();
        let ui = WebViewBuilder::new_with_web_context(&mut context)
            .with_additional_browser_args(ARGS)
            .with_https_scheme(true)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            .with_custom_protocol("rustique-ui".into(), |_, _| html(include_str!("ui.html").into()))
            .with_navigation_handler(|url| url.starts_with(UI))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |req| {
                if req.uri().to_string().starts_with(UI)
                    && let Ok(cmd) = serde_json::from_str(req.body())
                {
                    let _ = ipc.send_event(Msg::Cmd(cmd));
                }
            })
            .with_url(UI)
            .build_as_child(&window)
            .expect("WebView2 est nécessaire : https://developer.microsoft.com/microsoft-edge/webview2/");
        let _ = tab::watch_keys(&ui, true, &proxy);

        let mut data = Data::load();
        let session = std::mem::take(&mut data.session);
        let mut browser = Self {
            tabs: vec![],
            ui,
            context,
            window,
            proxy,
            active: 0,
            next_id: 1,
            closed: vec![],
            menu: false,
            fullscreen: false,
            installed: Version::parse(update::CURRENT).expect("version du paquet"),
            updating: false,
            update_ready: false,
            notice: String::new(),
            dirty: false,
            quit: false,
            restart: false,
            data,
        };
        for page in session {
            browser.push(page.title, page.url);
        }
        let mut index = browser.data.active;
        if let Some(arg) = open {
            browser.push(String::new(), address::resolve(&arg));
            index = browser.tabs.len() - 1;
        } else if browser.tabs.is_empty() {
            browser.push(String::new(), address::HOME.into());
        }
        browser.select(index.min(browser.tabs.len() - 1));
        browser
    }

    fn push(&mut self, title: String, url: String) {
        self.tabs.push(Tab::new(self.next_id, title, url));
        self.next_id += 1;
    }

    fn open(&mut self, url: String) {
        self.push(String::new(), url);
        self.select(self.tabs.len() - 1);
    }

    fn build(&mut self, index: usize) {
        let (id, url) = (self.tabs[index].id, self.tabs[index].url.clone());
        let proxy = self.proxy.clone();
        let bounds = self.page_bounds();
        // La page d'accueil lit les favoris à jour sur le disque à chaque affichage.
        let built = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_additional_browser_args(ARGS)
            .with_https_scheme(true)
            .with_hotkeys_zoom(true)
            .with_devtools(true)
            .with_custom_protocol("rustique-app".into(), |_, _| html(home(&Data::load().favorites).into()))
            .with_new_window_req_handler(move |url, features| {
                // Les vraies pop-up (connexion Google, paiement…) ont besoin de leur page d'origine.
                if features.size.is_some() {
                    return NewWindowResponse::Allow;
                }
                let _ = proxy.send_event(Msg::Open(url));
                NewWindowResponse::Deny
            })
            .with_bounds(bounds)
            .with_url(url)
            .build_as_child(&self.window);
        match built {
            Ok(view) => {
                let _ = tab::watch(&view, id, &self.proxy);
                self.tabs[index].view = Some(view);
            }
            Err(e) => self.notice = format!("Impossible d'ouvrir l'onglet : {e}"),
        }
    }

    fn select(&mut self, index: usize) {
        self.set_fullscreen(false);
        self.active = index;
        if self.tabs[index].view.is_none() {
            self.build(index);
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(view) = &tab.view {
                let _ = view.set_visible(i == index);
            }
        }
        self.layout();
        self.focus_default();
        self.dirty = true;
        self.render();
    }

    fn close(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        if address::is_web(&tab.url) {
            self.closed.push(Page { title: tab.title, url: tab.url });
        }
        if self.tabs.is_empty() {
            self.quit = true;
            return;
        }
        if index < self.active {
            self.active -= 1;
            self.dirty = true;
            self.render();
        } else if index == self.active {
            self.select(index.min(self.tabs.len() - 1));
        } else {
            self.dirty = true;
            self.render();
        }
    }

    pub fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Cmd(cmd) => self.command(cmd),
            Msg::Open(url) => self.open(url),
            Msg::Tab(id, event) => self.tab_event(id, event),
            Msg::AutoUpdate => self.check_update(false),
            Msg::Update { manual, result } => {
                self.updating = false;
                match result {
                    Ok(Some(version)) => {
                        self.notice = format!("Rustique {version} est installé.");
                        self.installed = version;
                        self.update_ready = true;
                    }
                    Ok(None) if manual => self.notice = "Rustique est à jour.".into(),
                    Err(e) if manual => self.notice = format!("Mise à jour : {e}."),
                    _ => {}
                }
                self.render();
            }
        }
    }

    fn command(&mut self, cmd: Cmd) {
        let count = self.tabs.len();
        let position = |tabs: &[Tab], id| tabs.iter().position(|t| t.id == id);
        let tab = &mut self.tabs[self.active];
        match cmd {
            Cmd::Ready => {
                self.render();
                self.focus_default();
            }
            Cmd::New => self.open(address::HOME.into()),
            Cmd::Close { id } => {
                if let Some(i) = position(&self.tabs, id) {
                    self.close(i);
                }
            }
            Cmd::CloseActive => self.close(self.active),
            Cmd::Reopen => {
                if let Some(page) = self.closed.pop() {
                    self.open(page.url);
                }
            }
            Cmd::Select { id } => {
                if let Some(i) = position(&self.tabs, id) {
                    self.select(i);
                }
            }
            Cmd::Next => self.select((self.active + 1) % count),
            Cmd::Prev => self.select((self.active + count - 1) % count),
            // Ctrl+9 mène au dernier onglet, comme dans les autres navigateurs.
            Cmd::Index { n: 8 } => self.select(count - 1),
            Cmd::Index { n } if n < count => self.select(n),
            Cmd::Index { .. } => {}
            Cmd::Go { text } => {
                tab.load(address::resolve(&text));
                self.focus_page();
            }
            Cmd::Suggest { text } => {
                let list = json!(self.data.suggest(&text));
                let _ = self.ui.evaluate_script(&format!("suggest({list})"));
            }
            Cmd::Home => tab.load(address::HOME.into()),
            Cmd::Back => drop(tab.view.as_ref().map(|v| v.go_back())),
            Cmd::Forward => drop(tab.view.as_ref().map(|v| v.go_forward())),
            Cmd::Reload => drop(tab.view.as_ref().map(|v| v.reload())),
            Cmd::Stop => tab.stop(),
            Cmd::Favorite => {
                if address::is_web(&tab.url) {
                    let page = Page { title: tab::label(tab).into(), url: tab.url.clone() };
                    self.data.toggle_favorite(page);
                    self.save();
                    self.render();
                }
            }
            Cmd::FocusAddress => self.focus_address(),
            Cmd::Fullscreen => self.set_fullscreen(!self.fullscreen),
            Cmd::Menu { open } => {
                self.menu = open;
                if !open && !self.update_ready {
                    self.notice.clear();
                }
                self.layout();
                self.render();
            }
            Cmd::ClearData => {
                self.data.history.clear();
                self.closed.clear();
                self.notice = match self.ui.clear_all_browsing_data() {
                    Ok(()) => "Historique, cookies et cache effacés.".into(),
                    Err(e) => format!("Effacement incomplet : {e}"),
                };
                self.save();
                self.render();
            }
            Cmd::CheckUpdate => self.check_update(true),
            Cmd::Restart => {
                self.restart = true;
                self.quit = true;
            }
        }
    }

    fn tab_event(&mut self, id: u32, event: TabEvent) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &mut self.tabs[index];
        match event {
            TabEvent::Url(url) => {
                tab.url = url;
                self.dirty = true;
            }
            TabEvent::Title(title) => {
                tab.title = title;
                self.dirty = true;
            }
            TabEvent::Icon(icon) => tab.icon = icon,
            TabEvent::History { back, forward } => (tab.back, tab.forward) = (back, forward),
            TabEvent::Loading(on) => {
                tab.loading = on;
                if !on && address::is_web(&tab.url) {
                    self.data.visit(Page { title: tab::label(tab).into(), url: tab.url.clone() });
                    self.dirty = true;
                }
            }
            TabEvent::Fullscreen(on) => {
                if index == self.active {
                    self.set_fullscreen(on);
                }
                return;
            }
        }
        self.render();
    }

    fn check_update(&mut self, manual: bool) {
        if self.updating {
            return;
        }
        self.updating = true;
        if manual {
            self.notice = "Recherche d'une mise à jour…".into();
            self.render();
        }
        let (proxy, installed) = (self.proxy.clone(), self.installed.clone());
        std::thread::spawn(move || {
            let result = update::run(&installed);
            let _ = proxy.send_event(Msg::Update { manual, result });
        });
    }

    fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
            self.layout();
        }
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        let _ = self.ui.evaluate_script("window.focusAddress && focusAddress()");
    }

    /// Un nouvel onglet attend une adresse ; ailleurs, le clavier va à la page.
    pub fn focus_default(&self) {
        match self.tabs.get(self.active) {
            Some(tab) if tab.url.starts_with(address::HOME) => self.focus_address(),
            _ => self.focus_page(),
        }
    }

    fn focus_page(&self) {
        if let Some(view) = self.tabs.get(self.active).and_then(|t| t.view.as_ref()) {
            let _ = view.focus();
        }
    }

    fn bar_height(&self) -> f64 {
        match (self.fullscreen, self.menu) {
            (true, _) => 0.0,
            (_, true) => BAR + MENU,
            _ => BAR,
        }
    }

    fn window_size(&self) -> LogicalSize<f64> {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        LogicalSize::new(size.width as f64 / scale, size.height as f64 / scale)
    }

    fn page_bounds(&self) -> Rect {
        let (size, top) = (self.window_size(), self.bar_height());
        rect(top, size.width, (size.height - top).max(0.0))
    }

    pub fn layout(&self) {
        // Fenêtre réduite : rien à placer.
        if self.window.inner_size().width == 0 {
            return;
        }
        let _ = self.ui.set_visible(!self.fullscreen);
        let _ = self.ui.set_bounds(rect(0.0, self.window_size().width, self.bar_height()));
        if let Some(view) = self.tabs.get(self.active).and_then(|t| t.view.as_ref()) {
            let _ = view.set_bounds(self.page_bounds());
        }
    }

    fn render(&self) {
        let Some(active) = self.tabs.get(self.active) else { return };
        self.window.set_title(&format!("{} – Rustique", tab::label(active)));
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|t| json!({ "id": t.id, "title": tab::label(t), "icon": t.icon, "loading": t.loading }))
            .collect();
        let state = json!({
            "tabs": tabs,
            "active": active.id,
            "url": if active.url.starts_with(address::HOME) { "" } else { &active.url },
            "back": active.back,
            "forward": active.forward,
            "loading": active.loading,
            "favorite": self.data.is_favorite(&active.url),
            "canFavorite": address::is_web(&active.url),
            "menu": self.menu,
            "notice": self.notice,
            "updateReady": self.update_ready,
            "version": update::CURRENT,
        });
        let _ = self.ui.evaluate_script(&format!("window.render && render({state})"));
    }

    pub fn save(&mut self) {
        self.data.session =
            self.tabs.iter().map(|t| Page { title: t.title.clone(), url: t.url.clone() }).collect();
        self.data.active = self.active;
        self.dirty = self.data.save().is_err();
    }
}

fn rect(top: f64, width: f64, height: f64) -> Rect {
    Rect { position: LogicalPosition::new(0.0, top).into(), size: LogicalSize::new(width, height).into() }
}

fn html(body: Cow<'static, str>) -> Response<Cow<'static, [u8]>> {
    let bytes = match body {
        Cow::Borrowed(s) => Cow::Borrowed(s.as_bytes()),
        Cow::Owned(s) => Cow::Owned(s.into_bytes()),
    };
    Response::builder()
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-store")
        .header("X-Frame-Options", "DENY")
        .body(bytes)
        .expect("réponse valide")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn home(favorites: &[Page]) -> String {
    let links: String = favorites
        .iter()
        .filter(|p| address::is_web(&p.url))
        .map(|p| {
            let host = p.url.split('/').nth(2).unwrap_or_default().trim_start_matches("www.");
            format!(
                "<a href=\"{}\"><b>{}</b><span>{}</span></a>",
                escape(&p.url),
                escape(&p.title),
                escape(host)
            )
        })
        .collect();
    let body = if links.is_empty() {
        "<p>Vos favoris s'afficheront ici. Ajoutez-en un avec l'étoile ou Ctrl+D.</p>".into()
    } else {
        format!("<nav>{links}</nav>")
    };
    include_str!("home.html").replace("{{favorites}}", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_escapes_favorites() {
        let page = home(&[
            Page { title: "<script>x</script>".into(), url: "https://a.fr/\"onclick=".into() },
            Page { title: "local".into(), url: "file:///C:/x".into() },
        ]);
        assert!(!page.contains("<script>x"));
        assert!(!page.contains("/\"onclick"));
        assert!(!page.contains("file:///"));
    }
}
