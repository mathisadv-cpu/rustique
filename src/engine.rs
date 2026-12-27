//! Accès direct à WebView2 pour ce que wry n'expose pas.

use crate::{
    Msg, Proxy, TabEvent,
    extensions::Extension,
    settings::*,
    tab::read,
};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, path::Path, rc::Rc};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use wry::{MemoryUsageLevel, WebView, WebViewExtWindows};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SitePermission {
    pub origin: String,
    pub kind: i32,
    pub allowed: bool,
}

/// Données à effacer.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Wipe {
    pub history: bool,
    pub cookies: bool,
    pub cache: bool,
    pub passwords: bool,
    pub forms: bool,
    /// 0 : depuis toujours.
    pub hours: u32,
}

fn profile(core: &ICoreWebView2) -> Result<ICoreWebView2Profile> {
    unsafe { core.cast::<ICoreWebView2_13>()?.Profile() }
}

/// Réglages communs à toutes les pages d'un profil. Un WebView2 ancien ignore ceux qu'il n'a pas.
pub fn apply_profile(view: &ICoreWebView2, s: &Settings) -> Result<()> {
    let profile = profile(view)?;
    unsafe {
        profile.SetPreferredColorScheme(match s.theme {
            Theme::Auto => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
            Theme::Light => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
            Theme::Dark => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
        })?;
        if Path::new(&s.download_folder).is_dir() {
            profile.SetDefaultDownloadFolderPath(&HSTRING::from(&s.download_folder))?;
        }
        profile.cast::<ICoreWebView2Profile3>()?.SetPreferredTrackingPreventionLevel(match s.tracking {
            0 => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
            1 => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
            2 => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
            _ => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
        })?;
        let autofill = profile.cast::<ICoreWebView2Profile6>()?;
        autofill.SetIsPasswordAutosaveEnabled(s.passwords)?;
        autofill.SetIsGeneralAutofillEnabled(s.autofill)
    }
}

pub fn default_downloads(view: &ICoreWebView2) -> String {
    profile(view).and_then(|p| read(|s| unsafe { p.DefaultDownloadFolderPath(s) })).unwrap_or_default()
}

/// Réglages propres à chaque page web.
pub fn apply_view(view: &WebView, s: &Settings, default_agent: &str) -> Result<()> {
    unsafe {
        let settings = view.webview().Settings()?;
        settings.SetIsScriptEnabled(s.javascript)?;
        settings.SetIsStatusBarEnabled(s.status_bar)?;
        settings.SetAreDevToolsEnabled(s.devtools)?;
        let agent = if s.user_agent.trim().is_empty() { default_agent } else { s.user_agent.trim() };
        if !agent.is_empty() {
            settings.cast::<ICoreWebView2Settings2>()?.SetUserAgent(&HSTRING::from(agent))?;
        }
    }
    let _ = view.zoom(f64::from(s.zoom) / 100.0);
    smart_screen(view, s.smart_screen)
}

/// Le moteur garde SmartScreen actif tant qu'une seule vue le demande.
pub fn smart_screen(view: &WebView, on: bool) -> Result<()> {
    unsafe { view.webview().Settings()?.cast::<ICoreWebView2Settings8>()?.SetIsReputationCheckingRequired(on) }
}

pub fn user_agent(view: &ICoreWebView2) -> String {
    let get = || unsafe {
        let s = view.Settings()?.cast::<ICoreWebView2Settings2>()?;
        read(|p| s.UserAgent(p))
    };
    get().unwrap_or_default()
}

pub fn set_shown(view: &WebView, shown: bool, saver: bool) {
    let _ = view.set_visible(shown);
    let level = if shown || !saver { MemoryUsageLevel::Normal } else { MemoryUsageLevel::Low };
    let _ = view.set_memory_usage_level(level);
}

/// `done` part à la fin de l'effacement.
pub fn wipe(view: &ICoreWebView2, what: Wipe, proxy: &Proxy, done: Msg) -> Result<()> {
    let mut kinds = 0;
    for (on, kind) in [
        (what.history, COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0),
        (what.history, COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY.0),
        (what.cookies, COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0),
        (what.cache, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0),
        (what.passwords, COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE.0),
        (what.forms, COREWEBVIEW2_BROWSING_DATA_KINDS_GENERAL_AUTOFILL.0),
    ] {
        if on {
            kinds |= kind;
        }
    }
    let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(kinds);
    let proxy = proxy.clone();
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
        let _ = proxy.send_event(match result {
            Ok(()) => done,
            Err(e) => Msg::Notice(format!("Effacement incomplet : {e}")),
        });
        Ok(())
    }));
    let profile = profile(view)?.cast::<ICoreWebView2Profile2>()?;
    unsafe {
        if what.hours == 0 {
            profile.ClearBrowsingData(kinds, &handler)
        } else {
            let now = crate::store::now() as f64;
            profile.ClearBrowsingDataInTimeRange(kinds, now - f64::from(what.hours) * 3600.0, now + 60.0, &handler)
        }
    }
}

pub fn list_permissions(view: &ICoreWebView2, proxy: &Proxy) -> Result<()> {
    let proxy = proxy.clone();
    unsafe {
        profile(view)?.cast::<ICoreWebView2Profile4>()?.GetNonDefaultPermissionSettings(
            &GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(move |_, list| {
                let Some(list) = list else { return Ok(()) };
                let mut count = 0;
                list.Count(&mut count)?;
                let mut out = vec![];
                for i in 0..count {
                    let item = list.GetValueAtIndex(i)?;
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    let mut state = COREWEBVIEW2_PERMISSION_STATE::default();
                    item.PermissionKind(&mut kind)?;
                    item.PermissionState(&mut state)?;
                    out.push(SitePermission {
                        origin: read(|p| item.PermissionOrigin(p))?,
                        kind: kind.0,
                        allowed: state == COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                    });
                }
                let _ = proxy.send_event(Msg::Permissions(out));
                Ok(())
            })),
        )
    }
}

