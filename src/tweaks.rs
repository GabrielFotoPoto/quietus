//! Catalogue des reglages de confidentialite (Windows 11), et logique
//! de detection / application. Tout est reversible via le module `backup`.

use crate::model::*;
use crate::registry;
use crate::tasks::{self, TaskStatus};
use anyhow::{bail, Result};
use std::collections::HashMap;

fn dword(hive: Hive, subkey: &'static str, name: &'static str, disable: u32) -> RegOp {
    RegOp {
        hive,
        subkey,
        name,
        disable: RegData::Dword(disable),
    }
}

fn reg(ops: Vec<RegOp>) -> Action {
    Action::Registry(ops)
}

/// Construit le catalogue complet des reglages.
pub fn catalog() -> Vec<Tweak> {
    use Category::*;
    use Hive::*;
    use Risk::*;

    vec![
        Tweak {
            id: "allow_telemetry",
            name: "Niveau de donnees de diagnostic (AllowTelemetry)",
            category: TelemetrieCoeur,
            risk: Sur,
            description: "Regle par strategie le niveau de donnees de diagnostic envoyees a Microsoft.",
            impact: "Reduit la collecte au minimum. Sur une edition Pro, Windows maintient un socle ? Requis ? non supprimable par cette seule cle.",
            requires_reboot: false,
            action: reg(vec![dword(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", 0)]),
        },
        Tweak {
            id: "diagtrack_service",
            name: "Service DiagTrack (Connected User Experiences and Telemetry)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Service Windows qui collecte et transmet les donnees de diagnostic.",
            impact: "Coupe la remontee de telemetrie a la source. Sans effet notable sur l'usage courant. Redemarrage requis.",
            requires_reboot: true,
            action: reg(vec![dword(Hklm, r"SYSTEM\CurrentControlSet\Services\DiagTrack", "Start", 4)]),
        },
        Tweak {
            id: "dmwappush_service",
            name: "Service dmwappushservice (routage de messages WAP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Service lie a la remontee de donnees ; inutile hors gestion d'appareils mobiles.",
            impact: "Aucun effet pour un poste de bureau classique. Redemarrage requis.",
            requires_reboot: true,
            action: reg(vec![dword(Hklm, r"SYSTEM\CurrentControlSet\Services\dmwappushservice", "Start", 4)]),
        },
        Tweak {
            id: "ceip_tasks",
            name: "Taches du programme d'amelioration (CEIP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Taches planifiees qui collectent et envoient des donnees d'usage (Consolidator, UsbCeip).",
            impact: "Fin de la collecte CEIP planifiee. Aucun effet fonctionnel. Taches absentes ignorees.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator",
                r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip",
                r"\Microsoft\Windows\Customer Experience Improvement Program\KernelCeipTask",
                r"\Microsoft\Windows\Autochk\Proxy",
            ]),
        },
        Tweak {
            id: "appraiser_tasks",
            name: "Taches d'evaluation de compatibilite",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Taches qui analysent le systeme et les apps pour la telemetrie de compatibilite.",
            impact: "Stoppe l'analyse de compatibilite planifiee. Sans effet sur l'usage courant.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                // Nom classique (Win10 / anciens Win11) ...
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser",
                // ... et nom renomme sur les Win11 recents (build 26xxx).
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser Exp",
                r"\Microsoft\Windows\Application Experience\ProgramDataUpdater",
                r"\Microsoft\Windows\Application Experience\StartupAppTask",
            ]),
        },
        Tweak {
            id: "error_reporting",
            name: "Rapports d'erreurs Windows (WER)",
            category: RapportsEtRetours,
            risk: Modere,
            description: "Envoie a Microsoft des rapports lors des plantages d'applications ou du systeme.",
            impact: "Les plantages ne sont plus transmis. Le diagnostic local reste possible via l'Observateur d'evenements.",
            requires_reboot: false,
            action: reg(vec![dword(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting", "Disabled", 1)]),
        },
        Tweak {
            id: "feedback_frequency",
            name: "Demandes de retour d'experience (feedback)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Frequence a laquelle Windows sollicite ton avis via des fenetres de feedback.",
            impact: "Supprime les demandes de feedback. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: reg(vec![dword(Hkcu, r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", 0)]),
        },
        Tweak {
            id: "feedback_tasks",
            name: "Taches de retour d'experience (SIUF / DmClient)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Taches planifiees liees aux fenetres de feedback et a leur telechargement.",
            impact: "Fin des taches de feedback planifiees. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Feedback\Siuf\DmClient",
                r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload",
            ]),
        },
        Tweak {
            id: "advertising_id",
            name: "Identifiant de publicite",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Identifiant unique utilise pour personnaliser les publicites entre applications.",
            impact: "Les apps ne peuvent plus te pister via cet identifiant. Les pubs restent presentes mais non personnalisees.",
            requires_reboot: false,
            action: reg(vec![dword(Hkcu, r"SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", 0)]),
        },
        Tweak {
            id: "tailored_experiences",
            name: "Experiences personnalisees basees sur les diagnostics",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Utilise tes donnees de diagnostic pour des suggestions et publicites ciblees.",
            impact: "Fin des suggestions personnalisees basees sur la telemetrie. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: reg(vec![dword(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 0)]),
        },
        Tweak {
            id: "start_suggestions",
            name: "Suggestions et contenu propose (menu Demarrer / Explorateur)",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Affiche des applications suggerees, du contenu promotionnel et des astuces.",
            impact: "Supprime les suggestions et le contenu promotionnel. Interface plus sobre.",
            requires_reboot: false,
            action: reg(vec![
                dword(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SystemPaneSuggestionsEnabled", 0),
                dword(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SilentInstalledAppsEnabled", 0),
            ]),
        },
        Tweak {
            id: "activity_history",
            name: "Historique d'activite (Timeline)",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Collecte et televerse l'historique de tes activites pour la fonction Timeline.",
            impact: "L'historique n'est plus collecte ni televerse. La Timeline cesse de se remplir.",
            requires_reboot: false,
            action: reg(vec![
                dword(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\System", "PublishUserActivities", 0),
                dword(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\System", "UploadUserActivities", 0),
            ]),
        },
        Tweak {
            id: "app_launch_tracking",
            name: "Suivi des lancements d'applications",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Suit les applications que tu ouvres pour ? ameliorer les resultats de recherche ?.",
            impact: "Le suivi cesse. Le menu Demarrer n'affiche plus les apps les plus utilisees.",
            requires_reboot: false,
            action: reg(vec![dword(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "Start_TrackProgs", 0)]),
        },
        Tweak {
            id: "inking_typing",
            name: "Personnalisation saisie et ecriture manuscrite",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Envoie des echantillons de ta frappe et de ton ecriture pour personnaliser la saisie.",
            impact: "Fin de l'envoi d'echantillons. Les suggestions de saisie personnalisees sont desactivees.",
            requires_reboot: false,
            action: reg(vec![
                dword(Hkcu, r"Software\Microsoft\InputPersonalization", "RestrictImplicitTextCollection", 1),
                dword(Hkcu, r"Software\Microsoft\InputPersonalization", "RestrictImplicitInkCollection", 1),
            ]),
        },
        Tweak {
            id: "location",
            name: "Service de localisation (global)",
            category: Localisation,
            risk: Modere,
            description: "Autorise Windows et les applications a determiner ta position geographique.",
            impact: "Desactive la localisation pour tout le systeme. Meteo, cartes et ? Localiser mon appareil ? ne fonctionneront plus.",
            requires_reboot: false,
            action: reg(vec![RegOp {
                hive: Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                name: "Value",
                disable: RegData::Sz("Deny".to_string()),
            }]),
        },
    ]
}

/// Tous les chemins de taches planifiees du catalogue, pour une requete groupee.
pub fn all_task_paths() -> Vec<&'static str> {
    catalog()
        .iter()
        .flat_map(|t| match &t.action {
            Action::ScheduledTasks(paths) => paths.clone(),
            Action::Registry(_) => Vec::new(),
        })
        .collect()
}

/// Lit en **un seul** appel PowerShell l'etat de toutes les taches du catalogue.
/// A construire une fois avant une passe de `detect`.
pub fn task_states() -> HashMap<String, TaskStatus> {
    tasks::statuses(&all_task_paths())
}

/// Determine si un reglage est deja applique (telemetrie desactivee).
///
/// `task_states` est la table pre-calculee par [`task_states`] ; elle n'est
/// consultee que pour les reglages de type tache planifiee.
pub fn detect(tweak: &Tweak, task_states: &HashMap<String, TaskStatus>) -> TweakState {
    match &tweak.action {
        Action::Registry(ops) => {
            let mut all_match = true;
            for op in ops {
                match registry::read(op.hive, op.subkey, op.name) {
                    Ok(Some(cur)) if cur == op.disable => {}
                    Ok(_) => all_match = false,
                    Err(_) => return TweakState::Unknown,
                }
            }
            if all_match {
                TweakState::Disabled
            } else {
                TweakState::Enabled
            }
        }
        Action::ScheduledTasks(paths) => {
            let mut all_off = true;
            for p in paths {
                match task_states.get(*p).copied().unwrap_or(TaskStatus::Unknown) {
                    // Desactivee ou absente : rien a remonter pour cette tache.
                    TaskStatus::Disabled | TaskStatus::Absent => {}
                    TaskStatus::Enabled => all_off = false,
                    TaskStatus::Unknown => return TweakState::Unknown,
                }
            }
            if all_off {
                TweakState::Disabled
            } else {
                TweakState::Enabled
            }
        }
    }
}

/// Resultat d'un rollback partiel apres echec d'application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RollbackReport {
    pub restored_ops: usize,
    pub failed_ops: Vec<String>,
}

