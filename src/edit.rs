use crate::{
    catalog::{Context, Kind},
    ini,
    inventory::{Entry, public_url},
    readers,
    sources::{Format as F, Source},
    storage,
};
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value as V, json};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

#[derive(Clone)]
pub enum Change {
    Add { name: String, url: String },
    SetUrl(String),
    Remove,
    Toggle,
}

pub fn name_hint(f: F) -> &'static str {
    match f {
        F::Npm => "registry or @scope:registry",
        F::Pip => "global.extra-index-url",
        F::AptList | F::Deb822 => "Suite and components (e.g. stable main)",
        F::Bun => "registry or @scope",
        F::Mirrors | F::Gem | F::Conda | F::Go => "Assigned automatically",
        F::Yarn => "npmRegistryServer or @scope:registry",
        F::Pnpm => "registry or @scope:registry",
        _ => "Repository name",
    }
}

pub fn simple_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 150
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@:-".contains(&b))
}

pub fn apply(
    c: &Context,
    kind: Kind,
    source: &Source,
    rev: Option<u64>,
    old: Option<&Entry>,
    change: &Change,
) -> Result<()> {
    if let Change::Add { name, url } = change {
        ensure!(source.editable(), "This source is read-only");
        ensure!(
            matches!(source.format, F::AptList | F::Deb822) || simple_name(name),
            "Use letters, numbers, dot, colon, dash, @ or underscore in the name"
        );
    } else {
        let e = old.ok_or_else(|| anyhow!("Select a repository"))?;
        if matches!(change, Change::Toggle) {
            ensure!(e.toggle, "This source has no enabled flag");
        } else {
            ensure!(e.editable && source.editable(), "This entry is read-only");
        }
    }
    if let Change::Add { url, .. } | Change::SetUrl(url) = change {
        if source.format == F::Nuget {
            crate::nuget::validate_source(url)?;
        } else {
            public_url(url)?;
        }
    }
    let name = match change {
        Change::Add { name, .. } => name,
        _ => &old.unwrap().key,
    };
    let url = match change {
        Change::Add { url, .. } | Change::SetUrl(url) => url.trim(),
        _ => "",
    };
    if !url.is_empty() {
        ensure!(
            !url.starts_with("sparse+") || source.format == F::Cargo,
            "Only Cargo supports sparse+ URLs"
        );
        if source.format == F::Cargo && url.starts_with("sparse+") {
            ensure!(url.ends_with('/'), "A sparse index needs a trailing slash");
        }
    }
    storage::update(&source.path, rev, false, |data| {
        if !data.is_empty() {
            let current = readers::parse(c, kind, source, data)?;
            if let Some(e) = old {
                ensure!(
                    current.iter().any(|r| r.key == e.key && r.url == e.url),
                    "Entry changed. Refresh and retry"
                );
            } else if !matches!(source.format, F::Pip | F::Mirrors | F::AptList | F::Deb822) {
                ensure!(
                    !current.iter().any(|r| r.key.eq_ignore_ascii_case(name)),
                    "A repository with this name already exists"
                );
            }
        }
        match source.format {
            F::Cargo | F::Uv | F::Pyproject | F::Poetry | F::Bun => {
                toml_change(kind, source.format, data, name, url, change)
            }
            F::Conan | F::Mirrors | F::Composer => {
                json_change(source.format, data, name, url, change)
            }
            F::Npm | F::Pip | F::Twine | F::Dnf | F::Flatpak => {
                ini_change(source.format, data, name, url, old, change)
            }
            F::Yarn | F::Pnpm | F::Helm | F::Conda | F::Gem => {
                crate::yaml::change(source.format, data, name, url, change)
            }
            F::Go => go(data, name, url, change),
            F::Chocolatey => crate::windows_managers::choco_edit(data, name, url, change),
            F::Maven => crate::maven::change(data, name, url, change),
            F::Vcpkg => crate::windows_managers::vcpkg_change(source, data, name, url, change, ""),
            F::Nuget => nuget(
                if rev.is_none() && source.scope == "User" {
                    crate::nuget::INITIAL_USER_CONFIG
                } else {
                    data
                },
                name,
                url,
                old,
                change,
            ),
            F::AptList | F::Deb822 => {
                crate::apt::change(source.format, data, name, url, change, old)
            }
            _ => bail!("This source is read-only"),
        }
    })?;
    Ok(())
}

