# Troubleshooting

Problems you may run into with Akış and what you can do about them. This text is also shown in the app; links that start with `akis:` are buttons there that open the relevant window.

## A download failed {#hata}

When a download stops, it appears in the list with a red icon. Select it, and the **What happened** card in the right panel explains the cause in plain language and offers fix buttons: retry, give a new link, sign in to the site, look at the certificate, and so on.

1. Try the first button the card suggests; most problems end there.
2. If the problem is the network (site name not found, timeout, connection lost), **Test connection** tries each step separately: name lookup, connection, encrypted connection, the server's response. It shows which step fails.
3. **Details** at the bottom of the card shows the original message from the server or the system; share it when you ask for help.
4. If the address is unencrypted (`http://`), Akış does not use it. If you trust the site, **Allow this site** on the card allows just that site and retries the download; the general setting stays off. The add window has the same button. Undo it in the site rule under **Settings → Connections**.
5. If Akış itself did something unexpected, look at the log file. In the log, only the host name of addresses is written; passwords and file names are not.

[Test connection](akis:diagnose) [Show log](akis:logs)

### Akış crashed or froze

When Akış crashes, hits an internal error, or doesn't respond for 8 seconds, it writes a report and shows it to you the next time it opens. The report stays on this computer only; you can see its contents and send it if you wish. Older reports are under **General → Log and problem reports**.

[General settings](akis:general)

## A video won't download {#video}

1. **Update the tools.** Video sites change often and an outdated yt-dlp stops working. Press **Update all** in **Video tools** and try again.
2. **If the site wants you to sign in** (private, age-restricted or members-only video, or a "confirm you're not a bot" message), open **Video options** on the download and choose the browser where you are signed in to that site. Cookies are read only while downloading and are never stored in Akış.
3. **If only low quality is offered**, FFmpeg or Deno is missing: sites serve high-quality picture and sound separately, and FFmpeg joins them.
4. **If it says the video is not available**, open the page in your browser. If it doesn't play there either, the video was removed or is closed in your region.
5. DRM-protected content (such as Netflix or Disney+) is not downloaded.

[Video tools](akis:tools)

## An image gallery won't download {#galeri}

1. **If the site wants you to sign in** (Pixiv, Instagram, X and private albums), open **Gallery options** on the download and, under **More options**, choose the browser where you are signed in to that site. Cookies are read only while downloading and are never stored in Akış.
2. **If no images were found**, check that the address is an album, profile or post page. If the page doesn't open in your browser either, the gallery was removed or made private.
3. **If some images failed**, try again; images you already have are not downloaded again, only the missing ones are requested.
4. **If it says "Giving the site a break"**, you don't need to do anything. The site said it was getting too many requests (Wikimedia Commons does this); Akış waits as long as the site asks, then continues by itself, one image at a time.
5. **If the site used to work and no longer does**, update gallery-dl: press **Update all** on the **Tools** tab.

[Tools](akis:tools)

## The downloaded file is corrupt or won't open {#hasarli}

1. Right-click the file and choose **Verify integrity…**. If the server reported a checksum (MD5, SHA-256…), Akış compares it automatically when the download finishes; if it says **Checksum doesn't match**, the file was downloaded corrupted. You can also paste the checksum published on the site there and compare.
2. If the checksum doesn't match, download it again with **Restart download** before opening it.
3. If the file is very small, or a web page appears when you open it, the site may have sent a sign-in page instead of the file. Add a site sign-in, or copy a new link from the page.
4. Antivirus may have modified or quarantined the file while it was downloading or right afterward; check the antivirus history.
5. If it is on an external disk or a network drive, move the file to the computer's own disk and try again.

## The download restarted or won't resume {#bastan}

Akış never restarts a download on its own; deleting the part you have always happens because you chose **Restart download**. When it can't resume, it tells you why:

