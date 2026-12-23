//! Favoris, historique et onglets ouverts, gardés dans un fichier JSON local.

use crate::extensions::Extension;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf, time::SystemTime};

const HISTORY_MAX: usize = 2000;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Page {
    pub title: String,
    pub url: String,
    /// Dernière visite, en secondes depuis 1970.
    pub at: u64,
}

impl Page {
    pub fn new(title: &str, url: &str) -> Self {
        Self { title: title.into(), url: url.into(), at: 0 }
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub favorites: Vec<Page>,
    /// Du plus ancien au plus récent.
    pub history: Vec<Page>,
    pub session: Vec<Page>,
    pub active: usize,
    pub extensions: Vec<Extension>,
}

pub fn dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Rustique")
}

/// Écrit d'abord à côté : une coupure ne laisse jamais un fichier à moitié plein.
pub fn write(name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir())?;
    let path = dir().join(name);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)
}

/// Lit les favoris exportés par un autre navigateur (format Netscape).
pub fn parse_bookmarks(html: &str) -> Vec<Page> {
    let decode = |s: &str| {
        s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
    };
    // Recherche sans tenir compte de la casse ; `to_ascii_lowercase` garde les mêmes positions.
    let lower = html.to_ascii_lowercase();
    let mut out = vec![];
    let mut at = 0;
    while let Some(start) = lower[at..].find("<a ").map(|i| at + i) {
        let Some(open) = lower[start..].find('>').map(|i| start + i) else { break };
        let Some(end) = lower[open..].find("</a>").map(|i| open + i) else { break };
        at = end;
        let Some(href) = lower[start..open].find("href=\"").map(|i| start + i + 6) else { continue };
        let Some(close) = html[href..open].find('"').map(|i| href + i) else { continue };
        let url = decode(&html[href..close]);
        if crate::address::is_web(&url) {
            out.push(Page::new(&decode(&html[open + 1..end]), &url));
        }
    }
    out
}

impl Data {
    pub fn load() -> Self {
        let path = dir().join("data.json");
        let Ok(text) = fs::read_to_string(&path) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            // Fichier abîmé : on le met de côté plutôt que de l'écraser.
            let _ = fs::rename(&path, path.with_extension("json.bak"));
            Self::default()
        })
    }

    pub fn save(&self) -> io::Result<()> {
        write("data.json", &serde_json::to_vec(self)?)
    }

    pub fn visit(&mut self, page: Page) {
        self.history.retain(|p| p.url != page.url);
        self.history.push(page);
        let extra = self.history.len().saturating_sub(HISTORY_MAX);
        self.history.drain(..extra);
    }

    pub fn is_favorite(&self, url: &str) -> bool {
        self.favorites.iter().any(|p| p.url == url)
    }

    pub fn toggle_favorite(&mut self, page: Page) {
        if self.is_favorite(&page.url) {
            self.favorites.retain(|p| p.url != page.url);
        } else {
            self.favorites.push(page);
        }
    }

    pub fn suggest(&self, text: &str) -> Vec<&Page> {
        let q = text.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let mut found: Vec<&Page> = vec![];
        for p in self.favorites.iter().chain(self.history.iter().rev()) {
            let hit = p.url.to_lowercase().contains(&q) || p.title.to_lowercase().contains(&q);
            if hit && !found.iter().any(|f| f.url == p.url) {
                found.push(p);
                if found.len() == 8 {
                    break;
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(n: usize) -> Page {
        Page::new(&format!("Page {n}"), &format!("https://x.fr/{n}"))
    }

    #[test]
    fn history_is_unique_and_bounded() {
        let mut d = Data::default();
        (0..HISTORY_MAX + 5).for_each(|n| d.visit(page(n)));
        d.visit(page(10));
        assert_eq!(d.history.len(), HISTORY_MAX);
        assert_eq!(d.history.last(), Some(&page(10)));
        assert_eq!(d.suggest("PAGE").len(), 8);
        assert_eq!(d.suggest("page")[0], &page(10));
    }

    #[test]
    fn imports_bookmarks() {
        let html = r#"<DT><A HREF="https://é.fr/?a=1&amp;b" ADD_DATE="1">Été &lt;3</A><DT><a href="javascript:x">non</a>"#;
        assert_eq!(parse_bookmarks(html), [Page::new("Été <3", "https://é.fr/?a=1&b")]);
        assert!(parse_bookmarks("<a href=\"https://a.fr").is_empty());
    }

    #[test]
    fn favorites_toggle() {
        let mut d = Data::default();
        d.toggle_favorite(page(1));
        assert!(d.is_favorite("https://x.fr/1"));
        d.toggle_favorite(page(1));
        assert!(d.favorites.is_empty());
    }
}
