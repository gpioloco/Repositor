use crate::{
    catalog::{Context, Kind},
    check::{self, Method},
    edit::{self, Change},
    inventory::{self, Inventory, Remote},
    sources::{Format, Source},
    storage::Store,
};
use anyhow::{Result, anyhow, ensure};
use crossterm::event::{KeyCode as Key, KeyEvent, KeyModifiers as Mod};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Managers,
    Remotes,
    Settings,
}
#[derive(Clone)]
pub struct Field {
    pub label: String,
    pub value: String,
    pub secret: bool,
    pub cursor: usize,
}
impl Field {
    fn new(label: &str, value: &str, secret: bool) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            secret,
            cursor: value.len(),
        }
    }
    fn insert(&mut self, text: &str) {
        let clean = inventory::clean(text);
        if self.value.len() + clean.len() <= 8192 {
            self.value.insert_str(self.cursor, &clean);
            self.cursor += clean.len();
        }
    }
    fn prev(&self) -> usize {
        self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map(|p| p.0)
            .unwrap_or(0)
    }
    fn next(&self) -> usize {
        self.cursor
            + self.value[self.cursor..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0)
    }
}

#[derive(Clone)]
pub enum Purpose {
    Add(Source, Option<u64>),
    Edit,
    Variable(Option<String>),
    Location,
    Auth(Method, Option<String>),
    DockerLogin(Option<String>),
    ReLogin(Box<crate::login::Login>),
    NativeAdd(Kind),
}
#[derive(Clone)]
pub enum Pick {
    WingetMode,
    Target,
    Editor(Vec<PathBuf>),
    Method(Vec<Method>),
    Credential(Method),
}
#[derive(Clone)]
pub enum Delete {
    Remote,
    Native,
    Docker(String),
    Variable(String),
}
pub enum Dialog {
    Form {
        title: String,
        note: String,
        fields: Vec<Field>,
        focus: usize,
        purpose: Purpose,
    },
    Pick {
        title: String,
        note: String,
        options: Vec<String>,
        index: usize,
        pick: Pick,
    },
    Confirm {
        title: String,
        note: String,
        action: Delete,
    },
    Text {
        title: String,
        body: String,
        offset: u16,
    },
}
#[derive(Default)]
pub struct Checks {
    pub reach: String,
    pub auth: String,
}
type RowId = (Kind, String, String, String, u64);
enum Finished {
    Winget(u64, Result<Vec<Remote>>),
    Saved(Result<String>),
    Check {
        key: RowId,
        method: Method,
        generation: u64,
        message: String,
    },
}
pub struct App {
    pub ctx: Context,
    pub store: Store,
    pub records: Vec<Inventory>,
    pub page: Page,
    pub previous: Page,
    pub manager: usize,
    pub remote: usize,
    pub setting: usize,
    pub dialog: Option<Dialog>,
    pub status: String,
    pub error: bool,
    pub quit: bool,
    pub editor: Option<PathBuf>,
    pub checks: HashMap<RowId, Checks>,
    generation: u64,
    tx: Sender<Finished>,
    rx: Receiver<Finished>,
    pending: usize,
    saving: bool,
    needs_scan: bool,
    winget_loading: bool,
}

fn moved(i: usize, by: isize, len: usize) -> usize {
    i.saturating_add_signed(by).min(len.saturating_sub(1))
}

