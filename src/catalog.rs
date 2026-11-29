//! Catalogue des 15 reglages de confidentialite Windows 11 et listes blanches
//! derivees (registre, taches planifiees, services) pour la validation stricte.

use crate::model::{Action, Category, Hive, RegData, RegOp, Risk, ServiceOp, Tweak};
use crate::ports::StartType;
use anyhow::{bail, Result};

/// Longueur maximale autorisee pour un chemin de tache planifiee.
const MAX_TASK_PATH_LEN: usize = 260;

/// Longueur maximale autorisee pour un nom de service Windows.
const MAX_SERVICE_NAME_LEN: usize = 256;

/// Cles de registre legacy des sessions v1 (quand DiagTrack et dmwappushservice
/// etaient modifies via le registre au lieu du SCM). Conservees uniquement pour
/// permettre la restauration des anciennes sauvegardes v1 sans ouvrir la liste blanche.
const LEGACY_V1_SERVICE_REG_OPS: [(Hive, &str, &str); 2] = [
    (
        Hive::Hklm,
        r"SYSTEM\CurrentControlSet\Services\DiagTrack",
        "Start",
    ),
    (
        Hive::Hklm,
        r"SYSTEM\CurrentControlSet\Services\dmwappushservice",
        "Start",
    ),
];

fn dword(hive: Hive, subkey: &'static str, name: &'static str, disable: u32) -> RegOp {
    RegOp {
        hive,
        subkey,
        name,
        disable: RegData::Dword(disable),
    }
}

fn reg(ops: Vec<RegOp>) -> Action {
    Action::Registry(ops)
}

fn service(name: &'static str) -> Action {
    Action::Services(vec![ServiceOp {
        name,
        disable: StartType::Disabled,
    }])
}

