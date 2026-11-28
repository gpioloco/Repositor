use crate::{
    app::{App, Dialog, Page},
    inventory::clean,
};
use ratatui::{
    Frame,
    layout::{Constraint as C, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const BG: Color = Color::Rgb(18, 25, 27);
pub const FG: Color = Color::Rgb(229, 234, 229);
pub const MUTED: Color = Color::Rgb(162, 178, 176);
pub const ACCENT: Color = Color::Rgb(143, 222, 185);
const EDGE: Color = Color::Rgb(72, 90, 89);
const SELECT: Color = Color::Rgb(39, 67, 59);
const ALERT: Color = Color::Rgb(248, 183, 127);

fn ink(c: Color) -> Style {
    Style::default().fg(c)
}
fn bold(c: Color) -> Style {
    ink(c).add_modifier(Modifier::BOLD)
}
fn line(f: &mut Frame, a: Rect, text: impl Into<String>, style: Style) {
    f.render_widget(Paragraph::new(clean(&text.into())).style(style), a);
}
fn cut(s: &str, max: usize) -> String {
    let s = clean(s);
    if s.width() <= max {
        return s;
    }
    if max == 0 {
        return String::new();
    }
    let mut width = 0;
    let mut v = String::new();
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if width + w >= max {
            break;
        }
        v.push(c);
        width += w;
    }
    v.push('…');
    v
}
fn heading(f: &mut Frame, a: Rect, title: &str, aside: &str) {
    let n = (aside.width() as u16).min(a.width / 2);
    let [left, right] = Layout::horizontal([C::Fill(1), C::Length(n)]).areas(a);
    line(f, left, title, bold(FG));
    line(f, right, aside, ink(MUTED));
}
fn list(f: &mut Frame, area: Rect, items: Vec<Line<'static>>, selected: usize) {
    let mut st = ListState::default().with_selected(Some(selected));
    let rows = items.into_iter().map(ListItem::new);
    let widget = List::new(rows)
        .style(ink(FG))
        .highlight_symbol("› ")
        .highlight_style(bold(ACCENT).bg(SELECT));
    f.render_stateful_widget(widget, area, &mut st);
}
fn wrapped(f: &mut Frame, area: Rect, text: String, style: Style) {
    let lines: Vec<_> = text.lines().map(|s| Line::raw(clean(s))).collect();
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .style(style),
        area,
    );
}
fn visible_keys<'a>(keys: &'a [(&'a str, &'a str)], width: u16) -> Vec<(usize, &'a str, &'a str)> {
    let mut out = vec![];
    let mut used = 0;
    for &(k, v) in keys {
        let more = k.width() + v.width() + 3;
        if used + more > usize::from(width) && !out.is_empty() {
            continue;
        }
        out.push((used, k, v));
        used += more;
    }
    out
}
fn keybar(keys: &[(&str, &str)], width: u16) -> Line<'static> {
    let spans = visible_keys(keys, width)
        .into_iter()
        .flat_map(|(_, k, v)| {
            [
                Span::styled(k.to_owned(), bold(ACCENT)),
                Span::styled(format!(" {v}  "), ink(MUTED)),
            ]
        })
        .collect::<Vec<_>>();
    Line::from(spans)
}
pub fn mouse(app: &mut App, width: u16, height: u16, ev: crossterm::event::MouseEvent) {
    use crossterm::event::{
        KeyCode as K, KeyEvent, KeyModifiers, MouseButton, MouseEventKind as M,
    };
    if width < 32 || height < 10 {
        return;
    }
    let left = if width >= 70 { 3 } else { 1 };
    let bottom = height - if height >= 18 { 2 } else { 1 };
    let mut modifiers = KeyModifiers::NONE;
    let key = match ev.kind {
        M::ScrollDown => K::Down,
        M::ScrollUp => K::Up,
        M::Down(MouseButton::Left) if ev.row == bottom && ev.column >= left => {
            let keys = keys(app);
            let pos = (ev.column - left) as usize;
            let Some((_, label, _)) = visible_keys(&keys, width - 2 * left)
                .into_iter()
                .find(|(x, k, v)| pos >= *x && pos < *x + k.width() + v.width() + 2)
            else {
                return;
            };
            match label {
                "Enter" => K::Enter,
                "Esc" | "Enter / Esc" => K::Esc,
                "Tab" => K::Tab,
                "Ctrl+U" => {
                    modifiers = KeyModifiers::CONTROL;
                    K::Char('u')
                }
                "↑↓" => K::Down,
                _ if label.chars().count() == 1 => K::Char(label.chars().next().unwrap()),
                _ => return,
            }
        }
        _ => return,
    };
    app.handle(KeyEvent::new(key, modifiers));
}
fn keys(app: &App) -> Vec<(&'static str, &'static str)> {
    match &app.dialog {
        Some(Dialog::Form { purpose, .. }) => vec![
            (
                "Enter",
                if matches!(purpose, crate::app::Purpose::Auth(..)) {
                    "verify"
                } else {
                    "next / save"
                },
            ),
            ("Esc", "cancel"),
            ("Tab", "field"),
            ("Ctrl+U", "clear"),
        ],
        Some(Dialog::Pick { .. }) => vec![("Enter", "choose"), ("Esc", "back"), ("↑↓", "move")],
        Some(Dialog::Confirm { .. }) => vec![("y", "remove"), ("Enter / Esc", "cancel")],
        Some(Dialog::Text { .. }) => vec![("Esc", "close"), ("↑↓", "scroll")],
        None => match app.page {
            Page::Managers => vec![
                ("Enter", "open"),
                ("s", "settings"),
                ("?", "keys"),
                ("↑↓", "move"),
                ("r", "rescan"),
                ("q", "quit"),
            ],
            Page::Settings => vec![
                ("Enter", "change"),
                ("a", "add key"),
                ("Esc", "back"),
                ("?", "keys"),
                ("d", "remove"),
            ],
            Page::Remotes => {
                let mut k = vec![
                    ("c", "check URL"),
                    ("v", "verify"),
                    ("?", "keys"),
                    ("h", "back"),
                ];
                if app
                    .inv()
                    .is_some_and(|i| crate::login::supported(i.manager.kind))
                {
                    k.insert(2, ("L", "re-login"));
                }
                if app.inv().is_some_and(|i| {
                    !i.targets.is_empty()
                        || matches!(
                            i.manager.kind,
                            crate::catalog::Kind::Winget | crate::catalog::Kind::Scoop
                        )
                }) {
                    k.push(("a", "add"));
                }
                if app.login_row()
                    || app
                        .row()
                        .is_some_and(|r| r.entry.editable || crate::windows_managers::is_bucket(r))
                {
                    k.extend([("e", "edit"), ("d", "remove")]);
                }
                if app.row().is_some_and(|r| r.scope == "WinGet") {
                    k.push(("d", "remove"));
                }
                if app.row().is_some_and(|r| r.entry.toggle) {
                    k.push(("x", "toggle"));
                }
                if !app.row().is_some_and(|r| r.entry.editable) {
                    k.push(("E", "source file"));
                }
                k.push(("s", "settings"));
                k
            }
        },
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::new().style(ink(FG).bg(BG)), area);
    if area.width < 32 || area.height < 10 {
        wrapped(
            f,
            area,
            "ProjectQ\nResize to 32 × 10 or larger\nq to quit".into(),
            ink(FG),
        );
        return;
    }
    let outer = area.inner(Margin::new(
        if area.width >= 70 { 3 } else { 1 },
        if area.height >= 18 { 1 } else { 0 },
    ));
    let [top, rule, body, status, footer] = Layout::vertical([
        C::Length(1),
        C::Length(1),
        C::Fill(1),
        C::Length(1),
        C::Length(1),
    ])
    .areas(outer);
    let section = match app.page {
        Page::Managers => "Inventory",
        Page::Remotes => app.inv().map(|v| v.manager.name).unwrap_or("Repositories"),
        Page::Settings => "Settings",
    };
    let side = if app.ctx.demo {
        "Offline demo"
    } else {
        "Local inventory"
    };
    let [title, tag] = Layout::horizontal([
        C::Fill(1),
        C::Length(if outer.width > 55 {
            side.len() as u16
        } else {
            0
        }),
    ])
    .areas(top);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("ProjectQ", bold(FG)),
            Span::styled("  /  ", ink(EDGE)),
            Span::styled(section, ink(MUTED)),
        ])),
        title,
    );
    line(f, tag, side, ink(MUTED));
    line(f, rule, "─".repeat(rule.width.into()), ink(EDGE));
    if let Some(d) = &app.dialog {
        dialog(f, body, d);
    } else {
        match app.page {
            Page::Managers | Page::Remotes => inventory(f, body, app),
            Page::Settings => settings(f, body, app),
        }
    }
    if !app.status.is_empty() {
        line(
            f,
            status,
            cut(&app.status, status.width as usize),
            ink(if app.error { ALERT } else { ACCENT }),
        );
    } else if app.dialog.is_none()
        && app.page != Page::Settings
        && let Some(inv) = app.inv()
        && !inv.notices.is_empty()
    {
        line(
            f,
            status,
            format!("{} scan notes · ! to inspect", inv.notices.len()),
            ink(ALERT),
        );
    }
    f.render_widget(Paragraph::new(keybar(&keys(app), footer.width)), footer);
}

