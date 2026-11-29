use crate::{
    catalog::{Context, Kind},
    inventory::{Inventory, Remote},
    sources::Format,
};

pub struct Reference {
    pub add: &'static str,
    pub remove: &'static str,
    pub config: String,
    pub note: &'static str,
}
impl Reference {
    pub fn text(&self) -> String {
        format!(
            "Add repository\n{}\n\nRemove repository\n{}\n\nConfiguration\n{}\n\n{}",
            self.add, self.remove, self.config, self.note
        )
    }
}

pub fn reference(c: &Context, i: &Inventory, r: Option<&Remote>) -> Reference {
    use Kind::*;
    let src = r.and_then(|r| r.source.as_ref());
    let f = src.map(|s| s.format);
    let (add, remove, note) = match i.manager.kind {
        Winget => (
            "winget source add --name NAME --arg URL",
            "winget source remove --name NAME",
            "e changes search mode. winget source edit NAME --explicit true excludes a source from untargeted searches. Use false to include it again. Source changes may require an administrator terminal.",
        ),
        Chocolatey => (
            "choco source add --name NAME --source URL",
            "choco source remove --name NAME",
            "choco source disable --name NAME and choco source enable --name NAME change availability.",
        ),
        Scoop => (
            "scoop bucket add NAME GIT_URL",
            "scoop bucket rm NAME",
            "Each bucket has a Git checkout. Its origin is recorded in .git/config.",
        ),
        Vcpkg => (
            "Add a Git entry to the registries array",
            "Remove that registries array entry",
            "Include kind, repository, baseline and packages. Use a full Git commit as the baseline. Repositor can edit standalone configuration or an embedded vcpkg-configuration object.",
        ),
        Cargo => (
            "Set [registries.NAME] index = \"URL\"",
            "Remove the [registries.NAME] table",
            "Edit .cargo/config.toml for alternate registries. For a sparse index, start the URL with sparse+https:// and end it with /. cargo login --registry NAME updates its credential provider.",
        ),
        Conan => (
            "conan remote add NAME URL",
            "conan remote remove NAME",
            "conan remote update NAME --url URL changes an endpoint. conan remote disable NAME and conan remote enable NAME preserve the definition. conan remote login NAME USER authenticates again.",
        ),
        Pip => (
            "pip config --user set global.index-url URL",
            "pip config --user unset global.index-url",
            "These commands set or remove the primary index override. Extra indexes share the extra-index-url option. Repositor changes one URL at a time. pip config debug lists the configuration layers.",
        ),
        Twine => (
            "Add NAME to index-servers and add [NAME] repository = URL",
            "Remove NAME from index-servers and its section",
            "The .pypirc file defines publishing destinations. twine upload --repository NAME selects one at upload time.",
        ),
        Uv => (
            "Add [[index]] with name and url",
            "Remove that [[index]] entry",
            "In pyproject.toml use [[tool.uv.index]]. uv auth login URL --username USER updates the login for a service.",
        ),
        Poetry if f == Some(Format::Poetry) => (
            "poetry config repositories.NAME URL",
            "poetry config --unset repositories.NAME",
            "These entries are publishing repositories. Project dependency sources are configured separately with poetry source add and poetry source remove.",
        ),
        Poetry => (
            "poetry source add NAME URL",
            "poetry source remove NAME",
            "These commands change project package sources in pyproject.toml. Use poetry config repositories.NAME URL for a publishing repository.",
        ),
        Npm => (
            "npm config set @SCOPE:registry URL --location=user",
            "npm config delete @SCOPE:registry --location=user",
            "Use registry for the unscoped default. Registry credentials in .npmrc are scoped to a host and, optionally, a path.",
        ),
        Pnpm => (
            "pnpm config set @SCOPE:registry URL --global",
            "pnpm config delete @SCOPE:registry --global",
            "pnpm supports user registry settings and workspace-specific declarations. Choose the intended configuration layer when editing.",
        ),
        Yarn if f == Some(Format::Npm) || f == Some(Format::YarnClassic) => (
            "yarn config set registry URL",
            "yarn config delete registry",
            "Classic Yarn also reads npm-compatible registry configuration.",
        ),
        Yarn => (
            "yarn config set npmRegistryServer URL",
            "yarn config unset npmRegistryServer",
            "Modern Yarn stores scope-specific endpoints under npmScopes. Use --home for the user configuration.",
        ),
        Bun => (
            "Set install.registry = \"URL\" in bunfig.toml",
            "Remove install.registry from bunfig.toml",
            "Scope-specific registries belong under install.scopes. Bun can also read .npmrc.",
        ),
        Docker if f == Some(Format::Mirrors) => (
            "Append URL to registry-mirrors in daemon.json",
            "Remove URL from registry-mirrors",
            "For the running daemon to use a changed mirror list, apply the engine configuration through Docker Desktop or restart the relevant daemon.",
        ),
        Docker => (
            "docker login HOST --username USER",
            "docker logout HOST",
            "Enter a token at Docker's password prompt. Login entries and per-host helper bindings live in client config.json. Docker Hub pull mirrors live in the daemon configuration.",
        ),
        Nuget => (
            "dotnet nuget add source URL --name NAME",
            "dotnet nuget remove source NAME",
            "Use --configfile PATH to target one file. dotnet nuget disable source NAME and dotnet nuget enable source NAME keep the URL. dotnet nuget list source shows the native view.",
        ),
        Helm => (
            "helm repo add NAME URL",
            "helm repo remove NAME",
            "helm repo update NAME refreshes cached chart metadata after a configuration change.",
        ),
        Gem => (
            "gem sources --add URL",
            "gem sources --remove URL",
            "gem sources --list shows the active source list.",
        ),
        Composer => (
            "composer config repositories.NAME composer URL",
            "composer config --unset repositories.NAME",
            "Add --global for the user configuration. Composer also supports VCS and local path repositories.",
        ),
        Go => (
            "go env -w GOPROXY=URL,direct",
            "go env -u GOPROXY",
            "These commands replace or clear the entire persistent override. Repositor edits one proxy at a time and retains fallback order. go env GOENV prints the path.",
        ),
        Maven => (
            "Add a repository in the POM or a mirror in settings.xml",
            "Remove the matching repository or mirror element",
            "A mirror uses id, mirrorOf and url. Profile activation determines which definitions Maven uses. E opens the source file.",
        ),
        Gradle => (
            "Add maven { url = uri(\"URL\") } inside repositories",
            "Remove that repository declaration",
            "Check dependencyResolutionManagement in settings.gradle(.kts) and repositories blocks in build scripts. Repositor reads literal declarations without running the build.",
        ),
        Conda => (
            "conda config --add channels URL",
            "conda config --remove channels URL",
            "Channel order affects resolution. conda config --show-sources shows configuration files.",
        ),
        Apt => (
            "Add a .sources stanza with Types, URIs, Suites and Components",
            "Remove the stanza from the .sources file",
            "Set Enabled: no to disable a Deb822 stanza. One-line .list files use deb entries. Updating a system source normally requires administrator permissions.",
        ),
        Dnf => (
            "Add [ID] with name and baseurl in a .repo file",
            "Remove the [ID] section",
            "Use enabled=0 or enabled=1 in the repository section. Keep signing and certificate settings with their repository.",
        ),
        Pacman => (
            "Add [NAME] and Server = URL in pacman.conf",
            "Remove the repository section",
            "Shared mirrors may come from an Include file. $repo and $arch are expanded by pacman.",
        ),
        Brew => (
            "brew tap OWNER/REPO GIT_URL",
            "brew untap OWNER/REPO",
            "Tap checkouts live under Library/Taps in the Homebrew repository. brew tap-info OWNER/REPO shows tap details.",
        ),
        Flatpak => (
            "flatpak remote-add --user NAME URL",
            "flatpak remote-delete --user NAME",
            "Use flatpak remote-modify --user --disable NAME or --enable NAME. Use --system for the system installation.",
        ),
    };
    let config = if let Some(path) = r.and_then(Remote::source_path) {
        c.short(path)
    } else if i.manager.kind == Winget {
        "WinGet source database · winget source export".into()
    } else if i.manager.kind == Docker {
        c.short(
            &c.path_var("DOCKER_CONFIG", c.home.join(".docker"))
                .join("config.json"),
        )
    } else if let Some(s) = i.targets.first() {
        c.short(&s.path)
    } else {
        let files = &i.files;
        files
            .iter()
            .find(|s| s.path.is_file())
            .or_else(|| files.first())
            .map(|s| c.short(&s.path))
            .unwrap_or_else(|| match i.manager.kind {
                Brew => "$(brew --repository)/Library/Taps/OWNER/homebrew-REPO/.git/config".into(),
                Scoop => c.short(
                    &c.path_var("SCOOP", c.home.join("scoop"))
                        .join("buckets/NAME/.git/config"),
                ),
                Dnf => c.short(&c.etc.join("yum.repos.d/NAME.repo")),
                Gradle => c.short(&c.cwd.join("settings.gradle.kts")),
                _ => "Native client configuration".into(),
            })
    };
    Reference {
        add,
        remove,
        config,
        note,
    }
}
