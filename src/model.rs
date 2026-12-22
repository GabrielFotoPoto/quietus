//! Modele de donnees : un reglage (`Tweak`) decrit une action de confidentialite,
//! son explication, son risque, et comment la lire / appliquer / annuler.
//! Inclut les structures de session JSON avec retrocompatibilite v1 -> v2.

use crate::ports::StartType;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Version courante du format de sauvegarde JSON.
pub const SESSION_VERSION: u32 = 2;

fn default_v1() -> u32 {
    1
}

/// Ruche de registre visee.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hive {
    /// HKEY_LOCAL_MACHINE (reglages machine, requiert admin).
    Hklm,
    /// HKEY_CURRENT_USER (reglages de l'utilisateur courant).
    Hkcu,
}

/// Donnee de registre geree (DWORD, SZ et EXPAND_SZ pour preserver les variables d'environnement).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegData {
    Dword(u32),
    Sz(String),
    ExpandSz(String),
}

/// Categorie d'affichage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    TelemetrieCoeur,
    IaEtAssistants,
    RechercheEtWidgets,
    NavigateurEdge,
    RapportsEtRetours,
    PubliciteEtPerso,
    ViePriveeUsage,
    Localisation,
}

impl Category {
    /// Toutes les categories, pour l'affichage et les filtres.
    pub const ALL: [Category; 8] = [
        Category::TelemetrieCoeur,
        Category::IaEtAssistants,
        Category::RechercheEtWidgets,
        Category::NavigateurEdge,
        Category::RapportsEtRetours,
        Category::PubliciteEtPerso,
        Category::ViePriveeUsage,
        Category::Localisation,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::TelemetrieCoeur => "Télémétrie cœur",
            Category::IaEtAssistants => "IA & assistants",
            Category::RechercheEtWidgets => "Recherche & widgets",
            Category::NavigateurEdge => "Navigateur Edge",
            Category::RapportsEtRetours => "Rapports & retours",
            Category::PubliciteEtPerso => "Publicité & personnalisation",
            Category::ViePriveeUsage => "Vie privée d'usage",
            Category::Localisation => "Localisation",
        }
    }
}

/// Niveau de risque indicatif.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Risk {
    Sur,
    Modere,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Sur => "Sûr",
            Risk::Modere => "Modéré",
        }
    }
}

/// Moment auquel un reglage prend effet apres application.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Effect {
    #[default]
    Immediat,
    FermetureSession,
    Redemarrage,
}

impl Effect {
    pub fn label(self) -> &'static str {
        match self {
            Effect::Immediat => "Immédiat",
            Effect::FermetureSession => "Fermeture de session",
            Effect::Redemarrage => "Redémarrage",
        }
    }
}

/// Plage inclusive de numeros de build Windows sur laquelle un reglage s'applique.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildRange {
    pub min: Option<u32>,
    pub max: Option<u32>,
}

impl BuildRange {
    /// Verifie si `build` est inclus dans `[min, max]`.
    pub fn contains(self, build: u32) -> bool {
        if let Some(min) = self.min {
            if build < min {
                return false;
            }
        }
        if let Some(max) = self.max {
            if build > max {
                return false;
            }
        }
        true
    }

    /// Libelle lisible de la portee Windows pour le panneau detail.
    pub fn label(self) -> String {
        match (self.min, self.max) {
            (Some(min), Some(max)) => format!("Windows 11 builds {min} à {max}"),
            (Some(min), None) => format!("Windows 11 build {min} et suivantes"),
            (None, Some(max)) => format!("Windows 11 jusqu'à la build {max}"),
            (None, None) => "Toutes les versions de Windows 11".to_string(),
        }
    }
}

/// Informations d'edition et de build Windows lues en lecture seule dans le registre.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsInfo {
    pub edition_id: Option<String>,
    pub display_version: Option<String>,
    pub build_number: Option<u32>,
}

