//! Mods from links: the queue of downloads, the Nexus Mods account, and who opens its links.
//!
//! A finished download is only announced. Installing it takes the same window, warnings and click
//! as any file from this PC.

use crate::theme::Weight as _;
use std::fs;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use fablex_install::ModOrigin;

use super::background::Job;
use super::*;
use crate::fableext_setup::CancelFlag;
use crate::online::account::{NexusSignIn, SignInError};
use crate::online::download::{Again, Arrived, Progress, Source, Step, Stopped, Task};
use crate::online::github::{GithubFile, GithubLink};
use crate::online::link_handler::{LinkHandler, LinkOwner};
use crate::online::nexus::{Account, Limits, NexusError};
use crate::online::nxm::{nexus_page, BadLink, NxmFile, NxmLink};
use crate::online::oauth::SignIn;
use crate::online::secrets::SecretStore;
use crate::online::web::{Secret, Web, WebError};
use crate::online::NexusConfig;

/// More than anybody queues by hand.
const MOST_DOWNLOADS: usize = 50;

/// What the desktop shell provides for downloads.
#[derive(Debug)]
pub struct OnlineSetup {
    /// Sends the requests.
    pub web: Arc<dyn Web>,
    /// What the app may do with Nexus Mods.
    pub nexus: NexusConfig,
    /// Keeps the sign-in.
    pub secrets: Arc<dyn SecretStore>,
    /// Who opens `nxm://` links on this PC.
    pub links: Option<LinkHandler>,
}

enum State {
    /// Something outside the app asked for it. The player has not.
    NeedsOk,
    Waiting,
    Running(Job<Result<Arrived, Stopped>>),
    /// Ends in a moment, and then goes away or stays paused.
    Stopping { job: Job<Result<Arrived, Stopped>>, remove: bool },
    Paused,
    Until(SystemTime),
    NeedsSignIn,
    Choose { tag: String, files: Vec<GithubFile> },
    Failed { why: String, again: Again },
    Ready { arrived: Arrived, announced: bool },
}

struct Download {
    id: u64,
    source: Source,
    state: State,
    progress: Arc<Mutex<Progress>>,
    cancel: CancelFlag,
    /// Where it is written, once it has started.
    part: Option<PathBuf>,
}

impl Download {
    fn progress(&self) -> Progress {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn title(&self) -> String {
        self.progress().title.unwrap_or_else(|| self.source.placeholder())
    }

    fn delete_part(&self) {
        if let Some(part) = &self.part {
            let _ = fs::remove_file(part);
        }
    }
}

type SignInJob = Job<Result<Account, SignInError>>;

#[derive(Default)]
pub(crate) struct OnlineState {
    pub(super) web: Option<Arc<dyn Web>>,
    pub(super) nexus: NexusConfig,
    pub(super) limits: Limits,
    pub(super) sign_in: Option<NexusSignIn>,
    pub(super) who: Option<Account>,
    links: Option<LinkHandler>,
    /// Whose links the player is asked to take.
    pub(super) confirm_take: Option<String>,
    downloads: Vec<Download>,
    next_id: u64,
    link_input: String,
    link_problem: Option<String>,
    key_input: String,
    account_job: Option<(SignInJob, CancelFlag)>,
    account_problem: Option<String>,
    /// Files that were downloaded since the app started, for the install that follows.
    arrived: BTreeMap<PathBuf, Arrived>,
    pub(super) updates: super::mod_updates::ModUpdates,
}

/// What a click on a download does.
enum Click {
    Start,
    Pause,
    Remove,
    Install,
    OpenPage(SourceUrl),
    Take { tag: String, asset: String },
}

/// What the status bar says about downloads.
pub(super) enum DownloadNotice {
    Ready { id: u64, title: String, others: usize },
    Asks { title: String },
    Running { text: String },
}

fn percent(progress: &Progress) -> Option<f32> {
    let total = progress.total.filter(|t| *t > 0)?;
    #[allow(clippy::cast_precision_loss)]
    Some((progress.done as f32 / total as f32).min(1.0))
}

fn amount_text(progress: &Progress) -> String {
    let done = format_bytes(progress.done);
    progress.total.map_or_else(|| done.clone(), |total| format!("{done} of {}", format_bytes(total)))
}

fn progress_text(progress: &Progress) -> String {
    match progress.step {
        Step::Asking => "Asking for the file…".to_owned(),
        Step::Checking => "Checking the file…".to_owned(),
        Step::Loading => amount_text(progress),
    }
}

/// How long until `time`, in words.
fn wait_text(time: SystemTime) -> String {
    let secs = time.duration_since(SystemTime::now()).map_or(0, |d| d.as_secs());
    match secs.div_ceil(60) {
        0 | 1 => "in a minute".to_owned(),
        m @ 2..=90 => format!("in {m} minutes"),
        m => format!("in {} hours", m.div_ceil(60)),
    }
}

const NOT_YET: &str = "This app can't download from Nexus Mods yet. Download the file in your browser, then use Add mod.";
const BAD_LINK: &str = "This is not a link the app can use. It takes GitHub releases and the links of Mod Manager Download on Nexus Mods.";

impl ModsApp {
    /// Lets the app download mods. Without this nothing is ever downloaded.
    pub fn set_online(&mut self, setup: OnlineSetup) {
        let sign_in = NexusSignIn::new(&setup.nexus, setup.secrets);
        let online = &mut self.online;
        if setup.nexus.can_sign_in() {
            match sign_in.who() {
                Ok(who) => online.who = who,
                Err(why) => online.account_problem = Some(why),
            }
            online.sign_in = Some(sign_in);
        }
        online.web = Some(setup.web);
        online.nexus = setup.nexus;
        online.links = setup.links;
    }

