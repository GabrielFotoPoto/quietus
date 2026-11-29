//! Interface graphique asynchrone (egui / eframe).
//! Aucun appel systeme direct : toute lecture ou ecriture passe par `WorkerHandle`.

use crate::catalog;
use crate::engine::apply::ApplyReport;
use crate::engine::backup::RestoreReport;
use crate::model::{BackupEntry, Category, Tweak, TweakState};
use crate::platform;
use crate::ports::RpOutcome;
use crate::worker::{Event, Job, WorkerHandle};
use eframe::egui;
use egui::Color32;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ORANGE: Color32 = Color32::from_rgb(210, 170, 60);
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
    busy: Option<BusyState>,
    confirm_open: bool,
    create_restore_point: bool,
    restore_open: bool,
    backups_list: Vec<BackupEntry>,
    backup_warnings: Vec<String>,
    selected_backup: usize,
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
            busy: Some(BusyState::new(BusyKind::Refresh)),
            confirm_open: false,
            create_restore_point: true,
            restore_open: false,
            backups_list: Vec::new(),
            backup_warnings: Vec::new(),
            selected_backup: 0,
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

    fn set_category(&mut self, cat: Category, selected: bool) {
        for r in &mut self.rows {
            if r.tweak.category == cat {
                r.selected = selected;
            }
        }
    }

    fn selected_count(&self) -> usize {
        self.rows.iter().filter(|r| r.selected).count()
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
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Refreshed { states, elevated } => {
                self.apply_states(states);
                self.elevated = elevated;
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
            .filter(|r| r.selected)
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

    fn confirm_window(&mut self, ctx: &egui::Context) {
        if !self.confirm_open {
            return;
        }
        let idle = self.busy.is_none();
        let selected: Vec<&'static str> = self
            .rows
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.tweak.name)
            .collect();
        let reboot = self
            .rows
            .iter()
            .any(|r| r.selected && r.tweak.requires_reboot);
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
                if reboot {
                    ui.add_space(4.0);
                    ui.colored_label(ORANGE, "Un redemarrage sera conseille apres application.");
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
        let mut do_delete = false;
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
                            ui.add_enabled(
                                idle,
                                egui::RadioButton::new(self.selected_backup == idx, label),
                            )
                            .clicked()
                            .then(|| self.selected_backup = idx);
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

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(idle, egui::Button::new("Restaurer cette session"))
                        .clicked()
                    {
                        do_restore = true;
                    }
                    if ui
                        .add_enabled(idle, egui::Button::new("Supprimer ce fichier"))
                        .clicked()
                    {
                        do_delete = true;
                    }
                    if ui.button("Fermer").clicked() {
                        do_close = true;
                    }
                });
            });

        if do_restore {
            if let Some(entry) = self.backups_list.get(self.selected_backup).cloned() {
                self.restore_open = false;
                self.start_job(BusyKind::Restore, Job::Restore { entry });
            }
        } else if do_delete {
            if let Some(entry) = self.backups_list.get(self.selected_backup).cloned() {
                self.start_job(
                    BusyKind::DeleteBackup,
                    Job::DeleteBackup { path: entry.path },
                );
            }
        } else if do_close {
            self.restore_open = false;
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

    if let Some(path) = &report.backup_path {
        parts.push(format!("Sauvegarde : {}.", path.display()));
    }
    if report.requires_reboot {
        parts.push("Redemarrage conseille.".to_string());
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
        TweakState::Disabled => ("desactive", Color32::from_rgb(80, 180, 80)),
        TweakState::Enabled => ("actif", ORANGE),
        TweakState::Unknown => ("inconnu", Color32::GRAY),
    };
    ui.label(egui::RichText::new(txt).color(col).monospace());
}

impl eframe::App for QuietusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();

        // Empeche la fermeture brutale tant qu'une operation systeme est en cours.
        if ctx.input(|i| i.viewport().close_requested()) && self.busy.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status =
                "Operation en cours : patientez ou cliquez sur Annuler avant de fermer.".into();
        }

        let idle = self.busy.is_none();
        if self.busy.is_some() {
            // Rafraichit regulierement le spinner et le compteur de delai (120 s).
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Quietus");
                ui.label("- telemetrie Windows 11 sous votre controle");
            });
            if !self.elevated {
                ui.colored_label(
                    Color32::from_rgb(220, 80, 80),
                    "Droits administrateur manquants : les reglages machine echoueront. Relancez en administrateur.",
                );
            }
            ui.add_space(4.0);
        });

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
                            "Annulation..."
                        } else {
                            "Annuler"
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

        egui::SidePanel::right("detail")
            .resizable(true)
            .default_width(330.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                if let Some(r) = self.rows.get(self.focused) {
                    ui.heading(r.tweak.name);
                    ui.separator();
                    ui.label(format!("Categorie : {}", r.tweak.category.label()));
                    ui.label(format!("Risque : {}", r.tweak.risk.label()));
                    ui.horizontal(|ui| {
                        ui.label("Etat :");
                        state_badge(ui, r.state);
                    });
                    if r.tweak.requires_reboot {
                        ui.colored_label(ORANGE, "Redemarrage requis apres application.");
                    }
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("Ce que ca fait").strong());
                    ui.label(r.tweak.description);
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("Si desactive").strong());
                    ui.label(r.tweak.impact);
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for cat in Category::ALL {
                    let has_rows = self.rows.iter().any(|r| r.tweak.category == cat);
                    if !has_rows {
                        continue;
                    }
                    egui::CollapsingHeader::new(egui::RichText::new(cat.label()).strong())
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(idle, egui::Button::new("Tout cocher").small())
                                    .clicked()
                                {
                                    self.set_category(cat, true);
                                }
                                if ui
                                    .add_enabled(idle, egui::Button::new("Tout decocher").small())
                                    .clicked()
                                {
                                    self.set_category(cat, false);
                                }
                            });
                            for i in 0..self.rows.len() {
                                if self.rows[i].tweak.category != cat {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    ui.add_enabled(
                                        idle,
                                        egui::Checkbox::new(&mut self.rows[i].selected, ""),
                                    );
                                    state_badge(ui, self.rows[i].state);
                                    let name = self.rows[i].tweak.name;
                                    if ui.selectable_label(self.focused == i, name).clicked() {
                                        self.focused = i;
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        });
                }
            });
        });

        self.confirm_window(ctx);
        self.restore_window(ctx);
    }
}
