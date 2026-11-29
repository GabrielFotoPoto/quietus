//! Interface graphique asynchrone (egui / eframe).
//! Aucun appel systeme direct : toute lecture ou ecriture passe par `WorkerHandle`.

use crate::catalog;
use crate::engine::apply::ApplyReport;
use crate::engine::backup::RestoreReport;
use crate::model::{BackupEntry, Category, Effect, Risk, Tweak, TweakState, WindowsInfo};
use crate::platform;
use crate::ports::RpOutcome;
use crate::ui_filters::{
    technical_preview_lines, FilterCriteria, Profile, RiskFilter, StateFilter,
};
use crate::worker::{Event, Job, WorkerHandle};
use eframe::egui;
use egui::Color32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const GREEN: Color32 = Color32::from_rgb(80, 180, 80);
const ORANGE: Color32 = Color32::from_rgb(210, 170, 60);
const AMBER: Color32 = Color32::from_rgb(230, 130, 50);
const RED: Color32 = Color32::from_rgb(220, 80, 80);
const MUTED: Color32 = Color32::from_rgb(135, 135, 135);
const SLOW_WARNING_SECS: u64 = 120;

struct Row {
    tweak: Tweak,
    state: TweakState,
    selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BusyKind {
    Refresh,
    Apply,
    LoadSessions,
    Restore,
    DeleteBackup,
}

impl BusyKind {
    fn label(self) -> &'static str {
        match self {
            BusyKind::Refresh => "Chargement des etats...",
            BusyKind::Apply => "Application des reglages...",
            BusyKind::LoadSessions => "Chargement des sauvegardes...",
            BusyKind::Restore => "Restauration en cours...",
            BusyKind::DeleteBackup => "Suppression de la sauvegarde...",
        }
    }

    fn is_cancellable(self) -> bool {
        matches!(self, BusyKind::Apply | BusyKind::Restore)
    }
}

struct BusyState {
    kind: BusyKind,
    started_at: Instant,
    progress: Option<(usize, usize, String)>,
    cancel_requested: bool,
}

impl BusyState {
    fn new(kind: BusyKind) -> Self {
        Self {
            kind,
            started_at: Instant::now(),
            progress: None,
            cancel_requested: false,
        }
    }
}

pub struct QuietusApp {
    worker: WorkerHandle,
    rows: Vec<Row>,
    focused: usize,
    status: String,
    elevated: bool,
    windows_info: WindowsInfo,
    show_os_banner: bool,
    filters: FilterCriteria,
    busy: Option<BusyState>,
    confirm_open: bool,
    create_restore_point: bool,
    restore_open: bool,
    backups_list: Vec<BackupEntry>,
    backup_warnings: Vec<String>,
    selected_backup: usize,
    confirm_delete_backup: Option<PathBuf>,
}

impl QuietusApp {
    /// Ouvre immediatement l'interface sans bloquer et lance `Job::Refresh` en arriere-plan.
    pub fn new(ctx: egui::Context) -> Self {
        let items = catalog::catalog();
        let rows = items
            .iter()
            .cloned()
            .map(|tweak| Row {
                tweak,
                state: TweakState::Unknown,
                selected: false,
            })
            .collect();
        let worker = WorkerHandle::spawn(platform::native_ports(), items, None, Arc::new(ctx));
        let _ = worker.send(Job::Refresh);

        Self {
            worker,
            rows,
            focused: 0,
            status: "Chargement des etats en cours...".into(),
            elevated: true,
            windows_info: WindowsInfo::default(),
            show_os_banner: true,
            filters: FilterCriteria::default(),
            busy: Some(BusyState::new(BusyKind::Refresh)),
            confirm_open: false,
            create_restore_point: true,
            restore_open: false,
            backups_list: Vec::new(),
            backup_warnings: Vec::new(),
            selected_backup: 0,
            confirm_delete_backup: None,
        }
    }

    fn start_job(&mut self, kind: BusyKind, job: Job) {
        self.worker.reset_cancel();
        if self.worker.send(job) {
            self.busy = Some(BusyState::new(kind));
            self.status = kind.label().into();
        } else {
            self.status = "Le thread de travail est arrete ; relancez Quietus.".into();
        }
    }

