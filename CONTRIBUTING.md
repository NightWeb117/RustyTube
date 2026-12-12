# Contributing to RustyTube

Thanks for helping! Bug reports, ideas and code are all welcome.

## Reporting a bug

Open an [issue](https://github.com/NightWeb117/RustyTube/issues/new/choose) and include:

- your RustyTube version (Settings) and system (for example "CachyOS, KDE Wayland" or "Windows 11"),
- your yt-dlp version (Settings shows it). **Many "video won't load" problems are fixed by updating yt-dlp.**
- what you did, what you expected and what happened instead.

Running RustyTube from a terminal shows extra messages that help a lot.

## Changing the code

1. Install [Rust](https://rustup.rs), then `cargo build --release`.
2. Keep changes focused: one fix or feature per pull request.
3. Run `cargo build --release` (and ideally `cargo clippy`) without new warnings.
4. Describe what you changed and how you tested it.

The code lives in `src/`:

- `main.rs`: the app (pages, settings, player controls)
- `player.rs`: the built-in mpv video player
- `os.rs`: the parts that differ between Linux and Windows
- `yt_helper.py`: a small Python helper that uses yt-dlp to read YouTube pages

## License of contributions

RustyTube is licensed under the GPL-3.0-or-later. By sending a pull request, you agree that
your contribution is licensed the same way.

## Be kind

Please be respectful to everyone. Harassment and personal attacks aren't welcome here.
