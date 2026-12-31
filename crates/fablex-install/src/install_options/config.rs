//! Reads `fomod/ModuleConfig.xml`, the installer that `fablex pack` makes from `fomod.toml`.
//!
//! The file comes from a stranger. Every path in it goes through the same checks as the names in
//! an archive, and everything that can be long has a limit.

use std::collections::HashMap;
use std::path::PathBuf;

use roxmltree::{Document, Node, ParsingOptions};

use crate::archive::validate_entry_path;
use crate::loadouts::clean_text;

/// Largest accepted `ModuleConfig.xml`.
pub(super) const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_XML_NODES: u32 = 200_000;
const MAX_STEPS: usize = 200;
const MAX_OPTIONS: usize = 1_000;
const MAX_RULES: usize = 20_000;
/// How deep conditions may be inside each other.
const MAX_CONDITION_DEPTH: usize = 16;
const MAX_NAME_CHARS: usize = 160;
const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// How many options of a group can be picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    /// Exactly one.
    One,
    /// One or none.
    AtMostOne,
    /// One or more.
    AtLeastOne,
    /// Any number.
    Any,
    /// All of them, always.
    All,
}

/// What the author says about an option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// Up to the player.
    Optional,
    /// Picked at first.
    Recommended,
    /// Always picked.
    Required,
    /// Can't be picked.
    NotUsable,
    /// Can be picked, but may not work.
    MayNotWork,
}

/// One page of options.
#[derive(Debug)]
pub struct OptionStep {
    /// Title of the page.
    pub name: String,
    /// The groups on it.
    pub groups: Vec<OptionGroup>,
    pub(super) visible: Condition,
}

/// Options that belong together.
#[derive(Debug)]
pub struct OptionGroup {
    /// Heading.
    pub name: String,
    /// How many can be picked.
    pub kind: GroupKind,
    /// What can be picked.
    pub options: Vec<InstallOption>,
}

/// One thing the player can pick.
#[derive(Debug)]
pub struct InstallOption {
    /// Label.
    pub name: String,
    /// Longer text, may be empty.
    pub description: String,
    /// An unpacked file that should be a picture. Nobody has looked into it yet.
    pub image: Option<PathBuf>,
    pub(super) files: Vec<FileRule>,
    pub(super) flags: Vec<(String, String)>,
    pub(super) kind: OptionKind,
    /// The first one that is true replaces `kind`.
    pub(super) kind_when: Vec<(Condition, OptionKind)>,
}

/// Copies a file, or everything in a folder.
#[derive(Debug)]
pub(super) struct FileRule {
    /// Below the folder that holds `fomod`. Empty for that folder itself.
    pub source: Vec<String>,
    /// Below `FableExtMods`. Empty for that folder itself.
    pub destination: Vec<String>,
    pub is_folder: bool,
    pub priority: i32,
    /// Copied even when the option is not picked.
    pub always: bool,
    /// Copied when the option could be picked.
    pub if_usable: bool,
}

/// When something applies.
#[derive(Debug)]
pub(super) enum Condition {
    /// Does not depend on what the player picks.
    Known(bool),
    Flag(String, String),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

impl Condition {
    pub(super) fn holds(&self, flags: &HashMap<&str, &str>) -> bool {
        match self {
            Self::Known(yes) => *yes,
            Self::Flag(name, value) => flags.get(name.as_str()).copied().unwrap_or("") == value,
            Self::All(parts) => parts.iter().all(|c| c.holds(flags)),
            Self::Any(parts) => parts.iter().any(|c| c.holds(flags)),
        }
    }
}

/// Whether a file is in the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileState {
    Active,
    Inactive,
    Missing,
}

/// The whole installer.
#[derive(Debug)]
pub(super) struct Config {
    pub name: String,
    pub steps: Vec<OptionStep>,
    pub required: Vec<FileRule>,
    pub conditional: Vec<(Condition, Vec<FileRule>)>,
    /// Files the library must have, empty when all is well.
    pub needs: Vec<String>,
}

/// What the reader asks about the world outside the XML.
pub(super) struct Surroundings<'a> {
    /// State of a file below `FableExtMods`.
    pub library_file: &'a dyn Fn(&[String]) -> FileState,
    /// An unpacked file, by its path below the folder that holds `fomod`.
    pub unpacked_file: &'a dyn Fn(&[String]) -> Option<PathBuf>,
}

struct Reader<'a> {
    around: &'a Surroundings<'a>,
    options: usize,
    rules: usize,
    needs: Vec<String>,
}

