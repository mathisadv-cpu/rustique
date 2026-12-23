//! Transforme ce que l'on tape dans la barre d'adresse en URL.

pub const HOME: &str = "https://rustique-app.home/";
pub const SETTINGS: &str = "https://rustique-settings.home/";
/// Ce que l'on voit, et que l'on peut taper, pour la page des paramètres.
const SETTINGS_ALIAS: &str = "rustique:parametres";

/// `search` : modèle du moteur de recherche, où `%s` est le texte.
pub fn resolve(input: &str, search: &str) -> String {
    let text = input.trim();
    if text.is_empty() {
        return HOME.into();
    }
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix(SETTINGS_ALIAS) {
        return format!("{SETTINGS}{}", if rest.starts_with('#') { rest } else { "" });
    }
    if ["http://", "https://", "file://", "chrome-extension://"].iter().any(|s| lower.starts_with(s)) || lower == "about:blank" {
        return text.into();
    }
    let b = text.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return format!("file:///{}", encode(&text.replace('\\', "/"), b"/:"));
    }
    match host_kind(text) {
        Some(Host::Local) => format!("http://{text}"),
        Some(Host::Public) => format!("https://{text}"),
        None => search.replace("%s", &encode(text, b"")),
    }
}

/// Seules les vraies pages web vont dans l'historique et les favoris.
pub fn is_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.starts_with(HOME) && !is_settings(url)
}

pub fn is_settings(url: &str) -> bool {
    url.starts_with(SETTINGS)
}

/// Texte de la barre d'adresse.
pub fn display(url: &str) -> String {
    match url.strip_prefix(SETTINGS) {
        Some(section) => format!("{SETTINGS_ALIAS}{section}"),
        None if url.starts_with(HOME) => String::new(),
        None => url.into(),
    }
}

/// Hôte d'une adresse `http://` publique, que l'on peut tenter en HTTPS.
pub fn insecure_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    // Un port précis ou une adresse locale : le site n'a sûrement pas de version HTTPS au même endroit.
    let public = !host.contains([':', '@']) && matches!(host_kind(host), Some(Host::Public));
    let local = [".local", ".localhost", ".lan", ".home", ".internal", ".test"].iter().any(|s| host.ends_with(s));
    (public && !local).then_some(host)
}

enum Host {
    Local,
    Public,
}

fn host_kind(text: &str) -> Option<Host> {
    if text.contains(char::is_whitespace) {
        return None;
    }
    let authority = text.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) => {
            port.parse::<u16>().ok()?;
            h
        }
        None => authority,
    };
    if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Some(Host::Local);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let valid = labels.len() > 1
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'));
    let tld = labels.last()?;
    (valid && tld.chars().count() > 1 && tld.chars().any(char::is_alphabetic)).then_some(Host::Public)
}

fn encode(text: &str, keep: &[u8]) -> String {
    text.bytes()
        .map(|b| match b {
            b if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || keep.contains(&b) => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = "https://duckduckgo.com/?q=";

    fn resolve(input: &str) -> String {
        super::resolve(input, "https://duckduckgo.com/?q=%s")
    }

    #[test]
    fn internal_pages() {
        let url = resolve("rustique:parametres#extensions");
        assert_eq!(url, format!("{SETTINGS}#extensions"));
        assert_eq!(display(&url), "rustique:parametres#extensions");
        assert_eq!(display(HOME), "");
        assert!(!is_web(&url));
    }

    #[test]
    fn https_upgrade_targets() {
        assert_eq!(insecure_host("http://example.com/a"), Some("example.com"));
        for url in ["https://a.fr", "http://localhost/", "http://192.168.1.1/", "http://a.fr:8080/", "http://nas.local/"] {
            assert_eq!(insecure_host(url), None, "{url}");
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(resolve(" rust-lang.org/learn "), "https://rust-lang.org/learn");
        assert_eq!(resolve("http://a.fr"), "http://a.fr");
        assert_eq!(resolve("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(resolve("192.168.1.1"), "http://192.168.1.1");
        assert_eq!(resolve("C:\\Mes docs\\a.html"), "file:///C:/Mes%20docs/a.html");
        assert_eq!(resolve(""), HOME);
    }

    #[test]
    fn searches() {
        assert_eq!(resolve("crêpe & cidre"), "https://duckduckgo.com/?q=cr%C3%AApe%20%26%20cidre");
        for q in ["rust", "3.14", "javascript:alert(1)", "a@b.fr", "c'est quoi rust.", "note: x"] {
            assert!(resolve(q).starts_with(SEARCH), "{q}");
        }
    }
}
