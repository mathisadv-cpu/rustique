//! La fenêtre : barre d'outils, onglets et réactions aux messages.

mod prefs;
mod sleep;

use crate::{
    Cmd, Msg, Proxy, TabEvent, address,
    engine::{self, SitePermission},
    extensions::{self, Extension},
    settings::{Settings, Startup},
    store::{self, Data, Page},
    tab::{self, Shared, Tab},
    update,
};
use semver::Version;
use serde_json::json;
use std::{borrow::Cow, rc::Rc, time::Instant};
use tao::window::{Fullscreen, Window};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use wry::{
    Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    dpi::{LogicalPosition, LogicalSize},
    http::Response,
};

const UI: &str = "https://rustique-ui.local/";
const BAR: f64 = 86.0;
const MENU: f64 = 48.0;
const FAVORITES: f64 = 36.0;
const QUESTION: f64 = 92.0;
/// Profil de la barre d'outils et des paramètres : les extensions, propres à
/// chaque profil, n'y ont pas accès et ne peuvent donc pas donner d'ordres.
const PRIVILEGED: &str = "interface";

pub struct Browser {
    // Les vues sont détruites avant la fenêtre qui les contient.
    tabs: Vec<Tab>,
    popup: Option<(String, WebView, Instant)>,
    ui: WebView,
    /// Vue cachée et provisoire, quand aucun onglet ne donne accès au profil web.
    keeper: Option<(WebView, Instant)>,
    context: WebContext,
    window: Window,
    proxy: Proxy,
    data: Data,
    shared: Rc<Shared>,
    /// Options du moteur en vigueur depuis le lancement.
    args: String,
    default_agent: String,
    default_downloads: String,
    permissions: Vec<SitePermission>,
    /// Extension qui attend l'accord de l'utilisateur.
    question: Option<Extension>,
    popup_closed: Option<(String, Instant)>,
    synced: bool,
    active: usize,
    next_id: u32,
    closed: Vec<Page>,
    menu: bool,
    fullscreen: bool,
    minimized: bool,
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
        let settings = Settings::load().clean();
        let args = settings.engine_args();
        let ui = privileged(&mut context, &args, &proxy, "rustique-ui", UI, || include_str!("ui.html").into())
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            .with_url(UI)
            .build_as_child(&window)
            .expect("WebView2 est nécessaire : https://developer.microsoft.com/microsoft-edge/webview2/");
        let _ = tab::watch_keys(&ui, true, &proxy);

        let mut data = Data::load();
        let search = settings.search().to_string();
        let session = match settings.startup {
            Startup::Restore => std::mem::take(&mut data.session),
            Startup::Home => vec![],
            Startup::Pages => {
                settings.startup_pages.split_whitespace().map(|p| Page::new("", &address::resolve(p, &search))).collect()
            }
        };
        if settings.startup != Startup::Restore {
            data.active = 0;
        }
        let shared = Rc::new(Shared::default());
        shared.settings.replace(settings);
        let mut browser = Self {
            tabs: vec![],
            popup: None,
            default_agent: String::new(),
            default_downloads: String::new(),
            ui,
            keeper: None,
            shared,
            args,
            permissions: vec![],
            question: None,
            popup_closed: None,
            synced: false,
            context,
            window,
            proxy,
            active: 0,
            next_id: 1,
            closed: vec![],
            menu: false,
            fullscreen: false,
            minimized: false,
            installed: Version::parse(update::CURRENT).expect("version du paquet"),
            updating: false,
            update_ready: false,
            notice: String::new(),
            dirty: false,
            quit: false,
            restart: false,
            data,
        };
        browser.apply_interface();
        for page in session {
            browser.push(page.title, page.url);
        }
        let mut index = browser.data.active;
        if let Some(arg) = open {
            browser.push(String::new(), address::resolve(&arg, &search));
            index = browser.tabs.len() - 1;
        } else if browser.tabs.is_empty() {
            let url = browser.homepage();
            browser.push(String::new(), url);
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
        let internal = address::is_settings(&url);
        let bounds = self.page_bounds();
        let builder = if internal {
            privileged(&mut self.context, &self.args, &self.proxy, "rustique-settings", address::SETTINGS, || {
                include_str!("settings.html").into()
            })
            .with_devtools(false)
        } else {
            // La page d'accueil lit les favoris à jour sur le disque à chaque affichage.
            web_view(&mut self.context, &self.args)
                .with_custom_protocol("rustique-app".into(), |_, _| html(home(&Data::load(), &Settings::load()).into()))
        };
        // Sans adresse : la page ne part qu'une fois les réglages appliqués.
        match builder.with_bounds(bounds).build_as_child(&self.window) {
            Ok(view) => {
                if !internal {
                    self.prepare(&view.webview());
                }
                let settings = self.shared.settings.borrow();
                if internal {
                    let _ = engine::smart_screen(&view, settings.smart_screen);
                } else {
                    let _ = engine::apply_view(&view, &settings, &self.default_agent);
                }
                let _ = tab::watch(&view, id, &self.shared, &self.proxy);
                drop(settings);
                let tab = &mut self.tabs[index];
                match tab.asleep.as_ref().and_then(tab::Asleep::script) {
                    Some(script) => {
                        let _ = engine::load_with(&view.webview(), &script, &url, &tab.restore_script);
                    }
                    None => drop(view.load_url(&url)),
                }
                tab.view = Some(view);
            }
            Err(e) => self.notice = format!("Impossible d'ouvrir l'onglet : {e}"),
        }
    }

