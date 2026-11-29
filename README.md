<p align="center">
  <img src="assets/biosnap.svg" width="96" alt="biosnap">
</p>

<h1 align="center">biosnap</h1>

<p align="center">
  Capture d'écran instantanée et annotation sur place, pour Hyprland.<br>
  Rust, sans dépendance externe à l'exécution (hors OCR).
</p>

---

## Principe

Une touche, et l'écran se fige aussitôt : la photo est prise par le protocole
`wlr-screencopy` **avant** que la couche plein écran ne s'affiche, puis elle est
montrée telle quelle, sans copie ni conversion (affichage « zéro copie »,
assombri par le GPU). On trace une zone ou on clique une fenêtre, et l'édition
se fait **dans la même couche**, sans fenêtre à ouvrir.

- Image figée visible **~0,1 ms après la capture** : environ 35 à 50 ms après
  l'appui sur la touche, l'essentiel étant le temps de copie d'Hyprland.
- Sélection d'une zone, d'une fenêtre (lue sur le socket d'Hyprland) ou de
  l'écran entier.
- Outils d'annotation, OCR, copie dans le presse-papiers ou enregistrement.
- Une seule instance à la fois : un second appui ne superpose pas une capture.

### La visée

L'écran se présente comme le verre de visée d'un reflex argentique :

- **Hors de la zone**, l'image est floue et assombrie ; **dans la zone**, elle
  reste nette. Ce contraste suffit à marquer le bord : pas de filet autour du
  cadre, seulement quatre **équerres** blanches aux coins.
- **Au centre de la zone**, pendant qu'on la trace, un **stigmomètre** : un
  petit disque coupé en deux, moitié haute nette et légèrement décalée,
  moitié basse floue, comme avant la mise au point.
- Autour, une **couronne de microprismes** : une fine trame de petites
  pyramides sur l'image floue.

Le stigmomètre disparaît pendant l'annotation, pour ne rien cacher ; le fond
flou et les équerres restent.

## Outils

| Touche | Outil | Molette |
|---|---|---|
| `R` | Rectangle | épaisseur |
| `E` | Ellipse | épaisseur |
| `A` | Flèche (trait constant, pointe ouverte) | épaisseur |
| `L` | Ligne | épaisseur |
| `F` | Crayon | épaisseur |
| `H` | Surligneur, **aimanté sur les lignes de texte** (`H` de nouveau : trait libre) | largeur |
| `T` | Texte | taille |
| `N` | Pastilles numérotées 1, 2, 3… (fantôme sous le pointeur avant le clic) | taille |
| `B` | Flou | force |
| `P` | Pixellisation | taille des blocs |
| `Z` | Loupe : la zone entourée remplit une bulle agrandie, le reste est assombri | zoom |
| `X` | Couper une bande (glissé vertical : rangées, horizontal : colonnes) | — |
| `I` | Pipette : loupe sur les pixels, un clic copie la couleur en `#RRGGBB` | grossissement |

- **Molette** : règle l'outil actif, y compris la dernière annotation tant
  qu'on n'a rien fait d'autre (on trace une ellipse, puis on l'épaissit).
- **Maj** : carré, cercle, angle aimanté tous les 45°.
- **Couleurs** : `1` à `9` (par position physique, fonctionne en AZERTY), ou un
  clic sur la palette. `0` ou la roue chromatique : **arc-en-ciel**, teintes
  saturées réparties le long du tracé.
- **Cadre** : une annotation qui déborde fait grandir l'image (bandes grises,
  15 px de marge). Les quatre équerres du cadre sont des poignées pour agrandir
  ou réduire la zone.
- Flou, pixellisation, loupe et OCR agissent sur la capture d'origine.

## Raccourcis

| Pendant la sélection | |
|---|---|
| Glisser | zone |
| Clic | fenêtre sous le pointeur (écran entier hors fenêtre) |
| `Espace` | écran entier |
| `Entrée` / `S` / `O` | copier / enregistrer / OCR de l'écran entier |
| `G` | recherche Google Lens de l'écran entier |
| `I` | pipette directement sur tout l'écran |
| `Échap`, clic droit | quitter |

| Pendant l'édition | |
|---|---|
| `Entrée`, `Ctrl+C` | copier l'image dans le presse-papiers |
| `S`, `Ctrl+S` | enregistrer dans le dossier Images et copier son chemin |
| `O` | OCR de la zone, texte copié dans le presse-papiers |
| `G` | recherche Google Lens de la zone (image sans annotations) |
| `Ctrl+Z`, `Retour arrière` | annuler |
| `Ctrl+Maj+Z`, `Ctrl+Y` | rétablir |
| `↑` `→` / `↓` `←` | taille de l'outil |
| Clic droit | abandonner le tracé en cours |
| `Échap` | quitter |

Texte : `Entrée` valide, `Maj+Entrée` passe à la ligne, `Échap` termine.

La barre d'outils est aussi cliquable. Le dernier outil et les couleurs sont
retenus d'une capture à l'autre (`~/.local/state/biosnap/state`).

## Installation

