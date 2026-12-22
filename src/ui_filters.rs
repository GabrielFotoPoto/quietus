//! Logique pure de filtrage, recherche, selection par profil et apercu technique,
//! decouplee de `egui` pour etre testee integralement sans interface graphique.

use crate::model::{Action, Category, Hive, RegData, Risk, Tweak, TweakState};
use crate::ports::ProfileMatch;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use std::fmt::Display;

/// Filtre par etat de reglage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    Partial,
    NotApplicable,
    ProfileBlocked,
    Unknown,
}

impl StateFilter {
    pub const ALL: [StateFilter; 7] = [
        StateFilter::All,
        StateFilter::Enabled,
        StateFilter::Disabled,
        StateFilter::Partial,
        StateFilter::NotApplicable,
        StateFilter::ProfileBlocked,
        StateFilter::Unknown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StateFilter::All => "Tous",
            StateFilter::Enabled => "Actif",
            StateFilter::Disabled => "Désactivé",
            StateFilter::Partial => "Partiel",
            StateFilter::NotApplicable => "Non applicable",
            StateFilter::ProfileBlocked => "Bloqué (profil)",
            StateFilter::Unknown => "Inconnu",
        }
    }

    pub fn matches(self, state: TweakState) -> bool {
        match self {
            StateFilter::All => true,
            StateFilter::Enabled => state == TweakState::Enabled,
            StateFilter::Disabled => state == TweakState::Disabled,
            StateFilter::Partial => state == TweakState::Partial,
            StateFilter::NotApplicable => state == TweakState::NotApplicable,
            StateFilter::ProfileBlocked => state == TweakState::ProfileBlocked,
            StateFilter::Unknown => state == TweakState::Unknown,
        }
    }
}

/// Filtre par niveau de risque.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RiskFilter {
    #[default]
    All,
    Sur,
    Modere,
}

impl RiskFilter {
    pub const ALL: [RiskFilter; 3] = [RiskFilter::All, RiskFilter::Sur, RiskFilter::Modere];

    pub fn label(self) -> &'static str {
        match self {
            RiskFilter::All => "Tous",
            RiskFilter::Sur => "Sûr",
            RiskFilter::Modere => "Modéré",
        }
    }

    pub fn matches(self, risk: Risk) -> bool {
        match self {
            RiskFilter::All => true,
            RiskFilter::Sur => risk == Risk::Sur,
            RiskFilter::Modere => risk == Risk::Modere,
        }
    }
}

/// Normalise une chaine pour la recherche plein texte : minuscules, repli des
/// accents francais et expansion des ligatures (`œ` -> `oe`, `æ` -> `ae`).
pub fn normalize_search(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.to_lowercase().chars() {
        match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '\u{0300}'..='\u{036F}' => {}
            other => out.push(other),
        }
    }
    out
}

/// Formate une date de session (`created`) en francais lisible (`"13/10/2026 à 21:39"`).
/// Gere les deux formats de sauvegarde (`"YYYY-MM-DD HH:MM:SS"` deja en heure locale
/// et RFC 3339 avec nanosecondes et fuseau converti dans `tz`). Renvoie `raw` tel quel
/// si la date est illisible, sans jamais planter.
pub fn date_lisible_in_tz<Tz>(raw: &str, tz: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    let trimmed = raw.trim();
    if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return naive.format("%d/%m/%Y à %H:%M").to_string();
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.with_timezone(tz).format("%d/%m/%Y à %H:%M").to_string();
    }
    raw.to_string()
}

/// Formate une date de session (`created`) en heure locale (`"13/10/2026 à 21:39"`).
/// Renvoie le texte brut si le format n'est pas reconnu, sans jamais planter.
pub fn date_lisible(raw: &str) -> String {
    date_lisible_in_tz(raw, &Local)
}

/// Criteres de recherche et de filtrage de la liste des reglages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterCriteria {
    pub query: String,
    pub category: Option<Category>,
    pub state: StateFilter,
    pub risk: RiskFilter,
}

impl FilterCriteria {
    /// Indique si au moins un filtre ou une recherche est actif.
    pub fn is_active(&self) -> bool {
        !self.query.trim().is_empty()
            || self.category.is_some()
            || self.state != StateFilter::All
            || self.risk != RiskFilter::All
    }

