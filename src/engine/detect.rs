//! Detection pure de l'etat des reglages via `Ports` (registre, taches, services).

use crate::catalog;
use crate::model::{Action, Tweak, TweakState};
use crate::ports::{Ports, ServiceStatus, TaskStatus};
use std::collections::HashMap;

/// Evalue l'etat de tous les reglages du catalogue en chargeant les taches
/// planifiees en un seul appel groupe.
pub fn detect_all(ports: &Ports, tweaks: &[Tweak]) -> Vec<TweakState> {
    let task_paths = catalog::all_task_paths(tweaks);
    let task_states = if task_paths.is_empty() {
        HashMap::new()
    } else {
        ports.tasks.statuses(&task_paths).unwrap_or_default()
    };
    tweaks
        .iter()
        .map(|t| detect_one(ports, t, &task_states))
        .collect()
}

/// Determine si un reglage est deja desactive, actif ou illisible.
pub fn detect_one(
    ports: &Ports,
    tweak: &Tweak,
    task_states: &HashMap<String, TaskStatus>,
) -> TweakState {
    match &tweak.action {
        Action::Registry(ops) => {
            let mut all_match = true;
            for op in ops {
                match ports.reg.read(op.hive, op.subkey, op.name) {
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
        Action::Services(ops) => {
            let mut all_off = true;
            for op in ops {
                match ports.svc.query(op.name) {
                    Ok(ServiceStatus::Absent) => {}
                    Ok(ServiceStatus::Present { start, running, .. }) => {
                        // Un service n'est considere Disabled que s'il est configure
                        // au type cible (Disabled) ET arrete.
                        if start != op.disable || running {
                            all_off = false;
                        }
                    }
                    Err(_) => return TweakState::Unknown,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Hive, RegData};
    use crate::platform::fake::FakePorts;
    use crate::ports::StartType;

    #[test]
    fn detect_registry_evaluates_disabled_enabled_and_unknown() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "allow_telemetry")
            .expect("allow_telemetry");
        let fake = FakePorts::new();
        let empty = HashMap::new();

        // Valeur absente -> Enabled
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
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
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Disabled
        );

        // Erreur de lecture -> Unknown
        fake.reg.fail_read_on("AllowTelemetry");
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Unknown
        );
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
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Disabled
        );

        // Disabled mais encore en cours d'execution -> Enabled
        fake.svc
            .set_service("DiagTrack", StartType::Disabled, false, true);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Enabled
        );

        // Disabled et arrete -> Disabled
        fake.svc
            .set_service("DiagTrack", StartType::Disabled, false, false);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Disabled
        );

        // Auto et arrete -> Enabled
        fake.svc
            .set_service("DiagTrack", StartType::Auto, false, false);
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Enabled
        );

        // Erreur de lecture SCM -> Unknown
        fake.svc.fail_query_on("DiagTrack");
        assert_eq!(
            detect_one(&fake.ports(), tweak, &empty),
            TweakState::Unknown
        );
    }

    #[test]
    fn detect_tasks_handles_disabled_absent_enabled_and_unknown() {
        let cat = catalog::catalog();
        let tweak = cat
            .iter()
            .find(|t| t.id == "feedback_tasks")
            .expect("feedback_tasks");
        let fake = FakePorts::new();

        let mut map = HashMap::new();
        assert_eq!(detect_one(&fake.ports(), tweak, &map), TweakState::Unknown);

        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Disabled,
        );
        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload".to_string(),
            TaskStatus::Absent,
        );
        assert_eq!(detect_one(&fake.ports(), tweak, &map), TweakState::Disabled);

        map.insert(
            r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
            TaskStatus::Enabled,
        );
        assert_eq!(detect_one(&fake.ports(), tweak, &map), TweakState::Enabled);
    }
}
