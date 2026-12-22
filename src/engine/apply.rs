//! Application transactionnelle d'une selection de reglages :
//! 1. Capture prealable complete (echec -> 0 ecriture).
//! 2. Ecriture atomique de la session JSON avant toute modification systeme.
//! 3. Point de restauration systeme optionnel.
//! 4. Application reglage par reglage avec annulation cooperative entre 2 reglages.
//! 5. Rollback LIFO du reglage N en echec (les reglages 1..N-1 restent appliques
//!    et sont conserves dans la session finale).

use crate::catalog;
use crate::engine::{backup, sessions};
use crate::model::{Action, Effect, OpBackup, SessionStatus, Tweak, TweakBackup};
use crate::ports::{Ports, RpOutcome};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Parametres d'une demande d'application.
pub struct ApplyRequest<'a> {
    pub tweaks: &'a [&'a Tweak],
    pub catalog: &'a [Tweak],
    pub backup_dir: &'a Path,
    pub create_restore_point: bool,
    /// Numero de build Windows detecte (`None` = inconnu, tous les reglages autorises).
    pub build_number: Option<u32>,
}

/// Resultat du rollback LIFO des operations partielles d'un reglage en echec.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RollbackReport {
    pub restored_ops: usize,
    pub failed_ops: Vec<String>,
}

/// Detail d'un reglage ayant echoue pendant l'application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedTweak {
    pub tweak_id: String,
    pub error: String,
    pub rollback: RollbackReport,
}

/// Compte rendu complet de `apply_selection`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied_ids: Vec<String>,
    pub skipped_not_applicable: Vec<String>,
    /// Reglages utilisateur refuses car le profil est different ou non verifie.
    pub skipped_profile_blocked: Vec<String>,
    pub max_effect: Effect,
    pub backup_path: Option<PathBuf>,
    pub restore_point: Option<RpOutcome>,
    pub restore_point_error: Option<String>,
    pub cancelled: bool,
    pub failed: Option<FailedTweak>,
    pub session_warning: Option<String>,
}

fn capture_all(ports: &Ports, tweaks: &[&Tweak]) -> Result<Vec<TweakBackup>> {
    let task_paths: Vec<&'static str> = tweaks
        .iter()
        .flat_map(|t| match &t.action {
            Action::ScheduledTasks(paths) => paths.clone(),
            Action::Registry(_) | Action::Services(_) => Vec::new(),
        })
        .collect();
    let task_states = if task_paths.is_empty() {
        HashMap::new()
    } else {
        ports.tasks.statuses(&task_paths)?
    };

    let mut backups = Vec::with_capacity(tweaks.len());
    for tweak in tweaks {
        backups.push(backup::capture(ports, tweak, &task_states)?);
    }
    Ok(backups)
}

fn rollback_ops_lifo(ports: &Ports, applied_ops: &[OpBackup], catalog: &[Tweak]) -> RollbackReport {
    let mut report = RollbackReport::default();
    for op in applied_ops.iter().rev() {
        match backup::restore_op(ports, op, catalog) {
            Ok(()) => report.restored_ops += 1,
            Err(err) => report.failed_ops.push(format!("{} ({err})", op.label())),
        }
    }
    report
}

fn apply_single_tweak(
    ports: &Ports,
    tweak: &Tweak,
    tb: &TweakBackup,
    applied_ops: &mut Vec<OpBackup>,
) -> Result<()> {
    match &tweak.action {
        Action::Registry(ops) => {
            if ops.len() != tb.ops.len() {
                bail!("sauvegarde incohérente pour {}", tweak.id);
            }
            for (op, op_backup) in ops.iter().zip(&tb.ops) {
                ports.reg.write(op.hive, op.subkey, op.name, &op.disable)?;
                applied_ops.push(op_backup.clone());
            }
        }
        Action::ScheduledTasks(paths) => {
            if paths.len() != tb.ops.len() {
                bail!("sauvegarde incohérente pour {}", tweak.id);
            }
            for (path, op_backup) in paths.iter().zip(&tb.ops) {
                catalog::validate_task_path(path)?;
                ports.tasks.set_enabled(path, false)?;
                applied_ops.push(op_backup.clone());
            }
        }
        Action::Services(ops) => {
            if ops.len() != tb.ops.len() {
                bail!("sauvegarde incohérente pour {}", tweak.id);
            }
            for (op, op_backup) in ops.iter().zip(&tb.ops) {
                if let OpBackup::Service { existed: false, .. } = op_backup {
                    // Service absent de cette installation : rien a modifier.
                    continue;
                }
                // Ordre strict : capture -> set_start_type(Disabled) -> stop.
                ports.svc.set_start_type(op.name, op.disable, false)?;
                // Enregistre des le changement de start_type pour rollback si `stop` echoue.
                applied_ops.push(op_backup.clone());
                ports.svc.stop(op.name)?;
            }
        }
    }
    Ok(())
}

