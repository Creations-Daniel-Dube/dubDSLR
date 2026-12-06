use dubdslr::discovery::DiscoveredCamera;
use dubdslr::manager::BackendKind;
use egui::RichText;

use super::session::{backend_label, JobBridge};
use super::theme::{ACCENT, MUTED, OK};

pub struct ConnectScreen {
    pub host: String,
    pub backend: BackendKind,
    pub client_name: String,
    pub cameras: Vec<DiscoveredCamera>,
    pub selected: Option<usize>,
    pub discovering: bool,
    pub connecting: bool,
    pub discover_seconds: u64,
}

impl ConnectScreen {
    pub fn new(backend: BackendKind, client_name: String) -> Self {
        Self {
            host: "192.168.15.203".into(),
            backend,
            client_name,
            cameras: Vec::new(),
            selected: None,
            discovering: false,
            connecting: false,
            discover_seconds: 3,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            ui.heading(RichText::new("dubDSLR").size(32.0).color(ACCENT));
            ui.label(
                RichText::new("Contrôle distant Canon EOS — PTP/IP & CCAPI")
                    .color(MUTED)
                    .size(14.0),
            );
            ui.add_space(12.0);
        });

        let avail_w = ui.available_width();
        let avail_h = ui.available_height();
        let left_w = (avail_w * 0.42).clamp(340.0, 460.0);
        let gap = 16.0_f32;
        let right_w = (avail_w - left_w - gap).max(280.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.show_controls(ui, bridge);
                },
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    show_setup_guide(ui);
                },
            );
        });
    }

    fn show_controls(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        egui::Frame::group(ui.style())
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.heading("Caméras sur le réseau");
                ui.label(
                    RichText::new(
                        "Allumez le Wi-Fi caméra (Remote / EOS Utility ou CCAPI), puis recherchez.",
                    )
                    .color(MUTED)
                    .small(),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    let busy = self.discovering || self.connecting;
                    if ui
                        .add_enabled(!busy, egui::Button::new("Rechercher").fill(ACCENT))
                        .clicked()
                    {
                        self.discovering = true;
                        self.cameras.clear();
                        self.selected = None;
                        bridge.discover(self.discover_seconds);
                    }
                    ui.add(
                        egui::DragValue::new(&mut self.discover_seconds)
                            .range(1..=15)
                            .suffix(" s")
                            .speed(0.2),
                    );
                    if self.discovering {
                        ui.spinner();
                        ui.label("Recherche SSDP…");
                    }
                });

                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        if self.cameras.is_empty() && !self.discovering {
                            ui.label(
                                RichText::new(
                                    "Aucune caméra listée. Vérifiez le même LAN, ou saisissez l’IP manuellement.",
                                )
                                .color(MUTED),
                            );
                        }
                        for (i, cam) in self.cameras.iter().enumerate() {
                            let selected = self.selected == Some(i);
                            let label = format_camera_row(cam);
                            let response = ui.selectable_label(selected, label);
                            if response.clicked() {
                                self.selected = Some(i);
                                self.host = cam.ip.clone();
                            }
                            if response.hovered() {
                                response.on_hover_text(format_camera_tooltip(cam));
                            }
                        }
                    });
            });

        ui.add_space(12.0);

        egui::Frame::group(ui.style())
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.heading("Connexion");
                ui.horizontal(|ui| {
                    ui.label("Hôte / IP");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.host)
                            .desired_width(200.0)
                            .hint_text("192.168.1.40"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Backend");
                    egui::ComboBox::from_id_salt("backend")
                        .selected_text(backend_label(self.backend))
                        .show_ui(ui, |ui| {
                            for kind in [BackendKind::Auto, BackendKind::Ptpip, BackendKind::Ccapi] {
                                ui.selectable_value(&mut self.backend, kind, backend_label(kind));
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Nom client PTP");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.client_name)
                            .desired_width(160.0)
                            .hint_text("dubDSLR"),
                    );
                });

                ui.add_space(8.0);
                let can_connect =
                    !self.host.trim().is_empty() && !self.connecting && !self.discovering;
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            can_connect,
                            egui::Button::new(RichText::new("Connecter").strong()).fill(OK),
                        )
                        .clicked()
                    {
                        self.connecting = true;
                        bridge.connect(
                            self.host.trim().to_string(),
                            self.backend,
                            self.client_name.clone(),
                        );
                    }
                    if self.connecting {
                        ui.spinner();
                        ui.label("Connexion…");
                    }
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Astuce : Auto teste CCAPI puis bascule sur PTP/IP si besoin.",
                    )
                    .color(MUTED)
                    .small(),
                );
            });
    }
}

