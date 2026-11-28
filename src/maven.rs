use crate::{
    edit::{Change, esc, simple_name},
    inventory::{Entry, public_url},
    sources::Source,
    storage,
};
use anyhow::{Result, anyhow, ensure};
use roxmltree::{Document, Node};

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|v| v.has_tag_name(name))
}
fn repository(n: Node<'_, '_>) -> bool {
    let parent = n.parent_element().map(|p| p.tag_name().name());
    matches!(
        (n.tag_name().name(), parent),
        (
            "repository",
            Some("repositories" | "distributionManagement")
        ) | ("snapshotRepository", Some("distributionManagement"))
            | ("pluginRepository", Some("pluginRepositories"))
            | ("mirror", Some("mirrors"))
    )
}
pub fn rows(data: &str) -> Result<Vec<Entry>> {
    let doc = Document::parse(data).map_err(|_| anyhow!("Invalid Maven XML"))?;
    Ok(doc
        .descendants()
        .filter(|n| n.is_element() && repository(*n))
        .filter_map(|n| {
            let url = child(n, "url")?.text()?.trim();
            let id = child(n, "id")
                .and_then(|v| v.text())
                .unwrap_or("Repository")
                .trim();
            let mut e = Entry::new(id, url);
            e.key = n.range().start.to_string();
            e.editable = true;
            Some(e)
        })
        .collect())
}
fn add(data: &str, name: &str, url: &str, mirror: Option<&str>) -> Result<String> {
    ensure!(simple_name(name), "Enter a repository id");
    public_url(url)?;
    let data = if data.is_empty() && mirror.is_some() {
        "<settings>\n</settings>\n"
    } else {
        data
    };
    let doc = Document::parse(data)
        .map_err(|_| anyhow!("Open an existing Maven POM or a settings file"))?;
    let root = doc.root_element();
    let (group, elem, kind) = if mirror.is_some() {
        ("mirrors", "mirror", "settings")
    } else {
        ("repositories", "repository", "project")
    };
    ensure!(
        root.has_tag_name(kind),
        "Unexpected Maven root element for this repository type"
    );
    let parent = child(root, group);
    if let Some(p) = parent {
        ensure!(
            !p.children()
                .filter(|n| n.has_tag_name(elem))
                .any(|n| child(n, "id")
                    .and_then(|v| v.text())
                    .is_some_and(|s| s.trim() == name)),
            "Maven id already exists in this section"
        );
    }
    let node = parent.unwrap_or(root);
    let prefix = node
        .tag_name()
        .namespace()
        .and_then(|s| node.lookup_prefix(s))
        .map(|p| format!("{p}:"))
        .unwrap_or_default();
    let tag = |name: &str, text: &str| format!("<{prefix}{name}>{text}</{prefix}{name}>");
    let mut fields = tag("id", &esc(name)) + &tag("url", &esc(url));
    if let Some(pattern) = mirror {
        ensure!(
            !pattern.is_empty()
                && !pattern.chars().any(char::is_whitespace)
                && !pattern.split(',').any(|p| p.is_empty() || p == name),
            "Enter mirrorOf ids or patterns, e.g. central or external:*"
        );
        fields += &tag("mirrorOf", &esc(pattern));
    }
    let item = format!("\n    {}\n  ", tag(elem, &fields));
    let xml = if parent.is_some() {
        item
    } else {
        format!("\n  {}\n", tag(group, &item))
    };
    let mut out = data.to_owned();
    crate::nuget::append_child(
        &mut out,
        node.range(),
        &format!("{prefix}{}", node.tag_name().name()),
        &xml,
    )?;
    Ok(out)
}
pub fn add_mirror(
    s: &Source,
    rev: Option<u64>,
    name: &str,
    url: &str,
    mirror_of: &str,
) -> Result<()> {
    storage::update(&s.path, rev, false, |data| {
        add(data, name, url, Some(mirror_of))
    })?;
    Ok(())
}
pub fn change(data: &str, key: &str, url: &str, ch: &Change) -> Result<String> {
    if matches!(ch, Change::Add { .. }) {
        return add(data, key, url, None);
    }
    let doc = Document::parse(data).map_err(|_| anyhow!("Invalid Maven XML"))?;
    let pos = key.parse::<usize>()?;
    let n = doc
        .descendants()
        .find(|n| n.is_element() && n.range().start == pos && repository(*n))
        .ok_or_else(|| anyhow!("Maven repository changed"))?;
    let mut out = data.to_owned();
    if matches!(ch, Change::Remove) {
        out.replace_range(n.range(), "");
    } else {
        let texts: Vec<_> = child(n, "url")
            .ok_or_else(|| anyhow!("Missing Maven URL"))?
            .children()
            .filter(|v| v.is_text())
            .collect();
        ensure!(
            texts.len() == 1,
            "Open the source file to edit this URL expression"
        );
        out.replace_range(texts[0].range(), &esc(url));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirror_updates_preserve_namespace_server_credentials_and_other_policies() -> Result<()> {
        let config = "<m:settings xmlns:m='http://maven.apache.org/SETTINGS/1.0.0'><m:mirrors/><m:servers><m:server><m:id>ci</m:id></m:server></m:servers></m:settings>";
        let with = add(
            config,
            "ci",
            "https://one.example",
            Some("central,!private"),
        )?;
        let e = rows(&with)?.remove(0);
        let edited = change(
            &with,
            &e.key,
            "https://two.example",
            &Change::SetUrl("https://two.example".into()),
        )?;
        let doc = Document::parse(&edited)?;
        let m = doc
            .descendants()
            .find(|n| n.has_tag_name("mirror"))
            .unwrap();
        assert_eq!(
            m.tag_name().namespace(),
            doc.root_element().tag_name().namespace()
        );
        assert_eq!(
            child(m, "mirrorOf").unwrap().text(),
            Some("central,!private")
        );
        let removed = change(&edited, &e.key, "", &Change::Remove)?;
        assert!(removed.contains("<m:server><m:id>ci</m:id>"));
        assert!(rows(&removed)?.is_empty());
        Ok(())
    }
}