    fn apply_profile(&mut self, profile: Profile) {
        for row in &mut self.rows {
            row.selected = profile.selects(&row.tweak, row.state);
        }
        let n = self.selected_count();
        self.status = match profile {
            Profile::Prudent => format!("Profil Prudent applique : {n} reglage(s) selectionne(s)."),
            Profile::Complet => format!("Profil Complet applique : {n} reglage(s) selectionne(s)."),
            Profile::Aucun => "Selection videe.".into(),
        };
    }

    fn set_visible_category(&mut self, cat: Category, selected: bool) {
        for row in &mut self.rows {
            if row.tweak.category == cat
                && row.state != TweakState::NotApplicable
                && self.filters.matches(&row.tweak, row.state)
            {
                row.selected = selected;
            }
        }
    }

    fn selected_count(&self) -> usize {
        self.rows.iter().filter(|r| r.selected).count()
    }

    fn visible_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.filters.matches(&r.tweak, r.state))
            .map(|(idx, _)| idx)
            .collect()
    }

    fn tweak_name_by_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.rows
            .iter()
            .find(|r| r.tweak.id == id)
            .map(|r| r.tweak.name)
            .unwrap_or(id)
    }

    fn apply_states(&mut self, states: Vec<TweakState>) {
        for (row, state) in self.rows.iter_mut().zip(states) {
            row.state = state;
            if state == TweakState::NotApplicable {
                row.selected = false;
            }
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Refreshed {
                states,
                elevated,
                windows_info,
            } => {
                self.apply_states(states);
                self.elevated = elevated;
                self.windows_info = windows_info;
                self.busy = None;
                self.status = "Etats actualises.".into();
            }
            Event::Progress {
                current,
                total,
                label,
            } => {
                if let Some(busy) = &mut self.busy {
                    busy.progress = Some((current, total, label));
                }
            }
            Event::Applied { result, states } => {
                self.apply_states(states);
                self.busy = None;
                match result {
                    Ok(report) => {
                        for id in &report.applied_ids {
                            if let Some(row) = self.rows.iter_mut().find(|r| r.tweak.id == id) {
                                row.selected = false;
                            }
                        }
                        self.status = format_apply_report(&report);
                    }
                    Err(err) => {
                        self.status = format!("Application interrompue avant modification : {err}");
                    }
                }
            }
            Event::SessionsLoaded(res) => {
                self.busy = None;
                self.confirm_delete_backup = None;
                match res {
                    Ok(list) => {
                        self.backup_warnings = list.warnings;
                        if list.entries.is_empty() {
                            if self.backup_warnings.is_empty() {
                                self.status = "Aucune sauvegarde a restaurer.".into();
                            } else {
                                self.status = format!(
                                    "Aucune sauvegarde valide ({} fichier(s) ignore(s) : {}).",
                                    self.backup_warnings.len(),
                                    self.backup_warnings.join(" | ")
                                );
                            }
                        } else {
                            self.backups_list = list.entries;
                            self.selected_backup = 0;
                            self.restore_open = true;
                            if !self.backup_warnings.is_empty() {
                                self.status = format!(
                                    "Attention : {} fichier(s) de sauvegarde corrompu(s) ou refuse(s).",
                                    self.backup_warnings.len()
                                );
                            } else {
                                self.status = "Selectionnez une sauvegarde a restaurer.".into();
                            }
                        }
                    }
                    Err(err) => self.status = format!("Lecture des sauvegardes impossible : {err}"),
                }
            }
            Event::Restored { report, states } => {
                self.apply_states(states);
                self.busy = None;
                self.status = format_restore_report(&report);
            }
            Event::BackupDeleted { path, result } => {
                self.busy = None;
                self.confirm_delete_backup = None;
                match result {
                    Ok(()) => {
                        if let Some(pos) = self.backups_list.iter().position(|e| e.path == path) {
                            let removed = self.backups_list.remove(pos);
                            self.status = format!("Sauvegarde supprimee : {}", removed.filename);
                            if self.backups_list.is_empty() {
                                self.restore_open = false;
                            } else if self.selected_backup >= self.backups_list.len() {
                                self.selected_backup = self.backups_list.len() - 1;
                            }
                        } else {
                            self.status = "Sauvegarde supprimee.".into();
                        }
                    }
                    Err(err) => self.status = format!("Suppression impossible : {err}"),
                }
            }
            Event::WorkerPanicked(msg) => {
                self.busy = None;
                self.status = format!("Erreur interne du thread de travail : {msg}");
            }
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.worker.rx.try_recv() {
            self.handle_event(ev);
        }
    }

    fn trigger_apply(&mut self) {
        let tweak_ids: Vec<String> = self
            .rows
            .iter()
            .filter(|r| r.selected && r.state != TweakState::NotApplicable)
            .map(|r| r.tweak.id.to_string())
            .collect();
        if tweak_ids.is_empty() {
            self.status = "Rien de selectionne.".into();
            return;
        }
        let create_restore_point = self.create_restore_point;
        self.start_job(
            BusyKind::Apply,
            Job::Apply {
                tweak_ids,
                create_restore_point,
            },
        );
    }

    fn render_top_panel(&mut self, ctx: &egui::Context, idle: bool, visible_count: usize) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Quietus");
                ui.label("- telemetrie Windows 11 sous votre controle");
            });

            if !self.elevated {
                ui.colored_label(
                    RED,
                    "Droits administrateur manquants : les reglages machine echoueront. Relancez en administrateur.",
                );
            }

            if self.show_os_banner {
                ui.add_space(2.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(self.windows_info.summary_label()).strong());
                            ui.small(self.windows_info.telemetry_banner_message());
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            if ui.small_button("Fermer").clicked() {
                                self.show_os_banner = false;
                            }
                        });
                    });
                });
            }

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Profils :").strong());
                if ui
                    .add_enabled(idle, egui::Button::new("Profil Prudent"))
                    .on_hover_text(
                        "Selectionne tous les reglages Sur, applicables et non encore desactives.",
                    )
                    .clicked()
                {
                    self.apply_profile(Profile::Prudent);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Profil Complet"))
                    .on_hover_text(
                        "Selectionne tous les reglages Sur et Modere, applicables et non encore desactives.",
                    )
                    .clicked()
                {
                    self.apply_profile(Profile::Complet);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Tout decocher"))
                    .clicked()
                {
                    self.apply_profile(Profile::Aucun);
                }
                ui.separator();
                ui.label(format!(
                    "{visible_count} / {} reglages affiches",
                    self.rows.len()
                ));
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Recherche :");
                ui.add(
                    egui::TextEdit::singleline(&mut self.filters.query)
                        .desired_width(240.0)
                        .hint_text("Nom, id, cle registre, service, tache..."),
                );
                if ui
                    .add_enabled(!self.filters.query.is_empty(), egui::Button::new("Effacer"))
                    .clicked()
                {
                    self.filters.query.clear();
                }

                let cat_label = self
                    .filters
                    .category
                    .map(Category::label)
                    .unwrap_or("Toutes");
                egui::ComboBox::from_id_salt("filter_category")
                    .selected_text(format!("Categorie : {cat_label}"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.filters.category, None, "Toutes");
                        for cat in Category::ALL {
                            ui.selectable_value(
                                &mut self.filters.category,
                                Some(cat),
                                cat.label(),
                            );
                        }
                    });

                egui::ComboBox::from_id_salt("filter_state")
                    .selected_text(format!("Etat : {}", self.filters.state.label()))
                    .show_ui(ui, |ui| {
                        for st in StateFilter::ALL {
                            ui.selectable_value(&mut self.filters.state, st, st.label());
                        }
                    });

                egui::ComboBox::from_id_salt("filter_risk")
                    .selected_text(format!("Risque : {}", self.filters.risk.label()))
                    .show_ui(ui, |ui| {
                        for rk in RiskFilter::ALL {
                            ui.selectable_value(&mut self.filters.risk, rk, rk.label());
                        }
                    });

                if self.filters.is_active() && ui.button("Reinitialiser").clicked() {
                    self.filters.reset();
                }
            });
            ui.add_space(4.0);
        });
    }

    fn render_bottom_panel(&mut self, ctx: &egui::Context, idle: bool) {
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let n = self.selected_count();
                if ui
                    .add_enabled(
                        idle,
                        egui::Button::new(format!("Appliquer la selection ({n})")),
                    )
                    .clicked()
                {
                    if n > 0 {
                        self.confirm_open = true;
                    } else {
                        self.status = "Rien de selectionne.".into();
                    }
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Restaurer..."))
                    .clicked()
                {
                    self.start_job(BusyKind::LoadSessions, Job::LoadSessions);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Rafraichir les etats"))
                    .clicked()
                {
                    self.start_job(BusyKind::Refresh, Job::Refresh);
                }

                if let Some(busy) = &mut self.busy {
                    ui.separator();
                    ui.spinner();
                    let label = match &busy.progress {
                        Some((cur, tot, name)) => format!("{cur}/{tot} - {name}"),
                        None => busy.kind.label().to_string(),
                    };
                    ui.label(label);
                    if busy.kind.is_cancellable() {
                        let btn_text = if busy.cancel_requested {
                            "Arret demande..."
                        } else {
                            "Arreter apres le reglage en cours"
                        };
                        if ui
                            .add_enabled(!busy.cancel_requested, egui::Button::new(btn_text))
                            .clicked()
                        {
                            busy.cancel_requested = true;
                            self.worker.request_cancel();
                        }
                    }
                }
            });

            if let Some(busy) = &self.busy {
                let elapsed = busy.started_at.elapsed().as_secs();
                if elapsed >= SLOW_WARNING_SECS {
                    ui.colored_label(
                        ORANGE,
                        format!(
                            "Operation toujours en cours ({elapsed} s)... Windows peut prendre du temps sur certains services ou points de restauration."
                        ),
                    );
                }
            }

            ui.add_space(2.0);
            ui.label(&self.status);
            ui.add_space(4.0);
        });
    }

    fn render_detail_panel(&self, ctx: &egui::Context) {
        egui::SidePanel::right("detail")
            .resizable(true)
            .default_width(360.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(6.0);
                    if let Some(r) = self.rows.get(self.focused) {
                        ui.heading(r.tweak.name);
                        ui.separator();
                        ui.label(format!("Categorie : {}", r.tweak.category.label()));
                        ui.horizontal(|ui| {
                            ui.label("Risque :");
                            risk_badge(ui, r.tweak.risk);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Effet :");
                            effect_badge(ui, r.tweak.effect);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Etat :");
                            state_badge(ui, r.state);
                        });
                        if let Some(range) = r.tweak.applies_to {
                            ui.label(format!("Portee Windows : {}", range.label()));
                        }
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("Ce que ca fait").strong());
                        ui.label(r.tweak.description);
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("Si desactive").strong());
                        ui.label(r.tweak.impact);

                        if let Some(note) = r.tweak.mco_note {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("Remarque MCO").strong().color(ORANGE));
                            ui.label(note);
                        }

                        ui.add_space(10.0);
                        egui::CollapsingHeader::new("Apercu technique")
                            .id_salt(("tech_preview", r.tweak.id))
                            .default_open(false)
                            .show(ui, |ui| {
                                for line in technical_preview_lines(&r.tweak) {
                                    ui.label(egui::RichText::new(line).monospace().small());
                                }
                            });
                    }
                });
            });
    }

    fn render_tweak_list(&mut self, ctx: &egui::Context, idle: bool, visible: &[usize]) {
        egui::CentralPanel::default().show(ctx, |ui| {
            if visible.is_empty() {
                ui.add_space(16.0);
                ui.label("Aucun reglage ne correspond aux filtres actifs.");
                return;
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for cat in Category::ALL {
                    let cat_indices: Vec<usize> = visible
                        .iter()
                        .copied()
                        .filter(|&i| self.rows[i].tweak.category == cat)
                        .collect();
                    if cat_indices.is_empty() {
                        continue;
                    }
                    let header = format!("{} ({})", cat.label(), cat_indices.len());
                    egui::CollapsingHeader::new(egui::RichText::new(header).strong())
                        .id_salt(cat.label())
                        .default_open(true)
                        .show(ui, |ui| {
                            let has_applicable = cat_indices
                                .iter()
                                .any(|&i| self.rows[i].state != TweakState::NotApplicable);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        idle && has_applicable,
                                        egui::Button::new("Tout cocher").small(),
                                    )
                                    .clicked()
                                {
                                    self.set_visible_category(cat, true);
                                }
                                if ui
                                    .add_enabled(
                                        idle && has_applicable,
                                        egui::Button::new("Tout decocher").small(),
                                    )
                                    .clicked()
                                {
                                    self.set_visible_category(cat, false);
                                }
                            });
                            for i in cat_indices {
                                let is_na = self.rows[i].state == TweakState::NotApplicable;
                                ui.horizontal(|ui| {
                                    ui.add_enabled(
                                        idle && !is_na,
                                        egui::Checkbox::new(&mut self.rows[i].selected, ""),
                                    );
                                    state_badge(ui, self.rows[i].state);
                                    let name_text = if is_na {
                                        egui::RichText::new(self.rows[i].tweak.name).color(MUTED)
                                    } else {
                                        egui::RichText::new(self.rows[i].tweak.name)
                                    };
                                    if ui.selectable_label(self.focused == i, name_text).clicked() {
                                        self.focused = i;
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        });
                }
            });
        });
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        if !self.confirm_open {
            return;
        }
        let idle = self.busy.is_none();
        let selected: Vec<&'static str> = self
            .rows
            .iter()
            .filter(|r| r.selected && r.state != TweakState::NotApplicable)
            .map(|r| r.tweak.name)
            .collect();
        let max_effect = self
            .rows
            .iter()
            .filter(|r| r.selected && r.state != TweakState::NotApplicable)
            .map(|r| r.tweak.effect)
            .max()
            .unwrap_or(Effect::Immediat);
        let mut do_apply = false;

        egui::Window::new("Confirmer l'application")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} reglage(s) vont etre desactives :",
                    selected.len()
                ));
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for n in &selected {
                            ui.label(format!("- {n}"));
                        }
                    });
                match max_effect {
                    Effect::Redemarrage => {
                        ui.add_space(4.0);
                        ui.colored_label(
                            ORANGE,
                            "Un redemarrage sera conseille apres application.",
                        );
                    }
                    Effect::FermetureSession => {
                        ui.add_space(4.0);
                        ui.colored_label(
                            ORANGE,
                            "Une fermeture de session sera conseilee pour prendre en compte tous les reglages.",
                        );
                    }
                    Effect::Immediat => {}
                }
                ui.separator();
                ui.add_enabled(
                    idle,
                    egui::Checkbox::new(
                        &mut self.create_restore_point,
                        "Creer un point de restauration systeme Windows avant d'agir",
                    ),
                );
                ui.small("(en plus de la sauvegarde JSON locale automatique)");
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(idle, egui::Button::new("Confirmer"))
                        .clicked()
                    {
                        do_apply = true;
                    }
                    if ui.button("Annuler").clicked() {
                        self.confirm_open = false;
                    }
                });
            });

        if do_apply {
            self.confirm_open = false;
            self.trigger_apply();
        }
    }

    fn restore_window(&mut self, ctx: &egui::Context) {
        if !self.restore_open {
            return;
        }
        let idle = self.busy.is_none();
        let mut do_restore = false;
        let mut do_confirm_delete: Option<PathBuf> = None;
        let mut do_close = false;

        egui::Window::new("Restaurer une sauvegarde")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label("Choisissez la session a restaurer :");
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("backups_scroll")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for (idx, entry) in self.backups_list.iter().enumerate() {
                            let suffix = if idx == 0 { " (plus recente)" } else { "" };
                            let label = format!(
                                "{} - {} reglage(s) [v{} {:?}]{suffix}",
                                entry.session.created,
                                entry.session.tweaks.len(),
                                entry.session.version,
                                entry.session.status
                            );
                            if ui
                                .add_enabled(
                                    idle,
                                    egui::RadioButton::new(self.selected_backup == idx, label),
                                )
                                .clicked()
                            {
                                self.selected_backup = idx;
                                self.confirm_delete_backup = None;
                            }
                        }
                    });

                ui.separator();
                if let Some(entry) = self.backups_list.get(self.selected_backup) {
                    ui.label("Reglages contenus dans cette sauvegarde :");
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("tweaks_preview_scroll")
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for tb in &entry.session.tweaks {
                                let name = self.tweak_name_by_id(&tb.tweak_id);
                                ui.label(format!("- {} ({})", tb.tweak_id, name));
                            }
                        });
                }

                if !self.backup_warnings.is_empty() {
                    ui.separator();
                    ui.colored_label(
                        ORANGE,
                        format!(
                            "{} fichier(s) de sauvegarde ignore(s) (corrompu ou refuse) :",
                            self.backup_warnings.len()
                        ),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("backup_warnings_scroll")
                        .max_height(80.0)
                        .show(ui, |ui| {
                            for w in &self.backup_warnings {
                                ui.small(format!("- {w}"));
                            }
                        });
                }

                // Confirmation explicite avant suppression definitive d'une session.
                if let Some(pending_path) = self.confirm_delete_backup.clone() {
                    ui.separator();
                    let filename = self
                        .backups_list
                        .iter()
                        .find(|e| e.path == pending_path)
                        .map(|e| e.filename.as_str())
                        .unwrap_or("ce fichier");
                    ui.colored_label(
                        RED,
                        format!("Supprimer definitivement la sauvegarde {filename} ?"),
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(idle, egui::Button::new("Confirmer la suppression"))
                            .clicked()
                        {
                            do_confirm_delete = Some(pending_path);
                        }
                        if ui.button("Annuler").clicked() {
                            self.confirm_delete_backup = None;
                        }
                    });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(idle, egui::Button::new("Restaurer cette session"))
                        .clicked()
                    {
                        do_restore = true;
                    }
                    if ui
                        .add_enabled(
                            idle && self.confirm_delete_backup.is_none(),
                            egui::Button::new("Supprimer ce fichier"),
                        )
                        .clicked()
                    {
                        if let Some(entry) = self.backups_list.get(self.selected_backup) {
                            self.confirm_delete_backup = Some(entry.path.clone());
                        }
                    }
                    if ui.button("Fermer").clicked() {
                        do_close = true;
                    }
                });
            });

        if do_restore {
            if let Some(entry) = self.backups_list.get(self.selected_backup).cloned() {
                self.restore_open = false;
                self.confirm_delete_backup = None;
                self.start_job(BusyKind::Restore, Job::Restore { entry });
            }
        } else if let Some(path) = do_confirm_delete {
            self.confirm_delete_backup = None;
            self.start_job(BusyKind::DeleteBackup, Job::DeleteBackup { path });
        } else if do_close {
            self.restore_open = false;
            self.confirm_delete_backup = None;
        }
    }
}