fn show_setup_guide(ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.heading(RichText::new("Configuration caméra").color(ACCENT));
            ui.label(
                RichText::new(
                    "Deux modes Wi‑Fi sont supportés. Choisissez celui que votre boîtier propose, puis suivez les étapes.",
                )
                .color(MUTED),
            );
            ui.add_space(12.0);

            guide_card(
                ui,
                "PTP/IP",
                "Port TCP 15740 — EOS 6D, ou boîtiers R en mode EOS Utility",
                &[
                    "Sur la caméra : Wi‑Fi → Commande à distance (EOS Utility) / Remote control.",
                    "Connectez le PC au même réseau (AP caméra ou Wi‑Fi infrastructure).",
                    "Premier lien : laissez l’écran d’appairage ouvert sur la caméra.",
                    "Dans dubDSLR : sélectionnez l’IP (ou tapez-la), Backend = Auto ou PTP/IP, puis Connecter.",
                    "Le GUID client est enregistré dans %APPDATA%\\dubDSLR\\identity.toml — les sessions suivantes réutilisent cette identité.",
                ],
                &[
                    "Si la connexion échoue : remettez la caméra en mode appairage EOS Utility.",
                    "Le « Nom client PTP » apparaît sur l’écran de la caméra pendant l’appairage.",
                ],
            );

            ui.add_space(12.0);

            guide_card(
                ui,
                "CCAPI",
                "HTTP :8080/ccapi — RP, R5/R6/R7/R8/R10… (pas l’EOS R 2018)",
                &[
                    "L’EOS R (2018) n’a pas CCAPI : utilisez PTP/IP ci‑dessus (comme la 6D).",
                    "Sur un boîtier compatible : activez d’abord CCAPI une fois via l’outil Canon (USB + compte développeur).",
                    "Ensuite seulement : Wi‑Fi → Camera Control API apparaît dans le menu.",
                    "Ajoutez une connexion (assistant), même réseau que le PC, puis dans dubDSLR : Backend = Auto ou CCAPI.",
                    "Aucun appairage GUID n’est requis pour CCAPI.",
                ],
                &[
                    "Sans activation USB, l’entrée « Camera Control API » n’existe pas dans le menu.",
                    "Si Auto ne trouve pas CCAPI, forcez Backend = PTP/IP (EOS R / 6D).",
                ],
            );

            ui.add_space(12.0);

            egui::Frame::group(ui.style())
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Backend Auto").strong().color(ACCENT));
                    ui.add_space(4.0);
                    ui.label(
                        "Par défaut, dubDSLR sonde d’abord CCAPI. S’il ne répond pas, la session bascule sur PTP/IP avec l’identité locale.",
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Réseau : PC et caméra doivent être sur le même LAN (ou AP caméra). SSDP peut échouer sur certains réseaux — l’IP manuelle reste toujours possible.",
                        )
                        .color(MUTED)
                        .small(),
                    );
                });
        });
}

fn guide_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    steps: &[&str],
    tips: &[&str],
) {
    egui::Frame::group(ui.style())
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.label(RichText::new(title).heading().color(ACCENT));
            ui.label(RichText::new(subtitle).color(MUTED).small());
            ui.add_space(8.0);
            for (i, step) in steps.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    ui.label(
                        RichText::new(format!("{}.", i + 1))
                            .strong()
                            .color(OK),
                    );
                    ui.add(egui::Label::new(*step).wrap());
                });
                ui.add_space(4.0);
            }
            if !tips.is_empty() {
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                for tip in tips {
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new("•").color(MUTED));
                        ui.add(
                            egui::Label::new(RichText::new(*tip).color(MUTED).small()).wrap(),
                        );
                    });
                }
            }
        });
}

fn format_camera_row(cam: &DiscoveredCamera) -> String {
    let mut parts = vec![cam.ip.clone()];
    if let Some(server) = &cam.server {
        parts.push(server.clone());
    }
    parts.join("  ·  ")
}

fn format_camera_tooltip(cam: &DiscoveredCamera) -> String {
    let mut lines = vec![format!("IP: {}", cam.ip)];
    if let Some(loc) = &cam.location {
        lines.push(format!("LOCATION: {loc}"));
    }
    if let Some(usn) = &cam.usn {
        lines.push(format!("USN: {usn}"));
    }
    if let Some(server) = &cam.server {
        lines.push(format!("SERVER: {server}"));
    }
    lines.join("\n")
}
