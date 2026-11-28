use crate::{
    catalog::{Context, Kind},
    edit::{self, simple_name},
    ini,
    inventory::{Remote, public_url, read, revision},
    sources::{self, Format},
    storage,
};
use anyhow::{Result, anyhow, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{io::Write, path::PathBuf, process::Stdio, time::Duration};
use wait_timeout::ChildExt;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Docker,
    Conan,
    Cargo,
    Uv,
    Npm,
    Yarn,
    Nuget,
    Netrc,
    InlinePip,
    Twine,
    Poetry,
    Helm,
    Composer,
}
#[derive(Clone)]
pub struct Login {
    backend: Backend,
    remote: Remote,
    name: String,
    file: Option<PathBuf>,
    rev: Option<u64>,
    pub note: String,
}
pub fn supported(k: Kind) -> bool {
    matches!(
        k,
        Kind::Docker
            | Kind::Nuget
            | Kind::Conan
            | Kind::Npm
            | Kind::Pnpm
            | Kind::Yarn
            | Kind::Bun
            | Kind::Cargo
            | Kind::Pip
            | Kind::Uv
            | Kind::Poetry
            | Kind::Twine
            | Kind::Helm
            | Kind::Composer
    )
}
impl Login {
    pub fn plan(c: &Context, k: Kind, r: &Remote) -> Result<Self> {
        ensure!(
            r.entry.enabled,
            "Enable the repository before updating its login"
        );
        let u = public_url(&r.entry.url)?;
        ensure!(
            u.scheme() == "https",
            "Registry login requires an HTTPS endpoint"
        );
        let inline = k == Kind::Pip
            && r.entry.embedded
            && r.source
                .as_ref()
                .is_some_and(|s| s.format == Format::Pip && s.scope != "Environment");
        ensure!(
            !r.entry.protected || inline,
            "This URL has hidden fields. Update its native credential source"
        );
        let files = sources::sources(c, k);
        let user = |format| {
            files
                .iter()
                .find(|s| s.scope == "User" && s.format == format)
                .map(|s| s.path.clone())
        };
        let mut name = r.entry.name.clone();
        let (backend, file, scope) = match k {
            Kind::Helm => {
                let s = r
                    .source
                    .as_ref()
                    .filter(|s| s.format == Format::Helm)
                    .ok_or_else(|| anyhow!("Select a configured Helm chart repository"))?;
                (
                    Backend::Helm,
                    Some(s.path.clone()),
                    "Helm chart repository · private plaintext file",
                )
            }
            Kind::Composer => {
                let global = user(Format::Composer)
                    .ok_or_else(|| anyhow!("Missing Composer home"))?
                    .with_file_name("auth.json");
                let local = r
                    .source
                    .as_ref()
                    .filter(|s| s.scope == "Project")
                    .map(|s| s.path.with_file_name("auth.json"))
                    .filter(|p| p.is_file());
                (
                    Backend::Composer,
                    Some(local.unwrap_or(global)),
                    "Composer auth.json · applies to this registry host",
                )
            }
            Kind::Docker => (Backend::Docker, None, "Docker credential store"),
            Kind::Conan => {
                ensure!(simple_name(&name), "Select a named Conan remote");
                (Backend::Conan, None, "Conan remote login")
            }
            Kind::Cargo => {
                if r.scope == "Built-in" {
                    name = "crates-io".into();
                }
                ensure!(
                    simple_name(&name) && !name.contains([':', '@']),
                    "Select a named Cargo registry"
                );
                (Backend::Cargo, None, "Cargo credential provider")
            }
            Kind::Uv => (Backend::Uv, None, "uv credential store"),
            Kind::Npm | Kind::Pnpm | Kind::Bun | Kind::Yarn => {
                if k == Kind::Yarn && files.iter().any(|s| s.format == Format::Yarn) {
                    (
                        Backend::Yarn,
                        Some(c.home.join(".yarnrc.yml")),
                        "Registry-scoped Yarn credential",
                    )
                } else {
                    (
                        Backend::Npm,
                        user(Format::Npm),
                        "Host- and path-scoped npm credential",
                    )
                }
            }
            Kind::Nuget => {
                if r.scope == "Built-in" {
                    name = "nuget.org".into();
                }
                let mut target = user(Format::Nuget);
                if let Some(s) = r.source.as_ref().filter(|s| s.scope == "Mono user") {
                    target = Some(s.path.clone());
                } else {
                    // Project configs arrive nearest first. A credential can live in a
                    // different layer from the feed, and a clear can hide user credentials.
                    for s in files.iter().filter(|s| s.scope == "Project") {
                        if let Some(data) = read(&s.path)?
                            && crate::nuget::defines_credential_layer(&data, &name)?
                        {
                            target = Some(s.path.clone());
                            break;
                        }
                    }
                }
                (
                    Backend::Nuget,
                    target,
                    if cfg!(windows) {
                        "NuGet credential · Windows DPAPI"
                    } else {
                        "NuGet credential · private plaintext file"
                    },
                )
            }
            Kind::Pip if inline => (
                Backend::InlinePip,
                r.source.as_ref().map(|s| s.path.clone()),
                "Replace embedded login in this pip config",
            ),
            Kind::Pip => {
                let default = c.home.join(if c.windows { "_netrc" } else { ".netrc" });
                let file = c.path_var(
                    "NETRC",
                    if c.home.join(".netrc").is_file() {
                        c.home.join(".netrc")
                    } else {
                        default
                    },
                );
                (
                    Backend::Netrc,
                    Some(file),
                    "netrc login · applies to this hostname across paths and ports",
                )
            }
            Kind::Twine => {
                if r.scope == "Built-in" {
                    name = "pypi".into();
                }
                ensure!(
                    r.scope != "Environment" && simple_name(&name),
                    "Select a named upload repository"
                );
                (
                    Backend::Twine,
                    user(Format::Twine),
                    "Twine credential · private plaintext file",
                )
            }
            Kind::Poetry => {
                if r.scope == "Built-in" {
                    name = "pypi".into();
                }
                (
                    Backend::Poetry,
                    Some(
                        c.path_var("POETRY_CONFIG_DIR", c.xdg.join("pypoetry"))
                            .join("auth.toml"),
                    ),
                    "Poetry credential · private plaintext file",
                )
            }
            _ => bail!("This manager has no supported registry login operation"),
        };
        let rev = if let Some(p) = &file {
            read(p)?.as_deref().map(revision)
        } else {
            None
        };
        let mut note = format!(
            "{}\n{}{}",
            r.entry.url,
            scope,
            file.as_ref()
                .map(|p| format!(" · {}", c.short(p)))
                .unwrap_or_default()
        );
        if k == Kind::Nuget
            && !c.demo
            && !name.contains('=')
            && std::env::var_os(format!("NuGetPackageSourceCredentials_{name}")).is_some()
        {
            note.push_str("\nAn environment credential takes priority over this file.");
        }
        Ok(Self {
            backend,
            remote: r.clone(),
            name,
            file,
            rev,
            note,
        })
    }
    pub fn username(&self) -> Option<(&'static str, &'static str)> {
        match self.backend {
            Backend::Cargo => None,
            Backend::Npm | Backend::Yarn | Backend::Composer => {
                Some(("Username (blank for bearer token)", ""))
            }
            Backend::Netrc
            | Backend::InlinePip
            | Backend::Twine
            | Backend::Poetry
            | Backend::Uv => Some(("Username", "__token__")),
            _ => Some(("Username", "")),
        }
    }
    pub fn run(self, c: &Context, user: &str, token: &str) -> Result<String> {
        ensure!(
            !token.is_empty() && token.len() < 4096 && !token.chars().any(char::is_control),
            "Enter a single-line token"
        );
        ensure!(
            !user.starts_with('-') && !user.chars().any(char::is_control),
            "Invalid username"
        );
        ensure!(
            !user.is_empty()
                || matches!(
                    self.backend,
                    Backend::Cargo | Backend::Npm | Backend::Yarn | Backend::Composer
                ),
            "Enter a username"
        );
        if let Some(s) = &self.remote.source {
            ensure!(
                read(&s.path)?.as_deref().map(revision) == Some(self.remote.rev),
                "Registry config changed. Refresh and retry"
            );
        }
        let u = public_url(&self.remote.entry.url)?;
        if let Some(path) = self.file.as_ref() {
            storage::update(path, self.rev, true, |data| match self.backend {
                Backend::Helm => helm(data, &self.name, user, token),
                Backend::Composer => composer(data, &u, user, token),
                Backend::Npm => npm(data, &u, user, token),
                Backend::Yarn => yarn(data, &u, user, token),
                Backend::Nuget => crate::nuget::credential(
                    if self.rev.is_none() {
                        crate::nuget::INITIAL_USER_CONFIG
                    } else {
                        data
                    },
                    &self.name,
                    user,
                    token,
                ),
                Backend::Netrc => netrc(data, u.host_str().unwrap(), user, token),
                Backend::InlinePip => inline_pip(data, &self.remote.entry.key, &u, user, token),
                Backend::Twine => {
                    let mut out =
                        edit::set_ini(data, &self.name, "repository", Some(u.as_str()), true)?;
                    if !ini::items(&out, true).iter().any(|i| {
                        i.section == "distutils"
                            && i.key == "index-servers"
                            && i.value.split_whitespace().any(|n| n == self.name)
                    }) {
                        let fields = ini::items(&out, true);
                        let old = fields
                            .iter()
                            .find(|i| i.section == "distutils" && i.key == "index-servers")
                            .map(|i| i.value.as_str())
                            .unwrap_or("pypi testpypi");
                        let mut keys: Vec<_> = old.split_whitespace().collect();
                        if !keys.contains(&self.name.as_str()) {
                            keys.push(&self.name);
                        }
                        out = edit::set_ini(
                            &out,
                            "distutils",
                            "index-servers",
                            Some(&keys.join("\n    ")),
                            true,
                        )?;
                    }
                    out = edit::set_ini(&out, &self.name, "username", Some(user), true)?;
                    edit::set_ini(&out, &self.name, "password", Some(token), true)
                }
                Backend::Poetry => {
                    let mut doc: toml_edit::DocumentMut = data
                        .parse()
                        .map_err(|_| anyhow!("Invalid Poetry auth.toml"))?;
                    if user == "__token__" {
                        if let Some(t) = doc
                            .get_mut("http-basic")
                            .and_then(toml_edit::Item::as_table_like_mut)
                        {
                            t.remove(&self.name);
                        }
                        doc["pypi-token"][&self.name] = toml_edit::value(token);
                    } else {
                        if let Some(t) = doc
                            .get_mut("pypi-token")
                            .and_then(toml_edit::Item::as_table_like_mut)
                        {
                            t.remove(&self.name);
                        }
                        doc["http-basic"][&self.name]["username"] = toml_edit::value(user);
                        doc["http-basic"][&self.name]["password"] = toml_edit::value(token);
                    }
                    Ok(doc.to_string())
                }
                _ => unreachable!(),
            })?;
            return Ok("Replacement credential saved · v to verify".into());
        }
        if self.backend == Backend::Docker {
            return crate::docker::login(c, u.as_str(), Some((user, token)));
        }
        if c.demo {
            return Ok("Demo · native re-login simulated".into());
        }
        let scratch = tempfile::tempdir()?;
        let (mut cmd, stdin) = match self.backend {
            Backend::Cargo => {
                let mut cmd = c.native("cargo")?;
                cmd.current_dir(&c.cwd);
                if self.name != "crates-io" {
                    let key = format!("registries.{}.index", toml_edit::Key::new(&self.name));
                    cmd.args([
                        "--config",
                        &format!(
                            "{key}={}",
                            toml_edit::Value::from(self.remote.entry.url.as_str())
                        ),
                    ]);
                }
                cmd.args(["login", "--registry", &self.name]);
                (cmd, true)
            }
            Backend::Uv => {
                let mut cmd = c.native("uv")?;
                cmd.current_dir(scratch.path()).args([
                    "auth",
                    "login",
                    u.as_str(),
                    "--username",
                    user,
                    "--password",
                    "-",
                ]);
                (cmd, true)
            }
            Backend::Conan => {
                let home = c.path_var("CONAN_HOME", c.home.join(".conan2"));
                ensure!(
                    !home.join("credentials.json").exists()
                        && !home.join("extensions/plugins/auth_remote.py").exists(),
                    "Conan has a higher-priority credential file or plugin. Update that provider"
                );
                let mut cmd = c.native("conan")?;
                let suffix = self.name.to_ascii_uppercase().replace('-', "_");
                cmd.current_dir(scratch.path())
                    .args([
                        "remote",
                        "login",
                        &self.name,
                        user,
                        "-cc",
                        "core:non_interactive=True",
                    ])
                    .env(format!("CONAN_LOGIN_USERNAME_{suffix}"), user)
                    .env(format!("CONAN_PASSWORD_{suffix}"), token);
                (cmd, false)
            }
            _ => unreachable!(),
        };
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        if stdin
            && let Some(mut writer) = child.stdin.take()
            && writeln!(writer, "{token}").is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Client did not accept token input");
        }
        drop(child.stdin.take());
        let Some(s) = child.wait_timeout(Duration::from_secs(20))? else {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Login timed out");
        };
        ensure!(
            s.success(),
            "Client rejected the update. Check the credential and native provider"
        );
        Ok(if self.backend == Backend::Conan {
            "Conan confirmed re-login"
        } else {
            "Client saved replacement credential · v to verify"
        }
        .into())
    }
}