fn toml_change(
    kind: Kind,
    f: F,
    data: &str,
    name: &str,
    url: &str,
    change: &Change,
) -> Result<String> {
    let mut doc: DocumentMut = data.parse().map_err(|_| anyhow!("Invalid TOML"))?;
    let mut root = doc.as_item_mut();
    let named = matches!(f, F::Cargo | F::Poetry | F::Bun);
    let path: &[&str] = match f {
        F::Cargo => &["registries"],
        F::Poetry => &["repositories"],
        F::Bun if name == "registry" => &["install"],
        F::Bun => &["install", "scopes"],
        F::Pyproject if kind == Kind::Poetry => &["tool", "poetry"],
        F::Pyproject => &["tool", "uv"],
        _ => &[],
    };
    for part in path {
        let table = root
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("Expected a TOML table"))?;
        if !table.contains_key(part) {
            table.insert(part, Item::Table(Table::new()));
        }
        root = table.get_mut(part).unwrap();
    }
    let table = root
        .as_table_like_mut()
        .ok_or_else(|| anyhow!("Expected a TOML table"))?;
    if named {
        if matches!(change, Change::Remove) {
            table.remove(name);
        } else if f == F::Bun {
            ensure!(
                name == "registry" || name.starts_with('@'),
                "Use registry or @scope for Bun"
            );
            ensure!(
                table.get(name).is_none_or(|v| v.is_str()),
                "This registry has additional configuration"
            );
            table.insert(name, value(url));
        } else {
            if !table.contains_key(name) {
                table.insert(name, Item::Table(Table::new()));
            }
            let t = table
                .get_mut(name)
                .and_then(Item::as_table_like_mut)
                .ok_or_else(|| anyhow!("Expected a named table"))?;
            t.insert(if f == F::Cargo { "index" } else { "url" }, value(url));
        }
    } else {
        let key = if kind == Kind::Poetry {
            "source"
        } else {
            "index"
        };
        if !table.contains_key(key) {
            table.insert(key, Item::ArrayOfTables(ArrayOfTables::new()));
        }
        let item = table.get_mut(key).unwrap();
        if let Some(arr) = item.as_array_of_tables_mut() {
            let idx = arr
                .iter()
                .position(|t| t.get("name").and_then(Item::as_str) == Some(name));
            match change {
                Change::Add { .. } => {
                    ensure!(idx.is_none(), "Duplicate index");
                    let mut t = Table::new();
                    t["name"] = value(name);
                    t["url"] = value(url);
                    arr.push(t);
                }
                Change::SetUrl(_) => {
                    arr.get_mut(idx.ok_or_else(|| anyhow!("Missing index"))?)
                        .unwrap()["url"] = value(url)
                }
                Change::Remove => {
                    arr.remove(idx.ok_or_else(|| anyhow!("Missing index"))?);
                }
                _ => unreachable!(),
            }
        } else {
            let arr = item
                .as_array_mut()
                .ok_or_else(|| anyhow!("Expected a TOML array"))?;
            let idx = arr.iter().position(|v| {
                v.as_inline_table()
                    .and_then(|t| t.get("name"))
                    .and_then(toml_edit::Value::as_str)
                    == Some(name)
            });
            match change {
                Change::Add { .. } => {
                    ensure!(idx.is_none(), "Duplicate index");
                    let mut t = toml_edit::InlineTable::new();
                    t.insert("name", name.into());
                    t.insert("url", url.into());
                    arr.push(t);
                }
                Change::SetUrl(_) => {
                    arr.get_mut(idx.ok_or_else(|| anyhow!("Missing index"))?)
                        .unwrap()
                        .as_inline_table_mut()
                        .unwrap()
                        .insert("url", url.into());
                }
                Change::Remove => {
                    arr.remove(idx.ok_or_else(|| anyhow!("Missing index"))?);
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(doc.to_string())
}

fn json_change(f: F, data: &str, name: &str, url: &str, ch: &Change) -> Result<String> {
    let mut d: V = if data.is_empty() && f == F::Conan {
        json!({"remotes":[{"name":"conancenter","url":"https://center2.conan.io","verify_ssl":true}]})
    } else if data.is_empty() {
        json!({})
    } else {
        serde_json::from_str(data).map_err(|_| anyhow!("Invalid JSON"))?
    };
    ensure!(d.is_object(), "Expected a JSON object");
    let key = match f {
        F::Conan => "remotes",
        F::Mirrors => "registry-mirrors",
        _ => "repositories",
    };
    if f == F::Composer {
        if d.get(key).is_none() {
            d[key] = json!({});
        }
        let t = d[key]
            .as_object_mut()
            .ok_or_else(|| anyhow!("Ordered repository arrays are read-only"))?;
        match ch {
            Change::Add { .. } => {
                ensure!(!t.contains_key(name), "Name already in use");
                t.insert(name.into(), json!({"type":"composer","url":url}));
            }
            Change::SetUrl(_) => {
                t.get_mut(name)
                    .ok_or_else(|| anyhow!("Missing repository"))?["url"] = json!(url)
            }
            Change::Remove => {
                t.remove(name);
            }
            _ => unreachable!(),
        }
    } else {
        if d.get(key).is_none() {
            d[key] = json!([]);
        }
        let arr = d[key]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Expected an array"))?;
        if f == F::Mirrors {
            if !matches!(ch, Change::Remove) {
                ensure!(
                    !arr.iter().any(|v| v
                        .as_str()
                        .is_some_and(|v| v.trim_end_matches('/') == url.trim_end_matches('/'))),
                    "Mirror already configured"
                );
            }
            if matches!(ch, Change::Add { .. }) {
                arr.push(json!(url));
            } else {
                let idx = name
                    .strip_prefix("Mirror ")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| n.checked_sub(1))
                    .filter(|&n| n < arr.len())
                    .ok_or_else(|| anyhow!("Unknown mirror"))?;
                if matches!(ch, Change::Remove) {
                    arr.remove(idx);
                } else {
                    arr[idx] = json!(url);
                }
            }
        } else if matches!(ch, Change::Add { .. }) {
            ensure!(
                !arr.iter().any(|v| v["name"] == name),
                "Remote already exists"
            );
            arr.push(json!({"name":name,"url":url,"verify_ssl":true}));
        } else {
            let idx = arr
                .iter()
                .position(|v| v["name"] == name)
                .ok_or_else(|| anyhow!("Missing remote"))?;
            match ch {
                Change::Remove => {
                    arr.remove(idx);
                }
                Change::SetUrl(_) => arr[idx]["url"] = json!(url),
                Change::Toggle => {
                    arr[idx]["disabled"] = json!(!arr[idx]["disabled"].as_bool().unwrap_or(false))
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(format!("{}\n", serde_json::to_string_pretty(&d)?))
}

pub fn set_ini(
    data: &str,
    section: &str,
    key: &str,
    value: Option<&str>,
    multi: bool,
) -> Result<String> {
    let entries = ini::items(data, multi);
    let found: Vec<_> = entries
        .iter()
        .filter(|i| i.section == section && i.key == key)
        .collect();
    ensure!(
        found.len() <= 1,
        "Duplicate setting; resolve it in the source file"
    );
    let nl = if data.contains("\r\n") { "\r\n" } else { "\n" };
    let line = value
        .map(|v| format!("{key} = {v}{nl}"))
        .unwrap_or_default();
    let mut out = data.to_owned();
    if let Some(i) = found.first() {
        out.replace_range(i.range.clone(), &line);
        return Ok(out);
    }
    if value.is_none() {
        return Ok(out);
    }
    if !section.is_empty() {
        let header = format!("[{section}]");
        let mut pos = 0;
        for raw in data.split_inclusive('\n') {
            pos += raw.len();
            if raw.trim() == header {
                let prefix = if raw.ends_with('\n') { "" } else { nl };
                out.insert_str(pos, &format!("{prefix}{line}"));
                return Ok(out);
            }
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(&header);
        out.push_str(nl);
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    out.push_str(&line);
    Ok(out)
}

fn ini_change(
    f: F,
    data: &str,
    name: &str,
    url: &str,
    old: Option<&Entry>,
    ch: &Change,
) -> Result<String> {
    let remove = matches!(ch, Change::Remove);
    if f == F::Npm {
        ensure!(
            name == "registry"
                || name
                    .strip_prefix('@')
                    .and_then(|s| s.strip_suffix(":registry"))
                    .is_some_and(|s| !s.is_empty() && !s.contains([':', '@'])),
            "Use registry or @scope:registry"
        );
        return set_ini(data, "", name, (!remove).then_some(url), false);
    }
    if f == F::Dnf {
        return dnf(data, name, url, old, ch);
    }
    if f == F::Flatpak {
        let off = old.unwrap().enabled;
        return set_ini(
            data,
            &format!("remote \"{name}\""),
            "xa.disable",
            Some(if off { "true" } else { "false" }),
            false,
        );
    }
    let items = ini::items(data, true);
    if f == F::Twine {
        ensure!(name != "distutils", "Reserved section name");
        let has_creds = items
            .iter()
            .any(|v| v.section == name && matches!(v.key.as_str(), "username" | "password"));
        ensure!(
            !has_creds,
            "Use the native file for a section with embedded credentials"
        );
        let existing = items
            .iter()
            .find(|v| v.section == "distutils" && v.key == "index-servers");
        let mut names: Vec<_> = existing
            .map(|v| v.value.split_whitespace().collect())
            .unwrap_or_else(|| vec!["pypi", "testpypi"]);
        if remove {
            names.retain(|&n| n != name);
        } else if !names.contains(&name) {
            names.push(name);
        }
        let d = set_ini(
            data,
            "distutils",
            "index-servers",
            Some(&names.join("\n    ")),
            true,
        )?;
        return set_ini(&d, name, "repository", (!remove).then_some(url), true);
    }
    let (key, idx) = if let Some((k, i)) = name.rsplit_once('#') {
        (k, i.parse::<usize>()?)
    } else {
        (name, 0)
    };
    let (section, key) = key
        .split_once('.')
        .ok_or_else(|| anyhow!("Use section.option, e.g. global.extra-index-url"))?;
    ensure!(
        simple_name(section) && matches!(key, "index-url" | "extra-index-url" | "find-links"),
        "Unknown pip option"
    );
    let mut urls: Vec<_> = items
        .iter()
        .find(|i| i.section == section && i.key == key)
        .map(|v| v.value.split_whitespace().collect())
        .unwrap_or_default();
    match ch {
        Change::Add { .. } => {
            ensure!(
                urls.is_empty() || key != "index-url",
                "Primary index already exists"
            );
            ensure!(!urls.contains(&url), "Duplicate endpoint");
            urls.push(url);
        }
        Change::SetUrl(_) => *urls.get_mut(idx).ok_or_else(|| anyhow!("Missing URL"))? = url,
        Change::Remove => {
            ensure!(idx < urls.len(), "Missing URL");
            urls.remove(idx);
        }
        _ => unreachable!(),
    }
    set_ini(
        data,
        section,
        key,
        (!urls.is_empty()).then(|| urls.join(" ")).as_deref(),
        true,
    )
}

fn dnf(data: &str, name: &str, url: &str, old: Option<&Entry>, ch: &Change) -> Result<String> {
    let header = format!("[{name}]");
    let mut offset = 0;
    let mut headers = Vec::new();
    for line in data.split_inclusive('\n') {
        if line.trim() == header {
            headers.push(offset..offset + line.len());
        }
        offset += line.len();
    }
    if matches!(ch, Change::Add { .. }) {
        ensure!(
            !name.contains('@') && headers.is_empty(),
            "Invalid or existing DNF repository id"
        );
        let data = set_ini(data, name, "name", Some(name), true)?;
        return set_ini(&data, name, "baseurl", Some(url), true);
    }
    ensure!(
        headers.len() == 1,
        "Missing or duplicate DNF repository section"
    );
    let old = old.ok_or_else(|| anyhow!("Missing repository"))?;
    if matches!(ch, Change::Toggle) {
        return set_ini(
            data,
            name,
            "enabled",
            Some(if old.enabled { "0" } else { "1" }),
            true,
        );
    }
    let items: Vec<_> = ini::items(data, true)
        .into_iter()
        .filter(|i| i.section == name)
        .collect();
    let urls: Vec<_> = items
        .iter()
        .filter(|i| matches!(i.key.as_str(), "baseurl" | "metalink" | "mirrorlist"))
        .flat_map(|item| {
            item.value
                .split_whitespace()
                .enumerate()
                .map(move |(i, v)| (item, i, v))
        })
        .collect();
    let matches: Vec<_> = urls
        .iter()
        .filter(|(_, _, v)| Entry::new(name, v).url == old.url)
        .collect();
    ensure!(
        matches.len() == 1,
        "URL must be unique within the DNF section"
    );
    if urls.len() == 1 && matches!(ch, Change::Remove) {
        let mut out = data.to_owned();
        for i in items.iter().rev() {
            out.replace_range(i.range.clone(), "");
        }
        out.replace_range(headers.remove(0), "");
        return Ok(out);
    }
    let (field, i, _) = matches[0];
    let mut values: Vec<_> = field.value.split_whitespace().collect();
    if matches!(ch, Change::Remove) {
        values.remove(*i);
    } else {
        values[*i] = url;
    }
    set_ini(
        data,
        name,
        &field.key,
        (!values.is_empty()).then(|| values.join(" ")).as_deref(),
        true,
    )
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_set(data: &str, section: &str, key: &str, val: Option<&str>) -> Result<String> {
    let doc = roxmltree::Document::parse(data).map_err(|_| anyhow!("Invalid NuGet XML"))?;
    let root = doc.root_element();
    ensure!(
        root.tag_name().name().eq_ignore_ascii_case("configuration"),
        "Expected NuGet configuration"
    );
    let sectors: Vec<_> = root
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(section))
        .collect();
    ensure!(sectors.len() <= 1, "Ambiguous NuGet section");
    let xml = val
        .map(|v| format!("<add key=\"{}\" value=\"{}\" />", esc(key), esc(v)))
        .unwrap_or_default();
    let mut out = data.to_owned();
    let parent = if let Some(&s) = sectors.first() {
        let entries: Vec<_> = s
            .children()
            .filter(|n| {
                n.has_tag_name("add")
                    && n.attribute("key")
                        .is_some_and(|k| k.eq_ignore_ascii_case(key))
            })
            .collect();
        ensure!(entries.len() <= 1, "Duplicate NuGet source");
        if let Some(n) = entries.first() {
            if let Some(v) = val {
                let a = n
                    .attribute_node("value")
                    .ok_or_else(|| anyhow!("Missing value attribute"))?;
                out.replace_range(a.range_value(), &esc(v).replace('\'', "&apos;"));
            } else {
                out.replace_range(n.range(), "");
            }
            return Ok(out);
        }
        s
    } else {
        root
    };
    if val.is_none() {
        return Ok(out);
    }
    let insert = if sectors.is_empty() {
        format!("\n  <{section}>\n    {xml}\n  </{section}>\n")
    } else {
        format!("\n    {xml}\n  ")
    };
    let range = parent.range();
    let local = &data[range.clone()];
    if let Some(start) = local.strip_suffix("/>") {
        out.replace_range(
            range,
            &format!("{start}>{insert}</{}>", parent.tag_name().name()),
        );
    } else {
        let idx = local
            .rfind("</")
            .ok_or_else(|| anyhow!("Missing XML close tag"))?;
        out.insert_str(range.start + idx, &insert);
    }
    Ok(out)
}

pub fn nuget_flag(s: &Source, rev: u64, name: &str, enabled: bool) -> Result<()> {
    storage::update(&s.path, Some(rev), false, |d| {
        xml_set(
            d,
            "disabledPackageSources",
            name,
            Some(if enabled { "false" } else { "true" }),
        )
    })?;
    Ok(())
}

fn nuget(data: &str, name: &str, url: &str, old: Option<&Entry>, ch: &Change) -> Result<String> {
    let data = if data.is_empty() {
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<configuration>\n</configuration>\n"
    } else {
        data
    };
    match ch {
        Change::Toggle => xml_set(
            data,
            "disabledPackageSources",
            name,
            Some(if old.unwrap().enabled {
                "true"
            } else {
                "false"
            }),
        ),
        Change::Remove => xml_set(
            &xml_set(
                &crate::nuget::remove_credential(data, name)?,
                "disabledPackageSources",
                name,
                None,
            )?,
            "packageSources",
            name,
            None,
        ),
        _ => xml_set(data, "packageSources", name, Some(url)),
    }
}

fn go(data: &str, name: &str, url: &str, ch: &Change) -> Result<String> {
    ensure!(
        !url.contains([',', '|']),
        "GOPROXY URLs cannot contain list separators"
    );
    let entries = ini::items(data, false);
    let value = entries
        .iter()
        .find(|p| p.key == "GOPROXY")
        .map(|p| p.value.as_str())
        .unwrap_or("https://proxy.golang.org,direct");
    let mut items: Vec<_> = value
        .split_inclusive([',', '|'])
        .map(|v| {
            (
                v.trim_end_matches([',', '|']).to_owned(),
                v.chars().last().filter(|c| matches!(c, ',' | '|')),
            )
        })
        .collect();
    if matches!(ch, Change::Add { .. }) {
        ensure!(
            !items
                .iter()
                .any(|(s, _)| s.trim_end_matches('/') == url.trim_end_matches('/')),
            "Proxy already exists"
        );
        if items
            .last()
            .is_some_and(|(s, _)| matches!(s.as_str(), "direct" | "off"))
        {
            let idx = items.len() - 1;
            items.insert(idx, (url.into(), Some(',')));
        } else {
            if let Some(last) = items.last_mut() {
                last.1 = Some(',');
            }
            items.push((url.into(), None));
        }
    } else {
        let idx = name
            .strip_prefix("proxy#")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < items.len())
            .ok_or_else(|| anyhow!("Missing proxy"))?;
        if matches!(ch, Change::Remove) {
            items.remove(idx);
            if let Some(last) = items.last_mut() {
                last.1 = None;
            }
        } else {
            items[idx].0 = url.into();
        }
    }
    let result: String = items
        .into_iter()
        .map(|(mut s, sep)| {
            if let Some(c) = sep {
                s.push(c);
            }
            s
        })
        .collect();
    // go env -w uses KEY=value with no spaces.
    let line = format!("GOPROXY={result}\n");
    let mut out = data.to_owned();
    if let Some(item) = entries.iter().find(|p| p.key == "GOPROXY") {
        out.replace_range(
            item.range.clone(),
            if result.is_empty() { "" } else { &line },
        );
    } else {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&line);
    }
    Ok(out)
}
