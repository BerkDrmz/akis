# Privacy

Akış has no account and collects no usage data. This page explains where Akış connects on its own and what it keeps on your computer.

## Where Akış connects {#baglanti}

- **The servers of the links you add**: for file info and downloading. Unless you choose another identity, the request goes out with your default browser's identity (User-Agent). Headers you set in site rules (including cookies) and the proxy apply only to that site.
- **Update check**: while **Check for updates** is on in General settings, Akış's update server is asked at launch and once a day. The request includes which version and which system you use. You can turn it off.
- **Why can't I download?**: only when you start it. A single small request is sent to the link; the file is not downloaded. If the system DNS can't resolve the name, the name is looked up through Cloudflare's encrypted DNS to tell whether something is blocking it.
- **Encrypted DNS**: if you chose it in Network settings, names are looked up through the DNS server you chose.

Apart from these, Akış does not connect anywhere on its own.

## What stays on your computer {#yerel}

- The download list, queues, categories, and settings are kept in Akış's data folder.
- Site passwords are kept in Keychain on macOS, and in the system's password store on Windows and Linux. In portable mode they are never saved.
- The log is kept in the data folder under `günlük`, up to 5 MB. For addresses, only the scheme and host name are written; the path, query, username, password, and your home folder are not.
- Crash and freeze reports stay in the data folder under `raporlar`; the newest 10 are kept.
- When **Watch the clipboard** is on, the clipboard is read once a second; its contents are not sent anywhere or saved. It is off by default.

## Problem reports {#rapor}

Akış never sends a report on its own. **Report a problem** and crash reports are shown to you first. In versions that have a submission address, a report is sent only if you approve it; a memory dump is not sent unless you choose it separately. In the others, you copy the report and send it yourself.

A report contains Akış's version, the operating system, and the latest log lines; the log lines go through the same filter.
