<p align="center">
<a href="https://imd-tv.com"><picture><source media="(prefers-color-scheme: dark)" srcset="art/logo.svg"><img src="art/logo_on_light.svg" width="300" alt="IMD TV logo"></picture></a>
</p>

<p align="center">
<b>Live TV, films and series on Android TV, Windows, macOS and Linux. One player.</b><br>
Free and open source, with no ads, accounts or tracking.
</p>

<p align="center">
<a href="https://github.com/majorleeevil/imd-tv/releases/latest"><img src="https://img.shields.io/github/v/release/majorleeevil/imd-tv?style=flat-square&label=release" alt="Latest release"></a>
<a href="https://github.com/majorleeevil/imd-tv/releases"><img src="https://img.shields.io/github/downloads/majorleeevil/imd-tv/total?style=flat-square&label=downloads&color=2ea44f" alt="Downloads"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue?style=flat-square" alt="Licence: GPL-3.0"></a>
<img src="https://img.shields.io/badge/Android%20TV-7.1%2B-2ea44f?style=flat-square" alt="Android TV 7.1 or newer">
<img src="https://img.shields.io/badge/Windows%20%7C%20macOS%20%7C%20Linux-beta-2ea44f?style=flat-square" alt="Windows, macOS and Linux: beta">
<a href="https://discord.gg/NBFDxWsFPS"><img src="https://img.shields.io/badge/Discord-join-5865F2?style=flat-square&logo=discord&logoColor=white" alt="Join the IMD TV Discord"></a>
<a href="https://ko-fi.com/majorleeevil"><img src="https://img.shields.io/badge/buy%20me%20a%20coffee-Ko--fi-ffdd00?style=flat-square&logo=kofi&logoColor=black" alt="Buy me a coffee via Ko-fi"></a>
</p>

<p align="center">
<b><a href="#android-tv">Android TV</a></b> · <b><a href="#windows-macos-and-linux">Windows, macOS and Linux</a></b> · <b><a href="https://imd-tv.com">Website</a></b> · <b><a href="https://discord.gg/NBFDxWsFPS">Discord</a></b>
</p>

<h2 align="center">Get IMD TV</h2>

<table>
<tr>
<td width="50%" valign="top">

### On your TV

Install **Downloader** from the Play Store and enter code **`7573990`**