pub(super) fn read(xml: &str, around: &Surroundings<'_>) -> Result<Config, String> {
    let limits = ParsingOptions { allow_dtd: false, nodes_limit: MAX_XML_NODES, ..Default::default() };
    let doc = Document::parse_with_options(xml, limits).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let mut reader = Reader { around, options: 0, rules: 0, needs: Vec::new() };

    let mut needs = Vec::new();
    if let Some(node) = child(root, "moduleDependencies") {
        if !reader.conditions(node, 0)?.holds(&HashMap::new()) {
            needs = std::mem::take(&mut reader.needs);
            if needs.is_empty() {
                needs.push("something its installer does not name".to_owned());
            }
        }
    }
    let required = match child(root, "requiredInstallFiles") {
        Some(node) => reader.rules(node)?,
        None => Vec::new(),
    };
    let mut steps = Vec::new();
    if let Some(list) = child(root, "installSteps") {
        for node in in_order(list, "installStep") {
            steps.push(reader.step(node)?);
        }
    } else if child(root, "optionalFileGroups").is_some() {
        // Older installers have a single page without a name.
        steps.push(OptionStep {
            name: String::new(),
            groups: reader.groups(root)?,
            visible: Condition::Known(true),
        });
    }
    if steps.len() > MAX_STEPS {
        return Err(format!("it has more than {MAX_STEPS} pages"));
    }
    let mut conditional = Vec::new();
    let patterns = child(root, "conditionalFileInstalls").and_then(|n| child(n, "patterns"));
    for pattern in patterns.iter().flat_map(|n| children(*n, "pattern")) {
        let when = reader.when(pattern)?;
        if let Some(files) = child(pattern, "files") {
            conditional.push((when, reader.rules(files)?));
        }
    }
    let name = child(root, "moduleName").map(name_text).unwrap_or_default();
    Ok(Config { name, steps, required, conditional, needs })
}

impl Reader<'_> {
    fn step(&mut self, node: Node<'_, '_>) -> Result<OptionStep, String> {
        let visible = match child(node, "visible") {
            // The conditions are in <visible> itself or in a <dependencies> in it.
            Some(v) => self.conditions(v, 0)?,
            None => Condition::Known(true),
        };
        Ok(OptionStep { name: name_of(node), groups: self.groups(node)?, visible })
    }

    fn groups(&mut self, parent: Node<'_, '_>) -> Result<Vec<OptionGroup>, String> {
        let Some(list) = child(parent, "optionalFileGroups") else {
            return Ok(Vec::new());
        };
        let mut groups = Vec::new();
        for node in in_order(list, "group") {
            let raw = attribute(node, "type").unwrap_or_default();
            let kind = match raw {
                "SelectExactlyOne" => GroupKind::One,
                "SelectAtMostOne" => GroupKind::AtMostOne,
                "SelectAtLeastOne" => GroupKind::AtLeastOne,
                "SelectAny" => GroupKind::Any,
                "SelectAll" => GroupKind::All,
                _ => return Err(format!("unknown kind of group '{}'", clean_text(raw, 40))),
            };
            let mut options = Vec::new();
            if let Some(plugins) = child(node, "plugins") {
                for plugin in in_order(plugins, "plugin") {
                    self.options += 1;
                    if self.options > MAX_OPTIONS {
                        return Err(format!("it has more than {MAX_OPTIONS} options"));
                    }
                    options.push(self.option(plugin)?);
                }
            }
            if !options.is_empty() {
                groups.push(OptionGroup { name: name_of(node), kind, options });
            }
        }
        Ok(groups)
    }

    fn option(&mut self, node: Node<'_, '_>) -> Result<InstallOption, String> {
        let image = child(node, "image")
            .and_then(|n| attribute(n, "path"))
            .filter(|raw| !raw.trim().is_empty())
            .map(|raw| path(raw, "image"))
            .transpose()?
            .and_then(|segments| (self.around.unpacked_file)(&segments));
        let files = match child(node, "files") {
            Some(files) => self.rules(files)?,
            None => Vec::new(),
        };
        let flags = child(node, "conditionFlags")
            .iter()
            .flat_map(|n| children(*n, "flag"))
            .filter_map(|n| Some((attribute(n, "name")?.to_owned(), text(n).trim().to_owned())))
            .collect();
        let mut kind = OptionKind::Optional;
        let mut kind_when = Vec::new();
        if let Some(descriptor) = child(node, "typeDescriptor") {
            if let Some(plain) = child(descriptor, "type") {
                kind = option_kind(plain)?;
            } else if let Some(depends) = child(descriptor, "dependencyType") {
                if let Some(default) = child(depends, "defaultType") {
                    kind = option_kind(default)?;
                }
                let patterns = child(depends, "patterns");
                for pattern in patterns.iter().flat_map(|n| children(*n, "pattern")) {
                    if let Some(then) = child(pattern, "type") {
                        kind_when.push((self.when(pattern)?, option_kind(then)?));
                    }
                }
            }
        }
        Ok(InstallOption {
            name: name_of(node),
            description: child(node, "description").map(description).unwrap_or_default(),
            image,
            files,
            flags,
            kind,
            kind_when,
        })
    }

    fn rules(&mut self, parent: Node<'_, '_>) -> Result<Vec<FileRule>, String> {
        let mut rules = Vec::new();
        for node in parent.children().filter(Node::is_element) {
            let is_folder = match node.tag_name().name() {
                "file" => false,
                "folder" => true,
                _ => continue,
            };
            self.rules += 1;
            if self.rules > MAX_RULES {
                return Err(format!("it names more than {MAX_RULES} files"));
            }
            let raw = attribute(node, "source").unwrap_or_default();
            let source = path(raw, "source")?;
            if source.is_empty() && !is_folder {
                return Err("a file has no source".to_owned());
            }
            let destination = match attribute(node, "destination") {
                None => source.clone(),
                Some(to) => {
                    let mut segments = path(to, "destination")?;
                    // A file goes into the folder that is named, under its own name.
                    if !is_folder && (segments.is_empty() || to.trim_end().ends_with(['/', '\\'])) {
                        segments.extend(source.last().cloned());
                    }
                    segments
                }
            };
            let yes = |name| attribute(node, name).is_some_and(|v| matches!(v.trim(), "true" | "1"));
            rules.push(FileRule {
                source,
                destination,
                is_folder,
                priority: attribute(node, "priority").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
                always: yes("alwaysInstall"),
                if_usable: yes("installIfUsable"),
            });
        }
        Ok(rules)
    }

    /// The condition of a `<pattern>`. Without one it always applies.
    fn when(&mut self, pattern: Node<'_, '_>) -> Result<Condition, String> {
        child(pattern, "dependencies").map_or(Ok(Condition::Known(true)), |n| self.conditions(n, 0))
    }

    fn conditions(&mut self, node: Node<'_, '_>, depth: usize) -> Result<Condition, String> {
        if depth > MAX_CONDITION_DEPTH {
            return Err("its conditions are too deep inside each other".to_owned());
        }
        let mut parts = Vec::new();
        for n in node.children().filter(Node::is_element) {
            parts.push(match n.tag_name().name() {
                "flagDependency" => Condition::Flag(
                    attribute(n, "flag").unwrap_or_default().to_owned(),
                    attribute(n, "value").unwrap_or_default().trim().to_owned(),
                ),
                "fileDependency" => {
                    let raw = attribute(n, "file").unwrap_or_default();
                    let mut segments = path(raw, "file")?;
                    if segments.first().is_some_and(|s| s.eq_ignore_ascii_case("FableExtMods")) {
                        segments.remove(0);
                    }
                    let state = (self.around.library_file)(&segments);
                    let wanted = match attribute(n, "state") {
                        Some("Missing") => FileState::Missing,
                        Some("Inactive") => FileState::Inactive,
                        _ => FileState::Active,
                    };
                    if state != wanted && wanted == FileState::Active {
                        self.needs.push(segments.join("/"));
                    }
                    Condition::Known(state == wanted)
                }
                "dependencies" => self.conditions(n, depth + 1)?,
                // Versions of the game or of another manager. Nothing here can tell them.
                _ => Condition::Known(true),
            });
        }
        let any = attribute(node, "operator").is_some_and(|v| v.eq_ignore_ascii_case("or"));
        Ok(if any && !parts.is_empty() { Condition::Any(parts) } else { Condition::All(parts) })
    }
}

