# Changelog

## 0.4.0 (2026-12-13)

- **Meta Quest version:** RustyTube on your Quest 2, 3, 3S or Pro, as a window like the Quest's
  browser. Install `rustytube-0.4.0-meta-quest-arm64.apk` with SideQuest. Point and click with the
  controllers, scroll with the thumbsticks. Videos, Shorts, live streams, downloads (video as MP4,
  sound as M4A) and Watch offline work; it has Python, yt-dlp, mpv, FFmpeg and QuickJS inside.
- **Send my login to my Quest** (account menu on the PC): Google blocks signing in inside apps, so
  the PC sends its login to the Quest over your home network, encrypted, after you check that both
  show the same 6-digit number. A `cookies.txt` works too.

## 0.3.0 (2026-12-13)

- **Theme creator:** make your own theme with live preview and a readability check: colours
  (plus pop-up windows, hover, borders, search box, errors and video titles), a gradient, moving
  or picture background, a recoloured or picture logo with your own words beside it, corner
  roundness and size.
- **Community themes:** share a theme to RustyTube's GitHub in a few clicks; shared themes appear
  in everyone's theme picker.
- **Desktop shortcut** button in Settings (Linux and Windows).
- **Windows installer** (Start menu, optional desktop shortcut, uninstaller, no admin needed).
- **Movies tab:** full movies that are free on YouTube, in categories (Action, Comedy, Horror,
  Sci-Fi, Family, Animation, Documentaries and more). More load as you scroll.
- **Shorts:** scroll the mouse wheel (or swipe two fingers on a touchpad) over a short to go to the
  next or previous one. The next two shorts are readied while you watch, so they start instantly,
  and the Shorts page no longer waits for For You to load.
- **Doom scroll counter** in Your stats: shorts watched today, this week and in all, time spent on
  Shorts, and how far you've scrolled.
- **Faster and lighter:** For You shows instantly at start (last time's list, then the new
  videos); playing a video uses about a quarter less CPU (the window was drawn twice per video
  frame); fewer background stream lookups (lower memory peaks); unused video players are closed
  after 3 minutes to give memory back; a video that stops early is loaded again from the same spot.
- **Automatic updates:** RustyTube checks GitHub once a day and updates itself the way it was
  installed (Windows installer or zip, portable Linux, pacman, apt, dnf or zypper). Choose
  *Update by itself*, *Ask me first* or *Don't check* in Settings. Downloads are checked against
  the release's SHA256SUMS.txt before anything is installed.

## 0.2.0 (2026-12-12)

First public release.

- Downloads for Windows (zip with everything included) and Linux (.deb, .rpm, Arch package and a
  portable .tar.gz that runs on distributions from about 2020 onward).
- Tray icon on Linux and Windows: show/hide, play/pause, next in queue, quit.
- For You, Shorts, Gaming, Live, subscriptions, history, Watch later and playlists.
- Hover previews, live chat, SponsorBlock, Return YouTube Dislike, downloads and Watch offline.
- Clip maker, transcripts, translation of comments and chat, picture-in-picture.
- Notification bell, Watch together, Discord status, channel blocking, stats.
- Animated themes and Linux desktop color schemes.
