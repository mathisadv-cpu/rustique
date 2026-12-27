//! Paramètres, données et extensions.

use super::*;
use crate::{engine::Wipe, extensions::Shop, settings::Theme, system};
use std::{collections::BTreeSet, fs, time::Duration};
use tao::window::Theme as WindowTheme;

const POPUP: (f64, f64) = (380.0, 560.0);
const POPUP_GRACE: Duration = Duration::from_millis(600);
/// Taille naturelle de la fenêtre d'une extension.
const MEASURE: &str = "(()=>{const b=document.body;if(!b)return[0,0];const r=b.getBoundingClientRect();\
return[Math.ceil(Math.max(b.offsetWidth,b.scrollWidth)),Math.ceil(Math.max(r.height,b.scrollHeight))]})()";

/// Pour une extension, chaque vue WebView2 est une fenêtre à part : « l'onglet actif de
/// cette fenêtre » serait sa propre fenêtre. On lui répond par l'onglet affiché.
const ACTIVE_TAB: &str = "(()=>{const t=globalThis.chrome?.tabs;if(!t?.query)return;const ask=t.query.bind(t);\
t.query=(f,done)=>{const p=f?.active&&(f.currentWindow||f.lastFocusedWindow)\
?ask({}).then(l=>{const m=l.filter(x=>x.url===URL_SHOWN);return m.length?m.slice(-1):ask(f)}):ask(f);\
if(!done)return p;p.then(done)}})()";

