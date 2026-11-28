use crate::{
    catalog::{Context, Kind},
    edit::{Change, esc, simple_name},
    inventory::{Entry, Remote, public_url, read, revision},
    sources::{Format, Source},
    storage,
};
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value as V, json};
use std::{
    io::{Read, Seek},
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

fn invoke(mut cmd: Command) -> Result<Vec<u8>> {
    let mut output = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let Some(status) = child.wait_timeout(Duration::from_secs(12))? else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("Package manager timed out");
    };
    ensure!(
        status.success(),
        "Package manager returned {status}. Check the native command and permissions"
    );
    output.rewind()?;
    let mut bytes = Vec::new();
    output.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "Unexpectedly large client response"
    );
    Ok(bytes)
}
pub fn winget_rows(c: &Context) -> Result<Vec<Remote>> {
    let mut cmd = c.native("winget")?;
    cmd.args(["source", "export", "--disable-interactivity"]);
    let bytes = invoke(cmd)?;
    let text = std::str::from_utf8(&bytes)?
        .trim_start_matches('\u{feff}')
        .trim();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let start = text
        .find('{')
        .ok_or_else(|| anyhow!("WinGet returned no exported sources"))?;
    let mut rows = Vec::new();
    for v in serde_json::Deserializer::from_str(&text[start..]).into_iter::<V>() {
        let d = v.map_err(|_| anyhow!("Invalid WinGet source export"))?;
        if let (Some(n), Some(u)) = (d["Name"].as_str(), d["Arg"].as_str()) {
            let explicit = d["Explicit"].as_bool().unwrap_or(false);
            rows.push(Remote {
                entry: Entry::new(n, u),
                source: None,
                scope: "WinGet",
                rev: revision(&d.to_string()),
                toggle_target: None,
                annotation: Some(format!(
                    "{} · {}",
                    d["Type"].as_str().unwrap_or("Source"),
                    if explicit {
                        "explicit searches only"
                    } else {
                        "included in searches"
                    }
                )),
            });
        }
    }
    Ok(rows)
}

pub fn native(
    c: &Context,
    k: Kind,
    r: Option<&Remote>,
    ch: &Change,
    source_type: &str,
) -> Result<String> {
    ensure!(!c.demo, "Native actions are offline in demo mode");
    let name = match ch {
        Change::Add { name, .. } => name.as_str(),
        _ => r
            .ok_or_else(|| anyhow!("Select a repository"))?
            .entry
            .name
            .as_str(),
    };
    ensure!(simple_name(name), "Use a simple source name");
    let url = match ch {
        Change::Add { url, .. } | Change::SetUrl(url) => {
            public_url(url)?;
            Some(url.as_str())
        }
        _ => None,
    };
    let mut cmd = if k == Kind::Winget {
        let mut cmd = c.native("winget")?;
        if let Some(r) = r {
            ensure!(
                winget_rows(c)?
                    .iter()
                    .any(|v| v.entry.name == name && v.rev == r.rev),
                "WinGet sources changed. Rescan first"
            );
        }
        match ch {
            Change::Add { .. } => {
                cmd.args(["source", "add", "--name", name, "--arg", url.unwrap()]);
                if !source_type.is_empty() {
                    ensure!(
                        matches!(
                            source_type,
                            "Microsoft.Rest" | "Microsoft.PreIndexed.Package"
                        ),
                        "Use a supported WinGet source type"
                    );
                    cmd.args(["--type", source_type]);
                }
            }
            Change::Remove => {
                cmd.args(["source", "remove", "--name", name]);
            }
            _ => bail!("WinGet changes an address by adding a new source and removing the old one"),
        }
        cmd.arg("--disable-interactivity");
        cmd
    } else {
        ensure!(k == Kind::Scoop, "Unsupported native operation");
        if let Some(r) = r
            && let Some(s) = &r.source
        {
            ensure!(
                read(&s.path)?.as_deref().map(revision) == Some(r.rev),
                "Bucket changed. Rescan first"
            );
        }
        if let Change::SetUrl(url) = ch {
            let src = r
                .and_then(|r| r.source.as_ref())
                .ok_or_else(|| anyhow!("Missing bucket source"))?;
            let repo = src
                .path
                .ancestors()
                .nth(2)
                .ok_or_else(|| anyhow!("Missing bucket checkout"))?;
            let mut git = c.native("git")?;
            git.current_dir(repo)
                .args(["remote", "set-url", "origin", url]);
            invoke(git)?;
            return Ok("Scoop bucket origin updated".into());
        }
        let script = c
            .path_var("SCOOP", c.home.join("scoop"))
            .join("apps/scoop/current/bin/scoop.ps1");
        ensure!(
            script.is_file(),
            "Cannot locate Scoop's installed PowerShell entry point"
        );
        let mut cmd = c.native("powershell").or_else(|_| c.native("pwsh"))?;
        cmd.args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .arg("bucket");
        match ch {
            Change::Add { .. } => {
                cmd.args(["add", name, url.unwrap()]);
            }
            Change::Remove => {
                cmd.args(["rm", name]);
            }
            _ => unreachable!(),
        }
        cmd
    };
    cmd.current_dir(&c.home);
    invoke(cmd)?;
    Ok("Source list updated".into())
}

