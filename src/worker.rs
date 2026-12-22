//! Thread de travail unique asynchrone : isole toutes les operations systeme
//! (registre, SCM, COM Task Scheduler, SRSetRestorePointW, E/S JSON) du thread
//! graphique `egui`, avec annulation cooperative et protection `catch_unwind`.

use crate::engine::apply::{self, ApplyReport, ApplyRequest};
use crate::engine::backup::{self, RestoreReport};
use crate::engine::{detect, sessions};
use crate::model::{BackupEntry, SessionList, Tweak, TweakState, WindowsInfo};
use crate::platform;
use crate::ports::{Ports, ProfileMatch};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// Notification de rafraichissement UI (abstrait `egui::Context` pour les tests sans UI).
pub trait Repaint: Send + Sync {
    fn request_repaint(&self);
}

impl Repaint for eframe::egui::Context {
    fn request_repaint(&self) {
        eframe::egui::Context::request_repaint(self);
    }
}

/// Travail envoye de l'interface vers le thread worker.
#[derive(Debug)]
pub enum Job {
    Refresh,
    Apply {
        tweak_ids: Vec<String>,
        create_restore_point: bool,
    },
    LoadSessions,
    Restore {
        entry: BackupEntry,
    },
    DeleteBackup {
        path: PathBuf,
    },
}

/// Evenement renvoye du thread worker vers l'interface.
#[derive(Debug)]
pub enum Event {
    Refreshed {
        states: Vec<TweakState>,
        elevated: bool,
        windows_info: WindowsInfo,
        profile: ProfileMatch,
    },
    Progress {
        current: usize,
        total: usize,
        label: String,
    },
    Applied {
        result: Result<ApplyReport, String>,
        states: Vec<TweakState>,
    },
    SessionsLoaded(Result<SessionList, String>),
    Restored {
        report: RestoreReport,
        states: Vec<TweakState>,
    },
    BackupDeleted {
        path: PathBuf,
        result: Result<(), String>,
    },
    WorkerPanicked(String),
}

/// Poignee cote UI pour piloter le thread de travail.
pub struct WorkerHandle {
    pub tx: Sender<Job>,
    pub rx: Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
    _join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Demarre le thread de travail unique. `backup_dir` permet d'injecter un dossier
    /// de test ; passe `None` en production pour utiliser `%LOCALAPPDATA%\Quietus\backups`.
    pub fn spawn(
        ports: Ports,
        catalog: Vec<Tweak>,
        backup_dir: Option<PathBuf>,
        repaint: Arc<dyn Repaint>,
    ) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (ev_tx, ev_rx) = mpsc::channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = cancel.clone();

        let handle = thread::spawn(move || {
            worker_loop(
                ports,
                catalog,
                backup_dir,
                job_rx,
                ev_tx,
                cancel_worker,
                repaint,
            );
        });

        Self {
            tx: job_tx,
            rx: ev_rx,
            cancel,
            _join: Some(handle),
        }
    }

    pub fn send(&self, job: Job) -> bool {
        self.tx.send(job).is_ok()
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::Release);
    }
}

fn emit(ev_tx: &Sender<Event>, repaint: &Arc<dyn Repaint>, event: Event) {
    let _ = ev_tx.send(event);
    repaint.request_repaint();
}

fn panic_payload_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "erreur interne inattendue dans le thread de travail".to_string()
    }
}

fn resolve_backup_dir(override_dir: &Option<PathBuf>) -> Result<PathBuf, String> {
    match override_dir {
        Some(dir) => Ok(dir.clone()),
        None => sessions::default_backup_dir().map_err(|e| e.to_string()),
    }
}

fn worker_loop(
    ports: Ports,
    catalog: Vec<Tweak>,
    backup_dir: Option<PathBuf>,
    job_rx: Receiver<Job>,
    ev_tx: Sender<Event>,
    cancel: Arc<AtomicBool>,
    repaint: Arc<dyn Repaint>,
) {
    while let Ok(job) = job_rx.recv() {
        let res = catch_unwind(AssertUnwindSafe(|| {
            run_job(
                &ports,
                &catalog,
                &backup_dir,
                job,
                &ev_tx,
                &cancel,
                &repaint,
            );
        }));
        if let Err(payload) = res {
            let msg = panic_payload_message(payload);
            emit(&ev_tx, &repaint, Event::WorkerPanicked(msg));
        }
    }
}

