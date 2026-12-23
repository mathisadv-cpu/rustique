//! Mises à jour automatiques depuis les releases GitHub.
//!
//! Le nouvel exécutable n'est installé que si son empreinte SHA-256
//! correspond à celle publiée par GitHub pour ce fichier.

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, time::Duration};

const API: &str = "https://api.github.com/repos/mathisadv-cpu/rustique/releases/latest";
const DOWNLOADS: &str = "https://github.com/mathisadv-cpu/rustique/releases/download/";
const ASSET: &str = "rustique.exe";
const MAX_SIZE: u64 = 100 * 1024 * 1024;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Candidate {
    version: Version,
    url: String,
    sha256: String,
}

/// Installe la dernière version si elle est plus récente que `installed`.
/// Elle sera active au prochain démarrage.
pub fn run(installed: &Version) -> Result<Option<Version>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .https_only(true)
        .user_agent("rustique")
        .build()
        .into();
    let release: Release = agent
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut r| r.body_mut().read_json())
        .map_err(|e| format!("GitHub injoignable ({e})"))?;
    let Some(found) = pick(release, installed)? else { return Ok(None) };

    let bytes = agent
        .get(&found.url)
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(MAX_SIZE).read_to_vec())
        .map_err(|e| format!("téléchargement interrompu ({e})"))?;
    if hex(&Sha256::digest(&bytes)) != found.sha256 {
        return Err("le fichier téléchargé est abîmé, rien n'a été installé".into());
    }

    let tmp = std::env::temp_dir().join(format!("rustique-{}-{}.exe", found.version, std::process::id()));
    let result = fs::write(&tmp, &bytes).and_then(|_| self_replace::self_replace(&tmp));
    let _ = fs::remove_file(&tmp);
    result.map_err(|e| format!("remplacement impossible ({e})"))?;
    Ok(Some(found.version))
}

fn pick(release: Release, installed: &Version) -> Result<Option<Candidate>, String> {
    let version = Version::parse(release.tag_name.trim_start_matches('v')).map_err(|_| "version illisible")?;
    if version <= *installed {
        return Ok(None);
    }
    let asset = release.assets.into_iter().find(|a| a.name == ASSET).ok_or("fichier absent de la release")?;
    if !asset.browser_download_url.starts_with(DOWNLOADS) {
        return Err("adresse de téléchargement inattendue".into());
    }
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or("empreinte absente de la release")?
        .to_ascii_lowercase();
    Ok(Some(Candidate { version, url: asset.browser_download_url, sha256 }))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str, digest: Option<&str>) -> Release {
        Release {
            tag_name: tag.into(),
            assets: vec![Asset {
                name: ASSET.into(),
                browser_download_url: url.into(),
                digest: digest.map(Into::into),
            }],
        }
    }

    #[test]
    fn only_newer_and_trusted() {
        let now = Version::new(0, 9, 0);
        let url = format!("{DOWNLOADS}v0.10.0/{ASSET}");
        let ok = pick(release("v0.10.0", &url, Some("sha256:AB")), &now).unwrap().unwrap();
        assert_eq!((ok.version, ok.sha256.as_str()), (Version::new(0, 10, 0), "ab"));
        assert_eq!(pick(release("v0.9.0", &url, None), &now), Ok(None));
        assert!(pick(release("v0.10.0", &url, None), &now).is_err());
        assert!(pick(release("v0.10.0", "https://evil.test/x.exe", Some("sha256:ab")), &now).is_err());
    }
}
