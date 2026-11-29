//! Creation et cloture natives de points de restauration systeme Windows
//! via `SRSetRestorePointW`, sans jamais modifier `SystemRestoreCreationFrequency`.

use crate::platform::win::com::ComGuard;
use crate::ports::{RestorePointProvider, RpOutcome};
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Once;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_SERVICE_DISABLED, ERROR_SUCCESS, RPC_E_TOO_LATE,
};
use windows::Win32::System::Com::{
    CoInitializeSecurity, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Restore::{
    SRSetRestorePointW, BEGIN_SYSTEM_CHANGE, CANCELLED_OPERATION, END_SYSTEM_CHANGE, MAX_DESC_W,
    MODIFY_SETTINGS, RESTOREPOINTINFOW, STATEMGRSTATUS,
};

static COM_SECURITY_INIT: Once = Once::new();

/// Implementation native Win32 du port `RestorePointProvider`.
pub struct WinRestorePoint {
    /// Memorise le dernier numero de sequence retourne dans ce processus afin de
    /// detecter le recyclage silencieux de la limite Windows de 24 h.
    last_seq: AtomicI64,
}

impl WinRestorePoint {
    pub fn new() -> Self {
        Self {
            last_seq: AtomicI64::new(0),
        }
    }
}

fn ensure_com_security() -> Result<()> {
    let mut init_err: Option<u32> = None;
    COM_SECURITY_INIT.call_once(|| {
        // SAFETY: initialisation globale standard de la securite COM avant SRSetRestorePointW.
        let res = unsafe {
            CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            )
        };
        if let Err(err) = res {
            if err.code() != RPC_E_TOO_LATE {
                init_err = Some(err.code().0 as u32);
            }
        }
    });
    if let Some(code) = init_err {
        bail!("échec de CoInitializeSecurity (HRESULT 0x{code:08X})");
    }
    Ok(())
}

fn fill_description(dest: &mut [u16; MAX_DESC_W as usize], text: &str) {
    dest.fill(0);
    let max_chars = (MAX_DESC_W as usize).saturating_sub(1);
    for (slot, unit) in dest.iter_mut().take(max_chars).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

impl RestorePointProvider for WinRestorePoint {
    fn begin(&self, description: &str) -> Result<RpOutcome> {
        let _com = ComGuard::init_mta()?;
        ensure_com_security()?;

        let mut sz_description = [0u16; MAX_DESC_W as usize];
        fill_description(&mut sz_description, description);
        let info = RESTOREPOINTINFOW {
            dwEventType: BEGIN_SYSTEM_CHANGE,
            dwRestorePtType: MODIFY_SETTINGS,
            llSequenceNumber: 0,
            szDescription: sz_description,
        };

        let mut status = STATEMGRSTATUS::default();
        // SAFETY: `info` et `status` sont des structures valides et initialisees.
        let ok = unsafe { SRSetRestorePointW(&info, &mut status) }.as_bool();
        if ok {
            let seq = status.llSequenceNumber;
            if seq == 0 {
                return Ok(RpOutcome::SkippedFrequency);
            }
            let prev = self.last_seq.swap(seq, Ordering::AcqRel);
            if prev != 0 && prev == seq {
                // Windows a recycle le numero de sequence du point deja cree dans les 24 h.
                return Ok(RpOutcome::SkippedFrequency);
            }
            return Ok(RpOutcome::Created { seq });
        }

        // Copie locale requise car `STATEMGRSTATUS` est `#[repr(packed(1))]`.
        let n_status = status.nStatus;
        if n_status == ERROR_SERVICE_DISABLED {
            Ok(RpOutcome::Disabled)
        } else if n_status == ERROR_ALREADY_EXISTS {
            Ok(RpOutcome::SkippedFrequency)
        } else {
            bail!(
                "échec d'ouverture du point de restauration système (code Win32 {})",
                n_status.0
            )
        }
    }

    fn end(&self, seq: i64, success: bool) -> Result<()> {
        let _com = ComGuard::init_mta()?;
        ensure_com_security()?;

        let info = RESTOREPOINTINFOW {
            dwEventType: END_SYSTEM_CHANGE,
            dwRestorePtType: if success {
                MODIFY_SETTINGS
            } else {
                CANCELLED_OPERATION
            },
            llSequenceNumber: seq,
            szDescription: [0u16; MAX_DESC_W as usize],
        };
        let mut status = STATEMGRSTATUS::default();
        // SAFETY: `info` et `status` sont des structures valides et initialisees.
        let ok = unsafe { SRSetRestorePointW(&info, &mut status) }.as_bool();
        let n_status = status.nStatus;
        if ok || n_status == ERROR_SUCCESS {
            Ok(())
        } else {
            bail!(
                "échec de clôture du point de restauration système (code Win32 {})",
                n_status.0
            )
        }
    }
}
