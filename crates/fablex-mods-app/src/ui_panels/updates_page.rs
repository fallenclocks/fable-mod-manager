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
            "Updates",
            &format!(
                "Fable Mod Manager v{current_ver}. FableExt {}.",
                self.fablex_version
            ),
            Some(Section::Settings.label()),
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
                ui.horizontal_wrapped(|ui| {
                    let busy = self.updater.checking || self.updater.installing;
                    // Once an update is found, installing it is the main action.
                    let has_next = self.updater.available_release.is_some()
                        || self.updater.installed_update.is_some();
                    let label = if self.updater.checking {
                        "Checking…"
                    } else {
                        "Check for updates"
                    };
                    let clicked = if has_next {
                        ui.add_enabled(has_backend && !busy, egui::Button::new(label))
                            .clicked()
                    } else {
                        theme::primary_button(
                            ui,
                            p,
                            None,
                            label,
                            has_backend && !busy,
                            if has_backend {
                                "Wait until the current step is done."
                            } else {
                                "Checking for updates is not available here."
                            },
                        )
                        .clicked()
                    };
                    if clicked {
                        do_check_updates = true;
                    }
                    if self.updater.installing {
                        ui.label(
                            RichText::new("Downloading and checking the file…")
                                .color(p.text_secondary),
                        );
                    } else if self.updater.up_to_date_checked && !has_next {
                        ui.label(
                            RichText::new("You have the latest version.").color(p.accent_highlight),
                        );
                    }
                });
                ui.add_space(6.0);
                let mut auto_chk = self.auto_check_updates == Some(true);
                if theme::labeled_pill_toggle(ui, p, &mut auto_chk, "Check automatically on startup")
                    .changed()
                {
                    self.choose_auto_update_check(auto_chk);
                }
                ui.label(
                    RichText::new(format!("Checking contacts GitHub ({repo_slug})."))
                        .size(12.0)
                        .color(p.text_secondary),
                );

                {
                    {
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
                                            "Version {} is installed. Restart to use it.",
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
                                                    "Restart now (v{})",
                                                    inst.version
                                                ))
                                                .strong()
                                                .color(p.on_accent),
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
                                        let mut preview: String =
                                            rel.body.chars().take(420).collect();
                                        if preview.len() < rel.body.len() {
                                            preview.push('…');
                                        }
                                        ui.label(
                                            RichText::new(preview)
                                                .size(12.0)
                                                .color(p.text_secondary),
                                        );
                                    }
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        let can_install = !game_running
                                            && !self.updater.installing
                                            && rel.sha256_download_url.is_some();
                                        if theme::primary_button(
                                            ui,
                                            p,
                                            None,
                                            &format!("Install v{}", rel.version),
                                            can_install,
                                            if game_running {
                                                "Close the game first."
                                            } else if rel.sha256_download_url.is_none() {
                                                "This release has no checksum file, so it cannot be installed safely from here."
                                            } else {
                                                "The update is already being installed."
                                            },
                                        )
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
                    }
                }

                ui.add_space(12.0);
                // Manual checksum check, for files downloaded in a browser.
                egui::CollapsingHeader::new("Advanced")
                    .id_salt("updates_advanced")
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "Check a file you downloaded yourself against its SHA-256 checksum, then put it in place.",
                            )
                            .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Version");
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
                            let lbl = ui.label("Downloaded file");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.package_path)
                                    .desired_width(300.0)
                                    .hint_text("Path to the file"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse…").clicked() {
                                pick_package = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Checksum file");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.manifest_path)
                                    .desired_width(240.0)
                                    .hint_text("Optional .sha256 file"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse .sha256…").clicked() {
                                pick_manifest = true;
                            }
                            if ui.button("Read checksum").clicked() {
                                do_load_manifest = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Expected SHA-256");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.expected_sha256)
                                    .desired_width(320.0)
                                    .hint_text("64 characters"),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Check file")
                                            .strong()
                                            .color(p.on_accent),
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
                                            .size(12.0)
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
                            let lbl = ui.label("Replace this file");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.target_path)
                                    .desired_width(280.0)
                                    .hint_text(
                                        "A .bak copy is kept",
                                    ),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add_enabled(can_apply, egui::Button::new("Replace file"))
                                .on_disabled_hover_text(
                                    "Check the file first, choose which file to replace, and close the game.",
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
                    "Choose the downloaded file first.".to_owned(),
                    None,
                );
            } else {
                match fs::read_to_string(&manifest_p) {
                    Ok(content) => {
                        if let Some(hash) = updater::parse_sha256_manifest(&content, filename) {
                            self.updater.expected_sha256 = hash;
                            self.push_toast(
                                false,
                                format!("Checksum for '{filename}' found."),
                                None,
                            );
                        } else {
                            self.push_toast(
                                true,
                                format!(
                                    "The checksum file has no entry for '{filename}'."
                                ),
                                None,
                            );
                        }
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not read the checksum file: {err}"), None);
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
                    "Choose the downloaded file first.".to_owned(),
                    None,
                );
            } else if expected.is_empty() {
                match updater::sha256_file_hex(&pkg_p) {
                    Ok(actual) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary:
                                "This is the file's checksum. Enter the expected one to compare."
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
                            summary: "The file matches the checksum."
                                .to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    (Ok(actual), Ok(false)) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary: "The file does not match. Do not use it.".to_owned(),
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
                                    "Replaced {}. The old file is kept at {}.",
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
                                format!("Replaced {}.", target.display()),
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
            self.navigate_to_page(Section::Settings.page());
        }
    }
}
