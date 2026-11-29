//! Enveloppes RAII pour les handles Win32 du Service Control Manager.

use windows::Win32::System::Services::{CloseServiceHandle, SC_HANDLE};

/// Garde RAII fermant automatiquement un `SC_HANDLE` a sa sortie de portee.
pub struct ScHandle(SC_HANDLE);

impl ScHandle {
    pub fn from_raw(raw: SC_HANDLE) -> Option<Self> {
        if raw.is_invalid() {
            None
        } else {
            Some(Self(raw))
        }
    }

    pub fn raw(&self) -> SC_HANDLE {
        self.0
    }
}

impl Drop for ScHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: handle valide possede exclusivement par ce garde RAII.
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }
}
