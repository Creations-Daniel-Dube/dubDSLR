use dubdslr::manager::BackendKind;
use egui::RichText;

use super::session::{backend_label, JobBridge};
use super::theme::{ACCENT, MUTED, OK};

pub struct ConnectScreen {
    pub host: String,
    pub backend: BackendKind,
    pub client_name: String,
    pub connecting: bool,
}

impl ConnectScreen {
    pub fn new(backend: BackendKind, client_name: String) -> Self {
        Self {
            host: "192.168.15.203".into(),
            // UI default: PTP/IP (EOS R / 6D). CLI `--backend` still overrides.
            backend: if matches!(backend, BackendKind::Auto) {
                BackendKind::Ptpip
            } else {
                backend
            },
            client_name,
            connecting: false,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, bridge: &JobBridge) {
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            ui.heading(RichText::new("dubDSLR").size(32.0).color(ACCENT));
            ui.label(
                RichText::new("Contrôle distant Canon EOS - PTP/IP & CCAPI")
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
                            for kind in [BackendKind::Ptpip, BackendKind::Ccapi, BackendKind::Auto]
                            {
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
                let can_connect = !self.host.trim().is_empty() && !self.connecting;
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
                        "PTP/IP par défaut (EOS R / 6D). Choisissez CCAPI ou Auto si besoin.",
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
                    "Deux modes Wi-Fi sont supportés. Choisissez celui que votre boîtier propose, puis suivez les étapes.",
                )
                .color(MUTED),
            );
            ui.add_space(12.0);

            guide_card(
                ui,
                "PTP/IP",
                "Port TCP 15740 - toutes les Canon Wi-Fi en mode EOS Utility / Remote",
                &[
                    "Boîtiers concernés : EOS 6D / 6D Mark II, 7D / 7D Mark II, 5D Mark III/IV, EOS R / Ra / RP, et la plupart des reflex / hybrides Canon avec Wi-Fi EOS Utility (Mark I, Mark II, etc.).",
                    "Sur la caméra : Wi-Fi -> Commande à distance (EOS Utility) / Remote control.",
                    "Connectez le PC au même réseau (AP caméra ou Wi-Fi infrastructure).",
                    "Premier lien : laissez l'écran d'appairage ouvert sur la caméra.",
                    "Dans dubDSLR : saisissez l'IP, Backend = PTP/IP, puis Connecter.",
                    "Le GUID client est enregistré dans %APPDATA%\\dubDSLR\\identity.toml - les sessions suivantes réutilisent cette identité.",
                ],
                &[
                    "Si la connexion échoue : remettez la caméra en mode appairage EOS Utility.",
                    "Le \"Nom client PTP\" apparaît sur l'écran de la caméra pendant l'appairage.",
                ],
            );

            ui.add_space(12.0);

            guide_card(
                ui,
                "CCAPI",
                "HTTP :8080/ccapi - séries récentes avec Camera Control API",
                &[
                    "Séries typiques : EOS R3, R5 / R5 Mark II, R6 / R6 Mark II, R7, R8, R10, R50, R100, EOS RP, 1D X Mark III, 90D, et certains PowerShot / EOS M compatibles après activation.",
                    "Activez d'abord CCAPI une fois via l'outil Canon (USB + compte développeur).",
                    "Ensuite : Wi-Fi -> Camera Control API apparaît dans le menu.",
                    "Ajoutez une connexion (assistant), même réseau que le PC, puis dans dubDSLR : Backend = CCAPI.",
                    "Aucun appairage GUID n'est requis pour CCAPI.",
                ],
                &[
                    "Sans activation USB, l'entrée \"Camera Control API\" n'existe pas dans le menu.",
                    "Si CCAPI ne répond pas, repassez Backend = PTP/IP.",
                ],
            );

            ui.add_space(12.0);

            egui::Frame::group(ui.style())
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Backend Auto").strong().color(ACCENT));
                    ui.add_space(4.0);
                    ui.label(
                        "Optionnel : tente d'abord PTP/IP, puis bascule sur CCAPI si PTP/IP échoue.",
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Réseau : PC et caméra doivent être sur le même LAN (ou AP caméra). Entrez l'IP manuellement.",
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
