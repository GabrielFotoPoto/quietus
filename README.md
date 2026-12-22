<p align="center">
  <img src="docs/logo/quietus.svg" alt="Logo Quietus" width="140" height="140">
</p>

<h1 align="center">Quietus</h1>

<p align="center">
  Gestionnaire de telemetrie <b>Windows 11</b>, controle par l'utilisateur et <b>reversible</b>
</p>

<p align="center">
  <a href="https://github.com/GabrielFotoPoto/quietus/actions/workflows/ci.yml"><img src="https://github.com/GabrielFotoPoto/quietus/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/GabrielFotoPoto/quietus/releases/latest"><img src="https://img.shields.io/github/v/release/GabrielFotoPoto/quietus?color=1d428a&label=version" alt="Derniere version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-d86018" alt="Licence MIT"></a>
  <img src="https://img.shields.io/badge/plateforme-Windows%2011%20(x64)-1d428a" alt="Plateforme Windows 11">
  <img src="https://img.shields.io/badge/approche-vibe%20coding%20(Claude%20%2B%20Gemini)-50b450" alt="Vibe coding Claude + Gemini">
</p>

<p align="center">
  <a href="#apercu">Apercu</a> &middot;
  <a href="#utilisation">Utilisation</a> &middot;
  <a href="#au-premier-lancement-smartscreen">SmartScreen</a> &middot;
  <a href="#developpement-vibe-coding">Vibe coding</a> &middot;
  <a href="CHANGELOG.md">Journal des modifications</a> &middot;
  <a href="SPEC.md">Specification</a>
</p>

---

*Quietus* : la mise au silence du bruit de fond que votre machine emet sans vous.

L'outil **liste** les mecanismes de remontee d'informations de Windows, **explique**
pour chacun ce qu'il fait et ce que sa desactivation implique, puis laisse
l'utilisateur **choisir** ce qu'il desactive. Chaque modification est
**sauvegardee avant d'etre appliquee** et **reversible**.

## Principes

- **Ne casse pas l'OS** : uniquement des reglages documentes et compris.
- **Reversibilite des reglages** : sauvegarde automatique de l'etat anterieur (JSON local + point de restauration systeme Windows optionnel), fenetre **"Restaurer..."** permettant de choisir quelle session restaurer. Exception signalee avant application : desactiver **Recall** fait supprimer par Windows les captures deja enregistrees, que la restauration ne peut pas recuperer.
- **Transparence** : description + impact + niveau de risque pour chaque reglage.
- **Consentement** : rien n'est applique sans action explicite de l'utilisateur.

## Apercu

![Ecran principal de Quietus](docs/screenshots/accueil.png)
*Écran principal (version 0.6.0) - bandeau Édition / Build Windows, profils rapides, recherche, filtres, catalogue de 22 réglages par catégorie et panneau de détail avec remarque MCO.*

![Fenetre de confirmation avant application](docs/screenshots/confirmation.png)
*Fenêtre de confirmation - récapitulatif des réglages sélectionnés (Profil Prudent), conseil de fermeture de session et option de création d'un point de restauration système Windows. Capture de la version 0.6.0 : depuis, Recall ne fait plus partie du Profil Prudent et affiche un avertissement.*

![Fenetre de restauration d'une sauvegarde](docs/screenshots/restaurer.png)
*Fenêtre de restauration - choix d'une session sauvegardée en heure locale, détail des réglages contenus, restauration ou suppression confirmée.*

## Utilisation

L'outil requiert les **droits administrateur** (demande d'elevation automatique) pour
les reglages au niveau machine.

```
quietus.exe
```

Une fenetre s'ouvre avec :
- Un **bandeau Edition / Build Windows** masquable affichant la version detectee et la note de prise en charge d'`AllowTelemetry` / MCO.
- Trois **profils rapides** (**Profil Prudent**, **Profil Complet**, **Tout decocher**) pour pre-selectionner les reglages applicables non encore desactives.
- Une **barre de recherche et de filtres** (texte libre sur nom, id, cle registre, service ou tache ; filtres par **Categorie**, **Etat** et **Risque**).
- Les **24 reglages** regroupes en 8 categories repliables (les reglages incompatibles avec la build Windows courante sont grises et marques **Non applicable**), avec le panneau de detail a droite incluant l'effet attendu (`Immediat` / `Fermeture de session` / `Redemarrage`), la portee Windows, les remarques MCO et un **Apercu technique** depliable listant chaque cle registre, service ou tache.

Cochez ce que vous voulez desactiver puis cliquez sur **Appliquer la selection** : une fenetre recapitule la liste avant confirmation (avec option de creer un point de restauration systeme Windows). Le bouton **Restaurer...** permet de choisir une sauvegarde anterieure pour remettre ses reglages a leur etat initial ou de supprimer d'anciennes sauvegardes apres confirmation.

Les sauvegardes sont ecrites dans `%LOCALAPPDATA%\Quietus\backups`, dans le profil du compte
qui execute Quietus. Si ce compte change (protection administrateur activee ou
desactivee, elevation avec un autre compte), les sauvegardes creees sous l'autre compte
ne sont pas visibles, reglages machine compris : elles restent dans son profil.

Pour revenir a l'etat d'origine apres plusieurs applications, restaurez les sauvegardes
de la plus recente a la plus ancienne.

