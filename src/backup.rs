//! Sauvegarde et restauration : avant toute modification, on enregistre l'etat
//! anterieur (valeurs de registre ou etat des taches), pour pouvoir tout annuler.

use crate::model::{Action, Hive, RegData, Tweak};
use crate::registry;
use crate::tasks::{self, TaskStatus};
use crate::tweaks;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Taille maximale autorisee pour un fichier de sauvegarde JSON (1 Mio).
pub const MAX_BACKUP_FILE_BYTES: u64 = 1024 * 1024;

static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Etat anterieur d'une operation elementaire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpBackup {
    Registry {
        hive: Hive,
        subkey: String,
        name: String,
        /// La valeur existait-elle avant notre intervention ?
        existed: bool,
        previous: Option<RegData>,
    },
    Task {
        path: String,
        /// La tache etait-elle active avant notre intervention ?
        was_enabled: bool,
    },
}

impl OpBackup {
    /// Libelle court pour les messages d'erreur ou de rollback.
    pub fn label(&self) -> String {
        match self {
            OpBackup::Registry {
                hive, subkey, name, ..
            } => format!("{hive:?}\\{subkey}\\{name}"),
            OpBackup::Task { path, .. } => path.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TweakBackup {
    pub tweak_id: String,
    pub ops: Vec<OpBackup>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub created: String,
    pub tweaks: Vec<TweakBackup>,
}

/// Entree d'historique de sauvegarde pour l'interface de restauration.
#[derive(Clone, Debug)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub filename: String,
    pub session: Session,
}

/// Resultat du chargement de l'historique : sessions valides + alertes sur fichiers refuses/corrompus.
#[derive(Clone, Debug, Default)]
pub struct SessionList {
    pub entries: Vec<BackupEntry>,
    pub warnings: Vec<String>,
}

/// Dossier de sauvegarde : %LOCALAPPDATA%\Quietus\backups
fn backup_dir() -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").context("LOCALAPPDATA introuvable")?;
    let dir = PathBuf::from(base).join("Quietus").join("backups");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Verifie qu'un nom de fichier correspond strictement au motif `backup-*.json`.
fn is_backup_filename(name: &str) -> bool {
    name.starts_with("backup-") && name.ends_with(".json") && name.len() > "backup-.json".len()
}

/// Capture l'etat courant des elements touches par un reglage, avant application.
/// Utilise la table pre-chargee `task_states` pour eviter un appel PowerShell par tache.
pub fn capture_with_task_states(
    tweak: &Tweak,
    task_states: &HashMap<String, TaskStatus>,
) -> Result<TweakBackup> {
    let mut ops = Vec::new();
    match &tweak.action {
        Action::Registry(reg_ops) => {
            for op in reg_ops {
                let previous = registry::read(op.hive, op.subkey, op.name)?;
                ops.push(OpBackup::Registry {
                    hive: op.hive,
                    subkey: op.subkey.to_string(),
                    name: op.name.to_string(),
                    existed: previous.is_some(),
                    previous,
                });
            }
        }
        Action::ScheduledTasks(paths) => {
            for p in paths {
                let state = task_states.get(*p).copied().unwrap_or(TaskStatus::Unknown);
                if state == TaskStatus::Unknown {
                    bail!("etat illisible pour la tache planifiee {p}");
                }
                ops.push(OpBackup::Task {
                    path: (*p).to_string(),
                    was_enabled: state == TaskStatus::Enabled,
                });
            }
        }
    }
    Ok(TweakBackup {
        tweak_id: tweak.id.to_string(),
        ops,
    })
}

/// Choisit un chemin de sauvegarde unique `backup-YYYYMMDD-HHMMSS-mmm.json` dans `dir`.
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
            .with_context(|| format!("creation du fichier temporaire {}", tmp.display()))?;
        file.write_all(bytes)
            .context("ecriture des donnees de sauvegarde")?;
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

/// Enregistre une session de sauvegarde atomiquement sur disque, renvoie le chemin du fichier.
pub fn save_session(tweaks: Vec<TweakBackup>) -> Result<PathBuf> {
    let dir = backup_dir()?;
    save_session_in(&dir, tweaks)
}

fn save_session_in(dir: &Path, tweaks: Vec<TweakBackup>) -> Result<PathBuf> {
    let now = chrono::Local::now();
    let session = Session {
        created: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        tweaks,
    };
    let bytes = serde_json::to_vec_pretty(&session)?;
    let stamp = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let target = allocate_session_path(dir, &stamp)?;
    write_file_atomic(dir, &target, &bytes)?;
    Ok(target)
}

fn is_known_registry_op(hive: Hive, subkey: &str, name: &str, catalog: &[Tweak]) -> bool {
    catalog.iter().any(|tweak| match &tweak.action {
        Action::Registry(ops) => ops
            .iter()
            .any(|op| op.hive == hive && op.subkey == subkey && op.name == name),
        Action::ScheduledTasks(_) => false,
    })
}

fn is_known_task_path(path: &str, catalog: &[Tweak]) -> bool {
    catalog.iter().any(|tweak| match &tweak.action {
        Action::ScheduledTasks(paths) => paths.contains(&path),
        Action::Registry(_) => false,
    })
}

/// Verifie qu'une operation de sauvegarde appartient strictement au catalogue Quietus.
pub fn validate_op_against_catalog(op: &OpBackup, catalog: &[Tweak]) -> Result<()> {
    match op {
        OpBackup::Registry {
            hive,
            subkey,
            name,
            existed,
            previous,
        } => {
            if !is_known_registry_op(*hive, subkey, name, catalog) {
                bail!("restauration refusee : cle registre hors catalogue ({hive:?}\\{subkey}\\{name})");
            }
            if *existed && previous.is_none() {
                bail!(
                    "sauvegarde incoherente : valeur marquee existante sans donnee ({hive:?}\\{subkey}\\{name})"
                );
            }
        }
        OpBackup::Task { path, .. } => {
            tasks::validate_task_path(path)?;
            if !is_known_task_path(path, catalog) {
                bail!("restauration refusee : tache planifiee hors catalogue ({path})");
            }
        }
    }
    Ok(())
}

/// Valide toutes les operations d'un `TweakBackup` contre le catalogue avant toute restauration.
pub fn validate_tweak_backup(tb: &TweakBackup) -> Result<()> {
    let catalog = tweaks::catalog();
    for op in &tb.ops {
        validate_op_against_catalog(op, &catalog)?;
    }
    Ok(())
}

fn apply_op_restore(op: &OpBackup) -> Result<()> {
    match op {
        OpBackup::Registry {
            hive,
            subkey,
            name,
            existed,
            previous,
        } => {
            if *existed {
                if let Some(prev) = previous {
                    registry::write(*hive, subkey, name, prev)?;
                }
            } else {
                // La valeur n'existait pas : on la retire pour revenir a l'origine.
                registry::delete_value(*hive, subkey, name)?;
            }
        }
        OpBackup::Task { path, was_enabled } => {
            // On ne reactive que ce qui etait actif ; sinon on laisse desactive/absent.
            if *was_enabled {
                tasks::enable(path)?;
            }
        }
    }
    Ok(())
}

/// Restaure une seule operation apres validation stricte contre le catalogue (utilise par le rollback).
pub fn restore_op(op: &OpBackup) -> Result<()> {
    let catalog = tweaks::catalog();
    validate_op_against_catalog(op, &catalog)?;
    apply_op_restore(op)
}

/// Restaure l'etat anterieur d'un reglage apres validation stricte contre le catalogue.
pub fn restore(tb: &TweakBackup) -> Result<()> {
    validate_tweak_backup(tb)?;
    for op in &tb.ops {
        apply_op_restore(op)?;
    }
    Ok(())
}

/// Charge un fichier de sauvegarde unique avec controles stricts :
/// nom `backup-*.json`, refus des liens symboliques, taille max 1 Mio, JSON valide.
fn load_session_file(path: &Path) -> Result<BackupEntry> {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !is_backup_filename(&filename) {
        bail!("nom de fichier hors convention backup-*.json : {filename}");
    }

    let meta = fs::symlink_metadata(path).context("lecture des metadonnees impossible")?;
    if meta.file_type().is_symlink() {
        bail!("lien symbolique refuse");
    }
    if !meta.file_type().is_file() {
        bail!("entree non fichier refusee");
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
            "fichier trop volumineux (limite {} octets depassee)",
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

/// Liste toutes les sessions de sauvegarde disponibles (de la plus recente a la plus ancienne).
pub fn list_sessions() -> Result<SessionList> {
    let dir = backup_dir()?;
    list_sessions_from(&dir)
}

fn list_sessions_from(dir: &Path) -> Result<SessionList> {
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry.context("lecture d'une entree du dossier de sauvegardes")?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if is_backup_filename(&name) {
            files.push(path);
        }
    }
    // Tri decroissant (plus recente en premier).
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

/// Supprime un fichier de sauvegarde en verifiant qu'il appartient bien au dossier de sauvegardes.
pub fn delete_backup(target: &Path) -> Result<()> {
    let dir = backup_dir()?;
    delete_backup_in(&dir, target)
}

fn delete_backup_in(dir: &Path, target: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(target).context("fichier de sauvegarde introuvable")?;
    if meta.file_type().is_symlink() {
        bail!("suppression refusee : les liens symboliques ne sont pas autorises");
    }
    let canon_dir = fs::canonicalize(dir).context("dossier de sauvegarde invalide")?;
    let canon_target = fs::canonicalize(target).context("fichier de sauvegarde introuvable")?;
    if canon_target.parent() != Some(canon_dir.as_path()) {
        bail!("suppression refusee : le fichier est hors du dossier de sauvegardes");
    }
    let name = canon_target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !is_backup_filename(&name) {
        bail!("suppression refusee : nom de fichier inattendu ({name})");
    }
    fs::remove_file(canon_target).context("suppression du fichier de sauvegarde")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("quietus-test-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creation dossier temp");
        dir
    }

    #[test]
    fn list_sessions_returns_newest_first_ignores_non_backup_and_reports_corrupted() {
        let tmp = temp_test_dir("list");

        let s1 = Session {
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

        // Securite : refus de supprimer un fichier qui ne commence pas par backup-
        assert!(delete_backup_in(&tmp, &other_json).is_err());

        // Suppression legitime
        assert!(delete_backup_in(&tmp, &f2).is_ok());
        let after = list_sessions_from(&tmp).expect("lecture apres suppression");
        assert_eq!(after.entries.len(), 1);
        assert_eq!(after.entries[0].session.tweaks[0].tweak_id, "fictif_1");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn security_load_session_rejects_oversized_and_invalid_filenames() {
        let tmp = temp_test_dir("limits");

        let wrong_name = tmp.join("notes.json");
        fs::write(&wrong_name, b"{}").unwrap();
        assert!(load_session_file(&wrong_name).is_err());

        let wrong_ext = tmp.join("backup-20261001.txt");
        fs::write(&wrong_ext, b"{}").unwrap();
        assert!(load_session_file(&wrong_ext).is_err());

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
    fn save_session_in_writes_atomically_and_leaves_no_temp_files() {
        let tmp = temp_test_dir("atomic");

        let path = save_session_in(
            &tmp,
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

        assert!(path.exists());
        let names: Vec<String> = fs::read_dir(&tmp)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(is_backup_filename(&names[0]));

        let loaded = load_session_file(&path).expect("relecture");
        assert_eq!(loaded.session.tweaks.len(), 1);
        assert_eq!(loaded.session.tweaks[0].tweak_id, "allow_telemetry");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn security_restore_rejects_out_of_catalog_registry_and_task_entries() {
        let malicious_reg = TweakBackup {
            tweak_id: "allow_telemetry".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run".to_string(),
                name: "Persistance".to_string(),
                existed: true,
                previous: Some(RegData::Sz("calc.exe".to_string())),
            }],
        };
        assert!(validate_tweak_backup(&malicious_reg).is_err());
        assert!(restore(&malicious_reg).is_err());

        let wrong_hive = TweakBackup {
            tweak_id: "allow_telemetry".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hkcu,
                subkey: r"SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
                name: "AllowTelemetry".to_string(),
                existed: false,
                previous: None,
            }],
        };
        assert!(validate_tweak_backup(&wrong_hive).is_err());

        let malicious_task = TweakBackup {
            tweak_id: "ceip_tasks".to_string(),
            ops: vec![OpBackup::Task {
                path: r"\Microsoft\Windows\Arbitrary\EvilTask".to_string(),
                was_enabled: true,
            }],
        };
        assert!(validate_tweak_backup(&malicious_task).is_err());
        assert!(restore(&malicious_task).is_err());

        let incoherent = TweakBackup {
            tweak_id: "allow_telemetry".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hklm,
                subkey: r"SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
                name: "AllowTelemetry".to_string(),
                existed: true,
                previous: None,
            }],
        };
        assert!(validate_tweak_backup(&incoherent).is_err());
    }

    #[test]
    fn security_validate_tweak_backup_accepts_known_catalog_entries() {
        let valid_reg = TweakBackup {
            tweak_id: "location".to_string(),
            ops: vec![OpBackup::Registry {
                hive: Hive::Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location"
                    .to_string(),
                name: "Value".to_string(),
                existed: true,
                previous: Some(RegData::Sz("Allow".to_string())),
            }],
        };
        assert!(validate_tweak_backup(&valid_reg).is_ok());

        let valid_task = TweakBackup {
            tweak_id: "feedback_tasks".to_string(),
            ops: vec![OpBackup::Task {
                path: r"\Microsoft\Windows\Feedback\Siuf\DmClient".to_string(),
                was_enabled: true,
            }],
        };
        assert!(validate_tweak_backup(&valid_task).is_ok());
    }

    #[test]
    fn json_roundtrip_preserves_expand_sz_and_keeps_legacy_sz_compat() {
        let session = Session {
            created: "2026-11-29 12:00:00".to_string(),
            tweaks: vec![TweakBackup {
                tweak_id: "location".to_string(),
                ops: vec![OpBackup::Registry {
                    hive: Hive::Hklm,
                    subkey: r"SOFTWARE\Test".to_string(),
                    name: "Path".to_string(),
                    existed: true,
                    previous: Some(RegData::ExpandSz(r"%SystemRoot%\system32".to_string())),
                }],
            }],
        };
        let json = serde_json::to_string(&session).expect("serialisation");
        let parsed: Session = serde_json::from_str(&json).expect("deserialisation");
        assert_eq!(parsed, session);

        // Retrocompatibilite avec les anciens fichiers contenant uniquement Sz et Dword.
        let legacy_json = r#"{
            "created": "2026-10-13 10:00:00",
            "tweaks": [{
                "tweak_id": "location",
                "ops": [
                    {
                        "Registry": {
                            "hive": "Hklm",
                            "subkey": "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location",
                            "name": "Value",
                            "existed": true,
                            "previous": { "Sz": "Allow" }
                        }
                    },
                    {
                        "Registry": {
                            "hive": "Hklm",
                            "subkey": "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                            "name": "AllowTelemetry",
                            "existed": true,
                            "previous": { "Dword": 3 }
                        }
                    }
                ]
            }]
        }"#;
        let legacy: Session = serde_json::from_str(legacy_json).expect("compatibilite ancien JSON");
        assert_eq!(legacy.tweaks[0].ops.len(), 2);
        assert!(validate_tweak_backup(&legacy.tweaks[0]).is_ok());
    }
}