impl WindowsInfo {
    /// Indique si l'edition Windows prend officiellement en charge `AllowTelemetry = 0` (Securite).
    pub fn allow_telemetry_zero_supported(&self) -> bool {
        let Some(edition) = self.edition_id.as_deref() else {
            return false;
        };
        let ed = edition.trim();
        matches!(
            ed,
            "Enterprise"
                | "EnterpriseN"
                | "EnterpriseS"
                | "EnterpriseSN"
                | "EnterpriseEval"
                | "EnterpriseSEval"
                | "Education"
                | "EducationN"
                | "IoTEnterprise"
                | "IoTEnterpriseS"
                | "IoTEnterpriseK"
                | "IoTEnterpriseSK"
        ) || ed.starts_with("Server")
    }

    /// Libelle synthetique affiche dans le bandeau superieur.
    pub fn summary_label(&self) -> String {
        if self.edition_id.is_none()
            && self.display_version.is_none()
            && self.build_number.is_none()
        {
            return "Édition Windows non détectée".to_string();
        }
        let mut out = match self.build_number {
            Some(b) if b < 22000 => String::from("Windows"),
            _ => String::from("Windows 11"),
        };
        if let Some(ed) = self.edition_id.as_deref() {
            out.push(' ');
            out.push_str(ed);
        }
        if let Some(ver) = self.display_version.as_deref() {
            out.push(' ');
            out.push_str(ver);
        }
        if let Some(b) = self.build_number {
            out.push_str(&format!(" (build {b})"));
        }
        out
    }

    /// Message d'information adapte a l'edition concernant `AllowTelemetry` et le MCO.
    pub fn telemetry_banner_message(&self) -> String {
        if self.allow_telemetry_zero_supported() {
            "Point MCO (Enterprise/Education/Server) : AllowTelemetry = 0 (Sécurité) est pris en charge mais peut couper les rapports Windows Update for Business, Autopatch et Endpoint Analytics (qui exigent au moins 1)."
                .to_string()
        } else {
            "Note Famille/Pro : Windows ramène AllowTelemetry = 0 (Sécurité) au niveau 1 (Requis) sur les éditions Famille et Pro. Désactiver le service DiagTrack complète la mesure."
                .to_string()
        }
    }
}

/// Une operation de registre elementaire : poser `disable` desactive la telemetrie.
#[derive(Clone, Debug)]
pub struct RegOp {
    pub hive: Hive,
    pub subkey: &'static str,
    pub name: &'static str,
    /// Valeur a ecrire pour desactiver la fonction de telemetrie.
    pub disable: RegData,
}

/// Une operation sur un service Windows : appliquer `disable` et arreter le service.
#[derive(Clone, Debug)]
pub struct ServiceOp {
    pub name: &'static str,
    pub disable: StartType,
}

/// Mecanisme par lequel un reglage agit.
#[derive(Clone, Debug)]
pub enum Action {
    /// Modification d'une ou plusieurs valeurs de registre.
    Registry(Vec<RegOp>),
    /// Desactivation de taches planifiees (chemin complet, p. ex.
    /// `\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser`).
    ScheduledTasks(Vec<&'static str>),
    /// Desactivation et arret natif d'un ou plusieurs services Windows via le SCM.
    Services(Vec<ServiceOp>),
}

/// Etat courant d'un reglage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TweakState {
    /// La telemetrie est deja entierement desactivee.
    Disabled,
    /// La telemetrie est active.
    Enabled,
    /// Reglage multi-operations partiellement desactive.
    Partial,
    /// Reglage non applicable a la build Windows detectee.
    NotApplicable,
    /// Reglage propre a l'utilisateur, bloque car le profil est different ou non verifie.
    ProfileBlocked,
    /// Impossible de lire l'etat (ou chargement en cours).
    Unknown,
}

impl TweakState {
    /// Indique si le reglage peut etre coche et applique.
    pub fn is_selectable(self) -> bool {
        !matches!(self, TweakState::NotApplicable | TweakState::ProfileBlocked)
    }
}

