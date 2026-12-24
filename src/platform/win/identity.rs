//! Compare le compte qui execute Quietus a celui du bureau Windows ouvert (`explorer.exe`),
//! pour ne jamais lire ni ecrire `HKEY_CURRENT_USER` dans le mauvais profil.

use crate::ports::{ProfileMatch, SessionIdentity};
use windows::Win32::Security::{GetLengthSid, IsValidSid, PSID};
use windows::Win32::System::RemoteDesktop::{
    WTSEnumerateProcessesW, WTSFreeMemory, WTS_PROCESS_INFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

/// Implementation Windows du port `SessionIdentity`.
pub struct WinSessionIdentity;

impl SessionIdentity for WinSessionIdentity {
    fn profile_match(&self) -> ProfileMatch {
        let Some(desktop_pid) = desktop_process_id() else {
            return ProfileMatch::Unknown;
        };
        let Some(processes) = ProcessList::enumerate() else {
            return ProfileMatch::Unknown;
        };
        let process = processes.owner_sid(std::process::id());
        let desktop = processes.owner_sid(desktop_pid);
        ProfileMatch::from_sids(process.as_deref(), desktop.as_deref())
    }
}

/// Identifiant du processus proprietaire du bureau (`None` si l'Explorateur est arrete).
fn desktop_process_id() -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: appels sans precondition ; un HWND nul laisse `pid` a 0.
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return None;
        }
        GetWindowThreadProcessId(shell, Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

/// Garde RAII de la liste de processus allouee par `WTSEnumerateProcessesW`.
struct ProcessList {
    first: *mut WTS_PROCESS_INFOW,
    count: usize,
}

impl ProcessList {
    fn enumerate() -> Option<Self> {
        let mut first = std::ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: pointeurs de sortie valides ; `None` designe le serveur local.
        unsafe { WTSEnumerateProcessesW(None, 0, 1, &mut first, &mut count) }.ok()?;
        if first.is_null() {
            return None;
        }
        Some(Self {
            first,
            count: count as usize,
        })
    }

    /// Copie du SID proprietaire d'un processus (`None` si absent ou illisible).
    fn owner_sid(&self, pid: u32) -> Option<Vec<u8>> {
        // SAFETY: `first` pointe sur `count` elements valides jusqu'au `Drop`.
        let processes = unsafe { std::slice::from_raw_parts(self.first, self.count) };
        let sid = processes.iter().find(|p| p.ProcessId == pid)?.pUserSid;
        copy_sid(sid)
    }
}

impl Drop for ProcessList {
    fn drop(&mut self) {
        // SAFETY: memoire allouee par `WTSEnumerateProcessesW`, liberee une seule fois.
        unsafe { WTSFreeMemory(self.first.cast()) };
    }
}

fn copy_sid(sid: PSID) -> Option<Vec<u8>> {
    if sid.is_invalid() {
        return None;
    }
    // SAFETY: SID non nul, valide par `IsValidSid` avant lecture de `GetLengthSid` octets.
    unsafe {
        if !IsValidSid(sid).as_bool() {
            return None;
        }
        let len = GetLengthSid(sid) as usize;
        Some(std::slice::from_raw_parts(sid.0.cast::<u8>(), len).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_has_a_readable_owner_sid() {
        let processes = ProcessList::enumerate().expect("liste des processus");
        assert!(processes.owner_sid(std::process::id()).is_some());
    }

    /// A lancer a la main depuis une session de bureau : sans objet sur un serveur de CI.
    #[test]
    #[ignore = "necessite un bureau Windows ouvert"]
    fn desktop_session_without_elevation_is_the_same_profile() {
        assert_eq!(WinSessionIdentity.profile_match(), ProfileMatch::Same);
    }
}
