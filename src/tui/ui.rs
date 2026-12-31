use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Paragraph, Row, Table, Tabs, Wrap},
};
use redman::{FetchType, format_size};

use super::app::{App, FetchField, InputMode, Tab};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(3),
        ])
        .split(frame.area());

    draw_tabs(frame, app, chunks[0]);

    match app.tab {
        Tab::Undownloaded => draw_undownloaded(frame, app, chunks[1]),
        Tab::Fetch => draw_fetch(frame, app, chunks[1]),
        Tab::Stats => draw_stats(frame, app, chunks[1]),
    }

    draw_footer(frame, app, chunks[2]);
}

fn draw_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let titles = ["1: Undownloaded", "2: Fetch", "3: Stats"]
        .into_iter()
        .map(Line::from)
        .collect::<Vec<_>>();

    let title = if app.busy {
        " redman [working...] "
    } else {
        " redman "
    };

    let tabs = Tabs::new(titles)
        .block(Block::default().borders(Borders::ALL).title(title))
        .select(app.tab.index())
        .style(Style::default().fg(Color::Gray))
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );

    frame.render_widget(tabs, area);
}

fn draw_undownloaded(frame: &mut Frame, app: &mut App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(area);

    let plex_label = if app.include_all {
        "off (--all)"
    } else if app.plex_filtered {
        "on"
    } else {
        "unset"
    };
    let dir_label = if app.include_all {
        "off (--all)"
    } else if app.torrent_dir_filtered {
        "on"
    } else {
        "unset"
    };

    let search_display = if app.input_mode == InputMode::Search {
        format!("/{}_", app.search_query)
    } else if app.search_query.is_empty() {
        "-".to_string()
    } else {
        app.search_query.clone()
    };

    let info_line = Line::from(vec![
        Span::raw(format!(
            "Showing {}/{} | Selected: {} | Sort: ",
            app.visible_torrents.len(),
            app.total_in_pool,
            app.selected_ids.len()
        )),
        Span::styled(
            app.sort.to_string(),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(
            " | Plex: {} | Dir: {} | FL: {} | Batch freeload-only: {} | Search: ",
            plex_label,
            dir_label,
            if app.use_fl { "on" } else { "off" },
            if app.freeload_only { "on" } else { "off" }
        )),
        Span::styled(
            search_display,
            if app.input_mode == InputMode::Search {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Cyan)
            },
        ),
    ]);

    let info = Paragraph::new(info_line).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Filters & Options "),
    );
    frame.render_widget(info, chunks[0]);

    let header = Row::new(["Sel", "ID", "W", "Artist", "Album", "Year", "Enc", "Size"])
        .style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let rows: Vec<Row> = app
        .visible_torrents
        .iter()
        .map(|t| {
            let selected = app.selected_ids.contains(&t.id);
            let marker = if selected { "[x]" } else { "[ ]" };
            let style = if selected {
                Style::default().fg(Color::Green)
            } else {
                Style::default()
            };
            Row::new([
                Cell::from(marker),
                Cell::from(t.id.to_string()),
                Cell::from(t.weight.to_string()),
                Cell::from(t.artist_names.clone()),
                Cell::from(t.album_name.clone()),
                Cell::from(t.year.to_string()),
                Cell::from(t.encoding.clone()),
                Cell::from(format_size(t.size_bytes)),
            ])
            .style(style)
        })
        .collect();

    let widths = [
        Constraint::Length(4),
        Constraint::Length(9),
        Constraint::Length(4),
        Constraint::Percentage(26),
        Constraint::Percentage(34),
        Constraint::Length(6),
        Constraint::Length(10),
        Constraint::Length(11),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(" Torrents "))
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    frame.render_stateful_widget(table, chunks[1], &mut app.table_state);
}

