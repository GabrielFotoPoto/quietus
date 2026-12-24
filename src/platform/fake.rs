//! Mocks memoire `FakeRegistry`, `FakeServices`, `FakeTasks`, `FakeRp` avec
//! injection de pannes et enregistrement des ecritures pour les tests unitaires.

use crate::model::{Hive, RegData};
use crate::ports::{
    Ports, ProfileMatch, RegistryStore, RestorePointProvider, RpOutcome, ServiceController,
    ServiceStatus, SessionIdentity, StartType, TaskScheduler, TaskStatus,
};
use anyhow::{bail, Result};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

type RegKeyId = (Hive, String, String);

#[derive(Default)]
struct RegInner {
    values: HashMap<RegKeyId, RegData>,
    writes: Vec<String>,
    fail_reads: HashSet<String>,
    fail_writes: HashSet<String>,
}

/// Registre simule en memoire.
#[derive(Default)]
pub struct FakeRegistry {
    inner: Mutex<RegInner>,
}

impl FakeRegistry {
    pub fn set(&self, hive: Hive, subkey: &str, name: &str, data: RegData) {
        let mut g = self.inner.lock().expect("lock reg");
        g.values
            .insert((hive, subkey.to_string(), name.to_string()), data);
    }

    pub fn get(&self, hive: Hive, subkey: &str, name: &str) -> Option<RegData> {
        let g = self.inner.lock().expect("lock reg");
        g.values
            .get(&(hive, subkey.to_string(), name.to_string()))
            .cloned()
    }

    pub fn fail_read_on(&self, name: &str) {
        let mut g = self.inner.lock().expect("lock reg");
        g.fail_reads.insert(name.to_string());
    }

    pub fn fail_write_on(&self, name: &str) {
        let mut g = self.inner.lock().expect("lock reg");
        g.fail_writes.insert(name.to_string());
    }

    pub fn writes(&self) -> Vec<String> {
        let g = self.inner.lock().expect("lock reg");
        g.writes.clone()
    }
}

impl RegistryStore for FakeRegistry {
    fn read(&self, hive: Hive, subkey: &str, name: &str) -> Result<Option<RegData>> {
        let g = self.inner.lock().expect("lock reg");
        if g.fail_reads.contains(name) {
            bail!("erreur lecture registre simulee sur {name}");
        }
        Ok(g.values
            .get(&(hive, subkey.to_string(), name.to_string()))
            .cloned())
    }

    fn write(&self, hive: Hive, subkey: &str, name: &str, data: &RegData) -> Result<()> {
        let mut g = self.inner.lock().expect("lock reg");
        if g.fail_writes.contains(name) {
            bail!("erreur ecriture registre simulee sur {name}");
        }
        g.writes.push(format!("write:{hive:?}\\{subkey}\\{name}"));
        g.values
            .insert((hive, subkey.to_string(), name.to_string()), data.clone());
        Ok(())
    }

    fn delete_value(&self, hive: Hive, subkey: &str, name: &str) -> Result<()> {
        let mut g = self.inner.lock().expect("lock reg");
        g.writes.push(format!("delete:{hive:?}\\{subkey}\\{name}"));
        g.values
            .remove(&(hive, subkey.to_string(), name.to_string()));
        Ok(())
    }
}

#[derive(Default)]
struct SvcInner {
    services: HashMap<String, ServiceStatus>,
    writes: Vec<String>,
    fail_queries: HashSet<String>,
    fail_stops: HashSet<String>,
}

/// SCM simule en memoire.
#[derive(Default)]
pub struct FakeServices {
    inner: Mutex<SvcInner>,
}

impl FakeServices {
    pub fn set_service(&self, name: &str, start: StartType, delayed_auto: bool, running: bool) {
        let mut g = self.inner.lock().expect("lock svc");
        g.services.insert(
            name.to_string(),
            ServiceStatus::Present {
                start,
                delayed_auto,
                running,
            },
        );
    }