Pour Google Lens : un script `lens-search` dans le `PATH`, appelé comme
`lens-search --file image.png`, qui ouvre la recherche dans le navigateur.
L'envoi doit partir du navigateur lui-même : Lens rattache l'image à la session
qui l'a postée, et un envoi par `curl` reste bloqué sans résultat.

Prérequis : Hyprland (ou un compositeur qui offre `wlr-screencopy`,
`wlr-layer-shell`, `viewporter` et `single-pixel-buffer`), Rust stable récent.
Pour l'OCR : `tesseract` et ses langues (`tesseract-data-fra`,
`tesseract-data-eng`).

```sh
cargo build --release
ln -s "$PWD/target/release/biosnap" ~/.local/bin/biosnap
```

Le lien symbolique suffit : un `cargo build --release` met l'outil à jour.

### Hyprland

Raccourci, par exemple sur la touche Impr. écran (`hyprland.conf`) :

```ini
bind = , Print, exec, biosnap
```

Ajouter aussi une règle de couche qui coupe l'animation pour l'espace de noms
`biosnap` ; sa syntaxe dépend de la version d'Hyprland.

Avec la configuration Lua d'Omarchy (vérifiée sur Hyprland 0.56) (`~/.config/hypr/bindings.lua` et
`hyprland.lua`) :

```lua
hl.unbind("PRINT")
o.bind("PRINT", "Capture d'écran (biosnap)", "biosnap")

hl.layer_rule({
  match = { namespace = "^biosnap$" },
  no_anim = true,
  animation = "none",
})
```

Sans la règle `no_anim`, l'animation des couches ferait apparaître l'image
figée en fondu.

### Lanceur d'applications

Fichier `~/.local/share/applications/biosnap.desktop` :

```ini
[Desktop Entry]
Type=Application
Name=Capture d'écran
GenericName=biosnap
Exec=biosnap --after-launcher
Icon=/chemin/vers/biosnap.png
Terminal=false
Categories=Utility;Graphics;
```

`--after-launcher` attend que le lanceur ou le menu ait disparu avant la photo.
Préférer un chemin absolu pour `Icon` : le shell d'Omarchy (Quickshell) ne
trouve pas toujours une icône par son nom dans `~/.local/share/icons`.

## Configuration

| Variable | Rôle |
|---|---|
| `BIOSNAP_DIR` | dossier d'enregistrement (par défaut : `XDG_PICTURES_DIR`) |
| `BIOSNAP_OCR_LANGS` | langues Tesseract (sinon `OMARCHY_OCR_LANGS`, sinon `fra+eng` si installé, sinon `eng`) |

### Diagnostic

| Variable ou option | Rôle |
|---|---|
| `BIOSNAP_DEBUG=1` | chronologie du démarrage sur la sortie d'erreur |
| `BIOSNAP_DEMO=1` | une annotation de chaque outil, sans prendre le clavier |
| `BIOSNAP_DEMO_PREVIEW`, `_GROW`, `_CUT`, `_RAINBOW`, `_PIPETTE` | variantes de la démo |
| `BIOSNAP_DEMO_SELECT=1` | démo figée sur la visée (glissé en cours) |
| `BIOSNAP_DEMO_FINISH=copy\|save\|ocr\|lens\|color` | termine la démo par cette action |
| `BIOSNAP_NOKB=1` | ne prend pas le clavier (essais) |
| `BIOSNAP_NO_ZEROCOPY=1` | désactive l'affichage zéro copie |
| `biosnap --debug-detect image.png x y` | profil du surligneur aimanté autour d'un point |

## Notes de conception

- **Capture** : `wlr-screencopy` en mémoire partagée. Hyprland y refait un rendu
  puis relit les pixels du GPU (~30 ms). La capture **dmabuf** a été essayée :
  copie plus rapide (~11 ms), mais ouvrir GBM coûte ~35 ms et relire la mémoire
  GPU 17 à 30 ms ; elle est plus lente au total et a été écartée.
- **Démarrage** : la copie est demandée avant tout autre travail ; la mémoire
  des images, les glyphes et les icônes sont préparés pendant l'attente.
- **Fond flou** : lancé juste après la première image. La photo est réduite
  ×8 sur place (~1,5 ms), puis un fil à part la floute, la ré-agrandit et
  l'assombrit en une seule passe (~30 ms). L'image nette assombrie s'affiche
  d'abord ; le flou la remplace ~0,1 s après l'appui, comme une mise au
  point, sans retarder le démarrage. La visée réutilise cette photo floue :
  ~2 ms par image pendant le glissé.
- **Rendu** : `tiny-skia` sur le CPU, panneaux opaques et nets, police Inter
  (variable, graisse Medium), cache de glyphes partagé.
- **Presse-papiers** : servi par un processus fils (`biosnap --serve-clipboard`)
  via `wl-clipboard-rs`, qui survit à la fermeture de la capture.
- **Toasts** : petite carte maison de 1,2 s ; les centres de notifications
  imposent souvent une durée minimale bien plus longue.

## Windows

Même outil, mêmes touches et même dessin : seul le frontal change (dossier
`src/win/`). Le code Wayland n'est pas compilé sous Windows, et le code
Windows n'existe pas pour Linux.

