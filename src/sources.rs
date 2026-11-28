use crate::catalog::{Context, Kind};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Cargo,
    Conan,
    Npm,
    Pip,
    Twine,
    Uv,
    Pyproject,
    Poetry,
    Yarn,
    YarnClassic,
    Pnpm,
    Bun,
    Docker,
    Mirrors,
    Nuget,
    Helm,
    Gem,
    Composer,
    Go,
    Maven,
    Gradle,
    Conda,
    AptList,
    Deb822,
    Dnf,
    Pacman,
    Brew,
    Flatpak,
    Chocolatey,
    Scoop,
    Vcpkg,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub format: Format,
    pub path: PathBuf,
    pub scope: &'static str,
}

impl Source {
    pub fn editable(&self) -> bool {
        (matches!(
            self.format,
            Format::Mirrors | Format::Chocolatey | Format::AptList | Format::Deb822 | Format::Dnf
        ) || !matches!(self.scope, "System" | "Environment"))
            && matches!(
                self.format,
                Format::AptList
                    | Format::Dnf
                    | Format::Maven
                    | Format::Deb822
                    | Format::Cargo
                    | Format::Conan
                    | Format::Npm
                    | Format::Pip
                    | Format::Twine
                    | Format::Uv
                    | Format::Pyproject
                    | Format::Poetry
                    | Format::Nuget
                    | Format::Mirrors
                    | Format::Bun
                    | Format::Yarn
                    | Format::Pnpm
                    | Format::Conda
                    | Format::Gem
                    | Format::Helm
                    | Format::Go
                    | Format::Chocolatey
                    | Format::Vcpkg
                    | Format::Composer
            )
    }
}

fn files(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|p| p.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(suffix))
        })
        .collect();
    found.sort();
    found
}

fn dirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|p| p.path())
        .filter(|p| p.is_dir())
        .collect()
}

