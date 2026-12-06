use dubdslr::camera::{prop_choices, step_prop_value, PropKind};
use egui::RichText;

use super::liveview::JpegView;
use super::session::{IdentityInfo, JobBridge};
use super::theme::{ACCENT, MUTED, OK};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Shoot,
    Identity,
}

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shoot => "Prise de vue",
            Self::Identity => "Identité",
        }
    }
}

pub struct ControlPanels {
    pub tab: Tab,
    pub iso: String,
    pub aperture: String,
    pub shutter: String,
    pub props_busy: bool,
    pub shoot_busy: bool,
    pub live_running: bool,
    pub live_interval_ms: u64,
    pub live_view: JpegView,
    pub capture_view: JpegView,
    /// Last JPEG preview (for Enregistrer aperçu).
    pub last_preview: Option<(String, Vec<u8>)>,
    pub identity: Option<IdentityInfo>,
    pub identity_name_edit: String,
    pub identity_busy: bool,
}

impl ControlPanels {
    pub fn new() -> Self {
        Self {
            tab: Tab::Shoot,
            iso: String::new(),
            aperture: String::new(),
            shutter: String::new(),
            props_busy: false,
            shoot_busy: false,
            live_running: false,
            live_interval_ms: 200,
            live_view: JpegView::default(),
            capture_view: JpegView::default(),
            last_preview: None,
            identity: None,
            identity_name_edit: String::new(),
            identity_busy: false,
        }
    }

    pub fn on_disconnect(&mut self, bridge: &JobBridge) {
        bridge.stop_liveview(false);
        self.live_running = false;
        self.live_view.clear();
        self.capture_view.clear();
        self.last_preview = None;
        self.props_busy = false;
        self.shoot_busy = false;
    }

