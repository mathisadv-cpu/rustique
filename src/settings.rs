//! Les réglages, gardés dans `settings.json`.

use crate::store;
use serde::{Deserialize, Serialize};
use std::{fs, io};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Startup {
    Restore,
    Home,
    Pages,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Proxy {
    System,
    None,
    Custom,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    // Démarrage
    pub startup: Startup,
    pub startup_pages: String,
    pub homepage: String,
    pub new_tab: String,
    // Recherche
    pub engine: String,
    pub custom_engine: String,
    pub suggestions: bool,
    // Apparence
    pub theme: Theme,
    pub force_dark: bool,
    pub zoom: u32,
    pub favorites_bar: bool,
    pub home_button: bool,
    pub status_bar: bool,
    // Confidentialité
    /// De 0 (aucune) à 3 (stricte).
    pub tracking: u8,
    pub smart_screen: bool,
    pub https_first: bool,
    pub hide_local_ip: bool,
    pub history: bool,
    pub exit_history: bool,
    pub exit_cookies: bool,
    pub exit_cache: bool,
    // Sites
    pub javascript: bool,
    pub images: bool,
    pub autoplay: bool,
    pub block_popups: bool,
    pub block_camera: bool,
    pub block_microphone: bool,
    pub block_location: bool,
    pub block_notifications: bool,
    pub block_clipboard: bool,
    // Saisie automatique
    pub passwords: bool,
    pub autofill: bool,
    // Téléchargements
    pub download_folder: String,
    pub download_ask: bool,
    // Système
    pub languages: String,
    pub hardware: bool,
    /// Alléger les pages cachées et figer la fenêtre réduite.
    pub memory_saver: bool,
    /// Secondes avant de mettre en veille un onglet caché ; 0 : jamais.
    pub sleep_after: u32,
    pub awake_sites: String,
    pub proxy: Proxy,
    pub proxy_server: String,
    pub user_agent: String,
    pub devtools: bool,
    // Mises à jour
    pub auto_update: bool,
    pub extension_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup: Startup::Restore,
            startup_pages: String::new(),
            homepage: String::new(),
            new_tab: String::new(),
            engine: "duckduckgo".into(),
            custom_engine: String::new(),
            suggestions: true,
            theme: Theme::Auto,
            force_dark: false,
            zoom: 100,
            favorites_bar: false,
            home_button: true,
            status_bar: true,
            tracking: 2,
            smart_screen: true,
            https_first: true,
            hide_local_ip: false,
            history: true,
            exit_history: false,
            exit_cookies: false,
            exit_cache: false,
            javascript: true,
            images: true,
            autoplay: true,
            block_popups: true,
            block_camera: false,
            block_microphone: false,
            block_location: false,
            block_notifications: false,
            block_clipboard: false,
            passwords: false,
            autofill: true,
            download_folder: String::new(),
            download_ask: false,
            languages: String::new(),
            hardware: true,
            memory_saver: true,
            sleep_after: 60,
            awake_sites: String::new(),
            proxy: Proxy::System,
            proxy_server: String::new(),
            user_agent: String::new(),
            devtools: true,
            auto_update: true,
            extension_update: true,
        }
    }
}

const ENGINES: [(&str, &str); 8] = [
    ("duckduckgo", "https://duckduckgo.com/?q=%s"),
    ("google", "https://www.google.com/search?q=%s"),
    ("bing", "https://www.bing.com/search?q=%s"),
    ("qwant", "https://www.qwant.com/?q=%s"),
    ("ecosia", "https://www.ecosia.org/search?q=%s"),
    ("startpage", "https://www.startpage.com/sp/search?query=%s"),
    ("brave", "https://search.brave.com/search?q=%s"),
    ("wikipedia", "https://fr.wikipedia.org/w/index.php?search=%s"),
];

