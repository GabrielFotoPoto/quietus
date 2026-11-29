//! Acces natif au Planificateur de taches Windows via COM (Task Scheduler 2.0).

use crate::catalog;
use crate::platform::win::com::ComGuard;
use crate::ports::{TaskScheduler, TaskStatus};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use windows::core::{BSTR, HRESULT};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, E_ACCESSDENIED, VARIANT_BOOL,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::{
    ITaskFolder, ITaskService, TaskScheduler as TaskSchedulerClsid, TASK_STATE_DISABLED,
    TASK_STATE_QUEUED, TASK_STATE_READY, TASK_STATE_RUNNING,
};
use windows::Win32::System::Variant::VARIANT;

/// Implementation native COM du port `TaskScheduler`.
pub struct WinTaskScheduler;

fn is_not_found_hr(hr: HRESULT) -> bool {
    hr == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
        || hr == HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0)
}

fn connect_service() -> Result<ITaskService> {
    // SAFETY: COM MTA est initialise par l'appelant via `ComGuard`.
    let service: ITaskService =
        unsafe { CoCreateInstance(&TaskSchedulerClsid, None, CLSCTX_INPROC_SERVER) }
            .context("instanciation de ITaskService")?;
    let empty = VARIANT::default();
    // SAFETY: connexion locale avec identifiants par defaut (VARIANT vides).
    unsafe { service.Connect(&empty, &empty, &empty, &empty) }
        .context("connexion au Planificateur de tâches")?;
    Ok(service)
}

impl TaskScheduler for WinTaskScheduler {
    fn statuses(&self, paths: &[&str]) -> Result<HashMap<String, TaskStatus>> {
        let mut out = HashMap::new();
        if paths.is_empty() {
            return Ok(out);
        }
        let _com = ComGuard::init_mta()?;
        let service = connect_service()?;
        let mut folders: HashMap<&str, Option<ITaskFolder>> = HashMap::new();

        for &path in paths {
            if catalog::validate_task_path(path).is_err() {
                out.insert(path.to_string(), TaskStatus::Unknown);
                continue;
            }
            let (folder_path, name) = catalog::split_task_path(path);

            let folder_entry = if let Some(cached) = folders.get(folder_path) {
                cached.clone()
            } else {
                let bstr_folder = BSTR::from(folder_path);
                // SAFETY: `service` est connecte et `bstr_folder` est valide.
                let opened = match unsafe { service.GetFolder(&bstr_folder) } {
                    Ok(f) => Some(f),
                    Err(err) if is_not_found_hr(err.code()) => None,
                    Err(_) => {
                        out.insert(path.to_string(), TaskStatus::Unknown);
                        continue;
                    }
                };
                folders.insert(folder_path, opened.clone());
                opened
            };

            let Some(folder) = folder_entry else {
                out.insert(path.to_string(), TaskStatus::Absent);
                continue;
            };

            let bstr_name = BSTR::from(name);
            // SAFETY: `folder` est un `ITaskFolder` valide.
            let task = match unsafe { folder.GetTask(&bstr_name) } {
                Ok(t) => t,
                Err(err) if is_not_found_hr(err.code()) => {
                    out.insert(path.to_string(), TaskStatus::Absent);
                    continue;
                }
                Err(_) => {
                    out.insert(path.to_string(), TaskStatus::Unknown);
                    continue;
                }
            };

            // SAFETY: `task` est un `IRegisteredTask` valide.
            let status = match unsafe { task.State() } {
                Ok(TASK_STATE_DISABLED) => TaskStatus::Disabled,
                Ok(TASK_STATE_READY | TASK_STATE_RUNNING | TASK_STATE_QUEUED) => {
                    TaskStatus::Enabled
                }
                _ => TaskStatus::Unknown,
            };
            out.insert(path.to_string(), status);
        }

        Ok(out)
    }

    fn set_enabled(&self, path: &str, enabled: bool) -> Result<()> {
        catalog::validate_task_path(path)?;
        let _com = ComGuard::init_mta()?;
        let service = connect_service()?;
        let (folder_path, name) = catalog::split_task_path(path);

        let bstr_folder = BSTR::from(folder_path);
        // SAFETY: `service` est connecte.
        let folder = match unsafe { service.GetFolder(&bstr_folder) } {
            Ok(f) => f,
            Err(err) if is_not_found_hr(err.code()) => return Ok(()),
            Err(err) => {
                return Err(
                    anyhow::Error::new(err).context(format!("ouverture du dossier {folder_path}"))
                );
            }
        };

        let bstr_name = BSTR::from(name);
        // SAFETY: `folder` est valide.
        let task = match unsafe { folder.GetTask(&bstr_name) } {
            Ok(t) => t,
            Err(err) if is_not_found_hr(err.code()) => return Ok(()),
            Err(err) => {
                return Err(anyhow::Error::new(err).context(format!("lecture de la tâche {path}")));
            }
        };

        // SAFETY: `task` est un `IRegisteredTask` valide.
        match unsafe { task.SetEnabled(VARIANT_BOOL::from(enabled)) } {
            Ok(()) => Ok(()),
            Err(err) if err.code() == E_ACCESSDENIED => {
                bail!("accès refusé par Windows pour modifier la tâche {path}")
            }
            Err(err) => Err(anyhow::Error::new(err).context(format!(
                "échec de {} de la tâche {path}",
                if enabled {
                    "réactivation"
                } else {
                    "désactivation"
                }
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test manuel en lecture seule sur une machine / VM Windows 11.
    #[test]
    #[ignore = "requiert un environnement Windows reel"]
    fn windows_readonly_query_catalog_tasks() {
        let cat = catalog::catalog();
        let paths = catalog::all_task_paths(&cat);
        let scheduler = WinTaskScheduler;
        let map = scheduler
            .statuses(&paths)
            .expect("lecture COM Task Scheduler");
        assert_eq!(map.len(), paths.len());
    }
}
