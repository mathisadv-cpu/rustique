//! Économies de mémoire : les onglets cachés libèrent leur page, et la fenêtre
//! réduite se fige.

use super::*;
use crate::tab::{Asleep, Probe};
use std::time::Duration;

/// Délai avant de reposer la question à un onglet occupé.
const RETRY: Duration = Duration::from_secs(60);
const KEEPER: Duration = Duration::from_secs(30);
const PAST_MAX: usize = 50;

/// Demande à la page ce qui serait perdu si on la libérait.
const PROBE: &str = r#"(()=>{
const media=[...document.querySelectorAll('video,audio')].some(m=>m.srcObject||!m.paused&&!m.ended&&!m.muted)||!!document.pictureInPictureElement;
let shown=location.href;try{shown=decodeURIComponent(shown.replaceAll('+',' '))}catch{}
const typed=[...document.querySelectorAll('textarea,input')].some(e=>{
if(e.type==='file')return e.files.length>0;
if(e.tagName==='INPUT'&&!/^(text|email|tel|url|number|password)$/.test(e.type))return false;
return!e.readOnly&&!e.disabled&&e.offsetParent&&e.value.trim()&&!shown.includes(e.value.trim())})
||[...document.querySelectorAll('[contenteditable=""],[contenteditable=true],[contenteditable=plaintext-only]')].some(e=>e.innerText.trim());
let store='';try{if(sessionStorage.length)store=JSON.stringify({...sessionStorage})}catch{}
return{media,typed:!!typed,x:scrollX,y:scrollY,origin:location.origin,store:store.length<2e6?store:null}})()"#;

impl Browser {
    /// Vue sur le profil web : un onglet s'il y en a un, sinon une page vide provisoire.
    pub(super) fn web(&mut self) -> ICoreWebView2 {
        let tab = self.tabs.iter().filter(|t| !address::is_settings(&t.url)).find_map(|t| t.view.as_ref());
        if let Some(view) = tab.or(self.keeper.as_ref().map(|(view, _)| view)) {
            return view.webview();
        }
        let view = web_view(&mut self.context, &self.args)
            .with_visible(false)
            .with_bounds(rect(0.0, 0.0, 0.0))
            .build_as_child(&self.window)
            .expect("profil web");
        let core = view.webview();
        self.keeper = Some((view, Instant::now()));
        self.prepare(&core);
        core
    }

    /// Règle le profil web avant toute page ; la première fois, relève aussi ses valeurs d'origine.
    pub(super) fn prepare(&mut self, core: &ICoreWebView2) {
        if self.default_agent.is_empty() {
            self.default_agent = engine::user_agent(core);
            self.default_downloads = engine::default_downloads(core);
            let _ = engine::list_extensions(core, &self.proxy);
            let _ = engine::list_permissions(core, &self.proxy);
        }
        let _ = engine::apply_profile(core, &self.profile_settings());
    }

    pub(super) fn profile_settings(&self) -> Settings {
        let mut s = self.shared.settings.borrow().clone();
        if s.download_folder.is_empty() {
            s.download_folder = self.default_downloads.clone();
        }
        s
    }

    fn delay(&self) -> Option<Duration> {
        let seconds = self.shared.settings.borrow().sleep_after;
        (seconds > 0).then(|| Duration::from_secs(seconds.into()))
    }

