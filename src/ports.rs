//! Contrats d'interface (ports) entre le moteur metier et la plateforme systeme.
//! Tous les traits sont `Send + Sync` pour etre utilises depuis le thread de travail
//! et simules en memoire dans les tests unitaires.

use crate::model::{Hive, RegData};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Etat d'une tache planifiee du point de vue de la telemetrie.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    /// Tache desactivee (bon pour la confidentialite).
    Disabled,
    /// Tache active (Ready / Running / Queued).
    Enabled,
    /// Tache absente de ce Windows (certaines n'existent pas selon l'edition).
    Absent,
    /// Etat illisible.
    Unknown,
}

/// Type de demarrage d'un service Windows (SCM).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartType {
    Boot,
    System,
    Auto,
    Demand,
    Disabled,
}

/// Etat courant d'un service Windows interroge via le SCM.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceStatus {
    /// Le service n'existe pas sur cette installation de Windows.
    Absent,
    /// Le service existe avec sa configuration de demarrage et son etat d'execution.
    Present {
        start: StartType,
        delayed_auto: bool,
        running: bool,
    },
}

/// Resultat de l'ouverture d'un point de restauration systeme Windows.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpOutcome {
    /// Un nouveau point de restauration a ete ouvert (a clore via `end`).
    Created { seq: i64 },
    /// Limite Windows de 24 h atteinte (point ignore sans modifier la politique OS).
    SkippedFrequency,
    /// Protection du systeme desactivee sur la machine.
    Disabled,
}

/// Correspondance entre le compte qui execute Quietus et celui du bureau Windows ouvert.
/// Ils different sous la protection administrateur ou apres une elevation avec un autre compte :
/// `HKEY_CURRENT_USER` designe alors le profil d'elevation, pas celui de l'utilisateur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileMatch {
    Same,
    Different,
    Unknown,
}

impl ProfileMatch {
    /// Compare les SID binaires du processus et du bureau (`None` = illisible).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn from_sids(process: Option<&[u8]>, desktop: Option<&[u8]>) -> Self {
        match (process, desktop) {
            (Some(p), Some(d)) if p == d => ProfileMatch::Same,
            (Some(_), Some(_)) => ProfileMatch::Different,
            _ => ProfileMatch::Unknown,
        }
    }

    /// Refus par defaut : seul un profil identique et verifie autorise les reglages utilisateur.
    pub fn allows_user_settings(self) -> bool {
        self == ProfileMatch::Same
    }
}

/// Identification du compte proprietaire de la session Windows ouverte.
pub trait SessionIdentity: Send + Sync {
    fn profile_match(&self) -> ProfileMatch;
}

/// Acces au registre Windows.
pub trait RegistryStore: Send + Sync {
    fn read(&self, hive: Hive, subkey: &str, name: &str) -> Result<Option<RegData>>;
    fn write(&self, hive: Hive, subkey: &str, name: &str, data: &RegData) -> Result<()>;
    fn delete_value(&self, hive: Hive, subkey: &str, name: &str) -> Result<()>;
}

/// Controle natif des services Windows (Service Control Manager).
pub trait ServiceController: Send + Sync {
    fn query(&self, name: &str) -> Result<ServiceStatus>;
    fn set_start_type(&self, name: &str, start: StartType, delayed_auto: bool) -> Result<()>;
    fn stop(&self, name: &str) -> Result<()>;
    fn start(&self, name: &str) -> Result<()>;
}

/// Acces au Planificateur de taches Windows (Task Scheduler 2.0).
pub trait TaskScheduler: Send + Sync {
    fn statuses(&self, paths: &[&str]) -> Result<HashMap<String, TaskStatus>>;
    fn set_enabled(&self, path: &str, enabled: bool) -> Result<()>;
}

/// Creation et cloture de points de restauration systeme Windows.
pub trait RestorePointProvider: Send + Sync {
    fn begin(&self, description: &str) -> Result<RpOutcome>;
    fn end(&self, seq: i64, success: bool) -> Result<()>;
}

/// Ensemble des ports systeme injectes dans le moteur metier.
#[derive(Clone)]
pub struct Ports {
    pub reg: Arc<dyn RegistryStore>,
    pub svc: Arc<dyn ServiceController>,
    pub tasks: Arc<dyn TaskScheduler>,
    pub rp: Arc<dyn RestorePointProvider>,
    pub identity: Arc<dyn SessionIdentity>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_profile_match_only_allows_user_settings_for_identical_known_sids() {
        let user: &[u8] = &[1, 5, 0, 1];
        let admin: &[u8] = &[1, 5, 0, 2];
        let cases = [
            (Some(user), Some(user), ProfileMatch::Same, true),
            (Some(admin), Some(user), ProfileMatch::Different, false),
            (None, Some(user), ProfileMatch::Unknown, false),
            (Some(user), None, ProfileMatch::Unknown, false),
            (None, None, ProfileMatch::Unknown, false),
        ];
        for (process, desktop, expected, allowed) in cases {
            let got = ProfileMatch::from_sids(process, desktop);
            assert_eq!(got, expected);
            assert_eq!(got.allows_user_settings(), allowed);
        }
    }
}