/// Definition complete d'un reglage.
#[derive(Clone, Debug)]
pub struct Tweak {
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    pub risk: Risk,
    /// Ce que fait la fonction ciblee.
    pub description: &'static str,
    /// Ce que sa desactivation implique concretement pour l'utilisateur.
    pub impact: &'static str,
    /// Remarque MCO (maintien en condition operationnelle) affichee si pertinente.
    pub mco_note: Option<&'static str>,
    pub effect: Effect,
    /// Plage de builds Windows ciblee (`None` = toutes les builds Windows 11).
    pub applies_to: Option<BuildRange>,
    pub action: Action,
}

impl Tweak {
    /// Indique si le reglage est applicable a la build Windows donnee.
    /// Si `build` est `None`, retourne `true` par defaut.
    pub fn is_applicable(&self, build: Option<u32>) -> bool {
        match (self.applies_to, build) {
            (Some(range), Some(b)) => range.contains(b),
            _ => true,
        }
    }

    /// Indique si le reglage touche au moins une valeur du profil utilisateur (`HKCU`).
    pub fn is_user_scoped(&self) -> bool {
        match &self.action {
            Action::Registry(ops) => ops.iter().any(|op| op.hive == Hive::Hkcu),
            Action::ScheduledTasks(_) | Action::Services(_) => false,
        }
    }
}

/// Statut final d'une session de sauvegarde.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatus {
    /// Session ecrite avant application (etat transitoire ou interrompu brutalement).
    Pending,
    /// Tous les reglages de la session ont ete appliques.
    #[default]
    Completed,
    /// Certains reglages ont ete appliques avant un echec sur un reglage suivant.
    Partial,
    /// Operation annulee par l'utilisateur entre deux reglages.
    Cancelled,
}

impl SessionStatus {
    /// Libelle francais lisible pour l'interface (sans mention de version JSON).
    pub fn label(self) -> &'static str {
        match self {
            SessionStatus::Pending => "en attente",
            SessionStatus::Completed => "terminée",
            SessionStatus::Partial => "partielle",
            SessionStatus::Cancelled => "annulée",
        }
    }
}

/// Etat anterieur d'une operation elementaire, enregistre avant modification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpBackup {
    Registry {
        hive: Hive,
        subkey: String,
        name: String,
        /// La valeur existait-elle avant notre intervention ?
        existed: bool,
        previous: Option<RegData>,
    },
    Task {
        path: String,
        /// La tache etait-elle active avant notre intervention ?
        was_enabled: bool,
    },
    Service {
        name: String,
        /// Le service existait-il avant notre intervention ?
        existed: bool,
        start: StartType,
        delayed_auto: bool,
        was_running: bool,
    },
}

impl OpBackup {
    /// Libelle court pour les messages d'erreur ou de rollback.
    pub fn label(&self) -> String {
        match self {
            OpBackup::Registry {
                hive, subkey, name, ..
            } => format!("{hive:?}\\{subkey}\\{name}"),
            OpBackup::Task { path, .. } => path.clone(),
            OpBackup::Service { name, .. } => format!("Service\\{name}"),
        }
    }
}

/// Sauvegarde de toutes les operations d'un reglage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TweakBackup {
    pub tweak_id: String,
    pub ops: Vec<OpBackup>,
}

impl TweakBackup {
    /// Indique si la sauvegarde contient au moins une valeur du profil utilisateur (`HKCU`).
    pub fn is_user_scoped(&self) -> bool {
        self.ops.iter().any(|op| {
            matches!(
                op,
                OpBackup::Registry {
                    hive: Hive::Hkcu,
                    ..
                }
            )
        })
    }
}

/// Session de sauvegarde JSON (v1 retrocompatible via `default_v1` et `SessionStatus::default`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default = "default_v1")]
    pub version: u32,
    #[serde(default)]
    pub status: SessionStatus,
    pub created: String,
    pub tweaks: Vec<TweakBackup>,
}

/// Entree d'historique de sauvegarde pour l'interface de restauration.
#[derive(Clone, Debug)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub filename: String,
    pub session: Session,
}

/// Resultat du chargement de l'historique : sessions valides + alertes sur fichiers refuses/corrompus.
#[derive(Clone, Debug, Default)]
pub struct SessionList {
    pub entries: Vec<BackupEntry>,
    pub warnings: Vec<String>,
}