fn inventory(f: &mut Frame, body: Rect, app: &App) {
    let body = if app.page == Page::Remotes
        && let Some(i) = app.inv()
    {
        let height = if body.height >= 13 {
            5
        } else if body.height >= 9 {
            4
        } else {
            1
        };
        let [main, reference] = Layout::vertical([C::Fill(1), C::Length(height)]).areas(body);
        let wiki = crate::wiki::reference(&app.ctx, i, app.row());
        let [title, entries] = Layout::vertical([C::Length(1), C::Fill(1)]).areas(reference);
        heading(f, title, "Quick reference", "w expand");
        if entries.height > 0 {
            let lines = [
                ("Add", wiki.add),
                ("Remove", wiki.remove),
                ("Config", &wiki.config),
            ];
            let lines = lines
                .into_iter()
                .map(|(label, value)| {
                    Line::from(vec![
                        Span::styled(format!("{label:<8}"), ink(MUTED)),
                        Span::styled(
                            cut(value, entries.width.saturating_sub(8) as usize),
                            ink(FG),
                        ),
                    ])
                })
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(lines), entries);
        }
        main
    } else {
        body
    };
    let wide = body.width >= 78;
    let (left, right) = if wide {
        let [left, divider, right] =
            Layout::horizontal([C::Percentage(44), C::Length(3), C::Fill(1)]).areas(body);
        f.render_widget(
            Block::new().borders(Borders::LEFT).border_style(ink(EDGE)),
            divider.inner(Margin::new(1, 0)),
        );
        (left, Some(right))
    } else if app.page == Page::Remotes && body.height >= 9 {
        let [left, right] = Layout::vertical([C::Percentage(58), C::Fill(1)]).areas(body);
        (left, Some(right))
    } else {
        (body, None)
    };
    let [gap, head, sub, rows] = Layout::vertical([
        C::Length(u16::from(body.height >= 15)),
        C::Length(1),
        C::Length(2),
        C::Fill(1),
    ])
    .areas(left);
    let _ = gap;
    if app.page == Page::Managers {
        heading(f, head, "Package managers", &app.records.len().to_string());
        heading(f, sub, "Client", "Repos");
        let lines = app
            .records
            .iter()
            .map(|i| {
                let mark = if app.store.settings.brand_icons {
                    i.manager.glyph.to_string()
                } else {
                    i.manager.mark.to_owned()
                };
                let count = i.remotes.len().to_string();
                let text = cut(i.manager.name, usize::from(left.width.saturating_sub(10)));
                let spaces =
                    usize::from(left.width).saturating_sub(2 + 4 + text.width() + count.len() + 1);
                Line::from(vec![
                    Span::raw(format!("{mark:<2}  ")),
                    Span::raw(text),
                    Span::raw(" ".repeat(spaces)),
                    Span::raw(count),
                ])
            })
            .collect();
        list(f, rows, lines, app.manager);
        if app.records.is_empty() {
            wrapped(
                f,
                rows,
                "No supported tools or configuration files found\nPress r to scan again".into(),
                ink(MUTED),
            );
        }
        if let Some(right) = right {
            preview(f, right, app);
        }
    } else if let Some(i) = app.inv() {
        heading(f, head, "Repositories", &i.remotes.len().to_string());
        line(f, sub, i.manager.ecosystem, ink(MUTED));
        let lines = i
            .remotes
            .iter()
            .map(|r| {
                let state = if !r.entry.enabled { "off" } else { r.scope };
                let name = cut(
                    &r.entry.name,
                    left.width.saturating_sub(state.len() as u16 + 4) as usize,
                );
                let pad = (left.width as usize).saturating_sub(3 + name.width() + state.width());
                Line::from(vec![
                    Span::raw(name),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(state, ink(if r.entry.enabled { MUTED } else { ALERT })),
                ])
            })
            .collect();
        list(f, rows, lines, app.remote);
        if i.remotes.is_empty() {
            wrapped(
                f,
                rows,
                if app.loading() {
                    "Reading WinGet sources…"
                } else {
                    "No repository definitions found"
                }
                .into(),
                ink(MUTED),
            );
        }
        if let Some(right) = right {
            endpoint(f, right, app, wide);
        }
    }
}