    /// Reinitialise tous les criteres.
    pub fn reset(&mut self) {
        self.query.clear();
        self.category = None;
        self.state = StateFilter::All;
        self.risk = RiskFilter::All;
    }

    /// Evalue si un reglage et son etat courant correspondent aux criteres actifs.
    pub fn matches(&self, tweak: &Tweak, state: TweakState) -> bool {
        if let Some(cat) = self.category {
            if tweak.category != cat {
                return false;
            }
        }
        if !self.state.matches(state) {
            return false;
        }
        if !self.risk.matches(tweak.risk) {
            return false;
        }
        let q = normalize_search(self.query.trim());
        if q.is_empty() {
            return true;
        }
        matches_query(tweak, &q)
    }
}

fn contains_ci(haystack: &str, needle_norm: &str) -> bool {
    normalize_search(haystack).contains(needle_norm)
}

fn matches_query(tweak: &Tweak, q: &str) -> bool {
    if contains_ci(tweak.id, q)
        || contains_ci(tweak.name, q)
        || contains_ci(tweak.category.label(), q)
        || contains_ci(tweak.risk.label(), q)
        || contains_ci(tweak.effect.label(), q)
        || contains_ci(tweak.description, q)
        || contains_ci(tweak.impact, q)
    {
        return true;
    }
    if let Some(note) = tweak.mco_note {
        if contains_ci(note, q) {
            return true;
        }
    }
    match &tweak.action {
        Action::Registry(ops) => ops.iter().any(|op| {
            contains_ci(hive_short(op.hive), q)
                || contains_ci(op.subkey, q)
                || contains_ci(op.name, q)
        }),
        Action::Services(ops) => ops.iter().any(|op| contains_ci(op.name, q)),
        Action::ScheduledTasks(paths) => paths.iter().any(|p| contains_ci(p, q)),
    }
}

/// Profils de selection rapide en un clic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Selectionne tous les reglages `Sur`, applicables et non encore `Disabled`.
    Prudent,
    /// Selectionne tous les reglages `Sur` et `Modere`, applicables et non encore `Disabled`.
    Complet,
    /// Vide la selection.
    Aucun,
}

impl Profile {
    /// Indique si le reglage doit etre coche par ce profil.
    pub fn selects(self, tweak: &Tweak, state: TweakState) -> bool {
        if !state.is_selectable() || state == TweakState::Disabled {
            return false;
        }
        match self {
            Profile::Prudent => tweak.risk == Risk::Sur,
            Profile::Complet => matches!(tweak.risk, Risk::Sur | Risk::Modere),
            Profile::Aucun => false,
        }
    }
}

/// Avertissement du bandeau quand les reglages utilisateur sont bloques.
pub fn profile_warning(profile: ProfileMatch) -> Option<&'static str> {
    match profile {
        ProfileMatch::Same => None,
        ProfileMatch::Different => Some(
            "Quietus s'exécute sous un autre compte que votre session (protection administrateur ou autre compte administrateur). Les réglages propres à votre compte sont bloqués pour ne pas modifier le mauvais profil. Les réglages de la machine restent disponibles.",
        ),
        ProfileMatch::Unknown => Some(
            "Quietus n'a pas pu vérifier à quel compte appartient cette session. Par prudence, les réglages propres à votre compte sont bloqués.",
        ),
    }
}

/// Portee de l'historique quand `%LOCALAPPDATA%` n'est pas (ou peut-etre pas) celui de l'utilisateur.
pub fn backups_scope_notice(profile: ProfileMatch) -> Option<&'static str> {
    (!profile.allows_user_settings()).then_some(
        "Seules les sauvegardes du compte utilisé par Quietus sont visibles. Celles créées sous un autre compte restent dans son profil.",
    )
}

/// Nom court de ruche registre (`HKLM` / `HKCU`).
pub fn hive_short(hive: Hive) -> &'static str {
    match hive {
        Hive::Hklm => "HKLM",
        Hive::Hkcu => "HKCU",
    }
}

/// Format lisible d'une donnee registre pour l'apercu technique.
pub fn format_reg_data(data: &RegData) -> String {
    match data {
        RegData::Dword(v) => format!("REG_DWORD = {v}"),
        RegData::Sz(s) => format!("REG_SZ = \"{s}\""),
        RegData::ExpandSz(s) => format!("REG_EXPAND_SZ = \"{s}\""),
    }
}

