//! Capture et restauration pures via `Ports`, avec validation stricte par liste
//! blanche du catalogue avant toute modification systeme.

use crate::catalog;
use crate::model::{Action, OpBackup, RegData, Session, Tweak, TweakBackup};
use crate::ports::{Ports, ServiceStatus, StartType, TaskStatus};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Compte rendu de la restauration d'une session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub session_created: String,
    pub restored_count: usize,
    /// Reglages utilisateur non restaures car le profil est different ou non verifie.
    pub skipped_profile_blocked: Vec<String>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

/// Capture l'etat anterieur de toutes les operations d'un reglage.
/// Retourne une erreur explicite si une valeur est illisible ou si une tache est `Unknown`.
pub fn capture(
    ports: &Ports,
    tweak: &Tweak,
    task_states: &HashMap<String, TaskStatus>,
) -> Result<TweakBackup> {
    let mut ops = Vec::new();
    match &tweak.action {
        Action::Registry(reg_ops) => {
            for op in reg_ops {
                let previous = ports.reg.read(op.hive, op.subkey, op.name)?;
                ops.push(OpBackup::Registry {
                    hive: op.hive,
                    subkey: op.subkey.to_string(),
                    name: op.name.to_string(),
                    existed: previous.is_some(),
                    previous,
                });
            }
        }
        Action::ScheduledTasks(paths) => {
            for p in paths {
                let state = task_states.get(*p).copied().unwrap_or(TaskStatus::Unknown);
                if state == TaskStatus::Unknown {
                    bail!("état illisible pour la tâche planifiée {p}");
                }
                ops.push(OpBackup::Task {
                    path: (*p).to_string(),
                    was_enabled: state == TaskStatus::Enabled,
                });
            }
        }
        Action::Services(svc_ops) => {
            for op in svc_ops {
                let backup = match ports.svc.query(op.name)? {
                    ServiceStatus::Absent => OpBackup::Service {
                        name: op.name.to_string(),
                        existed: false,
                        start: StartType::Disabled,
                        delayed_auto: false,
                        was_running: false,
                    },
                    ServiceStatus::Present {
                        start,
                        delayed_auto,
                        running,
                    } => OpBackup::Service {
                        name: op.name.to_string(),
                        existed: true,
                        start,
                        delayed_auto,
                        was_running: running,
                    },
                };
                ops.push(backup);
            }
        }
    }
    Ok(TweakBackup {
        tweak_id: tweak.id.to_string(),
        ops,
    })
}

/// Verifie qu'une operation de sauvegarde appartient strictement au catalogue
/// et ne contient aucune configuration dangereuse (`Boot` / `System`).
pub fn validate_op_against_catalog(op: &OpBackup, catalog: &[Tweak]) -> Result<()> {
    match op {
        OpBackup::Registry {
            hive,
            subkey,
            name,
            existed,
            previous,
        } => {
            if !catalog::is_known_registry_op(*hive, subkey, name, catalog) {
                bail!(
                    "restauration refusée : clé registre hors catalogue ({hive:?}\\{subkey}\\{name})"
                );
            }
            if *existed && previous.is_none() {
                bail!(
                    "sauvegarde incohérente : valeur marquée existante sans donnée ({hive:?}\\{subkey}\\{name})"
                );
            }
            if catalog::is_legacy_service_registry_op(*hive, subkey, name)
                && matches!(previous, Some(RegData::Dword(0 | 1)))
            {
                bail!("restauration refusée : type de démarrage Boot/System interdit ({subkey})");
            }
        }
        OpBackup::Task { path, .. } => {
            catalog::validate_task_path(path)?;
            if !catalog::is_known_task_path(path, catalog) {
                bail!("restauration refusée : tâche planifiée hors catalogue ({path})");
            }
        }
        OpBackup::Service { name, start, .. } => {
            catalog::validate_service_name(name)?;
            if !catalog::is_known_service_name(name, catalog) {
                bail!("restauration refusée : service hors catalogue ({name})");
            }
            if matches!(start, StartType::Boot | StartType::System) {
                bail!(
                    "restauration refusée : type de démarrage {start:?} interdit pour le service {name}"
                );
            }
        }
    }
    Ok(())
}

/// Valide toutes les operations d'un `TweakBackup` contre le catalogue.
pub fn validate_tweak_backup(tb: &TweakBackup, catalog: &[Tweak]) -> Result<()> {
    for op in &tb.ops {
        validate_op_against_catalog(op, catalog)?;
    }
    Ok(())
}

