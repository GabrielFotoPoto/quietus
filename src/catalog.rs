//! Catalogue des 24 reglages de confidentialite Windows 11 et listes blanches
//! derivees (registre, taches planifiees, services) pour la validation stricte.

use crate::model::{
    Action, BuildRange, Category, Effect, Hive, RegData, RegOp, Risk, ServiceOp, Tweak,
};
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

/// Construit le catalogue complet des 24 reglages Windows 11.
pub fn catalog() -> Vec<Tweak> {
    use Category::*;
    use Effect::*;
    use Hive::*;
    use Risk::*;

    vec![
        Tweak {
            id: "allow_telemetry",
            name: "Niveau de données de diagnostic (AllowTelemetry)",
            category: TelemetrieCoeur,
            risk: Sur,
            description: "Règle par stratégie le niveau de données de diagnostic envoyées à Microsoft.",
            impact: "Réduit la collecte au minimum. Sur une édition Famille ou Pro, Windows maintient un socle « Requis » (niveau 1) non supprimable par cette seule clé.",
            mco_note: Some("Point MCO : sur Famille/Pro, Windows ramène 0 au niveau 1 (Requis). Sur Enterprise/Education, 0 peut couper les rapports Windows Update for Business, Autopatch et Endpoint Analytics (qui exigent au moins 1)."),
            effect: Immediat,
            applies_to: None,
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
            description: "Service Windows qui collecte et transmet les données de diagnostic.",
            impact: "Coupe la remontée de télémétrie à la source (service arrêté et désactivé). Sans effet notable sur l'usage courant.",
            mco_note: Some("Point MCO : n'affecte ni Windows Update ni Defender, mais peut couper Endpoint Analytics / Update Compliance en environnement géré."),
            effect: Immediat,
            applies_to: None,
            action: service("DiagTrack"),
        },
        Tweak {
            id: "dmwappush_service",
            name: "Service dmwappushservice (routage de messages WAP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Service lié à la remontée de données ; inutile hors gestion d'appareils mobiles.",
            impact: "Aucun effet pour un poste de bureau classique (service arrêté et désactivé).",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: service("dmwappushservice"),
        },
        Tweak {
            id: "ceip_tasks",
            name: "Tâches du programme d'amélioration (CEIP)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Tâches planifiées qui collectent et envoient des données d'usage (Consolidator, UsbCeip).",
            impact: "Fin de la collecte CEIP planifiée. Aucun effet fonctionnel. Tâches absentes ignorées.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator",
                r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip",
                r"\Microsoft\Windows\Customer Experience Improvement Program\KernelCeipTask",
                r"\Microsoft\Windows\Autochk\Proxy",
            ]),
        },
        Tweak {
            id: "appraiser_tasks",
            name: "Tâches d'évaluation de compatibilité",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Tâches qui analysent le système et les apps pour la télémétrie de compatibilité.",
            impact: "Stoppe l'analyse de compatibilité planifiée. Sans effet sur l'usage courant.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: Action::ScheduledTasks(vec![
                // Nom classique (Win10 / anciens Win11)...
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser",
                // ...et nom renomme sur les Win11 recents (build 26xxx).
                r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser Exp",
                r"\Microsoft\Windows\Application Experience\ProgramDataUpdater",
                r"\Microsoft\Windows\Application Experience\StartupAppTask",
            ]),
        },
        // Reglage distinct de `appraiser_tasks` : une sauvegarde 0.6.0 doit suffire a tout retablir.
        Tweak {
            id: "marebackup_task",
            name: "Tâche MareBackup (inventaire et compatibilité)",
            category: TelemetrieCoeur,
            risk: Modere,
            description: "Tâche qui lance un inventaire des logiciels et la même analyse de compatibilité que les tâches d'évaluation.",
            impact: "Stoppe un inventaire des logiciels et une analyse de compatibilité. Cette tâche prépare aussi la sauvegarde de la liste de vos applications.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Application Experience\MareBackup",
            ]),
        },
        Tweak {
            id: "copilot_policy",
            name: "Windows Copilot (barre latérale)",
            category: IaEtAssistants,
            risk: Sur,
            description: "Désactive par stratégie la barre latérale Windows Copilot intégrée à Windows 11 23H2.",
            impact: "Concerne uniquement Windows 11 23H2, qui ne reçoit plus de mises à jour. Sur les versions suivantes, Copilot est une application distincte, à désinstaller depuis les Paramètres.",
            mco_note: None,
            effect: FermetureSession,
            applies_to: Some(BuildRange {
                min: Some(22621),
                max: Some(22631),
            }),
            action: reg(vec![dword(
                Hkcu,
                r"Software\Policies\Microsoft\Windows\WindowsCopilot",
                "TurnOffWindowsCopilot",
                1,
            )]),
        },
        Tweak {
            id: "recall_snapshots",
            name: "Recall : enregistrement des captures",
            category: IaEtAssistants,
            risk: Modere,
            description: "Désactive par stratégie l'enregistrement des captures d'écran Windows Recall sur les PC Copilot+ (Windows 11 24H2+). Le composant reste installé.",
            impact: "Bloque l'enregistrement des captures et supprime celles déjà enregistrées. La restauration rétablit le réglage, pas les captures. Sans effet sur les PC non Copilot+.",
            mco_note: Some("Point MCO : blocage par stratégie uniquement : le composant Recall reste installé mais inactif, sans casser les mises à jour Windows."),
            effect: FermetureSession,
            applies_to: Some(BuildRange {
                min: Some(26100),
                max: None,
            }),
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableAIDataAnalysis",
                1,
            )]),
        },
        Tweak {
            id: "click_to_do",
            name: "Click to Do",
            category: IaEtAssistants,
            risk: Sur,
            description: "Désactive par stratégie les actions contextuelles IA Click to Do sur les PC Copilot+ (Windows 11 24H2+).",
            impact: "Désactive les suggestions contextuelles Click to Do à l'écran. Sans effet sur les PC non Copilot+.",
            mco_note: None,
            effect: FermetureSession,
            applies_to: Some(BuildRange {
                min: Some(26100),
                max: None,
            }),
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                "DisableClickToDo",
                1,
            )]),
        },
        Tweak {
            id: "widgets",
            name: "Widgets / Actualités et centres d'intérêt",
            category: RechercheEtWidgets,
            risk: Sur,
            description: "Désactive par stratégie le panneau Widgets et le flux Actualités et centres d'intérêt de la barre des tâches.",
            impact: "Supprime le panneau Widgets et ses flux d'actualités/météo en arrière-plan. Aucun effet sur le reste de la barre des tâches.",
            mco_note: None,
            effect: FermetureSession,
            applies_to: None,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Dsh",
                "AllowNewsAndInterests",
                0,
            )]),
        },
        Tweak {
            id: "start_web_search",
            name: "Recherche web Bing dans Démarrer",
            category: RechercheEtWidgets,
            risk: Sur,
            description: "Désactive par stratégie l'envoi des saisies du menu Démarrer vers la recherche web Bing et les suggestions en ligne.",
            impact: "La recherche Démarrer reste strictement locale (applications et fichiers). Effet de bord : masque aussi les recherches récentes dans l'Explorateur de fichiers.",
            mco_note: None,
            effect: FermetureSession,
            applies_to: None,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Policies\Microsoft\Windows\Explorer",
                "DisableSearchBoxSuggestions",
                1,
            )]),
        },
        Tweak {
            id: "search_highlights",
            name: "Points forts de la recherche",
            category: RechercheEtWidgets,
            risk: Sur,
            description: "Désactive par stratégie les illustrations, tendances et contenus dynamiques affichés dans la barre de recherche Windows.",
            impact: "Retire les contenus dynamiques de la zone de recherche sans perturber la recherche locale.",
            mco_note: None,
            effect: FermetureSession,
            applies_to: None,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                "EnableDynamicContentInWSB",
                0,
            )]),
        },
        Tweak {
            id: "edge_telemetry",
            name: "Edge : retours et personnalisation",
            category: NavigateurEdge,
            risk: Modere,
            description: "Désactive par stratégie les rapports de personnalisation et l'envoi de retours dans Microsoft Edge (sans modifier DiagnosticData). Prend effet au redémarrage d'Edge ; Edge affiche alors « Géré par votre organisation ».",
            impact: "Coupe le partage de personnalisation et les retours utilisateur dans Edge. Prend effet au redémarrage d'Edge et fait apparaître le bandeau « Géré par votre organisation » dans Edge.",
            mco_note: Some("Point MCO : seules les deux clés sûres (PersonalizationReportingEnabled et UserFeedbackAllowed) sont appliquées ; DiagnosticData n'est pas modifié."),
            effect: Immediat,
            applies_to: None,
            action: reg(vec![
                dword(
                    Hklm,
                    r"SOFTWARE\Policies\Microsoft\Edge",
                    "PersonalizationReportingEnabled",
                    0,
                ),
                dword(
                    Hklm,
                    r"SOFTWARE\Policies\Microsoft\Edge",
                    "UserFeedbackAllowed",
                    0,
                ),
            ]),
        },
        Tweak {
            id: "error_reporting",
            name: "Rapports d'erreurs Windows (WER)",
            category: RapportsEtRetours,
            risk: Modere,
            description: "Envoie à Microsoft des rapports lors des plantages d'applications ou du système.",
            impact: "Les plantages ne sont plus transmis. Le diagnostic local reste possible via l'Observateur d'événements.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting",
                "Disabled",
                1,
            )]),
        },
        Tweak {
            id: "feedback_frequency",
            name: "Demandes de retour d'expérience (feedback)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Fréquence à laquelle Windows sollicite votre avis via des fenêtres de feedback.",
            impact: "Supprime les demandes de feedback. Aucun effet fonctionnel.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Siuf\Rules",
                "NumberOfSIUFInPeriod",
                0,
            )]),
        },
        Tweak {
            id: "feedback_policy",
            name: "Notifications de demande d'avis (toute la machine)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Stratégie Windows qui masque les demandes d'avis, quel que soit le compte.",
            impact: "Bloque par stratégie les demandes d'avis de Windows pour tous les comptes de ce PC.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hklm,
                r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                "DoNotShowFeedbackNotifications",
                1,
            )]),
        },
        Tweak {
            id: "feedback_tasks",
            name: "Tâches de retour d'expérience (SIUF / DmClient)",
            category: RapportsEtRetours,
            risk: Sur,
            description: "Tâches planifiées liées aux fenêtres de feedback et à leur téléchargement.",
            impact: "Fin des tâches de feedback planifiées. Aucun effet fonctionnel.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: Action::ScheduledTasks(vec![
                r"\Microsoft\Windows\Feedback\Siuf\DmClient",
                r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload",
            ]),
        },
        Tweak {
            id: "advertising_id",
            name: "Identifiant de publicité",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Identifiant unique utilisé pour personnaliser les publicités entre applications.",
            impact: "Les apps ne peuvent plus vous pister via cet identifiant. Les pubs restent présentes mais non personnalisées.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hkcu,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                "Enabled",
                0,
            )]),
        },
        Tweak {
            id: "tailored_experiences",
            name: "Expériences personnalisées basées sur les diagnostics",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Utilise vos données de diagnostic pour des suggestions et publicités ciblées.",
            impact: "Fin des suggestions personnalisées basées sur la télémétrie. Aucun effet fonctionnel.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Windows\CurrentVersion\Privacy",
                "TailoredExperiencesWithDiagnosticDataEnabled",
                0,
            )]),
        },
        Tweak {
            id: "start_suggestions",
            name: "Suggestions et contenu proposé (menu Démarrer / Explorateur)",
            category: PubliciteEtPerso,
            risk: Sur,
            description: "Affiche des applications suggérées, du contenu promotionnel et des astuces.",
            impact: "Supprime les suggestions et le contenu promotionnel. Interface plus sobre.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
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
            name: "Historique d'activité",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Collecte et téléverse l'historique de vos activités.",
            impact: "Empêche Windows de publier et de téléverser l'historique de vos activités. L'ancienne vue Timeline a été retirée par Microsoft.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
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
            description: "Suit les applications ouvertes pour personnaliser les résultats de recherche.",
            impact: "Le suivi cesse. Le menu Démarrer n'affiche plus les apps les plus utilisées.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![dword(
                Hkcu,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                "Start_TrackProgs",
                0,
            )]),
        },
        Tweak {
            id: "inking_typing",
            name: "Personnalisation saisie et écriture manuscrite",
            category: ViePriveeUsage,
            risk: Sur,
            description: "Envoie des échantillons de frappe et d'écriture pour personnaliser la saisie.",
            impact: "Fin de l'envoi d'échantillons. Les suggestions de saisie personnalisées sont désactivées.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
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
            description: "Autorise Windows et les applications à déterminer votre position géographique.",
            impact: "Désactive la localisation pour tout le système. Météo, cartes et « Localiser mon appareil » ne fonctionneront plus.",
            mco_note: None,
            effect: Immediat,
            applies_to: None,
            action: reg(vec![RegOp {
                hive: Hklm,
                subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                name: "Value",
                disable: RegData::Sz("Deny".to_string()),
            }]),
        },
    ]
}

