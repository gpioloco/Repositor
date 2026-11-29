mod app;
mod apt;
mod catalog;
mod check;
mod demo;
mod docker;
mod edit;
mod ini;
mod inventory;
mod login;
mod maven;
mod native_sources;
mod nuget;
mod readers;
mod sources;
mod storage;
mod ui;
mod wiki;
#[cfg(windows)]
mod windows;
mod windows_managers;
mod yaml;

#[cfg(test)]
mod edit_tests;

use anyhow::{Result, anyhow, bail, ensure};
use app::App;
use catalog::Context;
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyEventKind,
    },
    execute,
};
#[cfg(unix)]
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    flag,
};
use std::{
    env,
    io::{self, IsTerminal},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use storage::Store;

const USAGE: &str = "Repositor · package registry inventory

Usage: rrr [--demo] [--list] [--config PATH]

  --demo         Open temporary example configurations
  --list         Print the inventory and exit
  --config PATH  Use a specific Repositor settings file
  --version      Print the version
  --help         Show this help

The repositor command accepts the same options.
The interactive view opens when stdin and stdout are terminals.
Press ? inside the TUI for keyboard shortcuts.";

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
        ratatui::restore();
    }
}
fn open_editor(path: &std::path::Path) -> Result<()> {
    let line = env::var("VISUAL")
        .or_else(|_| env::var("EDITOR"))
        .unwrap_or_else(|_| if cfg!(windows) { "notepad.exe" } else { "vi" }.into());
    let args = if std::path::Path::new(&line).is_file() {
        vec![line]
    } else {
        shell_words::split(&line)
            .map_err(|_| anyhow!("Check the quoting in your editor command"))?
    };
    let (bin, args) = args
        .split_first()
        .ok_or_else(|| anyhow!("Editor command is empty"))?;
    let status = std::process::Command::new(bin)
        .args(args)
        .arg(path)
        .status()?;
    ensure!(status.success(), "Editor exited with {status}");
    Ok(())
}
fn interactive(mut app: App) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        flag::register(sig, Arc::clone(&stop))?;
    }
    let _restore = Restore;
    let mut terminal = ratatui::try_init()?;
    execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture)?;
    let plain = env::var_os("NO_COLOR").is_some();
    let mut dirty = true;
    while !app.quit && !stop.load(Ordering::Relaxed) {
        dirty |= app.update();
        if let Some(path) = app.editor.take() {
            execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture)?;
            ratatui::try_restore()?;
            let result = open_editor(&path);
            crossterm::terminal::enable_raw_mode()?;
            execute!(
                io::stdout(),
                crossterm::terminal::EnterAlternateScreen,
                EnableBracketedPaste,
                EnableMouseCapture
            )?;
            terminal.clear()?;
            app.refresh();
            app.error = result.is_err();
            app.status = result
                .map(|_| "Source reloaded".into())
                .unwrap_or_else(|e| e.to_string());
            dirty = true;
        }
        if dirty {
            terminal.draw(|f| {
                ui::draw(f, &app);
                if plain {
                    for cell in &mut f.buffer_mut().content {
                        cell.fg = ratatui::style::Color::Reset;
                        cell.bg = ratatui::style::Color::Reset;
                    }
                }
            })?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(125))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    let size = terminal.size()?;
                    if size.width < 32 || size.height < 10 {
                        if k.code == event::KeyCode::Char('q')
                            || (k.code == event::KeyCode::Char('c')
                                && k.modifiers.contains(event::KeyModifiers::CONTROL))
                        {
                            app.quit = true;
                        }
                    } else {
                        app.handle(k);
                    }
                    dirty = true;
                }
                Event::Paste(s) => {
                    app.paste(&s);
                    dirty = true;
                }
                Event::Mouse(m) => {
                    let size = terminal.size()?;
                    ui::mouse(&mut app, size.width, size.height, m);
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
    }
    Ok(())
}
pub fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mut demo = false;
    let mut list = false;
    let mut config = None;
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--demo") => demo = true,
            Some("--list") => list = true,
            Some("--config") => {
                config = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow!("--config needs a file path"))?,
                ))
            }
            _ => bail!("Unknown option. Use rrr --help"),
        }
    }
    ensure!(
        !demo || config.is_none(),
        "Demo mode uses an isolated settings file"
    );
    let fixture = if demo { Some(demo::create()?) } else { None };
    let ctx = match &fixture {
        Some((_, ctx)) => ctx.clone(),
        None => Context::system()?,
    };
    if list || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        for inv in inventory::scan(&ctx) {
            println!("{}  ({})", inv.manager.name, inv.remotes.len());
            for r in inv.remotes {
                println!(
                    "  {:11} {:24} {}{}",
                    r.scope,
                    r.entry.name,
                    r.entry.url,
                    if r.entry.enabled { "" } else { " [disabled]" }
                );
            }
            for n in inv.notices {
                println!("  Scan note   {}", inventory::clean(&n));
            }
        }
        return Ok(());
    }
    let explicit = config.or_else(|| {
        ctx.var("REPOSITOR_CONFIG")
            .or_else(|| ctx.var("PROJECTQ_CONFIG"))
            .map(PathBuf::from)
    });
    let path = match explicit {
        Some(path) => ctx.cwd.join(path),
        None => storage::default_settings_path(&ctx.xdg)?,
    };
    let app = App::new(ctx, Store::open(path)?);
    interactive(app)
}