impl App {
    pub fn new(ctx: Context, store: Store) -> Self {
        let records = inventory::scan_files(&ctx);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            ctx,
            store,
            records,
            page: Page::Managers,
            previous: Page::Managers,
            manager: 0,
            remote: 0,
            setting: 0,
            dialog: None,
            status: String::new(),
            error: false,
            quit: false,
            editor: None,
            checks: HashMap::new(),
            generation: 0,
            tx,
            rx,
            pending: 0,
            saving: false,
            needs_scan: false,
            winget_loading: false,
        };
        app.load_winget();
        app
    }
    pub fn inv(&self) -> Option<&Inventory> {
        self.records.get(self.manager)
    }
    pub fn row(&self) -> Option<&Remote> {
        self.inv()?.remotes.get(self.remote)
    }
    fn id(kind: Kind, r: &Remote) -> RowId {
        (
            kind,
            r.source
                .as_ref()
                .map(|s| s.path.display().to_string())
                .unwrap_or_else(|| r.scope.into()),
            r.entry.key.clone(),
            r.entry.url.clone(),
            r.rev,
        )
    }
    pub fn checks_for(&self, kind: Kind, r: &Remote) -> Option<&Checks> {
        self.checks.get(&Self::id(kind, r))
    }
    fn row_id(&self) -> Option<RowId> {
        Some(Self::id(self.inv()?.manager.kind, self.row()?))
    }
    pub fn results(&self) -> Option<&Checks> {
        self.checks.get(&self.row_id()?)
    }
    pub fn update(&mut self) -> bool {
        let mut dirty = false;
        while let Ok(f) = self.rx.try_recv() {
            dirty = true;
            let (key, method, generation, message) = match f {
                Finished::Winget(generation, result) => {
                    self.winget_loading = false;
                    if generation != self.generation {
                        self.load_winget();
                        continue;
                    }
                    if let Some(i) = self
                        .records
                        .iter_mut()
                        .find(|i| i.manager.kind == Kind::Winget)
                    {
                        match result {
                            Ok(rows) => i.remotes = rows,
                            Err(e) => i.notices.push(e.to_string()),
                        }
                    }
                    continue;
                }
                Finished::Saved(result) => {
                    self.saving = false;
                    self.needs_scan = true;
                    self.error = result.is_err();
                    self.status = result.unwrap_or_else(|e| e.to_string());
                    continue;
                }
                Finished::Check {
                    key,
                    method,
                    generation,
                    message,
                } => (key, method, generation, message),
            };
            self.pending -= 1;
            if generation != self.generation {
                continue;
            }
            let selected = self.row_id().as_ref() == Some(&key);
            let v = self.checks.entry(key).or_default();
            if method == Method::Reach {
                v.reach = message.clone();
            } else {
                v.auth = message.clone();
            }
            if selected {
                self.status = message;
                self.error = false;
            }
        }
        if self.needs_scan && self.dialog.is_none() {
            self.needs_scan = false;
            self.refresh();
            dirty = true;
        }
        dirty
    }
    fn load_winget(&mut self) {
        if self.winget_loading
            || !self
                .records
                .iter()
                .any(|i| i.manager.kind == Kind::Winget && i.executable.is_some())
        {
            return;
        }
        self.winget_loading = true;
        let tx = self.tx.clone();
        let generation = self.generation;
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(Finished::Winget(
                generation,
                crate::windows_managers::winget_rows(&ctx),
            ));
        });
    }
    pub fn loading(&self) -> bool {
        self.winget_loading && self.inv().is_some_and(|i| i.manager.kind == Kind::Winget)
    }
    pub fn refresh(&mut self) {
        let k = self.inv().map(|i| i.manager.kind);
        let identity = self.row_id();
        self.records = inventory::scan_files(&self.ctx);
        self.manager = self
            .records
            .iter()
            .position(|v| Some(v.manager.kind) == k)
            .unwrap_or(0);
        self.remote = self
            .inv()
            .and_then(|i| {
                identity.as_ref().and_then(|(_, p, key, _, _)| {
                    i.remotes.iter().position(|r| {
                        r.entry.key == *key
                            && r.source
                                .as_ref()
                                .map(|s| s.path.display().to_string())
                                .unwrap_or_else(|| r.scope.into())
                                == *p
                    })
                })
            })
            .unwrap_or_else(|| {
                self.remote.min(
                    self.inv()
                        .map(|i| i.remotes.len().saturating_sub(1))
                        .unwrap_or(0),
                )
            });
        self.checks.clear();
        self.generation += 1;
        self.load_winget();
        if self.page == Page::Remotes && self.inv().is_none() {
            self.page = Page::Managers;
        }
    }
    fn message(&mut self, m: &str) {
        self.status = m.into();
        self.error = false;
    }
    pub fn handle(&mut self, key: KeyEvent) {
        if key.modifiers.contains(Mod::CONTROL) && key.code == Key::Char('c') {
            self.quit = true;
            return;
        }
        self.error = false;
        let result = if self.dialog.is_some() {
            self.in_dialog(key)
        } else {
            self.on_page(key.code)
        };
        if let Err(e) = result {
            self.error = true;
            self.status = e.to_string();
        }
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(Dialog::Form { fields, focus, .. }) = &mut self.dialog
            && let Some(field) = fields.get_mut(*focus)
        {
            field.insert(text);
        }
    }
    fn on_page(&mut self, key: Key) -> Result<()> {
        let editor_managed = self.page == Page::Remotes
            && self
                .inv()
                .is_some_and(|i| matches!(i.manager.kind, Kind::Gradle | Kind::Pacman));
        let adding_in_editor = key == Key::Char('a') && editor_managed;
        let key = if editor_managed && matches!(key, Key::Char('a' | 'e' | 'd')) {
            Key::Char('E')
        } else {
            key
        };
        let delta = match key {
            Key::Char('j') | Key::Down => Some(1),
            Key::Char('k') | Key::Up => Some(-1),
            Key::PageDown => Some(8),
            Key::PageUp => Some(-8),
            Key::Home => Some(-100000),
            Key::End => Some(100000),
            _ => None,
        };
        if let Some(d) = delta {
            match self.page {
                Page::Managers => {
                    self.manager = moved(self.manager, d, self.records.len());
                    self.remote = 0;
                }
                Page::Remotes => {
                    self.remote = moved(
                        self.remote,
                        d,
                        self.inv().map(|i| i.remotes.len()).unwrap_or(0),
                    )
                }
                Page::Settings => {
                    self.setting = moved(self.setting, d, 2 + self.store.settings.variables.len())
                }
            }
            self.status.clear();
            return Ok(());
        }
        match key {
            Key::Char('q') => self.quit = true,
            Key::Char('?') => {
                self.dialog = Some(Dialog::Text {
                    title: "Keyboard reference".into(),
                    body: HELP.into(),
                    offset: 0,
                })
            }
            Key::Char('s') if self.page != Page::Settings => {
                self.previous = self.page;
                self.page = Page::Settings;
                self.status.clear();
            }
            Key::Char('h') | Key::Left | Key::Esc => {
                self.page = match self.page {
                    Page::Settings => self.previous,
                    _ => Page::Managers,
                };
                self.status.clear();
            }
            Key::Char('r') if self.page != Page::Settings => {
                self.refresh();
                self.message("Registry inventory refreshed");
            }
            Key::Char('l') | Key::Right | Key::Enter => match self.page {
                Page::Managers if self.inv().is_some() => {
                    self.page = Page::Remotes;
                    self.status.clear();
                }
                Page::Remotes => {
                    let body = self.detail();
                    self.dialog = Some(Dialog::Text {
                        title: "Repository details".into(),
                        body,
                        offset: 0,
                    });
                }
                Page::Settings => self.open_setting()?,
                _ => {}
            },
            Key::Char('a') if self.page == Page::Settings => self.variable(None),
            Key::Char('e') if self.page == Page::Settings => self.open_setting()?,
            Key::Char('d') if self.page == Page::Settings && self.setting >= 2 => {
                let key = self.variable_key()?;
                self.dialog = Some(Dialog::Confirm {
                    title: "Remove stored value?".into(),
                    note: key.clone(),
                    action: Delete::Variable(key),
                });
            }
            Key::Char('a') if self.page == Page::Remotes => {
                let i = self.inv().unwrap();
                if crate::native_sources::supports_add(i.manager.kind) {
                    let kind = i.manager.kind;
                    let mut fields = vec![
                        Field::new("Name", "", false),
                        Field::new("Repository URL", "", false),
                    ];
                    if kind == Kind::Brew {
                        fields[0] = Field::new("Owner/repository", "", false);
                    }
                    if kind == Kind::Flatpak {
                        fields.push(Field::new("Installation", "user", false));
                    }
                    if kind == Kind::Winget {
                        fields.push(Field::new("Source type (optional)", "", false));
                    }
                    self.form(
                        "Add source",
                        "Use the native package manager",
                        fields,
                        Purpose::NativeAdd(kind),
                    );
                    return Ok(());
                }
                ensure!(
                    !i.targets.is_empty(),
                    "No writable repository format for this manager"
                );
                if i.targets.len() == 1 && i.manager.kind != Kind::Docker {
                    self.add_form(0)?;
                } else {
                    self.dialog = Some(Dialog::Pick {
                        title: "Add repository to".into(),
                        note: "Choose the configuration file to change".into(),
                        options: (i.manager.kind == Kind::Docker)
                            .then(|| "Registry login · Docker credential store".into())
                            .into_iter()
                            .chain(i.targets.iter().map(|s| {
                                format!(
                                    "{} · {}",
                                    if s.format == Format::Mirrors {
                                        if s.scope == "System" {
                                            "Daemon mirrors"
                                        } else {
                                            "Rootless mirrors"
                                        }
                                    } else {
                                        s.scope
                                    },
                                    self.ctx.short(&s.path)
                                )
                            }))
                            .collect(),
                        index: 0,
                        pick: Pick::Target,
                    });
                }
            }
            Key::Char('e') if self.page == Page::Remotes => {
                let r = self.row().ok_or_else(|| anyhow!("Select a repository"))?;
                if let Some(explicit) = r.explicit_search {
                    self.dialog = Some(Dialog::Pick {
                        title: "WinGet search mode".into(),
                        note: format!("{} · {}", r.entry.name, r.entry.url),
                        options: vec![
                            "Include in all searches".into(),
                            "Only when named with --source".into(),
                        ],
                        index: usize::from(explicit),
                        pick: Pick::WingetMode,
                    });
                    return Ok(());
                }
                if self.login_row() {
                    self.docker_form(Some(r.entry.url.clone()));
                    return Ok(());
                }
                ensure!(
                    r.entry.editable || crate::native_sources::can_edit(r),
                    "This entry is read-only"
                );
                let mut note = self.origin();
                if self.inv().unwrap().manager.kind == Kind::Nuget {
                    note.push_str("\nSaved credentials follow this feed name to the new URL.");
                } else if self.inv().unwrap().manager.kind == Kind::Maven {
                    note.push_str("\nMaven associates server credentials with this repository id.");
                }
                self.form(
                    "Edit endpoint",
                    &note,
                    vec![Field::new("URL", &r.entry.url, false)],
                    Purpose::Edit,
                );
            }
            Key::Char('d') if self.page == Page::Remotes => {
                let r = self.row().ok_or_else(|| anyhow!("Select a repository"))?;
                if self.login_row() {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Log out of this registry?".into(),
                        note: format!("Docker will remove the saved login for {}", r.entry.url),
                        action: Delete::Docker(r.entry.url.clone()),
                    });
                    return Ok(());
                }
                if crate::native_sources::can_edit(r) || r.scope == "WinGet" {
                    self.dialog = Some(Dialog::Confirm {
                        title: "Remove native source?".into(),
                        note: format!("{} · {}", r.entry.name, r.entry.url),
                        action: Delete::Native,
                    });
                    return Ok(());
                }
                ensure!(r.entry.editable, "This entry is read-only");
                let mut note = format!("{}\n{}\n{}", r.entry.name, r.entry.url, self.origin());
                if self.inv().unwrap().manager.kind == Kind::Nuget {
                    note.push_str("\nAlso removes this feed's login from this file. Package mappings stay in place.");
                }
                self.dialog = Some(Dialog::Confirm {
                    title: "Remove repository?".into(),
                    note,
                    action: Delete::Remote,
                });
            }
            Key::Char('x') if self.page == Page::Remotes => self.change(&Change::Toggle)?,
            Key::Char('c') if self.page == Page::Remotes => {
                self.start_check(Method::Reach, String::new())?
            }
            Key::Char('v') if self.page == Page::Remotes => self.method()?,
            Key::Char('w') if self.page == Page::Remotes => {
                let i = self.inv().unwrap();
                let wiki = crate::wiki::reference(&self.ctx, i, self.row());
                self.dialog = Some(Dialog::Text {
                    title: format!("{} · quick reference", i.manager.name),
                    body: format!("{}\n\nDiscovered files\n{}", wiki.text(), {
                        let paths = i
                            .files
                            .iter()
                            .filter(|s| s.path.is_file())
                            .map(|s| s.path.display().to_string())
                            .collect::<Vec<_>>();
                        if paths.is_empty() {
                            "No file-backed definitions found".into()
                        } else {
                            paths.join("\n")
                        }
                    }),
                    offset: 0,
                });
            }
            Key::Char('L') if self.page == Page::Remotes => {
                let i = self.inv().unwrap();
                let r = self.row().ok_or_else(|| anyhow!("Select a repository"))?;
                if i.manager.kind == Kind::Nuget {
                    ensure!(
                        !i.remotes.iter().any(|v| v.entry.enabled
                            && v.entry.name.eq_ignore_ascii_case(&r.entry.name)
                            && v.entry.url != r.entry.url),
                        "NuGet uses this name for multiple endpoints. Give the feeds unique names first"
                    );
                }
                let plan = crate::login::Login::plan(&self.ctx, i.manager.kind, r)?;
                let mut fields = vec![];
                if let Some((label, initial)) = plan.username() {
                    fields.push(Field::new(label, initial, false));
                }
                fields.push(Field::new("New token or @stored-key", "", true));
                let note = plan.note.clone();
                self.form("Re-login", &note, fields, Purpose::ReLogin(Box::new(plan)));
            }
            Key::Char('E') if self.page != Page::Settings => {
                if self.page == Page::Remotes
                    && !adding_in_editor
                    && let Some(p) = self.row().and_then(Remote::source_path)
                {
                    self.editor = Some(p.to_owned());
                } else {
                    let i = self.inv().ok_or_else(|| anyhow!("Select a manager"))?;
                    let mut paths: Vec<_> = crate::sources::sources(&self.ctx, i.manager.kind)
                        .into_iter()
                        .filter(|s| s.path.is_file())
                        .map(|s| s.path)
                        .collect();
                    if paths.is_empty() {
                        match i.manager.kind {
                            Kind::Gradle => paths.push(self.ctx.cwd.join("settings.gradle.kts")),
                            Kind::Pacman => paths.push(self.ctx.etc.join("pacman.conf")),
                            _ => {}
                        }
                    }
                    ensure!(!paths.is_empty(), "No native configuration file found");
                    if paths.len() == 1 {
                        self.editor = Some(paths[0].clone());
                    } else {
                        self.dialog = Some(Dialog::Pick {
                            title: "Open source file".into(),
                            note: "Use your terminal editor to change the native configuration"
                                .into(),
                            options: paths.iter().map(|p| self.ctx.short(p)).collect(),
                            index: 0,
                            pick: Pick::Editor(paths),
                        });
                    }
                }
            }
            Key::Char('!') if self.page != Page::Settings => {
                let notes = self.inv().map(|i| i.notices.join("\n")).unwrap_or_default();
                self.dialog = Some(Dialog::Text {
                    title: "Scan notes".into(),
                    body: if notes.is_empty() {
                        "All discovered files were readable".into()
                    } else {
                        notes
                    },
                    offset: 0,
                });
            }
            _ => {}
        }
        Ok(())
    }
    pub fn origin(&self) -> String {
        self.row()
            .map(|r| {
                r.source_path()
                    .map(|p| self.ctx.short(p))
                    .unwrap_or_else(|| r.scope.into())
            })
            .unwrap_or_default()
    }
    pub fn row_state(&self) -> &'static str {
        let Some(r) = self.row() else {
            return "";
        };
        if r.scope == "Built-in" {
            "Built-in reference"
        } else if !r.entry.enabled && !r.entry.toggle {
            "Inactive definition"
        } else if !r.entry.enabled {
            "Disabled"
        } else if r.entry.toggle {
            "Enabled"
        } else {
            "Configured"
        }
    }
    pub fn source_detail(&self) -> String {
        let mut text = self.origin();
        if let Some(note) = self.row().and_then(|r| r.annotation.as_ref()) {
            text.push_str(" · ");
            text.push_str(note);
        }
        text
    }
    pub fn detail(&self) -> String {
        let Some(r) = self.row() else {
            return "No configured repositories".into();
        };
        let result = self.results();
        let reach = result
            .map(|v| v.reach.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Unchecked");
        let auth = result
            .map(|v| v.auth.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Unchecked");
        format!(
            "{}\n{}\n\nEndpoint\n{}\n\nSource · {}\n{}\n\nReachability\n{}\n\nCredential\n{}{}",
            r.entry.name,
            self.row_state(),
            r.entry.url,
            r.scope,
            self.source_detail(),
            reach,
            auth,
            if r.entry.protected {
                "\n\nPrivate URL fields are hidden"
            } else {
                ""
            }
        )
    }
    fn variable_key(&self) -> Result<String> {
        self.setting
            .checked_sub(2)
            .and_then(|n| self.store.settings.variables.keys().nth(n))
            .cloned()
            .ok_or_else(|| anyhow!("Select a stored key"))
    }
    fn variable(&mut self, key: Option<String>) {
        let k = key.as_deref().unwrap_or_default();
        self.form(
            if key.is_some() {
                "Edit stored value"
            } else {
                "Add stored value"
            },
            "Stored as plaintext in your owner-only settings file",
            vec![
                Field::new("Key", k, false),
                Field::new(
                    "Value",
                    self.store
                        .settings
                        .variables
                        .get(k)
                        .map(String::as_str)
                        .unwrap_or_default(),
                    true,
                ),
            ],
            Purpose::Variable(key),
        );
    }
    fn open_setting(&mut self) -> Result<()> {
        match self.setting {
            0 => {
                self.store.save(|s| s.brand_icons = !s.brand_icons)?;
                self.message("Icon style saved");
            }
            1 => self.form(
                "Move settings file",
                "An alias at the old location keeps future launches working",
                vec![Field::new(
                    "Absolute path",
                    &self.store.path.display().to_string(),
                    false,
                )],
                Purpose::Location,
            ),
            _ => self.variable(Some(self.variable_key()?)),
        }
        Ok(())
    }
    fn form(&mut self, title: &str, note: &str, fields: Vec<Field>, purpose: Purpose) {
        self.status.clear();
        self.dialog = Some(Dialog::Form {
            title: title.into(),
            note: note.into(),
            fields,
            focus: 0,
            purpose,
        });
    }
    fn add_form(&mut self, index: usize) -> Result<()> {
        let docker = self.inv().unwrap().manager.kind == Kind::Docker;
        if docker && index == 0 {
            self.docker_form(None);
            return Ok(());
        }
        let s = self.inv().unwrap().targets[index - usize::from(docker)].clone();
        let rev = inventory::read(&s.path)?
            .as_deref()
            .map(inventory::revision);
        let name = match s.format {
            Format::Pip => "global.extra-index-url",
            Format::Npm | Format::Bun => "registry",
            _ => "",
        };
        let mut fields = Vec::new();
        if !matches!(
            s.format,
            Format::Mirrors | Format::Go | Format::Conda | Format::Gem
        ) {
            fields.push(Field::new(edit::name_hint(s.format), name, false));
        }
        if s.format == Format::Vcpkg {
            fields = vec![
                Field::new("Package patterns", "", false),
                Field::new("Baseline Git commit", "", false),
            ];
        }
        if s.format == Format::Maven && s.scope == "User" {
            fields.push(Field::new("Mirror of (ids or pattern)", "central", false));
        }
        fields.push(Field::new(
            if s.format == Format::Nuget {
                "URL or folder path"
            } else {
                "URL"
            },
            "",
            false,
        ));
        let mut note = self.ctx.short(&s.path);
        if s.format == Format::Nuget {
            note.push_str("\nChoose a unique feed name. NuGet looks up credentials by name.");
        }
        self.form("Add repository", &note, fields, Purpose::Add(s, rev));
        Ok(())
    }
    pub fn login_row(&self) -> bool {
        self.row().is_some_and(|r| {
            !r.entry.protected
                && r.source
                    .as_ref()
                    .is_some_and(|s| s.format == Format::Docker)
        })
    }
    fn docker_form(&mut self, host: Option<String>) {
        let mut fields = Vec::new();
        if host.is_none() {
            fields.push(Field::new("Registry host", "", false));
        }
        fields.push(Field::new("Username", "", false));
        fields.push(Field::new("Token or @stored-key", "", true));
        self.form(
            "Docker login",
            host.as_deref()
                .unwrap_or("Docker saves this login in its configured credential store"),
            fields,
            Purpose::DockerLogin(host.clone()),
        );
    }
    fn native_change(
        &mut self,
        k: Kind,
        r: Option<Remote>,
        ch: Change,
        source_type: String,
    ) -> Result<()> {
        ensure!(!self.saving, "Another change is running");
        self.saving = true;
        let ctx = self.ctx.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Finished::Saved(crate::native_sources::change(
                &ctx,
                k,
                r.as_ref(),
                &ch,
                &source_type,
            )));
        });
        self.message("Updating native source…");
        Ok(())
    }
    fn docker_job(&mut self, registry: String, creds: Option<(String, String)>) -> Result<()> {
        let host = crate::docker::host(&registry)?;
        ensure!(!self.saving, "A Docker login change is already running");
        self.saving = true;
        let ctx = self.ctx.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let creds = creds.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
            let _ = tx.send(Finished::Saved(crate::docker::login(&ctx, &host, creds)));
        });
        self.message("Updating Docker login…");
        Ok(())
    }
    fn change(&mut self, ch: &Change) -> Result<()> {
        let r = self.row().ok_or_else(|| anyhow!("Select a repository"))?;
        if r.explicit_search.is_some() && matches!(ch, Change::Toggle) {
            return self.native_change(
                Kind::Winget,
                Some(r.clone()),
                Change::Toggle,
                String::new(),
            );
        }
        if crate::native_sources::can_edit(r) {
            return self.native_change(
                self.inv().unwrap().manager.kind,
                Some(r.clone()),
                ch.clone(),
                String::new(),
            );
        }
        let s = r
            .source
            .as_ref()
            .ok_or_else(|| anyhow!("Built-in and environment entries are read-only"))?;
        if matches!(ch, Change::Toggle)
            && let Some((target, rev)) = &r.toggle_target
        {
            ensure!(
                inventory::read(&s.path)?
                    .as_deref()
                    .map(inventory::revision)
                    == Some(r.rev),
                "Feed definition changed. Refresh first"
            );
            edit::nuget_flag(target, *rev, &r.entry.key, !r.entry.enabled)?;
            self.refresh();
            self.message("NuGet enabled flag saved");
            return Ok(());
        }
        edit::apply(
            &self.ctx,
            self.inv().unwrap().manager.kind,
            s,
            Some(r.rev),
            Some(&r.entry),
            ch,
        )?;
        self.refresh();
        self.message("Repository configuration saved");
        Ok(())
    }
    fn method(&mut self) -> Result<()> {
        let r = self.row().ok_or_else(|| anyhow!("Select a repository"))?;
        ensure!(
            crate::nuget::selected_folder(&self.ctx, self.inv().unwrap().manager.kind, r).is_none(),
            "Folder feeds use your OS account. Press c to check read access"
        );
        ensure!(
            r.entry.enabled,
            "Enable the repository before checking its login"
        );
        let kind = self.inv().unwrap().manager.kind;
        let mut methods = vec![];
        let mut options = vec![];
        let native = match kind {
            Kind::Docker => Some("Docker saved login · may refresh"),
            Kind::Nuget => Some("NuGet feed read · native providers"),
            Kind::Conan => Some("Conan session · may refresh login"),
            Kind::Npm | Kind::Pnpm | Kind::Bun => Some("npm profile · native login"),
            _ => None,
        };
        if let Some(label) = native {
            methods.push(Method::Native);
            options.push(label.into());
        }
        if kind == Kind::Docker {
            methods.push(Method::Basic);
            options.push("Basic · username and token".into());
        }
        methods.push(Method::Bearer);
        options.push("Bearer token".into());
        if kind != Kind::Docker {
            methods.push(Method::Basic);
            options.push("Basic · username and token".into());
        }
        self.dialog = Some(Dialog::Pick {
            title: "Verify credential".into(),
            note: r.entry.url.clone(),
            options,
            index: 0,
            pick: Pick::Method(methods),
        });
        Ok(())
    }
    fn credential(&mut self, method: Method) -> Result<()> {
        let url = check::destination(
            self.inv().unwrap().manager.kind,
            self.row().unwrap(),
            method,
        )?;
        ensure!(url.scheme() == "https", "Credentials require HTTPS");
        if self.store.settings.variables.is_empty() || method == Method::Native {
            return self.auth_form(method, None);
        }
        let mut options = vec!["Type once".into()];
        options.extend(self.store.settings.variables.keys().cloned());
        self.dialog = Some(Dialog::Pick {
            title: "Credential source".into(),
            note: format!("Request to {url}"),
            options,
            index: 0,
            pick: Pick::Credential(method),
        });
        Ok(())
    }
    fn auth_form(&mut self, method: Method, key: Option<String>) -> Result<()> {
        let url = check::destination(
            self.inv().unwrap().manager.kind,
            self.row().unwrap(),
            method,
        )?;
        let fields = if method == Method::Native || key.is_some() {
            vec![]
        } else {
            vec![Field::new(
                if method == Method::Basic {
                    "Username:token"
                } else {
                    "Bearer token"
                },
                "",
                true,
            )]
        };
        let note = match &key {
            Some(k) => format!("Use stored key {k} for\n{url}"),
            None => format!(
                "{} \n{url}",
                if method == Method::Native {
                    "Use the package manager's configured login for"
                } else {
                    "Send credential to"
                }
            ),
        };
        self.form(
            "Verify credential",
            &note,
            fields,
            Purpose::Auth(method, key),
        );
        Ok(())
    }
    fn start_check(&mut self, method: Method, secret: String) -> Result<()> {
        let r = self
            .row()
            .ok_or_else(|| anyhow!("Select a repository"))?
            .clone();
        let k = self.inv().unwrap().manager.kind;
        if crate::nuget::selected_folder(&self.ctx, k, &r).is_none() {
            check::destination(k, &r, method)?;
        }
        ensure!(
            self.pending < 4,
            "Four checks are running. Wait for a result"
        );
        let key = self.row_id().unwrap();
        let checks = self.checks.entry(key.clone()).or_default();
        let field = if method == Method::Reach {
            &mut checks.reach
        } else {
            &mut checks.auth
        };
        ensure!(field != "Checking…", "This check is already running");
        *field = "Checking…".into();
        let ctx = self.ctx.clone();
        let tx = self.tx.clone();
        let generation = self.generation;
        self.pending += 1;
        thread::spawn(move || {
            let message =
                check::run(&ctx, k, &r, method, &secret).unwrap_or_else(|e| e.to_string());
            let _ = tx.send(Finished::Check {
                key,
                method,
                generation,
                message,
            });
        });
        self.message("Checking…");
        Ok(())
    }
    fn submit(&mut self, p: &Purpose, fields: &[Field]) -> Result<()> {
        match p {
            Purpose::Add(s, rev) if s.format == Format::Maven && s.scope == "User" => {
                crate::maven::add_mirror(
                    s,
                    *rev,
                    fields[0].value.trim(),
                    fields[2].value.trim(),
                    fields[1].value.trim(),
                )?;
                self.refresh();
                self.message("Maven mirror added");
            }
            Purpose::NativeAdd(k) => {
                self.native_change(
                    *k,
                    None,
                    Change::Add {
                        name: fields[0].value.trim().into(),
                        url: fields[1].value.trim().into(),
                    },
                    fields.get(2).map(|f| f.value.trim()).unwrap_or("").into(),
                )?;
            }
            Purpose::Add(s, rev) if s.format == Format::Vcpkg => {
                crate::windows_managers::add_vcpkg(
                    s,
                    *rev,
                    &fields[0].value,
                    &fields[2].value,
                    &fields[1].value,
                )?;
                self.refresh();
                self.message("vcpkg registry added");
            }
            Purpose::Add(s, rev) => {
                let url = &fields.last().unwrap().value;
                let name = if fields.len() == 1 {
                    "mirror"
                } else {
                    fields[0].value.trim()
                };
                edit::apply(
                    &self.ctx,
                    self.inv().unwrap().manager.kind,
                    s,
                    *rev,
                    None,
                    &Change::Add {
                        name: name.into(),
                        url: url.into(),
                    },
                )?;
                self.refresh();
                if let Some(i) = self.inv().and_then(|i| {
                    i.remotes.iter().position(|r| {
                        r.source.as_ref().is_some_and(|f| f.path == s.path)
                            && r.entry.url.trim_end_matches('/') == url.trim_end_matches('/')
                    })
                }) {
                    self.remote = i;
                }
                self.message("Repository added");
            }
            Purpose::Edit => self.change(&Change::SetUrl(fields[0].value.clone()))?,
            Purpose::Variable(old) => {
                let name = fields[0].value.trim();
                ensure!(edit::simple_name(name), "Use a simple key name");
                ensure!(!fields[1].value.is_empty(), "Value is empty");
                ensure!(
                    old.as_deref() == Some(name)
                        || !self.store.settings.variables.contains_key(name),
                    "That key already exists"
                );
                self.store.save(|s| {
                    if let Some(k) = old {
                        s.variables.remove(k);
                    }
                    s.variables.insert(name.into(), fields[1].value.clone());
                })?;
                self.setting = 2 + self
                    .store
                    .settings
                    .variables
                    .keys()
                    .position(|k| k == name)
                    .unwrap();
                self.message("Stored value saved");
            }
            Purpose::Location => {
                let p = PathBuf::from(fields[0].value.trim());
                if self.ctx.demo {
                    ensure!(
                        p.starts_with(&self.ctx.home)
                            && !p.components().any(|p| p == std::path::Component::ParentDir),
                        "Demo settings must stay in the demo home"
                    );
                }
                self.store.relocate(&p)?;
                self.message("Settings file moved");
            }
            Purpose::ReLogin(plan) => {
                ensure!(!self.saving, "A credential update is running");
                let username = if fields.len() > 1 {
                    fields[0].value.clone()
                } else {
                    String::new()
                };
                let input = &fields.last().unwrap().value;
                let token = if let Some(k) = input.strip_prefix('@') {
                    self.store
                        .settings
                        .variables
                        .get(k)
                        .ok_or_else(|| anyhow!("No stored key has this name"))?
                } else {
                    input
                }
                .clone();
                ensure!(!token.is_empty(), "Enter a replacement token");
                let ctx = self.ctx.clone();
                let plan = plan.clone();
                let tx = self.tx.clone();
                self.saving = true;
                thread::spawn(move || {
                    let _ = tx.send(Finished::Saved(plan.run(&ctx, &username, &token)));
                });
                self.message("Updating credential…");
            }
            Purpose::DockerLogin(host) => {
                let raw = host.as_ref().unwrap_or(&fields[0].value).clone();
                let user = &fields[fields.len() - 2].value;
                let input = &fields.last().unwrap().value;
                let token = if let Some(k) = input.strip_prefix('@') {
                    self.store
                        .settings
                        .variables
                        .get(k)
                        .ok_or_else(|| anyhow!("No stored key has this name"))?
                } else {
                    input
                };
                ensure!(
                    !user.is_empty() && !token.is_empty(),
                    "Enter a username and token"
                );
                self.docker_job(raw, Some((user.clone(), token.clone())))?;
            }
            Purpose::Auth(method, key) => {
                let secret = key
                    .as_ref()
                    .and_then(|k| self.store.settings.variables.get(k))
                    .or_else(|| fields.first().map(|f| &f.value))
                    .cloned()
                    .unwrap_or_default();
                ensure!(
                    *method == Method::Native || !secret.is_empty(),
                    "Enter a credential"
                );
                self.start_check(*method, secret)?;
            }
        }
        Ok(())
    }
    fn in_dialog(&mut self, key: KeyEvent) -> Result<()> {
        let mut d = self.dialog.take().unwrap();
        if key.code == Key::Esc {
            self.status.clear();
            return Ok(());
        }
        let result = (|| -> Result<bool> {
            match &mut d {
                Dialog::Text { offset, .. } => match key.code {
                    Key::Char('q') | Key::Left | Key::Char('h') | Key::Enter => return Ok(true),
                    Key::Down | Key::Char('j') => *offset = offset.saturating_add(1),
                    Key::Up | Key::Char('k') => *offset = offset.saturating_sub(1),
                    Key::PageDown => *offset = offset.saturating_add(8),
                    Key::PageUp => *offset = offset.saturating_sub(8),
                    _ => {}
                },
                Dialog::Confirm { action, .. } => match key.code {
                    Key::Char('y') => {
                        match action {
                            Delete::Docker(host) => self.docker_job(host.clone(), None)?,
                            Delete::Native => self.native_change(
                                self.inv().unwrap().manager.kind,
                                self.row().cloned(),
                                Change::Remove,
                                String::new(),
                            )?,
                            Delete::Remote => self.change(&Change::Remove)?,
                            Delete::Variable(k) => {
                                self.store.save(|s| {
                                    s.variables.remove(k);
                                })?;
                                self.setting =
                                    self.setting.min(1 + self.store.settings.variables.len());
                                self.message("Stored value removed");
                            }
                        }
                        return Ok(true);
                    }
                    Key::Char('n') | Key::Enter => return Ok(true),
                    _ => {}
                },
                Dialog::Pick {
                    options,
                    index,
                    pick,
                    ..
                } => match key.code {
                    Key::Char('j') | Key::Down => *index = moved(*index, 1, options.len()),
                    Key::Char('k') | Key::Up => *index = moved(*index, -1, options.len()),
                    Key::Enter | Key::Right | Key::Char('l') => {
                        match pick {
                            Pick::Editor(paths) => self.editor = Some(paths[*index].clone()),
                            Pick::WingetMode => {
                                if self.row().and_then(|r| r.explicit_search) != Some(*index == 1) {
                                    self.change(&Change::Toggle)?;
                                }
                            }
                            Pick::Target => self.add_form(*index)?,
                            Pick::Method(methods) => self.credential(methods[*index])?,
                            Pick::Credential(m) => self.auth_form(
                                *m,
                                index
                                    .checked_sub(1)
                                    .and_then(|i| self.store.settings.variables.keys().nth(i))
                                    .cloned(),
                            )?,
                        }
                        return Ok(true);
                    }
                    _ => {}
                },
                Dialog::Form {
                    fields,
                    focus,
                    purpose,
                    ..
                } => {
                    let save = key.modifiers.contains(Mod::CONTROL) && key.code == Key::Char('s');
                    if save || (key.code == Key::Enter && *focus + 1 >= fields.len()) {
                        self.submit(purpose, fields)?;
                        return Ok(true);
                    }
                    if fields.is_empty() {
                        return Ok(false);
                    }
                    let len = fields.len();
                    let f = &mut fields[*focus];
                    match key.code {
                        Key::Enter | Key::Tab | Key::Down => *focus = (*focus + 1) % len,
                        Key::BackTab | Key::Up => *focus = (*focus + len - 1) % len,
                        Key::Char('u') if key.modifiers.contains(Mod::CONTROL) => {
                            f.value.clear();
                            f.cursor = 0;
                        }
                        Key::Char(c) if !key.modifiers.intersects(Mod::CONTROL | Mod::ALT) => {
                            f.insert(&c.to_string())
                        }
                        Key::Home => f.cursor = 0,
                        Key::End => f.cursor = f.value.len(),
                        Key::Left => f.cursor = f.prev(),
                        Key::Right => f.cursor = f.next(),
                        Key::Backspace => {
                            let p = f.prev();
                            f.value.replace_range(p..f.cursor, "");
                            f.cursor = p;
                        }
                        Key::Delete => {
                            let e = f.next();
                            f.value.replace_range(f.cursor..e, "");
                        }
                        _ => {}
                    }
                }
            }
            Ok(false)
        })();
        if !matches!(result, Ok(true)) {
            self.dialog = Some(d);
        }
        result.map(|_| ())
    }
}

const HELP: &str = "Navigation\n↑ ↓ / k j    Move selection\n← → / h l    Back or open\nEnter        Open selection or details\nPgUp PgDn    Move through a long list\nHome End     First or last row\n\nRepositories\nc            Check reachability\nv            Verify a credential\nL            Re-login to the selected URL\na / e / d    Add, edit URL, remove\nx            Enable or disable\nr            Rescan\n!            Read scan notes\nE            Open native config in your editor\nw            Expand commands and config paths\n\nSettings\ns            Open settings\na / e / d    Add, edit, remove stored values\nEnter        Change selected setting\n\nForms\nTab          Next field\nShift+Tab    Previous field\nCtrl+U       Clear field\nCtrl+S       Save or run check\nEsc          Cancel or go back\nq / Ctrl+C   Quit from a main screen";