    /// Takes a link that Windows gave to the app.
    pub fn open_outside_link(&mut self, link: Result<NxmLink, BadLink>) {
        let Ok(link) = link else {
            self.push_toast(true, "The app was opened with a damaged link, so nothing was done.".to_owned(), None);
            return;
        };
        if let NxmLink::File(file) = &link {
            if self.online.nexus.game.as_deref() == Some(&file.game) {
                // The pass comes from a click on the site. Without it any page could have sent this.
                let state = if file.pass.is_some() { State::Waiting } else { State::NeedsOk };
                let source = Source::Nexus(file.clone());
                match self.add_download(source, state) {
                    Ok(()) => self.open_tool(ToolsTab::Downloads),
                    Err(why) => self.push_toast(true, why, None),
                }
                return;
            }
        }
        let game = crate::online::nexus::shown(link.game(), 40);
        let next = self.online.links.as_ref().and_then(|l| l.pass_on(link.to_link().reveal()));
        let Some((name, program, args)) = next else {
            let why = if self.online.nexus.game.is_none() {
                NOT_YET.to_owned()
            } else {
                format!("This link is not for Fable but for \"{game}\", and no other program on this PC opens it.")
            };
            self.push_toast(true, why, None);
            return;
        };
        match self.platform.start_program(&program, &args) {
            Ok(()) => self.push_toast(false, format!("A link for \"{game}\" went to {name}."), None),
            Err(why) => self.push_toast(true, format!("{name} could not be opened: {why}"), None),
        }
    }

    fn read_pasted_link(&self, text: &str) -> Result<Source, String> {
        let nexus = |file: NxmFile| match &self.online.nexus.game {
            _ if !self.online.nexus.can_sign_in() => Err(NOT_YET.to_owned()),
            None => Err(NOT_YET.to_owned()),
            Some(game) if *game != file.game => Err("This link is for another game.".to_owned()),
            Some(_) => Ok(Source::Nexus(file)),
        };
        if NxmLink::looks_like_one(text) {
            return match NxmLink::parse(text) {
                Ok(NxmLink::File(file)) => nexus(file),
                Ok(NxmLink::Other { .. }) => Err("This link is not for a file of a mod.".to_owned()),
                Err(BadLink) => Err("This link is damaged. Copy it again.".to_owned()),
            };
        }
        let url = SourceUrl::parse(text.trim()).map_err(|_| BAD_LINK.to_owned())?;
        if let Some(link) = GithubLink::parse(&url) {
            return Ok(Source::Github(link));
        }
        match nexus_page(&url) {
            Some(Some(file)) => nexus(file),
            Some(None) => Err(if self.online.nexus.can_sign_in() {
                "This is the page of the mod. Use Mod Manager Download on its Files tab.".to_owned()
            } else {
                NOT_YET.to_owned()
            }),
            None => Err(BAD_LINK.to_owned()),
        }
    }