    /// Prochain moment où il y aura quelque chose à libérer.
    pub fn next_sleep(&self) -> Option<Instant> {
        let delay = self.delay();
        let tabs = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && t.view.is_some())
            .filter_map(|(_, t)| Some((t.hidden? + delay?).max(t.retry.unwrap_or(t.hidden?))));
        let keeper = self.keeper.as_ref().filter(|_| self.has_web_view()).map(|(_, since)| *since + KEEPER);
        tabs.chain(keeper).min()
    }

    fn has_web_view(&self) -> bool {
        self.tabs.iter().any(|t| t.view.is_some() && !address::is_settings(&t.url))
    }

    pub fn sleep_due(&mut self) {
        let now = Instant::now();
        if self.has_web_view() && self.keeper.as_ref().is_some_and(|(_, since)| now >= *since + KEEPER) {
            self.keeper = None;
        }
        let Some(delay) = self.delay() else { return };
        for i in 0..self.tabs.len() {
            let tab = &self.tabs[i];
            let due = tab.hidden.is_some_and(|h| now >= h + delay) && tab.retry.is_none_or(|r| now >= r);
            if i == self.active || tab.view.is_none() || !due {
                continue;
            }
            self.tabs[i].retry = Some(now + RETRY);
            if address::is_settings(&self.tabs[i].url) || self.tabs[i].url.starts_with(address::HOME) {
                // Pages internes : rien à y perdre.
                self.release(i, Asleep::default());
            } else if !self.busy(i) {
                self.probe(i);
            }
        }
    }

    /// Ce que l'on sait sans interroger la page.
    fn busy(&self, index: usize) -> bool {
        const NOTIFICATIONS: i32 = 4;
        let tab = &self.tabs[index];
        let Some(view) = &tab.view else { return true };
        let origin = tab.url.split('/').take(3).collect::<Vec<_>>().join("/");
        let host = origin.split("://").nth(1).unwrap_or_default();
        let notifies = self.permissions.iter().any(|p| {
            p.kind == NOTIFICATIONS && p.allowed && p.origin.trim_end_matches('/').trim_end_matches(":443") == origin
        });
        tab.loading
            || notifies
            || self.shared.settings.borrow().stays_awake(host)
            || self.shared.is_busy(tab.id)
            || engine::is_playing(&view.webview())
    }

    fn probe(&self, index: usize) {
        let tab = &self.tabs[index];
        let Some(view) = &tab.view else { return };
        let (id, proxy) = (tab.id, self.proxy.clone());
        let _ = view.evaluate_script_with_callback(PROBE, move |json| {
            if let Ok(probe) = serde_json::from_str::<Probe>(&json) {
                let _ = proxy.send_event(Msg::Tab(id, TabEvent::Probed(probe)));
            }
        });
    }

    pub(super) fn probed(&mut self, index: usize, probe: Probe) {
        let tab = &self.tabs[index];
        let Some(view) = &tab.view else { return };
        if index == self.active {
            if self.minimized && !probe.media && !self.busy(index) {
                engine::suspend(&view.webview());
            }
            return;
        }
        // Une session trop grosse pour être gardée compte comme un travail en cours.
        if probe.media || probe.typed || probe.store.is_none() {
            return;
        }
        let _ = engine::navigation_history(&view.webview(), tab.id, &self.proxy, |history| {
            TabEvent::Visited(probe, history)
        });
    }

    /// Dernière étape : la page a répondu, l'onglet a pu changer entre-temps.
    pub(super) fn fall_asleep(&mut self, index: usize, probe: Probe, history: &str) {
        let tab = &self.tabs[index];
        if index == self.active || tab.hidden.is_none() || self.busy(index) {
            return;
        }
        let Some((past, future)) = parse_history(history) else { return };
        let tab = &mut self.tabs[index];
        tab.past.extend(past);
        let extra = tab.past.len().saturating_sub(PAST_MAX);
        tab.past.drain(..extra);
        tab.future.splice(0..0, future);
        self.release(index, Asleep { x: probe.x, y: probe.y, origin: probe.origin, store: probe.store.unwrap_or_default() });
    }

    fn release(&mut self, index: usize, asleep: Asleep) {
        let tab = &mut self.tabs[index];
        tab.view = None;
        (tab.back, tab.forward, tab.loading) = (false, false, false);
        (tab.hidden, tab.retry) = (None, None);
        tab.asleep = Some(asleep);
        self.shared.forget(tab.id);
        self.render();
    }

    /// Affiche une vue et note depuis quand les autres sont cachées.
    pub(super) fn show_only(&mut self, index: usize) {
        let saver = self.shared.settings.borrow().memory_saver;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(view) = &tab.view else { continue };
            engine::set_shown(view, i == index && !self.minimized, saver);
            if i == index {
                (tab.hidden, tab.retry) = (None, None);
            } else if tab.hidden.is_none() {
                tab.hidden = Some(Instant::now());
            }
        }
    }

    pub(super) fn go_back(&mut self) {
        let tab = &mut self.tabs[self.active];
        if tab.back {
            tab.moving = true;
            let _ = tab.view.as_ref().map(|v| v.go_back());
        } else if let (Some(view), false) = (&tab.view, tab.past.is_empty()) {
            let _ = engine::navigation_history(&view.webview(), tab.id, &self.proxy, TabEvent::Rewind);
        }
    }

    /// Page d'avant la veille : on repart d'une vue neuve, en gardant les pages suivantes.
    pub(super) fn rewind(&mut self, index: usize, history: &str) {
        let tab = &mut self.tabs[index];
        let Some(url) = tab.past.pop() else { return };
        let next = parse_history(history).map(|(_, future)| future).unwrap_or_default();
        let left = std::mem::replace(&mut tab.url, url);
        tab.future.splice(0..0, std::iter::once(left).chain(next));
        tab.view = None;
        tab.asleep = None;
        tab.forward = false;
        self.shared.forget(tab.id);
        if index == self.active {
            self.select(index);
        }
    }

    pub(super) fn go_forward(&mut self) {
        let tab = &mut self.tabs[self.active];
        tab.moving = true;
        if tab.forward {
            let _ = tab.view.as_ref().map(|v| v.go_forward());
        } else if !tab.future.is_empty() {
            let url = tab.future.remove(0);
            if let Some(view) = &tab.view {
                let _ = view.load_url(&url);
            }
        }
    }

    /// Fenêtre réduite ou rétablie.
    pub(super) fn set_minimized(&mut self, on: bool) {
        if self.minimized == on || !self.shared.settings.borrow().memory_saver {
            return;
        }
        self.minimized = on;
        self.popup = None;
        engine::set_shown(&self.ui, !on && !self.fullscreen, true);
        self.show_only(self.active);
        if on {
            engine::suspend(&self.ui.webview());
            if !self.busy(self.active) {
                self.probe(self.active);
            }
        } else {
            self.render();
        }
    }
}

/// Pages avant et après la page courante, d'après `Page.getNavigationHistory`.
fn parse_history(json: &str) -> Option<(Vec<String>, Vec<String>)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let current = usize::try_from(value["currentIndex"].as_u64()?).ok()?;
    let urls = |list: &[serde_json::Value]| {
        list.iter().filter_map(|e| e["url"].as_str()).filter(|u| *u != "about:blank").map(String::from).collect()
    };
    let entries = value["entries"].as_array()?;
    Some((urls(entries.get(..current)?), urls(entries.get(current + 1..)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_around_the_current_page() {
        let json = r#"{"currentIndex":2,"entries":[{"url":"about:blank"},{"url":"a"},{"url":"b"},{"url":"c"}]}"#;
        assert_eq!(parse_history(json), Some((vec!["a".into()], vec!["c".into()])));
        assert_eq!(parse_history(r#"{"currentIndex":3,"entries":[]}"#), None);
    }
}
