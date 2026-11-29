//! Lecture, ecriture atomique et suppression securisee des fichiers de session
//! JSON (`backup-*.json`). Le dossier cible est injecte en parametre pour les tests.

use crate::model::{
    BackupEntry, Session, SessionList, SessionStatus, TweakBackup, SESSION_VERSION,
};
use anyhow::{bail, Context, Result};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Taille maximale autorisee pour un fichier de sauvegarde JSON (1 Mio).
pub const MAX_BACKUP_FILE_BYTES: u64 = 1024 * 1024;

static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Dossier de sauvegarde par defaut : `%LOCALAPPDATA%\Quietus\backups`.
pub fn default_backup_dir() -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").context("LOCALAPPDATA introuvable")?;
    let dir = PathBuf::from(base).join("Quietus").join("backups");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Verifie qu'un nom de fichier correspond strictement au motif `backup-*.json`.
pub fn is_backup_filename(name: &str) -> bool {
    name.starts_with("backup-") && name.ends_with(".json") && name.len() > "backup-.json".len()
}

fn allocate_session_path(dir: &Path, stamp: &str) -> Result<PathBuf> {
    let base = dir.join(format!("backup-{stamp}.json"));
    if !base.exists() {
        return Ok(base);
    }
    for suffix in 1u32..=1000 {
        let candidate = dir.join(format!("backup-{stamp}-{suffix}.json"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    bail!("impossible d'allouer un nom de sauvegarde unique pour {stamp}")
}

/// Ecrit des octets atomiquement dans le meme dossier (fichier temporaire + sync + rename).
fn write_file_atomic(dir: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".tmp-quietus-{}-{seq}.part", std::process::id()));

    let write_res = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("création du fichier temporaire {}", tmp.display()))?;
        file.write_all(bytes)
            .context("écriture des données de sauvegarde")?;
        file.sync_all()
            .context("synchronisation disque de la sauvegarde")?;
        // Fermeture explicite avant renommage (requis sur Windows).
        drop(file);
        fs::rename(&tmp, target).with_context(|| {
            format!(
                "renommage atomique vers {}",
                target
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            )
        })?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

/// Cree et ecrit atomiquement une nouvelle session (version 2) dans `dir`.
pub fn create_session_in(
    dir: &Path,
    status: SessionStatus,
    tweaks: Vec<TweakBackup>,
) -> Result<(PathBuf, Session)> {
    fs::create_dir_all(dir)?;
    let now = chrono::Local::now();
    let session = Session {
        version: SESSION_VERSION,
        status,
        created: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        tweaks,
    };
    let bytes = serde_json::to_vec_pretty(&session)?;
    let stamp = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let target = allocate_session_path(dir, &stamp)?;
    write_file_atomic(dir, &target, &bytes)?;
    Ok((target, session))
}

/// Met a jour atomiquement une session deja creee sur disque (meme dossier, refus symlink).
pub fn overwrite_session_atomic(target: &Path, session: &Session) -> Result<()> {
    let filename = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !is_backup_filename(&filename) {
        bail!("nom de fichier hors convention backup-*.json : {filename}");
    }
    if let Ok(meta) = fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            bail!("écriture refusée sur un lien symbolique");
        }
    }
    let dir = target
        .parent()
        .context("dossier parent introuvable pour la sauvegarde")?;
    let bytes = serde_json::to_vec_pretty(session)?;
    write_file_atomic(dir, target, &bytes)
}

