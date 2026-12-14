# Privacy

RustyTube has **no analytics, no telemetry, no ads and no server of its own**. The people who
make RustyTube receive nothing about you or what you watch.

## What stays on your computer

Your settings, watch history, resume positions, stats, playlists and blocked channels are saved only on your computer:

- Linux: `~/.local/share/rustytube` (and thumbnails in `~/.cache/rustytube`)
- Windows: `%APPDATA%\rustytube` (and thumbnails in `%LOCALAPPDATA%\rustytube`)

Downloads go to `Videos/RustyTube` (audio to `Music/RustyTube`), and clips to `Videos/RustyTube Clips`.

## Signing in

Signing in is optional. RustyTube opens a separate, temporary Firefox profile where you sign in
to Google yourself. Afterwards RustyTube keeps a copy of the YouTube login cookies in a file only
your user account can read, and uses it (through yt-dlp) to show your own feed, subscriptions and
playlists. **RustyTube never sees or stores your password.** *Remove this account from RustyTube*
in the account menu deletes that file.

**Send my login to my Quest** copies that login file from RustyTube on your PC to RustyTube on
your Meta Quest, directly over your home network (port 47812), encrypted with a one-time key that
you check with the 6-digit number both screens show. It isn't sent anywhere else. The Quest only
listens while its sign-in window is open.

When you are signed in, YouTube sees your activity in RustyTube much as it would on youtube.com.
You can stop RustyTube adding videos to your YouTube history with **Pause history**.

## Who RustyTube talks to

| Service | When | What it receives |
|---|---|---|
| **YouTube / Google** (youtube.com, ytimg.com) | Always: pages, videos, thumbnails | The same things a browser sends when you visit YouTube, plus your login cookies if you signed in |
| **Google search suggestions** (suggestqueries.google.com) | While you type in the search box | What you've typed so far |
| **Google Translate** (translate.googleapis.com) | Only when you click *Translate* | The text being translated |
| **SponsorBlock** (sponsor.ajay.app) | When a video starts | The first 4 characters of a hash of the video ID, so the server can't tell exactly which video you're watching |
| **Return YouTube Dislike** (returnyoutubedislikeapi.com) | When a video opens, unless dislikes are turned off in Settings | The video ID |
| **ntfy.sh** (or a relay server you choose) | Only while you're in a *Watch together* room | The room code, your chosen name, and the video and position you're at |
| **Discord** (the app on your computer) | Only if you turn on the Discord status | The video title and channel you're watching, shown on your Discord profile |
| **GitHub** (api.github.com) | Once a day | Asks for the newest yt-dlp version number (nothing about you) |
| **GitHub** (api.github.com, github.com) | Once a day, unless you turn it off in Settings → Updates | Asks for RustyTube's newest version (nothing about you); downloads it if you update |
| **GitHub** (api.github.com, raw.githubusercontent.com) | When you open the theme picker | Downloads the list of Community themes and any new ones (nothing about you) |

Each of these services has its own privacy policy. Your IP address is visible to any server
RustyTube connects to, just as with a web browser.

Sharing a theme opens GitHub in your browser; nothing is sent until you submit it there yourself,
and what you submit (your theme, its pictures, and the name you gave as its maker) becomes public.
Pictures you pick for a theme are shrunk and re-saved by RustyTube first, which also drops hidden
details stored inside photos (such as where they were taken).

Notifications for new videos and live streams are checked by RustyTube itself on your computer;
no push service is involved.
