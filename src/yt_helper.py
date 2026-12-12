# Small helper RustyTube uses to talk to YouTube's own web API (through yt-dlp).
#
# RustyTube runs:  python3 -I -c <this file> '<JSON request>'
# and reads one line of JSON back: {"ok": true, ...} or {"ok": false, "error": "..."}.
#
# Request fields:
#   mode     what to do (see below)
#   cookies  RustyTube's own login file for this account, or null when signed out.
#            yt-dlp writes refreshed login cookies back to this file after each run.
#   video    video id;  text  comment/reply text;  extra  token / params (see modes)
#   profile  (export only) temporary Firefox profile folder to copy the login from
#
# Modes:
#   export          copy the Google/YouTube login from `profile` into `cookies`
#   whoami          -> name, handle, photo of the signed-in account
#   status          -> liked, subscribed (to the video's channel), channel_id
#   subscribe / unsubscribe   (un)subscribe to `video`'s channel, or to channel `extra`
#                   (a channel id like UC...) when given (checked afterwards)
#   channel_status  -> subscribed: are you subscribed to channel `extra`?
#   like / unlike   like or remove your like (checked afterwards) -> liked
#   comments        -> comments, more (token for the next page), create_params
#                      `extra` = a continuation token (next page, or a comment's replies),
#                      or "sort:new" for the first page sorted newest first.
#                      The first page also has up_next: the video YouTube would autoplay next.
#   comment         post `text` on `video` (`extra` = create_params if known)
#   reply           post `text` as a reply (`extra` = the comment's reply params)
#   save_options    -> playlists: your playlists, and whether `video` is in each
#   playlist_edit   add/remove `video` (`extra` = the add/remove request from save_options)
#   playlist_create new playlist named `text` holding `video` (`extra` = PRIVATE/UNLISTED/PUBLIC)
#   comment_action  like/unlike a comment (`extra` = the action from `comments`)
#   home            your YouTube home feed -> videos, more (token for the next page; `extra` = that token)
#   gaming          the home feed's Gaming chip -> videos, more, chips (all the home page's chip names)
#   live            live streams now: `extra`="subs" from channels you follow, otherwise your home page's Live chip
#   history_remove  remove `video` from your YouTube watch history (`extra` = "dry": only check)
#   chat            keep printing a live stream's new chat messages (first line also: how to send, emojis)
#   chat_send       send a chat message: `text` = JSON text pieces, `extra` = send params ("dry": true = only build it)
#   chat_replay     a past stream's chat: reads "seek <ms>" / "more" lines, prints messages with their time `t`
#   posts           a channel's posts (`video` = channel id/link, `text` = token for more)
#   emojis          YouTube's emoji picker lists (its own emojis and normal ones, with pictures)
#   chat            live chat of `video`: keeps printing {"ok": true, "messages": [...]} lines
#                   every few seconds until it's stopped (or the chat ends)
import json
import os
import sys


EMO = {}  # YouTube emoji pictures seen in this answer: ":shortcut:" -> picture link


def out(**kw):
    if EMO and "emojis" not in kw:
        kw["emojis"] = EMO
    print(json.dumps(kw))
    sys.exit(0)


def emoji_url(e):
    th = ((e.get("image") or {}).get("thumbnails") or [{}])
    return (th[-1] or {}).get("url", "")


def emoji_text(e):
    """A chat/comment emoji as text: the emoji itself, or ":shortcut:" for YouTube's own ones."""
    eid = e.get("emojiId", "")
    if not e.get("isCustomEmoji") and eid and len(eid) <= 12:
        return eid
    sc = (e.get("shortcuts") or [""])[0] or (":" + eid.split("/")[-1] + ":")
    url = emoji_url(e)
    if url:
        EMO[sc] = url
    return sc


def runs_text(t):
    """Text runs with emojis (":shortcut:" for YouTube's own)."""
    if not isinstance(t, dict):
        return ""
    if "simpleText" in t:
        return t["simpleText"]
    parts = []
    for run in t.get("runs", []):
        if "text" in run:
            parts.append(run["text"])
        elif "emoji" in run:
            parts.append(emoji_text(run["emoji"]))
    return "".join(parts)


def argb(n):
    return n if isinstance(n, int) else 0


