use crate::{
    catalog::{Context, Kind, MANAGERS, Manager},
    readers,
    sources::{self, Format, Source},
};
use anyhow::{Result, anyhow, ensure};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
use url::Url;

pub fn revision(data: &str) -> u64 {
    let mut state = DefaultHasher::new();
    data.hash(&mut state);
    state.finish()
}

pub fn read(path: &Path) -> Result<Option<String>> {
    let f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(f.metadata()?.is_file(), "Expected a regular file");
    let mut s = String::new();
    f.take(4 * 1024 * 1024 + 1).read_to_string(&mut s)?;
    ensure!(s.len() <= 4 * 1024 * 1024, "Config exceeds 4 MiB");
    Ok(Some(s))
}

pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub defined_in: Option<PathBuf>,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub protected: bool,
    pub embedded: bool,
    pub editable: bool,
    pub toggle: bool,
    pub key: String,
}

impl Entry {
    pub fn new(name: &str, raw: &str) -> Self {
        let plain = raw.trim().trim_matches(['"', '\'']);
        let sparse = plain.strip_prefix("sparse+");
        let embedded = Url::parse(sparse.unwrap_or(plain)).is_ok_and(|u| {
            (!u.username().is_empty() || u.password().is_some())
                && u.query().is_none()
                && u.fragment().is_none()
                && !u.path().contains("/t/")
        });
        let (url, protected) = if let Ok(mut u) = Url::parse(sparse.unwrap_or(plain)) {
            let sensitive = !u.username().is_empty()
                || u.password().is_some()
                || u.query().is_some()
                || u.fragment().is_some()
                || u.path().contains("/t/");
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.set_query(None);
            u.set_fragment(None);
            if u.path().contains("/t/") {
                u.set_path("/[private path]");
            }
            (
                format!("{}{}", if sparse.is_some() { "sparse+" } else { "" }, u),
                sensitive,
            )
        } else if plain.contains('@')
            || plain.contains('?')
            || plain.contains('#')
            || plain.contains("://")
        {
            ("[unresolved endpoint]".into(), true)
        } else {
            (clean(plain), false)
        };
        Self {
            defined_in: None,
            name: clean(name),
            url,
            enabled: true,
            protected,
            embedded,
            editable: false,
            toggle: false,
            key: name.to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Remote {
    pub entry: Entry,
    pub source: Option<Source>,
    pub scope: &'static str,
    pub rev: u64,
    pub toggle_target: Option<(Source, u64)>,
    pub annotation: Option<String>,
    pub explicit_search: Option<bool>,
}

impl Remote {
    pub fn source_path(&self) -> Option<&Path> {
        self.entry
            .defined_in
            .as_deref()
            .or_else(|| self.source.as_ref().map(|s| s.path.as_path()))
    }
}
pub struct Inventory {
    pub manager: &'static Manager,
    pub executable: Option<PathBuf>,
    pub remotes: Vec<Remote>,
    pub notices: Vec<String>,
    pub targets: Vec<Source>,
    pub files: Vec<Source>,
}

pub fn public_url(raw: &str) -> Result<Url> {
    let raw = raw.strip_prefix("sparse+").unwrap_or(raw);
    ensure!(
        !raw.chars().any(char::is_whitespace) && !raw.contains(['$', '{', '}', '\\']),
        "Enter a literal HTTP(S) endpoint"
    );
    let u = Url::parse(raw).map_err(|_| anyhow!("Enter a complete HTTP(S) URL"))?;
    ensure!(
        matches!(u.scheme(), "http" | "https") && u.host().is_some(),
        "An HTTP(S) endpoint is required"
    );
    ensure!(
        u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && !u.path().contains("/t/"),
        "Use a URL without embedded credentials, query or fragment"
    );
    Ok(u)
}

fn implicit(k: Kind) -> Option<(&'static str, &'static str)> {
    use Kind::*;
    match k {
        Cargo => Some(("crates.io", "sparse+https://index.crates.io/")),
        Pip | Uv | Poetry => Some(("PyPI", "https://pypi.org/simple/")),
        Twine => Some(("PyPI upload", "https://upload.pypi.org/legacy/")),
        Npm | Pnpm | Bun => Some(("npm registry", "https://registry.npmjs.org/")),
        Yarn => Some(("Yarn registry", "https://registry.yarnpkg.com/")),
        Docker => Some(("Docker Hub", "https://registry-1.docker.io/")),
        Gem => Some(("RubyGems.org", "https://rubygems.org/")),
        Composer => Some(("Packagist", "https://repo.packagist.org/")),
        Go => Some(("Go module proxy", "https://proxy.golang.org/")),
        Maven => Some(("Maven Central", "https://repo.maven.apache.org/maven2/")),
        _ => None,
    }
}

fn evidence(s: &Source) -> bool {
    s.path.is_file() && !matches!(s.format, Format::Pyproject | Format::Npm | Format::Go)
}

pub fn scan(c: &Context) -> Vec<Inventory> {
    let mut results = scan_files(c);
    if let Some(i) = results
        .iter_mut()
        .find(|i| i.manager.kind == Kind::Winget && i.executable.is_some())
    {
        match crate::windows_managers::winget_rows(c) {
            Ok(rows) => i.remotes = rows,
            Err(e) => i.notices.push(e.to_string()),
        }
    }
    results
}
pub fn scan_files(c: &Context) -> Vec<Inventory> {
    let mut inventories = Vec::new();
    for manager in MANAGERS {
        let files = sources::sources(c, manager.kind);
        let executable = manager.bins.iter().find_map(|b| c.program(b));
        let shared_npm = manager.kind == Kind::Npm
            && files
                .iter()
                .any(|s| s.format == Format::Npm && s.path.is_file());
        let mut remotes = Vec::new();
        let mut notices = Vec::new();
        for s in &files {
            if !s.path.is_file() {
                continue;
            }
            let result = read(&s.path).and_then(|data| {
                let Some(data) = data else {
                    return Ok(());
                };
                let rev = revision(&data);
                for mut entry in readers::parse(c, manager.kind, s, &data)? {
                    entry.editable &= s.editable() && !entry.protected;
                    remotes.push(Remote {
                        entry,
                        source: Some(s.clone()),
                        scope: s.scope,
                        rev,
                        toggle_target: None,
                        annotation: None,
                        explicit_search: None,
                    });
                }
                Ok(())
            });
            if let Err(err) = result {
                notices.push(format!("{} · {}", c.short(&s.path), err));
            }
        }
        if manager.kind == Kind::Nuget {
            if !files.iter().any(|s| s.scope == "User" && s.path.is_file()) {
                remotes.push(Remote {
                    entry: Entry::new("nuget.org", crate::nuget::DEFAULT_URL),
                    source: None,
                    scope: "Built-in",
                    rev: 0,
                    toggle_target: None,
                    annotation: None,
                    explicit_search: None,
                });
            }
            crate::nuget::layer(&files, &mut remotes);
            remotes.retain(|r| r.scope != "Built-in" || r.annotation.is_none());
        }
        let specific = remotes.iter().any(|r| {
            r.source
                .as_ref()
                .is_some_and(|s| matches!(s.format, Format::Pyproject | Format::Go))
        });
        if executable.is_none() && !files.iter().any(evidence) && !shared_npm && !specific {
            continue;
        }
        let mut add = |name: &str, url: &str, scope| {
            remotes.push(Remote {
                entry: Entry::new(name, url),
                source: None,
                scope,
                rev: 0,
                toggle_target: None,
                annotation: None,
                explicit_search: None,
            });
        };
        let envs: &[&str] = match manager.kind {
            Kind::Pip => &["PIP_INDEX_URL", "PIP_EXTRA_INDEX_URL"],
            Kind::Uv => &[
                "UV_DEFAULT_INDEX",
                "UV_INDEX",
                "UV_INDEX_URL",
                "UV_EXTRA_INDEX_URL",
            ],
            Kind::Npm | Kind::Pnpm | Kind::Bun => &["NPM_CONFIG_REGISTRY", "npm_config_registry"],
            Kind::Twine => &["TWINE_REPOSITORY_URL"],
            Kind::Go => &["GOPROXY"],
            Kind::Yarn => &["YARN_NPM_REGISTRY_SERVER"],
            _ => &[],
        };
        for key in envs {
            if let Some(val) = c.var(key) {
                for part in val
                    .split(|v: char| {
                        v.is_whitespace() || (manager.kind == Kind::Go && matches!(v, ',' | '|'))
                    })
                    .filter(|v| !v.is_empty())
                {
                    add(key, part, "Environment");
                }
            }
        }
        if manager.kind == Kind::Conan && !files.iter().any(|s| s.path.is_file()) {
            add("conancenter", "https://center2.conan.io", "Built-in");
        }
        if let Some((n, u)) = implicit(manager.kind) {
            add(n, u, "Built-in");
        }
        let targets = files
            .iter()
            .filter(|s| {
                s.editable()
                    && (s.format != Format::Maven || s.scope != "Project" || s.path.is_file())
                    && (s.path.is_file()
                        || s.scope == "User"
                        || s.path.parent() == Some(c.cwd.as_path()))
            })
            .cloned()
            .collect();
        inventories.push(Inventory {
            manager,
            executable,
            remotes,
            notices,
            targets,
            files,
        });
    }
    inventories
}
