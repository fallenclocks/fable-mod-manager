//! Archives that let the player pick options during the install (FOMOD installers).
//!
//! [`prepare_install_or_ask`] unpacks an archive once. When it has options, the caller shows them
//! and calls [`OptionsPlan::plan`], as often as the player changes their mind. The picked files are
//! put together in a folder of their own there, and from then on it is an install like any other.

mod choices;
mod config;
mod files;

use std::fs;
use std::path::{Path, PathBuf};

use crate::archive::{self, ArchiveLimits, StagedSource};
use crate::{
    is_game_running, load_mods_state, plan_payload, read_install_marker, InstallError, InstallPlan,
    StagingDirGuard, UnpackProgress,
};

pub(crate) use choices::lenient_options;
pub use choices::{ChosenGroup, ChosenOptions};
pub use config::{GroupKind, InstallOption, OptionGroup, OptionKind, OptionStep};

use choices::Choices;
use config::{Config, FileState, Surroundings};
use files::Unpacked;

/// What [`prepare_install_or_ask`] found.
#[derive(Debug)]
pub enum Prepared {
    /// Ready for the player's yes.
    Plan(Box<InstallPlan>),
    /// The player has to pick options first.
    Options(Box<OptionsPlan>),
}

/// An unpacked archive that waits for the player to pick options. Dropping it deletes its files.
#[derive(Debug)]
pub struct OptionsPlan {
    mods_dir: PathBuf,
    source_path: PathBuf,
    staged: StagedSource,
    limits: ArchiveLimits,
    unpacked: Unpacked,
    config: Config,
    choices: Choices,
    remembered: bool,
    // Last, so that the files are deleted after everything else is gone.
    _staging: StagingDirGuard,
}