fn run_job(
    ports: &Ports,
    catalog: &[Tweak],
    backup_dir: &Option<PathBuf>,
    job: Job,
    ev_tx: &Sender<Event>,
    cancel: &Arc<AtomicBool>,
    repaint: &Arc<dyn Repaint>,
) {
    match job {
        Job::Refresh => {
            let windows_info = detect::detect_windows_info(ports.reg.as_ref());
            let states = detect::detect_all(ports, catalog, windows_info.build_number);
            let elevated = platform::is_elevated();
            let profile = ports.identity.profile_match();
            emit(
                ev_tx,
                repaint,
                Event::Refreshed {
                    states,
                    elevated,
                    windows_info,
                    profile,
                },
            );
        }
        Job::Apply {
            tweak_ids,
            create_restore_point,
        } => {
            let windows_info = detect::detect_windows_info(ports.reg.as_ref());
            let selected: Vec<&Tweak> = tweak_ids
                .iter()
                .filter_map(|id| catalog.iter().find(|t| t.id == id))
                .collect();

            let result = match resolve_backup_dir(backup_dir) {
                Ok(dir) => {
                    let req = ApplyRequest {
                        tweaks: &selected,
                        catalog,
                        backup_dir: &dir,
                        create_restore_point,
                        build_number: windows_info.build_number,
                    };
                    apply::apply_selection(ports, &req, cancel, &mut |current, total, label| {
                        emit(
                            ev_tx,
                            repaint,
                            Event::Progress {
                                current,
                                total,
                                label: label.to_string(),
                            },
                        );
                    })
                    .map_err(|e| e.to_string())
                }
                Err(err) => Err(err),
            };
            let states = detect::detect_all(ports, catalog, windows_info.build_number);
            emit(ev_tx, repaint, Event::Applied { result, states });
        }
        Job::LoadSessions => {
            let res = resolve_backup_dir(backup_dir)
                .and_then(|dir| sessions::list_sessions_from(&dir).map_err(|e| e.to_string()));
            emit(ev_tx, repaint, Event::SessionsLoaded(res));
        }
        Job::Restore { entry } => {
            let windows_info = detect::detect_windows_info(ports.reg.as_ref());
            let report = backup::restore_session(
                ports,
                &entry.session,
                catalog,
                cancel,
                &mut |current, total, label| {
                    emit(
                        ev_tx,
                        repaint,
                        Event::Progress {
                            current,
                            total,
                            label: label.to_string(),
                        },
                    );
                },
            );
            let states = detect::detect_all(ports, catalog, windows_info.build_number);
            emit(ev_tx, repaint, Event::Restored { report, states });
        }
        Job::DeleteBackup { path } => {
            let result = resolve_backup_dir(backup_dir)
                .and_then(|dir| sessions::delete_backup_in(&dir, &path).map_err(|e| e.to_string()));
            emit(ev_tx, repaint, Event::BackupDeleted { path, result });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use crate::model::{Hive, RegData};
    use crate::platform::fake::FakePorts;
    use crate::ports::RegistryStore;
    use std::fs;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::time::Duration;

    static WORKER_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = WORKER_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("quietus-worker-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creation dossier temp");
        dir
    }

    struct CountingRepaint {
        count: AtomicUsize,
        cancel_on_first: Option<Arc<AtomicBool>>,
    }

    impl Repaint for CountingRepaint {
        fn request_repaint(&self) {
            let prev = self.count.fetch_add(1, Ordering::AcqRel);
            if prev == 0 {
                if let Some(flag) = &self.cancel_on_first {
                    flag.store(true, Ordering::Release);
                }
            }
        }
    }

    #[test]
    fn worker_emits_progress_then_applied_and_requests_repaint() {
        let dir = temp_dir("seq");
        let fake = FakePorts::new();
        let repaint = Arc::new(CountingRepaint {
            count: AtomicUsize::new(0),
            cancel_on_first: None,
        });
        let worker = WorkerHandle::spawn(
            fake.ports(),
            catalog::catalog(),
            Some(dir.clone()),
            repaint.clone(),
        );

        assert!(worker.send(Job::Apply {
            tweak_ids: vec!["allow_telemetry".into(), "advertising_id".into()],
            create_restore_point: false,
        }));

        let e1 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("progress 1");
        let e2 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("progress 2");
        let e3 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("applied");

        assert!(matches!(
            e1,
            Event::Progress {
                current: 1,
                total: 2,
                ..
            }
        ));
        assert!(matches!(
            e2,
            Event::Progress {
                current: 2,
                total: 2,
                ..
            }
        ));
        match e3 {
            Event::Applied { result, states } => {
                let report = result.expect("apply ok");
                assert_eq!(
                    report.applied_ids,
                    vec!["allow_telemetry", "advertising_id"]
                );
                assert!(!report.cancelled);
                assert_eq!(states.len(), 22);
            }
            other => panic!("evenement inattendu : {other:?}"),
        }
        assert!(repaint.count.load(Ordering::Acquire) >= 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_refresh_emits_windows_info_and_build_applicability() {
        let dir = temp_dir("refresh_win");
        let fake = FakePorts::new();
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "EditionID",
            RegData::Sz("Professional".into()),
        );
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "DisplayVersion",
            RegData::Sz("24H2".into()),
        );
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuildNumber",
            RegData::Sz("26100".into()),
        );

        let repaint = Arc::new(CountingRepaint {
            count: AtomicUsize::new(0),
            cancel_on_first: None,
        });
        let cat = catalog::catalog();
        let copilot_idx = cat
            .iter()
            .position(|t| t.id == "copilot_policy")
            .expect("copilot_policy");
        let recall_idx = cat
            .iter()
            .position(|t| t.id == "recall_snapshots")
            .expect("recall_snapshots");
        let worker = WorkerHandle::spawn(fake.ports(), cat, Some(dir.clone()), repaint);

        assert!(worker.send(Job::Refresh));
        let ev = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("refreshed");
        match ev {
            Event::Refreshed {
                states,
                windows_info,
                ..
            } => {
                assert_eq!(states.len(), 22);
                assert_eq!(windows_info.build_number, Some(26100));
                assert_eq!(states[copilot_idx], TweakState::NotApplicable);
                assert_eq!(states[recall_idx], TweakState::Enabled);
            }
            other => panic!("evenement inattendu : {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_honors_cooperative_cancellation_after_first_tweak() {
        struct CancelOnProgress {
            target: std::sync::Mutex<Option<Arc<AtomicBool>>>,
        }
        impl Repaint for CancelOnProgress {
            fn request_repaint(&self) {
                if let Ok(g) = self.target.lock() {
                    if let Some(flag) = g.as_ref() {
                        flag.store(true, Ordering::Release);
                    }
                }
            }
        }

        let dir = temp_dir("cancel");
        let fake = FakePorts::new();
        let hook = Arc::new(CancelOnProgress {
            target: std::sync::Mutex::new(None),
        });
        let worker = WorkerHandle::spawn(
            fake.ports(),
            catalog::catalog(),
            Some(dir.clone()),
            hook.clone(),
        );
        // `request_repaint` est appele de maniere synchrone lors du 1er `Event::Progress`,
        // donc le flag est leve avant que la boucle n'entame le 2e reglage.
        *hook.target.lock().unwrap() = Some(worker.cancel.clone());

        assert!(worker.send(Job::Apply {
            tweak_ids: vec!["allow_telemetry".into(), "advertising_id".into()],
            create_restore_point: false,
        }));

        let e1 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("progress 1");
        let e2 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("applied apres annulation");

        assert!(matches!(
            e1,
            Event::Progress {
                current: 1,
                total: 2,
                ..
            }
        ));
        match e2 {
            Event::Applied { result, .. } => {
                let report = result.expect("apply ok");
                assert!(report.cancelled);
                assert_eq!(report.applied_ids, vec!["allow_telemetry"]);
            }
            other => panic!("evenement inattendu : {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_catches_panic_and_stays_alive() {
        struct PanickingRegistry;
        impl RegistryStore for PanickingRegistry {
            fn read(
                &self,
                _hive: Hive,
                _subkey: &str,
                _name: &str,
            ) -> anyhow::Result<Option<RegData>> {
                panic!("panique simulee dans le port registre");
            }
            fn write(
                &self,
                _hive: Hive,
                _subkey: &str,
                _name: &str,
                _data: &RegData,
            ) -> anyhow::Result<()> {
                Ok(())
            }
            fn delete_value(&self, _hive: Hive, _subkey: &str, _name: &str) -> anyhow::Result<()> {
                Ok(())
            }
        }

        let dir = temp_dir("panic");
        let fake = FakePorts::new();
        let mut ports = fake.ports();
        ports.reg = Arc::new(PanickingRegistry);
        let repaint = Arc::new(CountingRepaint {
            count: AtomicUsize::new(0),
            cancel_on_first: None,
        });
        let worker = WorkerHandle::spawn(ports, catalog::catalog(), Some(dir.clone()), repaint);

        assert!(worker.send(Job::Refresh));
        let ev = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("panic event");
        match ev {
            Event::WorkerPanicked(msg) => assert!(msg.contains("panique simulee")),
            other => panic!("evenement inattendu : {other:?}"),
        }

        // Le thread worker reste operationnel apres la panique.
        assert!(worker.send(Job::LoadSessions));
        let ev2 = worker
            .rx
            .recv_timeout(Duration::from_secs(5))
            .expect("sessions apres panic");
        assert!(matches!(ev2, Event::SessionsLoaded(Ok(_))));

        let _ = fs::remove_dir_all(&dir);
    }
}