- **The file changed on the server:** The file on the server was replaced while the download was in progress. Joining old parts with the new file produces a corrupt file. Akış keeps the part you have and stops; if you want the new version, download it from the start.
- **The link has expired:** Some sites invalidate a download link after a few hours. Go back to the page, copy the link again, and paste it with **Provide new link**. Akış checks that the new link gives the same file and resumes where it left off.
- **The server doesn't send ranges:** Some servers give the file only as a single piece from start to finish. If such a download is paused or the connection drops, it can't resume. **Connections and site rules** shows these servers as "doesn't send ranges". Don't pause such downloads.
- **The server breaks split downloads:** In the download's connection settings, lower the number of connections to 1.

If only the date of the file on the server changes and the content stays the same (some mirrors do this), the option "When resuming, treat the file as the same if only the modified date differs" in **Connections and site rules** helps.

[Connections and site rules](akis:connections)

## The download is slow {#yavas}

1. Try the same file in your browser too. If it's slow there as well, the limit is most likely on the server or your connection.
2. Akış downloads a file with several connections at once (8 by default). Some servers limit connections per person; when Akış notices this, it reduces them automatically. For a site that keeps dropping or says "too many requests", lower the number of connections with a site rule; for a site that is fast per connection but slow overall, try raising it.
3. If you use a VPN or proxy, it determines the speed. In **Network settings**, check which proxy and which network adapter are used.
4. On Wi-Fi, move closer to the router or use a cable.
5. If the destination folder is on a slow USB drive or a network drive, the disk may not keep up; download to the computer's own disk first.
6. If antivirus scans every piece as it is written, speed drops.
7. If many downloads run at once, they share the bandwidth; lower the queue's **At the same time** number.

[Connections and site rules](akis:connections) [Network settings](akis:network) [Test connection](akis:diagnose)

## It doesn't catch downloads from the browser {#tarayici}

The extension works in Chromium browsers (Chrome, Edge, Brave, Opera, Vivaldi…), Firefox and Safari. Firefox removes it when it closes; in Safari, Akış must be on under **Safari → Settings → Extensions** and allowed on all websites. If browser downloads are not caught:

1. In **Settings → Browser & video → Browser extension**, check that your browser says **Connected**. If it says **Waiting for the extension**, finish the steps on screen; if the problem remains, run the check in the **Test & Repair** tab.
2. In the extension panel, check that **Settings → Let Akış download files** and the site switch under **This page** are on.
3. If the extension is unlisted, the file is smaller than the minimum size, or you held **Alt/Option** while clicking, Akış leaves the download in the browser on purpose (check **Recent decisions** in the popup).
4. If files from sites you're signed in to stay in the browser, turn on **Settings → Also download from sites I'm signed in to** in the extension panel.
5. On Linux, sandboxed Snap/Flatpak browsers may block native messaging; use **General → Watch the clipboard** or drag-and-drop as a fallback.

[General settings](akis:general)

## The scheduled queue didn't run {#zamanlayici}

1. Akış must be open at that time. To keep Akış running when you close the window, turn on **General → Keep running in the menu bar when the window is closed** (the notification area on Windows and Linux). To have it run every time the computer starts, also turn on **Open at login**.
2. If the computer is asleep at that time, the queue doesn't start. On macOS, **Wake from sleep → Set…** in the queue window wakes the computer 1 minute before the queue (it appears after the start time is saved and asks for administrator approval). On Windows no approval is asked, but Akış must stay open (the tray is enough) and "Allow wake timers" must be on in power options. While a queue is running, though, it keeps the computer awake.
3. Check that the days and the time are chosen correctly in the queue's schedule, and that the queue has waiting downloads.
4. The computer's clock and time zone must be correct.
5. On macOS, for opening at login, Akış must be allowed in System Settings; the General window says so if it is waiting for permission.

[General settings](akis:general) [Clock settings](akis:clock)

## Magnet and torrent {#magnet}

Akış handles `magnet:?` links and `.torrent` files in the **BitTorrent & RSS** window (**Tools → BitTorrent, Magnet & RSS** in the advanced view, or paste a `magnet:?` link into the address bar). If a magnet is slow:

