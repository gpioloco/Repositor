# Package manager reference

Repositor inventories repository definitions for the current user, working directory and supported system locations on Windows and Linux. It shows where each definition came from. Two entries with the same name can legitimately belong to different files. A built-in row is a reference endpoint. Overrides, profile activation, priority, replacement, allowlists and client-specific merge rules determine what an actual install uses.

| Client | Repository model and implementation reference |
|---|---|
| WinGet | The native source export contains one JSON object per source, including its name, argument, type and explicit-search flag. Repositor uses the native client for add and remove. Changing a source address requires adding a replacement. [WinGet sources](https://learn.microsoft.com/en-us/windows/package-manager/winget/source) |
| Chocolatey | Named XML sources in ChocolateyInstall/config/chocolatey.config store the endpoint, disabled flag, priority and optional credentials. Repositor preserves other settings. [Chocolatey sources](https://docs.chocolatey.org/en-us/choco/commands/source/) |
| Scoop | Buckets have Git origins under the Scoop installation. Native bucket commands add and remove checkouts. Updating the origin changes a selected bucket's remote URL. [Scoop buckets](https://github.com/ScoopInstaller/Scoop/wiki/Buckets) |
| vcpkg | Git registries have a repository, a baseline commit and package patterns. Repositor reads standalone and embedded configuration, plus filesystem and artifact locations. [vcpkg configuration](https://learn.microsoft.com/en-us/vcpkg/reference/vcpkg-configuration-json) |
| Cargo | Read named registry indexes and source replacements from Cargo home and ancestor configurations. Sparse indexes have a distinct URL scheme. Credential providers are separate. [Cargo configuration](https://doc.rust-lang.org/cargo/reference/config.html) · [Registry authentication](https://doc.rust-lang.org/cargo/reference/registry-authentication.html) |
| Conan 2 | Ordered, named remotes have URL, TLS policy, enabled state and potentially package filters. The CLI has native add, update, remove, enable, disable and noninteractive authentication operations. [Conan remote](https://docs.conan.io/2/reference/commands/remote.html) |
| pip | Read install indexes and find-links across global, user and environment files. A single extra-index-url option can contain several URLs on continuation lines. Environment variables can override file settings. [Configuration](https://pip.pypa.io/en/stable/topics/configuration/) |
| uv | Named indexes live in uv.toml or the tool.uv section of pyproject.toml. The order and explicit/default properties affect resolution. [Indexes](https://docs.astral.sh/uv/concepts/indexes/) · [Configuration files](https://docs.astral.sh/uv/configuration/files/) |
| Poetry | Project package sources and named publishing repositories serve different purposes. An implicit PyPI source depends on the project's source priorities. [Repositories](https://python-poetry.org/docs/repositories/) |
| Twine | Publishing repository names appear in the distutils index-servers list. Each named section can have a repository endpoint and credentials. [PyPA .pypirc specification](https://packaging.python.org/en/latest/specifications/pypirc/) |
| npm | The registry key controls the default, and scope-specific keys can override it. Credential keys are scoped by registry host and optionally path. [npmrc](https://docs.npmjs.com/cli/v11/configuring-npm/npmrc/) · [whoami](https://docs.npmjs.com/cli/v11/commands/npm-whoami/) |
| pnpm | npm-compatible registry settings coexist with pnpm workspace settings. Repositor inspects npmrc and registry mappings in pnpm YAML files. [pnpm settings](https://pnpm.io/settings) |
| Yarn | Modern Yarn uses yarnrc.yml and can set install, publish and scope registries. Classic Yarn can use yarnrc and npmrc. [Modern configuration](https://yarnpkg.com/configuration/yarnrc) · [Classic configuration](https://classic.yarnpkg.com/lang/en/docs/yarnrc/) |
| Bun | bunfig.toml supports a string endpoint or a table with credentials, plus per-scope overrides. Bun also reads npmrc. [Scopes and registries](https://bun.com/docs/pm/scopes-registries) |
| Docker | Client auths and credHelpers keys identify known registry hosts. A default credential store may know other hosts. Daemon registry-mirrors are a different feature for Docker Hub pulls. [Login and credential stores](https://docs.docker.com/reference/cli/docker/login/) · [Registry mirrors](https://docs.docker.com/docker-hub/image-library/mirror/) |
| NuGet | XML separates packageSources, disabledPackageSources, credentials and package source mappings. Multiple configuration layers may contain clear elements. [NuGet configuration](https://learn.microsoft.com/en-us/nuget/reference/nuget-config-file) |
| Helm | Named chart repositories live in repositories.yaml. The repository index is index.yaml. OCI refs used on a command line need not appear in this file. [Helm repo](https://helm.sh/docs/helm/helm_repo/) |
| RubyGems | A gemrc sources list determines where gems are fetched. Credentialed API operations can have separate key scopes. [Command reference](https://guides.rubygems.org/command-reference/) |
| Composer | Global and project repositories can be named objects or ordered arrays. Composer indexes, VCS and local path repositories are different types. [Repositories](https://getcomposer.org/doc/05-repositories.md) |
| Go modules | GOPROXY is an ordered list. Commas and pipes control fallback differently. Direct and off are meaningful non-URL values. [Go module reference](https://go.dev/ref/mod#environment-variables) |
| Maven | settings.xml profiles and mirrors, and repository declarations in the project's POM, may each contribute an endpoint. [Settings](https://maven.apache.org/settings.html) · [POM reference](https://maven.apache.org/pom.html) |
| Gradle | Repository declarations are executable build logic. Static discovery recognizes literal URLs and common repository helpers in Groovy and Kotlin scripts. [Declaring repositories](https://docs.gradle.org/current/userguide/declaring_repositories_basics.html) |
| Conda | condarc channels may be names, URLs or special entries. Named channels use a channel alias, and custom channels can provide their own base. [condarc](https://docs.conda.io/projects/conda/en/latest/user-guide/configuration/use-condarc.html) |
| APT | One-line .list entries and Deb822 .sources stanzas both define sources. A Deb822 stanza can carry multiple URIs and an Enabled field. [sources.list](https://manpages.debian.org/stable/apt/sources.list.5.en.html) |
| DNF/YUM | Repo sections can specify direct base URLs, metalinks or mirror lists and an enabled field. Release and architecture variables are resolved by the package manager. [DNF configuration](https://dnf.readthedocs.io/en/latest/conf_ref.html) |
| pacman | Each repository section can have servers or Include directives referring to mirror lists. Server addresses may use repo and architecture variables. [pacman.conf](https://man.archlinux.org/man/pacman.conf.5.en) |
| Homebrew | Taps are Git repositories. Locally available tap origins identify custom endpoints. Some official repositories are accessed through the API without a local checkout. [Taps](https://docs.brew.sh/Taps) |
| Flatpak | User and system installations have separate OSTree repositories and remote definitions. A remote can be disabled. [Flatpak reference](https://docs.flatpak.org/en/latest/flatpak-command-reference.html) |

The optional brand glyphs come from the Nerd Fonts glyph map. Ecosystem glyphs stand in for clients without a dedicated brand mark. Plain two-character marks work with standard monospace fonts. [Nerd Fonts glyph map](https://github.com/ryanoasis/nerd-fonts/blob/master/glyphnames.json)

NuGet associates credentials and package mappings with a feed name. Editing a feed URL keeps those associations. Removing a feed also removes its local credential and disabled flag. Mappings and credentials in other configuration files can still refer to that name. Repositor shows the first-run nuget.org default only when applicable.

NuGet also accepts local folders, relative paths and Windows network shares. For example, add a feed named **Offline** with the path `C:\Build Cache\NuGet` or `\\fileserver\packages`. **c** checks directory access with the current OS account. Relative paths resolve from the configuration file that defines the feed.

Re-login updates the closest project configuration that defines the named credential or clears inherited credentials. Otherwise it writes to the user file. A source opened through the alternate Mono config uses that file. The re-login form calls out a matching NuGet environment credential when present.

## Operations by source type

| Client or source type | Add, edit, remove in Repositor | Temporary disable | Same-URL re-login |
|---|---|---|---|
| Conan 2 | Named JSON remotes, retaining order and filters | Yes | Native Conan login |
| NuGet | XML sources, including project and user configs | Yes, including higher-priority flags | Named source credential, DPAPI on Windows |
| Docker | Login hosts via the CLI, user or configured system daemon mirrors via JSON | No native per-login switch | Native Docker credential store |
| Cargo | Named registries | No | Native Cargo credential provider |
| npm, pnpm, Bun | npmrc registries, pnpm YAML, string-valued Bun registries | No | Registry-scoped npmrc token or Basic credential |
| Yarn | Modern YAML registry settings, classic npmrc | No | Registry-scoped Yarn or npmrc credential |
| pip | Primary and extra indexes, including individual URLs in multiline options | No | Host-scoped netrc or an existing inline user-file login |
| uv, Poetry, Twine | Named indexes, Poetry project/publish repositories, Twine sections | No | uv auth login, Poetry auth.toml, Twine .pypirc |
| Helm | Named chart repositories | No | Username and token in the selected chart repository's native YAML entry |
| Conda, RubyGems, Go | Conda channels, gem sources and GOPROXY entries | No | Use the client-specific credential provider |
| Composer | Named Composer-type entries in repository objects. Use the native editor for arrays and VCS/path types | No | Host-scoped Basic or Bearer in auth.json |
| WinGet | Native add/remove and explicit-search mode. Use a replacement source for a new address | **e** lets you exclude a source from untargeted searches and include it again | Source/provider specific |
| Chocolatey | Named XML sources without bound credentials | Yes | Use Chocolatey for credential-bound sources |
| Scoop, vcpkg | Scoop buckets and Git origins, vcpkg Git registry definitions and editable artifact URLs | No | Git credential provider |
| APT | One-line sources and individual URIs in Deb822 stanzas. Enter a suite and components when adding a source | Yes, one line or an entire Deb822 stanza | APT authentication configuration |
| DNF/YUM | Create repo sections and edit or remove individual base URLs, metalinks and mirrorlists, including URLs in multi-value lists | Yes, whole repo section | Native credential or TLS configuration |
| Flatpak | Native remote-add, remote-modify and remote-delete for user and system installations | Yes | Source/provider specific |
| Maven | Add a POM repository or a user settings mirror with its mirrorOf pattern. Edit and remove declared repositories, including profile and plugin endpoints | Profile and policy specific | Maven server credentials |
| Homebrew | Add and remove taps with brew, or edit the selected Git origin | No | Git credential provider |
| Gradle, pacman | **a**, **e** and **d** open the native source editor. For pacman, the selected server opens its defining mirror list, while **a** opens pacman.conf | Source/provider specific | Native credentials |

**E** opens the actual file when a definition needs signing keys, package mappings, executable build logic or another feature outside the built-in forms. **w** shows commands and configuration locations from inside the application. Platform file permissions apply to each operation.

## Authentication details

- **Helm and Composer** can rotate a username and token in place. Helm retains the repository's TLS and pass-credentials settings. Composer uses an existing project auth.json for a project source, otherwise its user auth.json. The form displays the exact destination. Environment variables, inline configuration and provider-specific OAuth can affect which credential the client uses. [Helm repo add](https://helm.sh/docs/helm/helm_repo_add/) · [Composer authentication](https://getcomposer.org/doc/articles/authentication-for-private-packages.md)

- **Conan** uses an exact remote name, noninteractive mode, forced identity and strict failure handling for the native check. Conan may refresh its session. Re-login supplies the operator's replacement through the child environment. An authentication plugin or credentials.json can take precedence. [Conan remote auth](https://docs.conan.io/2/reference/commands/remote.html)
- **NuGet** first checks whether the feed endpoint challenges anonymous reads. The .NET 8.0.2xx SDK or newer can search the protected feed with its configured credentials and providers. Public search and package publishing may have different permissions. A valid read cannot prove that a push API key will work. [Authenticated feeds](https://learn.microsoft.com/en-us/nuget/consume-packages/consuming-packages-authenticated-feeds) · [Package search](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-package-search)
- **Docker** probes the Registry V2 endpoint. The native login check invokes Docker with closed input and can refresh its stored session. For Docker Hub, an explicitly chosen username and personal access token can also be checked via its access-token API. The form shows the Hub API destination. [Registry API](https://docs.docker.com/reference/api/registry/latest/) · [Docker Hub access tokens](https://docs.docker.com/reference/api/hub/latest/operations/AuthCreateAccessToken/)
- **npm-compatible clients** can use npm profile for a native authenticated read, or the registry's whoami endpoint with an explicitly supplied credential. Basic auth output from the npm whoami CLI can come from local configuration. Some private registries implement only a subset of the npm APIs. [npm profile](https://docs.npmjs.com/cli/v11/commands/npm-profile/) · [npm whoami](https://docs.npmjs.com/cli/v11/commands/npm-whoami/)
- **Python** install indexes, publishing targets and credential stores are distinct. A public PyPI simple index cannot validate an upload token. For pip, a netrc entry applies to the same hostname across paths and ports. [pip authentication](https://pip.pypa.io/en/stable/topics/authentication/) · [uv auth CLI](https://docs.astral.sh/uv/concepts/authentication/cli/)
- **Cargo** uses the selected registry's configured credential provider for login. On registries requiring authenticated sparse-index reads, Cargo uses the raw token as its Authorization header. The public crates.io index accepts anonymous reads. [Cargo login](https://doc.rust-lang.org/cargo/commands/cargo-login.html) · [Cargo registry index](https://doc.rust-lang.org/cargo/reference/registry-index.html)

## Discovery boundaries

The scan inspects executable search paths, native configuration locations, the current project and relevant ancestor directories. It shows definitions from different layers, including built-in references that can be superseded. It does not search every checkout on a drive. Dynamic Gradle code, Maven parent POMs, remote settings and client-specific policy can add effective repositories at runtime.

Docker inventory includes registry hosts named by auths and per-host helper bindings. A default external credential helper can contain additional hosts that are absent from config.json. The Docker CLI's saved-login check uses the current Docker Engine. If the engine is offline, choose Basic to test an explicitly supplied credential. WinGet enumeration uses the installed client. Files with missing permissions or invalid syntax appear in scan notes under **!**. Unrelated package-manager output and credential values are excluded from errors.
