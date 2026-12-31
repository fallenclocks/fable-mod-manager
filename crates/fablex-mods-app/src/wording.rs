//! Counts, lists of names, and mod problems in plain sentences.

use fablex_cli::codes;

/// Mod IDs and the names of those mods.
pub(crate) struct ModNames(pub(crate) std::collections::BTreeMap<String, String>);

impl ModNames {
    /// The name of a mod, or its ID when it is not installed.
    pub(crate) fn of<'a>(&'a self, id: &'a str) -> &'a str {
        self.0.get(id).map_or(id, String::as_str)
    }

    /// Whether the name or the ID contains `needle`, which is in lower case.
    pub(crate) fn matches(&self, id: &str, needle: &str) -> bool {
        id.to_ascii_lowercase().contains(needle) || self.of(id).to_ascii_lowercase().contains(needle)
    }
}

/// "1 mod", "3 mods".
pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "A", "A and B", "A, B and 3 more".
pub(crate) fn names<S: AsRef<str>>(all: &[S]) -> String {
    match all {
        [] => String::new(),
        [a] => a.as_ref().to_owned(),
        [a, b] => format!("{} and {}", a.as_ref(), b.as_ref()),
        [a, b, c] => format!("{}, {} and {}", a.as_ref(), b.as_ref(), c.as_ref()),
        [a, b, rest @ ..] => format!("{}, {} and {} more", a.as_ref(), b.as_ref(), rest.len()),
    }
}

/// A problem with a mod, in words for players.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Problem {
    /// What is wrong.
    pub(crate) text: String,
    /// What the player can do about it.
    pub(crate) fix: String,
}

