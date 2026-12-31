//! Which mods have changes that no longer fit the game's files, above all after a game update.
//!
//! FableExt skips such a change when the game starts and only says so in its log. This makes the
//! same comparison without the game running. Nothing is written.

use std::collections::BTreeMap;
use std::path::Path;

use fablex_bxml::check_mods_dir;
use fablex_cli::commands::check::open_game_files;
use fablex_scene::{ErrorCode, SceneCheckOptions};

/// One change that FableExt would skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Misfit {
    /// The game file it is for.
    pub(crate) file: String,
    /// The file is there and looks different. Otherwise it was not found or cannot be read.
    pub(crate) file_changed: bool,
    /// What FableExt says about it, for the author of the mod.
    pub(crate) detail: String,
}

/// How the mods that are on fit the game's files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GameFit {
    /// Changes that do not fit, by mod, in load order.
    pub(crate) misfits: Vec<(String, Vec<Misfit>)>,
    /// Game files that were compared.
    pub(crate) compared: usize,
    /// Databases, which FableExt can only compare in the running game.
    pub(crate) not_compared: usize,
}

/// Compares the data changes of the mods that are on with the files in `game_dir`. Slow: it
/// searches the whole game folder.
pub(crate) fn compare(game_dir: &Path, mods_dir: &Path) -> Result<GameFit, String> {
    let files = open_game_files(game_dir, mods_dir)?;
    let options = SceneCheckOptions {
        originals: Some(files.clone()),
        live_databases: true,
        excluded_mods: fablex_install::load_mods_state(mods_dir).0.off,
        runtime_manifest_mode: true,
        ..SceneCheckOptions::default()
    };
    let outcome = check_mods_dir(mods_dir, &options);

    let mut by_mod: BTreeMap<String, Vec<Misfit>> = BTreeMap::new();
    for found in outcome.report.diagnostics {
        if !matches!(found.code, ErrorCode::FxW217 | ErrorCode::FxW218) {
            continue;
        }
        let Some(mod_id) = found.mods.first() else {
            continue;
        };
        // "<patch> of mod '<id>' …, because … '<file>' …"
        let file = found
            .what
            .split_once(&format!("of mod '{mod_id}'"))
            .and_then(|(_, rest)| rest.split('\'').nth(if rest.contains("the game's '") { 2 } else { 1 }))
            .unwrap_or("a game file")
            .to_owned();
        by_mod.entry(mod_id.clone()).or_default().push(Misfit {
            file,
            file_changed: found.code == ErrorCode::FxW218,
            detail: format!("{}\n{}", found.what, found.why),
        });
    }
    let order = &outcome.report.load_order;
    let mut misfits: Vec<_> = by_mod.into_iter().collect();
    misfits.sort_by_key(|(id, _)| order.iter().position(|o| o == id));
    Ok(GameFit {
        misfits,
        compared: outcome.traces.keys().filter(|target| files.has_found(target)).count(),
        not_compared: outcome.database_plans.len(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use fablex_bxml::data_to_bxml_document;
    use fablex_scene::{DataDocument, DataNode, TypedValue};
    use tempfile::TempDir;

    use super::*;

    pub(crate) const FILE: &str = "Media/Data/Items.bxml";

    /// Writes the game's list of items, with one sword called `sword`.
    pub(crate) fn write_items(game: &Path, sword: &str) {
        let mut item = DataNode::new("Weapon");
        item.attributes.insert("id".into(), TypedValue::String(sword.into()));
        item.attributes.insert("damage".into(), TypedValue::I32(10));
        let mut root = DataNode::new("Items");
        root.children.push(item);
        let bytes = data_to_bxml_document(&DataDocument::new(root)).unwrap().to_bytes().unwrap();
        fs::create_dir_all(game.join("Media/Data")).unwrap();
        fs::write(game.join(FILE), bytes).unwrap();
    }

    /// Installs a mod that makes the iron sword in `target` stronger.
    pub(crate) fn add_patch(game: &Path, id: &str, target: &str) {
        let dir = game.join("FableExtMods").join(id);
        fs::create_dir_all(dir.join("patches")).unwrap();
        let manifest = serde_json::json!({
            "schema_version": 1, "mod_id": id, "name": id, "version": "1.0.0",
            "author": "tests", "description": "A test mod."
        });
        fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        let patch = serde_json::json!({
            "schema_version": 1, "target": target, "operations":
                [{"op": "add", "path": "Items/Weapon[@id='sword_iron']/@damage", "value": 5}]
        });
        fs::write(dir.join("patches/p.patch.json"), patch.to_string()).unwrap();
    }

    fn look(game: &TempDir) -> GameFit {
        compare(game.path(), &game.path().join("FableExtMods")).unwrap()
    }

    #[test]
    fn an_update_that_renames_something_is_found_and_mods_that_are_off_are_left_out() {
        let game = TempDir::new().unwrap();
        write_items(game.path(), "sword_iron");
        add_patch(game.path(), "stronger", FILE);
        let fits = look(&game);
        assert_eq!((fits.misfits.len(), fits.compared, fits.not_compared), (0, 1, 0));

        write_items(game.path(), "sword_iron_v2");
        let after = look(&game);
        let [(id, changes)] = after.misfits.as_slice() else {
            panic!("{after:?}");
        };
        assert_eq!((id.as_str(), changes.len()), ("stronger", 1));
        assert_eq!((changes[0].file.as_str(), changes[0].file_changed), (FILE, true));

        let mods = game.path().join("FableExtMods");
        fablex_install::set_mod_enabled(&mods, "stronger", false).unwrap();
        assert_eq!(look(&game), GameFit::default());
    }

    #[test]
    fn a_file_the_game_does_not_have_is_told_apart() {
        let game = TempDir::new().unwrap();
        write_items(game.path(), "sword_iron");
        add_patch(game.path(), "lost", "Media/Data/Gone.bxml");
        let found = look(&game);
        let change = &found.misfits[0].1[0];
        assert_eq!((change.file.as_str(), change.file_changed), ("Media/Data/Gone.bxml", false));
        assert_eq!(found.compared, 0);
    }
}