## Au premier lancement (SmartScreen)

Le binaire n'est **pas signe numeriquement**. Au premier lancement apres
telechargement, Microsoft Defender **SmartScreen** affiche un avertissement
"Windows a protege votre PC / Editeur inconnu". C'est normal pour un outil
open-source non signe ; le code source est public dans ce depot.

Deux facons de passer l'avertissement :

- **Debloquer le fichier** (recommande) : clic droit sur `quietus.exe` ->
  **Proprietes** -> cocher **"Debloquer"** -> **OK**. Ou en PowerShell :
  ```powershell
  Unblock-File .\quietus.exe
  ```
- **Executer quand meme** : sur l'ecran SmartScreen, cliquer sur
  **"Informations complementaires"** puis **"Executer quand meme"**.

**Smart App Control** : si cette protection de Windows 11 est active, elle peut
bloquer Quietus (programme non signe) sans proposer "Executer quand meme".
Quietus ne la contourne pas et ne demande pas de la desactiver ; la solution
durable est la signature du binaire, qui n'est pas encore en place.

L'invite **administrateur** (UAC) jaune qui suit est, elle, **voulue** : l'outil
a besoin des droits machine pour certains reglages.

## Portee et architecture

Catalogue de **24 reglages** de niveau **Sur** et **Modere** repartis en 8 categories
(**Telemetrie coeur**, **IA & assistants**, **Recherche & widgets**, **Navigateur Edge**,
**Rapports & retours**, **Publicite & personnalisation**, **Vie privee d'usage**,
**Localisation**), dont les valeurs d'origine sont sauvegardees, et appliques par des appels **Win32 / COM natifs**
(aucun appel `powershell.exe` ni shell externe) :
- **Registre (`winreg`)** : AllowTelemetry, Copilot 23H2, Recall (captures, 24H2+),
  Click to Do (24H2+), Widgets, recherche web Bing dans Demarrer, Points forts de la
  recherche, Edge (retours et personnalisation, sans toucher `DiagnosticData`),
  rapports d'erreurs (WER), feedback, identifiant de publicite, experiences
  personnalisees, suggestions du menu Demarrer, historique d'activite, suivi des
  lancements d'apps, personnalisation de la saisie, localisation.
- **Services Windows (`SCM` natif)** : arret immediat et desactivation de
  `DiagTrack` et `dmwappushservice` (sans redemarrage requis), avec sauvegarde et
  restauration du type de demarrage, du mode differe et de l'etat d'execution.
- **Taches planifiees (COM Task Scheduler 2.0)** : taches CEIP, compatibilite et
  feedback SIUF.
- **Detection edition / build Windows** : filtrage par plage de builds (`BuildRange`),
  etat `Non applicable` et refus defensif cote moteur si un reglage ne s'applique pas
  a la build detectee.
- **Profil utilisateur verifie** : si Quietus s'execute sous un autre compte que le
  bureau ouvert (protection administrateur de Windows 11, ou elevation avec un
  autre compte), ou si la verification echoue, les reglages propres a l'utilisateur (`HKCU`) sont bloques
  (**Bloque (profil)**), a l'application comme a la restauration. Les reglages
  machine restent disponibles.
- **Points de restauration (`SRSetRestorePointW`)** : creation optionnelle avant
  application dans le respect de la limite native Windows de 24 h (aucune
  modification de `SystemRestoreCreationFrequency`).
- **Interface asynchrone (`egui` / thread de travail dedie)** : demarrage non
  bloquant, progression en direct, verrouillage des controles pendant les
  operations, profils rapides, recherche/filtres, apercu technique depliable et
  annulation cooperative entre deux reglages.

> **Note d'honnetete** : sur une edition **Famille** ou **Pro**, la cle `AllowTelemetry = 0`
> est ramenee par Windows au niveau `1` (Requis) ; l'arret et la desactivation du service
> `DiagTrack` completent neanmoins fortement la mesure. Sur **Enterprise / Education / Server**,
> la valeur `0` est prise en charge mais peut couper les rapports Windows Update for Business,
> Autopatch et Endpoint Analytics (qui exigent au moins `1`).

> **Versions de Windows** : catalogue concu pour Windows 11 23H2 a 26H2. La **26H2**
> (build 26300) est couverte par les tests unitaires, mais n'a **pas encore ete
> testee en conditions reelles**, pas plus que la protection administrateur.

## Compilation et tests

Binaire Windows produit par compilation croisee depuis Linux :

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo clippy --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings
cargo build --release --locked --target x86_64-pc-windows-gnu
```

## Avertissement

Logiciel fourni "tel quel", sans garantie. Il modifie des reglages systeme de
**votre propre machine**. Utilisez la fonction de restauration en cas de doute.

## Developpement (Vibe coding)

Par transparence, ce projet est integralement realise en **vibe coding** avec
l'assistance des modeles d'intelligence artificielle **Claude** (Anthropic) et
**Gemini** (Google DeepMind) : redaction des specifications, conception de
l'architecture, generation du code Rust, des tests unitaires et de l'integration
continue.

Le cadrage fonctionnel, les exigences de securite (*Security by design*) et de
confidentialite (*Privacy by design*), la revue de chaque lot et la validation en
conditions reelles sur Windows 11 sont assures par l'auteur du depot.

## Licence

MIT.