/// Says in plain words what FableExt's check reports. `name` turns a mod ID into its name.
/// The report itself is written for mod authors, so it only goes into tooltips and copies.
pub(crate) fn problem(
    code: &str,
    what: &str,
    why: &str,
    name: &dyn Fn(&str) -> String,
) -> Problem {
    let quoted: Vec<&str> = what.split('\'').skip(1).step_by(2).collect();
    let arg = |i: usize| quoted.get(i).map(|id| name(id));
    let say = |text: String, fix: String| Problem { text, fix };
    match (code, arg(0), arg(1)) {
        ("FX-E209", Some(a), Some(b)) if what.contains("cannot be used together") => say(
            format!("{a} and {b} do not work together."),
            "The one that loads first stays on. To use the other one, switch the first one off.".to_owned(),
        ),
        ("FX-E102", Some(a), Some(b)) if why.contains("is not installed") => {
            say(format!("{a} needs {b}, which is not installed."), format!("Install {b} too."))
        }
        ("FX-E102", Some(a), Some(b)) if what.contains("is missing required") => say(
            format!("{a} needs {b}, which is switched off or can't load."),
            format!("Switch {b} on."),
        ),
        ("FX-E102", Some(a), Some(b)) => say(
            format!("{a} does not work with the version of {b} that you have."),
            format!("Update {b}."),
        ),
        ("FX-E101", Some(a), _) if what.contains("is installed more than once") => say(
            format!("{a} is installed more than once. The newest copy is used."),
            "Delete the older folder of the mod.".to_owned(),
        ),
        ("FX-E101", Some(a), _) if what.contains("missing manifest") => say(
            format!("{a} is not a complete mod: its manifest.json is missing."),
            "Remove it and install it again from a new download.".to_owned(),
        ),
        ("FX-E101", Some(a), _) => say(
            format!("{a} has a mistake in its manifest.json, so it can't load."),
            "Look for an update of the mod, or tell its author.".to_owned(),
        ),
        ("FX-E103", Some(a), _) => say(
            format!("{a} was not made for your version of the game."),
            "Look for an update of the mod.".to_owned(),
        ),
        ("FX-E104", ..) => {
            // "… cycle detected involving: a, b"
            let ids = what.rsplit(": ").next().unwrap_or_default();
            let all: Vec<String> = ids.split(", ").map(name).collect();
            say(
                format!("{} each say they must load after the other.", names(&all)),
                "Switch one of them off.".to_owned(),
            )
        }
        ("FX-E108", Some(a), _) => say(
            format!("{a} was made for a different version of FableExt."),
            "Update FableExt and the mod.".to_owned(),
        ),
        ("FX-E109" | "FX-E111", ..) => say(
            format!(
                "{} needs a part of the game that FableExt can't use yet.",
                arg(1).unwrap_or_else(|| "This mod".to_owned())
            ),
            "Update FableExt, or switch the mod off until then.".to_owned(),
        ),
        ("FX-E110", Some(a), Some(_)) => {
            let provider = name(quoted[1].split('/').next().unwrap_or_default());
            say(
                format!("{a} needs {provider}, which is missing, off or too old."),
                format!("Install or update {provider}."),
            )
        }
        _ => {
            let Some(help) = codes::lookup(code) else {
                return say(what.to_owned(), String::new());
            };
            let who = match arg(0) {
                Some(a) => format!("{}: {a}.", help.title),
                None => format!("{}.", help.title),
            };
            say(who, "Look for an update of the mod.".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_names_read_like_sentences() {
        assert_eq!(count(1, "mod", "mods"), "1 mod");
        assert_eq!(count(0, "mod", "mods"), "0 mods");
        assert_eq!(names(&["A"]), "A");
        assert_eq!(names(&["A", "B"]), "A and B");
        assert_eq!(names(&["A", "B", "C"]), "A, B and C");
        assert_eq!(names(&["A", "B", "C", "D"]), "A, B and 2 more");
    }

    /// Nobody has to remember these rules when a text is added.
    #[test]
    fn texts_have_no_shortcut_plurals_or_british_spelling() {
        fn visit(dir: &std::path::Path, bad: &mut Vec<String>) {
            for item in std::fs::read_dir(dir).unwrap().flatten() {
                let path = item.path();
                if path.is_dir() {
                    visit(&path, bad);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("wording.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (n, line) in text.lines().enumerate() {
                    let code = line.trim_start();
                    let shown = code.contains('"') && !code.starts_with("//");
                    let plural = ["d(s)", "e(s)", "t(s)", "m(s)", "r(s)", "g(s)", "k(s)", "l(s)", "h(es)"];
                    let british = ["avourite", "ractise", "olour", "ecognise", "rganise", "ehaviour"];
                    if shown && plural.iter().chain(&british).any(|b| code.contains(b)) {
                        bad.push(format!("{}:{}: {code}", path.display(), n + 1));
                    }
                }
            }
        }
        let mut bad = Vec::new();
        visit(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn problems_are_said_in_plain_words_with_names() {
        let name = |id: &str| match id {
            "night_sky" => "Night Sky".to_owned(),
            other => other.to_owned(),
        };
        let text = |code, what, why| problem(code, what, why, &name).text;
        assert_eq!(
            text(
                "FX-E102",
                "Mod 'night_sky' is missing required dependency 'core' (^1.0)",
                "Required dependency 'core' is not installed.",
            ),
            "Night Sky needs core, which is not installed."
        );
        assert_eq!(
            text(
                "FX-E108",
                "Mod 'night_sky' requires C ABI '9.0' but this host supports '1.0'",
                "abi_version is too new",
            ),
            "Night Sky was made for a different version of FableExt."
        );
        assert_eq!(
            text("FX-E104", "Dependency/load_after/load_before cycle detected involving: night_sky, b", ""),
            "Night Sky and b each say they must load after the other."
        );
        assert_eq!(
            text("FX-E111", "Required capability 'ui.draw' is absent for mod 'night_sky'", ""),
            "Night Sky needs a part of the game that FableExt can't use yet."
        );
        assert_eq!(
            text("FX-E209", "Mods 'night_sky' and 'b' cannot be used together", ""),
            "Night Sky and b do not work together."
        );
        assert_eq!(
            text("FX-E101", "Mod 'night_sky' is installed more than once: 'a' (2.0.0) is used, 'b' (1.0.0) is ignored", ""),
            "Night Sky is installed more than once. The newest copy is used."
        );
        for code in ["FX-E101", "FX-E102", "FX-E103", "FX-E108", "FX-E109", "FX-E110", "FX-E201"] {
            let said = problem(code, "Mod 'night_sky' and 'x/y' failed", "", &name);
            for jargon in ["ABI", "abi_version", "FX-", "SemVer"] {
                assert!(!said.text.contains(jargon) && !said.fix.contains(jargon), "{said:?}");
            }
        }
    }
}
