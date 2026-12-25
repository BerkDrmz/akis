# User guide

Short guides to get to know Akış. If something goes wrong, see the **Troubleshooting** guide; the full list of shortcuts is on the **Keyboard shortcuts** page.

## Why Akış? {#neden}

Your browser downloads files too; Akış adds this:

- **Speed**: it splits a file into parts and downloads them at once. The gain is large where a site limits each connection; if your internet is already full, there is no gain.
- **It doesn't start over**: if the connection drops or the computer shuts down, it continues where it stopped (when the site allows it).
- **Videos and music**: paste the address of a video page and choose the quality, or only the audio.
- **Order**: all downloads are in one list; you can download at night and limit the speed.

If you download a small file now and then, the browser is enough. For large files, videos or many files, Akış makes it easier.

## Simple and advanced view {#gorunum}

Akış opens in the simple view: the link box, **Download video**, **Menu** and the list. The button on each row says what you can do now (**Pause**, **Resume**, **Open**); **⋯** opens the other actions.

**Menu → Advanced view** brings the sidebar, queues, categories, the list with columns and the details panel. Clear **Settings → Advanced view** to go back to the simple view. Both views show the same downloads; nothing is lost when you switch.

## What do you want to do? {#tarifler}

The shortest way to do common tasks. The button under each recipe opens the right window or setting directly. The **⌘K** / **Ctrl+K** command palette finds these recipes too: just type "night" or "slow".

### Download a file

Paste the link into the box at the top, press **Enter**, then press **Start** in the window that opens. [Add a link →](akis:add)

### Download several files

Paste the links separated by spaces and press **Download**. The window shows links that can't be added before adding. [Add a link →](akis:add)

### Download overnight, ready in the morning

Add the link; in the file info window, under **When**, choose **Tonight** (02:00) or **Pick a time…** and press **Schedule**. For several links, choose **Tonight (02:00)** or **Pick a time…** in the list at the bottom. The downloads wait in a queue named "At 02:00" and start then; your Mac must be awake and Akış open at that time. [Add a link →](akis:add)

### Keep my internet usable while downloading

Press the speed button at the right of the status bar and choose **1 MB/s**, **5 MB/s**, or **Custom**. Time windows and the quota are in Settings. [Open speed limit →](akis:throttle)

### Slow down only this download

In the download's progress window, open **Details** → **Speed limit** and press a button such as **1 MB/s**; for another value, type MB/s in the box and press **Apply**.

### Pause and resume later

Press **Pause** on the row in the list, then **Resume**; or press **Pause** in the progress window.

### "The file changed on the server" error

Press **Download from scratch** in the progress window or on the error card. [Why does this happen? →](akis:help-bastan)

### How many files download at once

Switch to **Menu → Advanced view**. Right-click the queue in the sidebar, or open the ▾ menu next to **Start queue**; choose **At a time** → a number.

### Shut down the computer when everything is done

Switch to **Menu → Advanced view**. Right-click the queue in the sidebar, or open the ▾ menu next to **Start queue**; choose **When … finishes** → **Shut down the computer**. A 60-second countdown runs first.

### Download from an unencrypted (http://) site

Press **Allow this site** on the error card; only that site is allowed. To allow all sites, go to Settings → Connections. [Open connection settings →](akis:connections)

### Change the language

Settings → **General** → **Language**. [Open general settings →](akis:general)

### Clear finished downloads from the list

On the **Finished** tab, press **Clear list** (**Remove finished** in the advanced view). The files stay on disk.

### Find a downloaded file

Press the folder button on the row, or **Show in Finder** (Windows: **Show in folder**) in the "Download complete" window.

## First download {#ilk}

1. Copy the file's link in your browser.
2. Paste it into the link box at the top of Akış. **⌘L** / **Ctrl+L** jumps to the box.
3. Press **Download**.
4. In the window that opens, check the file's name and size and press **Start**.

You can paste several links at once, separated by spaces. You can also drag and drop a link, or text that contains links, onto the window.

The download appears in the list with its progress, speed and time left. When it is done, press **Open**.

