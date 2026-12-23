//! Inscription auprès de Windows comme navigateur possible.

use windows_registry::CURRENT_USER;

const APP: &str = r"Software\Clients\StartMenuInternet\Rustique";
const CLASS: &str = r"Software\Classes\RustiqueURL";

/// Déclare Rustique, puis ouvre la page de Windows : seul l'utilisateur peut choisir.
pub fn offer_as_default() -> Result<(), String> {
    register().map_err(|e| e.to_string())?;
    open("ms-settings:defaultapps?registeredAppUser=Rustique")
}

fn register() -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?.display().to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let set = |path: &str, name: &str, value: &str| CURRENT_USER.create(path).and_then(|k| k.set_string(name, value));
    set(CLASS, "", "Page web")?;
    set(CLASS, "URL Protocol", "")?;
    set(&format!(r"{CLASS}\DefaultIcon"), "", &format!("{exe},0"))?;
    set(&format!(r"{CLASS}\shell\open\command"), "", &command)?;
    set(APP, "", "Rustique")?;
    set(&format!(r"{APP}\DefaultIcon"), "", &format!("{exe},0"))?;
    set(&format!(r"{APP}\shell\open\command"), "", &format!("\"{exe}\""))?;
    let capabilities = format!(r"{APP}\Capabilities");
    set(&capabilities, "ApplicationName", "Rustique")?;
    set(&capabilities, "ApplicationDescription", "Navigateur web léger écrit en Rust")?;
    set(&capabilities, "ApplicationIcon", &format!("{exe},0"))?;
    set(&format!(r"{capabilities}\StartMenu"), "StartMenuInternet", "Rustique")?;
    for scheme in ["http", "https"] {
        set(&format!(r"{capabilities}\URLAssociations"), scheme, "RustiqueURL")?;
    }
    for ext in [".htm", ".html"] {
        set(&format!(r"{capabilities}\FileAssociations"), ext, "RustiqueURL")?;
    }
    set(r"Software\RegisteredApplications", "Rustique", &capabilities)?;
    Ok(())
}

fn open(uri: &str) -> Result<(), String> {
    std::process::Command::new("explorer.exe").arg(uri).spawn().map(drop).map_err(|e| e.to_string())
}
