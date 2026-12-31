# redman

Fetch and manage Redacted torrent collections in a local SQLite pool, browse undownloaded candidates via CLI or TUI, and queue new torrents in Transmission while avoiding albums already in your Plex library or `.torrent` folder.

## Configuration

`redman` loads an optional TOML configuration file from:

1. `--config <path>` (CLI flag; errors if the file does not exist)
2. `REDMAN_CONFIG` environment variable (errors if the file does not exist)
3. `$XDG_CONFIG_HOME/redman/config.toml` (or `~/.config/redman/config.toml`)

Settings are resolved with strict precedence:

`CLI flags > environment variables (API_KEY, .env) > config file > built-in defaults`

### Example `config.toml`

All fields are optional:

```toml
base_url = "https://redacted.sh/"
# Or set API_KEY in the environment / .env file instead of storing it here
api_key = "your-api-key"

pool = "/path/to/pool.db"
plex = "/path/to/com.plexapp.plugins.library.db"
torrent_dir = "/path/to/torrents"
download_dir = "/path/to/downloads"

transmission_remote = "transmission-remote"
transmission_host = "localhost:9091"
transmission_auth = "transmission:transmission"

weight = 10
number = 10
no_fl = false
freeload_only = false
```

### API key via environment / `.env`

You can provide your tracker API key via `API_KEY` in the shell environment or a local `.env` file:

```bash
API_KEY=your-api-key
```

## Usage

Once `pool`, `plex`, `torrent_dir`, and `download_dir` are set in `config.toml`, you don't need to repeat them on every command.

```
Fetch and manage torrent collections

Usage: redman [OPTIONS] <COMMAND>

Commands:
  fetch     Fetch collage or artist data from API and store in database
  list      List undownloaded torrents from the pool database
  download  Add torrents not in library to the transmission client for download
  stats     Show statistics about stored data
  tui       Launch interactive terminal interface
  help      Print this message or the help of the given subcommand(s)

Options:
  -c, --config <CONFIG>      Path to TOML configuration file
  -b, --base-url <BASE_URL>  Base URL for the tracker API
  -p, --pool <POOL>          Database file path for storing torrent pool data
  -h, --help                 Print help
  -V, --version              Print version
```

### Examples

Fetch a collage or artist into the pool database:

```bash
redman fetch collage 12345 --weight 20 --verbose
redman fetch artist 67890
```

List undownloaded torrents (filters out Plex library & `torrent_dir` when configured):

```bash
redman list
redman list --sort artist --search "ambient" --limit 25
redman list --all
```

Download top weighted undownloaded torrents into Transmission:

```bash
redman download --number 10
redman download --freeload-only --transmission-host nas:9091 --transmission-auth user:pass
```

Show pool database statistics and fetched collages/artists:

```bash
redman stats
```

Launch the interactive TUI:

```bash
redman tui
```

#### TUI keybindings

- `Tab` / `Shift+Tab` / `1` `2` `3`: switch between **Undownloaded**, **Fetch**, and **Stats** tabs
- `j` / `k` / arrows / `PageUp` / `PageDown` / `g` / `G`: navigate rows
- `/`: live search by artist, album, year, or ID (`Enter` keep filter, `Esc` clear)
- `s`: cycle sort order (`weight`, `artist`, `album`, `year`, `size`)
- `Space` / `c`: toggle row selection / clear selection
- `d`: download selected (or highlighted) torrent(s)
- `D`: batch-download top `number` undownloaded torrents
- `f` / `l` / `a`: toggle FL tokens / freeload-only / show all pool torrents
- `r`: reload from disk
- `q` / `Ctrl+C`: quit

## Build from source

### Synology ARM

```bash
cross build --release --target aarch64-unknown-linux-musl
```

Make sure Podman is installed.