> **État** : compilé depuis Linux, pas encore essayé sur un vrai Windows.
> Seuls le rendu des images (barre, pastille, annotations), l'export PNG et
> l'enregistrement ont tourné, sous Wine sans affichage. Fenêtre, clavier,
> souris, capture DXGI, presse-papiers, OCR, toast et démon restent à vérifier.

### Compilation

Sous Windows (Rust stable, outils MSVC) :

```sh
cargo build --release
```

Depuis Linux, avec [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin)
(qui télécharge la CRT et le SDK de Microsoft au premier lancement) :

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
cargo xwin build --release --target x86_64-pc-windows-msvc
# → target/x86_64-pc-windows-msvc/release/biosnap.exe
```

La CRT est liée statiquement (`.cargo/config.toml`) : l'exécutable n'a besoin
d'aucun redistribuable Visual C++. Windows 10 1703 ou plus récent.

### Impr. écran : le mode résident

```sh
biosnap.exe --daemon
```

Le processus reste chargé (icône dans la zone de notification : clic =
capture, clic droit = menu) et prend la touche **Impr. écran** par
`RegisterHotKey` ; la capture s'ouvre dans le processus, sans lancement de
programme ni chargement de police. Pour le démarrer avec la session, placer un
raccourci vers `biosnap.exe --daemon` dans `shell:startup`.

Il faut d'abord **désactiver** « Utiliser la touche Impr. écran pour ouvrir la
capture d'écran » (Paramètres > Accessibilité > Clavier) : sinon Windows garde
la touche pour l'Outil Capture. Si la touche est déjà prise, biosnap le
signale au démarrage.

`biosnap.exe` sans option fait une seule capture, comme sous Linux (pour un
raccourci clavier d'un autre outil). `--after-launcher` attend 250 ms, le
temps que le menu Démarrer se referme.

### Différences avec Linux

| | Linux (Hyprland) | Windows |
|---|---|---|
| Capture | `wlr-screencopy`, affichage zéro copie | DXGI Desktop Duplication du moniteur sous le pointeur ; GDI en secours (écran tourné, session distante) |
| Couche | `wlr-layer-shell` | fenêtre popup `WS_EX_TOPMOST`, sans animation DWM, peinte par GDI depuis une section DIB |
| Fond flou | fil à part, réveil par `wl_display.sync` | fil à part, réveil par `PostMessage` |
| Fenêtres au clic | socket d'Hyprland | `EnumWindows` + bornes DWM (`DWMWA_EXTENDED_FRAME_BOUNDS`), fenêtres masquées, réduites ou transparentes aux clics ignorées |
| Presse-papiers | processus fils `--serve-clipboard` | natif : `PNG` + `CF_DIB` pour l'image, `CF_UNICODETEXT` pour le texte |
| OCR | Tesseract | `Windows.Media.Ocr`, intégré ; une seule langue à la fois |
| Google Lens | script `lens-search` | `lens-search.exe`/`.cmd` dans le `PATH` s'il existe ; sinon image copiée et lens.google.com ouvert : **Ctrl+V** dans la page |
| Police | Inter | Inter si installée, sinon Segoe UI Variable (Windows 11), sinon Segoe UI |
| État | `~/.local/state/biosnap/state` | `%LOCALAPPDATA%\biosnap\state` |
| Images | `XDG_PICTURES_DIR` | dossier Images (`FOLDERID_Pictures`), ou `BIOSNAP_DIR` |
| Instance unique | verrou de fichier | mutex nommé `Local\biosnap-capture` (et `Local\biosnap-daemon`) |

Notes :

- **OCR** : les langues sont celles dont le module « Reconnaissance optique de
  caractères » est installé (Paramètres > Heure et langue > Langue).
  `BIOSNAP_OCR_LANGS` choisit la première disponible (`fr-FR+en-US`, ou les
  codes Tesseract `fra+eng`) ; sinon les langues du profil. Sur un écran à
  100 %, l'image est agrandie ×2 avant la lecture.
- **Lens** : Google n'accepte l'image que si elle part du navigateur ; sans
  script maison, le plus simple est donc le collage dans la page.
- **Clavier** : couleurs `1`–`9`/`0` par code de balayage (AZERTY compris),
  outils par touche virtuelle (suivent la disposition), texte par `WM_CHAR`
  (touches mortes et AltGr comprises).
- **Diagnostic** : `BIOSNAP_DEBUG=1` (la sortie va à la console qui a lancé
  le programme), `BIOSNAP_DEMO`, `BIOSNAP_DEMO_FINISH`, et deux variables
  propres à Windows : `BIOSNAP_FAKE_SHOT=image.png` (une image tient lieu de
  capture) et `BIOSNAP_DEMO_FRAME=sortie.png` (peint une image de la couche
  sans ouvrir de fenêtre).

## Licence

MIT, voir [LICENSE](LICENSE). Plusieurs icônes reprennent des tracés de
[Lucide](https://lucide.dev) (licence ISC, voir
[assets/icons/LICENSE-lucide.txt](assets/icons/LICENSE-lucide.txt)).