fn format_rp_note(outcome: Option<RpOutcome>, err: Option<&str>) -> String {
    let mut parts = Vec::new();
    match outcome {
        Some(RpOutcome::Created { .. }) => {
            parts.push("Point de restauration Windows cree.".to_string());
        }
        Some(RpOutcome::SkippedFrequency) => {
            parts.push(
                "Point de restauration ignore (limite Windows de 24 h atteinte ; sauvegarde JSON locale active)."
                    .to_string(),
            );
        }
        Some(RpOutcome::Disabled) => {
            parts.push(
                "Protection du systeme desactivee (aucun point de restauration Windows ; sauvegarde JSON locale active)."
                    .to_string(),
            );
        }
        None => {}
    }
    if let Some(e) = err {
        parts.push(format!("Avertissement point de restauration : {e}."));
    }
    parts.join(" ")
}

fn format_apply_report(report: &ApplyReport) -> String {
    let mut parts = Vec::new();
    let count = report.applied_ids.len();

    if let Some(failed) = &report.failed {
        let rb = &failed.rollback;
        if rb.failed_ops.is_empty() {
            parts.push(format!(
                "Echec sur {} ({}). Rollback du reglage effectue ({} op). {count} reglage(s) precedent(s) applique(s).",
                failed.tweak_id, failed.error, rb.restored_ops
            ));
        } else {
            parts.push(format!(
                "Echec sur {} ({}). Rollback partiel ({} ok, {} echec(s) : {}). {count} reglage(s) precedent(s) applique(s).",
                failed.tweak_id,
                failed.error,
                rb.restored_ops,
                rb.failed_ops.len(),
                rb.failed_ops.join("; ")
            ));
        }
    } else if report.cancelled {
        parts.push(format!(
            "Operation annulee : {count} reglage(s) applique(s) avant l'arret."
        ));
    } else {
        parts.push(format!("{count} reglage(s) applique(s)."));
    }

    if !report.skipped_not_applicable.is_empty() {
        parts.push(format!(
            "{} reglage(s) ignore(s) (non applicable(s) a cette build).",
            report.skipped_not_applicable.len()
        ));
    }
    if let Some(path) = &report.backup_path {
        parts.push(format!("Sauvegarde : {}.", path.display()));
    }
    match report.max_effect {
        Effect::Redemarrage => parts.push("Redemarrage conseille.".to_string()),
        Effect::FermetureSession => parts.push("Fermeture de session conseilee.".to_string()),
        Effect::Immediat => {}
    }
    let rp_note = format_rp_note(report.restore_point, report.restore_point_error.as_deref());
    if !rp_note.is_empty() {
        parts.push(rp_note);
    }
    if let Some(warn) = &report.session_warning {
        parts.push(format!("Avertissement sauvegarde : {warn}."));
    }
    parts.join(" ")
}