    pub fn state(&self, name: &str) -> Option<ServiceStatus> {
        let g = self.inner.lock().expect("lock svc");
        g.services.get(name).copied()
    }

    pub fn fail_query_on(&self, name: &str) {
        let mut g = self.inner.lock().expect("lock svc");
        g.fail_queries.insert(name.to_string());
    }

    #[allow(dead_code)]
    pub fn fail_stop_on(&self, name: &str) {
        let mut g = self.inner.lock().expect("lock svc");
        g.fail_stops.insert(name.to_string());
    }

    pub fn writes(&self) -> Vec<String> {
        let g = self.inner.lock().expect("lock svc");
        g.writes.clone()
    }
}

impl ServiceController for FakeServices {
    fn query(&self, name: &str) -> Result<ServiceStatus> {
        let g = self.inner.lock().expect("lock svc");
        if g.fail_queries.contains(name) {
            bail!("erreur SCM simulee sur {name}");
        }
        Ok(g.services
            .get(name)
            .copied()
            .unwrap_or(ServiceStatus::Absent))
    }

    fn set_start_type(&self, name: &str, start: StartType, delayed_auto: bool) -> Result<()> {
        let mut g = self.inner.lock().expect("lock svc");
        g.writes
            .push(format!("set_start:{name}:{start:?}:delayed={delayed_auto}"));
        if let Some(ServiceStatus::Present {
            start: s,
            delayed_auto: d,
            ..
        }) = g.services.get_mut(name)
        {
            *s = start;
            *d = delayed_auto;
            Ok(())
        } else {
            bail!("service absent : {name}")
        }
    }

    fn stop(&self, name: &str) -> Result<()> {
        let mut g = self.inner.lock().expect("lock svc");
        if g.fail_stops.contains(name) {
            bail!("erreur arret service simulee sur {name}");
        }
        g.writes.push(format!("stop:{name}"));
        if let Some(ServiceStatus::Present { running, .. }) = g.services.get_mut(name) {
            *running = false;
        }
        Ok(())
    }

    fn start(&self, name: &str) -> Result<()> {
        let mut g = self.inner.lock().expect("lock svc");
        g.writes.push(format!("start:{name}"));
        if let Some(ServiceStatus::Present { running, .. }) = g.services.get_mut(name) {
            *running = true;
            Ok(())
        } else {
            bail!("service absent : {name}")
        }
    }
}

#[derive(Default)]
struct TasksInner {
    statuses: HashMap<String, TaskStatus>,
    writes: Vec<String>,
    fail_set: HashSet<String>,
}

/// Planificateur de taches simule en memoire.
#[derive(Default)]
pub struct FakeTasks {
    inner: Mutex<TasksInner>,
}

impl FakeTasks {
    pub fn set_status(&self, path: &str, status: TaskStatus) {
        let mut g = self.inner.lock().expect("lock tasks");
        g.statuses.insert(path.to_string(), status);
    }

    pub fn status(&self, path: &str) -> Option<TaskStatus> {
        let g = self.inner.lock().expect("lock tasks");
        g.statuses.get(path).copied()
    }

    #[allow(dead_code)]
    pub fn fail_set_on(&self, path: &str) {
        let mut g = self.inner.lock().expect("lock tasks");
        g.fail_set.insert(path.to_string());
    }

    pub fn writes(&self) -> Vec<String> {
        let g = self.inner.lock().expect("lock tasks");
        g.writes.clone()
    }
}

impl TaskScheduler for FakeTasks {
    fn statuses(&self, paths: &[&str]) -> Result<HashMap<String, TaskStatus>> {
        let g = self.inner.lock().expect("lock tasks");
        let mut out = HashMap::new();
        for &p in paths {
            let st = g.statuses.get(p).copied().unwrap_or(TaskStatus::Absent);
            out.insert(p.to_string(), st);
        }
        Ok(out)
    }

