//! What the player picked, and what follows from it: which pages show, which options can be picked
//! and which files are installed.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::config::{Config, FileRule, GroupKind, OptionKind, OptionStep};

/// What was picked in an installer, for the install record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenOptions {
    /// Every group the player saw.
    pub groups: Vec<ChosenGroup>,
}

/// What was picked in one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenGroup {
    /// Title of the page.
    pub step: String,
    /// Heading of the group.
    pub group: String,
    /// Names of the picked options.
    pub options: Vec<String>,
}

/// Reads choices that may be broken. They never make the record unreadable.
pub(crate) fn lenient_options<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ChosenOptions>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// One group as it is now.
#[derive(Debug, Clone, Default)]
struct GroupState {
    /// What the player or an earlier install wants. `None` until then.
    wanted: Option<Vec<bool>>,
    kinds: Vec<OptionKind>,
    picked: Vec<bool>,
}

#[derive(Debug, Clone, Default)]
struct StepState {
    visible: bool,
    groups: Vec<GroupState>,
}

/// The state of all pages. Options of a later page can depend on what is picked before.
#[derive(Debug, Default)]
pub(super) struct Choices {
    steps: Vec<StepState>,
}

impl Choices {
    /// The author's suggestions, or what was picked `before` where the installer still has it.
    pub(super) fn new(config: &Config, before: Option<&ChosenOptions>) -> Self {
        let mut before: Vec<Option<&ChosenGroup>> =
            before.iter().flat_map(|b| &b.groups).map(Some).collect();
        let mut wanted = |step: &OptionStep, g: usize| {
            let group = &step.groups[g];
            // Two groups can have the same name, so each record is used once.
            let record = before
                .iter_mut()
                .find(|r| r.is_some_and(|r| r.step == step.name && r.group == group.name))?
                .take()?;
            let picked: Vec<bool> =
                group.options.iter().map(|o| record.options.contains(&o.name)).collect();
            // When every picked option is gone, the author's suggestion is the better start.
            (record.options.is_empty() || picked.contains(&true)).then_some(picked)
        };
        let steps = config
            .steps
            .iter()
            .map(|step| StepState {
                visible: false,
                groups: (0..step.groups.len())
                    .map(|g| GroupState { wanted: wanted(step, g), ..GroupState::default() })
                    .collect(),
            })
            .collect();
        let mut choices = Self { steps };
        choices.settle(config);
        choices
    }

    /// Works out everything again, page by page.
    fn settle(&mut self, config: &Config) {
        let mut flags = HashMap::new();
        for (step, state) in config.steps.iter().zip(&mut self.steps) {
            state.visible = step.visible.holds(&flags);
            for (group, state_of_group) in step.groups.iter().zip(&mut state.groups) {
                let kinds: Vec<OptionKind> = group
                    .options
                    .iter()
                    .map(|o| {
                        o.kind_when.iter().find(|(when, _)| when.holds(&flags)).map_or(o.kind, |(_, k)| *k)
                    })
                    .collect();
                state_of_group.picked = allowed(group.kind, &kinds, state_of_group.wanted.as_deref());
                state_of_group.kinds = kinds;
                if state.visible {
                    let picked = group.options.iter().zip(&state_of_group.picked);
                    for (name, value) in picked.filter(|(_, on)| **on).flat_map(|(o, _)| &o.flags) {
                        flags.insert(name.as_str(), value.as_str());
                    }
                }
            }
        }
    }

    pub(super) fn is_visible(&self, step: usize) -> bool {
        self.steps.get(step).is_some_and(|s| s.visible)
    }

    fn group(&self, step: usize, group: usize) -> Option<&GroupState> {
        self.steps.get(step)?.groups.get(group)
    }

    pub(super) fn is_picked(&self, step: usize, group: usize, option: usize) -> bool {
        self.group(step, group).and_then(|g| g.picked.get(option)).is_some_and(|on| *on)
    }

    pub(super) fn kind(&self, step: usize, group: usize, option: usize) -> OptionKind {
        let kind = self.group(step, group).and_then(|g| g.kinds.get(option));
        kind.copied().unwrap_or(OptionKind::NotUsable)
    }

    /// Whether the player can change this option.
    pub(super) fn is_locked(&self, config: &Config, step: usize, group: usize, option: usize) -> bool {
        let Some(state) = self.group(step, group) else {
            return true;
        };
        let kind = config.steps[step].groups[group].kind;
        let exclusive = matches!(kind, GroupKind::One | GroupKind::AtMostOne);
        kind == GroupKind::All
            || matches!(self.kind(step, group, option), OptionKind::Required | OptionKind::NotUsable)
            || (exclusive && state.kinds.contains(&OptionKind::Required))
    }