/// Construit le catalogue complet des 15 reglages.
pub fn catalog() -> Vec<Tweak> {
    use Category::*;
    use Hive::*;
    use Risk::*;

    vec![
        Tweak {
            id: "allow_telemetry",
            name: "Niveau de donnees de diagnostic (AllowTelemetry)",
            category: TelemetrieCoeur,
            risk: Sur,
            description: "Regle par strategie le niveau de donnees de diagnostic envoyees a Microsoft.",
            impact: "Reduit la collecte au minimum. Sur une edition Pro, Windows maintient un socle 'Requis' non supprimable par cette seule cle.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                "AllowTelemetry",
                0,
            )]),
        },
        Tweak {
            id: "diagtrack_service",
            name: "Service DiagTrack (Connected User Experiences and Telemetry)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Service Windows qui collecte et transmet les donnees de diagnostic.",
            impact: "Coupe la remontee de telemetrie a la source (service arrete et desactive). Sans effet notable sur l'usage courant.",
            requires_reboot: false,
            action: service("DiagTrack"),
        },
        Tweak {
            id: "dmwappush_service",
            name: "Service dmwappushservice (routage de messages WAP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Service lie a la remontee de donnees ; inutile hors gestion d'appareils mobiles.",
            impact: "Aucun effet pour un poste de bureau classique (service arrete et desactive).",
            requires_reboot: false,
            action: service("dmwappushservice"),
        },
        Tweak {
            id: "ceip_tasks",
            name: "Taches du programme d'amelioration (CEIP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Taches planifiees qui collectent et envoient des donnees d'usage (Consolidator, UsbCeip).",
            impact: "Fin de la collecte CEIP planifiee. Aucun effet fonctionnel. Taches absentes ignorees.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator",
                r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip",
                r"\Microsoft\Windows\Customer Experience Improvement Program\KernelCeipTask",
                r"\Microsoft\Windows\Autochk\Proxy",
            ]),
        },
        Tweak {
            id: "appraiser_tasks",
            name: "Taches d'evaluation de compatibilite",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Taches qui analysent le systeme et les apps pour la telemetrie de compatibilite.",
            impact: "Stoppe l'analyse de compatibilite planifiee. Sans effet sur l'usage courant.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                // Nom classique (Win10 / anciens Win11)...
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser",
                // ...et nom renomme sur les Win11 recents (build 26xxx).
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser Exp",
                r"\Microsoft\Windows\Application Experience\ProgramDataUpdater",
                r"\Microsoft\Windows\Application Experience\StartupAppTask",
            ]),
        },
        Tweak {
            id: "error_reporting",
            name: "Rapports d'erreurs Windows (WER)",
            category: RapportsEtRetours,
            risk: Modere,
            description: "Envoie a Microsoft des rapports lors des plantages d'applications ou du systeme.",
            impact: "Les plantages ne sont plus transmis. Le diagnostic local reste possible via l'Observateur d'evenements.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting",
                "Disabled",
                1,
            )]),
        },
        Tweak {
            id: "feedback_frequency",
            name: "Demandes de retour d'experience (feedback)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Frequence a laquelle Windows sollicite votre avis via des fenetres de feedback.",
            impact: "Supprime les demandes de feedback. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Siuf\Rules",
                "NumberOfSIUFInPeriod",
                0,
            )]),
        },
        Tweak {
            id: "feedback_tasks",
            name: "Taches de retour d'experience (SIUF / DmClient)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Taches planifiees liees aux fenetres de feedback et a leur telechargement.",
            impact: "Fin des taches de feedback planifiees. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Feedback\Siuf\DmClient",
                r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload",
            ]),
        },
        Tweak {
            id: "advertising_id",
            name: "Identifiant de publicite",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Identifiant unique utilise pour personnaliser les publicites entre applications.",
            impact: "Les apps ne peuvent plus vous pister via cet identifiant. Les pubs restent presentes mais non personnalisees.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hkcu,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                "Enabled",
                0,
            )]),
        },
        Tweak {
            id: "tailored_experiences",
            name: "Experiences personnalisees basees sur les diagnostics",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Utilise vos donnees de diagnostic pour des suggestions et publicites ciblees.",
            impact: "Fin des suggestions personnalisees basees sur la telemetrie. Aucun effet fonctionnel.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Windows\CurrentVersion\Privacy",
                "TailoredExperiencesWithDiagnosticDataEnabled",
                0,
            )]),
        },
        Tweak {
            id: "start_suggestions",
            name: "Suggestions et contenu propose (menu Demarrer / Explorateur)",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Affiche des applications suggerees, du contenu promotionnel et des astuces.",
            impact: "Supprime les suggestions et le contenu promotionnel. Interface plus sobre.",
            requires_reboot: false,
            action: reg(vec![
                dword(
                    Hkcu,
                    r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
                    "SystemPaneSuggestionsEnabled",
                    0,
                ),
                dword(
                    Hkcu,
                    r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
                    "SilentInstalledAppsEnabled",
                    0,
                ),
            ]),
        },
        Tweak {
            id: "activity_history",
            name: "Historique d'activite (Timeline)",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Collecte et televerse l'historique de vos activites pour la fonction Timeline.",
            impact: "L'historique n'est plus collecte ni televerse. La Timeline cesse de se remplir.",
            requires_reboot: false,
            action: reg(vec![
                dword(
                    Hklm,
                    r"SOFTWARE\Policies\Microsoft\Windows\System",
                    "PublishUserActivities",
                    0,
                ),
                dword(
                    Hklm,
                    r"SOFTWARE\Policies\Microsoft\Windows\System",
                    "UploadUserActivities",
                    0,
                ),
            ]),
        },
        Tweak {
            id: "app_launch_tracking",
            name: "Suivi des lancements d'applications",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Suit les applications ouvertes pour personnaliser les resultats de recherche.",
            impact: "Le suivi cesse. Le menu Demarrer n'affiche plus les apps les plus utilisees.",
            requires_reboot: false,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                "Start_TrackProgs",
                0,
            )]),
        },
        Tweak {
            id: "inking_typing",
            name: "Personnalisation saisie et ecriture manuscrite",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Envoie des echantillons de frappe et d'ecriture pour personnaliser la saisie.",
            impact: "Fin de l'envoi d'echantillons. Les suggestions de saisie personnalisees sont desactivees.",
            requires_reboot: false,
            action: reg(vec![
                dword(
                    Hkcu,
                    r"Software\Microsoft\InputPersonalization",
                    "RestrictImplicitTextCollection",
                    1,
                ),
                dword(
                    Hkcu,
                    r"Software\Microsoft\InputPersonalization",
                    "RestrictImplicitInkCollection",
                    1,
                ),
            ]),
        },
        Tweak {
            id: "location",
            name: "Service de localisation (global)",
            category: Localisation,
            risk: Modere,
            description: "Autorise Windows et les applications a determiner votre position geographique.",
            impact: "Desactive la localisation pour tout le systeme. Meteo, cartes et 'Localiser mon appareil' ne fonctionneront plus.",
            requires_reboot: false,
            action: reg(vec![RegOp {
                hive: Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                name: "Value",
                disable: RegData::Sz("Deny".to_string()),
            }]),
        },
    ]
}