impl Settings {
    pub fn load() -> Self {
        let path = store::dir().join("settings.json");
        let Ok(text) = fs::read_to_string(&path) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = fs::rename(&path, path.with_extension("json.bak"));
            Self::default()
        })
    }

    pub fn save(&self) -> io::Result<()> {
        store::write("settings.json", &serde_json::to_vec_pretty(self)?)
    }

    /// Copie avec un seul réglage changé ; `None` si le nom ou la valeur ne convient pas.
    pub fn with(&self, key: &str, value: serde_json::Value) -> Option<Self> {
        let mut all = serde_json::to_value(self).ok()?;
        *all.get_mut(key)? = value;
        serde_json::from_value(all).ok()
    }

    /// Ramène chaque valeur dans ce que le navigateur sait appliquer.
    pub fn clean(mut self) -> Self {
        self.zoom = self.zoom.clamp(25, 500);
        self.tracking = self.tracking.min(3);
        // Ces deux valeurs finissent dans la ligne de commande du moteur.
        self.languages.retain(|c| c.is_ascii_alphanumeric() || "-,".contains(c));
        self.proxy_server.retain(|c| c.is_ascii_alphanumeric() || "-._:/[]=;".contains(c));
        if self.sleep_after > 0 {
            self.sleep_after = self.sleep_after.max(5);
        }
        self.user_agent.retain(|c| !c.is_control());
        self
    }

    /// Site que l'utilisateur veut garder actif ; `exemple.fr` vaut aussi pour `www.exemple.fr`.
    pub fn stays_awake(&self, host: &str) -> bool {
        self.awake_sites.split_whitespace().any(|site| {
            let site = site.split("://").last().unwrap_or(site).split('/').next().unwrap_or(site);
            !site.is_empty() && host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
    }

    /// Modèle d'URL où `%s` est le texte cherché.
    pub fn search(&self) -> &str {
        let custom = self.custom_engine.trim();
        if self.engine == "custom" && custom.contains("%s") && custom.starts_with("http") {
            return custom;
        }
        ENGINES.iter().find(|(id, _)| *id == self.engine).unwrap_or(&ENGINES[0]).1
    }

    /// Options du moteur, fixées au lancement : les changer demande un redémarrage.
    pub fn engine_args(&self) -> String {
        // Les options par défaut de wry, sauf qu'on garde SmartScreen disponible.
        let mut args = vec!["--disable-features=msWebOOUI,msPdfOOUI".to_string()];
        if self.force_dark {
            args.push("--enable-features=WebContentsForceDark".into());
        }
        if self.hide_local_ip {
            args.push("--force-webrtc-ip-handling-policy=default_public_interface_only".into());
        }
        if !self.images {
            args.push("--blink-settings=imagesEnabled=false".into());
        }
        if !self.autoplay {
            args.push("--autoplay-policy=user-gesture-required".into());
        }
        if !self.hardware {
            args.push("--disable-gpu".into());
        }
        if !self.languages.is_empty() {
            args.push(format!("--accept-lang={}", self.languages));
        }
        match self.proxy {
            Proxy::System => {}
            Proxy::None => args.push("--no-proxy-server".into()),
            Proxy::Custom if self.proxy_server.is_empty() => {}
            Proxy::Custom => args.push(format!("--proxy-server={}", self.proxy_server)),
        }
        args.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cannot_inject_engine_options() {
        let s = Settings {
            proxy: Proxy::Custom,
            proxy_server: "a:1 --no-sandbox\"".into(),
            languages: "fr --disable-web-security".into(),
            ..Default::default()
        }
        .clean();
        assert_eq!(s.engine_args().split(' ').count(), 3);
    }

    #[test]
    fn changes_one_setting() {
        let s = Settings::default();
        assert_eq!(s.with("zoom", 150.into()).unwrap().zoom, 150);
        assert!(s.with("zoom", "x".into()).is_none());
        assert!(s.with("inconnu", 1.into()).is_none());
    }

    #[test]
    fn awake_sites() {
        let s = Settings { awake_sites: "https://a.fr/x\nmail.b.com".into(), ..Default::default() };
        assert!(s.stays_awake("a.fr") && s.stays_awake("www.a.fr") && s.stays_awake("mail.b.com"));
        assert!(!s.stays_awake("aa.fr") && !s.stays_awake("b.com"));
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let s: Settings = serde_json::from_str(r#"{"engine":"qwant","inconnu":1}"#).unwrap();
        assert!(s.smart_screen && s.search().contains("qwant"));
        let s = Settings { engine: "custom".into(), custom_engine: "javascript:%s".into(), ..s };
        assert!(s.search().contains("duckduckgo"));
    }
}
