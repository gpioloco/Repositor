use crate::catalog::Context;
use anyhow::Result;
use std::fs;
pub fn create() -> Result<(tempfile::TempDir, Context)> {
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let cwd = home.join("work/telemetry");
    let c = Context {
        xdg: home.join(if cfg!(windows) {
            "AppData/Roaming"
        } else {
            ".config"
        }),
        etc: dir.path().join("etc"),
        home: home.clone(),
        cwd: cwd.clone(),
        demo: true,
        windows: cfg!(windows),
    };
    fs::create_dir_all(&cwd)?;
    for (path, body) in [
        (
            home.join(".cargo/config.toml"),
            "[registries.workbench]\nindex = 'sparse+https://packages.example.net/cargo/'\n",
        ),
        (
            home.join(".conan2/remotes.json"),
            r#"{"remotes":[{"name":"conancenter","url":"https://center2.conan.io","verify_ssl":true},{"name":"engineering","url":"https://packages.example.net/conan/stable","verify_ssl":true},{"name":"nightly","url":"https://packages.example.net/conan/nightly","verify_ssl":true,"disabled":true}]}"#,
        ),
        (
            c.xdg.join(if c.windows {
                "pip/pip.ini"
            } else {
                "pip/pip.conf"
            }),
            "[global]\nextra-index-url = https://packages.example.net/python/simple/\n",
        ),
        (
            c.xdg.join("uv/uv.toml"),
            "[[index]]\nname='engineering'\nurl='https://packages.example.net/python/simple/'\n",
        ),
        (
            home.join(".npmrc"),
            "@engineering:registry=https://packages.example.net/npm/\n",
        ),
        (
            home.join(".docker/config.json"),
            r#"{"auths":{"ghcr.io":{},"https://index.docker.io/v1/":{}}}"#,
        ),
        (
            if c.windows {
                home.join(".docker/daemon.json")
            } else {
                c.xdg.join("docker/daemon.json")
            },
            r#"{"registry-mirrors":["https://mirror.example.net"]}"#,
        ),
        (
            if c.windows {
                c.xdg.join("NuGet/NuGet.Config")
            } else {
                home.join(".nuget/NuGet/NuGet.Config")
            },
            r#"<configuration><packageSources><add key="Engineering" value="https://packages.example.net/nuget/v3/index.json"/><add key="Nightly" value="https://nightly.example.net/nuget/index.json"/></packageSources><disabledPackageSources><add key="Nightly" value="true"/></disabledPackageSources></configuration>"#,
        ),
        (
            c.xdg.join("helm/repositories.yaml"),
            "repositories:\n  - name: platform\n    url: https://charts.example.net/platform/\n",
        ),
        (
            home.join(".m2/settings.xml"),
            "<settings><mirrors><mirror><id>engineering</id><url>https://packages.example.net/maven/</url></mirror></mirrors></settings>",
        ),
    ] {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, body)?;
    }
    Ok((dir, c))
}