/// Tous les chemins de taches planifiees du catalogue, pour une requete groupee.
pub fn all_task_paths(catalog: &[Tweak]) -> Vec<&'static str> {
    catalog
        .iter()
        .flat_map(|t| match &t.action {
            Action::ScheduledTasks(paths) => paths.clone(),
            Action::Registry(_) | Action::Services(_) => Vec::new(),
        })
        .collect()
}

/// Liste blanche stricte des caracteres ASCII autorises dans un chemin de tache.
fn is_allowed_task_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '\\' | '-' | '_' | '.')
}

/// Valide strictement un chemin de tache planifiee (liste blanche ASCII, bornes,
/// refus des sequences `..`, `\\`, caracteres de controle, guillemets Unicode et wildcards).
pub fn validate_task_path(path: &str) -> Result<()> {
    if path.len() < 2 || path.len() > MAX_TASK_PATH_LEN {
        bail!(
            "longueur de chemin de tache planifiee invalide : {}",
            path.len()
        );
    }
    if !path.starts_with('\\') || path.ends_with('\\') {
        bail!("chemin de tache planifiee invalide : {path}");
    }
    if path.contains("\\\\") || path.contains("..") {
        bail!("sequence interdite dans le chemin de tache : {path}");
    }
    if let Some(c) = path.chars().find(|&c| !is_allowed_task_char(c)) {
        bail!("caractere non autorise ({c:?}) dans le chemin de tache : {path}");
    }
    for segment in path[1..].split('\\') {
        if segment.is_empty() || segment == "." || segment.trim().is_empty() {
            bail!("segment de chemin de tache invalide : {path}");
        }
    }
    Ok(())
}

/// Separe un chemin complet de tache en `(dossier, nom)` pour `ITaskService::GetFolder` et `GetTask`.
#[cfg(any(windows, test))]
pub fn split_task_path(path: &str) -> (&str, &str) {
    match path.rfind('\\') {
        Some(0) => ("\\", &path[1..]),
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("\\", path),
    }
}

/// Valide strictement un nom de service Windows (ASCII alphanumerique, `-`, `_`, `.`).
pub fn validate_service_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_SERVICE_NAME_LEN {
        bail!("longueur de nom de service invalide : {}", name.len());
    }
    if let Some(c) = name
        .chars()
        .find(|&c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    {
        bail!("caractere non autorise ({c:?}) dans le nom de service : {name}");
    }
    Ok(())
}

/// Indique si un triplet registre appartient au catalogue courant ou aux 2 cles
/// de services legacy (retrocompatibilite des sauvegardes JSON v1).
pub fn is_known_registry_op(hive: Hive, subkey: &str, name: &str, catalog: &[Tweak]) -> bool {
    let in_catalog = catalog.iter().any(|tweak| match &tweak.action {
        Action::Registry(ops) => ops
            .iter()
            .any(|op| op.hive == hive && op.subkey == subkey && op.name == name),
        Action::ScheduledTasks(_) | Action::Services(_) => false,
    });
    in_catalog || is_legacy_service_registry_op(hive, subkey, name)
}

/// Indique si le triplet correspond a une cle `Start` d'un service migre depuis v1.
pub fn is_legacy_service_registry_op(hive: Hive, subkey: &str, name: &str) -> bool {
    LEGACY_V1_SERVICE_REG_OPS
        .iter()
        .any(|&(h, s, n)| h == hive && s == subkey && n == name)
}

