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
    RapportsEtRetours,
    PubliciteEtPerso,
    ViePriveeUsage,
    Localisation,
}

impl Category {
    /// Toutes les categories, pour l'affichage des filtres.
    pub const ALL: [Category; 5] = [
        Category::TelemetrieCoeur,
        Category::RapportsEtRetours,
        Category::PubliciteEtPerso,
        Category::ViePriveeUsage,
        Category::Localisation,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::TelemetrieCoeur => "Telemetrie coeur",
            Category::RapportsEtRetours => "Rapports & retours",
            Category::PubliciteEtPerso => "Publicite & personnalisation",
            Category::ViePriveeUsage => "Vie privee d'usage",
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
            Risk::Sur => "Sur",
            Risk::Modere => "Modere",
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
    /// La telemetrie est deja desactivee.
    Disabled,
    /// La telemetrie est active.
    Enabled,
    /// Impossible de lire l'etat (ou chargement en cours).
    Unknown,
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
    pub requires_reboot: bool,
    pub action: Action,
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