fn composer(data: &str, u: &url::Url, user: &str, token: &str) -> Result<String> {
    use serde_json::{Value, json};
    let mut root: Value = if data.is_empty() {
        json!({})
    } else {
        serde_json::from_str(data).map_err(|_| anyhow!("Invalid Composer auth.json"))?
    };
    let host = &u[url::Position::BeforeHost..url::Position::AfterPort];
    let settings = root
        .as_object_mut()
        .ok_or_else(|| anyhow!("Expected a Composer auth object"))?;
    ensure!(
        !settings.iter().any(
            |(key, item)| !matches!(key.as_str(), "http-basic" | "bearer")
                && item.get(host).is_some()
        ),
        "This host uses a provider-specific Composer login"
    );
    let (key, other, value) = if user.is_empty() {
        ("bearer", "http-basic", json!(token))
    } else {
        (
            "http-basic",
            "bearer",
            json!({"username": user, "password": token}),
        )
    };
    if let Some(o) = settings.get_mut(other).and_then(Value::as_object_mut) {
        o.remove(host);
    }
    settings
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("Expected a Composer authentication mapping"))?
        .insert(host.into(), value);
    Ok(format!("{}\n", serde_json::to_string_pretty(&root)?))
}

fn helm(data: &str, name: &str, user: &str, token: &str) -> Result<String> {
    let doc: yaml_edit::Document = data.parse().map_err(|_| anyhow!("Invalid Helm YAML"))?;
    let repos = doc
        .as_mapping()
        .and_then(|m| m.get("repositories"))
        .and_then(|s| s.as_sequence().cloned())
        .ok_or_else(|| anyhow!("Missing Helm repositories"))?;
    let matches: Vec<_> = (0..repos.len())
        .filter_map(|i| {
            let m = repos.get(i)?.as_mapping()?.clone();
            (m.get("name")?.as_scalar()?.as_string() == name).then_some(m)
        })
        .collect();
    ensure!(matches.len() == 1, "Select a unique Helm repository name");
    let row = &matches[0];
    row.set("username", user);
    row.set("password", token);
    let result = doc.to_string();
    let saved: serde_json::Value = serde_yaml_ng::from_str(&result)
        .map_err(|_| anyhow!("Cannot preserve Helm configuration"))?;
    ensure!(
        saved["repositories"].as_array().is_some_and(|rs| rs
            .iter()
            .any(|r| r["name"] == name && r["username"] == user && r["password"] == token)),
        "Cannot represent this login in the Helm configuration"
    );
    Ok(result)
}

