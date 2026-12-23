//! Téléchargement et lecture des extensions des boutiques Chrome et Edge.

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const MAX_UNPACKED: u64 = 800 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shop {
    Chrome,
    Edge,
    /// Dossier choisi sur le disque.
    Folder,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub shop: Shop,
    pub dir: PathBuf,
    pub enabled: bool,
    pub popup: Option<String>,
    pub options: Option<String>,
    /// Image en `data:`.
    pub icon: String,
    pub permissions: BTreeSet<String>,
}

type Result<T> = std::result::Result<T, String>;

pub fn root() -> PathBuf {
    crate::store::dir().join("Extensions")
}

/// Trouve la boutique et l'identifiant dans une adresse, ou un identifiant seul.
pub fn target(text: &str) -> Option<(Shop, String)> {
    let id = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|p| p.len() == 32 && p.bytes().all(|b| (b'a'..=b'p').contains(&b)))?;
    let shop = if text.contains("microsoftedge.microsoft.com") { Shop::Edge } else { Shop::Chrome };
    Some((shop, id.into()))
}

/// Identique, mais seulement sur la page d'une extension dans une vraie boutique.
pub fn shop_page(url: &str) -> Option<(Shop, String)> {
    ["https://chromewebstore.google.com/detail/", "https://microsoftedge.microsoft.com/addons/detail/"]
        .iter()
        .any(|p| url.starts_with(p))
        .then(|| target(url))?
}

/// Télécharge, vérifie et décompresse. `installed` : ne rien faire si cette version est la dernière.
pub fn fetch(shop: Shop, id: &str, engine: &str, installed: Option<&str>) -> Result<Option<Extension>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let base = match shop {
        Shop::Chrome => "https://clients2.google.com/service/update2/crx",
        Shop::Edge => "https://edge.microsoft.com/extensionwebstorebase/v1/crx",
        Shop::Folder => return Ok(None),
    };
    let xml = agent
        .get(format!("{base}?prodversion={engine}&acceptformat=crx3&x=id%3D{id}%26v%3D0%26uc"))
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("boutique injoignable ({e})"))?;
    let offer = Offer::parse(&xml).ok_or("extension introuvable dans la boutique")?;
    if installed.is_some_and(|v| same_version(v, &offer.version)) {
        return Ok(None);
    }
    // Edge distribue ses fichiers sans chiffrement : c'est l'empreinte, reçue en HTTPS, qui fait foi.
    let bytes = agent
        .get(&offer.url)
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(MAX_DOWNLOAD).read_to_vec())
        .map_err(|e| format!("téléchargement interrompu ({e})"))?;
    if hex(&Sha256::digest(&bytes)) != offer.sha256 {
        return Err("le fichier reçu ne correspond pas à celui de la boutique".into());
    }
    let (key, zip) = open_crx(&bytes, id)?;
    // Un dossier par version : l'ancienne reste utilisable jusqu'à la bascule.
    let dir = root().join(id).join(safe_name(&offer.version));
    let _ = fs::remove_dir_all(&dir);
    let result = unzip(zip, &dir).and_then(|_| {
        // La clé publique donne à l'extension le même identifiant que dans la boutique.
        let mut manifest = manifest(&dir)?;
        manifest["key"] = BASE64_STANDARD.encode(key).into();
        fs::write(dir.join("manifest.json"), manifest.to_string()).map_err(|e| e.to_string())?;
        read(&dir, shop, id)
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    result.map(Some)
}

/// Pour Chromium, `1.2` et `1.2.0` sont la même version.
fn same_version(a: &str, b: &str) -> bool {
    let trim = |v: &str| v.trim_end_matches(".0").to_string();
    trim(a) == trim(b)
}

struct Offer {
    url: String,
    version: String,
    sha256: String,
}

impl Offer {
    fn parse(xml: &str) -> Option<Self> {
        let tag = xml.split("<updatecheck").nth(1)?.split('>').next()?;
        let get = |name: &str| {
            let value = tag.split(&format!(" {name}=\"")).nth(1)?.split('"').next()?;
            Some(value.replace("&amp;", "&"))
        };
        Some(Self { url: get("codebase")?, version: get("version")?, sha256: get("hash_sha256")?.to_ascii_lowercase() })
    }
}

/// Renvoie la clé publique et l'archive d'un fichier CRX3.
fn open_crx<'a>(crx: &'a [u8], id: &str) -> Result<(&'a [u8], &'a [u8])> {
    let bad = "fichier d'extension illisible";
    let word = |at: usize| Some(u32::from_le_bytes(crx.get(at..at + 4)?.try_into().ok()?) as usize);
    if crx.get(..4) != Some(b"Cr24") || word(4) != Some(3) {
        return Err(bad.into());
    }
    let end = word(8).and_then(|n| n.checked_add(12)).ok_or(bad)?;
    let (header, zip) = (crx.get(12..end).ok_or(bad)?, &crx[end..]);
    // Champs 2 et 3 : preuves RSA et ECDSA ; dans chacune, champ 1 : clé publique.
    fields(header)
        .filter(|(n, _)| *n == 2 || *n == 3)
        .filter_map(|(_, proof)| fields(proof).find(|(n, _)| *n == 1).map(|(_, key)| key))
        .find(|key| key_id(key) == id)
        .map(|key| (key, zip))
        .ok_or_else(|| "l'extension n'est pas signée par son auteur".into())
}