fn preview(f: &mut Frame, area: Rect, app: &App) {
    let Some(i) = app.inv() else {
        return;
    };
    let [_, name, family, _, orig, origin, _, head, rows] = Layout::vertical([
        C::Length(1),
        C::Length(1),
        C::Length(1),
        C::Length(1),
        C::Length(1),
        C::Length(2),
        C::Length(1),
        C::Length(2),
        C::Fill(1),
    ])
    .areas(area);
    line(f, name, i.manager.name, bold(ACCENT));
    line(f, family, i.manager.ecosystem, ink(MUTED));
    line(
        f,
        orig,
        if i.executable.is_some() {
            "Executable"
        } else {
            "Detected from"
        },
        ink(MUTED),
    );
    let src = i
        .executable
        .as_ref()
        .map(|p| app.ctx.short(p))
        .or_else(|| {
            i.remotes
                .iter()
                .find_map(|r| r.source.as_ref().map(|s| app.ctx.short(&s.path)))
        })
        .unwrap_or_else(|| "Configuration file".into());
    wrapped(f, origin, src, ink(FG));
    line(f, head, "Repositories", bold(FG));
    let mut lines = Vec::new();
    for r in i.remotes.iter().take((rows.height as usize / 3).max(1)) {
        lines.push(Line::from(vec![
            Span::styled(
                cut(&r.entry.name, area.width.saturating_sub(12) as usize),
                ink(FG),
            ),
            Span::styled(
                if !r.entry.enabled {
                    "  · off".into()
                } else {
                    format!("  · {}", r.scope)
                },
                ink(MUTED),
            ),
        ]));
        lines.push(Line::styled(
            cut(&r.entry.url, area.width as usize),
            ink(MUTED),
        ));
        if let Some(result) = app.checks_for(i.manager.kind, r) {
            let info = if result.auth.is_empty() {
                &result.reach
            } else {
                &result.auth
            };
            lines.push(Line::styled(cut(info, area.width as usize), ink(ACCENT)));
        } else {
            lines.push(Line::raw(""));
        }
    }
    if lines.is_empty() {
        lines.push(Line::styled("No configured entries", ink(MUTED)));
    }
    f.render_widget(Paragraph::new(lines), rows);
}
fn endpoint(f: &mut Frame, area: Rect, app: &App, wide: bool) {
    let Some(r) = app.row() else {
        return;
    };
    if !wide {
        let [rule, url, origin, results] =
            Layout::vertical([C::Length(1), C::Length(2), C::Length(1), C::Fill(1)]).areas(area);
        line(f, rule, "─".repeat(area.width.into()), ink(EDGE));
        wrapped(f, url, r.entry.url.clone(), ink(FG));
        line(f, origin, app.origin(), ink(MUTED));
        if let Some(v) = app.results() {
            wrapped(f, results, format!("{}\n{}", v.reach, v.auth), ink(ACCENT));
        }
        return;
    }
    let output = app.results();
    let mut fields = vec![
        Line::raw(""),
        Line::styled(clean(&r.entry.name), bold(ACCENT)),
        Line::styled(format!("{} · {}", app.row_state(), r.scope), ink(MUTED)),
        Line::raw(""),
    ];
    for (label, val) in [
        ("Endpoint", r.entry.url.clone()),
        (
            "Reachability",
            output
                .map(|v| v.reach.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Unchecked".into()),
        ),
        (
            "Credential",
            output
                .map(|v| v.auth.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Unchecked".into()),
        ),
    ] {
        fields.extend([
            Line::styled(label, ink(MUTED)),
            Line::styled(clean(&val), ink(FG)),
            Line::raw(""),
        ]);
    }
    if let Some(note) = &r.annotation {
        fields.push(Line::styled(clean(note), ink(MUTED)));
    }
    if r.entry.protected {
        fields.push(Line::styled("Private URL fields hidden", ink(MUTED)));
    }
    f.render_widget(Paragraph::new(fields).wrap(Wrap { trim: false }), area);
}
fn settings(f: &mut Frame, body: Rect, app: &App) {
    let [_, head, sub, rows] =
        Layout::vertical([C::Length(1), C::Length(1), C::Length(2), C::Fill(1)]).areas(body);
    line(f, head, "Settings", bold(FG));
    line(f, sub, "Stored values are masked", ink(MUTED));
    let mut items = vec![
        Line::from(vec![
            Span::raw("Icon style     "),
            Span::styled(
                if app.store.settings.brand_icons {
                    "Nerd Font brands"
                } else {
                    "Plain marks"
                },
                ink(MUTED),
            ),
        ]),
        Line::from(vec![
            Span::raw("Config file    "),
            Span::styled(
                cut(
                    &app.ctx.short(&app.store.path),
                    rows.width.saturating_sub(18) as usize,
                ),
                ink(MUTED),
            ),
        ]),
    ];
    for k in app.store.settings.variables.keys() {
        items.push(Line::from(vec![
            Span::raw(clean(k)),
            Span::styled("    ••••••", ink(MUTED)),
        ]));
    }
    list(f, rows, items, app.setting);
}

fn dialog(f: &mut Frame, body: Rect, d: &Dialog) {
    let area = body.inner(Margin::new(
        if body.width > 72 {
            (body.width - 66) / 2
        } else {
            0
        },
        u16::from(body.height > 14),
    ));
    let (title, note) = match d {
        Dialog::Form { title, note, .. }
        | Dialog::Pick { title, note, .. }
        | Dialog::Confirm { title, note, .. } => (title, note.as_str()),
        Dialog::Text { title, .. } => (title, ""),
    };
    f.render_widget(Clear, area);
    f.render_widget(Block::new().style(ink(FG).bg(BG)), area);
    let maxnote = area.height.saturating_sub(3) / 2;
    let nh = if note.is_empty() {
        0
    } else {
        note.lines()
            .map(|l| l.width().max(1).div_ceil(usize::from(area.width.max(1))) as u16)
            .sum::<u16>()
            .min(maxnote)
            .max(1)
    };
    let [header, note_area, _, content] = Layout::vertical([
        C::Length(1),
        C::Length(nh),
        C::Length(u16::from(area.height >= 8)),
        C::Fill(1),
    ])
    .areas(area);
    line(f, header, title, bold(ACCENT));
    wrapped(f, note_area, note.into(), ink(MUTED));
    match d {
        Dialog::Form { fields, focus, .. } => {
            if fields.is_empty() {
                line(f, content, "Enter to verify", bold(FG));
                return;
            }
            let step = if content.height >= fields.len() as u16 * 3 {
                3
            } else {
                2
            };
            let visible = usize::from((content.height / step).max(1));
            let first = (*focus + 1).saturating_sub(visible);
            for (idx, field) in fields.iter().enumerate().skip(first).take(visible) {
                let y = content.y + (idx - first) as u16 * step;
                if y >= content.bottom() {
                    break;
                }
                line(
                    f,
                    Rect::new(content.x, y, content.width, 1),
                    &field.label,
                    ink(if idx == *focus { ACCENT } else { MUTED }),
                );
                if y + 1 >= content.bottom() {
                    break;
                }
                let val = if field.secret {
                    "•".repeat(field.value.chars().count())
                } else {
                    field.value.clone()
                };
                let before = &field.value[..field.cursor];
                let col = if field.secret {
                    before.chars().count()
                } else {
                    before.width()
                };
                let width = usize::from(content.width.saturating_sub(2));
                let scroll = col.saturating_sub(width.saturating_sub(1));
                let input = Rect::new(content.x, y + 1, content.width, 1);
                f.render_widget(
                    Paragraph::new(format!(" {val}"))
                        .style(ink(FG).bg(SELECT))
                        .scroll((0, scroll.min(u16::MAX as usize) as u16)),
                    input,
                );
                if idx == *focus {
                    f.set_cursor_position((input.x + 1 + (col - scroll) as u16, input.y));
                }
            }
        }
        Dialog::Pick { options, index, .. } => list(
            f,
            content,
            options
                .iter()
                .map(|v| Line::raw(cut(v, content.width.saturating_sub(2) as usize)))
                .collect(),
            *index,
        ),
        Dialog::Confirm { .. } => wrapped(
            f,
            content,
            "y to remove   ·   Enter to keep".into(),
            bold(FG),
        ),
        Dialog::Text { body, offset, .. } => {
            let lines: Vec<_> = body.lines().map(|s| Line::raw(clean(s))).collect();
            let total: usize = lines
                .iter()
                .map(|l| l.width().max(1).div_ceil(content.width.max(1) as usize))
                .sum();
            let offset = (*offset).min(
                total
                    .saturating_sub(content.height as usize)
                    .min(u16::MAX as usize) as u16,
            );
            f.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .scroll((offset, 0))
                    .style(ink(FG)),
                content,
            );
        }
    }
}
