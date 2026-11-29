//! Controle natif des services Windows via le Service Control Manager (SCM).

use crate::catalog;
use crate::platform::win::handles::ScHandle;
use crate::ports::{ServiceController, ServiceStatus, StartType};
use anyhow::{bail, Context, Result};
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_NOT_ACTIVE, WIN32_ERROR,
};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, ControlService, OpenSCManagerW, OpenServiceW,
    QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatusEx, StartServiceW,
    ENUM_SERVICE_TYPE, QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO,
    SERVICE_AUTO_START, SERVICE_BOOT_START, SERVICE_CHANGE_CONFIG,
    SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONTROL_STOP, SERVICE_DELAYED_AUTO_START_INFO,
    SERVICE_DEMAND_START, SERVICE_DISABLED, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_START_TYPE, SERVICE_STATUS,
    SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_SYSTEM_START,
};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const STATE_TIMEOUT: Duration = Duration::from_secs(30);

/// Implementation native Win32 du port `ServiceController`.
pub struct WinServices;

fn to_wide(s: &str) -> Result<Vec<u16>> {
    if s.contains('\0') {
        bail!("caractère NUL interdit dans un nom de service");
    }
    Ok(s.encode_utf16().chain(std::iter::once(0u16)).collect())
}

fn is_win32_err(err: &windows::core::Error, code: WIN32_ERROR) -> bool {
    err.code() == HRESULT::from_win32(code.0)
}

fn open_scm() -> Result<ScHandle> {
    // SAFETY: parametres null autorises pour le SCM local avec SC_MANAGER_CONNECT.
    let raw = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
        .context("ouverture du Service Control Manager")?;
    ScHandle::from_raw(raw).context("handle SCM invalide")
}

fn open_service(scm: &ScHandle, name: &str, access: u32) -> Result<Option<ScHandle>> {
    catalog::validate_service_name(name)?;
    let wide = to_wide(name)?;
    // SAFETY: `scm.raw()` est valide et `wide` est nul-termine pour toute la duree de l'appel.
    match unsafe { OpenServiceW(scm.raw(), PCWSTR(wide.as_ptr()), access) } {
        Ok(raw) => Ok(ScHandle::from_raw(raw)),
        Err(err) if is_win32_err(&err, ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
        Err(err) => Err(anyhow::Error::new(err).context(format!("ouverture du service {name}"))),
    }
}

fn from_win_start(st: SERVICE_START_TYPE) -> Result<StartType> {
    match st {
        SERVICE_BOOT_START => Ok(StartType::Boot),
        SERVICE_SYSTEM_START => Ok(StartType::System),
        SERVICE_AUTO_START => Ok(StartType::Auto),
        SERVICE_DEMAND_START => Ok(StartType::Demand),
        SERVICE_DISABLED => Ok(StartType::Disabled),
        other => bail!("type de démarrage SCM inconnu ({})", other.0),
    }
}

fn to_win_start(st: StartType) -> SERVICE_START_TYPE {
    match st {
        StartType::Boot => SERVICE_BOOT_START,
        StartType::System => SERVICE_SYSTEM_START,
        StartType::Auto => SERVICE_AUTO_START,
        StartType::Demand => SERVICE_DEMAND_START,
        StartType::Disabled => SERVICE_DISABLED,
    }
}

fn query_start_type(svc: &ScHandle, name: &str) -> Result<StartType> {
    let mut needed = 0u32;
    // SAFETY: premiere passe de dimensionnement avec buffer None et taille 0.
    let probe = unsafe { QueryServiceConfigW(svc.raw(), None, 0, &mut needed) };
    if let Err(err) = probe {
        if !is_win32_err(&err, ERROR_INSUFFICIENT_BUFFER) {
            return Err(
                anyhow::Error::new(err).context(format!("dimensionnement config service {name}"))
            );
        }
    }
    let min_bytes = size_of::<QUERY_SERVICE_CONFIGW>();
    let byte_len = (needed as usize).max(min_bytes);
    // Allocation en u64 pour garantir l'alignement 8 octets de QUERY_SERVICE_CONFIGW.
    let mut buf = vec![0u64; byte_len.div_ceil(size_of::<u64>())];
    let buf_bytes = (buf.len() * size_of::<u64>()) as u32;
    let ptr = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();

    // SAFETY: `ptr` pointe vers un tampon aligne de `buf_bytes` octets au moins.
    unsafe { QueryServiceConfigW(svc.raw(), Some(ptr), buf_bytes, &mut needed) }
        .with_context(|| format!("lecture de la configuration du service {name}"))?;
    // SAFETY: `QueryServiceConfigW` a reussi et rempli la structure en debut de tampon.
    let start_type = unsafe { (*ptr).dwStartType };
    from_win_start(start_type)
}

fn query_delayed_auto(svc: &ScHandle) -> bool {
    let mut info = SERVICE_DELAYED_AUTO_START_INFO::default();
    let mut needed = 0u32;
    // SAFETY: tranche de taille exacte de `SERVICE_DELAYED_AUTO_START_INFO`.
    let slice = unsafe {
        std::slice::from_raw_parts_mut(
            (&mut info as *mut SERVICE_DELAYED_AUTO_START_INFO).cast::<u8>(),
            size_of::<SERVICE_DELAYED_AUTO_START_INFO>(),
        )
    };
    // SAFETY: appel valide avec buffer dimensionne pour SERVICE_CONFIG_DELAYED_AUTO_START_INFO.
    let res = unsafe {
        QueryServiceConfig2W(
            svc.raw(),
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some(slice),
            &mut needed,
        )
    };
    res.is_ok() && info.fDelayedAutostart.as_bool()
}

fn query_status_process(svc: &ScHandle, name: &str) -> Result<SERVICE_STATUS_PROCESS> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0u32;
    // SAFETY: tranche d'octets pointant sur la structure locale `status`.
    let slice = unsafe {
        std::slice::from_raw_parts_mut(
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast::<u8>(),
            size_of::<SERVICE_STATUS_PROCESS>(),
        )
    };
    // SAFETY: `svc.raw()` est valide et `slice` a la taille exacte de `SERVICE_STATUS_PROCESS`.
    unsafe { QueryServiceStatusEx(svc.raw(), SC_STATUS_PROCESS_INFO, Some(slice), &mut needed) }
        .with_context(|| format!("lecture de l'état du service {name}"))?;
    Ok(status)
}