fn key_id(key: &[u8]) -> String {
    Sha256::digest(key)[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect()
}

/// Champs de type « octets » d'un message protobuf ; s'arrête au premier autre type.
fn fields(mut data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    fn varint(data: &mut &[u8]) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = data.split_first()?;
            *data = rest;
            value |= u64::from(b & 127) << shift;
            if b < 128 {
                return Some(value);
            }
        }
        None
    }
    std::iter::from_fn(move || {
        let tag = varint(&mut data)?;
        if tag & 7 != 2 {
            return None;
        }
        let len = usize::try_from(varint(&mut data)?).ok()?;
        let (value, rest) = data.split_at_checked(len)?;
        data = rest;
        Some((tag >> 3, value))
    })
}

fn unzip(bytes: &[u8], dir: &Path) -> Result<()> {
    let fail = |e: &dyn std::fmt::Display| format!("archive illisible ({e})");
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| fail(&e))?;
    let mut left = MAX_UNPACKED;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| fail(&e))?;
        // `enclosed_name` refuse les chemins qui sortiraient du dossier.
        let name = file.enclosed_name().ok_or("chemin interdit dans l'archive")?;
        // Réservé à la boutique ; Chromium refuse un dossier qui le contient.
        if name.starts_with("_metadata") {
            continue;
        }
        let path = dir.join(name);
        if file.is_dir() {
            fs::create_dir_all(&path).map_err(|e| fail(&e))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| fail(&e))?;
        }
        let mut out = fs::File::create(&path).map_err(|e| fail(&e))?;
        let written = std::io::copy(&mut (&mut file).take(left + 1), &mut out).map_err(|e| fail(&e))?;
        left = left.checked_sub(written).ok_or("extension trop volumineuse")?;
    }
    Ok(())
}

fn manifest(dir: &Path) -> Result<Value> {
    let text = fs::read_to_string(dir.join("manifest.json")).map_err(|_| "manifest.json absent de ce dossier")?;
    serde_json::from_str(&strip_comments(text.trim_start_matches('\u{feff}')))
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| "manifest.json illisible".into())
}

/// Chrome accepte les commentaires `//` et `/* */` dans les manifestes.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(_)) if quoted => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            ('"', _) => quoted = !quoted,
            ('/', Some('/')) if !quoted => {
                while chars.next_if(|c| *c != '\n').is_some() {}
                continue;
            }
            ('/', Some('*')) if !quoted => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// Décrit l'extension d'un dossier.