    /// Picks an option or, where that is possible, gives it up.
    pub(super) fn pick(&mut self, config: &Config, step: usize, group: usize, option: usize, on: bool) {
        if self.is_locked(config, step, group, option) {
            return;
        }
        let kind = config.steps[step].groups[group].kind;
        let state = &mut self.steps[step].groups[group];
        let mut wanted = state.picked.clone();
        match kind {
            GroupKind::One if !on => return,
            GroupKind::One | GroupKind::AtMostOne => wanted.fill(false),
            _ => {}
        }
        wanted[option] = on;
        state.wanted = Some(wanted);
        self.settle(config);
    }

    /// Whether the player still has to pick something in this group.
    pub(super) fn is_unanswered(&self, config: &Config, step: usize, group: usize) -> bool {
        let kind = config.steps[step].groups[group].kind;
        matches!(kind, GroupKind::One | GroupKind::AtLeastOne)
            && self.group(step, group).is_some_and(|g| {
                !g.picked.contains(&true) && g.kinds.iter().any(|k| *k != OptionKind::NotUsable)
            })
    }

    /// The record of what is picked now, without the pages that do not show.
    pub(super) fn record(&self, config: &Config) -> ChosenOptions {
        let mut groups = Vec::new();
        for (step, state) in config.steps.iter().zip(&self.steps).filter(|(_, s)| s.visible) {
            for (group, picked) in step.groups.iter().zip(&state.groups) {
                let options = group.options.iter().zip(&picked.picked);
                groups.push(ChosenGroup {
                    step: step.name.clone(),
                    group: group.name.clone(),
                    options: options.filter(|(_, on)| **on).map(|(o, _)| o.name.clone()).collect(),
                });
            }
        }
        ChosenOptions { groups }
    }

    /// What to copy, in this order: a later file replaces an earlier one at the same place.
    pub(super) fn rules<'c>(&self, config: &'c Config) -> Vec<&'c FileRule> {
        let mut rules: Vec<&FileRule> = config.required.iter().collect();
        let mut flags = HashMap::new();
        for (step, state) in config.steps.iter().zip(&self.steps) {
            for (group, now) in step.groups.iter().zip(&state.groups) {
                for (o, option) in group.options.iter().enumerate() {
                    let picked = state.visible && now.picked[o];
                    let usable = state.visible && now.kinds[o] != OptionKind::NotUsable;
                    rules.extend(
                        option.files.iter().filter(|f| picked || f.always || (f.if_usable && usable)),
                    );
                    if picked {
                        flags.extend(option.flags.iter().map(|(n, v)| (n.as_str(), v.as_str())));
                    }
                }
            }
        }
        for (when, files) in &config.conditional {
            if when.holds(&flags) {
                rules.extend(files);
            }
        }
        rules.sort_by_key(|rule| rule.priority);
        rules
    }
}

/// What is picked in a group once its rules are applied to what is wanted.
fn allowed(kind: GroupKind, kinds: &[OptionKind], wanted: Option<&[bool]>) -> Vec<bool> {
    let usable = |k: &OptionKind| *k != OptionKind::NotUsable;
    if kind == GroupKind::All {
        return kinds.iter().map(usable).collect();
    }
    let suggested = || {
        let first = |wanted: OptionKind| kinds.iter().position(|k| *k == wanted);
        first(OptionKind::Recommended)
            .or_else(|| first(OptionKind::Optional))
            .or_else(|| first(OptionKind::MayNotWork))
    };
    let mut picked: Vec<bool> = match wanted {
        Some(wanted) => wanted.iter().zip(kinds).map(|(on, k)| *on && usable(k)).collect(),
        None => kinds.iter().map(|k| *k == OptionKind::Recommended).collect(),
    };
    for (on, kind) in picked.iter_mut().zip(kinds) {
        *on |= *kind == OptionKind::Required;
    }
    if matches!(kind, GroupKind::One | GroupKind::AtMostOne) {
        let required = kinds.iter().position(|k| *k == OptionKind::Required);
        if let Some(only) = required.or_else(|| picked.iter().position(|on| *on)) {
            picked.fill(false);
            picked[only] = true;
        }
    }
    // Nothing is suggested again once the player has emptied a group of several.
    let must_have = kind == GroupKind::One || (kind == GroupKind::AtLeastOne && wanted.is_none());
    if must_have && !picked.contains(&true) {
        if let Some(only) = suggested() {
            picked[only] = true;
        }
    }
    picked
}