impl ServiceController for WinServices {
    fn query(&self, name: &str) -> Result<ServiceStatus> {
        let scm = open_scm()?;
        let Some(svc) = open_service(&scm, name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)?
        else {
            return Ok(ServiceStatus::Absent);
        };
        let start = query_start_type(&svc, name)?;
        let delayed_auto = if start == StartType::Auto {
            query_delayed_auto(&svc)
        } else {
            false
        };
        let status = query_status_process(&svc, name)?;
        let running = status.dwCurrentState != SERVICE_STOPPED;
        Ok(ServiceStatus::Present {
            start,
            delayed_auto,
            running,
        })
    }

    fn set_start_type(&self, name: &str, start: StartType, delayed_auto: bool) -> Result<()> {
        if matches!(start, StartType::Boot | StartType::System) {
            bail!("type de démarrage {start:?} refusé par sécurité pour le service {name}");
        }
        let scm = open_scm()?;
        let Some(svc) = open_service(&scm, name, SERVICE_CHANGE_CONFIG)? else {
            bail!("service introuvable : {name}");
        };
        // SAFETY: seuls le type de demarrage change ; les autres champs restent SERVICE_NO_CHANGE / NULL.
        unsafe {
            ChangeServiceConfigW(
                svc.raw(),
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                to_win_start(start),
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
        }
        .with_context(|| format!("modification du type de démarrage de {name}"))?;

        if start == StartType::Auto {
            let info = SERVICE_DELAYED_AUTO_START_INFO {
                fDelayedAutostart: delayed_auto.into(),
            };
            // SAFETY: pointeur valide sur `SERVICE_DELAYED_AUTO_START_INFO` pour la duree de l'appel.
            unsafe {
                ChangeServiceConfig2W(
                    svc.raw(),
                    SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                    Some((&info as *const SERVICE_DELAYED_AUTO_START_INFO).cast::<c_void>()),
                )
            }
            .with_context(|| format!("configuration du démarrage différé de {name}"))?;
        }
        Ok(())
    }

    fn stop(&self, name: &str) -> Result<()> {
        let scm = open_scm()?;
        let Some(svc) = open_service(&scm, name, SERVICE_STOP | SERVICE_QUERY_STATUS)? else {
            return Ok(());
        };
        if query_status_process(&svc, name)?.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }

        let mut status = SERVICE_STATUS::default();
        // SAFETY: `svc.raw()` dispose du droit SERVICE_STOP.
        let ctrl = unsafe { ControlService(svc.raw(), SERVICE_CONTROL_STOP, &mut status) };
        if let Err(err) = ctrl {
            if is_win32_err(&err, ERROR_SERVICE_NOT_ACTIVE) {
                return Ok(());
            }
            return Err(anyhow::Error::new(err).context(format!("arrêt du service {name}")));
        }

        let deadline = Instant::now() + STATE_TIMEOUT;
        loop {
            if query_status_process(&svc, name)?.dwCurrentState == SERVICE_STOPPED {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("délai d'arrêt dépassé (30 s) pour le service {name}");
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    fn start(&self, name: &str) -> Result<()> {
        let scm = open_scm()?;
        let Some(svc) = open_service(&scm, name, SERVICE_START | SERVICE_QUERY_STATUS)? else {
            bail!("service introuvable : {name}");
        };

        // SAFETY: `svc.raw()` dispose du droit SERVICE_START et aucun argument n'est passe.
        let res = unsafe { StartServiceW(svc.raw(), None) };
        if let Err(err) = res {
            if is_win32_err(&err, ERROR_SERVICE_ALREADY_RUNNING) {
                return Ok(());
            }
            return Err(anyhow::Error::new(err).context(format!("démarrage du service {name}")));
        }

        let deadline = Instant::now() + STATE_TIMEOUT;
        loop {
            let state = query_status_process(&svc, name)?.dwCurrentState;
            if state == SERVICE_RUNNING {
                return Ok(());
            }
            if state == SERVICE_STOPPED {
                bail!("le service {name} s'est arrêté immédiatement après son démarrage");
            }
            if Instant::now() >= deadline {
                bail!("délai de démarrage dépassé (30 s) pour le service {name}");
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test manuel en lecture seule sur une machine / VM Windows 11.
    #[test]
    #[ignore = "requiert un environnement Windows reel"]
    fn windows_readonly_query_diagtrack_service() {
        let svc = WinServices;
        let status = svc.query("DiagTrack").expect("lecture SCM DiagTrack");
        match status {
            ServiceStatus::Absent | ServiceStatus::Present { .. } => {}
        }
    }
}