pub fn read(dir: &Path, shop: Shop, id: &str) -> Result<Extension> {
    let m = manifest(dir)?;
    let text = |v: &Value| v.as_str().map(|s| localize(dir, &m, s)).unwrap_or_default();
    let action = ["action", "browser_action", "page_action"].iter().map(|k| &m[*k]).find(|v| v.is_object());
    let page = |v: &Value| v.as_str().map(|s| s.trim_start_matches('/').to_string()).filter(|s| !s.is_empty());
    let mut permissions = BTreeSet::new();
    let lists = [&m["permissions"], &m["host_permissions"]].into_iter();
    let scripts = m["content_scripts"].as_array().into_iter().flatten().map(|s| &s["matches"]);
    for p in lists.chain(scripts).filter_map(Value::as_array).flatten().filter_map(Value::as_str) {
        permissions.insert(p.to_string());
    }
    Ok(Extension {
        id: id.into(),
        name: Some(text(&m["name"])).filter(|n| !n.is_empty()).ok_or("extension sans nom")?,
        version: m["version"].as_str().unwrap_or_default().into(),
        description: text(&m["description"]),
        shop,
        dir: dir.into(),
        enabled: true,
        popup: action.and_then(|a| page(&a["default_popup"])),
        options: page(&m["options_ui"]["page"]).or_else(|| page(&m["options_page"])),
        icon: icon(dir, &m["icons"]).unwrap_or_default(),
        permissions,
    })
}

fn localize(dir: &Path, manifest: &Value, text: &str) -> String {
    let Some(key) = text.strip_prefix("__MSG_").and_then(|t| t.strip_suffix("__")) else { return text.into() };
    ["fr", manifest["default_locale"].as_str().unwrap_or("en")]
        .iter()
        .filter_map(|lang| fs::read_to_string(dir.join("_locales").join(safe_name(lang)).join("messages.json")).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&strip_comments(t.trim_start_matches('\u{feff}'))).ok())
        .find_map(|m| {
            let (_, v) = m.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?;
            Some(v["message"].as_str()?.to_string())
        })
        .unwrap_or_else(|| key.into())
}

fn icon(dir: &Path, icons: &Value) -> Option<String> {
    let mut sizes: Vec<(u32, &str)> =
        icons.as_object()?.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?))).collect();
    sizes.sort();
    let (_, name) = sizes.iter().find(|(n, _)| *n >= 32).or(sizes.last())?;
    let path = dir.join(name.trim_start_matches('/')).canonicalize().ok()?;
    // Le manifeste ne doit pas pouvoir désigner un fichier hors de l'extension.
    if !path.starts_with(dir.canonicalize().ok()?) {
        return None;
    }
    let kind = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpeg",
        "webp" => "webp",
        _ => return None,
    };
    Some(format!("data:image/{kind};base64,{}", BASE64_STANDARD.encode(fs::read(path).ok()?)))
}

fn safe_name(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' }).collect()
}

