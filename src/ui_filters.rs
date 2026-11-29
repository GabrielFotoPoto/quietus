//! Logique pure de filtrage, recherche, selection par profil et apercu technique,
//! decouplee de `egui` pour etre testee integralement sans interface graphique.

use crate::model::{Action, Category, Hive, RegData, Risk, Tweak, TweakState};

/// Filtre par etat de reglage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    Partial,
    NotApplicable,
    Unknown,
}

impl StateFilter {
    pub const ALL: [StateFilter; 6] = [
        StateFilter::All,
        StateFilter::Enabled,
        StateFilter::Disabled,
        StateFilter::Partial,
        StateFilter::NotApplicable,
        StateFilter::Unknown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StateFilter::All => "Tous",
            StateFilter::Enabled => "Actif",
            StateFilter::Disabled => "Desactive",
            StateFilter::Partial => "Partiel",
            StateFilter::NotApplicable => "Non applicable",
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
            RiskFilter::Sur => "Sur",
            RiskFilter::Modere => "Modere",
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
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        matches_query(tweak, &q)
    }
}

fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

fn matches_query(tweak: &Tweak, q: &str) -> bool {
    if contains_ci(tweak.id, q)
        || contains_ci(tweak.name, q)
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
        if matches!(state, TweakState::NotApplicable | TweakState::Disabled) {
            return false;
        }
        match self {
            Profile::Prudent => tweak.risk == Risk::Sur,
            Profile::Complet => matches!(tweak.risk, Risk::Sur | Risk::Modere),
            Profile::Aucun => false,
        }
    }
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
            .map(|op| format!("Service {} -> demarrage {:?} + arret", op.name, op.disable))
            .collect(),
        Action::ScheduledTasks(paths) => paths
            .iter()
            .map(|p| format!("Tache {p} -> desactivee"))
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
    }
}
