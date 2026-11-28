use crate::{
    inventory::{Remote, read, revision},
    sources::Source,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_URL: &str = "https://api.nuget.org/v3/index.json";

pub fn folder(value: &str) -> Option<PathBuf> {
    let raw = value.trim();
    if raw.is_empty()
        || raw.chars().any(char::is_control)
        || raw.contains(['%', '$', '{', '}']) && !raw.starts_with("file:")
    {
        return None;
    }
    if raw.starts_with("file:") {
        let u = url::Url::parse(raw).ok()?;
        if !u.username().is_empty()
            || u.password().is_some()
            || u.query().is_some()
            || u.fragment().is_some()
        {
            return None;
        }
        return u.to_file_path().ok();
    }
    #[cfg(windows)]
    if raw.starts_with(r"\\.\") || raw.starts_with(r"\\?\") {
        return None;
    }
    let path = Path::new(raw);
    if path.is_absolute() || (!raw.contains([':', '?', '#']) && !raw.starts_with('-')) {
        return Some(path.into());
    }
    None
}

pub fn validate_source(raw: &str) -> anyhow::Result<()> {
    if folder(raw).is_none() {
        crate::inventory::public_url(raw)?;
    }
    Ok(())
}

pub fn entry(name: &str, raw: &str) -> crate::inventory::Entry {
    let mut e = crate::inventory::Entry::new(name, raw);
    if folder(raw).is_some() {
        e.url = crate::inventory::clean(raw);
    }
    e
}

pub fn selected_folder(
    c: &crate::catalog::Context,
    k: crate::catalog::Kind,
    r: &Remote,
) -> Option<PathBuf> {
    if k != crate::catalog::Kind::Nuget || r.entry.protected {
        return None;
    }
    let path = folder(&r.entry.url)?;
    Some(
        r.source
            .as_ref()
            .and_then(|s| s.path.parent())
            .unwrap_or(&c.cwd)
            .join(path),
    )
}
pub const INITIAL_USER_CONFIG: &str = "<configuration>\n  <packageSources>\n    <add key=\"nuget.org\" value=\"https://api.nuget.org/v3/index.json\" protocolVersion=\"3\" />\n  </packageSources>\n</configuration>\n";

// Resolve clear and disable directives in config order while retaining every definition
// in the inventory. The alternate Mono user file belongs to a separate client.
pub fn layer(sources: &[Source], rows: &mut [Remote]) {
    let mut files: Vec<_> = sources
        .iter()
        .filter(|s| s.path.is_file() && s.scope != "Mono user")
        .collect();
    files.sort_by_key(|s| {
        (
            match s.scope {
                "System" => 0,
                "User" => 1,
                _ => 2,
            },
            s.path.components().count(),
        )
    });
    let mut effective = HashMap::<String, usize>::new();
    if let Some(i) = rows.iter().position(|r| r.scope == "Built-in") {
        effective.insert("nuget.org".into(), i);
    }
    let mut flags = HashMap::<String, (bool, usize, u64)>::new();
    let mut cleared = None;
    for (rank, s) in files.iter().enumerate() {
        let Ok(Some(data)) = read(&s.path) else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&data) else {
            continue;
        };
        for section in doc.root_element().children().filter(|n| n.is_element()) {
            let group = section.tag_name().name();
            if !group.eq_ignore_ascii_case("packageSources")
                && !group.eq_ignore_ascii_case("disabledPackageSources")
            {
                continue;
            }
            let definitions = group.eq_ignore_ascii_case("packageSources");
            for entry in section.children().filter(|n| n.is_element()) {
                if entry.has_tag_name("clear") {
                    if definitions {
                        for (_, i) in effective.drain() {
                            inactive(&mut rows[i], "Cleared", s);
                        }
                    } else {
                        flags.clear();
                        cleared = Some((false, rank, revision(&data)));
                    }
                    continue;
                }
                let (Some(name), Some(value)) = (entry.attribute("key"), entry.attribute("value"))
                else {
                    continue;
                };
                if !entry.has_tag_name("add") {
                    continue;
                }
                let k = name.to_ascii_lowercase();
                if definitions {
                    if let Some(i) = rows.iter().position(|r| {
                        r.entry.key == name
                            && r.source
                                .as_ref()
                                .is_some_and(|origin| origin.path == s.path)
                    }) && let Some(prior) = effective.insert(k, i)
                        && prior != i
                    {
                        inactive(&mut rows[prior], "Overridden", s);
                    }
                } else {
                    flags.insert(
                        k,
                        (value.eq_ignore_ascii_case("true"), rank, revision(&data)),
                    );
                }
            }
        }
    }
    for (key, i) in effective {
        let r = &mut rows[i];
        r.entry.enabled = true;
        if let Some((disabled, rank, rev)) = flags.get(&key).copied().or(cleared) {
            r.entry.enabled = !disabled;
            if let Some(origin) = &r.source
                && origin.path != files[rank].path
            {
                r.annotation = Some(format!("Enabled flag from {}", files[rank].path.display()));
                if files
                    .iter()
                    .position(|s| s.path == origin.path)
                    .is_some_and(|i| i < rank)
                {
                    r.toggle_target = Some((files[rank].clone(), rev));
                }
            }
        }
    }
}
fn inactive(r: &mut Remote, reason: &str, s: &Source) {
    r.entry.enabled = false;
    r.entry.toggle = false;
    r.annotation = Some(format!("{reason} by {}", s.path.display()));
}