    /// Queues what the player asked for.
    pub(super) fn download(&mut self, source: Source) -> Result<(), String> {
        self.add_download(source, State::Waiting)
    }

    fn add_download(&mut self, source: Source, state: State) -> Result<(), String> {
        if self.online.web.is_none() {
            return Err("Downloads are not available here.".to_owned());
        }
        if self.in_sample_mode {
            return Err("The practice library has no downloads. Open your game first.".to_owned());
        }
        let online = &mut self.online;
        if let Some(old) = online.downloads.iter_mut().find(|d| d.source.same_file(&source)) {
            match old.state {
                State::Ready { ref mut announced, .. } => *announced = false,
                State::Running(_) | State::Stopping { .. } => {}
                // The new link has a new pass.
                _ => (old.source, old.state) = (source, state),
            }
            return Ok(());
        }
        if online.downloads.len() >= MOST_DOWNLOADS {
            return Err("There are too many downloads in the list. Remove some first.".to_owned());
        }
        online.next_id += 1;
        online.downloads.push(Download {
            id: online.next_id,
            source,
            state,
            progress: Arc::default(),
            cancel: CancelFlag::default(),
            part: None,
        });
        Ok(())
    }

    /// Collects what has ended and starts the next one.
    pub(super) fn poll_downloads(&mut self, ctx: &egui::Context) {
        self.collect_sign_in();
        self.collect_mod_updates();
        let mut said = Vec::new();
        let mut gone = Vec::new();
        for d in &mut self.online.downloads {
            let (result, remove) = match &d.state {
                State::Running(job) => (job.poll(), false),
                State::Stopping { job, remove } => (job.poll(), *remove),
                _ => continue,
            };
            let Some(result) = result else { continue };
            let result = result.unwrap_or_else(|why| {
                Err(Stopped::Failed { why: format!("The download stopped: {why}"), again: Again::Yes })
            });
            if remove {
                if let Ok(arrived) = &result {
                    let _ = fs::remove_file(&arrived.path);
                }
                d.delete_part();
                gone.push(d.id);
                continue;
            }
            d.state = match result {
                Ok(arrived) => {
                    self.online.arrived.insert(arrived.path.clone(), arrived.clone());
                    State::Ready { arrived, announced: false }
                }
                Err(Stopped::ByPlayer) => State::Paused,
                Err(Stopped::SignIn) => {
                    said.push(format!("{}: sign in to Nexus Mods first, under Settings.", d.title()));
                    State::NeedsSignIn
                }
                Err(Stopped::Choose { tag, files }) => {
                    said.push(format!("{} has several files. Choose one under Downloads.", d.title()));
                    State::Choose { tag, files }
                }
                Err(Stopped::Failed { why, again: Again::After(until) }) => {
                    said.push(format!("{why} The download goes on {}.", wait_text(until)));
                    State::Until(until)
                }
                Err(Stopped::Failed { why, again }) => {
                    said.push(format!("{}: {why}", d.title()));
                    State::Failed { why, again }
                }
            };
        }
        self.online.downloads.retain(|d| !gone.contains(&d.id));
        // On the page itself everything is said next to the download.
        if !(self.active_page == ActivePage::Tools && self.tools.tab == ToolsTab::Downloads) {
            for text in said {
                self.push_toast(true, text, None);
            }
        }
        self.start_next_download(ctx);
        let busy = |d: &Download| matches!(d.state, State::Running(_) | State::Stopping { .. });
        if self.online.downloads.iter().any(busy) {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if self.online.downloads.iter().any(|d| matches!(d.state, State::Until(_))) {
            ctx.request_repaint_after(Duration::from_secs(20));
        }
    }

    fn start_next_download(&mut self, ctx: &egui::Context) {
        let (Some(web), Some(mods_dir)) = (self.online.web.clone(), self.mods_dir.clone()) else {
            return;
        };
        if self.in_sample_mode || self.is_starting() || !self.has_ready_mods_dir() {
            return;
        }
        let online = &mut self.online;
        if online.downloads.iter().any(|d| matches!(d.state, State::Running(_) | State::Stopping { .. })) {
            return;
        }
        let now = SystemTime::now();
        let due = |d: &&mut Download| match d.state {
            State::Waiting => true,
            State::Until(time) => time <= now,
            _ => false,
        };
        let Some(d) = online.downloads.iter_mut().find(due) else {
            return;
        };
        if let Source::Nexus(file) = &d.source {
            let Some(who) = &online.who else {
                d.state = State::NeedsSignIn;
                return;
            };
            if file.pass.as_ref().and_then(|p| p.user_id).is_some_and(|id| id != who.user_id) {
                let why = format!("This link belongs to another Nexus Mods account than {}.", who.name);
                d.state = State::Failed { why, again: Again::FromPage };
                return;
            }
        }
        let folder = mods_dir.join(power_tools::DOWNLOADS_REL_DIR);
        let partial = folder.join(".partial");
        if let Err(err) = fs::create_dir_all(&partial) {
            let why = format!("The downloads folder could not be made: {err}");
            d.state = State::Failed { why, again: Again::Yes };
            return;
        }
        let part = d.part.get_or_insert_with(|| {
            remove_old_parts(&partial);
            partial.join(format!("{}-{}.part", std::process::id(), d.id))
        });
        d.cancel = CancelFlag::default();
        let task = Task {
            web,
            limits: online.limits.clone(),
            sign_in: online.sign_in.clone(),
            source: d.source.clone(),
            folder,
            part: part.clone(),
            progress: d.progress.clone(),
            cancel: d.cancel.clone(),
        };
        d.progress.lock().unwrap_or_else(PoisonError::into_inner).step = Step::Asking;
        d.state = match Job::start("download", ctx, move || task.run()) {
            Ok(job) => State::Running(job),
            Err(why) => State::Failed { why, again: Again::Yes },
        };
    }

    /// What the status bar can say about downloads.
    pub(super) fn download_notice(&self) -> Option<DownloadNotice> {
        let all = &self.online.downloads;
        let mut ready = all.iter().filter(|d| matches!(d.state, State::Ready { announced: false, .. }));
        if let Some(d) = ready.next() {
            return Some(DownloadNotice::Ready { id: d.id, title: d.title(), others: ready.count() });
        }
        if self.active_page == ActivePage::Tools && self.tools.tab == ToolsTab::Downloads {
            return None;
        }
        if let Some(d) = all.iter().find(|d| matches!(d.state, State::NeedsOk)) {
            return Some(DownloadNotice::Asks { title: d.title() });
        }
        let d = all.iter().find(|d| matches!(d.state, State::Running(_)))?;
        let p = d.progress();
        let done = percent(&p).map_or(String::new(), |f| format!(" {:.0}%", f * 100.0));
        Some(DownloadNotice::Running { text: format!("Downloading {}{done}", d.title()) })
    }

    /// The player has seen that a download is ready.
    pub(super) fn dismiss_download(&mut self, id: u64) {
        for d in &mut self.online.downloads {
            if let (State::Ready { announced, .. }, true) = (&mut d.state, d.id == id) {
                *announced = true;
            }
        }
    }

    /// Whether mods can be added now. Says why when not.
    pub(super) fn may_add_mods(&mut self) -> bool {
        let why = if self.is_game_running() {
            "Close the game before adding mods."
        } else if !self.has_ready_mods_dir() {
            "Finish the setup steps on Home before adding mods."
        } else {
            return true;
        };
        self.push_toast(true, why.to_owned(), None);
        false
    }

    /// Opens the install window for a finished download.
    pub(super) fn install_download(&mut self, id: u64) {
        if !self.may_add_mods() {
            return;
        }
        let Some(at) = self.online.downloads.iter().position(|d| d.id == id) else {
            return;
        };
        if let State::Ready { arrived, .. } = &self.online.downloads[at].state {
            let path = arrived.path.clone();
            self.online.downloads.remove(at);
            self.queue_install_path(path);
        }
    }

    /// What is known about a file that is about to be installed.
    pub(super) fn arrived_file(&self, path: &Path) -> Option<Arrived> {
        self.online.arrived.get(path).cloned()
    }

    fn click_download(&mut self, id: u64, click: Click) {
        let Some(d) = self.online.downloads.iter_mut().find(|d| d.id == id) else {
            return;
        };
        match click {
            Click::Start => d.state = State::Waiting,
            Click::Pause | Click::Remove => {
                let remove = matches!(click, Click::Remove);
                match std::mem::replace(&mut d.state, State::Paused) {
                    State::Running(job) | State::Stopping { job, .. } => {
                        d.cancel.cancel();
                        d.state = State::Stopping { job, remove };
                    }
                    _ if remove => {
                        d.delete_part();
                        self.online.downloads.retain(|d| d.id != id);
                    }
                    _ => {}
                }
            }
            Click::Take { tag, asset } => {
                if let Source::Github(link) = &mut d.source {
                    (link.tag, link.asset) = (Some(tag), Some(asset));
                }
                d.state = State::Waiting;
            }
            Click::Install => self.install_download(id),
            Click::OpenPage(url) => self.source_links.ask_to_open(url),
        }
    }

    /// The box for a link, and the downloads.
    pub(crate) fn render_web_downloads(&mut self, ui: &mut Ui, p: &Palette) {
        if self.online.web.is_none() {
            return;
        }
        let nexus = self.online.nexus.can_sign_in() && self.online.nexus.game.is_some();
        let mut add = false;
        theme::card_frame(p, false, 12).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, p, "Get a mod from a link");
            note(ui, p, if nexus {
                "Paste the link of a GitHub release, or of Mod Manager Download on Nexus Mods."
            } else {
                "Paste the link of a mod's release on GitHub."
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = ui.label("Link");
                let width = (ui.available_width() - 96.0).clamp(80.0, 460.0);
                let edit = egui::TextEdit::singleline(&mut self.online.link_input)
                    .desired_width(width)
                    .hint_text("https://github.com/…");
                let field = ui.add(edit).labelled_by(label.id);
                if field.changed() {
                    self.online.link_problem = None;
                }
                add = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let filled = !self.online.link_input.trim().is_empty();
                add |= theme::primary_button(ui, p, None, "Download", filled, "Paste a link first.").clicked();
            });
            if let Some(why) = &self.online.link_problem {
                ui.colored_label(p.coral, why);
            }
        });
        if add {
            let text = std::mem::take(&mut self.online.link_input);
            let result = self.read_pasted_link(&text).and_then(|source| self.download(source));
            if let Err(why) = result {
                self.online.link_input = text;
                self.online.link_problem = Some(why);
            }
        }
        let mut clicked = None;
        for d in &self.online.downloads {
            ui.add_space(8.0);
            theme::card_frame(p, false, 12).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(("download", d.id), |ui| {
                    if let Some(click) = download_row(ui, p, d, self.has_ready_mods_dir()) {
                        clicked = Some((d.id, click));
                    }
                });
            });
        }
        if let Some((id, click)) = clicked {
            self.click_download(id, click);
        }
        ui.add_space(10.0);
    }

    fn collect_sign_in(&mut self) {
        let Some(result) = self.online.account_job.as_ref().and_then(|(job, _)| job.poll()) else {
            return;
        };
        self.online.account_job = None;
        let problem = match result {
            Ok(Ok(who)) => {
                self.push_toast(false, format!("Signed in to Nexus Mods as {}.", who.name), None);
                self.online.who = Some(who);
                for d in &mut self.online.downloads {
                    if matches!(d.state, State::NeedsSignIn) {
                        d.state = State::Waiting;
                    }
                }
                None
            }
            Ok(Err(SignInError::Nexus(NexusError::Web(WebError::Cancelled)))) => None,
            Ok(Err(SignInError::Nexus(NexusError::SignIn))) => {
                Some("Nexus Mods did not accept this. Nothing was saved.".to_owned())
            }
            Ok(Err(SignInError::Nexus(err))) => Some(err.words()),
            Ok(Err(SignInError::NotSaved(why))) | Err(why) => Some(why),
        };
        self.online.account_problem = problem;
    }

    fn start_sign_in(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(NexusSignIn, Arc<dyn Web>, Limits, CancelFlag) -> Result<Account, SignInError>
            + Send
            + 'static,
    ) {
        let online = &mut self.online;
        let (Some(sign_in), Some(web)) = (online.sign_in.clone(), online.web.clone()) else {
            return;
        };
        let (limits, cancel) = (online.limits.clone(), CancelFlag::default());
        let flag = cancel.clone();
        online.account_problem = None;
        match Job::start("nexus-sign-in", ctx, move || work(sign_in, web, limits, flag)) {
            Ok(job) => online.account_job = Some((job, cancel)),
            Err(why) => online.account_problem = Some(why),
        }
    }

    fn sign_in_with_browser(&mut self, ctx: &egui::Context) {
        let Some(client) = self.online.nexus.client_id.clone() else {
            return;
        };
        let begun = SignIn::begin(&client).and_then(|s| {
            self.platform.open_web_address(&s.page)?;
            Ok(s)
        });
        match begun {
            Ok(begun) => self.start_sign_in(ctx, move |sign_in, web, _, cancel| {
                sign_in.with_browser(&*web, begun, &cancel)
            }),
            Err(why) => self.online.account_problem = Some(why),
        }
    }

    fn sign_out(&mut self) {
        let Some(sign_in) = &self.online.sign_in else {
            return;
        };
        match sign_in.sign_out() {
            Ok(()) => {
                self.online.who = None;
                self.online.account_problem = None;
                self.push_toast(false, "Signed out of Nexus Mods. The sign-in was removed from this PC.".to_owned(), None);
            }
            Err(why) => self.online.account_problem = Some(why),
        }
    }

    /// The card about Nexus Mods under Settings. There is none while the app can't use the site.
    pub(crate) fn render_nexus_settings(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.online.nexus.can_sign_in() || self.online.web.is_none() {
            return;
        }
        let (mut sign_out, mut browser, mut with_key, mut cancel) = (false, false, false, false);
        theme::card_frame(p, false, 12).inner_margin(Margin::symmetric(15, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, p, "Nexus Mods");
            ui.add_space(4.0);
            if self.online.account_job.is_some() {
                ui.horizontal_wrapped(|ui| {
                    theme::working(ui, p, "Signing in…");
                    cancel = ui.button("Cancel sign-in").clicked();
                });
            } else if let Some(who) = &self.online.who {
                ui.horizontal_wrapped(|ui| {
                    let kind = if who.is_premium { "Premium" } else { "free account" };
                    ui.label(RichText::new(format!("Signed in as {} ({kind}).", who.name)).color(p.text_primary));
                    sign_out = ui.button("Sign out").clicked();
                });
                if !who.is_premium {
                    note(ui, p, "With a free account, start each download with Mod Manager Download on the site.");
                }
            } else {
                note(ui, p, "Optional. Sign in to download mods from Nexus Mods here. Everything else works without it.");
                if self.online.nexus.client_id.is_some() {
                    browser = ui.button("Sign in with your browser").clicked();
                }
                if self.online.nexus.personal_keys {
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label("Personal API key");
                        let edit = egui::TextEdit::singleline(&mut self.online.key_input)
                            .password(true)
                            .desired_width(200.0);
                        ui.add(edit).labelled_by(label.id);
                        let filled = !self.online.key_input.trim().is_empty();
                        with_key = ui.add_enabled(filled, egui::Button::new("Sign in with key")).clicked();
                    });
                    note(ui, p, "This is a test build. The key is kept in Windows Credential Manager on this PC only.");
                }
            }
            if let Some(why) = &self.online.account_problem {
                ui.colored_label(p.coral, why);
            }
            self.render_link_handler(ui, p);
        });
        ui.add_space(8.0);
        if cancel {
            if let Some((_, flag)) = &self.online.account_job {
                flag.cancel();
            }
        }
        if sign_out {
            self.sign_out();
        }
        if browser {
            self.sign_in_with_browser(ui.ctx());
        }
        if with_key {
            let key = Secret::new(std::mem::take(&mut self.online.key_input).trim());
            self.start_sign_in(ui.ctx(), move |sign_in, web, limits, cancel| {
                sign_in.with_key(&*web, &limits, &key, &cancel)
            });
        }
    }

    fn render_link_handler(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(links) = &self.online.links else {
            return;
        };
        ui.add_space(8.0);
        let owner = links.owner();
        let before = links.previous_owner();
        let ours = owner == LinkOwner::ThisApp;
        let text = match (&owner, before) {
            _ if self.online.nexus.game.is_none() => {
                "Fable has no address on Nexus Mods that this app knows, so there are no links to open yet.".to_owned()
            }
            (LinkOwner::ThisApp, Some(name)) => {
                format!("Links for other games go on to {name}. It gets all of them back when you turn this off.")
            }
            (LinkOwner::ThisApp, None) => "Mod Manager Download on the site opens this manager.".to_owned(),
            (LinkOwner::Other(name), _) => format!("{name} opens these links now."),
            (LinkOwner::OtherCopy, _) => "A copy of this manager in another folder opens these links now.".to_owned(),
            (LinkOwner::WindowsChoice, _) => {
                "Another program is chosen for NXM links in Windows. You can change that in Windows Settings, under Default apps.".to_owned()
            }
            (LinkOwner::Nobody, _) => "No program on this PC opens these links now.".to_owned(),
        };
        let can = ours || (self.online.nexus.game.is_some() && owner != LinkOwner::WindowsChoice);
        let mut on = ours;
        let toggled = ui
            .add_enabled_ui(can, |ui| {
                theme::labeled_pill_toggle(ui, p, &mut on, "Open Mod Manager Download links here").changed()
            })
            .inner;
        note(ui, p, &text);
        if !toggled {
            return;
        }
        match owner {
            LinkOwner::ThisApp => self.give_links_back(),
            LinkOwner::Other(name) => self.online.confirm_take = Some(name),
            _ => self.take_links(),
        }
    }

    fn take_links(&mut self) {
        if let Some(links) = &mut self.online.links {
            match links.take() {
                Ok(()) => self.push_toast(false, "Mod Manager Download links open this manager now.".to_owned(), None),
                Err(why) => self.push_toast(true, why, None),
            }
        }
    }

    fn give_links_back(&mut self) {
        if let Some(links) = &mut self.online.links {
            let text = match links.previous_owner() {
                Some(name) => format!("{name} opens Mod Manager Download links again."),
                None => "This manager no longer opens Mod Manager Download links.".to_owned(),
            };
            match links.give_back() {
                Ok(()) => self.push_toast(false, text, None),
                Err(why) => self.push_toast(true, why, None),
            }
        }
    }

    /// Asks before another program loses its links.
    pub(super) fn render_take_links_dialog(&mut self, ctx: &egui::Context) {
        let Some(name) = &self.online.confirm_take else {
            return;
        };
        let (mut yes, mut no) = (false, false);
        theme::dialog("Open these links here?", 440.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                ui.label(format!(
                    "{name} opens Mod Manager Download links on this PC now. If you go on, this manager opens them instead.\n\nLinks for other games still go to {name}, and it gets all of them back when you turn this off.",
                ));
            });
            theme::dialog_footer(ui, |ui| {
                ui.horizontal(|ui| {
                    yes = ui.button("Open them here").clicked();
                    no = ui.button(format!("Keep {name}")).clicked();
                });
            });
        });
        if yes {
            self.take_links();
        }
        if yes || no {
            self.online.confirm_take = None;
        }
    }
}

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(14.5).semibold().color(p.text_primary));
}

