# Journal des modifications (Changelog)

Toutes les modifications notables de **Quietus** sont documentees dans ce fichier.

## [Unreleased]

## [0.7.0-rc1] - 2026-12-24

> Pre-version (release candidate) destinee aux tests reels avant la publication finale `0.7.0`.

### Fiabilite sur Windows 11 24H2 a 26H2
- **Profil utilisateur verifie avant tout reglage `HKCU`** : quand Quietus s'execute sous un autre compte que le bureau ouvert (protection administrateur de Windows 11, elevation avec un autre compte) ou que la verification echoue, les reglages propres a l'utilisateur sont marques `bloque (profil)` et refuses a l'application comme a la restauration. Les reglages machine restent disponibles. Les comptes sont compares en memoire : aucun identifiant n'est affiche, enregistre ni transmis.
- **Recall** : avertissement avant application, car la strategie `DisableAIDataAnalysis` fait supprimer par Windows les captures deja enregistrees. Le reglage passe de `Sur` a `Modere` et sort du Profil Prudent ; la mention `100 % reversible` est retiree.
- **Nouveau reglage `Tache MareBackup`** : cette tache contient la meme commande de telemetrie que `Microsoft Compatibility Appraiser`, ainsi qu'un inventaire des logiciels.
- **Nouveau reglage `Notifications de demande d'avis (toute la machine)`** : strategie documentee `DoNotShowFeedbackNotifications`, valable pour tous les comptes du PC. Le catalogue passe a 24 reglages.
- **Textes** : Copilot 23H2 et historique d'activite (vue Timeline retiree par Microsoft) actualises ; README complete sur Smart App Control et la 26H2.
- **Sauvegardes** : celles de la 0.6.0 restent valables, mais l'historique est propre au compte qui execute Quietus. Si ce compte change (protection administrateur activee ou desactivee), les sauvegardes de l'autre compte ne sont pas visibles ; l'interface l'indique.
- **Verifie sur un vrai Windows 11 25H2** (binaire du commit `09641e9`) : application puis restauration de `MareBackup` et de `DoNotShowFeedbackNotifications`, retour a l'etat d'origine controle dans Windows ; rendu a l'ecran relu.
- **Non verifie** : comportement reel sous protection administrateur ou avec un autre compte, et sur Windows 11 26H2.

### Securite
- **`serde_json` 1.0.154 -> 1.0.157** : corrige les avis RUSTSEC-2026-0649, RUSTSEC-2026-0650 et RUSTSEC-2026-0659 (bibliotheque utilisee pour lire et ecrire les sauvegardes). Aucun changement de format ni de comportement.

## [0.6.0] - 2026-11-29