pub fn chocolatey(data: &str) -> Result<Vec<Entry>> {
    let doc = roxmltree::Document::parse(data)
        .map_err(|_| anyhow!("Invalid Chocolatey configuration"))?;
    let mut entries = Vec::new();
    for n in doc.descendants().filter(|n| {
        n.has_tag_name("source")
            && n.parent_element()
                .is_some_and(|p| p.has_tag_name("sources"))
    }) {
        if let (Some(name), Some(url)) = (n.attribute("id"), n.attribute("value")) {
            let mut e = Entry::new(name, url);
            e.enabled = !n
                .attribute("disabled")
                .is_some_and(|s| s.eq_ignore_ascii_case("true"));
            e.toggle = true;
            e.editable = !["user", "password", "certificate"]
                .iter()
                .any(|k| n.attribute(*k).is_some_and(|s| !s.is_empty()));
            entries.push(e);
        }
    }
    Ok(entries)
}
pub fn choco_edit(data: &str, name: &str, url: &str, ch: &Change) -> Result<String> {
    let data = if data.is_empty() {
        "<chocolatey><sources /></chocolatey>"
    } else {
        data
    };
    let doc = roxmltree::Document::parse(data).map_err(|_| anyhow!("Invalid Chocolatey XML"))?;
    let sources = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("sources"))
        .ok_or_else(|| anyhow!("Missing Chocolatey sources"))?;
    let entries: Vec<_> = sources
        .children()
        .filter(|n| {
            n.has_tag_name("source")
                && n.attribute("id")
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
        })
        .collect();
    ensure!(entries.len() <= 1, "Duplicate Chocolatey source name");
    let mut out = data.to_owned();
    let attr = |s: &str| esc(s).replace('\'', "&apos;");
    if matches!(ch, Change::Add { .. }) {
        ensure!(entries.is_empty(), "Source already exists");
        crate::nuget::append_child(
            &mut out,
            sources.range(),
            "sources",
            &format!(
                "\n    <source id=\"{}\" value=\"{}\" disabled=\"false\" />\n  ",
                attr(name),
                attr(url)
            ),
        )?;
    } else {
        let n = entries
            .first()
            .ok_or_else(|| anyhow!("Source no longer exists"))?;
        if matches!(ch, Change::Remove) {
            out.replace_range(n.range(), "");
        } else {
            let (key, value) = if matches!(ch, Change::Toggle) {
                (
                    "disabled",
                    if n.attribute("disabled")
                        .is_some_and(|s| s.eq_ignore_ascii_case("true"))
                    {
                        "false".into()
                    } else {
                        "true".into()
                    },
                )
            } else {
                ("value", attr(url))
            };
            if let Some(a) = n.attribute_node(key) {
                out.replace_range(a.range_value(), &value);
            } else {
                let pos = n.range().start + 1 + "source".len();
                out.insert_str(pos, &format!(" {key}=\"{value}\""));
            }
        }
    }
    Ok(out)
}

