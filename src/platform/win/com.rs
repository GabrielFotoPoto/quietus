//! Initialisation COM RAII en mode MTA pour le thread de travail uniquement
//! (ne jamais appeler sur le thread graphique `egui` qui opere en STA).

use anyhow::{bail, Result};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Garde RAII appairant `CoInitializeEx(COINIT_MULTITHREADED)` et `CoUninitialize`.
pub struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub fn init_mta() -> Result<Self> {
        // SAFETY: initialise l'appartement MTA sur le thread worker courant.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // COM deja initialise sur ce thread dans un autre mode :
            // ne pas appeler CoUninitialize pour ne pas desequilibrer le compteur.
            Ok(Self {
                should_uninit: false,
            })
        } else {
            bail!("échec d'initialisation COM (HRESULT 0x{:08X})", hr.0 as u32);
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: exactement appaire avec un `CoInitializeEx` ayant retourne S_OK ou S_FALSE.
            unsafe {
                CoUninitialize();
            }
        }
    }
}
