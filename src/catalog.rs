use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cargo,
    Conan,
    Pip,
    Uv,
    Poetry,
    Twine,
    Npm,
    Pnpm,
    Yarn,
    Bun,
    Docker,
    Nuget,
    Helm,
    Gem,
    Composer,
    Go,
    Maven,
    Gradle,
    Conda,
    Apt,
    Dnf,
    Pacman,
    Brew,
    Flatpak,
    Winget,
    Chocolatey,
    Scoop,
    Vcpkg,
}

pub struct Manager {
    pub kind: Kind,
    pub name: &'static str,
    pub ecosystem: &'static str,
    pub bins: &'static [&'static str],
    pub glyph: char,
    pub mark: &'static str,
}

macro_rules! catalog {
    ($(($id:ident, $name:literal, $family:literal, [$($bin:literal),+], $glyph:literal, $mark:literal)),+ $(,)?) => {
        pub const MANAGERS: &[Manager] = &[$(Manager {
            kind: Kind::$id, name: $name, ecosystem: $family, bins: &[$($bin),+],
            glyph: $glyph, mark: $mark,
        }),+];
    };
}

catalog![
    (
        Winget,
        "WinGet",
        "Windows packages",
        ["winget"],
        '\u{e70f}',
        "Wg"
    ),
    (
        Chocolatey,
        "Chocolatey",
        "Windows packages",
        ["choco"],
        '\u{f487}',
        "Ch"
    ),
    (
        Scoop,
        "Scoop",
        "Windows buckets",
        ["scoop"],
        '\u{f487}',
        "Sc"
    ),
    (Vcpkg, "vcpkg", "C and C++", ["vcpkg"], '\u{e7a3}', "Vc"),
    (Cargo, "Cargo", "Rust", ["cargo"], '\u{e7a8}', "Rs"),
    (Conan, "Conan", "C and C++", ["conan"], '\u{e7a3}', "C+"),
    (
        Pip,
        "pip",
        "Python · install",
        ["pip", "pip3"],
        '\u{e878}',
        "Py"
    ),
    (Uv, "uv", "Python · projects", ["uv"], '\u{e73c}', "uv"),
    (
        Poetry,
        "Poetry",
        "Python · projects",
        ["poetry"],
        '\u{e867}',
        "Po"
    ),
    (
        Twine,
        "Twine",
        "Python · publishing",
        ["twine"],
        '\u{e878}',
        "Tw"
    ),
    (Npm, "npm", "JavaScript", ["npm"], '\u{e71e}', "nm"),
    (Pnpm, "pnpm", "JavaScript", ["pnpm"], '\u{e865}', "pn"),
    (
        Yarn,
        "Yarn",
        "JavaScript",
        ["yarn", "yarnpkg"],
        '\u{e8ec}',
        "Yn"
    ),
    (Bun, "Bun", "JavaScript", ["bun"], '\u{e76f}', "Bn"),
    (
        Docker,
        "Docker",
        "Container images",
        ["docker"],
        '\u{e7b0}',
        "Dk"
    ),
    (
        Nuget,
        "NuGet",
        ".NET",
        ["dotnet", "nuget"],
        '\u{e849}',
        "Nu"
    ),
    (
        Helm,
        "Helm",
        "Kubernetes charts",
        ["helm"],
        '\u{e7fb}',
        "Hm"
    ),
    (Gem, "RubyGems", "Ruby", ["gem"], '\u{e739}', "Rb"),
    (Composer, "Composer", "PHP", ["composer"], '\u{e783}', "Ph"),
    (Go, "Go modules", "Go", ["go"], '\u{e724}', "Go"),
    (Maven, "Maven", "JVM", ["mvn"], '\u{e82c}', "Mv"),
    (Gradle, "Gradle", "JVM", ["gradle"], '\u{e7f2}', "Gr"),
    (
        Conda,
        "Conda",
        "Conda channels",
        ["conda", "mamba", "micromamba"],
        '\u{e715}',
        "Co"
    ),
    (
        Apt,
        "APT",
        "Debian packages",
        ["apt", "apt-get"],
        '\u{e77d}',
        "Ap"
    ),
    (
        Dnf,
        "DNF",
        "RPM packages",
        ["dnf", "dnf5", "yum"],
        '\u{e7d9}',
        "Dn"
    ),
    (
        Pacman,
        "pacman",
        "Arch packages",
        ["pacman"],
        '\u{e732}',
        "Pc"
    ),
    (
        Brew,
        "Homebrew",
        "Formulae and casks",
        ["brew"],
        '\u{e7fd}',
        "Br"
    ),
    (
        Flatpak,
        "Flatpak",
        "Desktop applications",
        ["flatpak"],
        '\u{f487}',
        "Fp"
    ),
];