/// Applique la selection de reglages via `Ports` en garantissant :
/// filtrage strict des reglages non applicables a la build Windows detectee
/// et des reglages utilisateur quand le profil n'est pas celui du bureau ouvert,
/// capture prealable, ecriture atomique de session avant toute ecriture systeme,
/// annulation cooperative entre deux reglages et rollback LIFO du reglage en echec.
pub fn apply_selection(
    ports: &Ports,
    req: &ApplyRequest<'_>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<ApplyReport> {
    if req.tweaks.is_empty() {
        return Ok(ApplyReport::default());
    }

    // 0. Securite : ne jamais ecrire un reglage non applicable a la build detectee,
    //    ni un reglage utilisateur dans un autre profil que celui du bureau ouvert.
    let user_settings_allowed = ports.identity.profile_match().allows_user_settings();
    let mut applicable = Vec::with_capacity(req.tweaks.len());
    let mut skipped_not_applicable = Vec::new();
    let mut skipped_profile_blocked = Vec::new();
    for &tweak in req.tweaks {
        if !tweak.is_applicable(req.build_number) {
            skipped_not_applicable.push(tweak.id.to_string());
        } else if tweak.is_user_scoped() && !user_settings_allowed {
            skipped_profile_blocked.push(tweak.id.to_string());
        } else {
            applicable.push(tweak);
        }
    }
    if applicable.is_empty() {
        return Ok(ApplyReport {
            skipped_not_applicable,
            skipped_profile_blocked,
            ..ApplyReport::default()
        });
    }

    // 1. Capture prealable complete avant toute ecriture systeme ou disque.
    let backups = capture_all(ports, &applicable)?;

    // 2. Ecriture atomique de la session sur disque AVANT la premiere ecriture systeme.
    let (backup_path, mut session) =
        sessions::create_session_in(req.backup_dir, SessionStatus::Pending, backups.clone())?;

    // 3. Point de restauration systeme optionnel.
    let mut rp_outcome = None;
    let mut rp_seq = None;
    if req.create_restore_point {
        match ports.rp.begin("Quietus - avant modification télémétrie") {
            Ok(outcome) => {
                if let RpOutcome::Created { seq } = outcome {
                    rp_seq = Some(seq);
                }
                rp_outcome = Some(outcome);
            }
            Err(err) => {
                // Aucune modification systeme n'a eu lieu : nettoyage de la session vide d'effets.
                let _ = sessions::delete_backup_in(req.backup_dir, &backup_path);
                return Err(err);
            }
        }
    }

    // 4. Application reglage par reglage avec annulation cooperative et rollback du reglage N.
    let total = applicable.len();
    let mut applied_ids = Vec::new();
    let mut final_backups = Vec::new();
    let mut max_effect = Effect::Immediat;
    let mut cancelled = false;
    let mut failed = None;

    for (idx, (&tweak, tb)) in applicable.iter().zip(&backups).enumerate() {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            break;
        }
        on_progress(idx + 1, total, tweak.name);

        let mut current_ops = Vec::new();
        match apply_single_tweak(ports, tweak, tb, &mut current_ops) {
            Ok(()) => {
                applied_ids.push(tweak.id.to_string());
                final_backups.push(tb.clone());
                max_effect = max_effect.max(tweak.effect);
            }
            Err(err) => {
                let rollback = rollback_ops_lifo(ports, &current_ops, req.catalog);
                if !rollback.failed_ops.is_empty() {
                    // Conserver aussi la sauvegarde du reglage N si son rollback est incomplet.
                    final_backups.push(tb.clone());
                }
                failed = Some(FailedTweak {
                    tweak_id: tweak.id.to_string(),
                    error: err.to_string(),
                    rollback,
                });
                break;
            }
        }
    }

    // 5. Cloture du point de restauration ouvert (annule si aucun reglage n'est reste applique).
    let mut restore_point_error = None;
    if let Some(seq) = rp_seq {
        let keep_rp = !applied_ids.is_empty();
        if let Err(err) = ports.rp.end(seq, keep_rp) {
            restore_point_error = Some(err.to_string());
        }
    }

    // 6. Mise a jour atomique de la session finale sur disque.
    let mut session_warning = None;
    let final_path = if final_backups.is_empty() {
        if let Err(err) = sessions::delete_backup_in(req.backup_dir, &backup_path) {
            session_warning = Some(format!("nettoyage de la session temporaire : {err}"));
            Some(backup_path)
        } else {
            None
        }
    } else {
        session.status = if failed.is_some() {
            SessionStatus::Partial
        } else if cancelled {
            SessionStatus::Cancelled
        } else {
            SessionStatus::Completed
        };
        session.tweaks = final_backups;
        if let Err(err) = sessions::overwrite_session_atomic(&backup_path, &session) {
            session_warning = Some(format!("mise à jour de la session : {err}"));
        }
        Some(backup_path)
    };

    Ok(ApplyReport {
        applied_ids,
        skipped_not_applicable,
        skipped_profile_blocked,
        max_effect,
        backup_path: final_path,
        restore_point: rp_outcome,
        restore_point_error,
        cancelled,
        failed,
        session_warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Hive, RegData};
    use crate::platform::fake::FakePorts;
    use crate::ports::{ProfileMatch, ServiceStatus, StartType, TaskStatus};
    use std::fs;
    use std::sync::atomic::AtomicU64;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("quietus-apply-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creation dossier temp");
        dir
    }

    #[test]
    fn capture_failure_on_unknown_task_performs_zero_writes() {
        let dir = temp_dir("capfail");
        let cat = catalog::catalog();
        let t_reg = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t_task = cat.iter().find(|t| t.id == "feedback_tasks").unwrap();
        let fake = FakePorts::new();
        fake.tasks.set_status(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient",
            TaskStatus::Unknown,
        );

        let req = ApplyRequest {
            tweaks: &[t_reg, t_task],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: true,
            build_number: None,
        };
        let cancel = AtomicBool::new(false);
        let res = apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {});

        assert!(res.is_err());
        assert!(fake.all_writes().is_empty());
        let list = sessions::list_sessions_from(&dir).unwrap();
        assert!(list.entries.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_other_profile_blocks_user_settings_and_applies_machine_settings() {
        let cat = catalog::catalog();
        let machine = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let user = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let policy = cat.iter().find(|t| t.id == "feedback_policy").unwrap();
        // Reglage mixte HKCU + HKLM : bloque en entier, jamais applique a moitie.
        let (Action::Registry(user_ops), Action::Registry(machine_ops)) =
            (&user.action, &policy.action)
        else {
            panic!("actions registre attendues");
        };
        let mixed = Tweak {
            id: "zz_test_mixte",
            action: Action::Registry([machine_ops.clone(), user_ops.clone()].concat()),
            ..user.clone()
        };
        for profile in [ProfileMatch::Different, ProfileMatch::Unknown] {
            let dir = temp_dir("profil");
            let fake = FakePorts::new();
            fake.identity.set(profile);
            let req = ApplyRequest {
                tweaks: &[user, machine, &mixed, policy],
                catalog: &cat,
                backup_dir: &dir,
                create_restore_point: false,
                build_number: Some(26300),
            };
            let cancel = AtomicBool::new(false);
            let report = apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {}).unwrap();

            assert_eq!(
                report.applied_ids,
                vec!["allow_telemetry", "feedback_policy"]
            );
            assert_eq!(
                report.skipped_profile_blocked,
                vec!["advertising_id", "zz_test_mixte"]
            );
            assert_eq!(fake.reg.writes().len(), 2);
            let list = sessions::list_sessions_from(&dir).unwrap();
            assert!(list.entries[0]
                .session
                .tweaks
                .iter()
                .all(|t| !t.is_user_scoped()));
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn security_other_profile_with_only_user_settings_writes_nothing() {
        let dir = temp_dir("profil_seul");
        let cat = catalog::catalog();
        let user = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let fake = FakePorts::new();
        fake.identity.set(ProfileMatch::Different);
        let req = ApplyRequest {
            tweaks: &[user],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: true,
            build_number: Some(26200),
        };
        let cancel = AtomicBool::new(false);
        let report = apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {}).unwrap();

        assert_eq!(report.skipped_profile_blocked, vec!["advertising_id"]);
        assert!(fake.all_writes().is_empty());
        assert!(sessions::list_sessions_from(&dir)
            .unwrap()
            .entries
            .is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failure_on_tweak_n_rolls_back_only_tweak_n_and_keeps_1_to_n_minus_1_in_session() {
        let dir = temp_dir("rollback_n");
        let cat = catalog::catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t2 = cat.iter().find(|t| t.id == "activity_history").unwrap();
        let t3 = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let fake = FakePorts::new();
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Windows\System",
            "PublishUserActivities",
            RegData::Dword(1),
        );
        // Panne sur la 2e operation du reglage t2 (UploadUserActivities)
        fake.reg.fail_write_on("UploadUserActivities");

        let req = ApplyRequest {
            tweaks: &[t1, t2, t3],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: false,
            build_number: None,
        };
        let cancel = AtomicBool::new(false);
        let report = apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {})
            .expect("rapport de panne");

        // t1 reste applique, t2 est annule (PublishUserActivities restaure a 1), t3 jamais touche
        assert_eq!(report.applied_ids, vec!["allow_telemetry"]);
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                "AllowTelemetry"
            ),
            Some(RegData::Dword(0))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\System",
                "PublishUserActivities"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hkcu,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                "Enabled"
            ),
            None
        );

        let failed = report.failed.expect("echec attendu sur t2");
        assert_eq!(failed.tweak_id, "activity_history");
        assert_eq!(failed.rollback.restored_ops, 1);
        assert!(failed.rollback.failed_ops.is_empty());

        // La session sur disque contient exactement t1 avec status Partial
        let path = report.backup_path.expect("session conservee");
        let loaded = sessions::load_session_file(&path).expect("relecture");
        assert_eq!(loaded.session.version, 2);
        assert_eq!(loaded.session.status, SessionStatus::Partial);
        assert_eq!(loaded.session.tweaks.len(), 1);
        assert_eq!(loaded.session.tweaks[0].tweak_id, "allow_telemetry");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_capture_apply_restore_handles_missing_values_expand_sz_and_services() {
        let dir = temp_dir("roundtrip");
        let cat = catalog::catalog();
        let t_allow = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t_loc = cat.iter().find(|t| t.id == "location").unwrap();
        let t_svc = cat.iter().find(|t| t.id == "diagtrack_service").unwrap();
        let t_tasks = cat.iter().find(|t| t.id == "feedback_tasks").unwrap();

        let fake = FakePorts::new();
        // AllowTelemetry absente au depart -> devra etre supprimee a la restauration
        // location en REG_EXPAND_SZ -> type preserve a la restauration
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
            "Value",
            RegData::ExpandSz(r"%AllowToken%".to_string()),
        );
        // DiagTrack en Auto delayed et en cours
        fake.svc
            .set_service("DiagTrack", StartType::Auto, true, true);
        // Taches : une active, une deja desactivee
        fake.tasks.set_status(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient",
            TaskStatus::Enabled,
        );
        fake.tasks.set_status(
            r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload",
            TaskStatus::Disabled,
        );

        let req = ApplyRequest {
            tweaks: &[t_allow, t_loc, t_svc, t_tasks],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: true,
            build_number: None,
        };
        let cancel = AtomicBool::new(false);
        let report =
            apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {}).expect("apply");

        assert_eq!(report.applied_ids.len(), 4);
        assert_eq!(report.restore_point, Some(RpOutcome::Created { seq: 1 }));
        assert_eq!(
            fake.svc.state("DiagTrack"),
            Some(ServiceStatus::Present {
                start: StartType::Disabled,
                delayed_auto: false,
                running: false,
            })
        );
        assert_eq!(
            fake.svc.writes(),
            vec![
                "set_start:DiagTrack:Disabled:delayed=false",
                "stop:DiagTrack",
            ]
        );

        // Restauration complete depuis le fichier JSON
        let path = report.backup_path.expect("fichier de sauvegarde");
        let loaded = sessions::load_session_file(&path).expect("relecture");
        let r_report = backup::restore_session(
            &fake.ports(),
            &loaded.session,
            &cat,
            &cancel,
            &mut |_, _, _| {},
        );
        assert!(r_report.errors.is_empty());
        assert_eq!(r_report.restored_count, 4);

        // Valeur absente supprimee
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                "AllowTelemetry"
            ),
            None
        );
        // REG_EXPAND_SZ preserve
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                "Value"
            ),
            Some(RegData::ExpandSz(r"%AllowToken%".to_string()))
        );
        // Service restaure (Auto delayed + running)
        assert_eq!(
            fake.svc.state("DiagTrack"),
            Some(ServiceStatus::Present {
                start: StartType::Auto,
                delayed_auto: true,
                running: true,
            })
        );
        // Tache reactivee uniquement si elle etait active
        assert_eq!(
            fake.tasks
                .status(r"\Microsoft\Windows\Feedback\Siuf\DmClient"),
            Some(TaskStatus::Enabled)
        );
        assert_eq!(
            fake.tasks
                .status(r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload"),
            Some(TaskStatus::Disabled)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cooperative_cancellation_stops_between_tweaks() {
        let dir = temp_dir("cancel");
        let cat = catalog::catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t2 = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let fake = FakePorts::new();
        let cancel = AtomicBool::new(false);

        let req = ApplyRequest {
            tweaks: &[t1, t2],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: false,
            build_number: None,
        };
        let report = apply_selection(&fake.ports(), &req, &cancel, &mut |idx, _, _| {
            if idx == 1 {
                cancel.store(true, Ordering::Release);
            }
        })
        .expect("apply avec annulation");

        assert!(report.cancelled);
        assert_eq!(report.applied_ids, vec!["allow_telemetry"]);
        let path = report.backup_path.expect("session partielle");
        let loaded = sessions::load_session_file(&path).expect("relecture");
        assert_eq!(loaded.session.status, SessionStatus::Cancelled);
        assert_eq!(loaded.session.tweaks.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_point_skipped_frequency_and_disabled_continue_without_calling_end() {
        let dir = temp_dir("rp_outcomes");
        let cat = catalog::catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let cancel = AtomicBool::new(false);

        for expected in [RpOutcome::SkippedFrequency, RpOutcome::Disabled] {
            let fake = FakePorts::new();
            fake.rp.force_outcome(expected);
            let req = ApplyRequest {
                tweaks: &[t1],
                catalog: &cat,
                backup_dir: &dir,
                create_restore_point: true,
                build_number: None,
            };
            let report = apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {})
                .expect("apply ok malgre RP ignore/desactive");
            assert_eq!(report.restore_point, Some(expected));
            assert_eq!(report.applied_ids, vec!["allow_telemetry"]);
            // Seul `begin` a ete appele, jamais `end` (pas de sequence a clore).
            assert_eq!(fake.rp.events().len(), 1);
            assert!(fake.rp.events()[0].starts_with("begin:"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_apply_skips_not_applicable_tweaks_with_zero_writes() {
        let dir = temp_dir("skip_na");
        let cat = catalog::catalog();
        let copilot = cat.iter().find(|t| t.id == "copilot_policy").unwrap();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();
        let click = cat.iter().find(|t| t.id == "click_to_do").unwrap();
        let cancel = AtomicBool::new(false);

        // Sur build 26100 (24H2), copilot_policy seul -> 0 ecriture, 0 session, 0 point de restauration.
        let fake = FakePorts::new();
        let req = ApplyRequest {
            tweaks: &[copilot],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: true,
            build_number: Some(26100),
        };
        let report =
            apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {}).expect("skip seul");
        assert!(report.applied_ids.is_empty());
        assert_eq!(report.skipped_not_applicable, vec!["copilot_policy"]);
        assert!(report.backup_path.is_none());
        assert!(fake.all_writes().is_empty());

        // Sur build 22631 (23H2), selection mixte [copilot, recall, click] -> seul copilot applique.
        let fake2 = FakePorts::new();
        let req2 = ApplyRequest {
            tweaks: &[copilot, recall, click],
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: false,
            build_number: Some(22631),
        };
        let report2 =
            apply_selection(&fake2.ports(), &req2, &cancel, &mut |_, _, _| {}).expect("mixte");
        assert_eq!(report2.applied_ids, vec!["copilot_policy"]);
        assert_eq!(
            report2.skipped_not_applicable,
            vec!["recall_snapshots", "click_to_do"]
        );
        assert_eq!(report2.max_effect, Effect::FermetureSession);
        assert_eq!(
            fake2.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableAIDataAnalysis"
            ),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_capture_apply_restore_for_all_7_new_win11_tweaks() {
        let dir = temp_dir("win11_7_roundtrip");
        let cat = catalog::catalog();
        let ids = [
            "copilot_policy",
            "recall_snapshots",
            "click_to_do",
            "widgets",
            "start_web_search",
            "search_highlights",
            "edge_telemetry",
        ];
        let tweaks: Vec<&Tweak> = ids
            .iter()
            .map(|id| cat.iter().find(|t| t.id == *id).expect("tweak present"))
            .collect();

        let fake = FakePorts::new();
        // Une valeur pre-existante pour verifier le retour a l'etat initial vs suppression
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Dsh",
            "AllowNewsAndInterests",
            RegData::Dword(1),
        );

        let req = ApplyRequest {
            tweaks: &tweaks,
            catalog: &cat,
            backup_dir: &dir,
            create_restore_point: false,
            build_number: None,
        };
        let cancel = AtomicBool::new(false);
        let report =
            apply_selection(&fake.ports(), &req, &cancel, &mut |_, _, _| {}).expect("apply 7");
        assert_eq!(report.applied_ids.len(), 7);
        assert_eq!(report.max_effect, Effect::FermetureSession);

        // Verification des valeurs ecrites
        assert_eq!(
            fake.reg.get(
                Hive::Hkcu,
                r"Software\Policies\Microsoft\Windows\WindowsCopilot",
                "TurnOffWindowsCopilot"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableAIDataAnalysis"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableClickToDo"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Dsh",
                "AllowNewsAndInterests"
            ),
            Some(RegData::Dword(0))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hkcu,
                r"Software\Policies\Microsoft\Windows\Explorer",
                "DisableSearchBoxSuggestions"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                "EnableDynamicContentInWSB"
            ),
            Some(RegData::Dword(0))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Edge",
                "PersonalizationReportingEnabled"
            ),
            Some(RegData::Dword(0))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Edge",
                "UserFeedbackAllowed"
            ),
            Some(RegData::Dword(0))
        );

        // Restauration complete avec validation liste blanche
        let path = report.backup_path.expect("session creee");
        let loaded = sessions::load_session_file(&path).expect("relecture");
        let r_report = backup::restore_session(
            &fake.ports(),
            &loaded.session,
            &cat,
            &cancel,
            &mut |_, _, _| {},
        );
        assert!(r_report.errors.is_empty(), "erreurs: {:?}", r_report.errors);
        assert_eq!(r_report.restored_count, 7);

        // Valeur pre-existante retablie a 1, valeurs initialement absentes supprimees
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Dsh",
                "AllowNewsAndInterests"
            ),
            Some(RegData::Dword(1))
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableAIDataAnalysis"
            ),
            None
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Edge",
                "PersonalizationReportingEnabled"
            ),
            None
        );
        assert_eq!(
            fake.reg.get(
                Hive::Hklm,
                r"SOFTWARE\Policies\Microsoft\Edge",
                "UserFeedbackAllowed"
            ),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