## File info window {#dosya-bilgisi}

To see a file's name, size, and destination before adding it:

1. Open [General settings](akis:general) and turn on **Show the file info window when adding**.
2. Add a link. Akış asks the server and opens the window.
3. If needed, change the **File name**, **Folder**, **Category**, **Queue**, and **Note**.
4. **Start** (**⌘↵** / **Ctrl+Enter**) downloads right away; **Later** adds it to the selected queue without starting it.

If the window says **Resumable**, the download can be stopped and will continue where it left off; if it says **Not resumable**, stopping it means starting over.

## Adding in bulk {#toplu}

Press **⌘N** / **Ctrl+N**, or open the [Add link](akis:add) window. There are three ways to add:

- **Links**: paste a plain list, a forum post, or HTML; Akış finds the addresses in it. Check the ones you want to add.
- **Pattern**: for numbered files. Example: `https://site.com/galeri/foto[001-120].jpg` produces 120 addresses, from 001 to 120. **Digits** sets the zero padding.
- **List file**: an IDM `.ef2` file, or a `.txt` with one address per line. You can also drop the file onto the window.

You can save the downloads in the list as `.ef2` or text with **Export** and add them again on another computer.

## Managing downloads {#liste}

- Select a row and use **Resume**, **Pause**, or **Remove** in the toolbar; the **Space** key pauses or resumes the selected items.
- The right-click menu (or **Shift+F10**) has open, show in Finder, rename (**F2**), move to another folder, add to queue, and properties.
- What a double-click does is set in [General settings](akis:general) under **When double-clicking in the list**.
- Search with **⌘F** / **Ctrl+F**; filter with the funnel button, and sort by clicking a column header.
- Choose columns with the column button at the top right, and drag their edges to resize them. Columns, sorting, the sidebar, and the window position stay the same the next time you open Akış.
- To remove finished downloads from the list in one go, use **Remove finished**; the files stay on disk.

## Queues and scheduling {#kuyruk}

A queue downloads items one after another or at a set time.

1. In the sidebar, click **+** next to **Queues** to create a queue, or click a queue's pencil button.
2. Choose how many downloads run **at the same time**.
3. Under **Schedule**, set the start and stop time for **Once**, **Every day**, or **Selected days**.
4. Choose what happens **when the queue finishes**: do nothing, open a file, quit Akış, sleep, hibernate, or shut down the computer. Actions that affect the computer count down for 60 seconds; you can cancel. You can also choose without opening the window: right-click the queue in the sidebar, or use **When … finishes** in the ▾ menu next to **Start queue** on the toolbar. When an action is set, a small icon appears next to the ▶ button.
5. **Save**.

You can move downloads onto a queue by dragging them from the list. To start a queue right away, use the ▶ button next to it.

In the **Synchronization** queue, finished downloads stay in the list.

The scheduler only works while Akış is open. If the computer is asleep at that time, the queue doesn't start. On macOS, after you save a start time, **Wake from sleep → Set…** appears in the queue window: the computer wakes 1 minute before the queue. The system asks for an administrator password; Akış never sees it. On Windows, **Set** needs no administrator approval, but the wake-up only works while Akış is open (the tray is enough); "Allow wake timers" must be on in Windows power options. For details, see [The scheduled queue didn't run](akis:help-zamanlayici).

## Categories {#kategori}

Akış puts each file into a category by its type (Compressed, Documents, Video…). Click a category in the sidebar to see only its downloads.

In the [Edit categories](akis:categories) window, each category has:

- **File types**: which extensions belong to this category.
- **Sites**: files from these sites go into this category regardless of type.
- **Folder**: if **Save to the category's folder, if it has one** at the top of the window is on, files are saved here. When it's off, everything goes to the general download folder.

You can also add a new category from the file info window.

## Speed and site rules {#site}

In the [Connections and site rules](akis:connections) window:

