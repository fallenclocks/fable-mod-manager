//! Newer versions of installed mods. Nobody is asked until the player clicks the button.

use crate::theme::Weight as _;
use std::collections::HashMap;

use fablex_install::ModOrigin;

use super::background::Job;
use super::*;
use crate::fableext_setup::CancelFlag;
use crate::online::download::web_problem;
use crate::online::github::{GithubError, GithubLink};
use crate::online::nexus::{Nexus, NexusError};
use crate::online::updates::{github_place, on_github, on_nexus, Get, NewVersion};
use crate::wording::count;

/// The sites are not asked about the same mod again for this long.
const STILL_FRESH: Duration = Duration::from_secs(15 * 60);

/// Where to look for one mod.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Place {
    Nexus { game: String, mod_id: u64, file_id: u64 },
    Github { owner: String, repo: String, tag: Option<String>, asset: Option<String>, installed: String },
}

type Answers = Vec<(Place, Result<Option<NewVersion>, String>)>;

#[derive(Default)]
pub(crate) struct ModUpdates {
    job: Option<(Job<Answers>, CancelFlag)>,
    /// What the sites said, and when.
    known: HashMap<Place, (Instant, Result<Option<NewVersion>, String>)>,
    /// The player has asked at least once.
    asked: bool,
}

fn place_of(entry: &ModListEntry, game: Option<&str>) -> Option<Place> {
    let marker = entry.install_marker.as_ref()?;
    if let Some(ModOrigin::Nexus { game: g, mod_id, file_id, .. }) = &marker.origin {
        return (Some(g.as_str()) == game).then(|| Place::Nexus { game: g.clone(), mod_id: *mod_id, file_id: *file_id });
    }
    let (link, installed) = github_place(marker.origin.as_ref(), marker.source_url.as_ref(), &entry.version)?;
    let GithubLink { owner, repo, tag, asset } = link;
    Some(Place::Github { owner, repo, tag, asset, installed })
}

impl ModsApp {
    fn update_places(&self) -> Vec<(&ModListEntry, Place)> {
        if self.online.web.is_none() || self.in_sample_mode {
            return Vec::new();
        }
        let game = self.online.nexus.game.as_deref().filter(|_| self.online.who.is_some());
        let mods = self.report.iter().flat_map(|r| &r.mods);
        mods.filter_map(|m| Some((m, place_of(m, game)?))).collect()
    }

    /// The newer version of a mod, if the player has looked for one and there is.
    pub(crate) fn new_version(&self, entry: &ModListEntry) -> Option<&NewVersion> {
        let place = place_of(entry, self.online.nexus.game.as_deref())?;
        self.online.updates.known.get(&place)?.1.as_ref().ok()?.as_ref()
    }

    /// How many mods have a newer version that is known of.
    pub(super) fn known_mod_updates(&self) -> usize {
        if self.online.updates.known.is_empty() {
            return 0;
        }
        self.report.iter().flat_map(|r| &r.mods).filter(|m| self.new_version(m).is_some()).count()
    }

    fn check_mods_for_updates(&mut self, ctx: &egui::Context) {
        let fresh = |place: &Place| {
            self.online.updates.known.get(place).is_some_and(|(at, r)| r.is_ok() && at.elapsed() < STILL_FRESH)
        };
        let mut places: Vec<Place> = self.update_places().into_iter().map(|(_, p)| p).filter(|p| !fresh(p)).collect();
        let mut seen = std::collections::HashSet::new();
        places.retain(|p| seen.insert(p.clone()));
        self.online.updates.asked = true;
        let Some(web) = self.online.web.clone().filter(|_| !places.is_empty()) else {
            return;
        };
        let (limits, sign_in, cancel) =
            (self.online.limits.clone(), self.online.sign_in.clone(), CancelFlag::default());
        let premium = self.online.who.as_ref().is_some_and(|w| w.is_premium);
        let flag = cancel.clone();
        let work = move || {
            let mut answers = Vec::new();
            for place in places {
                if flag.is_cancelled() {
                    break;
                }
                let answer = match &place {
                    Place::Nexus { game, mod_id, file_id } => sign_in
                        .as_ref()
                        .ok_or(NexusError::SignIn)
                        .and_then(|s| s.credential(&*web, &flag))
                        .and_then(|credential| {
                            let nexus = Nexus { web: &*web, limits: &limits, credential, cancel: &flag };
                            on_nexus(&nexus, game, *mod_id, *file_id, premium)
                        })
                        .map_err(|e| e.words()),
                    Place::Github { owner, repo, tag, asset, installed } => {
                        let link = GithubLink {
                            owner: owner.clone(),
                            repo: repo.clone(),
                            tag: tag.clone(),
                            asset: asset.clone(),
                        };
                        match on_github(&*web, &limits, &link, installed, &flag) {
                            // Only a page, and nothing to compare with.
                            Err(GithubError::NoRelease) => Ok(None),
                            other => other.map_err(|e| e.words()),
                        }
                    }
                };
                answers.push((place, answer));
            }
            answers
        };
        match Job::start("mod-updates", ctx, work) {
            Ok(job) => self.online.updates.job = Some((job, cancel)),
            Err(why) => self.push_toast(true, why, None),
        }
    }