fn npm(data: &str, u: &url::Url, user: &str, token: &str) -> Result<String> {
    let scope = format!(
        "//{}{}/",
        &u[url::Position::BeforeHost..url::Position::AfterPort],
        u.path().trim_end_matches('/')
    );
    let mut out = data.to_owned();
    for n in ["_auth", "_authToken", "username", "_password"] {
        out = edit::set_ini(&out, "", &format!("{scope}:{n}"), None, false)?;
    }
    let (k, value) = if user.is_empty() {
        ensure!(
            !token.contains("$\u{7b}") && !token.starts_with(['"', '\'']),
            "This token needs a native npm credential provider"
        );
        ("_authToken", token.into())
    } else {
        ("_auth", STANDARD.encode(format!("{user}:{token}")))
    };
    edit::set_ini(&out, "", &format!("{scope}:{k}"), Some(&value), false)
}
fn yarn(data: &str, u: &url::Url, user: &str, token: &str) -> Result<String> {
    use yaml_edit::{Document, Mapping};
    let doc = if data.is_empty() {
        Document::new_mapping()
    } else {
        data.parse().map_err(|_| anyhow!("Invalid Yarn config"))?
    };
    let root = doc
        .as_mapping()
        .ok_or_else(|| anyhow!("Expected a YAML mapping"))?;
    let section = |parent: &Mapping, name: &str| -> Result<Mapping> {
        if parent.get(name).is_none() {
            parent.set(name, Mapping::new());
        }
        parent
            .get(name)
            .and_then(|v| v.as_mapping().cloned())
            .ok_or_else(|| anyhow!("Expected a registry mapping"))
    };
    let registries = section(&root, "npmRegistries")?;
    let key = u
        .as_str()
        .trim_start_matches("https:")
        .trim_end_matches('/');
    let target = section(&registries, key)?;
    if user.is_empty() {
        target.remove("npmAuthIdent");
        target.set("npmAuthToken", token);
    } else {
        target.remove("npmAuthToken");
        target.set("npmAuthIdent", format!("{user}:{token}"));
    }
    let out = doc.to_string();
    let _: serde_json::Value =
        serde_yaml_ng::from_str(&out).map_err(|_| anyhow!("Cannot preserve Yarn config"))?;
    Ok(out)
}
fn inline_pip(
    data: &str,
    key: &str,
    endpoint: &url::Url,
    user: &str,
    token: &str,
) -> Result<String> {
    let (field, idx) = key
        .rsplit_once('#')
        .ok_or_else(|| anyhow!("Missing pip setting"))?;
    let (section, name) = field
        .split_once('.')
        .ok_or_else(|| anyhow!("Invalid pip setting"))?;
    let fields = ini::items(data, true);
    let item = fields
        .iter()
        .find(|f| f.section == section && f.key == name)
        .ok_or_else(|| anyhow!("Missing pip setting"))?;
    let mut urls: Vec<String> = item.value.split_whitespace().map(str::to_owned).collect();
    let slot = urls
        .get_mut(idx.parse::<usize>()?)
        .ok_or_else(|| anyhow!("Missing index URL"))?;
    let mut u = endpoint.clone();
    u.set_username(user)
        .map_err(|_| anyhow!("Invalid endpoint"))?;
    u.set_password(Some(token))
        .map_err(|_| anyhow!("Invalid endpoint"))?;
    *slot = u.to_string();
    edit::set_ini(data, section, name, Some(&urls.join(" ")), true)
}