- **Default number of connections**: how many connections one download opens at the same time. Akış learns what works well on each server; they appear in the **Learned servers** list.
- **Adjust the number of connections automatically** (on by default): while downloading, Akış tries more connections. It goes up to 16 if that makes the download faster, goes back down if it doesn't, and remembers the good number for that site. If you set the default below 8, Akış won't raise it.
- **Site rules**: the number of connections, browser identity, request headers, or proxy for a site. Order matters: put the narrow rule above the broad one.
- **When the same link is added again**: ask, open / resume the existing one, download a new copy, or replace the old one.

If a server says it supports HTTP/3, Akış tries it on the next download; if that fails, it goes back to HTTP/2 by itself. When a proxy or network adapter is selected, HTTP/3 is not used, so traffic always takes the path you chose.

For proxy and DNS, see [Network settings](akis:network).

## Sites that require sign-in {#giris}

If a server asks for a username and password, Akış asks you; the file info window also has **User** and **Password** fields.

- On macOS, the password is kept in Keychain; on Windows and Linux, in the system's password store. It is not written to Akış's database.
- The password is sent only over an encrypted (HTTPS) connection, and only to the site it was saved for.
- You can see saved sign-ins under [General settings](akis:general) and delete them with **Forget**.

For sites that need cookies, you can add a `Cookie:` line under **Request headers** in the download's settings.

**SFTP servers** (`sftp://user@server/path/file`): Akış uses your computer's OpenSSH and signs in only with an SSH key (ssh-agent or a key under `~/.ssh`); it never asks for a password. For safety it only connects to servers you already know: before the first connection, run `ssh user@server` once in Terminal and verify the server key. A paused download resumes where it left off.

## Running in the menu bar {#arka-plan}

[General settings](akis:general) → **Startup and window**:

- **Keep running in the menu bar when the window is closed**: when you close the window, downloads, queues, and the scheduler keep going. To quit, choose "Quit Akış" from the menu bar icon, or press **⌘Q**.
- **Open at login**: Akış starts when the computer starts, without opening a window.
- **Show / hide window shortcut**: a shortcut that works from any app.

Clicking the menu bar icon opens a small panel showing the downloads in progress.

**Mini window** (**⌥⌘M**, **Ctrl+Alt+M** on Windows): a small window that stays on top and shows the speed and progress of current downloads. You can also open it from **Menu** (**Tools** in the advanced view) or by right-clicking the menu bar icon. Drag it anywhere; it remembers its place, and if you leave it open it comes back with Akış. The button on each row pauses and resumes the download.

## Moving your settings {#tasima}

[General settings](akis:general) → **Move settings**: preferences, network settings, site rules, and categories are written to a file or to the clipboard. Import them from the same place on the other computer; before they are applied, you see what will change.

Passwords, site sign-ins, approved certificates, and the shortcut are not moved.

**Portable mode**: create a folder named `akis-data` next to the Akış program. When Akış sees it, it writes its database, downloads, and cache there and leaves no trace on the computer. In this mode, passwords are not saved; they are forgotten when Akış quits.

## Browser extension, video and BitTorrent {#medya}