Or download [imd-tv.apk](https://github.com/majorleeevil/imd-tv/releases/latest/download/imd-tv.apk)

[Install steps](#install-on-your-tv) · [What's new](https://github.com/majorleeevil/imd-tv/releases/latest) · [Everything inside](#everything-inside)

</td>
<td width="50%" valign="top">

### On your computer (beta)

**[Windows](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-Setup.exe)** · **[macOS](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-macos-arm64.zip)** · **Linux:** [.deb](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-amd64.deb), [.rpm](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.rpm), [Arch](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.pkg.tar.zst), [AppImage](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.AppImage)

[Install steps](#install-on-your-computer) · [What's new](https://github.com/majorleeevil/imd-tv/releases/tag/desktop-v0.1.0) · [Pictures](#see-it-on-a-computer)

</td>
</tr>
</table>

IMD TV plays your own IPTV playlist (Xtream login, M3U link or Stalker portal), with your Plex, Jellyfin and Stremio
libraries alongside. It exists because few free IPTV apps offer a complete feature set without a licence, a
subscription or a paywall, and most open-source ones sit outside Android TV.

**You'll never pay for IMD TV.** There's no subscription, no in-app purchase and no locked feature. The code is open
source, so that promise isn't just my word.

**Speed is the primary focus.** Watching TV, browsing the guide, switching channels and searching should be quick on
any box. Every screen is designed for the remote first, and it's tested on budget streaming sticks, not just high-end
boxes. Your logins stay encrypted on your device, and nothing about what you watch leaves it.

> [!NOTE]
> IMD TV is a media player. It does not provide, sell or link to any channels or content. Use the playlist you
> already have from your provider.

# Android TV

<p align="center"><img src="site/img/hero-guide.webp" width="100%" alt="The IMD TV guide in the Celestial Glass theme: Gogglebox Festive Special on Channel 4 above a grid of channels with their logos, and Channel 4 playing top right."></p>

## Install on your TV

Requires Android TV / Google TV **7.1 or newer**, or a Fire TV on Fire OS 6 or newer. Tested on Chromecast with Google TV and a Thomson 140 stick.

> [!WARNING]
> Google Play Protect may warn that the app is harmful ([#64](https://github.com/majorleeevil/imd-tv/issues/64)). We've
> appealed to Google. Until it clears, choose **More details › Install anyway**.

### Option 1: Downloader (on the TV)

1. On your TV, install the free **Downloader** app from the Play Store.
2. Open Downloader, type the code `7573990` and press Go. When asked, allow Downloader to install apps, then choose Install.
3. Open IMD TV and add your Xtream login, M3U link or Stalker portal.

### Option 2: Sideloading (from a computer)

1. Download `imd-tv.apk` from [Releases](https://github.com/majorleeevil/imd-tv/releases) on your computer.
2. On the TV, turn on Developer options and USB or network debugging, then run `adb connect <your TV's IP>` and
   `adb install imd-tv.apk`. Or copy the file to a USB drive and open it with a file manager app on the TV.
3. Open IMD TV and add your Xtream login, M3U link or Stalker portal.

Every version, with its change notes, is in [Releases](https://github.com/majorleeevil/imd-tv/releases).

## What's new

> [!IMPORTANT]
> **New in 1.4:** playlists load **about twice as fast or better**, **Google Drive** backup and sync, **Trakt**, **downloads**
> for films and episodes, the **Celestial Stream** theme, a **Starring** page with the whole cast, **Multi-Watch layouts**,
> **Channel Tiles**, **Simple Mode**, and many fixes for merged channels, live pause, followers and Jellyfin.
> [1.4 changes](https://github.com/majorleeevil/imd-tv/releases/tag/v1.4.0).
>
> **New in 1.3:** a **new look** (new logo, app icon and opening animation, by Ilyas Sülen), a **new Home page and top menu**
> for the glass themes and TV Friend, **new live, film and episode controls**, menus that **slide in from the right**,
> a **quick guide** while you watch, **TMDB ratings**, **Trending** and an **Automatic Library** of genres for Movies & Series,
> **series and keyword recording**, a **sleep timer**, audio and subtitle tracks, an **automatic guide**, **Dispatcharr**
> playlists, **Japanese**, and channels that start about 1.5 seconds sooner.
> [1.3 changes](https://github.com/majorleeevil/imd-tv/releases/tag/v1.3.0).
>
> **New in 1.2:** three new themes (**Celestial Q**, a Sky Q-style layout, **TV Friend** and **Teletext**) and custom
> theme colours, **live pause to a USB drive or network share**, **watch from the start** on catch-up, Stats for geeks,
> online subtitles, parental locks for unrated content and Settings, and a tidier Settings with sub-headings on every page.
> 46 GitHub issues in all. [1.2 changes](https://github.com/majorleeevil/imd-tv/releases/tag/v1.2.0).
>
> **New in 1.1:** **record past programmes from catch-up** (and resume an interrupted download), **match frame rate**,
> your last channel and part-watched films and series on the **Android TV home screen**, the category list kept on the
> left of the guide, **channel name as guide** for event channels, copy a category's channels, the playlist name in the
> guide and player, SportsHub **game reminders** and **spoiler-free** mode, and OK straight to full screen.
> [1.1 changes](https://github.com/majorleeevil/imd-tv/releases/tag/v1.1.0).

## Everything, one remote away

<table>
<tr>
<td width="50%" valign="top">

### Keep watching while you browse

Leave full screen and the channel carries on in the guide's **preview** while you look for what's next. **Pause and rewind live TV**, open on the **last channel** you watched, play **Dolby and DTS** on any box, and **match the frame rate** so 25 and 59.94 fps play smoothly.

</td>
<td width="50%" valign="top">

### A guide that fills itself in

**Seven days** of programmes, with **free open-source guides** for the channels your provider leaves blank. Choose the **guide priority**, borrow guides from similar channels, add your own sources. Keep the **category list on the left**, and event channels show their **name as the programme**.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Your channels, your way

**Favourites**, categories of your own, **hide** what you never watch, **sort** A–Z or your own order, your own **channel numbers**, and **merge** HD, 4K and RAW duplicates into one. **Copy** a category's channels into another.

</td>
<td width="50%" valign="top">

### Movies, series and media servers

Posters, seasons and episodes, **resume** where you left off, **Next episode** and **Skip intro**. Your **Plex**, **Jellyfin**, **Emby** and **Stremio** libraries and your **SMB / NAS** shares sit alongside, with **Continue watching** that syncs both ways and shows on the **Android TV home screen**.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### SportsHub

**Live scores**, fixtures, line-ups and tables, and **which of your channels is showing each game**. Football, NFL, NBA, NHL, MLB, rugby union and league, Australian rules, cricket, tennis, F1, MotoGP, NASCAR, golf, boxing, UFC, darts, Gaelic games, WWE, **every US college team** and more. **Game reminders** for your teams, and a **spoiler-free** mode.

</td>
<td width="50%" valign="top">

### Multi-Watch

Watch up to **four live channels at once**, side by side, in a 2×2 grid or **picture in picture**. Sound follows the picture you highlight.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Search everything

One search for **channels, films, series and TV guide programmes**. Watch what's on now in one press, **record** a later programme, or catch up on one that's been on.

</td>
<td width="50%" valign="top">

### Record live TV

Record **now**, **schedule** from the guide, or save a programme that's **already aired** from catch-up, to the box, a **USB drive** or a **network share**. Starts early, ends late, and keeps the box awake. Or set a **reminder** and get a popup two minutes before.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Parental controls

A **PIN** and backup word. Lock by **rating**, by **category** or by **channel**, and choose how long an unlock lasts.

</td>
<td width="50%" valign="top">

### Ten themes

**Celestial Glass**, **Celestial Stream**, **Celestial Q**, **Celestial +**, **Celestial Retro**, **TV Friend**, **Teletext**, **Liquid Glass**, **Xcube 360** and **Gamestation**: each changes the whole app, not just its colours.

</td>
</tr>
</table>

## See it

<table>
<tr>
<td width="50%" align="center"><img src="site/img/themes/celestial-glass.webp" alt="Keep watching in the guide's preview"><br><sub>Keep watching in the guide's preview</sub></td>
<td width="50%" align="center"><img src="site/img/movies-rail.webp" alt="Movies with a Jellyfin section in the rail"><br><sub>Movies with a Jellyfin section in the rail</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/continue-watching.webp" alt="Continue watching movies &amp; series"><br><sub>Continue watching movies &amp; series</sub></td>
<td width="50%" align="center"><img src="site/img/search.webp" alt="Search the TV guide: on now and later"><br><sub>Search the TV guide: on now and later</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/channel-menu.webp" alt="Hold OK on a channel for its menu"><br><sub>Hold OK on a channel for its menu</sub></td>
<td width="50%" align="center"><img src="site/img/sort-by.webp" alt="Sort a category: playlist, A–Z or your own order"><br><sub>Sort a category: playlist, A–Z or your own order</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/recordings.webp" alt="Recordings"><br><sub>Recordings</sub></td>
<td width="50%" align="center"><img src="site/img/parental-locked.webp" alt="A child-locked channel"><br><sub>A child-locked channel</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/phone-form.webp" alt="Add a playlist from your phone"><br><sub>Add a playlist from your phone</sub></td>
<td width="50%" align="center"><a href="site/img/first-run.mp4"><img src="site/img/first-run.jpg" alt="Adding a playlist: the opening logo, Languages and countries, favourites by category and the summary (opens the video)"></a><br><sub>Adding a playlist, step by step (video)</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/sportshub-games.webp" alt="SportsHub, Games: a live game at the top, today's games below with favourite leagues starred"><br><sub>SportsHub: your teams at the top, every other game below</sub></td>
<td width="50%" align="center"><img src="site/img/sportshub-match.webp" alt="SportsHub match page: line-ups, recent form, match events and the channels showing the game"><br><sub>A match page with line-ups and where to watch</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/sportshub-standings.webp" alt="SportsHub, Standings: a league table with each team's last five results"><br><sub>SportsHub standings</sub></td>
<td width="50%" align="center"><img src="site/img/sportshub-competitions.webp" alt="SportsHub, Favourite competitions: switches for each country's leagues and cups"><br><sub>Follow only the competitions you want</sub></td>
</tr>
</table>

Ten themes, all with the same fast guide:

<table>
<tr>
<td width="50%" align="center"><img src="site/img/themes/celestial-glass.webp" alt="Celestial Glass"><br><sub>Celestial Glass</sub></td>
<td width="50%" align="center"><img src="site/img/themes/celestial-stream.webp" alt="Celestial Stream"><br><sub>Celestial Stream</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/themes/celestial-q.webp" alt="Celestial Q"><br><sub>Celestial Q</sub></td>
<td width="50%" align="center"><img src="site/img/themes/celestial-plus.webp" alt="Celestial +"><br><sub>Celestial +</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/themes/celestial-retro.webp" alt="Celestial Retro"><br><sub>Celestial Retro</sub></td>
<td width="50%" align="center"><img src="site/img/themes/tv-friend.webp" alt="TV Friend"><br><sub>TV Friend</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/themes/teletext.webp" alt="Teletext"><br><sub>Teletext</sub></td>
<td width="50%" align="center"><img src="site/img/themes/liquid-glass.webp" alt="Liquid Glass"><br><sub>Liquid Glass</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/themes/xcube-360.webp" alt="Xcube 360"><br><sub>Xcube 360</sub></td>
<td width="50%" align="center"><img src="site/img/themes/gamestation.webp" alt="Gamestation"><br><sub>Gamestation</sub></td>
</tr>
</table>

## Everything inside

<details open>
<summary><b>And all of this, free</b></summary>

- Record past programmes from catch-up, and pick up an interrupted download where it stopped
- Match frame rate: in full screen the TV switches to the video's rate, so 25 fps plays at 50 Hz and 59.94 fps at 59.94 Hz
- Your last channel and part-watched films and series on the Android TV home screen (Google TV's Play Next row, Projectivy and other launchers that show app channels)
- Keep the category list on the left of the guide, all the time
- Event and PPV channels with no guide show their name as the programme; set any channel this way from its menu
- Copy a category's channels into another category
- The playlist name in the guide and player, for more than one playlist
- Long programme descriptions scroll in the guide header, after a delay you choose
- OK opens full screen in one press, skipping the preview, if you prefer
- SportsHub game reminders: a popup 5 minutes before a team you follow plays. And a spoiler-free mode that hides scores, results and match events
- Hide the Movies and Series tabs if you only watch live TV
- Live pause and rewind: pause a live channel, rewind and fast-forward at 2x, 3x and 4x, and jump back to LIVE (15, 30 or 60 minutes; off by default)
- A step-by-step first run: languages and countries first, well-known channels for your country as your first favourites, and a summary of what loaded. Or restore a backup, or sync from another box
- Next episode with an auto-play countdown, and Skip intro on Plex, Jellyfin and Emby
- An external player for movies and series, or for a live channel from its menu
- SportsHub: live scores, fixtures, line-ups and tables, with the channels in your playlist that are showing each game. Pick your sports, favourite teams and competitions, or hide the tab if you don't follow sport
- Multi-Watch: up to four live channels on screen at once, as tiles or picture in picture, added from the player's menu, SportsHub or an arrow key
- Your Plex, Jellyfin and Emby libraries, and the movie and series catalogs of your Stremio add-ons (with an account, or by add-on URL), next to your playlist's. Sign in with a code, pick the libraries, and later updates fetch only what changed
- SMB / NAS network shares: folders become categories, S01E02-style files become series, the rest become movies
- Continue watching that works both ways with Plex, Jellyfin, Emby and Stremio: start a film here and finish it in the app on your phone
- Stremio's Choose source lists every direct link the add-ons offer; Plex subtitle files (.srt, .ass, .vtt) show in the player
- Reminders: a popup two minutes before a programme starts, with Watch or Dismiss
- One Favourites list and one Continue watching for every playlist and media server you use
- Parental controls: a PIN and backup word, locks by rating, by category or by channel, and you choose how long an unlock lasts
- Add or edit a playlist from your phone: scan the QR code on the TV and type the login there. Your passwords are never sent to the phone
- Search the TV guide: programmes on now and later, then watch or record in one press
- Sort channels by the playlist's order, A–Z or your own order, and give channels your own numbers
- See when a playlist's subscription expires and how many connections are in use (Xtream)
- Show channels by name, by logo or both, choose the logo size, with wide channel names if you want them, and pick the text size that suits your TV
- Mark the playing channel with ▶ in the TV guide
- Sort movies and series by the playlist's order, A–Z or recently added
- Playlists and media servers update in the background, every 6, 12, 24 or 48 hours
- Channel and Page Up/Down move a whole screen at a time; hold Back in the guide for the other Back action, or go full screen on its own after a few minutes
- The ability to add several playlists, not just one. Choose between Xtream logins, M3U links and Stalker portals (beta), give each your own name, and use several at once: their categories sit together in one list
- Merge duplicate channels: HD, 4K and RAW copies of a channel become one, playing the best version – within each category or across them, and only for the playlists you choose
- Catch-up TV: watch programmes that have already aired, on channels where your provider keeps them, or restart the one that's on. Search finds them, and a Catch-up list shows the channels that have it
- English, French, Spanish, Polish, Dutch, German, Italian, Portuguese, Turkish, Romanian, Greek, Swedish and Albanian
- Channel logos from open-source sets, your playlist, the TV guide or your own logo pack. You choose which source channels use first, second or third
- The ability to record shows to local storage, external storage or network storage
- Backup and restore, to a folder, a network share or your own Google Drive. Logins are only saved if you tick the box
- Sync between your boxes, at home or in another house through your own Google Drive: set one as the master and the others copy its playlists, logins and settings each time IMD TV opens and every 6 hours. Pair each box once with a code
- Live TV, Movies and Series switches for each playlist, so you only load what you watch
- The ability to start the application when your TV box starts
- DRM channels: M3U channels protected with ClearKey or Widevine play too
- Recently watched channels, one press away
- An open-source guide, built in – if you want it. No more creating your own guides
- The ability to choose the priority of EPGs: the open-source guide, your playlist's guide or EPG sources you add yourself (typed on the TV or sent from your phone). Pick or remove the guide for any single channel
- Keep up to 14 days of guide, past and upcoming
- Plays HLS, DASH and MPEG-TS streams, with a custom user agent per playlist if your provider needs one
- Subtitles on live TV, including the CEA-608/708 closed captions US channels carry
- Choose what each arrow key does while watching: next or previous channel, back through watched channels, the guide, categories and more
- Audio sync, for all channels or saved per channel, and a choice of how long to buffer before playing
- Aspect ratio in the player: Auto, 16:9, 4:3 or Fill
- An on-screen clock, 12- or 24-hour and also while you watch, and an optional connection ping
- One-click updates, with a short “what's new” after each one

</details>

### Set it up your way

<details>
<summary><b>Playlists</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/playlists-0.webp" alt="Settings, Playlists & Servers: Playlists and Media Servers"><br><sub>Settings, Playlists & Servers: Playlists and Media Servers</sub></td>
<td width="50%" align="center"><img src="site/img/settings/playlists-1.webp" alt="Settings, Playlists: add or update playlists, and your playlists"><br><sub>Settings, Playlists: add or update playlists, and your playlists</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/playlists-2.webp" alt="Settings, a playlist's page: Use this playlist and switches for Live TV, Movies and Series"><br><sub>Settings, a playlist's page: Use this playlist and switches for Live TV, Movies and Series</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Media servers</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/media-servers.webp" alt="Settings, Media Servers: Plex, Jellyfin, Emby, Stremio, SMB / NAS, and how often to update them"><br><sub>Settings, Media Servers: Plex, Jellyfin, Emby, Stremio, SMB / NAS, and how often to update them</sub></td>
<td width="50%" align="center"><img src="site/img/settings/plex-link.webp" alt="Add Plex server: a code to enter at plex.tv/link, and a QR code"><br><sub>Add Plex server: a code to enter at plex.tv/link, and a QR code</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/jellyfin-add.webp" alt="Add Jellyfin server: type the server address"><br><sub>Add Jellyfin server: type the server address</sub></td>
<td width="50%" align="center"><img src="site/img/settings/jellyfin-quickconnect.webp" alt="Add Jellyfin server: a Quick Connect code, or sign in with username and password"><br><sub>Add Jellyfin server: a Quick Connect code, or sign in with username and password</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/stremio-page.webp" alt="Settings, Stremio: add a Stremio account, or add-ons by URL"><br><sub>Settings, Stremio: add a Stremio account, or add-ons by URL</sub></td>
<td width="50%" align="center"><img src="site/img/settings/stremio-add.webp" alt="Add Stremio account: a code to enter at link.stremio.com, and a QR code"><br><sub>Add Stremio account: a code to enter at link.stremio.com, and a QR code</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>TV guide</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/guide-1.webp" alt="Settings, TV Guide (EPG): Sources, with EPG sources and the three guide priorities"><br><sub>Settings, TV Guide (EPG): Sources, with EPG sources and the three guide priorities</sub></td>
<td width="50%" align="center"><img src="site/img/settings/guide-2.webp" alt="Settings, TV Guide (EPG): Missing Guides, borrow guide and event channels: name as guide"><br><sub>Settings, TV Guide (EPG): Missing Guides, borrow guide and event channels: name as guide</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/guide-3.webp" alt="Settings, TV Guide (EPG): Updates, update now, update every, on app start and when the playlist changes"><br><sub>Settings, TV Guide (EPG): Updates, update now, update every, on app start and when the playlist changes</sub></td>
<td width="50%" align="center"><img src="site/img/settings/guide-4.webp" alt="Settings, TV Guide (EPG): Storage, upcoming and past days to keep, and clear guide data"><br><sub>Settings, TV Guide (EPG): Storage, upcoming and past days to keep, and clear guide data</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Channels and categories</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/channels-1.webp" alt="Settings, Channels: Manage and Merging"><br><sub>Settings, Channels: Manage and Merging</sub></td>
<td width="50%" align="center"><img src="site/img/settings/channels-2.webp" alt="Settings, Channels: Merging and Logos & Names"><br><sub>Settings, Channels: Merging and Logos & Names</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/channels-3.webp" alt="Settings, Channels: Logos & Names, logos, name clean-up, channel numbers and channel display"><br><sub>Settings, Channels: Logos & Names, logos, name clean-up, channel numbers and channel display</sub></td>
<td width="50%" align="center"><img src="site/img/settings/categories-1.webp" alt="Settings, Categories: Manage, languages, your categories, provider categories and name clean-up"><br><sub>Settings, Categories: Manage, languages, your categories, provider categories and name clean-up</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/categories-2.webp" alt="Settings, Categories: Category List, recently watched, A–Z, other playlists and genres"><br><sub>Settings, Categories: Category List, recently watched, A–Z, other playlists and genres</sub></td>
<td width="50%" align="center"><img src="site/img/settings/manage-categories.webp" alt="Manage Provider Categories: Live, Movies and Series, each opening its own list of categories"><br><sub>Manage Provider Categories: Live, Movies and Series</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Playback, recording, movies and series</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/live-tv-1.webp" alt="Settings, Live TV: Playing and TV Guide"><br><sub>Settings, Live TV: Playing and TV Guide</sub></td>
<td width="50%" align="center"><img src="site/img/settings/picture-1.webp" alt="Settings, Picture & Sound: Picture, Sound and Playback"><br><sub>Settings, Picture & Sound: Picture, Sound and Playback</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/recording.webp" alt="Settings, Recording & Live Pause: Live Pause and Storage"><br><sub>Settings, Recording & Live Pause: Live Pause and Storage</sub></td>
<td width="50%" align="center"><img src="site/img/settings/home-1.webp" alt="Settings, Home: the rows on Home and their order"><br><sub>Settings, Home: the rows on Home and their order</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/recording-3.webp" alt="Settings, Recording & Live Pause: Timing"><br><sub>Settings, Recording & Live Pause: Timing</sub></td>
<td width="50%" align="center"><img src="site/img/settings/movies-series-1.webp" alt="Settings, Movies & Series: Automatic Library, auto-play next episode and TMDB ratings"><br><sub>Settings, Movies & Series: Automatic Library, auto-play and TMDB</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Appearance and app behaviour</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/appearance-1.webp" alt="Settings, Appearance: App, Live TV and Movies & Series"><br><sub>Settings, Appearance: App, Live TV and Movies & Series</sub></td>
<td width="50%" align="center"><img src="site/img/settings/appearance-2.webp" alt="Settings, Appearance, App: Theme, Menu & Top Bar and Reset"><br><sub>Settings, Appearance, App: Theme, Menu & Top Bar and Reset</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/appearance-live-tv-1.webp" alt="Settings, Appearance, Live TV: Guide Layout"><br><sub>Settings, Appearance, Live TV: Guide Layout</sub></td>
<td width="50%" align="center"><img src="site/img/settings/appearance-live-tv-2.webp" alt="Settings, Appearance, Live TV: Channel Names and Playlist Name"><br><sub>Settings, Appearance, Live TV: Channel Names and Playlist Name</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/appearance-live-tv-3.webp" alt="Settings, Appearance, Live TV: Text"><br><sub>Settings, Appearance, Live TV: Text</sub></td>
<td width="50%" align="center"><img src="site/img/settings/remote-1.webp" alt="Settings, Remote Control: Full Screen and TV Guide"><br><sub>Settings, Remote Control: Full Screen and TV Guide</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/remote-2.webp" alt="Settings, Remote Control: TV Guide and App"><br><sub>Settings, Remote Control: TV Guide and App</sub></td>
<td width="50%" align="center"><img src="site/img/settings/app-1.webp" alt="Settings, App: Android TV and General"><br><sub>Settings, App: Android TV and General</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>SportsHub</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/sportshub-1.webp" alt="Settings, SportsHub: Games and Preview"><br><sub>Settings, SportsHub: Games and Preview</sub></td>
<td width="50%" align="center"><img src="site/img/sportshub-teams.webp" alt="SportsHub, Favourite teams: pick teams league by league"><br><sub>SportsHub, Favourite teams: pick teams league by league</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Parental controls</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/parental.webp" alt="Settings, Parental Controls: a PIN for rated programmes and locked categories"><br><sub>Settings, Parental Controls: What's Locked and PIN</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Backup and sync</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/settings/backup-1.webp" alt="Settings, Backup & Sync: Backup & Restore and Sync"><br><sub>Settings, Backup & Sync: Backup & Restore and Sync</sub></td>
<td width="50%" align="center"><img src="site/img/settings/backup-2.webp" alt="Backup & Restore: back up now, backup folder and restore"><br><sub>Backup & Restore: back up now, backup folder and restore</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/settings/sync.webp" alt="Settings, Sync: role, off, master or follower"><br><sub>Settings, Sync: role, off, master or follower</sub></td>
<td width="50%" align="center"><img src="site/img/settings/about-1.webp" alt="Settings, About: version, website, source, licence and contact"><br><sub>Settings, About: version, website, source, licence and contact</sub></td>
</tr>
</table>

</details>

## Known limitations

<details>
<summary><b>Media servers</b></summary>

- Media servers (Plex, Jellyfin, Emby, Stremio and SMB / NAS) aren't in backup files. After restoring a backup, add them again under Settings › Media servers.
- The first add of a very large server downloads the whole library and can take 10 minutes or more on a busy shared
  server. Later updates fetch only what changed.
- Skip intro works with Plex, Jellyfin and Emby, and only for episodes whose server says where the intro is. On Plex, a
  chapter named as the intro counts too. Series from your IPTV provider, SMB / NAS and Stremio have no Skip intro: the app
  doesn't read chapters inside video files.

</details>

<details>
<summary><b>Stremio</b></summary>

- Only direct links (http/https) play. Torrent streams would need a torrent engine, which the app doesn't have, so a title
  whose add-ons offer only torrents can't be played.
- Play takes the first direct link the add-ons give, in your Stremio account's add-on order. Use Choose source to pick another.
- Each catalog is capped at 500 titles, and Continue watching shows only titles in the catalogs you picked.

</details>

<details>
<summary><b>Recording</b></summary>

- A box in deep standby may not wake for a scheduled recording; it is then marked "Missed". If the box wakes while the
  programme is still on, the rest is recorded.
- Recording one channel while watching another needs two connections from your provider. Xtream logins report their
  limit and the app asks before it stops one; with M3U playlists and Stalker portals the app just tries, and the recording fails if the
  provider refuses a second stream. (Recording the channel you're watching needs two connections too.)
- Internal storage on small boxes holds only a few hours (a Chromecast with Google TV: about 2 hours of HD). Use a USB
  drive or a network share.
- Recordings on the box or a USB drive are removed if you uninstall the app (they live in the app's own folder; on a
  USB drive that's `Android/data/org.imdtv.iptvtv/files/Recordings`). Network-share recordings stay.
- DASH and encrypted streams can't be recorded. Recordings are saved as received (`.ts`), not converted.
- Live pause and rewind (off by default) keeps the channel on the device's storage: about 4 GB an hour in HD, less when storage is short.
  MPEG-TS and HLS channels only; not DASH, DRM, or HLS with separate audio or subtitles. An HLS channel plays in one quality while it's on.

</details>

<details>
<summary><b>SportsHub and Multi-Watch</b></summary>

- Scores come from ESPN's public feeds and are only fetched while SportsHub is open.
- Each Multi-Watch tile is its own stream, so four tiles need four connections from your provider. Some boxes can't
  decode four HD channels at once; a tile that can't play shows its error.
- Emby and Stremio are untested by us so far. Please report how they go.

</details>

# Windows, macOS and Linux

<p align="center"><img src="site/img/desktop/guide.webp" width="100%" alt="The guide on a computer, with the channel playing top right"></p>

The same guide, themes, Movies & Series, SportsHub, Multi-Watch and recording as on the TV, with mouse and keyboard. This is
the first beta.

## Install on your computer

<details open>
<summary><b>Windows 10 or 11</b></summary>

1. Download [IMD-TV-Setup.exe](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-Setup.exe) and open it.
2. If Windows says "Windows protected your PC", choose **More info › Run anyway**. The app isn't signed with a paid certificate.
3. Follow the installer. It doesn't need an administrator. IMD TV is then in the Start menu.

> [!NOTE]
> **"Smart App Control blocked an app"?** That Windows 11 feature blocks apps that aren't signed, and can't make an exception
> for one app. IMD TV only runs with it turned off, in **Windows Security › App & browser control › Smart App Control
> settings**. That lowers protection for the whole PC, and some versions of Windows 11 can't turn it back on without a reset.
> If you'd rather keep it on, please wait for a signed version: we're looking into it.

Without installing: unzip [IMD-TV-windows.zip](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-windows.zip) and open `imd-tv.exe`.

</details>

<details>
<summary><b>Mac with Apple silicon, macOS 15 or newer</b></summary>

1. Download [IMD-TV-macos-arm64.zip](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-macos-arm64.zip) and unzip it.
2. Move **IMD TV** to **Applications** and open it.
3. If macOS blocks it: open **System Settings › Privacy & Security**, scroll down and choose **Open Anyway**. You only do this once.

</details>

<details>
<summary><b>Ubuntu 24.04, Mint 22, Debian 13 or newer</b></summary>

Download [IMD-TV-amd64.deb](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-amd64.deb), then in the folder it's in:

```sh
sudo apt install ./IMD-TV-amd64.deb
```

</details>

<details>
<summary><b>Fedora, openSUSE Tumbleweed</b></summary>

Download [IMD-TV-x86_64.rpm](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.rpm), then in the folder it's in:

```sh
sudo dnf install ./IMD-TV-x86_64.rpm                            # Fedora
sudo zypper install --allow-unsigned-rpm ./IMD-TV-x86_64.rpm    # openSUSE
```

</details>

<details>
<summary><b>Arch, CachyOS, Manjaro</b></summary>

Download [IMD-TV-x86_64.pkg.tar.zst](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.pkg.tar.zst), then in the folder it's in:

```sh
sudo pacman -U IMD-TV-x86_64.pkg.tar.zst
```

</details>

<details>
<summary><b>Any other Linux as new as those (AppImage)</b></summary>

Download [IMD-TV-x86_64.AppImage](https://github.com/majorleeevil/imd-tv/releases/download/desktop-v0.1.0/IMD-TV-x86_64.AppImage), then in the folder it's in:

```sh
chmod +x IMD-TV-x86_64.AppImage
./IMD-TV-x86_64.AppImage
```

Nothing is installed.

</details>

**Then** add your Xtream login, M3U link or Stalker portal. Already on your TV? Restore a backup from your TV box, or follow
it, and your playlists come along.

**Updates:** the app tells you when there's a new version, and installs it if you say so.

## See it on a computer

<table>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/player.webp" alt="The player, with buttons for the next and previous channel"><br><sub>The player, with buttons for the next and previous channel</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/movies.webp" alt="Movies"><br><sub>Movies</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/film.webp" alt="A film's page"><br><sub>A film's page</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/series.webp" alt="Series"><br><sub>Series</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/series-page.webp" alt="A series' page"><br><sub>A series' page</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/backup.webp" alt="Backup &amp; Sync: your TV boxes can follow this computer"><br><sub>Backup &amp; Sync: your TV boxes can follow this computer</sub></td>
</tr>
</table>

<details>
<summary><b>All ten themes</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/guide.webp" alt="Celestial Glass"><br><sub>Celestial Glass</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/stream.webp" alt="Celestial Stream"><br><sub>Celestial Stream</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/q.webp" alt="Celestial Q"><br><sub>Celestial Q</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/plus.webp" alt="Celestial +"><br><sub>Celestial +</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/retro.webp" alt="Celestial Retro"><br><sub>Celestial Retro</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/friend.webp" alt="TV Friend"><br><sub>TV Friend</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/teletext.webp" alt="Teletext"><br><sub>Teletext</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/liquid.webp" alt="Liquid Glass"><br><sub>Liquid Glass</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/xcube.webp" alt="Xcube 360"><br><sub>Xcube 360</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/gamestation.webp" alt="Gamestation"><br><sub>Gamestation</sub></td>
</tr>
</table>

</details>

<details>
<summary><b>Settings</b></summary>

<table>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/playlists.webp" alt="Playlists &amp; Servers"><br><sub>Playlists &amp; Servers</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/home.webp" alt="Home"><br><sub>Home</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/live.webp" alt="Live TV"><br><sub>Live TV</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/guide.webp" alt="TV Guide (EPG)"><br><sub>TV Guide (EPG)</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/channels.webp" alt="Channels &amp; Categories"><br><sub>Channels &amp; Categories</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/vod.webp" alt="Movies &amp; Series"><br><sub>Movies &amp; Series</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/recording.webp" alt="Recording &amp; Live Pause"><br><sub>Recording &amp; Live Pause</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/picture.webp" alt="Picture &amp; Sound"><br><sub>Picture &amp; Sound</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/appearance.webp" alt="Appearance"><br><sub>Appearance</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/theme.webp" alt="Appearance › App"><br><sub>Appearance › App</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/keyboard.webp" alt="Keyboard: choose your own keys"><br><sub>Keyboard: choose your own keys</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/parental.webp" alt="Parental Controls"><br><sub>Parental Controls</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/sports.webp" alt="SportsHub"><br><sub>SportsHub</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/app.webp" alt="App"><br><sub>App</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="site/img/desktop/settings/backup.webp" alt="Backup &amp; Sync"><br><sub>Backup &amp; Sync</sub></td>
<td width="50%" align="center"><img src="site/img/desktop/settings/about.webp" alt="About"><br><sub>About</sub></td>
</tr>
</table>

</details>

<sub>The channels and series are made up. The films are [Blender Studio's open movies](https://studio.blender.org/films/), CC BY.</sub>

## Known limitations on a computer

- It has had little use on real PCs and Macs so far. Please [report](https://github.com/majorleeevil/imd-tv/issues) what
  goes wrong, with your system and graphics card.
- It needs a graphics driver with OpenGL. If it doesn't open, update the driver; in a virtual machine, turn on 3D acceleration.
- On Linux, please report it too if a channel plays but the video stays black.
- Backup to Google Drive and Widevine channels are only on Android TV.

# About IMD TV

## Free forever, private by default

You'll never pay for IMD TV: no subscription, no in-app purchase and no locked feature. No accounts, no ads, no analytics, and logins are encrypted on the device. If it's
useful to you, you can [buy me a coffee](https://ko-fi.com/majorleeevil), entirely optional.

Questions or problems: join the [Discord](https://discord.gg/NBFDxWsFPS) for help and guides, email support@imd-tv.com, or open a [GitHub issue](https://github.com/majorleeevil/imd-tv/issues).

## Code signing policy

The Windows app isn't signed yet. We've applied to [SignPath Foundation](https://signpath.org), which signs open-source
projects for free. If they accept, this is how it will work:

- **What is signed:** only the IMD TV app and its installer, built by GitHub Actions from the code in this repository. Other
  projects' files in the package, such as mpv, aren't signed by us.
- **Who decides:** [majorleeevil](https://github.com/majorleeevil) maintains the project, reviews changes from others, and
  approves each release by hand before it's signed.
- **Privacy:** the app has no analytics, and contacts other services only for the features you use and to check for updates.
  They are listed in the [privacy policy](https://imd-tv.com/privacy.html).

## For developers

<details>
<summary><b>Build from source</b></summary>

The desktop app has [its own page](desktop/README.md). For the Android app you need JDK 17 and the Android SDK (platform 35), or Android Studio.

```sh
./gradlew assembleRelease   # app/build/outputs/apk/release/app-release.apk
./gradlew testDebugUnitTest # unit tests
```

Release builds are signed with the key described in `~/.config/iptv-tv/keystore.properties` (path overridable with
`IPTV_KEYSTORE_PROPERTIES`); without it they fall back to the debug key.

</details>

## Licence

Copyright (C) 2026 Jonathan Whittall. [GPL-3.0](LICENSE), see [NOTICE](NOTICE). You may use, study, change and share IMD TV; shared changes must stay under the same licence.

### Credit

If IMD TV helps your project, whether you use its code, design, features or ideas, please credit it. A line in
your README or About screen is plenty, for example:

> Based on / inspired by [IMD TV](https://github.com/majorleeevil/imd-tv) by majorleeevil.

If you copy the code itself, the GPL also requires you to keep the existing copyright and licence notices.