fn apply_op_restore(ports: &Ports, op: &OpBackup) -> Result<()> {
    match op {
        OpBackup::Registry {
            hive,
            subkey,
            name,
            existed,
            previous,
        } => {
            if *existed {
                if let Some(prev) = previous {
                    ports.reg.write(*hive, subkey, name, prev)?;
                }
            } else {
                ports.reg.delete_value(*hive, subkey, name)?;
            }
        }
        OpBackup::Task { path, was_enabled } => {
            if *was_enabled {
                ports.tasks.set_enabled(path, true)?;
            }
        }
        OpBackup::Service {
            name,
            existed,
            start,
            delayed_auto,
            was_running,
        } => {
            if *existed {
                // Ordre strict : d'abord retablir le type de demarrage, puis redemarrer.
                ports.svc.set_start_type(name, *start, *delayed_auto)?;
                if *was_running {
                    ports.svc.start(name)?;
                }
            }
        }
    }
    Ok(())
}

/// Restaure une seule operation apres validation stricte contre le catalogue (utilise par le rollback).
pub fn restore_op(ports: &Ports, op: &OpBackup, catalog: &[Tweak]) -> Result<()> {
    validate_op_against_catalog(op, catalog)?;
    apply_op_restore(ports, op)
}

/// Restaure l'etat anterieur d'un reglage apres validation stricte contre le catalogue.
pub fn restore_tweak(ports: &Ports, tb: &TweakBackup, catalog: &[Tweak]) -> Result<()> {
    validate_tweak_backup(tb, catalog)?;
    for op in &tb.ops {
        apply_op_restore(ports, op)?;
    }
    Ok(())
}

