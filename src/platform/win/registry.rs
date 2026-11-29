//! Acces natif au registre Windows via `winreg`, preservant `REG_EXPAND_SZ`
//! et propageant toute erreur autre que `NotFound`.

use crate::model::{Hive, RegData};
use crate::platform::registry_codec::{decode_dword_bytes, encode_utf16_nul, handle_not_found};
use crate::ports::RegistryStore;
use anyhow::{bail, Context, Result};
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue};

/// Implementation Windows du port `RegistryStore`.
pub struct WinRegistry;

/// Verifie les droits administrateur en tentant d'ouvrir en ecriture une cle machine.
pub fn is_elevated() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft", KEY_SET_VALUE)
        .is_ok()
}

fn root(hive: Hive) -> RegKey {
    match hive {
        Hive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
    }
}

impl RegistryStore for WinRegistry {
    fn read(&self, hive: Hive, subkey: &str, name: &str) -> Result<Option<RegData>> {
        let Some(key) = handle_not_found(root(hive).open_subkey(subkey), || {
            format!("ouverture de la cle {subkey}")
        })?
        else {
            return Ok(None);
        };
        let Some(v) = handle_not_found(key.get_raw_value(name), || {
            format!("lecture de la valeur {subkey}\\{name}")
        })?
        else {
            return Ok(None);
        };
        match v.vtype {
            REG_DWORD => {
                let n = decode_dword_bytes(&v.bytes, name)?;
                Ok(Some(RegData::Dword(n)))
            }
            REG_SZ => {
                let s = String::from_reg_value(&v)
                    .with_context(|| format!("lecture SZ {subkey}\\{name}"))?;
                Ok(Some(RegData::Sz(s)))
            }
            REG_EXPAND_SZ => {
                let s = String::from_reg_value(&v)
                    .with_context(|| format!("lecture EXPAND_SZ {subkey}\\{name}"))?;
                Ok(Some(RegData::ExpandSz(s)))
            }
            other => {
                bail!("type de valeur registre non supporte ({other:?}) pour {subkey}\\{name}")
            }
        }
    }

    fn write(&self, hive: Hive, subkey: &str, name: &str, data: &RegData) -> Result<()> {
        let (key, _) = root(hive)
            .create_subkey(subkey)
            .with_context(|| format!("creation/ouverture de la cle {subkey}"))?;
        match data {
            RegData::Dword(n) => key
                .set_value(name, n)
                .with_context(|| format!("ecriture DWORD {name}"))?,
            RegData::Sz(s) => key
                .set_value(name, s)
                .with_context(|| format!("ecriture SZ {name}"))?,
            RegData::ExpandSz(s) => {
                let raw = RegValue {
                    bytes: encode_utf16_nul(s)?,
                    vtype: REG_EXPAND_SZ,
                };
                key.set_raw_value(name, &raw)
                    .with_context(|| format!("ecriture EXPAND_SZ {name}"))?;
            }
        }
        Ok(())
    }

    fn delete_value(&self, hive: Hive, subkey: &str, name: &str) -> Result<()> {
        let Some(key) = handle_not_found(
            root(hive).open_subkey_with_flags(subkey, KEY_SET_VALUE),
            || format!("ouverture en ecriture de la cle {subkey}"),
        )?
        else {
            return Ok(());
        };
        let _ = handle_not_found(key.delete_value(name), || {
            format!("suppression de la valeur {subkey}\\{name}")
        })?;
        Ok(())
    }
}