/// Resultat de l'application d'un lot de reglages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchApplyOutcome {
    /// Tous les reglages du lot ont ete appliques sans erreur.
    AllApplied { count: usize, requires_reboot: bool },
    /// Un reglage a echoue ; les operations deja appliquees dans ce lot ont ete annulees.
    FailedAndRolledBack {
        failed_tweak_id: String,
        error: String,
        rollback: RollbackReport,
    },
}

fn rollback_applied_ops<F>(
    applied_ops: &[crate::backup::OpBackup],
    mut restore_op: F,
) -> RollbackReport
where
    F: FnMut(&crate::backup::OpBackup) -> Result<()>,
{
    let mut report = RollbackReport::default();
    // Restauration en ordre inverse (LIFO) pour defaire d'abord les modifications les plus recentes.
    for op in applied_ops.iter().rev() {
        match restore_op(op) {
            Ok(()) => report.restored_ops += 1,
            Err(err) => report.failed_ops.push(format!("{} ({err})", op.label())),
        }
    }
    report
}

fn apply_tweak_ops<FR, FT>(
    tweak: &Tweak,
    tb: &crate::backup::TweakBackup,
    applied_ops: &mut Vec<crate::backup::OpBackup>,
    apply_reg: &mut FR,
    disable_task: &mut FT,
) -> Result<()>
where
    FR: FnMut(&RegOp) -> Result<()>,
    FT: FnMut(&str) -> Result<()>,
{
    match &tweak.action {
        Action::Registry(ops) => {
            if ops.len() != tb.ops.len() {
                bail!("sauvegarde incoherente pour {}", tweak.id);
            }
            for (op, op_backup) in ops.iter().zip(&tb.ops) {
                apply_reg(op)?;
                applied_ops.push(op_backup.clone());
            }
        }
        Action::ScheduledTasks(paths) => {
            if paths.len() != tb.ops.len() {
                bail!("sauvegarde incoherente pour {}", tweak.id);
            }
            for (path, op_backup) in paths.iter().zip(&tb.ops) {
                disable_task(path)?;
                applied_ops.push(op_backup.clone());
            }
        }
    }
    Ok(())
}