/// Charge un fichier de sauvegarde unique avec controles stricts :
/// nom `backup-*.json`, refus des liens symboliques, taille max 1 Mio, JSON valide.
pub fn load_session_file(path: &Path) -> Result<BackupEntry> {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !is_backup_filename(&filename) {
        bail!("nom de fichier hors convention backup-*.json : {filename}");
    }

    let meta = fs::symlink_metadata(path).context("lecture des métadonnées impossible")?;
    if meta.file_type().is_symlink() {
        bail!("lien symbolique refusé");
    }
    if !meta.file_type().is_file() {
        bail!("entrée non fichier refusée");
    }
    if meta.len() > MAX_BACKUP_FILE_BYTES {
        bail!(
            "fichier trop volumineux ({} octets, max {} octets)",
            meta.len(),
            MAX_BACKUP_FILE_BYTES
        );
    }

    let file = fs::File::open(path).context("ouverture impossible")?;
    let mut data = Vec::new();
    file.take(MAX_BACKUP_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .context("lecture impossible")?;
    if data.len() as u64 > MAX_BACKUP_FILE_BYTES {
        bail!(
            "fichier trop volumineux (limite {} octets dépassée)",
            MAX_BACKUP_FILE_BYTES
        );
    }

    let session = serde_json::from_slice::<Session>(&data).context("JSON invalide ou corrompu")?;
    Ok(BackupEntry {
        path: path.to_path_buf(),
        filename,
        session,
    })
}

/// Liste toutes les sessions de sauvegarde disponibles dans `dir` (de la plus recente a la plus ancienne).
pub fn list_sessions_from(dir: &Path) -> Result<SessionList> {
    if !dir.exists() {
        return Ok(SessionList::default());
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry.context("lecture d'une entrée du dossier de sauvegardes")?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if is_backup_filename(&name) {
            files.push(path);
        }
    }
    files.sort_by(|a, b| b.cmp(a));

    let mut list = SessionList::default();
    for path in files {
        match load_session_file(&path) {
            Ok(entry) => list.entries.push(entry),
            Err(err) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                list.warnings.push(format!("{name} : {err}"));
            }
        }
    }
    Ok(list)
}

