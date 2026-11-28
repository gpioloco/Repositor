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
            Kind::Maven,
            Format::Maven,
            "team",
            "<project xmlns='http://maven.apache.org/POM/4.0.0'><modelVersion>4.0.0</modelVersion><repositories><repository><id>other</id><url>https://other.example/</url></repository></repositories></project>",
            false,
        ),
        (
            Kind::Dnf,
            Format::Dnf,
            "staging",
            "[other]\nname=Other\nbaseurl=https://other.example/\ngpgcheck=1\n",
            true,
        ),
        (
            Kind::Apt,
            Format::AptList,
            "stable main",
            "deb [signed-by=/etc/vendor.gpg] https://other.example/ stable main\n",
            true,
        ),
        (
            Kind::Apt,
            Format::Deb822,
            "stable main",
            "Types: deb\nURIs: https://other.example/\nSuites: stable\nComponents: main\nSigned-By: /etc/vendor.gpg\n",
            true,
        ),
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
    let data = exercise(
        Kind::Nuget,
        Format::Nuget,
        "team",
        r#"<configuration>
<packageSourceCredentials><team><add key="Username" value="old"/></team><other><add key="Username" value="keep"/></other></packageSourceCredentials>
<packageSourceMapping><packageSource key="team"><package pattern="Example.*"/></packageSource></packageSourceMapping></configuration>"#,
        true,
    )?;
    assert!(!data.contains("value=\"old\""));
    assert!(data.contains("value=\"keep\"") && data.contains("Example.*"));
    Ok(())
}

#[test]
fn dnf_removes_only_selected_mirror_in_a_multi_url_section() -> Result<()> {
    let (_d, c) = crate::demo::create()?;
    let s = Source {
        path: c.cwd.join("vendor.repo"),
        format: Format::Dnf,
        scope: "System",
    };
    let data = "[vendor]\nbaseurl=https://one.example/\n        https://two.example/\ngpgcheck=1\n[neighbor]\nbaseurl=https://other.example/\n";
    fs::write(&s.path, data)?;
    let entries = readers::parse(&c, Kind::Dnf, &s, data)?;
    apply(
        &c,
        Kind::Dnf,
        &s,
        Some(revision(data)),
        Some(&entries[1]),
        &Change::Remove,
    )?;
    let updated = fs::read_to_string(&s.path)?;
    assert!(!updated.contains("two.example"));
    assert!(
        updated.contains("https://one.example/")
            && updated.contains("gpgcheck=1")
            && updated.contains("[neighbor]")
    );
    Ok(())
}

#[test]
fn nuget_folder_feed_is_relative_to_its_config_and_uses_filesystem_access() -> Result<()> {
    let (_d, mut c) = crate::demo::create()?;
    let s = Source {
        path: c.cwd.join("NuGet.Config"),
        format: Format::Nuget,
        scope: "Project",
    };
    let path = "./Package cache";
    apply(
        &c,
        Kind::Nuget,
        &s,
        None,
        None,
        &Change::Add {
            name: "Offline".into(),
            url: path.into(),
        },
    )?;
    fs::create_dir(c.cwd.join("Package cache"))?;
    let records = crate::inventory::scan(&c);
    let r = records
        .iter()
        .find(|i| i.manager.kind == Kind::Nuget)
        .unwrap()
        .remotes
        .iter()
        .find(|r| r.entry.name == "Offline")
        .unwrap();
    c.demo = false;
    assert!(
        crate::check::run(&c, Kind::Nuget, r, crate::check::Method::Reach, "")?
            .contains("readable")
    );
    fs::remove_dir(c.cwd.join("Package cache"))?;
    assert!(crate::check::run(&c, Kind::Nuget, r, crate::check::Method::Reach, "").is_err());
    assert!(crate::nuget::folder("https://feed.example/index.json").is_none());
    #[cfg(windows)]
    {
        assert_eq!(
            crate::nuget::folder(r"\\fileserver\nuget").unwrap(),
            std::path::Path::new(r"\\fileserver\nuget")
        );
        assert!(crate::nuget::folder(r"\\.\pipe\test").is_none());
    }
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
    assert!(!i.remotes.iter().any(|r| r.entry.name == "nuget.org"));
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

#[test]
fn windows_managers_preserve_native_configuration() -> Result<()> {
    let (_tmp, mut c) = crate::demo::create()?;
    c.windows = true;
    let proj = c.cwd.join("vcpkg-configuration.json");
    let choco = c.etc.join("chocolatey/config/chocolatey.config");
    fs::create_dir_all(choco.parent().unwrap())?;
    fs::write(
        &choco,
        "<chocolatey><sources><source id='work' value='https://choco.example/' priority='1'/></sources></chocolatey>",
    )?;
    let source = Source {
        format: Format::Vcpkg,
        path: proj.clone(),
        scope: "Project",
    };
    crate::windows_managers::add_vcpkg(
        &source,
        None,
        "widget*",
        "https://git.example/vcpkg",
        "0123456789012345678901234567890123456789",
    )?;
    let rows = crate::inventory::scan(&c);
    let reg = &rows
        .iter()
        .find(|i| i.manager.kind == Kind::Vcpkg)
        .unwrap()
        .remotes[0];
    assert_eq!(reg.entry.name, "widget*");
    apply(
        &c,
        Kind::Vcpkg,
        &source,
        Some(reg.rev),
        Some(&reg.entry),
        &Change::SetUrl("https://new.example/git".into()),
    )?;
    assert!(fs::read_to_string(&proj)?.contains("widget*"));
    let repo = &rows
        .iter()
        .find(|i| i.manager.kind == Kind::Chocolatey)
        .unwrap()
        .remotes[0];
    apply(
        &c,
        Kind::Chocolatey,
        repo.source.as_ref().unwrap(),
        Some(repo.rev),
        Some(&repo.entry),
        &Change::Toggle,
    )?;
    let text = fs::read_to_string(choco)?;
    assert!(text.contains("priority='1'") && text.contains("disabled=\"true\""));
    for (k, path) in [
        (Kind::Nuget, c.xdg.join("NuGet/NuGet.Config")),
        (Kind::Pip, c.xdg.join("pip/pip.ini")),
        (Kind::Docker, c.home.join(".docker/daemon.json")),
    ] {
        assert!(
            crate::sources::sources(&c, k)
                .iter()
                .any(|s| s.path == path)
        );
    }
    Ok(())
}