impl Browser {
    pub(super) fn prefs_command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::PageReady => {
                let _ = engine::list_permissions(&self.web(), &self.proxy);
                self.update_page();
            }
            Cmd::OpenUrl { url } => {
                if address::is_web(&url) {
                    self.open(url);
                }
            }
            Cmd::OpenSettings { section } => {
                self.menu = false;
                let url = format!("{}#{section}", address::SETTINGS);
                match self.tabs.iter().position(|t| address::is_settings(&t.url)) {
                    Some(i) => {
                        self.tabs[i].load(url);
                        self.select(i);
                    }
                    None => self.open(url),
                }
            }
            Cmd::Set { key, value } => {
                let changed = self.shared.settings.borrow().with(&key, value);
                if let Some(settings) = changed {
                    self.set_settings(settings);
                }
            }
            Cmd::ResetSettings => {
                self.set_settings(Settings::default());
                self.say("Réglages remis à zéro.");
            }
            Cmd::PickDownloads => {
                let proxy = self.proxy.clone();
                let dialog = rfd::FileDialog::new().set_parent(&self.window);
                std::thread::spawn(move || {
                    if let Some(dir) = dialog.pick_folder() {
                        let _ = proxy.send_event(Msg::DownloadFolder(dir));
                    }
                });
            }
            Cmd::Wipe { what } => {
                if what.history {
                    let since = match what.hours {
                        0 => 0,
                        h => store::now().saturating_sub(u64::from(h) * 3600),
                    };
                    // Les visites sans date viennent d'une ancienne version.
                    self.data.history.retain(|p| p.at < since && p.at > 0);
                    self.closed.clear();
                    for tab in &mut self.tabs {
                        tab.past.clear();
                        tab.future.clear();
                    }
                    self.save();
                }
                if what.cookies {
                    // Les sessions gardées pour les onglets en veille en font partie.
                    self.tabs.iter_mut().filter_map(|t| t.asleep.as_mut()).for_each(|a| a.store.clear());
                }
                let done = Msg::Notice("Les données choisies sont effacées.".into());
                if let Err(e) = engine::wipe(&self.web(), what, &self.proxy, done) {
                    self.say(&format!("Effacement impossible : {e}"));
                }
            }
            Cmd::DefaultBrowser => match system::offer_as_default() {
                Ok(()) => self.say("Choisissez Rustique dans la fenêtre de Windows."),
                Err(e) => self.say(&format!("Inscription impossible : {e}")),
            },
            Cmd::ForgetPermission { origin, kind } => {
                let _ = engine::forget_permission(&self.web(), &origin, kind, &self.proxy);
            }
            Cmd::History { text } => {
                let q = text.trim().to_lowercase();
                let hit = |p: &&Page| p.url.to_lowercase().contains(&q) || p.title.to_lowercase().contains(&q);
                let list: Vec<&Page> = self.data.history.iter().rev().filter(hit).take(300).collect();
                self.tell_page(&format!("showHistory({})", json!(list)));
            }
            Cmd::RemoveHistory { url } => {
                self.data.history.retain(|p| p.url != url);
                self.save();
            }
            Cmd::RemoveFavorite { url } => {
                self.data.favorites.retain(|p| p.url != url);
                self.save();
                self.refresh();
            }
            Cmd::RenameFavorite { url, title } => {
                if let Some(p) = self.data.favorites.iter_mut().find(|p| p.url == url)
                    && !title.trim().is_empty()
                {
                    p.title = title.trim().into();
                    self.save();
                }
                self.refresh();
            }
            Cmd::ImportFavorites => {
                let proxy = self.proxy.clone();
                let dialog = rfd::FileDialog::new().set_parent(&self.window).add_filter("Favoris", &["html", "htm"]);
                std::thread::spawn(move || {
                    let Some(path) = dialog.pick_file() else { return };
                    let _ = proxy.send_event(match fs::read(path) {
                        Ok(bytes) => Msg::Imported(store::parse_bookmarks(&String::from_utf8_lossy(&bytes))),
                        Err(e) => Msg::Notice(format!("Fichier illisible : {e}")),
                    });
                });
            }
            Cmd::ExportFavorites => {
                let (proxy, text) = (self.proxy.clone(), export(&self.data.favorites));
                let dialog = rfd::FileDialog::new()
                    .set_parent(&self.window)
                    .add_filter("Favoris", &["html"])
                    .set_file_name("favoris-rustique.html");
                std::thread::spawn(move || {
                    let Some(path) = dialog.save_file() else { return };
                    let _ = proxy.send_event(Msg::Notice(match fs::write(path, text) {
                        Ok(()) => "Favoris exportés.".into(),
                        Err(e) => format!("Export impossible : {e}"),
                    }));
                });
            }
            Cmd::AddExtension { text } => {
                // Depuis la barre d'outils, le texte est vide : on prend la page affichée.
                let text = if text.is_empty() { self.tabs[self.active].url.clone() } else { text };
                match extensions::target(&text) {
                    None => self.say("Collez l'adresse d'une extension de la boutique Chrome ou Edge."),
                    Some((_, id)) if self.data.extensions.iter().any(|e| e.id == id) => {
                        self.say("Cette extension est déjà installée.");
                    }
                    Some((shop, id)) => {
                        self.say("Téléchargement de l'extension…");
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            let result = extensions::fetch(shop, &id, &engine_version(), None);
                            let _ = proxy.send_event(Msg::ExtensionFetched { manual: true, result });
                        });
                    }
                }
            }
            Cmd::LoadExtension => {
                let proxy = self.proxy.clone();
                let dialog = rfd::FileDialog::new().set_parent(&self.window);
                std::thread::spawn(move || {
                    if let Some(dir) = dialog.pick_folder() {
                        let result = extensions::read(&dir, Shop::Folder, "").map(Some);
                        let _ = proxy.send_event(Msg::ExtensionFetched { manual: true, result });
                    }
                });
            }
            Cmd::AnswerExtension { accept } => {
                if let Some(ext) = self.question.take() {
                    if accept {
                        self.install(ext);
                    } else {
                        discard(&ext);
                        self.notice.clear();
                    }
                }
                self.layout();
                self.refresh();
            }
            Cmd::RemoveExtension { id } => {
                self.popup = None;
                let _ = engine::remove_extension(&self.web(), &id, &self.proxy);
                if let Some(i) = self.data.extensions.iter().position(|e| e.id == id) {
                    let ext = self.data.extensions.remove(i);
                    if ext.shop != Shop::Folder {
                        let _ = fs::remove_dir_all(extensions::root().join(&ext.id));
                    }
                    self.save();
                }
                self.refresh();
            }
            Cmd::EnableExtension { id, on } => {
                self.popup = None;
                let _ = engine::enable_extension(&self.web(), &id, on, &self.proxy);
            }
            Cmd::ExtensionPopup { id } => self.open_popup(id),
            Cmd::ExtensionOptions { id } => {
                let page = self.data.extensions.iter().find(|e| e.id == id).and_then(|e| e.options.clone());
                if let Some(page) = page {
                    self.open(format!("chrome-extension://{id}/{page}"));
                }
            }
            Cmd::UpdateExtensions => {
                self.say("Recherche de mises à jour des extensions…");
                self.update_extensions(true);
            }
            _ => {}
        }
    }

    pub(super) fn prefs_message(&mut self, msg: Msg) {
        match msg {
            Msg::Raise(url) => {
                self.window.set_minimized(false);
                self.window.set_focus();
                if !url.is_empty() {
                    let url = address::resolve(&url, self.shared.settings.borrow().search());
                    self.open(url);
                }
            }
            Msg::Notice(text) => self.say(&text),
            Msg::PopupBlocked => self.say("Une fenêtre surgissante a été bloquée."),
            Msg::SaveAs(index, path) => self.shared.save_as(index, path),
            Msg::DownloadFolder(dir) => {
                let mut settings = self.shared.settings.borrow().clone();
                settings.download_folder = dir.to_string_lossy().into();
                self.set_settings(settings);
            }
            Msg::Imported(pages) => {
                let before = self.data.favorites.len();
                for page in pages {
                    if !self.data.is_favorite(&page.url) {
                        self.data.favorites.push(page);
                    }
                }
                self.save();
                self.say(&format!("Favoris ajoutés : {}.", self.data.favorites.len() - before));
            }
            Msg::Permissions(list) => {
                self.permissions = list;
                self.update_page();
            }
            Msg::PermissionsChanged => {
                let _ = engine::list_permissions(&self.web(), &self.proxy);
            }
            Msg::ExtensionFetched { manual, result } => self.fetched(manual, result),
            Msg::ExtensionAdded(Ok(mut ext)) => {
                let old = self.data.extensions.iter().position(|e| e.id == ext.id);
                if let Some(i) = old {
                    // Une mise à jour ne réactive pas une extension que l'on avait coupée.
                    if !self.data.extensions[i].enabled {
                        ext.enabled = false;
                        let _ = engine::enable_extension(&self.web(), &ext.id, false, &self.proxy);
                    }
                }
                if ext.shop != Shop::Folder {
                    keep_only(&ext);
                }
                let text = format!("{} {} est installée. Rechargez les pages déjà ouvertes.", ext.name, ext.version);
                match old {
                    Some(i) => self.data.extensions[i] = ext,
                    None => self.data.extensions.push(ext),
                }
                self.save();
                self.say(&text);
            }
            Msg::ExtensionAdded(Err(e)) => self.say(&format!("Extension refusée par le moteur : {e}")),
            Msg::ExtensionsChanged => {
                let _ = engine::list_extensions(&self.web(), &self.proxy);
            }
            Msg::Extensions(list) => {
                let mut missing = vec![];
                for ext in &mut self.data.extensions {
                    match list.iter().find(|(id, _)| *id == ext.id) {
                        Some((_, on)) => ext.enabled = *on,
                        None => missing.push(ext.clone()),
                    }
                }
                // Au lancement seulement : remet ce que le profil aurait perdu.
                if !std::mem::replace(&mut self.synced, true) {
                    for ext in missing.into_iter().filter(|e| e.dir.is_dir()) {
                        self.install(ext);
                    }
                }
                self.dirty = true;
                self.refresh();
            }
            Msg::PopupSize(width, height) => self.place_popup(width, height),
            Msg::PopupClosed => {
                // Le clavier change plusieurs fois de main pendant l'ouverture : on n'en tient pas compte.
                if let Some((id, ..)) = self.popup.take_if(|(_, _, since)| since.elapsed() > POPUP_GRACE) {
                    self.popup_closed = Some((id, Instant::now()));
                }
            }
            Msg::Exit => self.quit = true,
            _ => {}
        }
    }

    fn set_settings(&mut self, settings: Settings) {
        let settings = settings.clean();
        let zoom = settings.zoom != self.shared.settings.borrow().zoom;
        self.shared.settings.replace(settings);
        self.apply_interface();
        let web = self.web();
        self.prepare(&web);
        let settings = self.shared.settings.borrow().clone();
        for tab in self.tabs.iter().filter(|t| !address::is_settings(&t.url)) {
            if let Some(view) = &tab.view {
                // Le zoom choisi page par page n'est remplacé que si le réglage change.
                let kept = (!zoom).then(|| zoom_of(view));
                let _ = engine::apply_view(view, &settings, &self.default_agent);
                if let Some(Some(kept)) = kept {
                    let _ = view.zoom(kept);
                }
            }
        }
        if let Err(e) = settings.save() {
            self.notice = format!("Réglages non enregistrés : {e}");
        }
        self.layout();
        self.refresh();
    }

    /// Réglages de la barre d'outils, des paramètres et de la fenêtre.
    pub(super) fn apply_interface(&self) {
        let s = self.profile_settings();
        let _ = engine::apply_profile(&self.ui.webview(), &s);
        let settings_tabs = self.tabs.iter().filter(|t| address::is_settings(&t.url)).filter_map(|t| t.view.as_ref());
        for view in [&self.ui].into_iter().chain(settings_tabs) {
            let _ = engine::smart_screen(view, s.smart_screen);
        }
        self.window.set_theme(match s.theme {
            Theme::Auto => None,
            Theme::Light => Some(WindowTheme::Light),
            Theme::Dark => Some(WindowTheme::Dark),
        });
    }

    /// Ferme la fenêtre, après avoir effacé ce que les réglages demandent.
    pub fn close_window(&mut self) {
        let s = self.shared.settings.borrow().clone();
        let what = Wipe { history: s.exit_history, cookies: s.exit_cookies, cache: s.exit_cache, ..Default::default() };
        if what.history {
            self.data.history.clear();
        }
        self.save();
        let wipes = what.history || what.cookies || what.cache;
        if !wipes || engine::wipe(&self.web(), what, &self.proxy, Msg::Exit).is_err() {
            self.quit = true;
            return;
        }
        self.window.set_visible(false);
        // Au cas où le moteur ne répondrait pas.
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            let _ = proxy.send_event(Msg::Exit);
        });
    }

    fn say(&mut self, text: &str) {
        self.notice = text.into();
        self.refresh();
    }

    /// Met à jour la barre d'outils et la page des paramètres.
    pub(super) fn refresh(&self) {
        self.render();
        self.update_page();
    }

    fn tell_page(&self, script: &str) {
        for tab in self.tabs.iter().filter(|t| address::is_settings(&t.url)) {
            if let Some(view) = &tab.view {
                let _ = view.evaluate_script(script);
            }
        }
    }

    fn update_page(&self) {
        if !self.tabs.iter().any(|t| address::is_settings(&t.url)) {
            return;
        }
        let settings = self.shared.settings.borrow();
        let list: Vec<_> = self
            .data
            .extensions
            .iter()
            .map(|e| {
                let mut v = json!(e);
                v["permissions"] = json!(extensions::describe(&e.permissions));
                v
            })
            .collect();
        let state = json!({
            "settings": *settings,
            "extensions": list,
            "permissions": self.permissions,
            "favorites": self.data.favorites,
            "downloads": self.default_downloads,
            "restart": settings.engine_args() != self.args,
            "updateReady": self.update_ready,
            "notice": self.notice,
            "version": update::CURRENT,
            "engine": engine_version(),
        });
        self.tell_page(&format!("window.update && update({state})"));
    }

    fn install(&mut self, ext: Extension) {
        if let Err(e) = engine::add_extension(&self.web(), ext, &self.proxy) {
            self.say(&format!("Extensions indisponibles, mettez WebView2 à jour ({e})"));
        }
    }

    fn fetched(&mut self, manual: bool, result: Result<Option<Extension>, String>) {
        match result {
            Ok(Some(ext)) => {
                let known = self.data.extensions.iter().find(|e| e.id == ext.id);
                let none = BTreeSet::new();
                let granted = known.map_or(&none, |e| &e.permissions);
                if known.is_some() && ext.permissions.is_subset(granted) {
                    self.install(ext);
                } else if self.question.is_some() && !manual {
                    // Une question à la fois : la prochaine recherche la reposera.
                    discard(&ext);
                } else {
                    if let Some(old) = self.question.replace(ext) {
                        discard(&old);
                    }
                    self.notice.clear();
                    self.layout();
                    self.refresh();
                }
            }
            Ok(None) if manual => self.say("Les extensions sont à jour."),
            Err(e) if manual => self.say(&format!("Extension : {e}.")),
            _ => {}
        }
    }

    pub(super) fn update_extensions(&self, manual: bool) {
        let list: Vec<_> = self
            .data
            .extensions
            .iter()
            .filter(|e| e.shop != Shop::Folder)
            .map(|e| (e.shop, e.id.clone(), e.version.clone()))
            .collect();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let (mut quiet, mut error) = (true, None);
            for (shop, id, version) in list {
                match extensions::fetch(shop, &id, &engine_version(), Some(&version)) {
                    Ok(None) => {}
                    Err(e) => error = Some(e),
                    found => {
                        quiet = false;
                        let _ = proxy.send_event(Msg::ExtensionFetched { manual: false, result: found });
                    }
                }
            }
            if manual && (quiet || error.is_some()) {
                let _ = proxy.send_event(Msg::ExtensionFetched { manual, result: error.map_or(Ok(None), Err) });
            }
        });
    }

    fn open_popup(&mut self, id: String) {
        let open = self.popup.take().map(|(id, ..)| id);
        // Le clic sur le bouton vient de fermer cette même fenêtre : c'est ce qui était voulu.
        let just_closed = self.popup_closed.take().filter(|(_, t)| t.elapsed() < Duration::from_millis(400));
        if open.or(just_closed.map(|(id, _)| id)).as_ref() == Some(&id) {
            return;
        }
        let Some(page) = self.data.extensions.iter().find(|e| e.id == id).and_then(|e| e.popup.clone()) else { return };
        let proxy = self.proxy.clone();
        let bounds = self.popup_bounds(POPUP.0, POPUP.1);
        let shown = json!(self.tabs[self.active].url).to_string();
        let built = web_view(&mut self.context, &self.args)
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    // Beaucoup d'extensions remplissent leur fenêtre juste après le chargement.
                    let proxy = proxy.clone();
                    std::thread::spawn(move || {
                        for wait in [60, 300, 700] {
                            std::thread::sleep(Duration::from_millis(wait));
                            let _ = proxy.send_event(Msg::PopupSize(0.0, 0.0));
                        }
                    });
                }
            })
            .with_initialization_script(ACTIVE_TAB.replace("URL_SHOWN", &shown))
            .with_bounds(bounds)
            .with_url(format!("chrome-extension://{id}/{page}"))
            .build_as_child(&self.window);
        match built {
            Ok(view) => {
                let _ = tab::watch_requests(&view, 0, &self.shared, &self.proxy);
                let _ = tab::watch_keys(&view, false, &self.proxy);
                let _ = tab::watch_popup(&view, &self.proxy);
                let _ = view.focus();
                self.popup = Some((id, view, Instant::now()));
            }
            Err(e) => self.say(&format!("Extension : {e}")),
        }
    }

    /// Avec 0, lance une mesure ; sinon applique la taille mesurée.
    fn place_popup(&self, width: f64, height: f64) {
        let Some((_, view, _)) = &self.popup else { return };
        if width >= 100.0 && height >= 40.0 {
            let _ = view.set_bounds(self.popup_bounds(width, height));
        }
        if width == 0.0 && height == 0.0 {
            let _ = tab::measure(view, MEASURE, &self.proxy);
        }
    }

    fn popup_bounds(&self, width: f64, height: f64) -> Rect {
        let (size, top) = (self.window_size(), self.bar_height());
        let width = width.clamp(120.0, 800.0).min(size.width - 16.0);
        let height = height.clamp(60.0, 600.0).min((size.height - top - 8.0).max(60.0));
        Rect {
            position: LogicalPosition::new(size.width - width - 8.0, top).into(),
            size: LogicalSize::new(width, height).into(),
        }
    }
}