- **Browser extension**: open **Settings** (⌘,) → **Browser & video** → **Browser extension**, press **Connect** next to your browser and follow the three steps on screen; the row then says **Connected**. It stays installed in Chrome, Edge, Brave, Opera, Vivaldi and other Chromium browsers. Firefox only keeps it until it closes; repeat the last two steps after opening it again. The Safari extension comes inside Akış: turn it on under **Extensions** in Safari's settings and allow it on all websites.
- **Files in the browser**: the extension hands the file to Akış, and removes the browser's copy once Akış is really downloading. If a site only serves the file to the browser (one-time links, forms), the download continues there. Hold **Alt/Option** while clicking to keep Akış out of it.
- **Download button on videos**: turn on **Settings → Download button next to videos** in the extension panel. It sits next to the like button on YouTube and in the corner of the video elsewhere; click it to see the qualities and sizes.
- **Downloading videos**: paste the address of the video page into the top bar (or press **Download video**). Akış shows the title, cover and available qualities; pick one and press **Download**. The video joins the list: you see its progress and can pause, resume or queue it. On first use the window installs the free tools it needs (yt-dlp, FFmpeg, Deno) from their official sources with one button. Subtitles, downloading only a part, audio language and videos that need sign-in are under **More options**.
- **Playlists and live streams**: in the tabs of the same window. Selected videos are added to the main queue and download in turn; live streams are recorded until you stop.
- **Image galleries**: on sites such as Imgur, Flickr or Pixiv, paste the address of the album, profile or post into the top bar and press **Download**. The gallery is one row in the list ("37 of 120 images"); you can pause, resume and queue it, and the images go into their own folder. Give the same address again later to get only the new images. The free tool it needs (gallery-dl) is installed with one button on first use. The image limit and sites that need sign-in are under **More options**.
- **BitTorrent and Magnet**: in the advanced view, use **Tools → BitTorrent, Magnet & RSS** to add `.torrent` files or `magnet:` links, pick individual files, download in order, and configure RSS feeds.
- **Watching a torrent video while it downloads**: in the torrent's **Files** tab, press **Watch** next to the video. If the file has arrived, it simply opens; otherwise it starts downloading in order and opens in your player, and skipping ahead downloads from there. IINA, VLC or mpv is used if installed; if not, MP4 and MOV open in QuickTime Player. MKV and AVI need VLC or IINA (both free). **Address** copies the stream address for another player; it only works on this computer.
- **File priority in torrents**: in a torrent's **Files** tab, pick **High / Normal / Low** next to each file. High goes first, low goes last.
- **Watched folder**: choose a folder in the same window's **Settings & Security** tab; any `.torrent` file you put there from then on is added within seconds. Off by default. Files already in the folder are not added, and your files are left as they are.
- **Download a whole folder**: **Menu → Find the files on a page…** (**Tools → Link grabber…** in the advanced view, **⇧⌘G**) crawls web pages, "Index of", FTP and WebDAV (`davs://server/folder/`) folders with their subfolders and lists the files with sizes as folder packages; add the ones you pick. A WebDAV password given in the address is moved to the keychain; it is never sent over plain `dav://`.

## Speed limits, automation and sync {#ileri}

The advanced features in this section (BitTorrent and RSS, automation, remote control, the rule engine, WASM plugins, encrypted sync, statistics, the server map) are hidden from menus at first. To see them, turn on **Settings** → **General** → **Advanced view**. A feature you use (for example a torrent you added or the API you turned on) shows up even when this is off, and hidden features keep working.

- **Speed limiter and quota**: configure global bandwidth caps, time-of-day schedules, and rolling N-hour data quotas in **Settings** → **Speed & scheduling** → **Speed limit & quota**, or adjust per-download limits live from the Progress window. The speed button at the right of the status bar changes the global limit in one click (Unlimited / 1 / 5 MB/s / Custom).
- **Rule pipeline and antivirus**: automatically route completed downloads, run ClamAV/Defender scans, and send ntfy/Telegram/Discord/Webhook/Email notifications in **Settings** → **Advanced** → **Rules & notifications**.
- **Encrypted sync, API and WASM plugins**: open **⌘K** or **Settings** → **Advanced** for PBKDF2 + AES-256-GCM encrypted settings sync, scoped (`Read`/`Write`/`Admin`) HTTP/WebSocket API + OpenAPI 3.1 + aria2 JSON-RPC + MCP server, and fuel-metered WASM plugins.
- **Plugin kinds**: only `.akisplugin` packages from signers you trust are installed. Three kinds work: a *site resolver* turns a link Akış doesn't know (e.g. `ipfs://`) into an HTTPS address on the plugin's allowed servers; an *importer* reads its own list format (the extension its manifest declares, e.g. `.semi`), and the [Add links](akis:add) → **List file** picker also offers that extension and hands the file to it (dropping on the window only takes `.ef2`/`.txt`/`.lst`); a *pipeline* step suggests a new name for a finished file in the same folder (**Rule engine** → **Plugin** action in a new rule). Plugins can't touch files or the network; links an importer returns still go through Akış's own checks, and a pipeline step never overwrites an existing file. Notification plugins aren't supported (use rule engine → Notify channels).
