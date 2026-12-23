//! Transforme ce que l'on tape dans la barre d'adresse en URL.

pub const HOME: &str = "https://rustique-app.home/";
const SEARCH: &str = "https://duckduckgo.com/?q=";

pub fn resolve(input: &str) -> String {
    let text = input.trim();
    if text.is_empty() {
        return HOME.into();
    }
    let lower = text.to_ascii_lowercase();
    if ["http://", "https://", "file://"].iter().any(|s| lower.starts_with(s)) || lower == "about:blank" {
        return text.into();
    }
    let b = text.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return format!("file:///{}", encode(&text.replace('\\', "/"), b"/:"));
    }
    match host_kind(text) {
        Some(Host::Local) => format!("http://{text}"),
        Some(Host::Public) => format!("https://{text}"),
        None => format!("{SEARCH}{}", encode(text, b"")),
    }
}

/// Seules les vraies pages web vont dans l'historique et les favoris.
pub fn is_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.starts_with(HOME)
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