    /// Change la page d'un onglet. Les paramètres vivent dans une vue à part.
    fn navigate(&mut self, index: usize, url: String) {
        let tab = &mut self.tabs[index];
        if address::is_settings(&tab.url) == address::is_settings(&url) {
            tab.load(url);
        } else {
            *tab = Tab::new(tab.id, String::new(), url);
            self.select(index);
        }
    }

    fn homepage(&self) -> String {
        let s = self.shared.settings.borrow();
        address::resolve(&s.homepage, s.search())
    }

    fn select(&mut self, index: usize) {
        self.set_fullscreen(false);
        self.popup = None;
        self.active = index;
        if self.tabs[index].view.is_none() {
            self.build(index);
        }
        self.show_only(index);
        self.layout();
        self.focus_default();
        self.dirty = true;
        self.render();
    }

    fn close(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        self.shared.forget(tab.id);
        if address::is_web(&tab.url) {
            self.closed.push(Page::new(&tab.title, &tab.url));
        }
        if self.tabs.is_empty() {
            self.close_window();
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
            Msg::AutoUpdate => {
                let s = self.shared.settings.borrow().clone();
                if s.auto_update {
                    self.check_update(false);
                }
                if s.extension_update {
                    self.update_extensions(false);
                }
            }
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
                self.refresh();
            }
            other => self.prefs_message(other),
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
            Cmd::New => {
                let s = self.shared.settings.borrow().clone();
                self.open(address::resolve(&s.new_tab, s.search()));
            }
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
                let url = address::resolve(&text, self.shared.settings.borrow().search());
                self.navigate(self.active, url);
                self.focus_page();
            }
            Cmd::Suggest { text } => {
                let on = self.shared.settings.borrow().suggestions;
                let list = json!(if on { self.data.suggest(&text) } else { vec![] });
                let _ = self.ui.evaluate_script(&format!("suggest({list})"));
            }
            Cmd::Home => self.navigate(self.active, self.homepage()),
            Cmd::Back => self.go_back(),
            Cmd::Forward => self.go_forward(),
            Cmd::Reload => drop(tab.view.as_ref().map(|v| v.reload())),
            Cmd::Stop => tab.stop(),
            Cmd::Favorite => {
                if address::is_web(&tab.url) {
                    let page = Page::new(tab::label(tab), &tab.url);
                    self.data.toggle_favorite(page);
                    self.save();
                    self.refresh();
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
            Cmd::CheckUpdate => self.check_update(true),
            Cmd::Restart => {
                self.restart = true;
                self.quit = true;
            }
            other => self.prefs_command(other),
        }
    }

