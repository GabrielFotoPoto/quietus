//! Acces bas niveau au registre Windows, enveloppant la crate `winreg`.

use crate::model::{Hive, RegData};
#[cfg(windows)]
use anyhow::Context;
use anyhow::{bail, Result};
#[cfg(windows)]
use winreg::enums::*;
#[cfg(windows)]
use winreg::types::FromRegValue;
#[cfg(windows)]
use winreg::{RegKey, RegValue};

/// Verifie grossierement les droits administrateur en tentant d'ouvrir en ecriture
/// une cle machine. Sans admin, les reglages HKLM echoueront.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft", KEY_SET_VALUE)
        .is_ok()
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(windows)]
fn root(hive: Hive) -> RegKey {
    match hive {
        Hive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
    }
}

/// Convertit un resultat d'acces registre : seul `NotFound` renvoie `Ok(None)`.
/// Toute autre erreur (ex. `PermissionDenied`) est propagee avec contexte.
#[cfg(any(windows, test))]
fn handle_not_found<T>(
    res: std::io::Result<T>,
    context: impl FnOnce() -> String,
) -> Result<Option<T>> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::Error::new(e).context(context())),
    }
}

/// Decode un DWORD (4 octets little-endian) de facon stricte.
#[cfg(any(windows, test))]
pub fn decode_dword_bytes(bytes: &[u8], name: &str) -> Result<u32> {
    let arr: [u8; 4] = bytes.try_into().map_err(|_| {
        anyhow::anyhow!("taille DWORD invalide ({} octets) pour {name}", bytes.len())
    })?;
    Ok(u32::from_le_bytes(arr))
}

/// Encode une chaine UTF-8 en UTF-16LE terminee par NUL pour `REG_EXPAND_SZ`.
/// Refuse tout caractere NUL interne qui tronquerait silencieusement la valeur.
#[cfg(any(windows, test))]
pub fn encode_utf16_nul(s: &str) -> Result<Vec<u8>> {
    if s.contains('\0') {
        bail!("caractere NUL interdit dans une valeur chaine de registre");
    }
    Ok(s.encode_utf16()
        .chain(std::iter::once(0u16))
        .flat_map(u16::to_le_bytes)
        .collect())
}

/// Lit une valeur. Renvoie `Ok(None)` uniquement si la cle ou la valeur n'existe pas.
/// Propage toute autre erreur (ex. acces refuse) et renvoie une erreur explicite si
/// le type de valeur n'est ni DWORD, ni SZ, ni EXPAND_SZ.
#[cfg(windows)]
pub fn read(hive: Hive, subkey: &str, name: &str) -> Result<Option<RegData>> {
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

#[cfg(not(windows))]
pub fn read(_hive: Hive, _subkey: &str, _name: &str) -> Result<Option<RegData>> {
    bail!("non supporte hors Windows")
}

/// Ecrit une valeur en preservant son type (`REG_DWORD`, `REG_SZ`, `REG_EXPAND_SZ`).
#[cfg(windows)]
pub fn write(hive: Hive, subkey: &str, name: &str, data: &RegData) -> Result<()> {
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

#[cfg(not(windows))]
pub fn write(_hive: Hive, _subkey: &str, _name: &str, _data: &RegData) -> Result<()> {
    Ok(())
}

/// Supprime une valeur (utilise pour annuler quand elle n'existait pas avant).
/// Seul `NotFound` est tolere ; toute autre erreur (ex. droits insuffisants) est propagee.
#[cfg(windows)]
pub fn delete_value(hive: Hive, subkey: &str, name: &str) -> Result<()> {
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

#[cfg(not(windows))]
pub fn delete_value(_hive: Hive, _subkey: &str, _name: &str) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn decode_dword_bytes_accepts_4_bytes_and_rejects_invalid_sizes() {
        assert_eq!(decode_dword_bytes(&[4, 0, 0, 0], "Start").unwrap(), 4);
        assert!(decode_dword_bytes(&[], "Vide").is_err());
        assert!(decode_dword_bytes(&[1, 2], "TropCourt").is_err());
        assert!(decode_dword_bytes(&[1, 2, 3, 4, 5, 6, 7, 8], "Qword").is_err());
    }

    #[test]
    fn handle_not_found_returns_none_only_for_not_found() {
        let ok: std::io::Result<u32> = Ok(42);
        assert_eq!(handle_not_found(ok, || "ctx".into()).unwrap(), Some(42));

        let missing: std::io::Result<u32> = Err(Error::new(ErrorKind::NotFound, "absent"));
        assert_eq!(handle_not_found(missing, || "ctx".into()).unwrap(), None);

        let denied: std::io::Result<u32> = Err(Error::new(ErrorKind::PermissionDenied, "refuse"));
        let err = handle_not_found(denied, || "ouverture cle".into()).unwrap_err();
        assert!(err.to_string().contains("ouverture cle"));
    }

    #[test]
    fn encode_utf16_nul_encodes_expand_sz_and_rejects_interior_nul() {
        let bytes = encode_utf16_nul("%VAR%").unwrap();
        let expected: Vec<u8> = "%VAR%"
            .encode_utf16()
            .chain(std::iter::once(0u16))
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(bytes, expected);
        assert!(encode_utf16_nul("a\0b").is_err());
    }
}