fn registries<'a>(s: &Source, d: &'a V) -> &'a V {
    if s.path.file_name().is_some_and(|n| n == "vcpkg.json") {
        &d["vcpkg-configuration"]
    } else {
        d
    }
}
pub fn vcpkg(s: &Source, d: &V) -> Vec<Entry> {
    let config = registries(s, d);
    let mut rows = vec![];
    let regs = config["registries"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, v)| (format!("registry#{i}"), v));
    for (id, v) in std::iter::once(("default".into(), &config["default-registry"])).chain(regs) {
        let (field, fallback) = match v["kind"].as_str() {
            Some("git") => ("repository", "Git registry"),
            Some("artifact") => ("location", "Artifact registry"),
            Some("filesystem") => ("path", "Filesystem registry"),
            _ => continue,
        };
        if let Some(u) = v[field].as_str() {
            let name = if id == "default" {
                "Default registry".into()
            } else if let Some(ps) = v["packages"].as_array() {
                ps.iter()
                    .filter_map(V::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                v["name"].as_str().unwrap_or(fallback).into()
            };
            let mut e = Entry::new(&name, u);
            e.key = id;
            e.editable = field != "path";
            rows.push(e);
        }
    }
    rows
}
pub fn vcpkg_change(
    s: &Source,
    data: &str,
    name: &str,
    url: &str,
    ch: &Change,
    baseline: &str,
) -> Result<String> {
    let mut doc: V = if data.is_empty() {
        json!({})
    } else {
        serde_json::from_str(data).map_err(|_| anyhow!("Invalid vcpkg JSON"))?
    };
    ensure!(doc.is_object(), "Expected a vcpkg configuration object");
    let d = if s.path.file_name().is_some_and(|n| n == "vcpkg.json") {
        if doc.get("vcpkg-configuration").is_none() {
            doc["vcpkg-configuration"] = json!({});
        }
        &mut doc["vcpkg-configuration"]
    } else {
        &mut doc
    };
    ensure!(d.is_object(), "Expected a vcpkg configuration object");
    if matches!(ch, Change::Add { .. }) {
        public_url(url)?;
        ensure!(
            baseline.len() == 40 && baseline.bytes().all(|b| b.is_ascii_hexdigit()),
            "Enter a 40-character Git baseline commit"
        );
        let packages: Vec<_> = name.split_whitespace().collect();
        ensure!(
            !packages.is_empty()
                && packages
                    .iter()
                    .all(|p| p.bytes().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || matches!(c, b'-' | b'*'))),
            "Enter package names or prefix patterns"
        );
        if d.get("registries").is_none() {
            d["registries"] = json!([]);
        }
        d["registries"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Expected registries array"))?
            .push(json!({"kind":"git","repository":url,"baseline":baseline,"packages":packages}));
    } else if name == "default" && matches!(ch, Change::Remove) {
        d["default-registry"] = V::Null;
    } else {
        let v = if name == "default" {
            &mut d["default-registry"]
        } else {
            let items = d["registries"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("Missing registries"))?;
            let i = name
                .strip_prefix("registry#")
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|i| *i < items.len())
                .ok_or_else(|| anyhow!("Missing registry"))?;
            if matches!(ch, Change::Remove) {
                items.remove(i);
                return Ok(format!("{}\n", serde_json::to_string_pretty(&doc)?));
            }
            &mut items[i]
        };
        let field = if v["kind"] == "git" {
            "repository"
        } else {
            "location"
        };
        v[field] = json!(url);
    }
    Ok(format!("{}\n", serde_json::to_string_pretty(&doc)?))
}
pub fn add_vcpkg(
    s: &Source,
    rev: Option<u64>,
    patterns: &str,
    url: &str,
    baseline: &str,
) -> Result<()> {
    storage::update(&s.path, rev, false, |d| {
        vcpkg_change(
            s,
            d,
            patterns,
            url,
            &Change::Add {
                name: patterns.into(),
                url: url.into(),
            },
            baseline,
        )
    })?;
    Ok(())
}
pub fn bucket_name(s: &Source) -> Option<&str> {
    s.path.ancestors().nth(2)?.file_name()?.to_str()
}
pub fn is_bucket(r: &Remote) -> bool {
    r.source.as_ref().is_some_and(|s| s.format == Format::Scoop)
}
