//! Couche d'adaptation plateforme : implementation native Win32 sous Windows,
//! stub minimal hors Windows et mocks memoire pour les tests.

#[cfg(test)]
pub mod fake;
pub mod registry_codec;
#[cfg(not(windows))]
pub mod stub;
#[cfg(windows)]
pub mod win;

use crate::ports::Ports;

/// Construit les ports natifs de la plateforme courante.
#[cfg(windows)]
pub fn native_ports() -> Ports {
    win::native_ports()
}

/// Construit les ports stub hors Windows (pour permettre build et tests sur Linux).
#[cfg(not(windows))]
pub fn native_ports() -> Ports {
    stub::stub_ports()
}

/// Indique si le processus dispose des droits administrateur sur la machine.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    win::registry::is_elevated()
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}