fn draw_fetch(frame: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .split(area);

    let field_style = |field: FetchField| {
        if app.fetch_field == field {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    };

    let type_text = match app.fetch_type {
        FetchType::Collage => "[Collage] /  Artist ",
        FetchType::Artist => " Collage  / [Artist]",
    };
    let type_widget = Paragraph::new(type_text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Type (Space/Left/Right to toggle) ")
            .border_style(field_style(FetchField::Type)),
    );
    frame.render_widget(type_widget, chunks[0]);

    let id_cursor = if app.fetch_field == FetchField::Id {
        "_"
    } else {
        ""
    };
    let id_widget = Paragraph::new(format!("{}{}", app.fetch_id, id_cursor)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Collage or Artist ID ")
            .border_style(field_style(FetchField::Id)),
    );
    frame.render_widget(id_widget, chunks[1]);

    let weight_cursor = if app.fetch_field == FetchField::Weight {
        "_"
    } else {
        ""
    };
    let weight_widget = Paragraph::new(format!("{}{}", app.fetch_weight, weight_cursor)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Weight ")
            .border_style(field_style(FetchField::Weight)),
    );
    frame.render_widget(weight_widget, chunks[2]);

    let submit_label = if app.busy {
        " Fetching... "
    } else {
        " [ Press Enter to Fetch ] "
    };
    let submit_widget = Paragraph::new(submit_label)
        .style(field_style(FetchField::Submit))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Action ")
                .border_style(field_style(FetchField::Submit)),
        );
    frame.render_widget(submit_widget, chunks[3]);

    let result_text = app
        .last_fetch_result
        .as_deref()
        .unwrap_or("Enter a collage or artist ID and press Enter to fetch and store in the pool.");
    let result_widget = Paragraph::new(result_text)
        .wrap(Wrap { trim: true })
        .block(Block::default().borders(Borders::ALL).title(" Result "));
    frame.render_widget(result_widget, chunks[4]);
}

fn draw_stats(frame: &mut Frame, app: &mut App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(0)])
        .split(area);

    let summary_lines = match &app.stats {
        Some(stats) => {
            let mut lines = vec![
                Line::from(format!("Total Torrents: {}", stats.total_torrents)),
                Line::from(format!("Unique Artists: {}", stats.unique_artists)),
                Line::from(format!("Unique Albums:  {}", stats.unique_albums)),
                Line::from(""),
            ];
            let formats = stats
                .format_counts
                .iter()
                .map(|(fmt, count)| {
                    let pct = if stats.total_torrents > 0 {
                        (*count as f64 / stats.total_torrents as f64) * 100.0
                    } else {
                        0.0
                    };
                    format!("{}: {} ({:.1}%)", fmt, count, pct)
                })
                .collect::<Vec<_>>()
                .join("  |  ");
            lines.push(Line::from(format!("Formats: {}", formats)));
            lines
        }
        None => vec![Line::from("Loading database statistics...")],
    };

    let summary = Paragraph::new(summary_lines)
        .block(Block::default().borders(Borders::ALL).title(" Summary "));
    frame.render_widget(summary, chunks[0]);

    let header = Row::new(["Type", "ID", "Name", "Fetched At"])
        .style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let rows: Vec<Row> = app
        .stats
        .as_ref()
        .map(|stats| {
            stats
                .fetches
                .iter()
                .map(|f| {
                    Row::new([
                        Cell::from(f.fetch_type.to_string()),
                        Cell::from(f.id.to_string()),
                        Cell::from(f.name.clone()),
                        Cell::from(f.created_at.clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();

    let widths = [
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Percentage(55),
        Constraint::Length(22),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Fetched Collages & Artists "),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    frame.render_stateful_widget(table, chunks[1], &mut app.fetches_state);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let status_style = if app.is_error {
        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else if app.busy {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::Green)
    };

    let help = match (app.tab, app.input_mode) {
        (Tab::Undownloaded, InputMode::Search) => {
            "Type to filter | Enter: keep filter | Esc: clear & exit search"
        }
        (Tab::Undownloaded, InputMode::Normal) => {
            "j/k: move | Space: select | /: search | s: sort | d: dl sel | D: batch dl | f: FL | l: freeload | a: all | r: reload | Tab/1-3: tabs | q: quit"
        }
        (Tab::Fetch, _) => {
            "Up/Down: field | Space/Left/Right: toggle type | Enter: submit | Tab/1-3: tabs | q: quit"
        }
        (Tab::Stats, _) => "j/k: scroll | r: reload | Tab/1-3: tabs | q: quit",
    };

    let footer = Paragraph::new(vec![
        Line::from(Span::styled(app.status.as_str(), status_style)),
        Line::from(Span::styled(help, Style::default().fg(Color::DarkGray))),
    ])
    .block(Block::default().borders(Borders::TOP));

    frame.render_widget(footer, area);
}