def chat_item(item):
    """One live chat item -> a simple dict (or None for things we don't show)."""
    if not isinstance(item, dict) or not item:
        return None
    kind, r = next(iter(item.items()))
    if not isinstance(r, dict):
        return None
    m = {"id": r.get("id", ""), "author": text_of(r.get("authorName")), "channel": r.get("authorExternalChannelId", ""), "text": "", "kind": "text", "role": "", "badge": "",
         "photo": ((r.get("authorPhoto") or {}).get("thumbnails") or [{}])[-1].get("url", "")}
    for b in r.get("authorBadges") or []:
        b = b.get("liveChatAuthorBadgeRenderer") or {}
        icon = (b.get("icon") or {}).get("iconType")
        if icon == "OWNER":
            m["role"] = "owner"
        elif icon == "MODERATOR" and m["role"] != "owner":
            m["role"] = "mod"
        elif icon == "VERIFIED" and not m["role"]:
            m["role"] = "verified"
        elif b.get("customThumbnail"):
            m["badge"] = (b["customThumbnail"].get("thumbnails") or [{}])[-1].get("url", "")
            m["badge_tip"] = b.get("tooltip", "Member")
            if not m["role"]:
                m["role"] = "member"
    if kind == "liveChatTextMessageRenderer":
        m["text"] = runs_text(r.get("message"))
        if not m["text"].strip():
            return None  # deleted messages come back empty
    elif kind == "liveChatPaidMessageRenderer":
        m.update(kind="paid", text=runs_text(r.get("message")), amount=text_of(r.get("purchaseAmountText")),
                 color=argb(r.get("bodyBackgroundColor")), head=argb(r.get("headerBackgroundColor")), fg=argb(r.get("bodyTextColor")))
    elif kind == "liveChatPaidStickerRenderer":
        th = ((r.get("sticker") or {}).get("thumbnails") or [{}])[-1].get("url", "")
        m.update(kind="sticker", amount=text_of(r.get("purchaseAmountText")), color=argb(r.get("backgroundColor")),
                 head=argb(r.get("moneyChipBackgroundColor")), fg=argb(r.get("moneyChipTextColor")),
                 sticker=("https:" + th) if th.startswith("//") else th)
    elif kind == "liveChatMembershipItemRenderer":
        head = runs_text(r.get("headerPrimaryText")) or runs_text(r.get("headerSubtext"))
        m.update(kind="member", amount=head, text=runs_text(r.get("message")) if r.get("headerPrimaryText") else "")
        if not m["amount"]:
            m["amount"] = "New member"
    elif kind == "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer":
        h = find(r, "liveChatSponsorshipsHeaderRenderer") or {}
        m.update(kind="member", author=text_of(h.get("authorName")), amount=runs_text(h.get("primaryText")),
                 photo=((h.get("authorPhoto") or {}).get("thumbnails") or [{}])[-1].get("url", ""))
    elif kind == "giftMessageViewModel":
        m.update(kind="gift", author=(r.get("authorName") or {}).get("content", "").strip(), text=(r.get("text") or {}).get("content", ""))
    else:
        return None
    return m


def content_with_emojis(ct):
    """Comment text, with YouTube's own emojis turned into ":shortcut:" text."""
    text = ct.get("content", "")
    runs = [r for r in ct.get("attachmentRuns") or [] if isinstance(r, dict)]
    if not runs:
        return text
    b = text.encode("utf-16-le")
    for r in sorted(runs, key=lambda r: r.get("startIndex", 0), reverse=True):
        srcs = find(r, "sources") or [{}]
        url = (srcs[0] or {}).get("url", "") if isinstance(srcs, list) else ""
        if not url or "/s/gaming/emoji/" in url:
            continue  # a normal emoji, already in the text
        label = (find(r, "accessibilityProperties") or {}).get("label", "") or "emoji"
        tok = label if label.startswith(":") and label.endswith(":") else ":" + label.strip(":").replace(" ", "-") + ":"
        EMO[tok] = url
        i, n = r.get("startIndex", 0) * 2, r.get("length", 0) * 2
        b = b[:i] + tok.encode("utf-16-le") + b[i + n:]
    return b.decode("utf-16-le", "replace")


try:
    import yt_dlp
    from yt_dlp.cookies import YoutubeDLCookieJar
except Exception as e:
    out(ok=False, error=f"yt-dlp's Python module was not found ({e})")

req = json.loads(sys.argv[1])
mode = req.get("mode") or "whoami"
cookies = req.get("cookies")
video = req.get("video") or None
text = req.get("text") or ""
extra = req.get("extra") or None


def find(obj, key):
    """First value stored under `key` anywhere in nested JSON."""
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        obj = list(obj.values())
    if isinstance(obj, list):
        for x in obj:
            r = find(x, key)
            if r is not None:
                return r
    return None


def find_all(obj, key, acc=None):
    """Every value stored under `key`, anywhere in nested JSON."""
    acc = [] if acc is None else acc
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k == key:
                acc.append(v)
            find_all(v, key, acc)
    elif isinstance(obj, list):
        for x in obj:
            find_all(x, key, acc)
    return acc


def text_of(t):
    if not isinstance(t, dict):
        return ""
    return t.get("simpleText") or "".join(r.get("text", "") for r in t.get("runs", []))


# ----- export: copy the login out of the temporary sign-in browser profile -----
if mode == "export":
    try:
        src = yt_dlp.YoutubeDL({"cookiesfrombrowser": ("firefox", req["profile"], None, None), "quiet": True, "no_warnings": True})
        jar = YoutubeDLCookieJar(cookies)
        n = 0
        for c in src.cookiejar:
            if c.domain.lstrip(".").endswith(("youtube.com", "google.com")):
                jar.set_cookie(c)
                n += 1
        os.makedirs(os.path.dirname(cookies), exist_ok=True)
        jar.save()
        os.chmod(cookies, 0o600)
        out(ok=True, count=n)
    except Exception as e:
        out(ok=False, error=str(e).strip().splitlines()[0] if str(e).strip() else type(e).__name__)


