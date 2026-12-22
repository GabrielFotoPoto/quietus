//! Adaptateurs Win32 natifs (sans shell externe) :
//! registre (`winreg`), SCM (`Services`), Planificateur de taches 2.0 (COM),
//! et points de restauration (`SRSetRestorePointW`).

pub mod com;
pub mod handles;
pub mod identity;
pub mod registry;
pub mod restore_point;
pub mod scm;
pub mod task_scheduler;

use crate::ports::Ports;
use std::sync::Arc;

pub fn native_ports() -> Ports {
    Ports {
        reg: Arc::new(registry::WinRegistry),
        svc: Arc::new(scm::WinServices),
        tasks: Arc::new(task_scheduler::WinTaskScheduler),
        rp: Arc::new(restore_point::WinRestorePoint::new()),
        identity: Arc::new(identity::WinSessionIdentity),
    }
}