// Keep origins separate. An entry in a parent config remains discoverable even when shadowed.
pub fn sources(c: &Context, kind: Kind) -> Vec<Source> {
    use Format as F;
    let h = &c.home;
    let x = &c.xdg;
    let p = &c.cwd;
    let e = &c.etc;
    let mut out = Vec::<Source>::new();
    let mut add = |format, path: PathBuf, scope| {
        if !out.iter().any(|s| s.path == path && s.format == format) {
            out.push(Source {
                format,
                path,
                scope,
            });
        }
    };
    match kind {
        Kind::Winget => {}
        Kind::Chocolatey => {
            if c.windows || c.var("ChocolateyInstall").is_some() {
                add(
                    F::Chocolatey,
                    c.path_var("ChocolateyInstall", e.join("chocolatey"))
                        .join("config/chocolatey.config"),
                    "System",
                );
            }
        }
        Kind::Scoop => {
            for d in dirs(&c.path_var("SCOOP", h.join("scoop")).join("buckets")) {
                add(F::Scoop, d.join(".git/config"), "User");
            }
        }
        Kind::Vcpkg => {
            let root = p
                .ancestors()
                .find(|d| {
                    d.join("vcpkg-configuration.json").exists() || d.join("vcpkg.json").exists()
                })
                .unwrap_or(p);
            let cfg = root.join("vcpkg-configuration.json");
            let manifest = root.join("vcpkg.json");
            if cfg.exists() || !manifest.exists() {
                add(F::Vcpkg, cfg, "Project");
            }
            if manifest.exists() {
                add(F::Vcpkg, manifest, "Project");
            }
        }
        Kind::Cargo => {
            let dir = c.path_var("CARGO_HOME", h.join(".cargo"));
            let choose = |d: &Path| {
                if d.join("config").is_file() {
                    d.join("config")
                } else {
                    d.join("config.toml")
                }
            };
            add(F::Cargo, choose(&dir), "User");
            for ancestor in p.ancestors() {
                let path = choose(&ancestor.join(".cargo"));
                if path.is_file() {
                    add(F::Cargo, path, "Project");
                }
            }
        }
        Kind::Conan => add(
            F::Conan,
            c.path_var("CONAN_HOME", h.join(".conan2"))
                .join("remotes.json"),
            "User",
        ),
        Kind::Pip => {
            if c.windows {
                add(F::Pip, x.join("pip/pip.ini"), "User");
                add(F::Pip, h.join("pip/pip.ini"), "User");
                add(F::Pip, e.join("pip/pip.ini"), "System");
            } else {
                add(F::Pip, x.join("pip/pip.conf"), "User");
                add(F::Pip, h.join(".pip/pip.conf"), "User");
                add(F::Pip, e.join("pip.conf"), "System");
                for path in std::env::split_paths(
                    &c.var("XDG_CONFIG_DIRS")
                        .unwrap_or_else(|| e.join("xdg").display().to_string()),
                ) {
                    add(F::Pip, path.join("pip/pip.conf"), "System");
                }
            }
            if let Some(v) = c.var("VIRTUAL_ENV") {
                add(
                    F::Pip,
                    Path::new(&v).join(if c.windows { "pip.ini" } else { "pip.conf" }),
                    "Environment",
                );
            }
            if let Some(v) = c.var("PIP_CONFIG_FILE") {
                add(F::Pip, PathBuf::from(v), "Environment");
            }
        }
        Kind::Twine => add(F::Twine, h.join(".pypirc"), "User"),
        Kind::Uv => {
            add(F::Uv, x.join("uv/uv.toml"), "User");
            add(F::Uv, e.join("uv/uv.toml"), "System");
            for a in p.ancestors() {
                for (f, n) in [(F::Uv, "uv.toml"), (F::Pyproject, "pyproject.toml")] {
                    if a.join(n).is_file() {
                        add(f, a.join(n), "Project");
                    }
                }
            }
            if let Some(v) = c.var("UV_CONFIG_FILE") {
                add(F::Uv, PathBuf::from(v), "Environment");
            }
        }
        Kind::Poetry => {
            add(
                F::Poetry,
                c.path_var("POETRY_CONFIG_DIR", x.join("pypoetry"))
                    .join("config.toml"),
                "User",
            );
            if let Some(a) = p.ancestors().find(|a| a.join("pyproject.toml").is_file()) {
                add(F::Pyproject, a.join("pyproject.toml"), "Project");
                add(F::Poetry, a.join("poetry.toml"), "Project");
            }
        }
        Kind::Npm | Kind::Pnpm | Kind::Bun | Kind::Yarn => {
            if kind == Kind::Bun {
                add(F::Bun, h.join(".bunfig.toml"), "User");
                add(F::Bun, x.join(".bunfig.toml"), "User");
                add(F::Bun, p.join("bunfig.toml"), "Project");
            }
            if kind == Kind::Pnpm {
                if let Some(a) = p
                    .ancestors()
                    .find(|a| a.join("pnpm-workspace.yaml").is_file())
                {
                    add(F::Pnpm, a.join("pnpm-workspace.yaml"), "Project");
                }
                add(F::Pnpm, x.join("pnpm/config.yaml"), "User");
            }
            if kind == Kind::Yarn {
                let mut berry = false;
                for a in p.ancestors().chain(std::iter::once(h.as_path())) {
                    let y = a.join(".yarnrc.yml");
                    if y.is_file() {
                        berry = true;
                        add(F::Yarn, y, if a == h { "User" } else { "Project" });
                    }
                    if a.join(".yarnrc").is_file() {
                        add(
                            F::YarnClassic,
                            a.join(".yarnrc"),
                            if a == h { "User" } else { "Project" },
                        );
                    }
                }
                if berry {
                    return out;
                }
            }
            add(
                F::Npm,
                c.path_var(
                    "NPM_CONFIG_USERCONFIG",
                    c.path_var("npm_config_userconfig", h.join(".npmrc")),
                ),
                "User",
            );
            let root = p
                .ancestors()
                .find(|d| d.join("package.json").is_file() || d.join("node_modules").is_dir())
                .unwrap_or(p);
            add(F::Npm, root.join(".npmrc"), "Project");
            add(
                F::Npm,
                c.path_var(
                    "NPM_CONFIG_GLOBALCONFIG",
                    c.path_var("npm_config_globalconfig", e.join("npmrc")),
                ),
                "System",
            );
            if c.windows {
                add(
                    F::Npm,
                    c.path_var("NPM_CONFIG_PREFIX", x.join("npm"))
                        .join("etc/npmrc"),
                    "System",
                );
            }
            if let Some(bin) = c.program("npm").and_then(|p| fs::canonicalize(p).ok())
                && let Some(prefix) = bin
                    .ancestors()
                    .find(|p| p.ends_with("lib/node_modules/npm"))
                    .and_then(|p| p.ancestors().nth(3))
            {
                add(F::Npm, prefix.join("etc/npmrc"), "System");
            }
        }
        Kind::Docker => {
            add(
                F::Docker,
                c.path_var("DOCKER_CONFIG", h.join(".docker"))
                    .join("config.json"),
                "User",
            );
            add(
                F::Mirrors,
                if c.windows {
                    h.join(".docker/daemon.json")
                } else {
                    x.join("docker/daemon.json")
                },
                "User",
            );
            add(
                F::Mirrors,
                e.join(if c.windows {
                    "docker/config/daemon.json"
                } else {
                    "docker/daemon.json"
                }),
                "System",
            );
        }
        Kind::Nuget => {
            if c.windows {
                add(F::Nuget, x.join("NuGet/NuGet.Config"), "User");
            } else {
                add(F::Nuget, h.join(".nuget/NuGet/NuGet.Config"), "User");
                add(F::Nuget, x.join("NuGet/NuGet.Config"), "Mono user");
            }
            for a in p.ancestors() {
                let mut found: Vec<_> = fs::read_dir(a)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|d| d.file_name().eq_ignore_ascii_case("nuget.config"))
                    .map(|d| d.path())
                    .collect();
                found.sort();
                for path in found {
                    add(F::Nuget, path, "Project");
                }
            }
            let extra = if c.windows {
                vec![
                    c.path_var(
                        "ProgramFiles(x86)",
                        PathBuf::from(r"C:\Program Files (x86)"),
                    )
                    .join("NuGet/Config"),
                    x.join("NuGet/config"),
                ]
            } else {
                vec![
                    e.join("opt/NuGet/Config"),
                    h.join(".nuget/NuGet/config"),
                    h.join(".nuget/config"),
                    x.join("NuGet/config"),
                ]
            };
            for dir in extra {
                for f in files(&dir, ".config") {
                    add(F::Nuget, f, "System");
                }
            }
        }
        Kind::Helm => add(
            F::Helm,
            c.path_var(
                "HELM_REPOSITORY_CONFIG",
                c.path_var("HELM_CONFIG_HOME", x.join("helm"))
                    .join("repositories.yaml"),
            ),
            "User",
        ),
        Kind::Gem => {
            add(F::Gem, c.path_var("GEMRC", h.join(".gemrc")), "User");
            add(F::Gem, e.join("gemrc"), "System");
        }
        Kind::Composer => {
            let home = c.path_var(
                "COMPOSER_HOME",
                if c.windows {
                    x.join("Composer")
                } else if h.join(".composer").is_dir() {
                    h.join(".composer")
                } else {
                    x.join("composer")
                },
            );
            add(F::Composer, home.join("config.json"), "User");
            add(
                F::Composer,
                c.path_var("COMPOSER", p.join("composer.json")),
                "Project",
            );
        }
        Kind::Go => add(F::Go, c.path_var("GOENV", x.join("go/env")), "User"),
        Kind::Maven => {
            add(F::Maven, h.join(".m2/settings.xml"), "User");
            add(F::Maven, e.join("maven/settings.xml"), "System");
            if let Some(dir) = c.var("MAVEN_HOME").or_else(|| c.var("M2_HOME")) {
                add(
                    F::Maven,
                    Path::new(&dir).join("conf/settings.xml"),
                    "System",
                );
            }
            add(F::Maven, p.join("pom.xml"), "Project");
        }
        Kind::Gradle => {
            let dir = c.path_var("GRADLE_USER_HOME", h.join(".gradle"));
            for n in ["init.gradle", "init.gradle.kts"] {
                add(F::Gradle, dir.join(n), "User");
            }
            for a in p.ancestors() {
                for n in [
                    "settings.gradle",
                    "settings.gradle.kts",
                    "build.gradle",
                    "build.gradle.kts",
                ] {
                    if a.join(n).is_file() {
                        add(F::Gradle, a.join(n), "Project");
                    }
                }
            }
            for f in files(&dir.join("init.d"), ".gradle")
                .into_iter()
                .chain(files(&dir.join("init.d"), ".gradle.kts"))
            {
                add(F::Gradle, f, "User");
            }
        }
        Kind::Conda => {
            if c.windows {
                add(F::Conda, e.join("conda/.condarc"), "System");
            }
            for f in [
                h.join(".condarc"),
                x.join("conda/condarc"),
                h.join(".conda/condarc"),
            ] {
                add(F::Conda, f, "User");
            }
            if let Some(f) = c.var("CONDARC") {
                add(F::Conda, f.into(), "Environment");
            }
            if let Some(f) = c.var("CONDA_PREFIX") {
                add(F::Conda, Path::new(&f).join(".condarc"), "Environment");
            }
        }
        Kind::Apt => {
            add(F::AptList, e.join("apt/sources.list"), "System");
            for f in files(&e.join("apt/sources.list.d"), ".list") {
                add(F::AptList, f, "System");
            }
            for f in files(&e.join("apt/sources.list.d"), ".sources") {
                add(F::Deb822, f, "System");
            }
        }
        Kind::Dnf => {
            for f in files(&e.join("yum.repos.d"), ".repo") {
                add(F::Dnf, f, "System");
            }
        }
        Kind::Pacman => add(F::Pacman, e.join("pacman.conf"), "System"),
        Kind::Brew => {
            let repo = c.path_var(
                "HOMEBREW_REPOSITORY",
                if Path::new("/opt/homebrew").exists() {
                    "/opt/homebrew".into()
                } else if Path::new("/home/linuxbrew/.linuxbrew").exists() {
                    "/home/linuxbrew/.linuxbrew/Homebrew".into()
                } else {
                    "/usr/local/Homebrew".into()
                },
            );
            for owner in dirs(&repo.join("Library/Taps")) {
                for tap in dirs(&owner) {
                    add(F::Brew, tap.join(".git/config"), "User");
                }
            }
        }
        Kind::Flatpak => {
            add(
                F::Flatpak,
                c.path_var("XDG_DATA_HOME", h.join(".local/share"))
                    .join("flatpak/repo/config"),
                "User",
            );
            let system = if c.demo {
                e.join("flatpak/repo/config")
            } else {
                "/var/lib/flatpak/repo/config".into()
            };
            add(F::Flatpak, system, "System");
        }
    }
    out
}
