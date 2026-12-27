# <img src="docs/icon.png" width="40" alt=""> Rustique

Un navigateur web léger pour Windows, écrit en Rust.

**[Télécharger l'installateur](https://github.com/mathisadv-cpu/rustique/releases/latest/download/rustique-setup.exe)** · [Version portable](https://github.com/mathisadv-cpu/rustique/releases/latest/download/rustique.exe) · [Page du projet](https://mathisadv-cpu.github.io/rustique/)

![La fenêtre de Rustique](docs/window.png)

## Ce qu'il fait

- Extensions des boutiques Chrome et Edge
- Une page de paramètres complète : démarrage, recherche, apparence, confidentialité, autorisations des sites, téléchargements, proxy…
- Onglets, favoris, suggestions tirées de l'historique, reprise des onglets au démarrage
- Une seule barre pour les adresses et la recherche, avec le moteur de votre choix
- Onglets cachés mis en veille pour libérer la mémoire
- Mises à jour automatiques
- Thème clair ou sombre, selon Windows
- Un seul fichier de 5 Mo, à installer ou à lancer directement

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
| `F12` | Outils de développement |

## Extensions

Ouvrez la page d'une extension dans la [boutique Chrome](https://chromewebstore.google.com/) ou la [boutique Edge](https://microsoftedge.microsoft.com/addons/) : un bouton « Ajouter à Rustique » apparaît dans la barre d'outils. Rustique vérifie l'empreinte et la clé du fichier, affiche les autorisations demandées et attend votre accord. Les extensions se mettent ensuite à jour seules, sauf si elles demandent de nouvelles autorisations.

uBlock Origin Lite et Dark Reader ont été essayées. WebView2 a des limites : les extensions qui gèrent les onglets, ou dont le bouton n'ouvre pas de fenêtre, peuvent ne pas marcher.

La barre d'outils et les paramètres vivent dans un profil séparé, hors de portée des extensions.

## Mémoire

Un onglet caché depuis une minute est mis en veille : sa page est libérée, puis rechargée quand vous y revenez, à la même hauteur et avec ses pages précédentes. Restent éveillés les onglets qui jouent du son, qui téléchargent, qui contiennent un texte en cours de saisie, dont vous avez autorisé les notifications, ou que vous avez choisis. Le délai se règle dans Paramètres, Mémoire.

Avec six onglets ouverts (Wikipédia deux fois, GitHub, MDN, rust-lang.org, OpenStreetMap), après 75 secondes :

| | 0.2.0 | 0.3.0 |
| --- | --- | --- |
| Mémoire vive occupée | 534 Mo | 289 Mo |
| Fenêtre réduite | 534 Mo | 226 Mo |
| Accueil seul | 115 Mo | 104 Mo |

Ces chiffres additionnent la mémoire vive privée de Rustique et de tous ses processus WebView2. Ils varient selon les sites et le PC. La page affichée, elle, pèse à peu près autant qu'avant.

## Mises à jour

Au démarrage puis toutes les six heures, Rustique demande à GitHub s'il existe une version plus récente. Si oui, il la télécharge, compare son empreinte SHA-256 à celle publiée par GitHub, puis remplace son exécutable. Un bouton « Redémarrer » apparaît ; sinon la nouvelle version sert au prochain lancement.

## Vos données

Favoris, historique, cookies et cache restent dans `%LOCALAPPDATA%\Rustique`. Rustique n'envoie aucune statistique. WebView2 est un composant de Microsoft : sa protection SmartScreen, active par défaut, peut vérifier des adresses auprès de Microsoft. Elle se coupe dans les paramètres.

## Compiler

Il faut [Rust](https://rustup.rs) et les outils de compilation C++ de Visual Studio.

```sh
cargo test
cargo run --release
```

L'installateur se crée avec [Inno Setup 6](https://jrsoftware.org/isinfo.php), après la compilation :

```sh
iscc /DVersion=0.3.0 installer\rustique.iss
```

Pour publier une version, changez `version` dans `Cargo.toml`, puis poussez un tag du même numéro (`v0.3.0`) : GitHub Actions compile et crée la release.

## Licence

[MIT](LICENSE)