def parse_comments(data):
    """Turn a comments response into a simple list (works for comments and for replies)."""
    entities = {}
    for muts in find_all(data, "mutations"):
        for m in muts if isinstance(muts, list) else []:
            for kind, payload in (m.get("payload") or {}).items():
                if isinstance(payload, dict) and "key" in payload:
                    entities[payload["key"]] = payload
    reply_tokens = {}
    for th in find_all(data, "commentThreadRenderer"):
        vm = find(th.get("commentViewModel") or {}, "commentId")
        tok = find(th.get("replies") or {}, "token")
        if vm and tok:
            reply_tokens[vm] = tok
    result = []
    seen = set()
    for vm in find_all(data, "commentViewModel"):
        if not isinstance(vm, dict) or "commentKey" not in vm:
            continue
        ent = entities.get(vm["commentKey"]) or {}
        props = ent.get("properties") or {}
        cid = props.get("commentId") or vm.get("commentId")
        if not cid or cid in seen:
            continue
        seen.add(cid)
        author = ent.get("author") or {}
        bar = ent.get("toolbar") or {}
        state = entities.get(vm.get("toolbarStateKey")) or {}
        surface = entities.get(vm.get("toolbarSurfaceKey")) or {}

        def action(cmd):
            ep = find(surface.get(cmd) or {}, "performCommentActionEndpoint")
            return ep.get("action") if isinstance(ep, dict) else None

        result.append({
            "id": cid,
            "author": author.get("displayName", ""),
            "channel": ("https://www.youtube.com" + (find(author, "canonicalBaseUrl") or ("/channel/" + author["channelId"] if author.get("channelId") else ""))) if (find(author, "canonicalBaseUrl") or author.get("channelId")) else "",
            "photo": author.get("avatarThumbnailUrl", ""),
            "creator": bool(author.get("isCreator")),
            "text": content_with_emojis(props.get("content") or {}),
            "time": props.get("publishedTime", ""),
            "likes": bar.get("likeCountNotliked", ""),
            "likes_liked": bar.get("likeCountLiked", ""),
            "replies": bar.get("replyCount", ""),
            "liked": state.get("likeState") == "TOOLBAR_LIKE_STATE_LIKED",
            "like_action": action("likeCommand"),
            "unlike_action": action("unlikeCommand"),
            "reply_params": find(surface.get("replyCommand") or {}, "createReplyParams"),
            "replies_token": reply_tokens.get(cid),
        })
    return result


def more_token(data):
    """Token for the next page of comments (or replies), if there is one."""
    for ep in reversed(data.get("onResponseReceivedEndpoints") or []):
        items = find(ep, "continuationItems") or []
        if items and isinstance(items[-1], dict) and "continuationItemRenderer" in items[-1]:
            return find(items[-1], "token")
    return None