#[derive(Clone)]
pub struct Context {
    pub home: PathBuf,
    pub cwd: PathBuf,
    pub xdg: PathBuf,
    pub etc: PathBuf,
    pub demo: bool,
    pub windows: bool,
}

impl Context {
    pub fn system() -> anyhow::Result<Self> {
        let windows = cfg!(windows);
        let home = env::var_os(if windows { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("User home directory is unavailable"))?;
        let xdg = env::var_os(if windows {
            "APPDATA"
        } else {
            "XDG_CONFIG_HOME"
        })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            home.join(if windows {
                "AppData/Roaming"
            } else {
                ".config"
            })
        });
        let etc = if windows {
            env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        } else {
            PathBuf::from("/etc")
        };
        Ok(Self {
            home,
            cwd: env::current_dir()?,
            xdg,
            etc,
            demo: false,
            windows,
        })
    }

    pub fn var(&self, key: &str) -> Option<String> {
        if self.demo {
            None
        } else {
            env::var(key).ok().filter(|s| !s.is_empty())
        }
    }

    pub fn path_var(&self, key: &str, fallback: PathBuf) -> PathBuf {
        self.var(key)
            .map(|value| self.cwd.join(value))
            .unwrap_or(fallback)
    }

    pub fn program(&self, name: &str) -> Option<PathBuf> {
        if self.demo {
            return None;
        }
        let extensions = if self.windows {
            vec![".exe", ".com", ".cmd", ".bat", ".ps1"]
        } else {
            vec![""]
        };
        for dir in env::split_paths(&env::var_os("PATH")?).filter(|p| p.is_absolute()) {
            for extension in &extensions {
                let path = dir.join(format!("{name}{extension}"));
                if let Ok(meta) = fs::metadata(&path)
                    && meta.is_file()
                {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if meta.permissions().mode() & 0o111 == 0 {
                            continue;
                        }
                    }
                    return Some(path);
                }
            }
        }
        None
    }
    pub fn native(&self, name: &str) -> anyhow::Result<std::process::Command> {
        let bin = self
            .program(name)
            .ok_or_else(|| anyhow::anyhow!("The {name} client is required"))?;
        if self.windows
            && !bin
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com"))
        {
            if name == "npm"
                && let Some(node) = self.program("node")
                && node
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                for dir in [bin.parent(), node.parent()].into_iter().flatten() {
                    let cli = dir.join("node_modules/npm/bin/npm-cli.js");
                    if cli.is_file() {
                        let mut cmd = std::process::Command::new(&node);
                        cmd.arg(cli);
                        return Ok(cmd);
                    }
                }
            }
            anyhow::bail!("A native executable for {name} is required");
        }
        Ok(std::process::Command::new(bin))
    }
    pub fn short(&self, path: &Path) -> String {
        if self.windows {
            for (root, key) in [
                (&self.xdg, "%APPDATA%"),
                (&self.etc, "%ProgramData%"),
                (&self.home, "%USERPROFILE%"),
            ] {
                if let Ok(rest) = path.strip_prefix(root) {
                    return format!(r"{key}\{}", rest.display());
                }
            }
        }
        path.strip_prefix(&self.home)
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| path.display().to_string())
    }
}