fn encoded_name(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.char_indices() {
        let escape = c == '_'
            && name
                .get(i + 1..i + 2)
                .is_some_and(|v| v.eq_ignore_ascii_case("x"))
            && name
                .get(i + 2..i + 6)
                .is_some_and(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
            && name.get(i + 6..i + 7) == Some("_");
        if !escape
            && (c.is_alphabetic()
                || c == '_'
                || (i != 0 && (c.is_ascii_digit() || matches!(c, '.' | '-'))))
        {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("_x{unit:04X}_"));
            }
        }
    }
    out
}
pub fn defines_credential_layer(data: &str, name: &str) -> anyhow::Result<bool> {
    let xml =
        roxmltree::Document::parse(data).map_err(|_| anyhow::anyhow!("Invalid NuGet config"))?;
    let encoded = encoded_name(name);
    Ok(xml.descendants().any(|n| {
        (n.has_tag_name("clear") || n.tag_name().name().eq_ignore_ascii_case(&encoded))
            && n.parent_element().is_some_and(|p| {
                p.tag_name()
                    .name()
                    .eq_ignore_ascii_case("packageSourceCredentials")
            })
    }))
}
pub fn remove_credential(data: &str, name: &str) -> anyhow::Result<String> {
    let xml =
        roxmltree::Document::parse(data).map_err(|_| anyhow::anyhow!("Invalid NuGet config"))?;
    let encoded = encoded_name(name);
    let mut out = data.to_owned();
    let nodes: Vec<_> = xml
        .root_element()
        .children()
        .filter(|n| {
            n.tag_name()
                .name()
                .eq_ignore_ascii_case("packageSourceCredentials")
        })
        .flat_map(|p| p.children())
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(&encoded))
        .collect();
    for n in nodes.into_iter().rev() {
        out.replace_range(n.range(), "");
    }
    Ok(out)
}
pub fn append_child(
    out: &mut String,
    range: std::ops::Range<usize>,
    name: &str,
    xml: &str,
) -> anyhow::Result<()> {
    let section = &out[range.clone()];
    if let Some(start) = section.strip_suffix("/>") {
        out.replace_range(range, &format!("{start}>{xml}</{name}>"));
    } else {
        let at = section
            .rfind("</")
            .ok_or_else(|| anyhow::anyhow!("Invalid closing tag"))?;
        out.insert_str(range.start + at, xml);
    }
    Ok(())
}
pub fn credential(data: &str, name: &str, user: &str, password: &str) -> anyhow::Result<String> {
    use crate::edit::esc;
    use anyhow::{anyhow, ensure};
    let name = encoded_name(name);
    ensure!(!name.is_empty(), "Empty feed name");
    let data = if data.is_empty() {
        "<configuration>\n</configuration>\n"
    } else {
        data
    };
    let doc =
        roxmltree::Document::parse(data).map_err(|_| anyhow!("Invalid NuGet configuration"))?;
    let root = doc.root_element();
    ensure!(
        root.has_tag_name("configuration"),
        "Expected NuGet configuration"
    );
    #[cfg(windows)]
    let (key, value) = ("Password", crate::windows::protect_nuget(password)?);
    #[cfg(not(windows))]
    let (key, value) = ("ClearTextPassword", password.to_owned());
    let additions = format!(
        "\n      <add key=\"Username\" value=\"{}\" />\n      <add key=\"{key}\" value=\"{}\" />\n    ",
        esc(user),
        esc(&value)
    );
    let sections: Vec<_> = root
        .children()
        .filter(|n| {
            n.tag_name()
                .name()
                .eq_ignore_ascii_case("packageSourceCredentials")
        })
        .collect();
    ensure!(sections.len() <= 1, "Duplicate credential sections");
    let mut out = data.to_owned();
    if let Some(section) = sections.first() {
        let feeds: Vec<_> = section
            .children()
            .filter(|n| n.tag_name().name().eq_ignore_ascii_case(&name))
            .collect();
        ensure!(feeds.len() <= 1, "Duplicate credential name");
        if let Some(feed) = feeds.first() {
            append_child(&mut out, feed.range(), feed.tag_name().name(), &additions)?;
            for node in feed.children().rev().filter(|n| {
                n.has_tag_name("add")
                    && n.attribute("key").is_some_and(|k| {
                        ["Username", "Password", "ClearTextPassword"]
                            .iter()
                            .any(|s| k.eq_ignore_ascii_case(s))
                    })
            }) {
                out.replace_range(node.range(), "");
            }
        } else {
            append_child(
                &mut out,
                section.range(),
                section.tag_name().name(),
                &format!("\n    <{name}>{additions}</{name}>\n  "),
            )?;
        }
    } else {
        append_child(
            &mut out,
            root.range(),
            root.tag_name().name(),
            &format!(
                "\n  <packageSourceCredentials>\n    <{name}>{additions}</{name}>\n  </packageSourceCredentials>\n"
            ),
        )?;
    }
    roxmltree::Document::parse(&out).map_err(|_| anyhow!("Cannot encode this NuGet credential"))?;
    Ok(out)
}