fn apply_batch_with<FR, FT, FRo>(
    items: &[(&Tweak, &crate::backup::TweakBackup)],
    mut apply_reg: FR,
    mut disable_task: FT,
    restore_op: FRo,
) -> BatchApplyOutcome
where
    FR: FnMut(&RegOp) -> Result<()>,
    FT: FnMut(&str) -> Result<()>,
    FRo: FnMut(&crate::backup::OpBackup) -> Result<()>,
{
    let mut applied_ops = Vec::new();
    let mut requires_reboot = false;

    for &(tweak, tb) in items {
        if let Err(err) = apply_tweak_ops(
            tweak,
            tb,
            &mut applied_ops,
            &mut apply_reg,
            &mut disable_task,
        ) {
            let rollback = rollback_applied_ops(&applied_ops, restore_op);
            return BatchApplyOutcome::FailedAndRolledBack {
                failed_tweak_id: tweak.id.to_string(),
                error: err.to_string(),
                rollback,
            };
        }
        requires_reboot |= tweak.requires_reboot;
    }

    BatchApplyOutcome::AllApplied {
        count: items.len(),
        requires_reboot,
    }
}

/// Applique un lot de reglages deja captures. En cas d'echec (y compris en cours
/// d'un reglage multi-operations), annule immediatement tout ce qui a deja ete
/// modifie dans ce lot.
pub fn apply_batch(items: &[(&Tweak, &crate::backup::TweakBackup)]) -> BatchApplyOutcome {
    apply_batch_with(
        items,
        |op| registry::write(op.hive, op.subkey, op.name, &op.disable),
        tasks::disable,
        crate::backup::restore_op,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{OpBackup, TweakBackup};
    use std::collections::HashSet;

    #[test]
    fn catalog_has_unique_non_empty_ids_and_metadata() {
        let items = catalog();
        assert!(!items.is_empty());
        let mut seen = HashSet::new();
        for t in &items {
            assert!(!t.id.trim().is_empty(), "id vide");
            assert!(seen.insert(t.id), "id duplique : {}", t.id);
            assert!(!t.name.trim().is_empty(), "nom vide pour {}", t.id);
            assert!(
                !t.description.trim().is_empty(),
                "description vide pour {}",
                t.id
            );
            assert!(!t.impact.trim().is_empty(), "impact vide pour {}", t.id);
        }
    }

    #[test]
    fn security_task_paths_contain_no_powershell_injection_chars() {
        let paths = all_task_paths();
        assert!(!paths.is_empty());
        for p in paths {
            tasks::validate_task_path(p)
                .unwrap_or_else(|e| panic!("chemin du catalogue invalide {p} : {e}"));
        }
    }

    #[test]
    fn detect_scheduled_tasks_evaluates_states_correctly() {
        let tweak = catalog()
            .into_iter()
            .find(|t| t.id == "feedback_tasks")
            .expect("feedback_tasks present");

        let mut map = HashMap::new();
        // Absent de la table -> Unknown
        assert_eq!(detect(&tweak, &map), TweakState::Unknown);

        // Une tache Disabled + une Absent -> Disabled
        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Disabled,
        );
        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload".to_string(),
            TaskStatus::Absent,
        );
        assert_eq!(detect(&tweak, &map), TweakState::Disabled);

        // Si l'une est Enabled -> Enabled
        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Enabled,
        );
        assert_eq!(detect(&tweak, &map), TweakState::Enabled);
    }

    fn fake_backup_for(tweak: &Tweak) -> TweakBackup {
        let ops = match &tweak.action {
            Action::Registry(reg_ops) => reg_ops
                .iter()
                .map(|op| OpBackup::Registry {
                    hive: op.hive,
                    subkey: op.subkey.to_string(),
                    name: op.name.to_string(),
                    existed: false,
                    previous: None,
                })
                .collect(),
            Action::ScheduledTasks(paths) => paths
                .iter()
                .map(|p| OpBackup::Task {
                    path: (*p).to_string(),
                    was_enabled: true,
                })
                .collect(),
        };
        TweakBackup {
            tweak_id: tweak.id.to_string(),
            ops,
        }
    }

    #[test]
    fn apply_batch_rolls_back_previous_tweaks_and_partial_multi_op_in_lifo_order() {
        let cat = catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t2 = cat.iter().find(|t| t.id == "activity_history").unwrap();
        let t3 = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let b1 = fake_backup_for(t1);
        let b2 = fake_backup_for(t2);
        let b3 = fake_backup_for(t3);

        let mut written = Vec::new();
        let mut rolled_back = Vec::new();

        let outcome = apply_batch_with(
            &[(t1, &b1), (t2, &b2), (t3, &b3)],
            |op| {
                if op.name == "UploadUserActivities" {
                    bail!("acces refuse simule");
                }
                written.push(op.name);
                Ok(())
            },
            |_| Ok(()),
            |op| {
                rolled_back.push(op.label());
                Ok(())
            },
        );

        assert_eq!(written, vec!["AllowTelemetry", "PublishUserActivities"]);
        assert_eq!(rolled_back.len(), 2);
        assert!(rolled_back[0].ends_with("PublishUserActivities"));
        assert!(rolled_back[1].ends_with("AllowTelemetry"));
        assert_eq!(
            outcome,
            BatchApplyOutcome::FailedAndRolledBack {
                failed_tweak_id: "activity_history".to_string(),
                error: "acces refuse simule".to_string(),
                rollback: RollbackReport {
                    restored_ops: 2,
                    failed_ops: Vec::new(),
                },
            }
        );
    }

    #[test]
    fn apply_batch_reports_partial_rollback_failures_without_aborting_cleanup() {
        let cat = catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t2 = cat.iter().find(|t| t.id == "activity_history").unwrap();
        let b1 = fake_backup_for(t1);
        let b2 = fake_backup_for(t2);

        let outcome = apply_batch_with(
            &[(t1, &b1), (t2, &b2)],
            |op| {
                if op.name == "UploadUserActivities" {
                    bail!("echec applique");
                }
                Ok(())
            },
            |_| Ok(()),
            |op| {
                if op.label().ends_with("PublishUserActivities") {
                    bail!("echec rollback");
                }
                Ok(())
            },
        );

        match outcome {
            BatchApplyOutcome::FailedAndRolledBack { rollback, .. } => {
                assert_eq!(rollback.restored_ops, 1);
                assert_eq!(rollback.failed_ops.len(), 1);
                assert!(rollback.failed_ops[0].contains("PublishUserActivities"));
            }
            other => panic!("resultat inattendu : {other:?}"),
        }
    }

    #[test]
    fn apply_batch_all_applied_aggregates_reboot_flag() {
        let cat = catalog();
        let t1 = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let t2 = cat.iter().find(|t| t.id == "diagtrack_service").unwrap();
        let b1 = fake_backup_for(t1);
        let b2 = fake_backup_for(t2);

        let outcome = apply_batch_with(&[(t1, &b1), (t2, &b2)], |_| Ok(()), |_| Ok(()), |_| Ok(()));

        assert_eq!(
            outcome,
            BatchApplyOutcome::AllApplied {
                count: 2,
                requires_reboot: true,
            }
        );
    }
}