    fn set_enabled(&self, path: &str, enabled: bool) -> Result<()> {
        let mut g = self.inner.lock().expect("lock tasks");
        if g.fail_set.contains(path) {
            bail!("erreur tache simulee sur {path}");
        }
        g.writes.push(format!("task:{path}:enabled={enabled}"));
        let new_state = if enabled {
            TaskStatus::Enabled
        } else {
            TaskStatus::Disabled
        };
        g.statuses.insert(path.to_string(), new_state);
        Ok(())
    }
}

struct RpInner {
    next_seq: i64,
    outcome: Option<RpOutcome>,
    events: Vec<String>,
}

impl Default for RpInner {
    fn default() -> Self {
        Self {
            next_seq: 1,
            outcome: None,
            events: Vec::new(),
        }
    }
}

/// Fournisseur de points de restauration simule en memoire.
#[derive(Default)]
pub struct FakeRp {
    inner: Mutex<RpInner>,
}

impl FakeRp {
    #[allow(dead_code)]
    pub fn force_outcome(&self, outcome: RpOutcome) {
        let mut g = self.inner.lock().expect("lock rp");
        g.outcome = Some(outcome);
    }

    pub fn events(&self) -> Vec<String> {
        let g = self.inner.lock().expect("lock rp");
        g.events.clone()
    }
}

impl RestorePointProvider for FakeRp {
    fn begin(&self, description: &str) -> Result<RpOutcome> {
        let mut g = self.inner.lock().expect("lock rp");
        g.events.push(format!("begin:{description}"));
        if let Some(forced) = g.outcome {
            return Ok(forced);
        }
        let seq = g.next_seq;
        g.next_seq += 1;
        Ok(RpOutcome::Created { seq })
    }

    fn end(&self, seq: i64, success: bool) -> Result<()> {
        let mut g = self.inner.lock().expect("lock rp");
        g.events.push(format!("end:{seq}:success={success}"));
        Ok(())
    }
}

/// Identite de session simulee (profil identique par defaut).
pub struct FakeIdentity {
    profile: Mutex<ProfileMatch>,
}

impl Default for FakeIdentity {
    fn default() -> Self {
        Self {
            profile: Mutex::new(ProfileMatch::Same),
        }
    }
}

impl FakeIdentity {
    pub fn set(&self, profile: ProfileMatch) {
        *self.profile.lock().expect("lock identity") = profile;
    }
}

impl SessionIdentity for FakeIdentity {
    fn profile_match(&self) -> ProfileMatch {
        *self.profile.lock().expect("lock identity")
    }
}

/// Bundle pratique regroupant les 5 mocks memoire pour les tests.
pub struct FakePorts {
    pub reg: Arc<FakeRegistry>,
    pub svc: Arc<FakeServices>,
    pub tasks: Arc<FakeTasks>,
    pub rp: Arc<FakeRp>,
    pub identity: Arc<FakeIdentity>,
}

impl FakePorts {
    pub fn new() -> Self {
        Self {
            reg: Arc::new(FakeRegistry::default()),
            svc: Arc::new(FakeServices::default()),
            tasks: Arc::new(FakeTasks::default()),
            rp: Arc::new(FakeRp::default()),
            identity: Arc::new(FakeIdentity::default()),
        }
    }

    pub fn ports(&self) -> Ports {
        Ports {
            reg: self.reg.clone(),
            svc: self.svc.clone(),
            tasks: self.tasks.clone(),
            rp: self.rp.clone(),
            identity: self.identity.clone(),
        }
    }

    /// Toutes les ecritures cumulees sur les 4 ports (doit etre vide en cas d'echec de capture).
    pub fn all_writes(&self) -> Vec<String> {
        let mut all = self.reg.writes();
        all.extend(self.svc.writes());
        all.extend(self.tasks.writes());
        all.extend(self.rp.events());
        all
    }
}