/// Restaure les reglages d'une session avec annulation cooperative entre deux reglages.
pub fn restore_session(
    ports: &Ports,
    session: &Session,
    catalog: &[Tweak],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(usize, usize, &str),
) -> RestoreReport {
    let mut report = RestoreReport {
        session_created: session.created.clone(),
        ..RestoreReport::default()
    };
    let user_settings_allowed = ports.identity.profile_match().allows_user_settings();
    let total = session.tweaks.len();
    for (idx, tb) in session.tweaks.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            report.cancelled = true;
            break;
        }
        on_progress(idx + 1, total, &tb.tweak_id);
        if tb.is_user_scoped() && !user_settings_allowed {
            report.skipped_profile_blocked.push(tb.tweak_id.clone());
            continue;
        }
        match restore_tweak(ports, tb, catalog) {
            Ok(()) => report.restored_count += 1,
            Err(err) => report.errors.push(format!("{} ({err})", tb.tweak_id)),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Hive, SessionStatus};
    use crate::platform::fake::FakePorts;
    use crate::ports::ProfileMatch;

    #[test]
    fn capture_fails_explicitly_on_unknown_task_status() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "feedback_tasks")
            .expect("feedback_tasks");
        let fake = FakePorts::new();
        let mut states = HashMap::new();
        states.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Unknown,
        );
        let err = capture(&fake.ports(), tweak, &states).unwrap_err();
        assert!(err.to_string().contains("illisible"));
        assert!(fake.all_writes().is_empty());
    }

    #[test]
    fn security_validate_rejects_out_of_catalog_service_and_boot_or_system() {
        let cat = catalog::catalog();
        let fake = FakePorts::new();

        for forbidden_svc in ["WinDefend", "EventLog"] {
            let op = OpBackup::Service {
                name: forbidden_svc.to_string(),
                existed: true,
                start: StartType::Auto,
                delayed_auto: false,
                was_running: true,
            };
            assert!(validate_op_against_catalog(&op, &cat).is_err());
            assert!(restore_op(&fake.ports(), &op, &cat).is_err());
        }

        for dangerous_start in [StartType::Boot, StartType::System] {
            let op = OpBackup::Service {
                name: "DiagTrack".to_string(),
                existed: true,
                start: dangerous_start,
                delayed_auto: false,
                was_running: false,
            };
            assert!(validate_op_against_catalog(&op, &cat).is_err());
            assert!(restore_op(&fake.ports(), &op, &cat).is_err());
        }

        assert!(fake.all_writes().is_empty());
    }

    #[test]
    fn security_validate_rejects_out_of_catalog_registry_and_tasks() {
        let cat = catalog::catalog();
        let fake = FakePorts::new();

        let bad_reg = TweakBackup {
            tweak_id: "allow_telemetry".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run".to_string(),
                name: "Persistance".to_string(),
                existed: true,
                previous: Some(RegData::Sz("calc.exe".to_string())),
            }],
        };
        assert!(restore_tweak(&fake.ports(), &bad_reg, &cat).is_err());

        let bad_task = TweakBackup {
            tweak_id: "ceip_tasks".to_string(),
            ops: vec![OpBackup::Task {
                path: r"\Microsoft\Windows\Arbitrary\EvilTask".to_string(),
                was_enabled: true,
            }],
        };
        assert!(restore_tweak(&fake.ports(), &bad_task, &cat).is_err());

        // Cle service v1 avec Boot (0) ou System (1) refusee aussi
        let bad_v1_boot = TweakBackup {
            tweak_id: "diagtrack_service".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hklm,
                subkey: r"SYSTEM\CurrentControlSet\Services\DiagTrack".to_string(),
                name: "Start".to_string(),
                existed: true,
                previous: Some(RegData::Dword(0)),
            }],
        };
        assert!(restore_tweak(&fake.ports(), &bad_v1_boot, &cat).is_err());

        assert!(fake.all_writes().is_empty());
    }

    #[test]
    fn security_restore_never_writes_user_settings_into_another_profile() {
        let cat = catalog::catalog();
        let machine = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let user = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let fake = FakePorts::new();
        let empty = HashMap::new();
        let session = Session {
            version: 2,
            status: Default::default(),
            created: "2026-12-22 10:00:00".into(),
            tweaks: vec![
                capture(&fake.ports(), user, &empty).unwrap(),
                capture(&fake.ports(), machine, &empty).unwrap(),
                // Sauvegarde mixte : refusee en entier, partie machine comprise.
                TweakBackup {
                    tweak_id: "zz_test_mixte".into(),
                    ops: [machine, user]
                        .iter()
                        .flat_map(|t| capture(&fake.ports(), t, &empty).unwrap().ops)
                        .collect(),
                },
            ],
        };
        for profile in [ProfileMatch::Different, ProfileMatch::Unknown] {
            let fake = FakePorts::new();
            fake.identity.set(profile);
            let cancel = AtomicBool::new(false);
            let report = restore_session(&fake.ports(), &session, &cat, &cancel, &mut |_, _, _| {});
            assert_eq!(report.restored_count, 1);
            assert_eq!(
                report.skipped_profile_blocked,
                vec!["advertising_id", "zz_test_mixte"]
            );
            assert!(report.errors.is_empty());
            assert!(fake.reg.writes().iter().all(|w| !w.contains("Hkcu")));
        }
    }

    #[test]
    fn v1_legacy_json_deserializes_and_restores_cleanly() {
        let cat = catalog::catalog();
        let fake = FakePorts::new();

        let legacy_json = r#"{
            "created": "2026-10-13 10:00:00",
            "tweaks": [{
                "tweak_id": "diagtrack_service",
                "ops": [
                    {
                        "Registry": {
                            "hive": "Hklm",
                            "subkey": "SYSTEM\\CurrentControlSet\\Services\\DiagTrack",
                            "name": "Start",
                            "existed": true,
                            "previous": { "Dword": 2 }
                        }
                    },
                    {
                        "Registry": {
                            "hive": "Hklm",
                            "subkey": "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location",
                            "name": "Value",
                            "existed": true,
                            "previous": { "ExpandSz": "%SystemRoot%\\Allow" }
                        }
                    }
                ]
            }]
        }"#;

        let session: Session = serde_json::from_str(legacy_json).expect("v1 parse");
        assert_eq!(session.version, 1);
        assert_eq!(session.status, SessionStatus::Completed);

        let cancel = AtomicBool::new(false);
        let report = restore_session(&fake.ports(), &session, &cat, &cancel, &mut |_, _, _| {});
        assert!(report.errors.is_empty());
        assert_eq!(report.restored_count, 1);
        assert_eq!(
            fake.reg
                .get(
                    Hive::Hklm,
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                    "Value"
                ),
            Some(RegData::ExpandSz(r"%SystemRoot%\Allow".to_string()))
        );
    }

    #[test]
    fn restore_service_sets_start_type_before_starting() {
        let cat = catalog::catalog();
        let fake = FakePorts::new();
        fake.svc
            .set_service("DiagTrack", StartType::Disabled, false, false);

        let tb = TweakBackup {
            tweak_id: "diagtrack_service".to_string(),
            ops: vec![OpBackup::Service {
                name: "DiagTrack".to_string(),
                existed: true,
                start: StartType::Auto,
                delayed_auto: true,
                was_running: true,
            }],
        };

        restore_tweak(&fake.ports(), &tb, &cat).expect("restore service");
        let writes = fake.svc.writes();
        assert_eq!(
            writes,
            vec![
                "set_start:DiagTrack:Auto:delayed=true".to_string(),
                "start:DiagTrack".to_string()
            ]
        );
        assert_eq!(
            fake.svc.state("DiagTrack"),
            Some(ServiceStatus::Present {
                start: StartType::Auto,
                delayed_auto: true,
                running: true,
            })
        );
    }
}