fn note(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(p.text_secondary));
}

/// Deletes what downloads of earlier days left behind.
fn remove_old_parts(partial: &Path) {
    for entry in fs::read_dir(partial).into_iter().flatten().flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > Duration::from_secs(24 * 3600)));
        if old && path.extension().is_some_and(|e| e == "part") {
            let _ = fs::remove_file(path);
        }
    }
}

/// Where a download comes from, in a few words.
fn site(source: &Source) -> &'static str {
    match source {
        Source::Nexus(_) => "Nexus Mods",
        Source::Github(_) => "GitHub",
    }
}

fn download_row(ui: &mut Ui, p: &Palette, d: &Download, folder_ready: bool) -> Option<Click> {
    let progress = d.progress();
    ui.label(RichText::new(d.title()).semibold().color(p.text_primary));
    let mut click = None;
    let mut button = |ui: &mut Ui, label: &str, does: Click| {
        if ui.button(label).clicked() {
            click = Some(does);
        }
    };
    let (text, color) = match &d.state {
        State::NeedsOk => ("A link from outside the app asks for this. Download it only if that was you.".to_owned(), p.gold),
        State::Waiting if !folder_ready => ("Waits until your game folder is ready.".to_owned(), p.text_secondary),
        State::Waiting => ("Waiting.".to_owned(), p.text_secondary),
        State::Running(_) => (progress_text(&progress), p.text_secondary),
        State::Stopping { .. } => ("Stopping…".to_owned(), p.text_secondary),
        State::Paused => (format!("Paused. {}", amount_text(&progress)), p.text_secondary),
        State::Until(time) => (format!("{} takes no more requests for now. This goes on {}.", site(&d.source), wait_text(*time)), p.gold),
        State::NeedsSignIn => ("Sign in to Nexus Mods under Settings. Then this goes on by itself.".to_owned(), p.gold),
        State::Choose { .. } => ("This release has several files. Which one do you want?".to_owned(), p.gold),
        State::Failed { why, .. } => (why.clone(), p.coral),
        State::Ready { arrived, .. } => {
            let checked = if arrived.confirmed {
                format!("Downloaded. It is the file that was published on {}.", site(&d.source))
            } else {
                format!("Downloaded. {} has no fingerprint of this file, so only its size was checked.", site(&d.source))
            };
            (checked, if arrived.confirmed { p.accent_highlight } else { p.gold })
        }
    };
    ui.label(RichText::new(text).size(12.0).color(color));
    if matches!(d.state, State::Running(_) | State::Paused) {
        if let Some(part) = percent(&progress) {
            ui.add(egui::ProgressBar::new(part).desired_height(6.0).fill(p.accent));
        }
    }
    ui.add_space(4.0);
    if let State::Choose { tag, files } = &d.state {
        for file in files.iter().take(30) {
            let label = format!("{} ({})", crate::online::nexus::shown(&file.name, 80), format_bytes(file.size));
            button(ui, &label, Click::Take { tag: tag.clone(), asset: file.name.clone() });
        }
    }
    ui.horizontal_wrapped(|ui| {
        match &d.state {
            State::NeedsOk => button(ui, "Download it", Click::Start),
            State::Running(_) => button(ui, "Pause", Click::Pause),
            State::Paused => button(ui, "Go on", Click::Start),
            State::Failed { again: Again::Yes, .. } => button(ui, "Try again", Click::Start),
            State::Failed { again: Again::FromPage, .. } => {
                if let Some(url) = d.source.page() {
                    button(ui, "Open the mod's page…", Click::OpenPage(url));
                }
            }
            State::Ready { .. } => button(ui, "Install…", Click::Install),
            _ => {}
        }
        let label = match d.state {
            State::Ready { .. } => "Remove from this list",
            _ => "Cancel download",
        };
        if !matches!(d.state, State::Stopping { .. }) {
            button(ui, label, Click::Remove);
        }
    });
    click
}

