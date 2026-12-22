//! Detection pure de l'etat des reglages et de la version Windows via `Ports`.

use crate::catalog;
use crate::model::{Action, Hive, RegData, Tweak, TweakState, WindowsInfo};
use crate::ports::{Ports, RegistryStore, ServiceStatus, TaskStatus};
use std::collections::HashMap;

const CURRENT_VERSION_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

fn read_reg_string(reg: &dyn RegistryStore, name: &str) -> Option<String> {
    let val = reg.read(Hive::Hklm, CURRENT_VERSION_SUBKEY, name).ok()??;
    let raw = match val {
        RegData::Sz(s) | RegData::ExpandSz(s) => s,
        RegData::Dword(n) => n.to_string(),
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Lit en lecture seule l'edition, la version d'affichage et le numero de build
/// depuis `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`.
pub fn detect_windows_info(reg: &dyn RegistryStore) -> WindowsInfo {
    let edition_id = read_reg_string(reg, "EditionID");
    let display_version = read_reg_string(reg, "DisplayVersion");
    let build_number =
        read_reg_string(reg, "CurrentBuildNumber").and_then(|s| s.parse::<u32>().ok());
    WindowsInfo {
        edition_id,
        display_version,
        build_number,
    }
}

/// Evalue l'etat de tous les reglages du catalogue en tenant compte de la build
/// Windows detectee et en chargeant les taches planifiees en un seul appel groupe.
pub fn detect_all(ports: &Ports, tweaks: &[Tweak], build: Option<u32>) -> Vec<TweakState> {
    let task_paths = catalog::all_task_paths(tweaks);
    let task_states = if task_paths.is_empty() {
        HashMap::new()
    } else {
        ports.tasks.statuses(&task_paths).unwrap_or_default()
    };
    let user_settings_allowed = ports.identity.profile_match().allows_user_settings();
    tweaks
        .iter()
        .map(|t| {
            if t.is_applicable(build) && t.is_user_scoped() && !user_settings_allowed {
                // La valeur lue serait celle du mauvais profil : ne pas l'afficher.
                TweakState::OtherProfile
            } else {
                detect_one(ports, t, &task_states, build)
            }
        })
        .collect()
}

/// Determine si un reglage est non applicable, desactive, partiel, actif ou illisible.
pub fn detect_one(
    ports: &Ports,
    tweak: &Tweak,
    task_states: &HashMap<String, TaskStatus>,
    build: Option<u32>,
) -> TweakState {
    if !tweak.is_applicable(build) {
        return TweakState::NotApplicable;
    }
    match &tweak.action {
        Action::Registry(ops) => {
            let mut matched = 0usize;
            let mut unmatched = 0usize;
            for op in ops {
                match ports.reg.read(op.hive, op.subkey, op.name) {
                    Ok(Some(cur)) if cur == op.disable => matched += 1,
                    Ok(_) => unmatched += 1,
                    Err(_) => return TweakState::Unknown,
                }
            }
            if unmatched == 0 {
                TweakState::Disabled
            } else if matched > 0 {
                TweakState::Partial
            } else {
                TweakState::Enabled
            }
        }
        Action::ScheduledTasks(paths) => {
            let mut disabled_present = 0usize;
            let mut enabled_present = 0usize;
            for p in paths {
                match task_states.get(*p).copied().unwrap_or(TaskStatus::Unknown) {
                    TaskStatus::Disabled => disabled_present += 1,
                    TaskStatus::Absent => {}
                    TaskStatus::Enabled => enabled_present += 1,
                    TaskStatus::Unknown => return TweakState::Unknown,
                }
            }
            if enabled_present == 0 {
                TweakState::Disabled
            } else if disabled_present > 0 {
                TweakState::Partial
            } else {
                TweakState::Enabled
            }
        }
        Action::Services(ops) => {
            let mut off_present = 0usize;
            let mut on_present = 0usize;
            for op in ops {
                match ports.svc.query(op.name) {
                    Ok(ServiceStatus::Absent) => {}
                    Ok(ServiceStatus::Present { start, running, .. }) => {
                        // Un service n'est considere Disabled que s'il est configure
                        // au type cible (Disabled) ET arrete.
                        if start == op.disable && !running {
                            off_present += 1;
                        } else {
                            on_present += 1;
                        }
                    }
                    Err(_) => return TweakState::Unknown,
                }
            }
            if on_present == 0 {
                TweakState::Disabled
            } else if off_present > 0 {
                TweakState::Partial
            } else {
                TweakState::Enabled
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Hive, RegData};
    use crate::platform::fake::{FakePorts, FakeRegistry};
    use crate::ports::{ProfileMatch, StartType};

    fn set_win_ver(reg: &FakeRegistry, edition: &str, display: &str, build: &str) {
        reg.set(
            Hive::Hklm,
            CURRENT_VERSION_SUBKEY,
            "EditionID",
            RegData::Sz(edition.to_string()),
        );
        reg.set(
            Hive::Hklm,
            CURRENT_VERSION_SUBKEY,
            "DisplayVersion",
            RegData::Sz(display.to_string()),
        );
        reg.set(
            Hive::Hklm,
            CURRENT_VERSION_SUBKEY,
            "CurrentBuildNumber",
            RegData::Sz(build.to_string()),
        );
    }

    #[test]
    fn detect_windows_info_reads_editions_builds_and_missing_keys() {
        let reg = FakeRegistry::default();
        // Cles absentes
        let empty_info = detect_windows_info(&reg);
        assert_eq!(empty_info, WindowsInfo::default());
        assert!(!empty_info.allow_telemetry_zero_supported());
        assert_eq!(empty_info.summary_label(), "Édition Windows non détectée");

        // Pro 24H2 build 26100
        set_win_ver(&reg, "Professional", "24H2", "26100");
        let pro = detect_windows_info(&reg);
        assert_eq!(pro.edition_id.as_deref(), Some("Professional"));
        assert_eq!(pro.display_version.as_deref(), Some("24H2"));
        assert_eq!(pro.build_number, Some(26100));
        assert!(!pro.allow_telemetry_zero_supported());
        assert_eq!(
            pro.summary_label(),
            "Windows 11 Professional 24H2 (build 26100)"
        );
        assert!(pro.telemetry_banner_message().contains("niveau 1 (Requis)"));

        // Enterprise 23H2 build 22631
        set_win_ver(&reg, "Enterprise", "23H2", "22631");
        let ent = detect_windows_info(&reg);
        assert_eq!(ent.build_number, Some(22631));
        assert!(ent.allow_telemetry_zero_supported());
        assert_eq!(
            ent.summary_label(),
            "Windows 11 Enterprise 23H2 (build 22631)"
        );
        assert!(ent
            .telemetry_banner_message()
            .contains("Windows Update for Business"));

        // Famille (Core) 25H2 build 26200
        set_win_ver(&reg, "Core", "25H2", "26200");
        let home = detect_windows_info(&reg);
        assert_eq!(home.build_number, Some(26200));
        assert!(!home.allow_telemetry_zero_supported());
        assert_eq!(home.summary_label(), "Windows 11 Core 25H2 (build 26200)");

        // Variantes supportees (Education, IoTEnterpriseS, Server*) et non supportees
        for supported in [
            "EnterpriseS",
            "EnterpriseEval",
            "Education",
            "IoTEnterprise",
            "IoTEnterpriseS",
            "ServerDatacenter",
        ] {
            let info = WindowsInfo {
                edition_id: Some(supported.to_string()),
                ..WindowsInfo::default()
            };
            assert!(
                info.allow_telemetry_zero_supported(),
                "{supported} devrait supporter AllowTelemetry = 0"
            );
        }
        for unsupported in ["CoreSingleLanguage", "ProfessionalWorkstation"] {
            let info = WindowsInfo {
                edition_id: Some(unsupported.to_string()),
                ..WindowsInfo::default()
            };
            assert!(
                !info.allow_telemetry_zero_supported(),
                "{unsupported} ne devrait pas supporter AllowTelemetry = 0"
            );
        }
    }

    #[test]
    fn detect_build_applicability_for_copilot_recall_and_click_to_do() {
        let cat = catalog::catalog();
        let copilot = cat.iter().find(|t| t.id == "copilot_policy").unwrap();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();
        let click = cat.iter().find(|t| t.id == "click_to_do").unwrap();
        let fake = FakePorts::new();
        let empty = HashMap::new();

        // Build 22631 (23H2) : copilot applicable, recall/click_to_do NotApplicable
        assert_eq!(
            detect_one(&fake.ports(), copilot, &empty, Some(22631)),
            TweakState::Enabled
        );
        assert_eq!(
            detect_one(&fake.ports(), recall, &empty, Some(22631)),
            TweakState::NotApplicable
        );
        assert_eq!(
            detect_one(&fake.ports(), click, &empty, Some(22631)),
            TweakState::NotApplicable
        );

        // Builds 26100 (24H2), 26200 (25H2) et 26300 (26H2) : copilot NotApplicable, recall/click_to_do applicables
        for build in [26100, 26200, 26300] {
            assert_eq!(
                detect_one(&fake.ports(), copilot, &empty, Some(build)),
                TweakState::NotApplicable
            );
            assert_eq!(
                detect_one(&fake.ports(), recall, &empty, Some(build)),
                TweakState::Enabled
            );
            assert_eq!(
                detect_one(&fake.ports(), click, &empty, Some(build)),
                TweakState::Enabled
            );
        }

        // Build inconnue (None) : applicable par defaut
        assert_eq!(
            detect_one(&fake.ports(), copilot, &empty, None),
            TweakState::Enabled
        );
        assert_eq!(
            detect_one(&fake.ports(), recall, &empty, None),
            TweakState::Enabled
        );
    }

    #[test]
    fn detect_registry_evaluates_disabled_partial_enabled_and_unknown() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "allow_telemetry")
            .expect("allow_telemetry");
        let edge = cat
            .iter()
            .find(|t| t.id == "edge_telemetry")
            .expect("edge_telemetry");
        let fake = FakePorts::new();
        let empty = HashMap::new();

        // Valeur absente -> Enabled
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, Some(26100)),
            TweakState::Enabled
        );

        // Valeur attendue -> Disabled
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            "AllowTelemetry",
            RegData::Dword(0),
        );
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, Some(26100)),
            TweakState::Disabled
        );

        // Multi-op partiellement applique -> Partial
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Edge",
            "PersonalizationReportingEnabled",
            RegData::Dword(0),
        );
        assert_eq!(
            detect_one(&fake.ports(), edge, &empty, Some(26100)),
            TweakState::Partial
        );
        fake.reg.set(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Edge",
            "UserFeedbackAllowed",
            RegData::Dword(0),
        );
        assert_eq!(
            detect_one(&fake.ports(), edge, &empty, Some(26100)),
            TweakState::Disabled
        );

        // Erreur de lecture -> Unknown
        fake.reg.fail_read_on("AllowTelemetry");
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, Some(26100)),
            TweakState::Unknown
        );
    }

    #[test]
    fn security_detect_all_never_reports_values_read_from_another_profile() {
        let cat = catalog::catalog();
        for profile in [ProfileMatch::Different, ProfileMatch::Unknown] {
            let fake = FakePorts::new();
            fake.identity.set(profile);
            // Valeur deja posee dans le mauvais profil : ne doit pas etre lue comme "desactive".
            fake.reg.set(
                Hive::Hkcu,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                "Enabled",
                RegData::Dword(0),
            );
            let states = detect_all(&fake.ports(), &cat, Some(26300));
            for (tweak, state) in cat.iter().zip(states) {
                let expected_blocked = tweak.is_user_scoped() && tweak.is_applicable(Some(26300));
                assert_eq!(
                    state == TweakState::OtherProfile,
                    expected_blocked,
                    "{} : {state:?}",
                    tweak.id
                );
            }
        }
    }

    #[test]
    fn detect_services_requires_disabled_and_stopped_or_absent() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "diagtrack_service")
            .expect("diagtrack_service");
        let fake = FakePorts::new();
        let empty = HashMap::new();

        // Absent -> Disabled
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, None),
            TweakState::Disabled
        );

        // Disabled mais encore en cours d'execution -> Enabled
        fake.svc
            .set_service("DiagTrack", StartType::Disabled, false, true);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, None),
            TweakState::Enabled
        );

        // Disabled et arrete -> Disabled
        fake.svc
            .set_service("DiagTrack", StartType::Disabled, false, false);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, None),
            TweakState::Disabled
        );

        // Auto et arrete -> Enabled
        fake.svc
            .set_service("DiagTrack", StartType::Auto, false, false);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, None),
            TweakState::Enabled
        );

        // Erreur de lecture SCM -> Unknown
        fake.svc.fail_query_on("DiagTrack");
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty, None),
            TweakState::Unknown
        );
    }

    #[test]
    fn detect_tasks_handles_disabled_partial_absent_enabled_and_unknown() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "feedback_tasks")
            .expect("feedback_tasks");
        let fake = FakePorts::new();

        let mut map = HashMap::new();
        assert_eq!(
            detect_one(&fake.ports(), tweak, &map, None),
            TweakState::Unknown
        );

        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Disabled,
        );
        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload".to_string(),
            TaskStatus::Absent,
        );
        assert_eq!(
            detect_one(&fake.ports(), tweak, &map, None),
            TweakState::Disabled
        );

        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Enabled,
        );
        assert_eq!(
            detect_one(&fake.ports(), tweak, &map, None),
            TweakState::Enabled
        );

        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload".to_string(),
            TaskStatus::Disabled,
        );
        assert_eq!(
            detect_one(&fake.ports(), tweak, &map, None),
            TweakState::Partial
        );
    }
}
