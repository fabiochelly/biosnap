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
  l'écran entier, dans une visée façon reflex : extérieur flou et assombri,
  équerres blanches, et au centre un stigmomètre (moitié haute nette et
  décalée, moitié basse floue) entouré d'une couronne de microprismes.
- Outils d'annotation, OCR, copie dans le presse-papiers ou enregistrement.
- Une seule instance à la fois : un second appui ne superpose pas une capture.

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
- **Fond flou** : réduit ×4, flouté puis ré-agrandi (~80 ms) dans un fil à
  part ; l'image nette assombrie s'affiche d'abord, le flou la remplace
  ensuite sans retarder le démarrage.
- **Rendu** : `tiny-skia` sur le CPU, panneaux opaques et nets, police Inter
  (variable, graisse Medium), cache de glyphes partagé.
- **Presse-papiers** : servi par un processus fils (`biosnap --serve-clipboard`)
  via `wl-clipboard-rs`, qui survit à la fermeture de la capture.
- **Toasts** : petite carte maison de 1,2 s ; les centres de notifications
  imposent souvent une durée minimale bien plus longue.

## Licence

MIT, voir [LICENSE](LICENSE). Plusieurs icônes reprennent des tracés de
[Lucide](https://lucide.dev) (licence ISC, voir
[assets/icons/LICENSE-lucide.txt](assets/icons/LICENSE-lucide.txt)).