/// Fills in where a downloaded file came from.
pub(super) fn note_origin(payload: &mut PlannedPayload, origin: &ModOrigin) {
    if let PlannedPayload::Mods { mods, .. } = payload {
        for item in mods {
            item.origin = Some(origin.clone());
            if item.source_url.is_none() {
                item.source_url = origin.page();
            }
        }
    }
}

#[cfg(test)]
impl ModsApp {
    /// Shows a download in a given state, without downloading anything.
    pub(super) fn show_download_for_test(&mut self, which: &str) {
        let link = |repo: &str| {
            Source::Github(GithubLink { owner: "me".to_owned(), repo: repo.to_owned(), tag: None, asset: None })
        };
        let never = || {
            Job::start("test", &egui::Context::default(), || loop {
                std::thread::park();
            })
        };
        let origin = ModOrigin::Github {
            owner: "me".to_owned(),
            repo: "roads".to_owned(),
            tag: "v1".to_owned(),
            asset: "roads.zip".to_owned(),
        };
        let state = match which {
            "asks" => State::NeedsOk,
            "running" => State::Running(never().unwrap()),
            _ => State::Ready {
                arrived: Arrived { path: PathBuf::new(), sha256: String::new(), origin, confirmed: true },
                announced: false,
            },
        };
        self.online.downloads.push(Download {
            id: 1,
            source: link("a-very-long-name-of-a-mod-about-roads-and-bridges"),
            state,
            progress: Arc::default(),
            cancel: CancelFlag::default(),
            part: None,
        });
    }

    pub(super) fn clear_downloads_for_test(&mut self) {
        self.online.downloads.clear();
    }
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
