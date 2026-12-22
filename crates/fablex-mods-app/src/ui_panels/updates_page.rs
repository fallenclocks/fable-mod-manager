//! The Updates page.

use super::*;

impl ModsApp {
    pub(crate) fn render_updates_page(&mut self, ui: &mut Ui, p: &Palette) {
        let current_ver = Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 1,
            patch: 0,
        });
        let game_running = self.is_game_running();

        let close = theme::page_header(
            ui,
            p,
            "Updates & Integrity Verification",
            &format!(
                "Fable Mod Manager v{current_ver}  •  FableExt {}  •  Verified GitHub Releases + offline SHA-256",
                self.fablex_version
            ),
            "Close updates",
        );

        let repo_slug = self
            .update_backend
            .as_ref()
            .map_or(DEFAULT_GITHUB_REPO, |b| b.repo_slug())
            .to_owned();
        let has_backend = self.update_backend.is_some();

        let mut do_check_updates = false;
        let mut install_release: Option<RemoteRelease> = None;
        let mut do_relaunch_exe: Option<PathBuf> = None;

        let mut pick_package = false;
        let mut pick_manifest = false;
        let mut do_load_manifest = false;
        let mut do_verify = false;
        let mut do_apply = false;

        ScrollArea::vertical()
            .id_salt("updates_page_scroll")
            .show(ui, |ui| {
                // 1. Automatic GitHub Releases Card (compact single-header bar when idle)
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(13, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Automatic Updates")
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            theme::badge_pill(
                                ui,
                                &format!("github.com/{repo_slug}"),
                                p.text_secondary,
                                p.bg_input,
                            );
                            let can_check =
                                has_backend && !self.updater.checking && !self.updater.installing;
                            if ui
                                .add_enabled(
                                    can_check,
                                    egui::Button::new(
                                        RichText::new(if self.updater.checking {
                                            "Checking GitHub…"
                                        } else {
                                            "Check for Updates"
                                        })
                                        .size(12.0)
                                        .strong()
                                        .color(if can_check {
                                            Color32::WHITE
                                        } else {
                                            p.text_muted
                                        }),
                                    )
                                    .fill(if can_check { p.accent } else { p.bg_input })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .on_disabled_hover_text(if !has_backend {
                                    "Online update backend is not attached in this environment."
                                } else {
                                    "An update operation is already in progress."
                                })
                                .clicked()
                            {
                                do_check_updates = true;
                            }

                            let mut auto_chk = self.auto_check_updates;
                            if theme::labeled_pill_toggle(
                                ui,
                                p,
                                &mut auto_chk,
                                "Check automatically on startup",
                            )
                            .changed()
                            {
                                self.auto_check_updates = auto_chk;
                                self.notify_auto_update_changed();
                            }

                            if self.updater.checking {
                                theme::badge_pill(ui, "Checking…", p.blue, p.blue_soft);
                            } else if self.updater.installing {
                                theme::badge_pill(
                                    ui,
                                    "Downloading & verifying SHA-256…",
                                    p.gold,
                                    p.gold_soft,
                                );
                            } else if let Some(ref inst) = self.updater.installed_update {
                                theme::badge_pill(
                                    ui,
                                    &format!("Ready: v{}", inst.version),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            } else if let Some(ref rel) = self.updater.available_release {
                                theme::badge_pill(
                                    ui,
                                    &format!("Update available: v{}", rel.version),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            } else if self.updater.up_to_date_checked {
                                theme::badge_pill(
                                    ui,
                                    &format!("Up to date (v{current_ver})"),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            }
                        });

                        if let Some(ref err) = self.updater.remote_error {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(err).size(12.0).color(p.gold));
                                });
                        }

                        if let Some(ref inst) = self.updater.installed_update.clone() {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(p.accent_soft)
                                .stroke(Stroke::new(1.0, p.accent.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(format!(
                                            "Fable Mod Manager v{} was SHA-256 verified and installed!",
                                            inst.version
                                        ))
                                        .strong()
                                        .color(p.accent_highlight),
                                    );
                                    ui.add_space(5.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!(
                                                    "Restart & Launch v{}",
                                                    inst.version
                                                ))
                                                .strong()
                                                .color(Color32::WHITE),
                                            )
                                            .fill(p.accent)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(8)),
                                        )
                                        .clicked()
                                    {
                                        do_relaunch_exe = Some(inst.exe_path.clone());
                                    }
                                });
                        } else if let Some(ref rel) = self.updater.available_release.clone() {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(p.bg_input)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&rel.title)
                                                .size(13.5)
                                                .strong()
                                                .color(p.text_primary),
                                        );
                                        theme::badge_pill(
                                            ui,
                                            &format!("v{current_ver} → v{}", rel.version),
                                            p.accent_highlight,
                                            p.accent_soft,
                                        );
                                        if rel.asset_size_bytes > 0 {
                                            theme::badge_pill(
                                                ui,
                                                &format_bytes(rel.asset_size_bytes),
                                                p.text_secondary,
                                                p.bg_card,
                                            );
                                        }
                                    });
                                    if !rel.body.is_empty() {
                                        ui.add_space(4.0);
                                        let preview = if rel.body.len() > 420 {
                                            format!("{}…", &rel.body[..420])
                                        } else {
                                            rel.body.clone()
                                        };
                                        ui.label(
                                            RichText::new(preview)
                                                .size(11.8)
                                                .color(p.text_secondary),
                                        );
                                    }
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        let can_install = !game_running
                                            && !self.updater.installing
                                            && rel.sha256_download_url.is_some();
                                        if ui
                                            .add_enabled(
                                                can_install,
                                                egui::Button::new(
                                                    RichText::new(format!(
                                                        "Download, Verify & Install v{}",
                                                        rel.version
                                                    ))
                                                    .strong()
                                                    .color(if can_install {
                                                        Color32::WHITE
                                                    } else {
                                                        p.text_muted
                                                    }),
                                                )
                                                .fill(if can_install {
                                                    p.accent
                                                } else {
                                                    p.bg_card
                                                })
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8)),
                                            )
                                            .on_disabled_hover_text(if game_running {
                                                "Close Fable before installing an update."
                                            } else if rel.sha256_download_url.is_none() {
                                                "Release is missing a companion .sha256 manifest required for verified auto-install."
                                            } else {
                                                "Update installation is already running."
                                            })
                                            .clicked()
                                        {
                                            install_release = Some(rel.clone());
                                        }
                                        if !rel.html_url.is_empty() {
                                            ui.hyperlink_to("View on GitHub ↗", &rel.html_url);
                                        }
                                    });
                                });
                        }
                    });

                ui.add_space(6.0);
                // 2. Manual Offline SHA-256 Verification & Atomic Apply Card
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(13, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Manual Offline SHA-256 Verification")
                                .size(13.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Candidate version");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.candidate_version)
                                    .desired_width(140.0)
                                    .hint_text("e.g. 0.2.0"),
                            )
                            .labelled_by(lbl.id);

                            let trimmed = self.updater.candidate_version.trim();
                            if !trimmed.is_empty() {
                                match Version::parse(trimmed) {
                                    Some(cand) if cand.is_newer_than(current_ver) => {
                                        ui.colored_label(
                                            p.accent_highlight,
                                            format!("Update available (v{cand} > v{current_ver})"),
                                        );
                                    }
                                    Some(cand) if cand == current_ver => {
                                        ui.colored_label(p.blue, format!("Up to date (v{cand})"));
                                    }
                                    Some(cand) => {
                                        ui.colored_label(
                                            p.gold,
                                            format!("Older version (v{cand} < v{current_ver})"),
                                        );
                                    }
                                    None => {
                                        ui.colored_label(
                                            p.coral,
                                            "Enter a valid version like 0.2.0 or v0.2.0",
                                        );
                                    }
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Update package path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.package_path)
                                    .desired_width(300.0)
                                    .hint_text("Path to downloaded archive or binary"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse package…").clicked() {
                                pick_package = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Checksum manifest path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.manifest_path)
                                    .desired_width(240.0)
                                    .hint_text("Optional .sha256 file"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse .sha256…").clicked() {
                                pick_manifest = true;
                            }
                            if ui.button("Load manifest").clicked() {
                                do_load_manifest = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Expected SHA-256");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.expected_sha256)
                                    .desired_width(320.0)
                                    .hint_text("64-character hex digest (optional to compute only)"),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Verify SHA-256")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                do_verify = true;
                            }
                        });

                        if let Some(ref res) = self.updater.verification {
                            ui.add_space(4.0);
                            let (fill, col) = if res.verified {
                                (p.accent_soft, p.accent_highlight)
                            } else {
                                (p.coral_soft, p.coral)
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0, col.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.colored_label(col, RichText::new(&res.summary).strong());
                                    ui.label(
                                        RichText::new(format!("SHA-256: {}", res.actual_hex))
                                            .size(11.5)
                                            .monospace(),
                                    );
                                });
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);

                        let can_apply = !game_running
                            && !self.updater.target_path.trim().is_empty()
                            && self
                                .updater
                                .verification
                                .as_ref()
                                .is_some_and(|v| v.verified);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Target file path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.target_path)
                                    .desired_width(280.0)
                                    .hint_text(
                                        "Optional target file to replace atomically (.bak kept)",
                                    ),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add_enabled(can_apply, egui::Button::new("Apply verified update"))
                                .on_disabled_hover_text(
                                    "Verify the package SHA-256 against an expected hash and enter a target path first (while the game is closed).",
                                )
                                .clicked()
                            {
                                do_apply = true;
                            }
                        });
                    });

                // 3. FableExt itself
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let status = self.fableext_status();
                    ui.label(match (&status.version, &status.update_available) {
                        (_, Some(new)) => format!("FableExt {new} is available."),
                        (Some(v), None) => format!("FableExt {v} is installed in your game."),
                        (None, None) => "FableExt loads your mods into the game.".to_owned(),
                    });
                    if ui.button(self.fableext_button_label()).clicked() {
                        self.open_fableext_setup();
                    }
                });
            });

        if do_check_updates {
            self.start_remote_update_check(ui.ctx(), false);
        }
        if let Some(rel) = install_release {
            self.start_remote_update_install(ui.ctx(), rel);
        }
        if let Some(exe_path) = do_relaunch_exe {
            if let Some(ref backend) = self.update_backend.clone() {
                match backend.relaunch_exe(&exe_path) {
                    Ok(()) => {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(err) => {
                        self.push_toast(true, err, None);
                    }
                }
            }
        }

        if pick_package {
            if let Some(path) = self
                .platform
                .pick_any_file("Choose downloaded update package")
            {
                self.updater.package_path = path.display().to_string();
                self.updater.verification = None;
            }
        }

        if pick_manifest {
            if let Some(path) = self.platform.pick_any_file("Choose .sha256 checksum file") {
                self.updater.manifest_path = path.display().to_string();
                do_load_manifest = true;
            }
        }

        if do_load_manifest {
            let manifest_p = PathBuf::from(self.updater.manifest_path.trim());
            let pkg_p = PathBuf::from(self.updater.package_path.trim());
            let filename = pkg_p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if filename.is_empty() {
                self.push_toast(
                    true,
                    "Choose the update package path before loading its checksum from a .sha256 manifest.".to_owned(),
                    None,
                );
            } else {
                match fs::read_to_string(&manifest_p) {
                    Ok(content) => {
                        if let Some(hash) = updater::parse_sha256_manifest(&content, filename) {
                            self.updater.expected_sha256 = hash;
                            self.push_toast(
                                false,
                                format!("Loaded expected SHA-256 for '{filename}'."),
                                None,
                            );
                        } else {
                            self.push_toast(
                                true,
                                format!(
                                    "No matching SHA-256 entry for '{filename}' found in manifest."
                                ),
                                None,
                            );
                        }
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not read manifest: {err}"), None);
                    }
                }
            }
        }

        if do_verify {
            let pkg_p = PathBuf::from(self.updater.package_path.trim());
            let expected = self.updater.expected_sha256.trim().to_owned();
            if pkg_p.as_os_str().is_empty() {
                self.push_toast(
                    true,
                    "Enter or browse an update package path.".to_owned(),
                    None,
                );
            } else if expected.is_empty() {
                match updater::sha256_file_hex(&pkg_p) {
                    Ok(actual) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary:
                                "Computed file digest (enter Expected SHA-256 to verify a match)."
                                    .to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not hash package: {err}"), None);
                    }
                }
            } else {
                match (
                    updater::sha256_file_hex(&pkg_p),
                    updater::verify_sha256(&pkg_p, &expected),
                ) {
                    (Ok(actual), Ok(true)) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: true,
                            actual_hex: actual,
                            summary: "SHA-256 verified — package matches expected checksum."
                                .to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    (Ok(actual), Ok(false)) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary: "SHA-256 mismatch — do not apply this file.".to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    (Err(err), _) | (_, Err(err)) => {
                        self.push_toast(true, format!("Could not verify package: {err}"), None);
                    }
                }
            }
        }

        if do_apply {
            if let Some(ref res) = self.updater.verification {
                if res.verified {
                    let target = Path::new(self.updater.target_path.trim());
                    match updater::apply_with_backup(&res.package_path, target) {
                        Ok(Some(bak)) => {
                            self.updater.verification = None;
                            self.push_toast(
                                false,
                                format!(
                                    "Applied verified update to {} (rollback backup saved at {}).",
                                    target.display(),
                                    bak.display()
                                ),
                                None,
                            );
                        }
                        Ok(None) => {
                            self.updater.verification = None;
                            self.push_toast(
                                false,
                                format!("Applied verified update to {}.", target.display()),
                                None,
                            );
                        }
                        Err(err) => {
                            self.push_toast(true, format!("Could not apply update: {err}"), None);
                        }
                    }
                }
            }
        }

        if close {
            self.active_page = ActivePage::Mods;
        }
    }
}