// Leave other machine blocks untouched. Complex macro-based netrc files stay in the native editor.
fn netrc(data: &str, host: &str, user: &str, token: &str) -> Result<String> {
    ensure!(
        [user, token]
            .iter()
            .all(|v| v.is_ascii() && !v.chars().any(char::is_whitespace)),
        "pip netrc credentials require ASCII without whitespace"
    );
    let mut words = Vec::new();
    let mut chars = data.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '#' {
            for (_, v) in chars.by_ref() {
                if v == '\n' {
                    break;
                }
            }
            continue;
        }
        let mut text = String::new();
        let quoted = c == '"';
        if !quoted {
            text.push(c);
        }
        let mut end = start + c.len_utf8();
        let mut closed = !quoted;
        while let Some(&(idx, v)) = chars.peek() {
            if !quoted && v.is_whitespace() {
                break;
            }
            chars.next();
            end = idx + v.len_utf8();
            if quoted && v == '"' {
                closed = true;
                break;
            }
            if v == '\\' {
                let (n, v) = chars
                    .next()
                    .ok_or_else(|| anyhow!("Invalid netrc escape"))?;
                end = n + v.len_utf8();
                text.push(v);
            } else {
                text.push(v);
            }
        }
        ensure!(closed, "Invalid quoted netrc value");
        words.push((text, start..end));
    }
    let mut found = None;
    let mut i = 0;
    while i < words.len() {
        let begin = words[i].1.start;
        let machine = match words[i].0.as_str() {
            "machine" => {
                i += 1;
                let name = &words
                    .get(i)
                    .ok_or_else(|| anyhow!("Missing netrc hostname"))?
                    .0;
                i += 1;
                Some(name.as_str())
            }
            "default" => {
                i += 1;
                None
            }
            _ => bail!("Use the native editor for this netrc syntax"),
        };
        while i < words.len()
            && matches!(
                words[i].0.as_str(),
                "login" | "user" | "account" | "password"
            )
        {
            ensure!(i + 1 < words.len(), "Missing netrc value");
            i += 2;
        }
        if machine.is_some_and(|m| m.eq_ignore_ascii_case(host)) {
            ensure!(found.is_none(), "Duplicate machine in netrc");
            found = Some(begin..words[i - 1].1.end);
        }
    }
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let record = format!(
        "machine {host}\n  login {}\n  password {}",
        quote(user),
        quote(token)
    );
    let mut out = data.to_owned();
    if let Some(range) = found {
        out.replace_range(range, &record);
    } else {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&record);
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn rotate_only_selected_registry_in_native_files() -> Result<()> {
        let (_tmp, c) = crate::demo::create()?;
        let all = crate::inventory::scan(&c);
        for k in [Kind::Npm, Kind::Nuget, Kind::Pip] {
            let i = all.iter().find(|i| i.manager.kind == k).unwrap();
            let r = &i.remotes[0];
            let login = Login::plan(&c, k, r)?;
            let file = login.file.clone().unwrap();
            let url = r.entry.url.clone();
            login.run(
                &c,
                if k == Kind::Npm { "" } else { "ci-user" },
                "first-fixture",
            )?;
            let rows = crate::inventory::scan(&c);
            let r = rows
                .iter()
                .find(|i| i.manager.kind == k)
                .unwrap()
                .remotes
                .iter()
                .find(|r| r.entry.url == url)
                .unwrap();
            Login::plan(&c, k, r)?.run(
                &c,
                if k == Kind::Npm { "" } else { "new-user" },
                "second-fixture",
            )?;
            let text = fs::read_to_string(file)?;
            assert!(!text.contains("first-fixture"));
            if k != Kind::Nuget || !cfg!(windows) {
                assert!(text.contains("second-fixture"));
            } else {
                assert!(!text.contains("second-fixture"));
                assert!(text.contains("key=\"Password\""));
            }
            if k == Kind::Npm {
                assert!(text.contains("//packages.example.net/npm/:_authToken"));
                assert!(text.contains("@engineering:registry="));
            }
        }
        let parent = c.cwd.parent().unwrap().join("NuGet.Config");
        fs::write(
            &parent,
            "<configuration><packageSourceCredentials><Engineering><add key='Username' value='old'/></Engineering></packageSourceCredentials></configuration>",
        )?;
        let project = c.cwd.join("NuGet.Config");
        fs::write(
            &project,
            "<configuration><packageSources><add key='Engineering' value='https://nested.example/index.json'/></packageSources></configuration>",
        )?;
        let records = crate::inventory::scan(&c);
        let remote = records
            .iter()
            .find(|i| i.manager.kind == Kind::Nuget)
            .unwrap()
            .remotes
            .iter()
            .find(|r| r.entry.url.contains("nested.example"))
            .unwrap();
        assert_eq!(
            Login::plan(&c, Kind::Nuget, remote)?.file.as_ref(),
            Some(&parent)
        );
        fs::write(
            &project,
            "<configuration><packageSourceCredentials><clear/></packageSourceCredentials></configuration>",
        )?;
        assert_eq!(
            Login::plan(&c, Kind::Nuget, remote)?.file.as_ref(),
            Some(&project)
        );
        Ok(())
    }
    #[test]
    fn preserve_other_hosts_and_credential_metadata() -> Result<()> {
        let u = url::Url::parse("https://team.example:8443/composer/")?;
        let old = r#"{"http-basic":{"other.example":{"username":"peer","password":"fixture"}}}"#;
        let basic = composer(old, &u, "reader", "retired")?;
        let bearer = composer(&basic, &u, "", "replacement")?;
        let c: serde_json::Value = serde_json::from_str(&bearer)?;
        assert_eq!(c["bearer"]["team.example:8443"], "replacement");
        assert!(c["http-basic"].get("team.example:8443").is_none());
        assert_eq!(c["http-basic"]["other.example"]["username"], "peer");
        let chart = "repositories:\n  - name: team\n    url: https://helm.example/\n    caFile: ca.pem\n    username: old\n    password: retired\n  - name: peer\n    url: https://other.example/\n";
        let updated = helm(chart, "team", "reader", "replacement")?;
        let h: serde_json::Value = serde_yaml_ng::from_str(&updated)?;
        assert_eq!(h["repositories"][0]["caFile"], "ca.pem");
        assert_eq!(h["repositories"][0]["password"], "replacement");
        assert!(h["repositories"][1].get("password").is_none());
        let data = "machine old.example login old password unchanged\nmachine one.example login a password b\n";
        let out = netrc(data, "one.example", "updated", "fixture")?;
        assert!(out.contains("old password unchanged"));
        assert!(!out.contains("password b"));
        let xml = "<configuration><packageSourceCredentials><Build_x0020_Feed><add key='ValidAuthenticationTypes' value='basic'/><add key='Username' value='old'/><add key='Password' value='old-secret'/></Build_x0020_Feed></packageSourceCredentials></configuration>";
        let out = crate::nuget::credential(xml, "Build Feed", "new-user", "fixture")?;
        assert!(
            out.contains("ValidAuthenticationTypes")
                && out.contains("new-user")
                && !out.contains("old-secret")
        );
        Ok(())
    }
    #[test]
    fn replace_embedded_pip_login_without_changing_sibling_urls() -> Result<()> {
        let data = "[global]\nextra-index-url = https://u:old@example.org/simple/ https://other.example/simple/\n";
        let out = inline_pip(
            data,
            "global.extra-index-url#0",
            &url::Url::parse("https://example.org/simple/")?,
            "ci",
            "t@ken",
        )?;
        assert!(
            out.contains("https://ci:t%40ken@example.org/simple/ https://other.example/simple/")
        );
        Ok(())
    }
}