    fn tab_event(&mut self, id: u32, event: TabEvent) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &mut self.tabs[index];
        match event {
            TabEvent::Probed(probe) => return self.probed(index, probe),
            TabEvent::Visited(probe, history) => return self.fall_asleep(index, probe, &history),
            TabEvent::Rewind(history) => return self.rewind(index, &history),
            TabEvent::Url(url) => {
                let ahead = tab.view.as_ref().is_some_and(|v| v.can_go_forward().unwrap_or(false));
                // Une nouvelle page efface les « suivantes », sauf si l'on y va justement.
                if url != tab.url && !std::mem::take(&mut tab.moving) && tab.asleep.is_none() && !ahead {
                    tab.future.clear();
                }
                tab.url = url;
                self.dirty = true;
            }
            TabEvent::Title(title) => {
                tab.title = title;
                self.dirty = true;
            }
            TabEvent::Icon(icon) => tab.icon = icon,
            TabEvent::History { back, forward } => (tab.back, tab.forward) = (back, forward),
            TabEvent::Loading(on) => tab.loading = on,
            TabEvent::Loaded(ok) => {
                tab.loading = false;
                tab.moving = false;
                let upgraded = tab.upgrading.take();
                let asleep = tab.asleep.take();
                if let Some(view) = &tab.view {
                    engine::remove_script(&view.webview(), &tab.restore_script);
                    if let Some(asleep) = &asleep {
                        let _ = view.evaluate_script(&asleep.scroll());
                    }
                }
                if let (false, Some(host)) = (ok, upgraded) {
                    // Pas de version HTTPS : on revient à l'adresse demandée.
                    let plain = tab.url.replacen("https://", "http://", 1);
                    self.shared.no_https.borrow_mut().insert(host);
                    tab.load(plain);
                } else if asleep.is_none() && address::is_web(&tab.url) && self.shared.settings.borrow().history {
                    self.data.visit(Page { at: store::now(), ..Page::new(tab::label(tab), &tab.url) });
                    self.dirty = true;
                }
            }
            TabEvent::Insecure(url) => {
                let Some(host) = address::insecure_host(&url).map(String::from) else { return };
                if tab.upgrading.as_ref() == Some(&host) {
                    // Le site renvoie lui-même vers HTTP : insister tournerait en rond.
                    self.shared.no_https.borrow_mut().insert(host);
                    tab.upgrading = None;
                    tab.load(url);
                } else {
                    tab.upgrading = Some(host);
                    tab.load(url.replacen("http://", "https://", 1));
                }
            }
            TabEvent::Close => return self.close(index),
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
            self.refresh();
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
        if self.fullscreen {
            return 0.0;
        }
        let favorites = self.shared.settings.borrow().favorites_bar;
        [(true, BAR), (favorites, FAVORITES), (self.menu, MENU), (self.question.is_some(), QUESTION)]
            .iter()
            .filter(|(shown, _)| *shown)
            .map(|(_, height)| height)
            .sum()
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

    pub fn layout(&mut self) {
        // Fenêtre réduite : rien à placer.
        let hidden = self.window.inner_size().width == 0;
        self.set_minimized(hidden);
        if hidden {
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
            .map(|t| json!({ "id": t.id, "title": tab::label(t), "icon": t.icon, "loading": t.loading, "asleep": t.view.is_none() }))
            .collect();
        let settings = self.shared.settings.borrow();
        let buttons: Vec<_> = self
            .data
            .extensions
            .iter()
            .filter(|e| e.enabled && e.popup.is_some())
            .map(|e| json!({ "id": e.id, "name": e.name, "icon": e.icon }))
            .collect();
        let question = self.question.as_ref().map(|e| {
            json!({
                "name": e.name,
                "icon": e.icon,
                "known": self.data.extensions.iter().any(|x| x.id == e.id),
                "permissions": extensions::describe(&e.permissions),
            })
        });
        let shop = extensions::shop_page(&active.url)
            .is_some_and(|(_, id)| !self.data.extensions.iter().any(|e| e.id == id));
        let state = json!({
            "extensions": buttons,
            "question": question,
            "shop": shop,
            "homeButton": settings.home_button,
            "favorites": if settings.favorites_bar { &self.data.favorites[..] } else { &[] },
            "favoritesBar": settings.favorites_bar,
            "tabs": tabs,
            "active": active.id,
            "url": address::display(&active.url),
            "back": active.back || !active.past.is_empty(),
            "forward": active.forward || !active.future.is_empty(),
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
            self.tabs.iter().map(|t| Page::new(&t.title, &t.url)).collect();
        self.data.active = self.active;
        self.dirty = self.data.save().is_err();
    }
}

fn rect(top: f64, width: f64, height: f64) -> Rect {
    Rect { position: LogicalPosition::new(0.0, top).into(), size: LogicalSize::new(width, height).into() }
}

/// Vue ordinaire : profil par défaut, extensions actives, aucun pouvoir sur le navigateur.
fn web_view<'a>(context: &'a mut WebContext, args: &str) -> WebViewBuilder<'a> {
    WebViewBuilder::new_with_web_context(context)
        .with_additional_browser_args(args)
        .with_browser_extensions_enabled(true)
        .with_https_scheme(true)
        .with_hotkeys_zoom(true)
        .with_devtools(true)
}

/// Vue de l'interface : elle seule envoie des commandes, et elle ne peut afficher que sa page.
fn privileged<'a>(
    context: &'a mut WebContext,
    args: &str,
    proxy: &Proxy,
    scheme: &str,
    origin: &'static str,
    page: fn() -> Cow<'static, str>,
) -> WebViewBuilder<'a> {
    let ipc = proxy.clone();
    WebViewBuilder::new_with_web_context(context)
        .with_additional_browser_args(args)
        .with_browser_extensions_enabled(true)
        .with_profile_name(PRIVILEGED)
        .with_https_scheme(true)
        .with_custom_protocol(scheme.into(), move |_, _| html(page()))
        .with_navigation_handler(move |url| url.starts_with(origin))
        .with_ipc_handler(move |req| {
            if req.uri().to_string().starts_with(origin)
                && let Ok(cmd) = serde_json::from_str(req.body())
            {
                let _ = ipc.send_event(Msg::Cmd(cmd));
            }
        })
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

fn home(data: &Data, settings: &Settings) -> String {
    let links: String = data
        .favorites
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
    include_str!("home.html").replace("{{search}}", &escape(settings.search())).replace("{{favorites}}", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_escapes_favorites() {
        let favorites =
            vec![Page::new("<script>x</script>", "https://a.fr/\"onclick="), Page::new("local", "file:///C:/x")];
        let page = home(&Data { favorites, ..Default::default() }, &Settings::default());
        assert!(!page.contains("<script>x"));
        assert!(!page.contains("/\"onclick"));
        assert!(!page.contains("file:///"));
    }
}