/// Supprime un fichier de sauvegarde en verifiant qu'il appartient strictement a `dir`.
pub fn delete_backup_in(dir: &Path, target: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(target).context("fichier de sauvegarde introuvable")?;
    if meta.file_type().is_symlink() {
        bail!("suppression refusée : les liens symboliques ne sont pas autorisés");
    }
    let canon_dir = fs::canonicalize(dir).context("dossier de sauvegarde invalide")?;
    let canon_target = fs::canonicalize(target).context("fichier de sauvegarde introuvable")?;
    if canon_target.parent() != Some(canon_dir.as_path()) {
        bail!("suppression refusée : le fichier est hors du dossier de sauvegardes");
    }
    let name = canon_target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !is_backup_filename(&name) {
        bail!("suppression refusée : nom de fichier inattendu ({name})");
    }
    fs::remove_file(canon_target).context("suppression du fichier de sauvegarde")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Hive, OpBackup, RegData};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("quietus-sess-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creation dossier temp");
        dir
    }

    #[test]
    fn list_sessions_returns_newest_first_ignores_non_backup_and_reports_corrupted() {
        let tmp = temp_test_dir("list");

        let s1 = Session {
            version: 1,
            status: SessionStatus::Completed,
            created: "2026-10-01 10:00:00".to_string(),
            tweaks: vec![TweakBackup {
                tweak_id: "fictif_1".to_string(),
                ops: vec![OpBackup::Registry {
                    hive: Hive::Hkcu,
                    subkey: r"Software\TestFictif".to_string(),
                    name: "Enabled".to_string(),
                    existed: false,
                    previous: None,
                }],
            }],
        };
        let s2 = Session {
            version: SESSION_VERSION,
            status: SessionStatus::Completed,
            created: "2026-10-02 10:00:00".to_string(),
            tweaks: vec![TweakBackup {
                tweak_id: "fictif_2".to_string(),
                ops: vec![OpBackup::Task {
                    path: r"\TestFictif\Task".to_string(),
                    was_enabled: true,
                }],
            }],
        };

        let f1 = tmp.join("backup-20261001-100000.json");
        let f2 = tmp.join("backup-20261002-100000.json");
        let bad_json = tmp.join("backup-20261003-100000.json");
        let other_json = tmp.join("intrus.json");
        fs::write(&f1, serde_json::to_vec_pretty(&s1).unwrap()).unwrap();
        fs::write(&f2, serde_json::to_vec_pretty(&s2).unwrap()).unwrap();
        fs::write(&bad_json, b"{corrompu").unwrap();
        fs::write(&other_json, b"{}").unwrap();

        let list = list_sessions_from(&tmp).expect("lecture");
        assert_eq!(list.entries.len(), 2);
        assert_eq!(list.entries[0].session.tweaks[0].tweak_id, "fictif_2");
        assert_eq!(list.entries[1].session.tweaks[0].tweak_id, "fictif_1");
        assert_eq!(list.warnings.len(), 1);
        assert!(list.warnings[0].contains("backup-20261003-100000.json"));

        assert!(delete_backup_in(&tmp, &other_json).is_err());
        assert!(delete_backup_in(&tmp, &f2).is_ok());

        let after = list_sessions_from(&tmp).expect("lecture apres suppression");
        assert_eq!(after.entries.len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn security_load_session_rejects_oversized_and_invalid_filenames() {
        let tmp = temp_test_dir("limits");

        let wrong_name = tmp.join("notes.json");
        fs::write(&wrong_name, b"{}").unwrap();
        assert!(load_session_file(&wrong_name).is_err());

        let huge = tmp.join("backup-20261001-huge.json");
        let payload = vec![b' '; (MAX_BACKUP_FILE_BYTES as usize) + 1];
        fs::write(&huge, &payload).unwrap();
        let err = load_session_file(&huge).unwrap_err();
        assert!(err.to_string().contains("volumineux"));

        let list = list_sessions_from(&tmp).expect("listing");
        assert!(list.entries.is_empty());
        assert_eq!(list.warnings.len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn security_load_session_rejects_symlink() {
        let tmp = temp_test_dir("symlink");
        let real = tmp.join("cible.json");
        let session = Session {
            version: SESSION_VERSION,
            status: SessionStatus::Completed,
            created: "2026-10-01 10:00:00".to_string(),
            tweaks: Vec::new(),
        };
        fs::write(&real, serde_json::to_vec_pretty(&session).unwrap()).unwrap();
        let link = tmp.join("backup-20261001-link.json");

        #[cfg(unix)]
        let link_created = std::os::unix::fs::symlink(&real, &link).is_ok();
        #[cfg(windows)]
        let link_created = std::os::windows::fs::symlink_file(&real, &link).is_ok();

        #[cfg(unix)]
        assert!(link_created, "creation symlink attendue sur Unix");

        if link_created {
            let err = load_session_file(&link).unwrap_err();
            assert!(err.to_string().contains("symbolique"));
            assert!(delete_backup_in(&tmp, &link).is_err());
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn create_session_writes_v2_atomically_and_leaves_no_temp_files() {
        let tmp = temp_test_dir("atomic");

        let (path, session) = create_session_in(
            &tmp,
            SessionStatus::Completed,
            vec![TweakBackup {
                tweak_id: "allow_telemetry".to_string(),
                ops: vec![OpBackup::Registry {
                    hive: Hive::Hklm,
                    subkey: r"SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
                    name: "AllowTelemetry".to_string(),
                    existed: true,
                    previous: Some(RegData::Dword(3)),
                }],
            }],
        )
        .expect("sauvegarde atomique");

        assert_eq!(session.version, 2);
        assert!(path.exists());
        let names: Vec<String> = fs::read_dir(&tmp)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(is_backup_filename(&names[0]));

        let loaded = load_session_file(&path).expect("relecture");
        assert_eq!(loaded.session.version, 2);
        assert_eq!(loaded.session.status, SessionStatus::Completed);

        let _ = fs::remove_dir_all(&tmp);
    }
}
