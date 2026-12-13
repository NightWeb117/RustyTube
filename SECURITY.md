# Security

If you find a security problem in RustyTube (for example, a way for a web page, video or
Watch together message to run code, read your files or get your login cookies), please
**don't open a public issue**. Report it privately instead:

**[Report a vulnerability](https://github.com/NightWeb117/RustyTube/security/advisories/new)**
(GitHub's private reporting).

Please include what you found, how to reproduce it and which RustyTube version and system you
used. You'll get a reply as soon as possible, and credit in the release notes if you'd like.

Only the newest release gets security fixes. RustyTube's updater (Settings → Updates) installs
them for you: it only downloads from this repository's GitHub releases and refuses any file that
doesn't match the release's `SHA256SUMS.txt`.

Problems in yt-dlp, mpv, FFmpeg or other bundled programs should go to those projects, but feel
free to tell us too so we can update the version RustyTube ships.