1. Check **BitTorrent → Settings & Security** to ensure **DHT** and incoming connections are not unnecessarily disabled. If a magnet keeps saying "Fetching metadata", no peer has sent the file list yet; with DHT off only the trackers are asked.
2. If you set a SOCKS5 proxy for torrents (or the global proxy is SOCKS), peers are reached only through the proxy; DHT, UDP trackers and incoming connections are turned off so your real address does not leak. This finds fewer peers.
3. Open the **Trackers** tab to add a working tracker or click **Reannounce**.
4. If an IP blocklist is loaded, verify that legitimate peers are not filtered out.
5. Enable **Sequential download** to prioritize the first and last pieces for media preview.
6. If you have a Debrid account, you can also send magnets straight to Debrid from **Accounts & site logins**.

## Akış uses a lot of memory {#bellek}

- Akış's interface runs in separate processes (on macOS, WebKit processes whose names start with "Web"; on Windows, "WebView2"). Activity Monitor or Task Manager shows them on separate lines; look at the total together. Akış also runs a small ~10 MB process for the crash monitor.
- If the window stays hidden for 5 minutes, Akış closes the interface and gives its memory back to the system; downloads, queues, and the scheduler keep going. When you open the window, it comes back as you left it.
- If the list has tens of thousands of finished downloads, **Remove finished** lightens the list; the files stay on disk.
- If many downloads run at once, each uses memory; lower the queue's **At the same time** number.

## The window is blank, flickering, or the text is blurry {#cizim}

- **Blank or flickering window (Windows, Linux):** Some graphics card drivers break the interface's drawing. Uncheck **General → Rendering → Use graphics acceleration** and restart Akış. If two launches in a row close before the interface can be drawn, Akış does this itself. On computers without a graphics card (virtual machines, remote desktop), the interface is drawn in software; Akış reduces transparency and animations to spare the processor.
- **Blurry text (Windows):** If the blur remains after you change the scale in Settings → System → Display, sign out and back in. Don't change the "high DPI" setting in Akış's compatibility settings.
- **Blurry text (Linux):** With fractional scaling (125%, 150%), some desktops blur X11 apps when enlarging them. In a Wayland session, try starting Akış with `GDK_BACKEND=wayland`.
- **macOS:** The system manages drawing. If the window stays blank, quit Akış and open it again; if it continues, send a problem report.

[General settings](akis:general)

## Antivirus or system warning {#antivirus}

### When installing or on first launch

This version of Akış is not signed with a developer certificate yet; systems warn about it for this reason.

- **Windows:** the "Windows protected your PC" (SmartScreen) window appears.
- **macOS:** a warning that the developer cannot be verified appears; you can open it from System Settings → Privacy & Security.

Before you get past the warning, make sure you downloaded the file only from Akış's own release page, and compare its checksum with `SHA256SUMS.txt` in the release. If the checksum doesn't match, don't open the file.

### While downloading

- If antivirus inspects HTTPS connections, you may see "The site's identity couldn't be verified" or "Connection was cut off" errors. The antivirus's "encrypted connection scanning" setting is the cause; don't turn off the antivirus, but if needed adjust only that feature or that site.
- If antivirus deletes or quarantines a downloaded file, Akış shows the file as "not on disk". Take the antivirus warning seriously; if you aren't sure the file is safe, don't restore it.

## Certificate errors {#sertifika}

Akış verifies each site's identity with the certificates the system trusts, and never turns this check off wholesale.

1. **"The certificate has expired or isn't valid yet":** Most of the time the computer's clock is wrong. Correct the date, time, and time zone.
2. **"The site's identity couldn't be verified":** **Test connection** shows the cause. If the certificate was issued by a known HTTPS inspection program (antivirus, a corporate security device), it names it.
   - On a company or school network, a security device may be inspecting traffic. Install the organization's root certificate in the system's certificate store; Akış will use it.
   - Antivirus encrypted-connection scanning gives the same error; see [Antivirus or system warning](#antivirus).
   - On Linux, the system's certificate bundle (`ca-certificates`) must be installed and up to date.
3. If you are sure you trust the site, in the **View certificate** window on the error card you can trust only this certificate, by its SHA-256 fingerprint. This trust is only for that site and that certificate; if the certificate changes, Akış asks again. Approved certificates are listed in **Connections and site rules** and removed there. If you can't verify the fingerprint through a trustworthy channel, especially on a public network (a cafe, a hotel), don't do this.

[Test connection](akis:diagnose) [Clock settings](akis:clock)
