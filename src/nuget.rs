use crate::{
    inventory::{Remote, read, revision},
    sources::Source,
};
use std::collections::HashMap;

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