/// Ce que l'extension pourra faire, en clair.
pub fn describe(permissions: &BTreeSet<String>) -> Vec<String> {
    let is_site = |p: &str| p.contains("://") || p == "<all_urls>";
    let everywhere =
        |p: &str| p == "<all_urls>" || p.split("://").nth(1).is_some_and(|h| h.starts_with("*/") || h == "*");
    let mut out = vec![];
    let sites: Vec<&str> = permissions.iter().map(String::as_str).filter(|p| is_site(p)).collect();
    if sites.iter().any(|p| everywhere(p)) {
        out.push("lire et modifier tout ce que vous faites sur tous les sites".into());
    } else if !sites.is_empty() {
        let hosts: BTreeSet<&str> = sites.iter().filter_map(|p| p.split('/').nth(2)).collect();
        let shown = hosts.iter().take(5).copied().collect::<Vec<_>>().join(", ");
        let more = if hosts.len() > 5 { format!(" et {} autres", hosts.len() - 5) } else { String::new() };
        out.push(format!("lire et modifier vos données sur {shown}{more}"));
    }
    let mut others = vec![];
    for p in permissions.iter().map(String::as_str).filter(|p| !is_site(p)) {
        out.push(
            match p {
                "tabs" | "webNavigation" => "voir les pages que vous visitez",
                "history" => "lire et modifier votre historique",
                "bookmarks" => "lire et modifier vos favoris",
                "cookies" => "lire et modifier vos cookies",
                "downloads" => "gérer vos téléchargements",
                "clipboardRead" => "lire votre presse-papiers",
                "geolocation" => "connaître votre position",
                "management" => "gérer vos autres extensions",
                "nativeMessaging" => "communiquer avec des programmes de votre PC",
                "proxy" => "contrôler votre connexion",
                "privacy" => "modifier vos réglages de confidentialité",
                "debugger" => "contrôler entièrement les pages ouvertes",
                "desktopCapture" | "tabCapture" => "enregistrer votre écran",
                "webRequest" | "webRequestBlocking" | "declarativeNetRequest" => "bloquer ou modifier des requêtes",
                other => {
                    others.push(other);
                    continue;
                }
            }
            .into(),
        );
    }
    if !others.is_empty() {
        out.push(format!("utiliser : {}", others.join(", ")));
    }
    let mut seen = BTreeSet::new();
    out.retain(|p: &String| seen.insert(p.clone()));
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ids() {
        let id = "ddkjiahejlhfcafbddmgiahcphecmpfh";
        let chrome = format!("https://chromewebstore.google.com/detail/ublock/{id}?hl=fr");
        let edge = format!("https://microsoftedge.microsoft.com/addons/detail/x/{id}");
        assert_eq!(shop_page(&chrome), Some((Shop::Chrome, id.into())));
        assert_eq!(shop_page(&edge), Some((Shop::Edge, id.into())));
        assert_eq!(shop_page(&format!("https://evil.test/detail/{id}")), None);
        assert_eq!(target(id), Some((Shop::Chrome, id.into())));
        assert_eq!(target("ublock"), None);
    }

    #[test]
    fn reads_offer() {
        let xml = r#"<app status="ok"><updatecheck status="ok" codebase="http://a/b?x=1&amp;y=2" version="1.2" hash_sha256="AB"/></app>"#;
        let o = Offer::parse(xml).unwrap();
        assert_eq!((o.url.as_str(), o.version.as_str(), o.sha256.as_str()), ("http://a/b?x=1&y=2", "1.2", "ab"));
        assert!(Offer::parse(r#"<updatecheck status="noupdate"/>"#).is_none());
    }

    #[test]
    fn crx_key_must_match_id() {
        let key = b"cle publique";
        let proof = [&[0x0a, key.len() as u8][..], key].concat();
        let header = [&[0x12, proof.len() as u8][..], &proof].concat();
        let crx = [b"Cr24", &3u32.to_le_bytes()[..], &(header.len() as u32).to_le_bytes(), &header, b"PK"].concat();
        assert_eq!(open_crx(&crx, &key_id(key)), Ok((&key[..], &b"PK"[..])));
        assert!(open_crx(&crx, "aaaa").is_err());
        assert!(open_crx(&crx[..14], &key_id(key)).is_err());
    }

    #[test]
    fn versions() {
        assert!(same_version("2026.1223.54", "2026.1223.54.0"));
        assert!(!same_version("1.2", "1.20"));
    }

    #[test]
    fn comments() {
        let v: Value =
            serde_json::from_str(&strip_comments("{ // a\n\"u\": \"http://x\\\"//\", /* b */ \"n\": 1}")).unwrap();
        assert_eq!((v["u"].as_str(), v["n"].as_i64()), (Some("http://x\"//"), Some(1)));
    }

    #[test]
    fn permissions_in_plain_words() {
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        assert!(describe(&set(&["*://*/*"]))[0].contains("tous les sites"));
        assert!(describe(&set(&["https://*.a.fr/*"]))[0].contains("*.a.fr"));
        assert_eq!(describe(&set(&["webRequest", "declarativeNetRequest", "storage"])).len(), 2);
    }
}