/// Retourne la description exacte de chaque operation technique du reglage.
pub fn technical_preview_lines(tweak: &Tweak) -> Vec<String> {
    match &tweak.action {
        Action::Registry(ops) => ops
            .iter()
            .map(|op| {
                format!(
                    "{}\\{} -> {} ({})",
                    hive_short(op.hive),
                    op.subkey,
                    op.name,
                    format_reg_data(&op.disable)
                )
            })
            .collect(),
        Action::Services(ops) => ops
            .iter()
            .map(|op| format!("Service {} -> démarrage {:?} + arrêt", op.name, op.disable))
            .collect(),
        Action::ScheduledTasks(paths) => paths
            .iter()
            .map(|p| format!("Tâche {p} -> désactivée"))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn profile_prudent_excludes_modere_not_applicable_and_disabled() {
        let cat = catalog::catalog();
        let allow = cat.iter().find(|t| t.id == "allow_telemetry").unwrap(); // Sur
        let diag = cat.iter().find(|t| t.id == "diagtrack_service").unwrap(); // Modere
        let edge = cat.iter().find(|t| t.id == "edge_telemetry").unwrap(); // Modere
        let copilot = cat.iter().find(|t| t.id == "copilot_policy").unwrap(); // Sur

        assert!(Profile::Prudent.selects(allow, TweakState::Enabled));
        assert!(Profile::Prudent.selects(allow, TweakState::Partial));
        assert!(!Profile::Prudent.selects(allow, TweakState::Disabled));
        assert!(!Profile::Prudent.selects(copilot, TweakState::NotApplicable));
        assert!(!Profile::Prudent.selects(diag, TweakState::Enabled));
        assert!(!Profile::Prudent.selects(edge, TweakState::Enabled));
    }

    #[test]
    fn profiles_never_select_blocked_user_settings_and_prudent_excludes_recall() {
        let cat = catalog::catalog();
        let ads = cat.iter().find(|t| t.id == "advertising_id").unwrap();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();
        assert!(!Profile::Prudent.selects(ads, TweakState::ProfileBlocked));
        assert!(!Profile::Complet.selects(ads, TweakState::ProfileBlocked));
        assert!(!Profile::Prudent.selects(recall, TweakState::Enabled));
        assert!(Profile::Complet.selects(recall, TweakState::Enabled));
        assert!(StateFilter::ProfileBlocked.matches(TweakState::ProfileBlocked));
        assert!(!StateFilter::NotApplicable.matches(TweakState::ProfileBlocked));
    }

    #[test]
    fn profile_warning_is_shown_only_when_user_settings_are_blocked() {
        assert!(profile_warning(ProfileMatch::Same).is_none());
        let different = profile_warning(ProfileMatch::Different).unwrap();
        let unknown = profile_warning(ProfileMatch::Unknown).unwrap();
        assert!(different.contains("autre compte"));
        assert!(unknown.contains("pas pu vérifier"));
    }

    #[test]
    fn profile_complet_includes_sur_and_modere_but_excludes_na_and_disabled() {
        let cat = catalog::catalog();
        let allow = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let edge = cat.iter().find(|t| t.id == "edge_telemetry").unwrap();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();

        assert!(Profile::Complet.selects(allow, TweakState::Enabled));
        assert!(Profile::Complet.selects(edge, TweakState::Enabled));
        assert!(Profile::Complet.selects(edge, TweakState::Partial));
        assert!(!Profile::Complet.selects(edge, TweakState::Disabled));
        assert!(!Profile::Complet.selects(recall, TweakState::NotApplicable));

        // Aucun vide toujours la selection
        assert!(!Profile::Aucun.selects(allow, TweakState::Enabled));
        assert!(!Profile::Aucun.selects(edge, TweakState::Enabled));
    }

    #[test]
    fn filter_search_matches_name_registry_key_service_and_task() {
        let cat = catalog::catalog();
        let recall = cat.iter().find(|t| t.id == "recall_snapshots").unwrap();
        let diag = cat.iter().find(|t| t.id == "diagtrack_service").unwrap();
        let ceip = cat.iter().find(|t| t.id == "ceip_tasks").unwrap();
        let edge = cat.iter().find(|t| t.id == "edge_telemetry").unwrap();

        // Recherche par nom de valeur registre (insensible a la casse)
        let f_reg = FilterCriteria {
            query: "disableaidataanalysis".into(),
            ..FilterCriteria::default()
        };
        assert!(f_reg.matches(recall, TweakState::Enabled));
        assert!(!f_reg.matches(edge, TweakState::Enabled));

        // Recherche par sous-cle registre
        let f_subkey = FilterCriteria {
            query: "policies\\microsoft\\edge".into(),
            ..FilterCriteria::default()
        };
        assert!(f_subkey.matches(edge, TweakState::Enabled));
        assert!(!f_subkey.matches(recall, TweakState::Enabled));

        // Recherche par nom de service
        let f_svc = FilterCriteria {
            query: "DIAGTRACK".into(),
            ..FilterCriteria::default()
        };
        assert!(f_svc.matches(diag, TweakState::Enabled));
        assert!(!f_svc.matches(ceip, TweakState::Enabled));

        // Recherche par chemin de tache planifiee
        let f_task = FilterCriteria {
            query: "usbceip".into(),
            ..FilterCriteria::default()
        };
        assert!(f_task.matches(ceip, TweakState::Enabled));
        assert!(!f_task.matches(diag, TweakState::Enabled));
    }

    #[test]
    fn filter_by_category_state_and_risk_combines_and_resets() {
        let cat = catalog::catalog();
        let edge = cat.iter().find(|t| t.id == "edge_telemetry").unwrap();
        let widgets = cat.iter().find(|t| t.id == "widgets").unwrap();

        let mut criteria = FilterCriteria {
            query: String::new(),
            category: Some(Category::NavigateurEdge),
            state: StateFilter::Partial,
            risk: RiskFilter::Modere,
        };
        assert!(criteria.is_active());
        assert!(criteria.matches(edge, TweakState::Partial));
        assert!(!criteria.matches(edge, TweakState::Enabled));
        assert!(!criteria.matches(widgets, TweakState::Partial));

        // Filtre Non applicable
        criteria.category = None;
        criteria.risk = RiskFilter::All;
        criteria.state = StateFilter::NotApplicable;
        assert!(criteria.matches(widgets, TweakState::NotApplicable));
        assert!(!criteria.matches(widgets, TweakState::Enabled));

        criteria.reset();
        assert!(!criteria.is_active());
        assert!(criteria.matches(widgets, TweakState::Enabled));
    }

    #[test]
    fn technical_preview_lists_exact_operations() {
        let cat = catalog::catalog();
        let edge = cat.iter().find(|t| t.id == "edge_telemetry").unwrap();
        let lines = technical_preview_lines(edge);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(r"HKLM\SOFTWARE\Policies\Microsoft\Edge"));
        assert!(lines[0].contains("PersonalizationReportingEnabled"));
        assert!(lines[1].contains("UserFeedbackAllowed"));

        let diag = cat.iter().find(|t| t.id == "diagtrack_service").unwrap();
        let svc_lines = technical_preview_lines(diag);
        assert_eq!(svc_lines.len(), 1);
        assert!(svc_lines[0].contains("DiagTrack"));

        let feedback = cat.iter().find(|t| t.id == "feedback_tasks").unwrap();
        let task_lines = technical_preview_lines(feedback);
        assert_eq!(task_lines.len(), 2);
        assert!(task_lines[0].contains("DmClient"));
        assert!(task_lines[0].contains("Tâche"));
        assert!(task_lines[0].contains("désactivée"));
    }

    #[test]
    fn normalize_search_folds_french_accents_and_ligatures() {
        assert_eq!(normalize_search("Télémétrie cœur"), "telemetrie coeur");
        assert_eq!(normalize_search("Sûr / Modéré"), "sur / modere");
        assert_eq!(normalize_search("ÉÈÊÀÇÙÎÔŒÆ"), "eeeacuiooeae");
        assert_eq!(normalize_search("Désactivé"), "desactive");
    }

    #[test]
    fn filter_search_is_accent_and_ligature_insensitive() {
        let cat = catalog::catalog();
        let diag = cat.iter().find(|t| t.id == "diagtrack_service").unwrap();
        let dmw = cat.iter().find(|t| t.id == "dmwappush_service").unwrap();
        let allow = cat.iter().find(|t| t.id == "allow_telemetry").unwrap();
        let widgets = cat.iter().find(|t| t.id == "widgets").unwrap();

        // "telemetrie" trouve "Télémétrie" (et inversement "Télémétrie" trouve "telemetrie")
        let f_plain = FilterCriteria {
            query: "telemetrie".into(),
            ..FilterCriteria::default()
        };
        assert!(f_plain.matches(diag, TweakState::Enabled));
        assert!(f_plain.matches(allow, TweakState::Enabled));

        let f_accent = FilterCriteria {
            query: "Télémétrie".into(),
            ..FilterCriteria::default()
        };
        assert!(f_accent.matches(diag, TweakState::Enabled));
        assert!(f_accent.matches(allow, TweakState::Enabled));

        // "coeur" trouve "Télémétrie cœur"
        let f_coeur = FilterCriteria {
            query: "coeur".into(),
            ..FilterCriteria::default()
        };
        assert!(f_coeur.matches(allow, TweakState::Enabled));
        assert!(!f_coeur.matches(widgets, TweakState::Enabled));

        // "sur" trouve "Sûr" (dmwappush_service est Modéré et ne contient pas "sur")
        let f_sur = FilterCriteria {
            query: "sur".into(),
            ..FilterCriteria::default()
        };
        assert!(f_sur.matches(allow, TweakState::Enabled));
        assert!(!f_sur.matches(dmw, TweakState::Enabled));

        // "modere" trouve "Modéré"
        let f_modere = FilterCriteria {
            query: "modere".into(),
            ..FilterCriteria::default()
        };
        assert!(f_modere.matches(dmw, TweakState::Enabled));
        assert!(!f_modere.matches(allow, TweakState::Enabled));

        // "desactive" trouve "désactivé"
        let f_desactive = FilterCriteria {
            query: "desactive".into(),
            ..FilterCriteria::default()
        };
        assert!(f_desactive.matches(diag, TweakState::Enabled));
        assert!(f_desactive.matches(widgets, TweakState::Enabled));

        // "actualites" / "interet" trouve "Actualités et centres d'intérêt"
        let f_widgets = FilterCriteria {
            query: "interet".into(),
            ..FilterCriteria::default()
        };
        assert!(f_widgets.matches(widgets, TweakState::Enabled));
    }

    #[test]
    fn date_lisible_handles_local_rfc3339_and_invalid_inputs() {
        use chrono::FixedOffset;

        // Format local sans fuseau ("YYYY-MM-DD HH:MM:SS")
        assert_eq!(date_lisible("2026-10-01 10:00:00"), "01/10/2026 à 10:00");
        assert_eq!(date_lisible("2026-10-13 21:39:59"), "13/10/2026 à 21:39");

        // Format RFC 3339 avec nanosecondes et fuseau (teste avec fuseaux fixes deterministes)
        let rfc = "2026-10-13T21:39:39.980702400+02:00";
        let paris_summer = FixedOffset::east_opt(2 * 3600).unwrap();
        let utc = FixedOffset::east_opt(0).unwrap();
        let ny = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(date_lisible_in_tz(rfc, &paris_summer), "13/10/2026 à 21:39");
        assert_eq!(date_lisible_in_tz(rfc, &utc), "13/10/2026 à 19:39");
        assert_eq!(date_lisible_in_tz(rfc, &ny), "13/10/2026 à 14:39");

        // Appel direct sur date_lisible (fuseau local systeme) : format "JJ/MM/AAAA à HH:MM"
        let formatted_local = date_lisible(rfc);
        assert!(
            formatted_local.contains(" à "),
            "format inattendu : {formatted_local}"
        );
        assert_eq!(formatted_local.chars().count(), 18);
        assert!(!formatted_local.contains('T'));
        assert!(!formatted_local.contains("980702400"));

        // Chaine invalide ou vide : renvoyee telle quelle sans paniquer
        assert_eq!(date_lisible(""), "");
        assert_eq!(date_lisible("date invalide"), "date invalide");
        assert_eq!(date_lisible("2026-99-99 99:99:99"), "2026-99-99 99:99:99");
    }

    #[test]
    fn session_status_labels_are_french_without_version() {
        use crate::model::SessionStatus;
        assert_eq!(SessionStatus::Completed.label(), "terminée");
        assert_eq!(SessionStatus::Partial.label(), "partielle");
        assert_eq!(SessionStatus::Cancelled.label(), "annulée");
        assert_eq!(SessionStatus::Pending.label(), "en attente");
    }
}
