//! Implementation stub minimaliste hors Windows pour garder `cargo check/clippy/test`
//! parfaitement propres sous Linux.

use crate::model::{Hive, RegData};
use crate::ports::{
    Ports, ProfileMatch, RegistryStore, RestorePointProvider, RpOutcome, ServiceController,
    ServiceStatus, SessionIdentity, StartType, TaskScheduler, TaskStatus,
};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::sync::Arc;

struct StubRegistry;
struct StubServices;
struct StubTasks;
struct StubRp;
struct StubIdentity;

impl RegistryStore for StubRegistry {
    fn read(&self, _hive: Hive, _subkey: &str, _name: &str) -> Result<Option<RegData>> {
        bail!("registre non disponible hors Windows")
    }

    fn write(&self, _hive: Hive, _subkey: &str, _name: &str, _data: &RegData) -> Result<()> {
        bail!("registre non disponible hors Windows")
    }

    fn delete_value(&self, _hive: Hive, _subkey: &str, _name: &str) -> Result<()> {
        bail!("registre non disponible hors Windows")
    }
}

impl ServiceController for StubServices {
    fn query(&self, _name: &str) -> Result<ServiceStatus> {
        bail!("SCM non disponible hors Windows")
    }

    fn set_start_type(&self, _name: &str, _start: StartType, _delayed_auto: bool) -> Result<()> {
        bail!("SCM non disponible hors Windows")
    }

    fn stop(&self, _name: &str) -> Result<()> {
        bail!("SCM non disponible hors Windows")
    }

    fn start(&self, _name: &str) -> Result<()> {
        bail!("SCM non disponible hors Windows")
    }
}

impl TaskScheduler for StubTasks {
    fn statuses(&self, _paths: &[&str]) -> Result<HashMap<String, TaskStatus>> {
        bail!("Planificateur de tâches non disponible hors Windows")
    }

    fn set_enabled(&self, _path: &str, _enabled: bool) -> Result<()> {
        bail!("Planificateur de tâches non disponible hors Windows")
    }
}

impl RestorePointProvider for StubRp {
    fn begin(&self, _description: &str) -> Result<RpOutcome> {
        bail!("Point de restauration non disponible hors Windows")
    }

    fn end(&self, _seq: i64, _success: bool) -> Result<()> {
        bail!("Point de restauration non disponible hors Windows")
    }
}

impl SessionIdentity for StubIdentity {
    fn profile_match(&self) -> ProfileMatch {
        ProfileMatch::Unknown
    }
}

pub fn stub_ports() -> Ports {
    Ports {
        reg: Arc::new(StubRegistry),
        svc: Arc::new(StubServices),
        tasks: Arc::new(StubTasks),
        rp: Arc::new(StubRp),
        identity: Arc::new(StubIdentity),
    }
}
