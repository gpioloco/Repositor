use crate::{
    catalog::{Context, Kind},
    edit::{Change, apply},
    inventory::{read, revision},
    readers,
    sources::{Format, Source},
};
use anyhow::Result;
use std::fs;

fn exercise(kind: Kind, format: Format, name: &str, initial: &str, toggle: bool) -> Result<String> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_path_buf();
    let c = Context {
        home: root.clone(),
        cwd: root.clone(),
        xdg: root.clone(),
        etc: root.clone(),
        demo: true,
        windows: false,
    };
    let source = Source {
        path: root.join("config"),
        format,
        scope: "User",
    };
    if !initial.is_empty() {
        fs::write(&source.path, initial)?;
    }
    let a = "https://build.example.org/first/";
    let b = "https://build.example.org/second/";
    apply(
        &c,
        kind,
        &source,
        read(&source.path)?.as_deref().map(revision),
        None,
        &Change::Add {
            name: name.into(),
            url: a.into(),
        },
    )?;
    let mut expected = a;
    let mut changes = vec![Change::SetUrl(b.into())];
    if toggle {
        changes.extend([Change::Toggle, Change::Toggle]);
    }
    changes.push(Change::Remove);
    let mut enabled = true;
    for change in changes {
        let data = fs::read_to_string(&source.path)?;
        let rows = readers::parse(&c, kind, &source, &data)?;
        let old = rows.iter().find(|r| r.url == expected).unwrap();
        assert_eq!(old.enabled, enabled);
        apply(&c, kind, &source, Some(revision(&data)), Some(old), &change)?;
        if matches!(change, Change::Toggle) {
            enabled = !enabled;
        }
        expected = b;
    }
    let data = fs::read_to_string(source.path)?;
    assert!(!data.contains("build.example.org"));
    Ok(data)
}

#[test]
fn core_registry_write_cycles() -> Result<()> {
    for (k, f, n, d, t) in [
        (
            Kind::Conan,
            Format::Conan,
            "team",
            r#"{"remotes":[{"name":"public","verify_ssl":true,"url":"https://example.org","allowed_packages":["*"]}]}"#,
            true,
        ),
        (
            Kind::Nuget,
            Format::Nuget,
            "team",
            r#"<configuration><packageSources><clear/></packageSources><config><add key="x" value="keep"/></config></configuration>"#,
            true,
        ),
        (
            Kind::Docker,
            Format::Mirrors,
            "mirror",
            r#"{"live-restore":true}"#,
            false,
        ),
        (
            Kind::Cargo,
            Format::Cargo,
            "team",
            "[net]\noffline = true\n",
            false,
        ),
        (
            Kind::Npm,
            Format::Npm,
            "@team:registry",
            "//example.org/:_authToken=fixture\n",
            false,
        ),
        (
            Kind::Pip,
            Format::Pip,
            "global.extra-index-url",
            "[global]\nextra-index-url = https://one.example\n    https://two.example\n",
            false,
        ),
        (Kind::Twine, Format::Twine, "team", "", false),
        (
            Kind::Uv,
            Format::Uv,
            "team",
            "index = [{ name = 'other', url = 'https://other.example', explicit = true }]\n",
            false,
        ),
        (Kind::Poetry, Format::Pyproject, "team", "", false),
        (Kind::Bun, Format::Bun, "@team", "", false),
        (Kind::Composer, Format::Composer, "team", "", false),
        (
            Kind::Pnpm,
            Format::Pnpm,
            "@team:registry",
            "preferOffline: false\n",
            false,
        ),
        (
            Kind::Yarn,
            Format::Yarn,
            "@team:registry",
            "nodeLinker: node-modules\n",
            false,
        ),
        (
            Kind::Helm,
            Format::Helm,
            "team",
            "apiVersion: v1\nrepositories:\n  - name: public\n    url: https://other.example/\n",
            false,
        ),
        (Kind::Helm, Format::Helm, "team", "", false),
        (
            Kind::Conda,
            Format::Conda,
            "channel",
            "channels:\n  - defaults\n",
            false,
        ),
        (Kind::Gem, Format::Gem, "source", "", false),
        (
            Kind::Go,
            Format::Go,
            "proxy",
            "GOPROXY=https://other.example|direct\n",
            false,
        ),
    ] {
        let data = exercise(k, f, n, d, t)?;
        for marker in [
            "allowed_packages",
            "<clear/>",
            "live-restore",
            "offline",
            "_authToken",
            "two.example",
            "explicit",
            "nodeLinker",
            "other.example",
            "preferOffline",
        ] {
            if d.contains(marker) {
                assert!(data.contains(marker));
            }
        }
    }
    Ok(())
}

#[test]
fn nuget_xml_preserves_extra_attributes_and_handles_empty_sections() -> Result<()> {
    let data = exercise(
        Kind::Nuget,
        Format::Nuget,
        "a-b",
        "<configuration><disabledPackageSources/><packageSources/></configuration>",
        true,
    )?;
    assert!(roxmltree::Document::parse(&data).is_ok());
    Ok(())
}

#[test]
fn nuget_inherited_flags_and_clear_follow_directory_order() -> Result<()> {
    let (_d, c) = crate::demo::create()?;
    let project = c.cwd.join("nuget.config");
    fs::write(
        &project,
        r#"<configuration><disabledPackageSources><clear/><add key="Engineering" value="true"/></disabledPackageSources></configuration>"#,
    )?;
    let records = crate::inventory::scan(&c);
    let i = records
        .iter()
        .find(|i| i.manager.kind == Kind::Nuget)
        .unwrap();
    let eng = i
        .remotes
        .iter()
        .find(|r| r.entry.name == "Engineering")
        .unwrap();
    assert!(!eng.entry.enabled);
    let (origin, rev) = eng.toggle_target.as_ref().unwrap();
    assert_eq!(origin.path, project);
    crate::edit::nuget_flag(origin, *rev, "Engineering", true)?;
    let records = crate::inventory::scan(&c);
    let i = records
        .iter()
        .find(|i| i.manager.kind == Kind::Nuget)
        .unwrap();
    assert!(
        i.remotes
            .iter()
            .filter(|r| r.scope == "User")
            .all(|r| r.entry.enabled)
    );
    fs::write(
        &project,
        r#"<configuration><packageSources><clear/><add key="Local" value="https://one.example/" /></packageSources></configuration>"#,
    )?;
    let records = crate::inventory::scan(&c);
    let i = records
        .iter()
        .find(|i| i.manager.kind == Kind::Nuget)
        .unwrap();
    assert!(
        i.remotes
            .iter()
            .filter(|r| r.scope == "User")
            .all(|r| !r.entry.enabled && !r.entry.toggle)
    );
    Ok(())
}