fn option_kind(node: Node<'_, '_>) -> Result<OptionKind, String> {
    Ok(match attribute(node, "name").unwrap_or_default() {
        "Optional" => OptionKind::Optional,
        "Recommended" => OptionKind::Recommended,
        "Required" => OptionKind::Required,
        "NotUsable" => OptionKind::NotUsable,
        "CouldBeUsable" => OptionKind::MayNotWork,
        raw => return Err(format!("unknown kind of option '{}'", clean_text(raw, 40))),
    })
}

/// Checks a path. Empty for the folder it is relative to.
fn path(raw: &str, what: &str) -> Result<Vec<String>, String> {
    let raw = raw.trim();
    if matches!(raw, "" | "." | "./" | ".\\") {
        return Ok(Vec::new());
    }
    validate_entry_path(raw).map_err(|e| format!("unsafe {what}: {e}"))
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn children<'a, 'i: 'a>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// The named children in the order the player sees them: by name unless the list says otherwise.
fn in_order<'a, 'i: 'a>(list: Node<'a, 'i>, name: &'static str) -> Vec<Node<'a, 'i>> {
    let mut nodes: Vec<_> = children(list, name).collect();
    match attribute(list, "order") {
        Some("Explicit") => {}
        Some("Descending") => {
            nodes.sort_by_cached_key(|n| std::cmp::Reverse(name_of(*n).to_lowercase()));
        }
        _ => nodes.sort_by_cached_key(|n| name_of(*n).to_lowercase()),
    }
    nodes
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name)
}

fn text(node: Node<'_, '_>) -> String {
    node.descendants().filter(Node::is_text).filter_map(|n| n.text()).collect()
}

fn name_of(node: Node<'_, '_>) -> String {
    clean_text(attribute(node, "name").unwrap_or_default(), MAX_NAME_CHARS)
}

fn name_text(node: Node<'_, '_>) -> String {
    clean_text(text(node).trim(), MAX_NAME_CHARS)
}

/// Keeps the line breaks of a description.
fn description(node: Node<'_, '_>) -> String {
    let raw = text(node);
    let short: String = raw.trim().chars().take(MAX_DESCRIPTION_CHARS).collect();
    let lines: Vec<String> =
        short.lines().map(|line| clean_text(line, MAX_DESCRIPTION_CHARS)).collect();
    lines.join("\n")
}
