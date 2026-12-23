//! Un onglet : une vue WebView2 et les événements qu'elle envoie.

use crate::{Cmd, Msg, Proxy, TabEvent, address};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::*,
    core::{BOOL, Interface, PWSTR, Result},
};
use wry::{WebView, WebViewExtWindows};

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
}

impl Tab {
    pub fn new(id: u32, title: String, url: String) -> Self {
        Self { id, view: None, title, url, icon: String::new(), back: false, forward: false, loading: false }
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

fn read(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut s = PWSTR::null();
    get(&mut s)?;
    Ok(take_pwstr(s))
}

pub fn watch(view: &WebView, id: u32, proxy: &Proxy) -> Result<()> {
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
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, _| {
                send(TabEvent::Loading(true));
                Ok(())
            })),
            &mut token,
        )?;
        let send = sender();
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                send(TabEvent::Loading(false));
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
    watch_keys(view, false, proxy)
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
            VK_LEFT if toolbar => Cmd::Back,
            VK_RIGHT if toolbar => Cmd::Forward,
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