fn format_restore_report(report: &RestoreReport) -> String {
    if report.cancelled {
        format!(
            "Restauration ({}) annulee : {} reglage(s) remis a leur etat anterieur.",
            report.session_created, report.restored_count
        )
    } else if report.errors.is_empty() {
        format!(
            "Restauration ({}) : {} reglage(s) remis a leur etat anterieur.",
            report.session_created, report.restored_count
        )
    } else {
        format!(
            "Restauration partielle ({} ok) ; erreurs : {}",
            report.restored_count,
            report.errors.join(", ")
        )
    }
}

fn state_badge(ui: &mut egui::Ui, s: TweakState) {
    let (txt, col) = match s {
        TweakState::Disabled => ("desactive", GREEN),
        TweakState::Enabled => ("actif", ORANGE),
        TweakState::Partial => ("partiel", AMBER),
        TweakState::NotApplicable => ("non applicable", MUTED),
        TweakState::Unknown => ("inconnu", Color32::GRAY),
    };
    ui.label(egui::RichText::new(txt).color(col).monospace());
}

fn risk_badge(ui: &mut egui::Ui, risk: Risk) {
    let col = match risk {
        Risk::Sur => GREEN,
        Risk::Modere => ORANGE,
    };
    ui.label(egui::RichText::new(risk.label()).color(col).strong());
}

fn effect_badge(ui: &mut egui::Ui, effect: Effect) {
    let col = match effect {
        Effect::Immediat => GREEN,
        Effect::FermetureSession | Effect::Redemarrage => ORANGE,
    };
    ui.label(egui::RichText::new(effect.label()).color(col));
}

impl eframe::App for QuietusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();

        // Empeche la fermeture brutale tant qu'une operation systeme est en cours.
        if ctx.input(|i| i.viewport().close_requested()) && self.busy.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status =
                "Operation en cours : patientez ou arretez apres le reglage en cours avant de fermer."
                    .into();
        }

        let idle = self.busy.is_none();
        if self.busy.is_some() {
            // Rafraichit regulierement le spinner et le compteur de delai (120 s).
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        let visible = self.visible_indices();
        self.render_top_panel(ctx, idle, visible.len());
        self.render_bottom_panel(ctx, idle);
        self.render_detail_panel(ctx);
        self.render_tweak_list(ctx, idle, &visible);

        self.confirm_window(ctx);
        self.restore_window(ctx);
    }
}