    pub fn show_chrome(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        backend: &str,
        target: &str,
        disconnecting: bool,
    ) -> bool {
        let mut want_disconnect = false;
        ui.horizontal(|ui| {
            ui.heading(RichText::new("dubDSLR").color(ACCENT));
            ui.separator();
            ui.label(RichText::new("Connecté").color(OK).strong());
            ui.label(format!("{backend}  ·  {target}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!disconnecting, egui::Button::new("Déconnecter"))
                    .clicked()
                {
                    bridge.stop_liveview(false);
                    self.live_running = false;
                    want_disconnect = true;
                }
                if disconnecting {
                    ui.spinner();
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for tab in [Tab::Shoot, Tab::Identity] {
                let selected = self.tab == tab;
                if ui
                    .selectable_label(selected, RichText::new(tab.label()).size(15.0))
                    .clicked()
                {
                    self.tab = tab;
                    if tab == Tab::Shoot && !self.props_busy {
                        self.props_busy = true;
                        bridge.refresh_props();
                    }
                    if tab == Tab::Identity && self.identity.is_none() && !self.identity_busy {
                        self.identity_busy = true;
                        bridge.load_identity(self.identity_name_edit.clone());
                    }
                }
            }
        });
        ui.separator();
        want_disconnect
    }

    pub fn show_tab(
        &mut self,
        ui: &mut egui::Ui,
        bridge: &JobBridge,
        connect_name: &str,
    ) {
        match self.tab {
            Tab::Shoot => self.show_shoot(ui, bridge),
            Tab::Identity => self.show_identity(ui, bridge, connect_name),
        }
    }

    fn show_shoot(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        // Right column stays on-screen: exposure + shutter. Preview fills the rest.
        egui::SidePanel::right("shoot_side")
            .exact_width(320.0)
            .resizable(false)
            .show_separator_line(true)
            .show_inside(ui, |ui| {
                self.show_shoot_side(ui, bridge);
            });

        egui::CentralPanel::default().show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                if !self.live_running {
                    if ui
                        .add(egui::Button::new("Démarrer le live").fill(OK))
                        .clicked()
                    {
                        bridge.start_liveview(self.live_interval_ms);
                    }
                } else if ui.button("Arrêter le live").clicked() {
                    bridge.stop_liveview(false);
                }
                ui.label("Intervalle");
                ui.add(
                    egui::DragValue::new(&mut self.live_interval_ms)
                        .range(50..=1000)
                        .suffix(" ms")
                        .speed(5.0),
                );
                if self.live_running {
                    ui.spinner();
                    ui.label(RichText::new("Live").color(OK));
                }
                if self.live_view.width > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{}×{}  ·  {} Ko",
                            self.live_view.width,
                            self.live_view.height,
                            self.live_view.last_bytes / 1024
                        ))
                        .color(MUTED)
                        .small(),
                    );
                }
            });

            ui.add_space(6.0);
            egui::Frame::group(ui.style())
                .inner_margin(8.0)
                .show(ui, |ui| {
                    let h = (ui.available_height() - 8.0).max(180.0);
                    if self.live_running || self.capture_view.texture.is_none() {
                        self.live_view.show(ui, h);
                    } else {
                        self.capture_view.show(ui, h);
                    }
                });
        });
    }

    fn show_shoot_side(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Exposition").strong().size(15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!self.props_busy, egui::Button::new("Rafraîchir"))
                    .clicked()
                {
                    self.props_busy = true;
                    bridge.refresh_props();
                }
                if self.props_busy {
                    ui.spinner();
                }
            });
        });
        ui.add_space(8.0);

        let mut apply: Option<(PropKind, String)> = None;
        apply = self
            .prop_picker(ui, "ISO", PropKind::Iso)
            .or(apply);
        ui.add_space(6.0);
        apply = self
            .prop_picker(ui, "Ouverture", PropKind::Aperture)
            .or(apply);
        ui.add_space(6.0);
        apply = self
            .prop_picker(ui, "Vitesse", PropKind::Shutter)
            .or(apply);

        if let Some((kind, value)) = apply {
            self.props_busy = true;
            bridge.set_prop(kind, value);
        }

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(8.0);

        ui.label(RichText::new("Capture").strong().size(15.0));
        ui.add_space(8.0);

        let trigger = egui::Button::new(RichText::new("Déclencher").strong().size(18.0))
            .fill(ACCENT)
            .min_size(egui::vec2(ui.available_width(), 44.0));
        if ui.add_enabled(!self.shoot_busy, trigger).clicked() {
            self.shoot_busy = true;
            bridge.capture();
        }

        if self.shoot_busy {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Capture (aperçu)…");
            });
        }

        if let Some((name, data)) = &self.last_preview {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("{name}  ·  {} Ko", data.len() / 1024))
                    .color(MUTED)
                    .small(),
            );
            if ui
                .add(egui::Button::new("Enregistrer aperçu…").min_size(egui::vec2(
                    ui.available_width(),
                    28.0,
                )))
                .clicked()
            {
                let suggested = name.clone();
                let bytes = data.clone();
                std::thread::Builder::new()
                    .name("dubdslr-save".into())
                    .spawn(move || {
                        let _ = dubdslr::save_dialog(&suggested, &bytes);
                    })
                    .ok();
            }
        }

        ui.add_space(12.0);
        ui.label(
            RichText::new(
                "Aperçu JPEG à l'écran. Les fichiers complets restent sur la carte SD.",
            )
            .color(MUTED)
            .small(),
        );
    }

    /// Combo + ◀▶ steppers; returns a value to apply when the user changes it.
    fn prop_picker(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        kind: PropKind,
    ) -> Option<(PropKind, String)> {
        let choices = prop_choices(kind);
        let current = match kind {
            PropKind::Iso => self.iso.clone(),
            PropKind::Aperture => self.aperture.clone(),
            PropKind::Shutter => self.shutter.clone(),
        };
        let display = if current.is_empty() {
            "—".to_string()
        } else {
            current.clone()
        };
        let busy = self.props_busy;
        let mut picked: Option<String> = None;

        ui.label(RichText::new(label).strong());
        ui.horizontal(|ui| {
            let step_w = 28.0;
            let gap = ui.spacing().item_spacing.x;
            // Reserve both steppers up front so ▶ is never clipped.
            let combo_w = (ui.available_width() - 2.0 * step_w - 2.0 * gap).max(88.0);

            if ui
                .add_enabled(!busy, egui::Button::new("◀").min_size(egui::vec2(step_w, 28.0)))
                .clicked()
            {
                if let Some(v) = step_prop_value(kind, &current, -1) {
                    picked = Some(v.to_string());
                }
            }

            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt(format!("prop_{}", kind.as_str()))
                    .selected_text(RichText::new(&display).strong())
                    .width(combo_w)
                    .height(28.0)
                    .show_ui(ui, |ui| {
                        ui.set_min_width(combo_w);
                        let mut seen_current = false;
                        for &opt in choices {
                            let selected = current.eq_ignore_ascii_case(opt);
                            if selected {
                                seen_current = true;
                            }
                            if ui.selectable_label(selected, opt).clicked() {
                                picked = Some(opt.to_string());
                            }
                        }
                        if !current.is_empty() && !seen_current {
                            ui.separator();
                            let _ = ui.selectable_label(true, &current);
                        }
                    });
            });

            if ui
                .add_enabled(!busy, egui::Button::new("▶").min_size(egui::vec2(step_w, 28.0)))
                .clicked()
            {
                if let Some(v) = step_prop_value(kind, &current, 1) {
                    picked = Some(v.to_string());
                }
            }
        });

        let Some(value) = picked else {
            return None;
        };
        if value.eq_ignore_ascii_case(&current) {
            return None;
        }
        match kind {
            PropKind::Iso => self.iso = value.clone(),
            PropKind::Aperture => self.aperture = value.clone(),
            PropKind::Shutter => self.shutter = value.clone(),
        }
        Some((kind, value))
    }

    fn show_identity(&mut self, ui: &mut egui::Ui, bridge: &JobBridge, default_name: &str) {
        if self.identity.is_none() && !self.identity_busy {
            self.identity_busy = true;
            let name = if self.identity_name_edit.is_empty() {
                default_name.to_string()
            } else {
                self.identity_name_edit.clone()
            };
            bridge.load_identity(name);
        }

        ui.label(
            RichText::new("Identité PTP/IP persistante (GUID client + nom affiché sur la caméra).")
                .color(MUTED),
        );
        ui.add_space(8.0);

        if self.identity_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Chargement…");
            });
        }

        if let Some(info) = &self.identity {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Fichier").strong());
                ui.monospace(&info.path);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("GUID").strong());
                ui.monospace(&info.guid_hex);
            });
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("Nom client").strong());
            ui.add(
                egui::TextEdit::singleline(&mut self.identity_name_edit)
                    .desired_width(200.0)
                    .hint_text("dubDSLR"),
            );
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.identity_busy, egui::Button::new("Enregistrer le nom"))
                .clicked()
            {
                self.identity_busy = true;
                bridge.save_identity_name(self.identity_name_edit.clone());
            }
            if ui
                .add_enabled(!self.identity_busy, egui::Button::new("Régénérer le GUID"))
                .clicked()
            {
                self.identity_busy = true;
                let name = if self.identity_name_edit.is_empty() {
                    default_name.to_string()
                } else {
                    self.identity_name_edit.clone()
                };
                bridge.regenerate_identity(name);
            }
        });
    }
}