    pub(super) fn collect_mod_updates(&mut self) {
        let updates = &mut self.online.updates;
        let Some(result) = updates.job.as_ref().and_then(|(job, _)| job.poll()) else {
            return;
        };
        let stopped = updates.job.take().is_some_and(|(_, flag)| flag.is_cancelled());
        match result {
            Ok(answers) => {
                let cancelled = web_problem(&crate::online::web::WebError::Cancelled, crate::online::web::Site::NexusApi);
                for (place, answer) in answers {
                    if !(stopped && answer.as_ref().is_err_and(|e| *e == cancelled)) {
                        updates.known.insert(place, (Instant::now(), answer));
                    }
                }
            }
            Err(why) => self.push_toast(true, format!("Looking for updates stopped: {why}"), None),
        }
    }

    /// The part of the Updates page about mods. There is none without mods that can be checked.
    pub(crate) fn render_mod_updates(&mut self, ui: &mut Ui, p: &Palette) {
        let places = self.update_places();
        if places.is_empty() {
            return;
        }
        let total = places.len();
        let sites = match (
            places.iter().any(|(_, p)| matches!(p, Place::Nexus { .. })),
            places.iter().any(|(_, p)| matches!(p, Place::Github { .. })),
        ) {
            (true, true) => "Nexus Mods and GitHub",
            (true, false) => "Nexus Mods",
            _ => "GitHub",
        };
        let known = &self.online.updates.known;
        let mut problems: BTreeSet<&str> = BTreeSet::new();
        let mut found = Vec::new();
        let mut answered = 0;
        for (entry, place) in &places {
            match known.get(place) {
                Some((_, Ok(new))) => {
                    answered += 1;
                    found.extend(new.as_ref().map(|new| (*entry, new)));
                }
                Some((_, Err(why))) => {
                    problems.insert(why);
                }
                None => {}
            }
        }
        let (mut check, mut stop, mut get) = (false, false, None);
        let busy = self.online.updates.job.is_some();
        ui.add_space(12.0);
        ui.label(RichText::new("Your mods").size(14.5).semibold().color(p.text_primary));
        ui.horizontal_wrapped(|ui| {
            if busy {
                theme::working(ui, p, "Looking for newer versions…");
                stop = ui.button("Stop looking").clicked();
            } else {
                check = ui.button("Check mods for updates").clicked();
                if self.online.updates.asked && found.is_empty() && problems.is_empty() && answered == total {
                    ui.label(RichText::new("There is nothing newer.").color(p.accent_highlight));
                }
            }
        });
        let which = count(total, "mod that came", "mods that came");
        ui.label(
            RichText::new(format!("This contacts {sites} about {which} from there. It only happens when you click."))
                .size(12.0)
                .color(p.text_secondary),
        );
        for why in problems {
            ui.colored_label(p.gold, why);
        }
        for (entry, new) in found {
            ui.add_space(8.0);
            theme::card_frame(p, false, 9).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(("mod_update", &entry.mod_id), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&entry.name).size(13.5).semibold().color(p.text_primary));
                        let versions = format!("{} → {}", entry.version, new.version);
                        theme::badge_pill(ui, &versions, p.accent_highlight, p.accent_soft);
                    });
                    for line in new.changes.iter().take(12) {
                        ui.label(RichText::new(line).size(12.0).color(p.text_secondary));
                    }
                    if new.changes.len() > 12 {
                        ui.label(RichText::new("The rest is on the mod's page.").size(12.0).color(p.text_secondary));
                    }
                    ui.add_space(4.0);
                    let label = match &new.get {
                        Get::Download(_) => format!("Download {}", new.version),
                        Get::Page(_) => "Open the mod's page…".to_owned(),
                    };
                    if ui.button(label).clicked() {
                        get = Some(new.get.clone());
                    }
                });
            });
        }
        if check {
            self.check_mods_for_updates(ui.ctx());
        }
        if stop {
            if let Some((_, flag)) = &self.online.updates.job {
                flag.cancel();
            }
        }
        match get {
            Some(Get::Page(url)) => self.source_links.ask_to_open(url),
            Some(Get::Download(source)) => match self.download(source) {
                Ok(()) => self.open_tool(ToolsTab::Downloads),
                Err(why) => self.push_toast(true, why, None),
            },
            None => {}
        }
        ui.add_space(12.0);
    }
}
