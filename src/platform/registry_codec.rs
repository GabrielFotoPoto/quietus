//! Helpers purs de codage/decodage registre, compiles et testes sur toutes les plateformes.

#[cfg(any(windows, test))]
use anyhow::{bail, Result};

/// Convertit un resultat d'acces registre : seul `NotFound` renvoie `Ok(None)`.
/// Toute autre erreur (ex. `PermissionDenied`) est propagee avec contexte.
#[cfg(any(windows, test))]
pub fn handle_not_found<T>(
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
        bail!("caractère NUL interdit dans une valeur chaîne de registre");
    }
    Ok(s.encode_utf16()
        .chain(std::iter::once(0u16))
        .flat_map(u16::to_le_bytes)
        .collect())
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