/// Unpacks `source` like [`crate::prepare_install_with`], but hands archives with options back for
/// the player to choose.
pub fn prepare_install_or_ask(
    mods_dir: &Path,
    source: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<Prepared, InstallError> {
    if is_game_running(mods_dir) {
        return Err(InstallError::GameRunning);
    }
    let staging = StagingDirGuard::create(mods_dir)?;
    let extract_dir = staging.path().join("extract");
    let staged = archive::stage_input(source, &extract_dir, limits, progress)?;
    let config_file = find_config(&extract_dir, 0);
    let Some(config_file) = config_file.filter(|_| !archive::looks_like_runtime_archive(&extract_dir))
    else {
        let found = archive::discover_staged_payload(source, &extract_dir)?;
        return plan_payload(mods_dir, source, staging, staged, found).map(|plan| Prepared::Plan(Box::new(plan)));
    };

    let broken = |reason: String| InstallError::BrokenOptions { path: source.to_path_buf(), reason };
    let bytes = fs::read(&config_file).map_err(|e| InstallError::io(&config_file, e))?;
    if bytes.len() as u64 > config::MAX_CONFIG_BYTES {
        return Err(broken("the file that describes them is too big".to_owned()));
    }
    // Sources are named from the folder that holds `fomod`.
    let base = config_file.ancestors().nth(2).unwrap_or(&extract_dir);
    let unpacked = Unpacked::read(base)?;
    let off = load_mods_state(mods_dir).0.off;
    let around = Surroundings {
        library_file: &|segments| {
            let path = segments.iter().fold(mods_dir.to_path_buf(), |path, s| path.join(s));
            match segments.first() {
                Some(mod_id) if path.exists() => {
                    if off.contains(&mod_id.to_lowercase()) {
                        FileState::Inactive
                    } else {
                        FileState::Active
                    }
                }
                _ => FileState::Missing,
            }
        },
        unpacked_file: &|segments| unpacked.file(segments),
    };
    let config = config::read(&archive::decode_xml_text(&bytes), &around).map_err(broken)?;
    if !config.needs.is_empty() {
        return Err(InstallError::OptionsNeedFiles {
            path: source.to_path_buf(),
            needs: config.needs.join(", "),
        });
    }
    let before = unpacked
        .mod_ids()
        .iter()
        .find_map(|id| read_install_marker(&mods_dir.join(id))?.options);
    let choices = Choices::new(&config, before.as_ref());
    Ok(Prepared::Options(Box::new(OptionsPlan {
        mods_dir: mods_dir.to_path_buf(),
        source_path: source.to_path_buf(),
        staged,
        limits: *limits,
        unpacked,
        config,
        choices,
        remembered: before.is_some(),
        _staging: staging,
    })))
}

impl OptionsPlan {
    /// Archive or folder the options are from.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    /// Name of the mod. Empty when the author gave none.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// Whether the mod is installed and its options were taken over.
    #[must_use]
    pub const fn remembers_choices(&self) -> bool {
        self.remembered
    }

    /// Every page, also those that do not show now.
    #[must_use]
    pub fn steps(&self) -> &[OptionStep] {
        &self.config.steps
    }

    /// The pages that have something to show with what is picked now.
    #[must_use]
    pub fn visible_steps(&self) -> Vec<usize> {
        (0..self.config.steps.len())
            .filter(|s| self.choices.is_visible(*s) && !self.config.steps[*s].groups.is_empty())
            .collect()
    }

    /// Whether an option is picked.
    #[must_use]
    pub fn is_picked(&self, step: usize, group: usize, option: usize) -> bool {
        self.choices.is_picked(step, group, option)
    }

    /// What the author says about an option, with what is picked now.
    #[must_use]
    pub fn kind(&self, step: usize, group: usize, option: usize) -> OptionKind {
        self.choices.kind(step, group, option)
    }

    /// Whether the player can't change an option.
    #[must_use]
    pub fn is_locked(&self, step: usize, group: usize, option: usize) -> bool {
        self.choices.is_locked(&self.config, step, group, option)
    }

    /// Picks an option or gives it up. Does nothing where the group does not allow it.
    pub fn pick(&mut self, step: usize, group: usize, option: usize, on: bool) {
        self.choices.pick(&self.config, step, group, option, on);
    }

    /// Whether the player still has to pick something in a group.
    #[must_use]
    pub fn is_unanswered(&self, step: usize, group: usize) -> bool {
        self.choices.is_unanswered(&self.config, step, group)
    }

    /// What is picked now.
    #[must_use]
    pub fn chosen(&self) -> ChosenOptions {
        self.choices.record(&self.config)
    }

    /// Puts the picked files together and makes the plan to install them. Also returns the files
    /// that are in no mod folder and so are left out.
    pub fn plan(&self, progress: &UnpackProgress) -> Result<(InstallPlan, Vec<String>), InstallError> {
        if is_game_running(&self.mods_dir) {
            return Err(InstallError::GameRunning);
        }
        let broken =
            |reason| InstallError::BrokenOptions { path: self.source_path.clone(), reason };
        let picked = self.unpacked.pick(&self.choices.rules(&self.config), &self.limits).map_err(broken)?;

        let staging = StagingDirGuard::create(&self.mods_dir)?;
        let extract_dir = staging.path().join("extract");
        files::put_together(&picked, &extract_dir, progress)?;
        let mut mod_dirs = Vec::new();
        archive::find_mod_roots(&extract_dir, &mut Vec::new(), &mut mod_dirs)?;
        if mod_dirs.is_empty() {
            return Err(InstallError::OptionsWithoutMod(self.source_path.clone()));
        }
        mod_dirs.sort();
        let left_out = picked
            .iter()
            .map(|file| file.place(&extract_dir))
            .filter(|path| !mod_dirs.iter().any(|dir| path.starts_with(dir)))
            .filter_map(|path| Some(path.strip_prefix(&extract_dir).ok()?.display().to_string()))
            .collect();
        let staged = StagedSource {
            archive_name: self.staged.archive_name.clone(),
            sha256: self.staged.sha256.clone(),
            extract_dir,
        };
        let found = archive::DiscoveredPayload::Mods(mod_dirs);
        let mut plan = plan_payload(&self.mods_dir, &self.source_path, staging, staged, found)?;
        plan.options = Some(self.chosen());
        Ok((plan, left_out))
    }
}

/// The `ModuleConfig.xml` of an installer that asks something. One that only describes where the
/// files go is not needed, because the folders of the archive say the same.
fn find_config(dir: &Path, depth: usize) -> Option<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    let named = |path: &Path, name: &str| {
        path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    let folders = || entries.iter().filter(|p| p.is_dir());
    let here = folders().filter(|p| named(p, "fomod")).find_map(|fomod| {
        let mut files = fs::read_dir(fomod).ok()?.flatten().map(|e| e.path());
        files.find(|p| p.is_file() && named(p, "ModuleConfig.xml") && asks_something(p))
    });
    here.or_else(|| {
        let deeper = folders().filter(|p| depth < 3 && !named(p, "fomod") && !named(p, "__MACOSX"));
        deeper.into_iter().find_map(|p| find_config(p, depth + 1))
    })
}

fn asks_something(config: &Path) -> bool {
    let Ok(bytes) = fs::read(config) else {
        return false;
    };
    let text = archive::decode_xml_text(&bytes).to_ascii_lowercase();
    (text.contains("<installsteps") || text.contains("<optionalfilegroups"))
        && (text.contains("<plugin ") || text.contains("<plugin>"))
}

#[cfg(test)]
mod tests;