try:
    params = {"quiet": True, "no_warnings": True}
    if cookies:
        params["cookiefile"] = cookies  # read the login, and save refreshed cookies afterwards
    with yt_dlp.YoutubeDL(params) as ydl:
        ie = ydl.get_info_extractor("YoutubeTab")
        ie.initialize()
        ytcfg = None
        if cookies:
            # Load youtube.com once, like a browser does, to get this session's details.
            page = ie._download_webpage("https://www.youtube.com/", None, note=False)
            ytcfg = ie.extract_ytcfg(None, page) or None
            if not ie.is_authenticated or not (ytcfg or {}).get("LOGGED_IN"):
                out(ok=False, error="nologin")

        def api(endpoint, query):
            return ie._call_api(
                endpoint, query, video, fatal=True, note=False,
                headers=ie.generate_api_headers(ytcfg=ytcfg) if ytcfg else None,
                context=ie._extract_context(ytcfg) if ytcfg else None)

        def like_state():
            data = api("next", {"videoId": video})
            ent = find(data, "likeStatusEntity")
            status = ent.get("likeStatus") if isinstance(ent, dict) else find(data, "likeStatus")
            return data, status == "LIKE"

        if mode == "whoami":
            data = api("account/account_menu", {})
            head = find(data, "activeAccountHeaderRenderer")
            if not head:
                out(ok=False, error="nologin")
            photos = (head.get("accountPhoto") or {}).get("thumbnails") or []
            photo = photos[-1]["url"] if photos else ""
            if photo.startswith("//"):
                photo = "https:" + photo
            out(ok=True, name=text_of(head.get("accountName")), handle=text_of(head.get("channelHandle")), photo=photo)

        def sub_state(data):
            ent = find(data, "subscriptionStateEntity")
            if isinstance(ent, dict) and "subscribed" in ent:
                return bool(ent["subscribed"])
            btn = find(data, "subscribeButtonRenderer")
            return bool(isinstance(btn, dict) and btn.get("subscribed"))

        if mode == "status":
            data, liked = like_state()
            btn = find(data, "subscribeButtonRenderer")
            cid = btn.get("channelId") if isinstance(btn, dict) else None
            out(ok=True, liked=liked, subscribed=sub_state(data), channel_id=cid, can_subscribe=bool(cid))

        def sub_page():
            """The page that holds the subscribe button: the channel's, or the video's."""
            if extra:
                return api("browse", {"browseId": extra})
            return like_state()[0]

        if mode == "channel_status":
            data = sub_page()
            can = find(data, "subscribeEndpoint") is not None or find(data, "unsubscribeEndpoint") is not None
            out(ok=True, subscribed=sub_state(data), can_subscribe=can)

        if mode in ("subscribe", "unsubscribe"):
            from urllib.parse import unquote
            want = mode == "subscribe"
            data = sub_page()
            ep = find(data, "subscribeEndpoint" if want else "unsubscribeEndpoint")
            if not isinstance(ep, dict) or not ep.get("channelIds"):
                out(ok=False, error="YouTube doesn't offer a subscribe button for this channel.")
            done = False
            raw = ep.get("params")
            # Try the params the way YouTube's own page sends them; check it worked.
            for p in ([unquote(raw), raw] if raw and unquote(raw) != raw else [raw]):
                body = {"channelIds": ep["channelIds"]}
                if p:
                    body["params"] = p
                api("subscription/subscribe" if want else "subscription/unsubscribe", body)
                if sub_state(sub_page()) == want:
                    done = True
                    break
            if not done:
                out(ok=False, error="YouTube didn't save it. Your login may have expired: try signing in again.")
            out(ok=True, subscribed=want)

        if mode in ("like", "unlike"):
            want = mode == "like"
            data, _ = like_state()
            # Send the same "params" YouTube's own like button sends.
            key = "likeParams" if want else "removeLikeParams"
            p = next((e[key] for e in find_all(data, "likeEndpoint") if isinstance(e, dict) and e.get(key)), None)
            body = {"target": {"videoId": video}}
            if p:
                body["params"] = p
            api("like/like" if want else "like/removelike", body)
            _, now = like_state()
            if now != want:
                out(ok=False, error="YouTube didn't save it. Your login may have expired: try signing in again.")
            out(ok=True, liked=now)

        def up_next(first):
            """The video YouTube would autoplay after this one: {id, title, channel}."""
            auto = find(first, "autoplayVideo") or {}
            want = find(auto, "videoId") if isinstance(auto, dict) else None
            found = []
            for lv in find_all(first, "lockupViewModel"):
                if lv.get("contentType") not in (None, "LOCKUP_CONTENT_TYPE_VIDEO"):
                    continue
                vid = lv.get("contentId")
                meta = find(lv, "lockupMetadataViewModel") or {}
                title = (meta.get("title") or {}).get("content") or ""
                rows = find(meta, "metadataRows") or []
                channel = ""
                try:
                    channel = rows[0]["metadataParts"][0]["text"]["content"]
                except Exception:
                    pass
                if vid and title:
                    found.append({"id": vid, "title": title, "channel": channel})
            for cv in find_all(first, "compactVideoRenderer"):
                if cv.get("videoId"):
                    found.append({"id": cv["videoId"], "title": text_of(cv.get("title")), "channel": text_of(cv.get("longBylineText") or cv.get("shortBylineText"))})
            found = [f for f in found if f["id"] != video]
            for f in found:
                if f["id"] == want:
                    return f
            if want:
                return {"id": want, "title": "", "channel": ""}
            return found[0] if found else None

        if mode == "comments":
            sort = None
            if extra and extra.startswith("sort:"):
                sort, extra = extra[5:], None
            nxt = None
            if extra:
                data = api("next", {"continuation": extra})
            else:
                first = api("next", {"videoId": video})
                nxt = up_next(first)
                token = None
                for section in find_all(first, "itemSectionRenderer"):
                    if section.get("sectionIdentifier") == "comment-item-section":
                        token = find(section, "token")
                if not token:
                    out(ok=True, comments=[], more=None, create_params=None, off=True, up_next=nxt)
                if sort == "new":
                    # The comments panel's Top / Newest menu.
                    for menu in find_all(first, "sortFilterSubMenuRenderer"):
                        for item in (menu.get("subMenuItems") or []) if isinstance(menu, dict) else []:
                            if item.get("title") == "Newest" or "newest" in json.dumps(item.get("accessibility") or {}).lower():
                                token = find(item, "token") or token
                data = api("next", {"continuation": token})
            out(ok=True, comments=parse_comments(data), more=more_token(data), create_params=find(data, "createCommentParams"), up_next=nxt)

        if mode in ("home", "gaming", "live"):
            import re

            def count(s):
                m = re.match(r"([\d.]+)\s*([KMB]?)", (s or "").replace(",", ""))
                if not m:
                    return None
                n = float(m.group(1)) * {"": 1, "K": 1e3, "M": 1e6, "B": 1e9}[m.group(2)]
                return int(n)

            def secs(s):
                try:
                    total = 0
                    for part in s.split(":"):
                        total = total * 60 + int(part)
                    return total
                except Exception:
                    return None

            def videos_in(d):
                vids = []
                for x in find_all(d, "lockupViewModel"):
                    if not isinstance(x, dict) or x.get("contentType") != "LOCKUP_CONTENT_TYPE_VIDEO":
                        continue
                    meta = find(x, "lockupMetadataViewModel")
                    if not isinstance(meta, dict) or find(x, "feedAdMetadataViewModel"):
                        continue  # ads
                    vid, title = x.get("contentId"), (meta.get("title") or {}).get("content")
                    if not vid or not title:
                        continue
                    parts = [p for r in (find(meta, "metadataRows") or []) for p in (r.get("metadataParts") or [])]
                    channel = url = ""
                    views = None
                    if parts:
                        t = parts[0].get("text") or {}
                        channel = t.get("content", "")
                        base = find(t, "canonicalBaseUrl") or ("/channel/" + find(t, "browseId") if find(t, "browseId") else "")
                        url = "https://www.youtube.com" + base if base else ""
                    for p in parts[1:]:
                        label = (p.get("accessibilityLabel") or "") + " " + str((p.get("text") or {}).get("content") or "")
                        if "view" in label or "watching" in label:
                            views = count((p.get("text") or {}).get("content"))
                    bvs = find_all(x, "thumbnailBadgeViewModel")
                    badges = [find(b, "text") for b in bvs]
                    dur = next((secs(b) for b in badges if isinstance(b, str) and ":" in b), None)
                    live = any("LIVE" in str(b.get("badgeStyle") or "") for b in bvs if isinstance(b, dict))
                    vids.append({"id": vid, "title": title, "channel": channel, "channel_url": url, "duration": dur, "views": views, "live": live})
                return vids, find(find_all(d, "continuationItemRenderer"), "token")

            def chip_text(c):
                t = find(c, "simpleText") or find(c, "text")
                if isinstance(t, dict):
                    t = find(t, "text")
                return str(t or "")

            chips = []
            if mode == "live":
                # Live now: from channels you subscribe to (extra="subs"), or your home page's "Live" chip.
                if extra == "subs":
                    vids, tok = videos_in(api("browse", {"browseId": "FEsubscriptions"}))
                else:
                    home = api("browse", {"browseId": "FEwhat_to_watch"})
                    ltok = None
                    for c in find_all(home, "chipCloudChipRenderer"):
                        if chip_text(c).lower() == "live":
                            ltok = find(c, "token")
                    if not ltok:
                        out(ok=False, error="nochip")
                    vids, tok = videos_in(api("browse", {"continuation": ltok}))
                out(ok=True, videos=[v for v in vids if v["live"]], more=None, chips=[])
            if extra:
                vids, tok = videos_in(api("browse", {"continuation": extra}))
            elif mode == "gaming":
                # The "Gaming" chip on your home page: gaming videos picked for you.
                home = api("browse", {"browseId": "FEwhat_to_watch"})
                gtok = None
                for c in find_all(home, "chipCloudChipRenderer"):
                    t = chip_text(c)
                    chips.append(t)
                    if t.lower() in ("gaming", "video games", "games"):
                        gtok = find(c, "token")
                if not gtok:
                    out(ok=False, error="nochip")
                vids, tok = videos_in(api("browse", {"continuation": gtok}))
            else:
                vids, tok = videos_in(api("browse", {"browseId": "FEwhat_to_watch"}))
                while len(vids) < 40 and tok:  # the first screen: about two pages
                    more, tok = videos_in(api("browse", {"continuation": tok}))
                    if not more:
                        break
                    vids += more
            out(ok=True, videos=vids, more=tok, chips=chips)

        if mode == "history_remove":
            data = api("browse", {"browseId": "FEhistory"})
            token = None
            for kind in ("lockupViewModel", "videoRenderer"):
                for item in find_all(data, kind):
                    if (item.get("contentId") or item.get("videoId")) != video:
                        continue
                    for fb in find_all(item, "feedbackEndpoint"):
                        if isinstance(fb, dict) and fb.get("feedbackToken"):
                            token = fb["feedbackToken"]
                            break
                    if token:
                        break
                if token:
                    break
            if not token:
                out(ok=False, error="This video wasn't found in the recent part of your YouTube history.")
            if extra == "dry":
                out(ok=True, found=True)
            res = api("feedback", {"feedbackTokens": [token], "isFeedbackTokenUnencrypted": False, "shouldMerge": False})
            ok = find(res, "isProcessed")
            out(ok=True, removed=ok is not False)

        if mode == "comment":
            p = extra
            if not p:
                first = api("next", {"videoId": video})
                token = None
                for section in find_all(first, "itemSectionRenderer"):
                    if section.get("sectionIdentifier") == "comment-item-section":
                        token = find(section, "token")
                if not token:
                    out(ok=False, error="Comments are turned off for this video.")
                p = find(api("next", {"continuation": token}), "createCommentParams")
            if not p:
                out(ok=False, error="YouTube doesn't allow you to comment on this video.")
            res = api("comment/create_comment", {"createCommentParams": p, "commentText": text})
            status = find(res, "status")
            if status and status != "STATUS_SUCCEEDED":
                out(ok=False, error=f"YouTube said: {status}")
            out(ok=True)

        if mode == "reply":
            if not extra:
                out(ok=False, error="You can't reply to this comment.")
            res = api("comment/create_comment_reply", {"createReplyParams": extra, "commentText": text})
            status = find(res, "status")
            if status and status != "STATUS_SUCCEEDED":
                out(ok=False, error=f"YouTube said: {status}")
            out(ok=True)

        def save_options():
            d = api("playlist/get_add_to_playlist", {"videoIds": [video], "excludeWatchLater": False})
            res = []
            for o in find_all(d, "playlistAddToOptionRenderer"):
                add = find(o.get("addToPlaylistServiceEndpoint") or {}, "playlistEditEndpoint")
                rem = find(o.get("removeFromPlaylistServiceEndpoint") or {}, "playlistEditEndpoint")
                res.append({
                    "id": o.get("playlistId", ""),
                    "title": text_of(o.get("title")),
                    "privacy": o.get("privacy", ""),
                    "saved": o.get("containsSelectedVideos") == "ALL",
                    "add": json.dumps(add) if add else None,
                    "remove": json.dumps(rem) if rem else None,
                })
            return res

        if mode == "save_options":
            out(ok=True, playlists=save_options())

        if mode == "playlist_edit":
            body = json.loads(extra)
            pid = body.get("playlistId")
            want = (body.get("actions") or [{}])[0].get("action") == "ACTION_ADD_VIDEO"
            res = api("browse/edit_playlist", body)
            status = res.get("status")
            # YouTube's answer says whether it worked. (Its playlist list updates a moment
            # later, so checking that straight away can wrongly say "not saved".)
            if status == "STATUS_SUCCEEDED":
                out(ok=True, saved=want)
            if status:
                out(ok=False, error=f"YouTube said: {status}")
            import time
            for _ in range(3):
                time.sleep(1.5)
                now = next((o["saved"] for o in save_options() if o["id"] == pid), None)
                if now is None or now == want:
                    out(ok=True, saved=want)
            out(ok=False, error="YouTube didn't save it. Your login may have expired: try signing in again.")

        if mode == "playlist_create":
            title = text.strip()
            if not title:
                out(ok=False, error="Give the playlist a name.")
            res = api("playlist/create", {"title": title, "privacyStatus": extra or "PRIVATE", "videoIds": [video]})
            pid = res.get("playlistId") or find(res, "playlistId")
            if not pid:
                out(ok=False, error="YouTube didn't create the playlist.")
            out(ok=True, id=pid)

        if mode == "comment_action":
            if not extra:
                out(ok=False, error="Sign in to like comments.")
            res = api("comment/perform_comment_action", {"actions": [extra]})
            status = find(res, "status")
            if status and status != "STATUS_SUCCEEDED":
                out(ok=False, error=f"YouTube said: {status}")
            out(ok=True)

        if mode == "chat":
            import time
            data = api("next", {"videoId": video})
            cont = None
            for c in find_all(data, "reloadContinuationData"):
                if isinstance(c, dict) and c.get("continuation"):
                    cont = c["continuation"]
                    break
            if not cont:
                out(ok=False, error="This video has no live chat, or it's turned off.")
            seen = set()
            first_round = True
            while True:
                res = api("live_chat/get_live_chat", {"continuation": cont})
                info = {}
                if first_round:
                    first_round = False
                    glob = set()
                    for p in find_all(res, "emojiPickerCategoryRenderer"):
                        if isinstance(p, dict) and p.get("categoryType") == "CATEGORY_TYPE_GLOBAL":
                            glob.update(p.get("emojiIds") or [])
                    ids, chan = {}, []
                    for e in find(res, "emojis") or []:
                        if not isinstance(e, dict) or not e.get("isCustomEmoji"):
                            continue
                        sc = emoji_text(e)
                        for other in e.get("shortcuts") or []:
                            ids[other] = e.get("emojiId", "")
                            EMO.setdefault(other, emoji_url(e))
                        if e.get("emojiId") not in glob and not e.get("isLocked"):
                            chan.append({"e": sc, "u": emoji_url(e), "t": " ".join(e.get("searchTerms") or [])})
                    info["emoji_ids"] = ids
                    info["chan_emojis"] = chan
                    ep = find(res, "sendLiveChatMessageEndpoint")
                    inp = find(res, "liveChatTextInputFieldRenderer") or {}
                    restr = find(res, "liveChatRestrictedParticipationRenderer")
                    if isinstance(ep, dict) and ep.get("params"):
                        info["send"] = {"params": ep["params"], "hint": text_of(inp.get("placeholder")) or "Chat…", "max": inp.get("maxCharacterLimit", 200)}
                    elif restr:
                        info["restricted"] = text_of(restr.get("message")) or "You can't chat here."
                    elif cookies:
                        info["restricted"] = "You can't chat in this stream."
                msgs = []
                for a in find_all(res, "addChatItemAction"):
                    m = chat_item(a.get("item") if isinstance(a, dict) else None)
                    if not m or m["id"] in seen:
                        continue
                    seen.add(m["id"])
                    msgs.append(m)
                print(json.dumps({"ok": True, "messages": msgs, "emojis": EMO, **info}), flush=True)
                EMO.clear()
                lc = find(res, "liveChatContinuation") or {}
                nxt, wait = None, 5.0
                for c in lc.get("continuations") or []:
                    for k in ("invalidationContinuationData", "timedContinuationData", "reloadContinuationData"):
                        if isinstance(c, dict) and k in c:
                            nxt = c[k].get("continuation")
                            wait = c[k].get("timeoutMs", 5000) / 1000
                if not nxt:
                    out(ok=False, error="The live chat has ended.")
                cont = nxt
                if len(seen) > 5000:
                    seen.clear()
                time.sleep(min(max(wait, 1.5), 8))

        if mode == "chat_replay":
            # A past stream's chat. Reads commands on its input: "seek <ms>" (chat from there) or "more" (the next part).
            data = api("next", {"videoId": video})
            lcr = find(data, "liveChatRenderer")
            if not lcr:
                bar = find(data, "conversationBarRenderer")
                out(ok=False, error=text_of(find(bar, "text")) if bar else "This video has no chat replay.")
            base = find(lcr, "continuation")
            seek_tok, next_tok = None, None
            for line in sys.stdin:
                cmd = line.split()
                if not cmd:
                    continue
                at = None
                if cmd[0] == "seek":
                    at = int(cmd[1]) if len(cmd) > 1 else 0
                    res = api("live_chat/get_live_chat_replay", {"continuation": seek_tok or base, "currentPlayerState": {"playerOffsetMs": str(at)}})
                elif next_tok:
                    res = api("live_chat/get_live_chat_replay", {"continuation": next_tok, "currentPlayerState": {"playerOffsetMs": "0"}})
                else:
                    print(json.dumps({"ok": True, "messages": [], "done": True}), flush=True)
                    continue
                lc = find(res, "liveChatContinuation") or {}
                next_tok = None
                for c in lc.get("continuations") or []:
                    if "liveChatReplayContinuationData" in c:
                        next_tok = c["liveChatReplayContinuationData"].get("continuation")
                    if "playerSeekContinuationData" in c:
                        seek_tok = c["playerSeekContinuationData"].get("continuation") or seek_tok
                msgs = []
                for ra in find_all(res, "replayChatItemAction"):
                    t = int(ra.get("videoOffsetTimeMsec", 0) or 0)
                    for a in find_all(ra, "addChatItemAction"):
                        m = chat_item(a.get("item"))
                        if m:
                            m["t"] = t
                            msgs.append(m)
                print(json.dumps({"ok": True, "messages": msgs, "seek": at, "done": next_tok is None, "emojis": EMO}), flush=True)
                EMO.clear()
            sys.exit(0)

        if mode == "posts":
            # A channel's posts (`video` = channel id or link; `text` = the token for more).
            if text:
                d = api("browse", {"continuation": text})
            else:
                cid = video or ""
                if not cid.startswith("UC"):
                    r = api("navigation/resolve_url", {"url": cid if cid.startswith("http") else "https://www.youtube.com/" + cid})
                    cid = find(r, "browseId") or cid
                home = api("browse", {"browseId": cid})
                p = next((find(t, "params") for t in find_all(home, "tabRenderer") if find(t, "title") in ("Posts", "Community")), None)
                if not p:
                    out(ok=True, posts=[], more=None)
                d = api("browse", {"browseId": cid, "params": p})
            posts = []
            for pr in find_all(d, "backstagePostRenderer"):
                att = pr.get("backstageAttachment") or {}
                imgs = []
                for im in find_all(att, "backstageImageRenderer"):
                    th = ((im.get("image") or {}).get("thumbnails") or [{}])
                    if th[-1].get("url"):
                        imgs.append(th[-1]["url"])
                poll = None
                if "pollRenderer" in att:
                    pl = att["pollRenderer"]
                    poll = {"total": text_of(pl.get("totalVotes")),
                            "choices": [{"text": text_of(c.get("text")), "pct": c.get("votePercentage", {}).get("simpleText", "") if isinstance(c.get("votePercentage"), dict) else "",
                                         "ratio": c.get("voteRatio")} for c in pl.get("choices") or []]}
                vid = None
                vr = find(att, "videoRenderer")
                if isinstance(vr, dict) and vr.get("videoId"):
                    vid = {"id": vr["videoId"], "title": text_of(vr.get("title")), "channel": text_of(vr.get("ownerText") or vr.get("longBylineText"))}
                posts.append({"id": pr.get("postId", ""), "author": text_of(pr.get("authorText")),
                              "photo": ("https:" if ((pr.get("authorThumbnail") or {}).get("thumbnails") or [{}])[-1].get("url", "").startswith("//") else "") + ((pr.get("authorThumbnail") or {}).get("thumbnails") or [{}])[-1].get("url", ""),
                              "text": runs_text(pr.get("contentText")), "time": text_of(pr.get("publishedTimeText")),
                              "likes": text_of(pr.get("voteCount")), "images": imgs, "poll": poll, "video": vid})
            more = None
            for c in find_all(d, "continuationCommand"):
                more = c.get("token") or more
            out(ok=True, posts=posts, more=more)

        if mode == "chat_send":
            import random
            import string
            body = {"richMessage": {"textSegments": json.loads(text)}, "params": extra,
                    "clientMessageId": "".join(random.choice(string.ascii_letters + string.digits) for _ in range(26))}
            if req.get("dry"):
                body["params"] = "(hidden)"
                out(ok=True, dry=body)
            res = api("live_chat/send_message", body)
            if find(res, "addChatItemAction") or find(res, "liveChatTextMessageRenderer"):
                out(ok=True)
            msg = find(res, "errorMessage") or find(res, "liveChatViewerEngagementMessageRenderer")
            out(ok=False, error=(text_of(find(msg, "text") or find(msg, "message")) if isinstance(msg, dict) else "") or "YouTube didn't accept the message.")

        if mode == "channel_id":
            # A channel link -> its permanent id and @handle link.
            r = api("navigation/resolve_url", {"url": video if video.startswith("http") else "https://www.youtube.com/" + video})
            cid = find(r, "browseId") or ""
            base = find(r, "canonicalBaseUrl") or ""
            if not base.startswith("/@") and cid:
                meta = find(api("browse", {"browseId": cid}), "channelMetadataRenderer") or {}
                van = meta.get("vanityChannelUrl") or ""
                base = "/@" + van.split("/@", 1)[1] if "/@" in van else ""
            out(ok=True, id=cid, handle=("https://www.youtube.com" + base) if base.startswith("/@") else "")

        if mode == "notifications":
            # The bell's list (only read: nothing is marked as seen on YouTube).
            body = {"ctoken": text} if text else {"notificationsMenuRequestType": "NOTIFICATIONS_MENU_REQUEST_TYPE_INBOX"}
            data = api("notification/get_notification_menu", body)
            def pic(t):
                u = ((t or {}).get("thumbnails") or [{}])[-1].get("url", "")
                return "https:" + u if u.startswith("//") else u
            items = []
            for n in find_all(data, "notificationRenderer"):
                if not isinstance(n, dict):
                    continue
                ne = n.get("navigationEndpoint") or {}
                url = ((ne.get("commandMetadata") or {}).get("webCommandMetadata") or {}).get("url") or ""
                items.append({
                    "id": str(n.get("notificationId") or ""),
                    "text": text_of(n.get("shortMessage")),
                    "time": text_of(n.get("sentTimeText")),
                    "photo": pic(n.get("thumbnail")),
                    "thumb": pic(n.get("videoThumbnail")),
                    "video": (ne.get("watchEndpoint") or ne.get("reelWatchEndpoint") or {}).get("videoId") or "",
                    "short": "reelWatchEndpoint" in ne,
                    "url": ("https://www.youtube.com" + url) if url.startswith("/") else url,
                    "read": bool(n.get("read")),
                })
            out(ok=True, items=items, more=find(find(data, "continuationItemRenderer") or {}, "ctoken"))

        if mode == "emojis":
            # YouTube's emoji picker: its own emojis plus every normal emoji, with pictures.
            tok = None
            for c in find_all(api("next", {"videoId": video or "jNQXAC9IVRw"}), "continuationItemRenderer"):
                tok = find(c, "token") or tok
            cm = api("next", {"continuation": tok})
            glob = [{"e": emoji_text(e), "u": emoji_url(e), "t": " ".join(e.get("searchTerms") or [])}
                    for e in find(cm, "customEmojis") or [] if isinstance(e, dict)]
            uni = ie._download_json(find(cm, "unicodeEmojisUrl") or "https://www.gstatic.com/youtube/img/emojis/emojis-png-7.json", None, note=False)
            by_id = {e["emojiId"]: e for e in uni if isinstance(e, dict) and e.get("emojiId")}
            cats, seen_t = [], set()
            for p in find_all(cm, "emojiPickerCategoryRenderer"):
                t = text_of(p.get("title"))
                if not isinstance(p, dict) or p.get("categoryType") != "CATEGORY_TYPE_UNICODE" or t in seen_t:
                    continue
                seen_t.add(t)
                items = []
                for i in p.get("emojiIds") or []:
                    e = by_id.get(i)
                    if e:
                        items.append({"e": i, "u": emoji_url(e), "t": " ".join(e.get("searchTerms") or [])})
                cats.append({"title": t, "items": items})
            out(ok=True, glob=glob, cats=cats, all={k: emoji_url(e) for k, e in by_id.items()})

        out(ok=False, error=f"unknown mode {mode}")
except SystemExit:
    raise
except Exception as e:
    msg = str(e).strip().splitlines()
    out(ok=False, error=msg[0] if msg else type(e).__name__)