fn zoom_of(view: &WebView) -> Option<f64> {
    let mut zoom = 0.0;
    unsafe { view.controller().ZoomFactor(&mut zoom).ok()? };
    Some(zoom)
}

fn engine_version() -> String {
    wry::webview_version().unwrap_or_else(|_| "130.0.0.0".into())
}

/// Efface une extension téléchargée puis refusée ; jamais un dossier de l'utilisateur.
fn discard(ext: &Extension) {
    if ext.shop != Shop::Folder {
        let _ = fs::remove_dir_all(&ext.dir);
        // Ne réussit que s'il ne reste aucune autre version.
        let _ = fs::remove_dir(extensions::root().join(&ext.id));
    }
}

/// Efface les versions précédentes.
fn keep_only(ext: &Extension) {
    let Ok(list) = fs::read_dir(extensions::root().join(&ext.id)) else { return };
    for dir in list.flatten().map(|d| d.path()).filter(|d| *d != ext.dir) {
        let _ = fs::remove_dir_all(dir);
    }
}

fn export(favorites: &[Page]) -> String {
    let links: String = favorites
        .iter()
        .map(|p| format!("    <DT><A HREF=\"{}\">{}</A>\n", escape(&p.url), escape(&p.title)))
        .collect();
    format!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Favoris</TITLE>\n<H1>Favoris</H1>\n<DL><p>\n{links}</DL><p>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_favorites_can_be_imported() {
        let pages = vec![Page::new("A & \"B\" <c>", "https://a.fr/?x=1&y=\"2\"")];
        assert_eq!(store::parse_bookmarks(&export(&pages)), pages);
    }
}