### Interface en français accentué et dates lisibles
- **Accents français sur l'ensemble des textes affichés (`gui.rs`, `catalog.rs`, `model.rs`, `ui_filters.rs`, `engine/`, `platform/`)** :
  - Rétablissement des accents français, ligatures (`œ`) et guillemets typographiques (`« »`) sur tous les libellés, titres, boutons, infobulles, badges d'état/risque/effet, barre d'état, fenêtres de confirmation et de restauration, descriptions/impacts/remarques MCO du catalogue et messages d'erreur utilisateur.
  - Aucun identifiant technique modifié (identifiants de réglages, chemins et valeurs de registre, noms de services et de tâches planifiées, variantes d'énumérations, champs JSON `v1`/`v2`, liste blanche de restauration et convention `backup-*.json` inchangés).
  - Couverture vérifiée dans les tables `cmap` des polices embarquées `epaint_default_fonts` d'`egui 0.29` (`Ubuntu-Light.ttf` et `Hack-Regular.ttf`) : tous les glyphes français requis (`é è ê à ç ù î ô œ « » É È Ê À Ç Ù Î Ô Œ`) sont présents.
- **Recherche insensible aux accents et ligatures (`ui_filters.rs`)** :
  - Normalisation pure (`normalize_search`) appliquée à la requête utilisateur et aux champs recherchés (nom, id, catégorie, risque, effet, description, impact, remarque MCO, clés registre, services, tâches), avec tests unitaires dédiés (`"telemetrie"` <-> `"Télémétrie"`, `"coeur"` -> `"cœur"`, `"sur"` -> `"Sûr"`, `"desactive"` -> `"désactivé"`).
- **Dates lisibles et statuts de session en français (`ui_filters.rs`, `model.rs`, `gui.rs`)** :
  - Ajout de la fonction pure `date_lisible` (format `"13/10/2026 à 21:39"` sans secondes, nanosecondes ni fuseau) prenant en charge les deux formats stockés dans `created` (`"YYYY-MM-DD HH:MM:SS"` local et RFC 3339 avec fuseau converti en heure locale) et renvoyant le texte brut en cas de format invalide sans jamais planter. Format JSON des sauvegardes inchangé pour la rétrocompatibilité.
  - Remplacement de l'affichage technique `[v1 Completed]` par `SessionStatus::label` en français (`"terminée"`, `"partielle"`, `"annulée"`, `"en attente"`), sans mention de version du format JSON.
- **Documentation** :
  - Ajout de 3 captures d'écran de l'interface dans `docs/screenshots/` (écran principal, fenêtre de confirmation, fenêtre de restauration) intégrées à `README.md`, vérifiées sans donnée personnelle ni métadonnée texte/EXIF.
- **Validation** :
  - **Vérifié en CI et en local** : `cargo fmt --all -- --check`, `cargo clippy --all-targets --locked -- -D warnings` (Linux et cible croisée `x86_64-pc-windows-gnu`), suite complète de tests unitaires et de sécurité (`cargo test --locked`), compilation release `x86_64-pc-windows-gnu` sous le seuil CI (4,5 Mio), audits de code (0 tiret `U+2014`/`U+2013`, 0 `powershell` dans `src/`, 0 `unwrap()`/`expect()` hors tests) et présence binaire des glyphes dans les polices par défaut d'`egui`.
  - **Vérifié sur un vrai Windows 11** : validation en conditions réelles avec l'exécutable issu du commit `994a281` (SHA-256 `FDD0F9F5...`) - accents affichés partout dans l'interface, anciennes sauvegardes RFC 3339 affichées en heure locale (`"13/10/2026 à 21:39 - terminée"`), et pré-version `v0.6.0-rc1` validée en conditions réelles.

### Catalogue Win11 23H2-25H2 et ergonomie UI (Lot 3)
- **Modele et detection Windows (`model.rs`, `engine/detect.rs`, `worker.rs`)** :
  - Ajout de 3 nouvelles categories (`IaEtAssistants`, `RechercheEtWidgets`, `NavigateurEdge`), du type `Effect` (`Immediat`, `FermetureSession`, `Redemarrage`), de `BuildRange` / `Tweak::is_applicable`, des etats `TweakState::Partial` et `TweakState::NotApplicable`, et des remarques MCO.
  - Lecture en lecture seule de `WindowsInfo` (`EditionID`, `DisplayVersion`, `CurrentBuildNumber` depuis `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`) transmise a l'interface par le thread de travail (`Event::Refreshed`), avec avertissement adapte `AllowTelemetry` / MCO selon l'edition.
  - Garde de securite dans `engine::apply::apply_selection` : tout reglage non applicable a la build detectee est ignore avant capture et ecriture (0 ecriture systeme).
- **Catalogue etendu a 22 reglages Windows 11 23H2-25H2 (`catalog.rs`)** : ajout de 7 reglages de strategie 100 % reversibles et automatiquement couverts par la liste blanche (`copilot_policy` 23H2, `recall_snapshots` 24H2+, `click_to_do` 24H2+, `widgets`, `start_web_search`, `search_highlights`, `edge_telemetry` sans toucher `DiagnosticData`).
- **Ergonomie UI validee (`gui.rs`, `ui_filters.rs`)** :
  - Module pur `ui_filters.rs` decouple d'`egui` (filtrage, profils, apercu technique) couvert par tests unitaires.
  - Bandeau Edition / Build Windows masquable, 3 boutons de profil (`Profil Prudent`, `Profil Complet`, `Tout decocher`), recherche plein texte (nom, id, cles registre, services, taches) et filtres par categorie, etat et risque avec compteur.
  - Panneau detail enrichi (risque, effet, portee Windows, remarque MCO, **Apercu technique** depliable), reglages `Non applicable` grises et verrouilles, libelle clair "Arreter apres le reglage en cours" et confirmation explicite avant suppression d'une sauvegarde.

### Architecture, Win32 natif et UI asynchrone (Lot 2)
- **Decoupage en briques / traits (`ports`, `catalog`, `engine`, `platform`, `worker`)** : separation nette entre le moteur metier pur (`detect`, `backup`, `apply`, `sessions`) et la couche OS via des traits `Send + Sync` (`RegistryStore`, `ServiceController`, `TaskScheduler`, `RestorePointProvider`), testable a 100 % en memoire avec mocks et injection de pannes.
- **Suppression totale de PowerShell et passage 100 % Win32 natif (`windows = "0.62"`)** :
  - **Services (`scm.rs`)** : `DiagTrack` et `dmwappushservice` basculent vers `Action::Services` (`requires_reboot: false`), arretes et desactives nativement via le SCM (handles RAII `ScHandle`, attente bornee 30 s, sauvegarde du type de demarrage, du mode differe et de l'etat d'execution). Refus par securite des services hors catalogue et des types `Boot`/`System` a la restauration.
  - **Taches planifiees (`task_scheduler.rs`)** : lecture groupee et activation/desactivation via COM Task Scheduler 2.0 (`ITaskService`, `ComGuard` MTA sur le thread de travail uniquement).
  - **Points de restauration (`restore_point.rs`)** : utilisation native de `SRSetRestorePointW` (`BEGIN_SYSTEM_CHANGE` / `END_SYSTEM_CHANGE` / `CANCELLED_OPERATION`) sans modifier `SystemRestoreCreationFrequency`, avec remontee claire des etats `Created`, `SkippedFrequency` (limite 24 h) et `Disabled`.
- **Sessions JSON v2 retrocompatibles v1** : ajout des champs `version` (defaut `1` a la lecture, `2` a l'ecriture), `status` (`Pending`, `Completed`, `Partial`, `Cancelled`) et de `OpBackup::Service`, tout en conservant la restauration des sauvegardes v1 existantes.
- **Interface `egui` asynchrone (`worker.rs`, `gui.rs`)** : demarrage immediat non bloquant, thread de travail unique protege par `catch_unwind`, verrouillage des controles et indicateur de progression pendant les operations, annulation cooperative entre deux reglages, protection contre la fermeture pendant une operation active (`CancelClose`) et avertissement au-dela de 120 s.
- **Integration continue (`.github/workflows/ci.yml`)** : ajout d'un controle de taille du binaire release `x86_64-pc-windows-gnu` (seuil 4,5 Mio).

### Securite et fiabilite (Lot 1)
- **Sauvegarde atomique avant modification et rollback partiel** : `apply_selected` capture desormais l'etat complet de tous les reglages selectionnes et ecrit la session JSON atomiquement (fichier temporaire dans le meme dossier + `sync_all` + renommage) avant toute modification systeme. En cas d'echec en cours de lot ou d'un reglage multi-operations, toutes les operations deja appliquees sont annulees en ordre inverse (LIFO) avec compte rendu detaille dans la barre de statut.
- **Liste blanche catalogue a la restauration (`backup::restore`)** : verification stricte de chaque cle registre (ruche, sous-cle, nom de valeur) et tache planifiee par rapport au catalogue connu de Quietus avant toute ecriture, bloquant la restauration de cles arbitraires issues d'un fichier JSON modifie.
- **Durcissement du chargement des sauvegardes** : filtrage strict `backup-*.json`, refus des liens symboliques (`symlink_metadata`), plafond de lecture a 1 Mio et remontee explicite des fichiers corrompus ou refuses dans l'interface au lieu de les ignorer silencieusement.
- **Durcissement PowerShell (`tasks`)** : remplacement de la liste noire par une liste blanche ASCII stricte dans `validate_task_path` (longueur bornee, refus des guillemets Unicode U+2018-U+201B, wildcards, sequences `..` / `\\` et caracteres de controle) et retrait de `-ExecutionPolicy Bypass`.
- **Fiabilisation du registre (`registry`)** : propagation des erreurs autres que `NotFound` dans `read` et `delete_value` (evite les faux etats `Enabled` et captures `existed: false` sur acces refuse), et preservation du type `REG_EXPAND_SZ` (`RegData::ExpandSz`) sans conversion en `REG_SZ`, avec retrocompatibilite totale des sauvegardes `Sz` existantes.
- **Integration continue (`.github/workflows/ci.yml`)** : epinglage de toutes les GitHub Actions par leur SHA de commit complet, ajout du controle anti demi-cadratin (U+2013), verification du build `--release` sous Windows et ajout d'un job de compilation croisee `x86_64-pc-windows-gnu` sous Ubuntu.

## [0.5.0] - 2026-11-03

### Fonctionnalites (Lot 3)
- Ajout d'une fenetre **"Restaurer une sauvegarde"** permettant de choisir quelle session restaurer parmi l'historique `%LOCALAPPDATA%\Quietus\backups`, de visualiser les reglages contenus dans chaque sauvegarde et de supprimer d'anciens fichiers de sauvegarde.
- Ajout d'une option dans la fenetre de confirmation pour creer automatiquement un **point de restauration systeme Windows** (`Checkpoint-Computer`) avant d'appliquer les modifications.
- Horodatage des fichiers de sauvegarde a la milliseconde (`backup-YYYYMMDD-HHMMSS-mmm.json`) pour eviter toute collision.

### Securite et robustesse (Lot 2)
- Execution de `powershell.exe` via son chemin systeme absolu (`%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`) avec `-NoLogo` pour empecher tout detournement via le `PATH` en mode administrateur.
- Validation stricte (`tasks::validate_task_path`) de tous les chemins de taches planifiees avant interpolation PowerShell (refus par defaut des caracteres d'injection).
- Verification du code de retour et remontee explicite des erreurs lorsque Windows refuse la desactivation ou reactivation d'une tache existante (`Disable/Enable-ScheduledTask`).
- Verification stricte des types de valeurs dans `registry::read` : seuls `REG_DWORD` (exactement 4 octets) et `REG_SZ`/`REG_EXPAND_SZ` sont acceptes ; tout autre type renvoie une erreur explicite au lieu d'etre converti silencieusement en chaine vide.

### Qualite, tests et hygiene (Lot 1)
- Ajout d'une suite de tests unitaires et de securite (`tweaks`, `tasks`, `registry`, `backup` en repertoire temporaire isole).
- Ajout du workflow d'integration continue GitHub Actions (`cargo fmt --check`, `cargo clippy`, `cargo test`, `cargo audit`).
- Harmonisation typographique : remplacement de tous les tirets cadratins par le trait d'union `-` dans l'ensemble du depot.
- Creation de ce fichier `CHANGELOG.md`.

## [0.4.1] - 2026-10-15

### Performance et documentation
- Regroupement de la detection des taches planifiees en un seul appel PowerShell (`tasks::statuses`), supprimant le micro-gel de l'interface au demarrage et au rafraichissement.
- Ajout d'une section dans `README.md` expliquant l'avertissement Microsoft Defender SmartScreen sur le binaire non signe.

## [0.4.0] - 2026-10-13

### Interface utilisateur
- Regroupement des reglages par categorie dans des sections repliables.
- Ajout des boutons "Tout cocher" et "Tout decocher" par categorie.
- Ajout d'une fenetre modale de confirmation recapitulative avant toute application.

## [0.3.1] - 2026-10-13

### Correctif
- Prise en charge du nouveau nom de la tache `Microsoft Compatibility Appraiser Exp` sur Windows 11 24H2 / builds 26xxx.

## [0.3.0] - 2026-10-13

### Fonctionnalites
- Prise en charge de la desactivation et restauration des taches planifiees de telemetrie (CEIP, compatibilite, feedback SIUF) via les cmdlets PowerShell non localisees.

## [0.2.0] - 2026-10-13

### Interface utilisateur
- Passage a une interface graphique native autonome (`egui` / `eframe`) et retrait de la TUI initiale.

## [0.1.0] - 2026-10-13

### Version initiale
- Premiere version de Quietus : catalogue de reglages de telemetrie Windows 11 par le registre (`winreg`), sauvegarde automatique JSON horodatee dans `%LOCALAPPDATA%\Quietus\backups` et restauration complete.
