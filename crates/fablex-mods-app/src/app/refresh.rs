//! Re-reading the mod library, logs and game status from disk.

use super::*;

impl ModsApp {
    /// Refreshes installed mod inventory, load order, dependency graph, disk storage, conflicts,
    /// format badges, categories, bisector session, Clean Vanilla state, Game-Update Shield, and
    /// ID-table status.
    pub fn refresh_all(&mut self) {
        self.last_refresh = Instant::now();
        self.install_status = inspect_game_root(self.game_dir.as_deref());
        self.refresh_fableext_status();

        let Some(mods_dir) = self.mods_dir.clone() else {
            self.report = None;
            self.loadouts.clear();
            self.log_entries.clear();
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.explicit_load_order = None;
            self.mod_layout = ModLayout::default();
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.game_update_status = GameUpdateStatus::NoExecutable;
            self.id_table_status = "Not selected".to_owned();
            return;
        };

        if !mods_dir.is_dir() {
            self.report = None;
            self.loadouts.clear();
            self.log_entries.clear();
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.explicit_load_order = None;
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.game_update_status = GameUpdateStatus::NoExecutable;
            self.id_table_status = match self.install_status {
                InstallStatus::Vanilla => "Vanilla (not set up)".to_owned(),
                _ => "FableExtMods missing".to_owned(),
            };
            return;
        }

        match list_mods(&mods_dir) {
            Ok(rep) => self.report = Some(rep),
            Err(err) => {
                self.push_toast(true, format!("Could not read mods: {err}"), None);
            }
        }

        self.explicit_load_order = read_load_order_ids(&mods_dir);
        self.mod_layout = load_layout(&mods_dir);
        self.loadouts = list_loadouts(&mods_dir);
        self.bisect_session = bisector::load_session(&mods_dir);
        self.vanilla_unmounted = vanilla_restore::is_unmounted(&mods_dir);
        self.dependency_graph = compute_dependency_graph(&mods_dir);
        self.history_entries = history::load_history(&mods_dir);
        self.tools.save_snapshots = power_tools::list_save_snapshots(&mods_dir);

        let ordered = self.ordered_mod_entries();
        self.global_config_index = global_config::build_global_config_index(&mods_dir, &ordered);
        self.tools.security_audits = power_tools::audit_installed_mods(&ordered);
        let ordered_ids: Vec<String> = ordered.iter().map(|m| m.mod_id.clone()).collect();
        self.out_of_order_mods = self.dependency_graph.out_of_order_mods(&ordered_ids);

        let storage_pairs: Vec<(String, PathBuf)> = ordered
            .iter()
            .map(|m| (m.mod_id.clone(), m.path.clone()))
            .collect();
        self.storage_summary = mod_insights::compute_storage_summary(&mods_dir, &storage_pairs);

        let scan_mods: Vec<ConflictScanMod> = ordered
            .iter()
            .map(|m| ConflictScanMod {
                mod_id: m.mod_id.clone(),
                path: m.path.clone(),
                enabled: !m.player_off,
            })
            .collect();
        self.conflict_report = conflicts::analyze_conflicts(&scan_mods);
        self.mod_disabled_deps.clear();
        self.mod_formats.clear();
        for m in &ordered {
            let tags =
                mod_formats::detect_mod_formats(&m.path, m.trust_level == ModTrustLevel::Native);
            self.mod_formats.insert(m.mod_id.clone(), tags);
            if !m.player_off {
                let dep_res = inspect_mod_dependencies(&mods_dir, &m.mod_id);
                if !dep_res.disabled_deps.is_empty() {
                    self.mod_disabled_deps
                        .insert(m.mod_id.clone(), dep_res.disabled_deps);
                }
            }
        }

        if let Some(ref cur) = self.selected_mod_id {
            if !ordered.iter().any(|m| &m.mod_id == cur) {
                self.selected_mod_id = ordered.first().map(|m| m.mod_id.clone());
                self.reload_selected_mod_config();
            }
        } else if let Some(first) = ordered.first() {
            self.selected_mod_id = Some(first.mod_id.clone());
            self.reload_selected_mod_config();
        }

        if !self.in_sample_mode {
            if let Some(ref game_dir) = self.game_dir {
                self.game_update_status = update_shield::check_game_update(game_dir, &mods_dir)
                    .unwrap_or(GameUpdateStatus::NoExecutable);
            }
        } else {
            self.game_update_status = GameUpdateStatus::NoExecutable;
        }

        self.refresh_logs();
        self.refresh_id_table_status();
    }

    pub(crate) fn refresh_logs(&mut self) {
        if let Some(ref mods_dir) = self.mods_dir {
            self.log_entries = log_viewer::read_recent_entries(mods_dir, 500);
        } else {
            self.log_entries.clear();
        }
    }

    pub(super) fn refresh_id_table_status(&mut self) {
        if self.in_sample_mode {
            self.id_table_status = "Sample mode".to_owned();
            return;
        }
        let Some(ref game_dir) = self.game_dir else {
            self.id_table_status = "Not selected".to_owned();
            return;
        };
        let doc = run_doctor(&DoctorOptions {
            game_dir: Some(game_dir.clone()),
            mods_dir: self.mods_dir.clone(),
            exe: None,
            mod_manager: Some(ModManager::Auto),
            no_hash: true,
            reset_asset_strikes: false,
        });
        if let Some(check) = doc.checks.iter().find(|c| c.id == "id_table") {
            let tag = match check.status {
                Status::Ok => "OK",
                Status::Warn => "Warning",
                Status::Fail => "Mismatch",
                Status::Info => "Info",
            };
            self.id_table_status = format!("{tag}: {}", check.title);
        } else {
            self.id_table_status = "Unknown".to_owned();
        }
    }
}
