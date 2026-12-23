# <img src="docs/icon.png" width="40" alt=""> Rustique

Un navigateur web léger pour Windows, écrit en Rust.

**[Télécharger l'installateur](https://github.com/mathisadv-cpu/rustique/releases/latest/download/rustique-setup.exe)** · [Version portable](https://github.com/mathisadv-cpu/rustique/releases/latest/download/rustique.exe) · [Page du projet](https://mathisadv-cpu.github.io/rustique/)

![La fenêtre de Rustique](docs/window.png)

## Ce qu'il fait

- Onglets, favoris, suggestions tirées de l'historique, reprise des onglets au démarrage
- Une seule barre pour les adresses et la recherche (DuckDuckGo)
- Mises à jour automatiques
- Thème clair ou sombre, selon Windows
- Un seul fichier de 4 Mo, à installer ou à lancer directement

L'affichage des pages est confié à [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), le moteur Chromium déjà présent dans Windows 10 et 11. Rustique n'est donc pas un moteur de rendu : c'est tout ce qu'il y a autour, en Rust, avec [tao](https://github.com/tauri-apps/tao) et [wry](https://github.com/tauri-apps/wry).

## Installation

Lancez `rustique-setup.exe` : il installe Rustique pour votre compte, sans droits administrateur, avec un raccourci dans le menu Démarrer. La désinstallation se fait depuis les Paramètres de Windows et vous laisse choisir de garder ou non vos données.

Sans installation, téléchargez `rustique.exe`, rangez-le dans un dossier à vous et lancez-le.

Les fichiers ne sont pas signés : au premier lancement, Windows peut afficher un avertissement SmartScreen.

## Raccourcis

| Touches | Action |
| --- | --- |
| `Ctrl+T` / `Ctrl+W` | Ouvrir / fermer un onglet |
| `Ctrl+Maj+T` | Rouvrir le dernier onglet fermé |
| `Ctrl+Tab`, `Ctrl+1` à `Ctrl+9` | Changer d'onglet |
| `Ctrl+L` ou `F6` | Aller à la barre d'adresse |
| `Ctrl+D` | Ajouter ou retirer un favori |
| `Ctrl+F` | Chercher dans la page |
| `F11` | Plein écran |

## Mises à jour

Au démarrage puis toutes les six heures, Rustique demande à GitHub s'il existe une version plus récente. Si oui, il la télécharge, compare son empreinte SHA-256 à celle publiée par GitHub, puis remplace son exécutable. Un bouton « Redémarrer » apparaît ; sinon la nouvelle version sert au prochain lancement.

## Vos données

Favoris, historique, cookies et cache restent dans `%LOCALAPPDATA%\Rustique`. Rustique n'envoie aucune statistique. WebView2 est un composant de Microsoft : sa protection SmartScreen, laissée active, peut vérifier des adresses auprès de Microsoft.

## Compiler

Il faut [Rust](https://rustup.rs) et les outils de compilation C++ de Visual Studio.

```sh
cargo test
cargo run --release
```

L'installateur se crée avec [Inno Setup 6](https://jrsoftware.org/isinfo.php), après la compilation :

```sh
iscc /DVersion=0.1.1 installer\rustique.iss
```

Pour publier une version, changez `version` dans `Cargo.toml`, puis poussez un tag du même numéro (`v0.2.0`) : GitHub Actions compile et crée la release.

## Licence

[MIT](LICENSE)