pub fn forget_permission(view: &ICoreWebView2, origin: &str, kind: i32, proxy: &Proxy) -> Result<()> {
    let proxy = proxy.clone();
    unsafe {
        profile(view)?.cast::<ICoreWebView2Profile4>()?.SetPermissionState(
            COREWEBVIEW2_PERMISSION_KIND(kind),
            &HSTRING::from(origin),
            COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
            &SetPermissionStateCompletedHandler::create(Box::new(move |_| {
                let _ = proxy.send_event(Msg::PermissionsChanged);
                Ok(())
            })),
        )
    }
}

pub fn add_extension(view: &ICoreWebView2, mut ext: Extension, proxy: &Proxy) -> Result<()> {
    let proxy = proxy.clone();
    let dir = HSTRING::from(ext.dir.as_path());
    unsafe {
        profile(view)?.cast::<ICoreWebView2Profile7>()?.AddBrowserExtension(
            &dir,
            &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, added| {
                let result = result.and_then(|_| {
                    if let Some(added) = added {
                        ext.id = read(|p| added.Id(p))?;
                    }
                    Ok(ext)
                });
                let _ = proxy.send_event(Msg::ExtensionAdded(result.map_err(|e| e.message())));
                Ok(())
            })),
        )
    }
}

type Found = Box<dyn FnOnce(&ICoreWebView2BrowserExtension) -> Result<()>>;

/// Envoie la liste des extensions, après avoir agi sur l'une d'elles si demandé.
fn extensions(view: &ICoreWebView2, proxy: &Proxy, mut act: Option<(String, Found)>) -> Result<()> {
    let proxy = proxy.clone();
    unsafe {
        profile(view)?.cast::<ICoreWebView2Profile7>()?.GetBrowserExtensions(
            &ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| {
                let Some(list) = list else { return Ok(()) };
                let mut count = 0;
                list.Count(&mut count)?;
                let mut out = vec![];
                for i in 0..count {
                    let item = list.GetValueAtIndex(i)?;
                    let id = read(|p| item.Id(p))?;
                    if act.as_ref().is_some_and(|(wanted, _)| *wanted == id) {
                        return act.take().map_or(Ok(()), |(_, f)| f(&item));
                    }
                    let mut on = BOOL(0);
                    item.IsEnabled(&mut on)?;
                    out.push((id, on.as_bool()));
                }
                if act.is_none() {
                    let _ = proxy.send_event(Msg::Extensions(out));
                }
                Ok(())
            })),
        )
    }
}

pub fn list_extensions(view: &ICoreWebView2, proxy: &Proxy) -> Result<()> {
    extensions(view, proxy, None)
}

pub fn enable_extension(view: &ICoreWebView2, id: &str, on: bool, proxy: &Proxy) -> Result<()> {
    let done = proxy.clone();
    let act: Found = Box::new(move |e| unsafe {
        e.Enable(
            on,
            &BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
                let _ = done.send_event(Msg::ExtensionsChanged);
                Ok(())
            })),
        )
    });
    extensions(view, proxy, Some((id.into(), act)))
}

pub fn remove_extension(view: &ICoreWebView2, id: &str, proxy: &Proxy) -> Result<()> {
    let done = proxy.clone();
    let act: Found = Box::new(move |e| unsafe {
        e.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
            let _ = done.send_event(Msg::ExtensionsChanged);
            Ok(())
        })))
    });
    extensions(view, proxy, Some((id.into(), act)))
}

/// La page produit-elle du son, ou l'a-t-elle seulement coupé ?
pub fn is_playing(core: &ICoreWebView2) -> bool {
    let mut on = BOOL(0);
    let asked = core.cast::<ICoreWebView2_8>().and_then(|c| unsafe { c.IsDocumentPlayingAudio(&mut on) });
    asked.is_ok() && on.as_bool()
}

/// Fige une page cachée ; elle repart d'elle-même quand on la montre.
pub fn suspend(core: &ICoreWebView2) {
    if let Ok(core) = core.cast::<ICoreWebView2_3>() {
        unsafe {
            let _ = core.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
        }
    }
}

/// Demande les pages précédentes et suivantes d'un onglet, que WebView2 n'expose pas autrement.
pub fn navigation_history(
    core: &ICoreWebView2,
    id: u32,
    proxy: &Proxy,
    answer: impl FnOnce(String) -> TabEvent + 'static,
) -> Result<()> {
    let proxy = proxy.clone();
    let mut answer = Some(answer);
    unsafe {
        core.CallDevToolsProtocolMethod(
            w!("Page.getNavigationHistory"),
            w!("{}"),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, json| {
                if let Some(answer) = answer.take() {
                    let _ = proxy.send_event(Msg::Tab(id, answer(json)));
                }
                Ok(())
            })),
        )
    }
}

/// Ouvre une page en exécutant `script` avant les siens. `slot` reçoit de quoi le retirer ensuite.
pub fn load_with(core: &ICoreWebView2, script: &str, url: &str, slot: &Rc<RefCell<String>>) -> Result<()> {
    let (page, slot, url) = (core.clone(), slot.clone(), HSTRING::from(url));
    unsafe {
        core.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(script),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, id| {
                slot.replace(id);
                page.Navigate(&url)
            })),
        )
    }
}

pub fn remove_script(core: &ICoreWebView2, slot: &RefCell<String>) {
    let id = slot.take();
    if !id.is_empty() {
        unsafe {
            let _ = core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id));
        }
    }
}
