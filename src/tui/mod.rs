mod app;
mod ui;

use std::{io, panic, time::Duration};

use anyhow::Result;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use redman::{DownloadOptions, FetchType, ListOptions, RedmanService};
use tokio::sync::mpsc::{self, UnboundedSender};

use self::app::{App, AppMessage, FetchField, InputMode, Tab};

struct TerminalGuard {
    in_alternate_screen: bool,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        let mut guard = Self {
            in_alternate_screen: false,
        };
        execute!(io::stdout(), EnterAlternateScreen)?;
        guard.in_alternate_screen = true;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        if self.in_alternate_screen {
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
        }
        let _ = execute!(io::stdout(), cursor::Show);
    }
}

pub async fn run(service: RedmanService) -> Result<()> {
    install_panic_hook();
    let _guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;

    event_loop(&mut terminal, service).await
}

fn install_panic_hook() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        previous(info);
    }));
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    service: RedmanService,
) -> Result<()> {
    let mut app = App::new(service.config());
    let (tx, mut rx) = mpsc::unbounded_channel::<AppMessage>();

    spawn_load_list(service.clone(), app.include_all, false, tx.clone());
    spawn_load_stats(service.clone(), tx.clone());

    loop {
        while let Ok(msg) = rx.try_recv() {
            if app.apply_message(msg) {
                spawn_load_list(service.clone(), app.include_all, true, tx.clone());
                spawn_load_stats(service.clone(), tx.clone());
            }
        }

        terminal.draw(|frame| ui::draw(frame, &mut app))?;

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            handle_key(&mut app, key, &service, &tx);
        }
    }

    Ok(())
}

fn handle_key(
    app: &mut App,
    key: KeyEvent,
    service: &RedmanService,
    tx: &UnboundedSender<AppMessage>,
) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    if app.tab == Tab::Undownloaded && app.input_mode == InputMode::Search {
        handle_search_key(app, key);
        return;
    }

    if app.tab == Tab::Fetch {
        handle_fetch_key(app, key, service, tx);
        return;
    }

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Tab => app.tab = app.tab.next(),
        KeyCode::BackTab => app.tab = app.tab.prev(),
        KeyCode::Char('1') => app.tab = Tab::Undownloaded,
        KeyCode::Char('2') => app.tab = Tab::Fetch,
        KeyCode::Char('3') => app.tab = Tab::Stats,
        KeyCode::Down | KeyCode::Char('j') => app.move_table_selection(1),
        KeyCode::Up | KeyCode::Char('k') => app.move_table_selection(-1),
        KeyCode::PageDown => app.move_table_selection(15),
        KeyCode::PageUp => app.move_table_selection(-15),
        KeyCode::Home | KeyCode::Char('g') => app.select_first(),
        KeyCode::End | KeyCode::Char('G') => app.select_last(),
        KeyCode::Char('r') => {
            app.set_status("Reloading...", false);
            spawn_load_list(service.clone(), app.include_all, false, tx.clone());
            spawn_load_stats(service.clone(), tx.clone());
        }
        _ if app.tab == Tab::Undownloaded => handle_undownloaded_key(app, key, service, tx),
        _ => {}
    }
}

fn handle_search_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            app.search_query.clear();
            app.input_mode = InputMode::Normal;
            app.refresh_view();
        }
        KeyCode::Enter => {
            app.input_mode = InputMode::Normal;
        }
        KeyCode::Backspace => {
            app.search_query.pop();
            app.refresh_view();
        }
        KeyCode::Char(c) => {
            app.search_query.push(c);
            app.refresh_view();
        }
        _ => {}
    }
}

fn handle_undownloaded_key(
    app: &mut App,
    key: KeyEvent,
    service: &RedmanService,
    tx: &UnboundedSender<AppMessage>,
) {
    match key.code {
        KeyCode::Char('/') => {
            app.input_mode = InputMode::Search;
        }
        KeyCode::Char('s') => {
            app.sort = app.sort.next();
            app.refresh_view();
            app.set_status(format!("Sorted by {}", app.sort), false);
        }
        KeyCode::Char(' ') => app.toggle_current_selection(),
        KeyCode::Char('c') => {
            app.selected_ids.clear();
            app.set_status("Cleared selection", false);
        }
        KeyCode::Char('f') => {
            app.use_fl = !app.use_fl;
            app.set_status(
                format!(
                    "Freeleech tokens: {}",
                    if app.use_fl { "on" } else { "off" }
                ),
                false,
            );
        }
        KeyCode::Char('l') => {
            app.freeload_only = !app.freeload_only;
            app.set_status(
                format!(
                    "Freeload-only: {}",
                    if app.freeload_only { "on" } else { "off" }
                ),
                false,
            );
        }
        KeyCode::Char('a') => {
            app.include_all = !app.include_all;
            app.set_status("Reloading...", false);
            spawn_load_list(service.clone(), app.include_all, false, tx.clone());
        }
        KeyCode::Char('d') => {
            if app.busy {
                return;
            }
            let ids = app.selected_or_highlighted_ids();
            if ids.is_empty() {
                app.set_status("No torrent selected to download", true);
                return;
            }
            app.busy = true;
            app.set_status(format!("Downloading {} torrent(s)...", ids.len()), false);
            spawn_download_by_ids(service.clone(), ids, app.use_fl, tx.clone());
        }
        KeyCode::Char('D') => {
            if app.busy {
                return;
            }
            app.busy = true;
            app.set_status(
                format!("Batch downloading up to {} torrent(s)...", app.batch_number),
                false,
            );
            let opts = DownloadOptions {
                number: app.batch_number,
                use_fl: app.use_fl,
                freeload_only: app.freeload_only,
            };
            spawn_download_batch(service.clone(), opts, tx.clone());
        }
        _ => {}
    }
}

