//! Favoris, historique et onglets ouverts, gardés dans un fichier JSON local.

use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

const HISTORY_MAX: usize = 2000;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Page {
    pub title: String,
    pub url: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub favorites: Vec<Page>,
    /// Du plus ancien au plus récent.
    pub history: Vec<Page>,
    pub session: Vec<Page>,
    pub active: usize,
}

pub fn dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Rustique")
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
        fs::create_dir_all(dir())?;
        let path = dir().join("data.json");
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        fs::rename(tmp, path)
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
        Page { title: format!("Page {n}"), url: format!("https://x.fr/{n}") }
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
    fn favorites_toggle() {
        let mut d = Data::default();
        d.toggle_favorite(page(1));
        assert!(d.is_favorite("https://x.fr/1"));
        d.toggle_favorite(page(1));
        assert!(d.favorites.is_empty());
    }
}