/// Indique si un chemin de tache planifiee appartient strictement au catalogue.
pub fn is_known_task_path(path: &str, catalog: &[Tweak]) -> bool {
    catalog.iter().any(|tweak| match &tweak.action {
        Action::ScheduledTasks(paths) => paths.contains(&path),
        Action::Registry(_) | Action::Services(_) => false,
    })
}

/// Indique si un nom de service appartient strictement au catalogue.
pub fn is_known_service_name(name: &str, catalog: &[Tweak]) -> bool {
    catalog.iter().any(|tweak| match &tweak.action {
        Action::Services(ops) => ops.iter().any(|op| op.name == name),
        Action::Registry(_) | Action::ScheduledTasks(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_15_unique_tweaks_and_native_services() {
        let items = catalog();
        assert_eq!(items.len(), 15);
        let mut seen = HashSet::new();
        for t in &items {
            assert!(!t.id.trim().is_empty(), "id vide");
            assert!(seen.insert(t.id), "id duplique : {}", t.id);
            assert!(!t.name.trim().is_empty(), "nom vide pour {}", t.id);
            assert!(
                !t.description.trim().is_empty(),
                "description vide pour {}",
                t.id
            );
            assert!(!t.impact.trim().is_empty(), "impact vide pour {}", t.id);
        }

        for id in ["diagtrack_service", "dmwappush_service"] {
            let t = items.iter().find(|x| x.id == id).expect("service present");
            assert!(!t.requires_reboot);
            assert!(matches!(t.action, Action::Services(_)));
        }
    }

    #[test]
    fn security_catalog_paths_and_service_names_pass_validation() {
        let cat = catalog();
        let tasks = all_task_paths(&cat);
        assert!(!tasks.is_empty());
        for p in tasks {
            validate_task_path(p).unwrap_or_else(|e| panic!("chemin invalide {p} : {e}"));
        }
        assert!(is_known_service_name("DiagTrack", &cat));
        assert!(is_known_service_name("dmwappushservice", &cat));
        assert!(!is_known_service_name("WinDefend", &cat));
        assert!(!is_known_service_name("EventLog", &cat));
    }

    #[test]
    fn split_task_path_separates_folder_and_name() {
        assert_eq!(
            split_task_path(r"\Microsoft\Windows\Autochk\Proxy"),
            (r"\Microsoft\Windows\Autochk", "Proxy")
        );
        assert_eq!(split_task_path(r"\RootTask"), (r"\", "RootTask"));
    }

    #[test]
    fn security_validate_task_path_rejects_malicious_inputs() {
        let too_long = format!("\\{}", "A".repeat(MAX_TASK_PATH_LEN));
        let bad_paths: Vec<&str> = vec![
            "",
            r"\",
            r"\   ",
            r"\Microsoft\.\Task",
            r"Microsoft\SansBackslashInitial",
            r"\Microsoft\DossierSansNom\",
            r"\Microsoft\\DoubleBackslash",
            r"\Microsoft\..\Windows\Task",
            r"\Microsoft\Task'; calc; '",
            r"\Microsoft\Task$(whoami)",
            r"\Microsoft\Task;whoami",
            "\\Microsoft\\Task\tCalc",
            "\\Microsoft\\Task\nCalc",
            "\\Microsoft\\Task\0Calc",
            r"\Microsoft\Task*",
            r"\Microsoft\Task?",
            "\\Microsoft\\Task\u{2018}Test",
            "\\Microsoft\\Task\u{2019}Test",
            &too_long,
        ];
        for bad in bad_paths {
            assert!(
                validate_task_path(bad).is_err(),
                "chemin malforme aurait du etre rejete : {bad:?}"
            );
        }
    }

    #[test]
    fn security_validate_service_name_rejects_invalid_inputs() {
        assert!(validate_service_name("DiagTrack").is_ok());
        assert!(validate_service_name("dmwappushservice").is_ok());
        assert!(validate_service_name("").is_err());
        assert!(validate_service_name("Diag Track").is_err());
        assert!(validate_service_name(r"..\DiagTrack").is_err());
        assert!(validate_service_name("Diag\0Track").is_err());
    }
}