/// Avertissement a afficher avant application quand Windows supprime des donnees
/// que la restauration ne peut pas recuperer.
pub fn data_loss_warning(tweak_id: &str) -> Option<&'static str> {
    (tweak_id == "recall_snapshots").then_some(
        "Recall : les captures déjà enregistrées seront supprimées par Windows. Ni Quietus ni la restauration ne pourront les récupérer.",
    )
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
            "longueur de chemin de tâche planifiée invalide : {}",
            path.len()
        );
    }
    if !path.starts_with('\\') || path.ends_with('\\') {
        bail!("chemin de tâche planifiée invalide : {path}");
    }
    if path.contains("\\\\") || path.contains("..") {
        bail!("séquence interdite dans le chemin de tâche : {path}");
    }
    if let Some(c) = path.chars().find(|&c| !is_allowed_task_char(c)) {
        bail!("caractère non autorisé ({c:?}) dans le chemin de tâche : {path}");
    }
    for segment in path[1..].split('\\') {
        if segment.is_empty() || segment == "." || segment.trim().is_empty() {
            bail!("segment de chemin de tâche invalide : {path}");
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
        bail!("caractère non autorisé ({c:?}) dans le nom de service : {name}");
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
    fn catalog_has_24_unique_tweaks_and_native_services() {
        let items = catalog();
        assert_eq!(items.len(), 24);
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
            assert_eq!(t.effect, Effect::Immediat);
            assert!(matches!(t.action, Action::Services(_)));
        }

        // Verification des 7 nouveaux reglages Win11 23H2-25H2 et de leur liste blanche.
        let expected_new = [
            ("copilot_policy", Category::IaEtAssistants, Risk::Sur),
            ("recall_snapshots", Category::IaEtAssistants, Risk::Modere),
            ("click_to_do", Category::IaEtAssistants, Risk::Sur),
            ("widgets", Category::RechercheEtWidgets, Risk::Sur),
            ("start_web_search", Category::RechercheEtWidgets, Risk::Sur),
            ("search_highlights", Category::RechercheEtWidgets, Risk::Sur),
            ("edge_telemetry", Category::NavigateurEdge, Risk::Modere),
        ];
        for (id, cat, risk) in expected_new {
            let t = items
                .iter()
                .find(|x| x.id == id)
                .unwrap_or_else(|| panic!("reglage manquant : {id}"));
            assert_eq!(t.category, cat);
            assert_eq!(t.risk, risk);
            match &t.action {
                Action::Registry(ops) => {
                    assert!(!ops.is_empty());
                    for op in ops {
                        assert!(is_known_registry_op(op.hive, op.subkey, op.name, &items));
                    }
                }
                _ => panic!("action registre attendue pour {id}"),
            }
        }

        // Regles MCO : ne jamais inclure DiagnosticData, AllowRecallEnablement ni TaskbarDa.
        assert!(!is_known_registry_op(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Edge",
            "DiagnosticData",
            &items
        ));
        assert!(!is_known_registry_op(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
            "AllowRecallEnablement",
            &items
        ));
        assert!(!is_known_registry_op(
            Hive::Hkcu,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
            "TaskbarDa",
            &items
        ));
    }

    #[test]
    fn recall_warns_about_data_loss_and_never_promises_reversibility() {
        let cat = catalog();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();
        assert_eq!(recall.risk, Risk::Modere);
        assert!(data_loss_warning(recall.id).is_some());
        for text in [
            recall.description,
            recall.impact,
            recall.mco_note.unwrap_or(""),
        ] {
            assert!(!text.contains("réversib"), "promesse trompeuse : {text}");
        }
        assert_eq!(
            cat.iter()
                .filter(|t| data_loss_warning(t.id).is_some())
                .count(),
            1
        );
    }

    #[test]
    fn compatibility_and_feedback_settings_cover_recent_windows_mechanisms() {
        let cat = catalog();
        assert!(is_known_task_path(
            r"\Microsoft\Windows\Application Experience\MareBackup",
            &cat
        ));
        assert!(is_known_registry_op(
            Hive::Hklm,
            r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            "DoNotShowFeedbackNotifications",
            &cat
        ));
    }

    #[test]
    fn additions_are_separate_settings_so_a_060_backup_restores_everything() {
        let cat = catalog();
        let find = |id: &str| cat.iter().find(|t| t.id == id).unwrap();
        // Contenu fige de la 0.6.0 : y ajouter une operation casserait le retour a l'origine.
        assert!(
            matches!(&find("feedback_frequency").action, Action::Registry(ops)
            if ops.len() == 1 && ops[0].name == "NumberOfSIUFInPeriod")
        );
        assert!(
            matches!(&find("appraiser_tasks").action, Action::ScheduledTasks(p)
            if p.len() == 4 && !p.iter().any(|t| t.ends_with("MareBackup")))
        );
        assert!(!find("feedback_policy").is_user_scoped());
        // Aucun reglage du catalogue ne melange valeurs utilisateur et machine.
        for t in &cat {
            if let Action::Registry(ops) = &t.action {
                assert!(ops.iter().all(|op| op.hive == ops[0].hive), "{}", t.id);
            }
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
        assert!(!is_known_service_name("WSearch", &cat));
        assert!(!is_known_service_name("wuauserv", &cat));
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
