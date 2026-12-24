//! Interface graphique asynchrone (egui / eframe).
//! Aucun appel systeme direct : toute lecture ou ecriture passe par `WorkerHandle`.

use crate::catalog;
use crate::engine::apply::ApplyReport;
use crate::engine::backup::RestoreReport;
use crate::model::{BackupEntry, Category, Effect, Risk, Tweak, TweakState, WindowsInfo};
use crate::platform;
use crate::ports::{Ports, ProfileMatch, RpOutcome};
use crate::ui_filters::{
    backups_scope_notice, date_lisible, profile_warning, technical_preview_lines, FilterCriteria,
    Profile, RiskFilter, StateFilter,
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
            BusyKind::Refresh => "Chargement des états...",
            BusyKind::Apply => "Application des réglages...",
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
    profile: ProfileMatch,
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
        Self::with_ports(ctx, platform::native_ports())
    }

    fn with_ports(ctx: egui::Context, ports: Ports) -> Self {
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
        let worker = WorkerHandle::spawn(ports, items, None, Arc::new(ctx));
        let _ = worker.send(Job::Refresh);

        Self {
            worker,
            rows,
            focused: 0,
            status: "Chargement des états en cours...".into(),
            elevated: true,
            windows_info: WindowsInfo::default(),
            profile: ProfileMatch::Same,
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
            self.status = "Le thread de travail est arrêté ; relancez Quietus.".into();
        }
    }

    fn apply_profile(&mut self, profile: Profile) {
        for row in &mut self.rows {
            row.selected = profile.selects(&row.tweak, row.state);
        }
        let n = self.selected_count();
        self.status = match profile {
            Profile::Prudent => format!("Profil Prudent appliqué : {n} réglage(s) sélectionné(s)."),
            Profile::Complet => format!("Profil Complet appliqué : {n} réglage(s) sélectionné(s)."),
            Profile::Aucun => "Sélection vidée.".into(),
        };
    }

    fn set_visible_category(&mut self, cat: Category, selected: bool) {
        for row in &mut self.rows {
            if row.tweak.category == cat
                && row.state.is_selectable()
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
            if !state.is_selectable() {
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
                profile,
            } => {
                self.apply_states(states);
                self.elevated = elevated;
                self.windows_info = windows_info;
                self.profile = profile;
                self.busy = None;
                self.status = "États actualisés.".into();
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
            Event::Applied {
                result,
                states,
                profile,
            } => {
                self.apply_states(states);
                self.profile = profile;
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
            Event::SessionsLoaded { result, profile } => {
                self.busy = None;
                self.profile = profile;
                self.confirm_delete_backup = None;
                match result {
                    Ok(list) => {
                        self.backup_warnings = list.warnings;
                        if list.entries.is_empty() {
                            if self.backup_warnings.is_empty() {
                                self.status = "Aucune sauvegarde à restaurer.".into();
                            } else {
                                self.status = format!(
                                    "Aucune sauvegarde valide ({} fichier(s) ignoré(s) : {}).",
                                    self.backup_warnings.len(),
                                    self.backup_warnings.join(" | ")
                                );
                            }
                            if let Some(notice) = backups_scope_notice(profile) {
                                self.status = format!("{} {notice}", self.status);
                            }
                        } else {
                            self.backups_list = list.entries;
                            self.selected_backup = 0;
                            self.restore_open = true;
                            if !self.backup_warnings.is_empty() {
                                self.status = format!(
                                    "Attention : {} fichier(s) de sauvegarde corrompu(s) ou refusé(s).",
                                    self.backup_warnings.len()
                                );
                            } else {
                                self.status = "Sélectionnez une sauvegarde à restaurer.".into();
                            }
                        }
                    }
                    Err(err) => self.status = format!("Lecture des sauvegardes impossible : {err}"),
                }
            }
            Event::Restored {
                report,
                states,
                profile,
            } => {
                self.apply_states(states);
                self.profile = profile;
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
                            self.status = format!("Sauvegarde supprimée : {}", removed.filename);
                            if self.backups_list.is_empty() {
                                self.restore_open = false;
                            } else if self.selected_backup >= self.backups_list.len() {
                                self.selected_backup = self.backups_list.len() - 1;
                            }
                        } else {
                            self.status = "Sauvegarde supprimée.".into();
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
            .filter(|r| r.selected && r.state.is_selectable())
            .map(|r| r.tweak.id.to_string())
            .collect();
        if tweak_ids.is_empty() {
            self.status = "Rien de sélectionné.".into();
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
                ui.label("- télémétrie Windows 11 sous votre contrôle");
            });

            if !self.elevated {
                ui.colored_label(
                    RED,
                    "Droits administrateur manquants : les réglages machine échoueront. Relancez en administrateur.",
                );
            }

            if let Some(warning) = profile_warning(self.profile) {
                ui.colored_label(ORANGE, warning);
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
                        "Sélectionne tous les réglages Sûr, applicables et non encore désactivés.",
                    )
                    .clicked()
                {
                    self.apply_profile(Profile::Prudent);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Profil Complet"))
                    .on_hover_text(
                        "Sélectionne tous les réglages Sûr et Modéré, applicables et non encore désactivés.",
                    )
                    .clicked()
                {
                    self.apply_profile(Profile::Complet);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Tout décocher"))
                    .clicked()
                {
                    self.apply_profile(Profile::Aucun);
                }
                ui.separator();
                ui.label(format!(
                    "{visible_count} / {} réglages affichés",
                    self.rows.len()
                ));
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Recherche :");
                ui.add(
                    egui::TextEdit::singleline(&mut self.filters.query)
                        .desired_width(240.0)
                        .hint_text("Nom, id, clé registre, service, tâche..."),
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
                    .selected_text(format!("Catégorie : {cat_label}"))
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
                    .selected_text(format!("État : {}", self.filters.state.label()))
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

                if self.filters.is_active() && ui.button("Réinitialiser").clicked() {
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
                        egui::Button::new(format!("Appliquer la sélection ({n})")),
                    )
                    .clicked()
                {
                    if n > 0 {
                        self.confirm_open = true;
                    } else {
                        self.status = "Rien de sélectionné.".into();
                    }
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Restaurer..."))
                    .clicked()
                {
                    self.start_job(BusyKind::LoadSessions, Job::LoadSessions);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Rafraîchir les états"))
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
                            "Arrêt demandé..."
                        } else {
                            "Arrêter après le réglage en cours"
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
                            "Opération toujours en cours ({elapsed} s)... Windows peut prendre du temps sur certains services ou points de restauration."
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
                        ui.label(format!("Catégorie : {}", r.tweak.category.label()));
                        ui.horizontal(|ui| {
                            ui.label("Risque :");
                            risk_badge(ui, r.tweak.risk);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Effet :");
                            effect_badge(ui, r.tweak.effect);
                        });
                        ui.horizontal(|ui| {
                            ui.label("État :");
                            state_badge(ui, r.state);
                        });
                        if let Some(range) = r.tweak.applies_to {
                            ui.label(format!("Portée Windows : {}", range.label()));
                        }
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("Ce que ça fait").strong());
                        ui.label(r.tweak.description);
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("Si désactivé").strong());
                        ui.label(r.tweak.impact);

                        if let Some(note) = r.tweak.mco_note {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("Remarque MCO").strong().color(ORANGE));
                            ui.label(note);
                        }

                        ui.add_space(10.0);
                        egui::CollapsingHeader::new("Aperçu technique")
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
                ui.label("Aucun réglage ne correspond aux filtres actifs.");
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
                            let has_selectable = cat_indices
                                .iter()
                                .any(|&i| self.rows[i].state.is_selectable());
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        idle && has_selectable,
                                        egui::Button::new("Tout cocher").small(),
                                    )
                                    .clicked()
                                {
                                    self.set_visible_category(cat, true);
                                }
                                if ui
                                    .add_enabled(
                                        idle && has_selectable,
                                        egui::Button::new("Tout décocher").small(),
                                    )
                                    .clicked()
                                {
                                    self.set_visible_category(cat, false);
                                }
                            });
                            for i in cat_indices {
                                let selectable = self.rows[i].state.is_selectable();
                                ui.horizontal(|ui| {
                                    ui.add_enabled(
                                        idle && selectable,
                                        egui::Checkbox::new(&mut self.rows[i].selected, ""),
                                    );
                                    state_badge(ui, self.rows[i].state);
                                    let name_text = if selectable {
                                        egui::RichText::new(self.rows[i].tweak.name)
                                    } else {
                                        egui::RichText::new(self.rows[i].tweak.name).color(MUTED)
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
            .filter(|r| r.selected && r.state.is_selectable())
            .map(|r| r.tweak.name)
            .collect();
        let max_effect = self
            .rows
            .iter()
            .filter(|r| r.selected && r.state.is_selectable())
            .map(|r| r.tweak.effect)
            .max()
            .unwrap_or(Effect::Immediat);
        let data_loss_warnings: Vec<&'static str> = self
            .rows
            .iter()
            .filter(|r| r.selected && r.state.is_selectable())
            .filter_map(|r| catalog::data_loss_warning(r.tweak.id))
            .collect();
        let mut do_apply = false;

        egui::Window::new("Confirmer l'application")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} réglage(s) vont être désactivés :",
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
                for warning in &data_loss_warnings {
                    ui.add_space(4.0);
                    ui.colored_label(RED, *warning);
                }
                match max_effect {
                    Effect::Redemarrage => {
                        ui.add_space(4.0);
                        ui.colored_label(
                            ORANGE,
                            "Un redémarrage sera conseillé après application.",
                        );
                    }
                    Effect::FermetureSession => {
                        ui.add_space(4.0);
                        ui.colored_label(
                            ORANGE,
                            "Une fermeture de session sera conseillée pour prendre en compte tous les réglages.",
                        );
                    }
                    Effect::Immediat => {}
                }
                ui.separator();
                ui.add_enabled(
                    idle,
                    egui::Checkbox::new(
                        &mut self.create_restore_point,
                        "Créer un point de restauration système Windows avant d'agir",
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
                if let Some(notice) = backups_scope_notice(self.profile) {
                    ui.colored_label(ORANGE, notice);
                    ui.add_space(4.0);
                }
                ui.label("Choisissez la session à restaurer :");
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("backups_scroll")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for (idx, entry) in self.backups_list.iter().enumerate() {
                            let suffix = if idx == 0 { " (plus récente)" } else { "" };
                            let label = format!(
                                "{} - {} réglage(s) - {}{suffix}",
                                date_lisible(&entry.session.created),
                                entry.session.tweaks.len(),
                                entry.session.status.label()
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
                    ui.label("Réglages contenus dans cette sauvegarde :");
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
                            "{} fichier(s) de sauvegarde ignoré(s) (corrompu ou refusé) :",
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
                        format!("Supprimer définitivement la sauvegarde {filename} ?"),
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
            parts.push("Point de restauration Windows créé.".to_string());
        }
        Some(RpOutcome::SkippedFrequency) => {
            parts.push(
                "Point de restauration ignoré (limite Windows de 24 h atteinte ; sauvegarde JSON locale active)."
                    .to_string(),
            );
        }
        Some(RpOutcome::Disabled) => {
            parts.push(
                "Protection du système désactivée (aucun point de restauration Windows ; sauvegarde JSON locale active)."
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
                "Échec sur {} ({}). Rollback du réglage effectué ({} op). {count} réglage(s) précédent(s) appliqué(s).",
                failed.tweak_id, failed.error, rb.restored_ops
            ));
        } else {
            parts.push(format!(
                "Échec sur {} ({}). Rollback partiel ({} ok, {} échec(s) : {}). {count} réglage(s) précédent(s) appliqué(s).",
                failed.tweak_id,
                failed.error,
                rb.restored_ops,
                rb.failed_ops.len(),
                rb.failed_ops.join("; ")
            ));
        }
    } else if report.cancelled {
        parts.push(format!(
            "Opération annulée : {count} réglage(s) appliqué(s) avant l'arrêt."
        ));
    } else {
        parts.push(format!("{count} réglage(s) appliqué(s)."));
    }

    if !report.skipped_not_applicable.is_empty() {
        parts.push(format!(
            "{} réglage(s) ignoré(s) (non applicable(s) à cette build).",
            report.skipped_not_applicable.len()
        ));
    }
    if !report.skipped_profile_blocked.is_empty() {
        parts.push(format!(
            "{} réglage(s) ignoré(s) : propres à votre compte, profil différent ou non vérifié.",
            report.skipped_profile_blocked.len()
        ));
    }
    if let Some(path) = &report.backup_path {
        parts.push(format!("Sauvegarde : {}.", path.display()));
    }
    match report.max_effect {
        Effect::Redemarrage => parts.push("Redémarrage conseillé.".to_string()),
        Effect::FermetureSession => parts.push("Fermeture de session conseillée.".to_string()),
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
    let date = date_lisible(&report.session_created);
    let mut text = if report.cancelled {
        format!(
            "Restauration ({date}) annulée : {} réglage(s) remis à leur état antérieur.",
            report.restored_count
        )
    } else if report.errors.is_empty() {
        format!(
            "Restauration ({date}) : {} réglage(s) remis à leur état antérieur.",
            report.restored_count
        )
    } else {
        format!(
            "Restauration partielle ({date}, {} ok) ; erreurs : {}",
            report.restored_count,
            report.errors.join(", ")
        )
    };
    if !report.skipped_profile_blocked.is_empty() {
        text.push_str(&format!(
            " {} réglage(s) non restauré(s) : profil différent ou non vérifié. La sauvegarde est conservée.",
            report.skipped_profile_blocked.len()
        ));
    }
    text
}

fn state_badge(ui: &mut egui::Ui, s: TweakState) {
    let (txt, col) = match s {
        TweakState::Disabled => ("désactivé", GREEN),
        TweakState::Enabled => ("actif", ORANGE),
        TweakState::Partial => ("partiel", AMBER),
        TweakState::NotApplicable => ("non applicable", MUTED),
        TweakState::ProfileBlocked => ("bloqué (profil)", MUTED),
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
                "Opération en cours : patientez ou arrêtez après le réglage en cours avant de fermer."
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::fake::FakePorts;

    #[test]
    fn format_restore_report_displays_readable_french_dates() {
        let ok = RestoreReport {
            session_created: "2026-10-01 10:00:00".to_string(),
            restored_count: 3,
            skipped_profile_blocked: Vec::new(),
            errors: Vec::new(),
            cancelled: false,
        };
        assert_eq!(
            format_restore_report(&ok),
            "Restauration (01/10/2026 à 10:00) : 3 réglage(s) remis à leur état antérieur."
        );

        let cancelled = RestoreReport {
            session_created: "2026-10-13T21:39:39.980702400+02:00".to_string(),
            restored_count: 1,
            skipped_profile_blocked: Vec::new(),
            errors: Vec::new(),
            cancelled: true,
        };
        let msg = format_restore_report(&cancelled);
        assert!(msg.contains(" annulée : 1 réglage(s) remis à leur état antérieur."));
        assert!(msg.contains(" à "));
        assert!(!msg.contains("980702400"));

        let invalid = RestoreReport {
            session_created: "date brute".to_string(),
            restored_count: 1,
            skipped_profile_blocked: Vec::new(),
            errors: vec!["diagtrack_service (erreur)".to_string()],
            cancelled: false,
        };
        assert_eq!(
            format_restore_report(&invalid),
            "Restauration partielle (date brute, 1 ok) ; erreurs : diagtrack_service (erreur)"
        );
    }

    fn collect_text(shape: &egui::Shape, out: &mut String) {
        match shape {
            egui::Shape::Text(text) => {
                out.push_str(text.galley.text());
                out.push('\n');
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_text(s, out)),
            _ => {}
        }
    }

    /// Dessine l'interface en memoire et retourne le texte reellement affiche.
    fn rendered_text(
        app: &mut QuietusApp,
        mut draw: impl FnMut(&mut QuietusApp, &egui::Context),
    ) -> String {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 680.0),
            )),
            ..Default::default()
        };
        let mut text = String::new();
        // La premiere image d'une fenetre egui ne sert qu'a calculer sa taille.
        for _ in 0..3 {
            let output = ctx.run(input.clone(), |ctx| draw(app, ctx));
            text.clear();
            for clipped in &output.shapes {
                collect_text(&clipped.shape, &mut text);
            }
        }
        text
    }

    fn test_app() -> QuietusApp {
        QuietusApp::with_ports(egui::Context::default(), FakePorts::new().ports())
    }

    #[test]
    fn confirm_window_shows_recall_data_loss_only_when_recall_is_selected() {
        let warning = catalog::data_loss_warning("recall_snapshots").unwrap();
        let mut app = test_app();
        app.confirm_open = true;
        for row in &mut app.rows {
            row.state = TweakState::Enabled;
            row.selected = row.tweak.id == "widgets";
        }
        let text = rendered_text(&mut app, |a, ctx| a.confirm_window(ctx));
        assert!(text.contains("Confirmer"));
        assert!(!text.contains(warning));

        for row in &mut app.rows {
            row.selected |= row.tweak.id == "recall_snapshots";
        }
        let text = rendered_text(&mut app, |a, ctx| a.confirm_window(ctx));
        assert!(text.contains(warning), "avertissement absent : {text}");
    }

    #[test]
    fn top_banner_and_restore_window_follow_the_profile() {
        for profile in [
            ProfileMatch::Same,
            ProfileMatch::Different,
            ProfileMatch::Unknown,
        ] {
            let mut app = test_app();
            app.handle_event(Event::Restored {
                report: RestoreReport::default(),
                states: Vec::new(),
                profile,
            });
            app.restore_open = true;
            let banner = rendered_text(&mut app, |a, ctx| a.render_top_panel(ctx, true, 0));
            let restore = rendered_text(&mut app, |a, ctx| a.restore_window(ctx));
            assert!(restore.contains("Choisissez la session"));
            match profile_warning(profile) {
                Some(warning) => {
                    assert!(banner.contains(warning));
                    assert!(restore.contains(backups_scope_notice(profile).unwrap()));
                }
                None => {
                    assert!(!banner.contains("sont bloqués"));
                    assert!(!restore.contains("Seules les sauvegardes"));
                }
            }
        }
    }

    #[test]
    fn empty_backup_list_explains_the_account_scope() {
        for (profile, explained) in [(ProfileMatch::Same, false), (ProfileMatch::Different, true)] {
            let mut app = test_app();
            app.handle_event(Event::SessionsLoaded {
                result: Ok(Default::default()),
                profile,
            });
            assert!(app.status.contains("Aucune sauvegarde à restaurer."));
            assert_eq!(app.status.contains("Seules les sauvegardes"), explained);
        }
    }

    #[test]
    fn reports_mention_settings_skipped_for_another_profile() {
        let skipped = vec!["advertising_id".to_string(), "inking_typing".to_string()];
        let applied = format_apply_report(&ApplyReport {
            skipped_profile_blocked: skipped.clone(),
            ..ApplyReport::default()
        });
        assert!(applied.contains("2 réglage(s) ignoré(s) : propres à votre compte"));

        let restored = format_restore_report(&RestoreReport {
            skipped_profile_blocked: skipped,
            ..RestoreReport::default()
        });
        assert!(restored.contains("2 réglage(s) non restauré(s)"));
        assert!(restored.contains("La sauvegarde est conservée."));
    }
}