fn handle_fetch_key(
    app: &mut App,
    key: KeyEvent,
    service: &RedmanService,
    tx: &UnboundedSender<AppMessage>,
) {
    let in_text_input = matches!(app.fetch_field, FetchField::Id | FetchField::Weight);

    match key.code {
        KeyCode::Char('q') if !in_text_input => app.should_quit = true,
        KeyCode::Tab => app.tab = app.tab.next(),
        KeyCode::BackTab => app.tab = app.tab.prev(),
        KeyCode::Char('1') if !in_text_input => app.tab = Tab::Undownloaded,
        KeyCode::Char('2') if !in_text_input => app.tab = Tab::Fetch,
        KeyCode::Char('3') if !in_text_input => app.tab = Tab::Stats,
        KeyCode::Down => app.fetch_field = app.fetch_field.next(),
        KeyCode::Up => app.fetch_field = app.fetch_field.prev(),
        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
            if app.fetch_field == FetchField::Type =>
        {
            app.toggle_fetch_type();
        }
        KeyCode::Backspace if app.fetch_field == FetchField::Id => {
            app.fetch_id.pop();
        }
        KeyCode::Backspace if app.fetch_field == FetchField::Weight => {
            app.fetch_weight.pop();
        }
        KeyCode::Char(c) if c.is_ascii_digit() && app.fetch_field == FetchField::Id => {
            app.fetch_id.push(c);
        }
        KeyCode::Char(c) if c.is_ascii_digit() && app.fetch_field == FetchField::Weight => {
            app.fetch_weight.push(c);
        }
        KeyCode::Enter => {
            if app.busy {
                return;
            }
            match app.parse_fetch_form() {
                Ok((fetch_type, id, weight)) => {
                    app.busy = true;
                    app.set_status(format!("Fetching {} {}...", fetch_type, id), false);
                    spawn_fetch(service.clone(), fetch_type, id, weight, tx.clone());
                }
                Err(err) => {
                    app.set_status(err, true);
                }
            }
        }
        _ => {}
    }
}

fn spawn_load_list(
    service: RedmanService,
    include_all: bool,
    preserve_status: bool,
    tx: UnboundedSender<AppMessage>,
) {
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            service.list_torrents(&ListOptions {
                include_all,
                ..Default::default()
            })
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|res| res.map_err(|e| format!("{:#}", e)));
        let _ = tx.send(AppMessage::ListLoaded {
            result,
            preserve_status,
        });
    });
}

fn spawn_load_stats(service: RedmanService, tx: UnboundedSender<AppMessage>) {
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || service.stats())
            .await
            .map_err(|e| e.to_string())
            .and_then(|res| res.map_err(|e| format!("{:#}", e)));
        let _ = tx.send(AppMessage::StatsLoaded(result));
    });
}

fn spawn_fetch(
    service: RedmanService,
    fetch_type: FetchType,
    id: u32,
    weight: u32,
    tx: UnboundedSender<AppMessage>,
) {
    tokio::spawn(async move {
        let result = service
            .fetch(fetch_type, id, weight)
            .await
            .map_err(|e| format!("{:#}", e));
        let _ = tx.send(AppMessage::FetchFinished(result));
    });
}

fn spawn_download_by_ids(
    service: RedmanService,
    ids: Vec<u32>,
    use_fl: bool,
    tx: UnboundedSender<AppMessage>,
) {
    tokio::spawn(async move {
        let progress_tx = tx.clone();
        let result = service
            .download_by_ids(&ids, use_fl, move |event| {
                let _ = progress_tx.send(AppMessage::DownloadProgress(event));
            })
            .await
            .map_err(|e| format!("{:#}", e));
        let _ = tx.send(AppMessage::DownloadFinished(result));
    });
}

fn spawn_download_batch(
    service: RedmanService,
    opts: DownloadOptions,
    tx: UnboundedSender<AppMessage>,
) {
    tokio::spawn(async move {
        let progress_tx = tx.clone();
        let result = service
            .download_batch(&opts, move |event| {
                let _ = progress_tx.send(AppMessage::DownloadProgress(event));
            })
            .await
            .map_err(|e| format!("{:#}", e));
        let _ = tx.send(AppMessage::DownloadFinished(result));
    });
}
