# Server and web client: what the design starts from

> Record: content as of commit `26a39a84`, 2026-12-25.

The server split is stage 5 of the [roadmap](../ROADMAP.md), and the web client on the phone comes after it, under Later. One design for both is written before stage 5 begins, by the table there. This page is what it starts from: the owner's decisions of 2026-11-14 to 2026-11-29 with what became of each, proposals that were worked out but never decided, and facts that hold whatever is chosen. Nothing here is built.

## Decisions, and what became of them

**Kept**

| Decision | Note |
|---|---|
| The server is the only one that decides about data, and the only one that writes the catalog | RM2 |
| The logic of the window (`pg-client`'s controller) runs in every client | |
| The window talks to the server on the same computer, with a key made anew at each start | Stage 5, "Connection" |
| Change numbers over a WebSocket (O27). It is sent whole again at each new connection | RM9 |
| The first and the last thing the two sides say to each other never changes its form | RM49 |
| Changes found by a scan reach the clients at once. A phone may start scans and imports | |
| A thumbnail that isn't there gives a placeholder, and only the client's list of wanted ones starts work, never the request for the picture | |
| Login with a password, no pairing and no QR code. It works while the window is closed | |
| A login lasts 30 days without use and 90 days at most (O2). At least 15 characters; Argon2id with 128 MiB, t=3, p=1 (O3), 0.59 s here | |
| Access from the network is off until it is turned on, and only in a network marked as private in Windows (O43) | |
| The computer is kept awake only while a job runs, by a setting that is off at first (O42) | |
| Similar-image search from the phone may save only into library folders (O30) | |
| Folders are chosen in a list that the server gives. No client sends a path of its own making; the window's own folder dialog hands its path to the server | |
| The phone is Android with Chrome, for now | |
| "Real size" is a setting of each device, off at first. The 1:1 button lasts for one picture | |
| The catalog stays in SQLite | RM15 |
| The server is built on `axum` and `tokio`, with one library for encryption, `rustls` | Taken up in the design |

**Changed**

| Decision | Now |
|---|---|
| Items are known by the file's ID | Entries by the link's ID (RM8) |
| A write names the version it expects | An edit names the value it replaces, turns are added, and each edit has an ID (RM9) |
| The server starts at sign-in by a scheduled task, 3 restarts a minute apart (O5) | A per-user service of Windows, and 3 restarts with growing waits (RM49) |
| A second window is refused (O22) | It brings the first one forward (RM7) |
| One program, `gallery serve` | A program of its own (RM49) |
| Hashes checked in full after a gap, a journal for 30 days, one request for administrator rights | RM18, RM38, RM39 |
| Writing ratings into files is a setting | There is no setting (RM55) |
| New tables are edits of the baseline (O17) | Migrations (RM10) |
| Deletes go to the Recycle Bin, the file first and the row after | RM55. The server never decides alone to delete for good |

**Dropped**

- A copy of the list in each client (O16), the layout of whole lists in a Web Worker, and the exact scrollbar with them: RM3.
- Keeping clients in step by differences, with marks for removed rows and a log of changes (`files_log`): RM9.
- Quarantine for deleted files, and commands to empty it.
- The test on the phone before the window's code is changed (O4). How the phone's window is made is chosen when we get there.
- Writes by a command line, as there is none.

## Pictures over the network

- **Addresses** (RV-0532, RV-0533), once each file's hash is stored and true (RM18, RM33):
  - `/api/images/{catalog}/thumb/{version}/{file}@{content}.{turns}/{height}`;
  - `/api/images/{catalog}/view/{version}/{file}@{content}.{turns}.{pending}/` with `fit/{w}x{h}`, `tile/{col},{row}` or `region/{x},{y},{w},{h}/{pw}x{ph}`, in whole pixels of the shown picture.
  - `{content}` is the start of the file's BLAKE3, `{version}` that of the code that makes the picture. Turns that wait aren't in a thumbnail's address, since the client turns it.
  - One place in the code writes and reads both. Today's reader takes parts of a pixel, which gives one picture several addresses.
- **Until then** pictures are asked for by the image key.
- **Keeping them** (RV-0531): a picture whose address names its exact bytes may be kept for a year (`private, max-age=31536000, immutable`). Every other answer is `no-store`: a placeholder, a pointer to another height, an error, a file without a hash. So a device whose login was ended keeps the pictures it has.
- **An address that is out of date** gets 409, and the client reads the entry again.

## Limits

Proposed, not measured:

- two waiting requests for each device;
- 256 wanted thumbnails for each device and 2,048 in all; the same one asked twice counts once;
- a picture of at most 8,192 pixels a side and 64 megapixels. A larger one is refused, never made smaller;
- a selection of at most 4,096 entries; 128 KiB for it, 64 KiB for an edit, 4 KiB for a login;
- 64 connections, 8 for each address, and 16 before login.

Each request has a stated limit, and a test fails on one without.

## Access from the network

A proposal in full, with only the points above decided.

- **Encryption is needed for the login itself:** Chrome keeps no `Secure` cookie on `http://192.168.…` (tried), and threads in the browser need a secure page.
- **Certificates** (O44): a root for 10 years whose key the owner keeps in a file outside the app, one below it for 5 years that may only name this network, and one for 90 days in memory, made anew at each start and change of address. The phone trusts the root, which is carried over by hand and compared by its fingerprint. When one can't be renewed, access from the network ends and nothing else does. It is never unencrypted.
- **Address:** one network card, chosen by the owner, never all of them. A caller from outside its network is closed before anything is said. The firewall's rule is for the private network only.
- **Before login** there is one page and one request. Everything else is refused, also reading a picture.
- **Cookies:** one for the session (`__Host-`, `Secure`, `HttpOnly`, `SameSite=Lax`), and one that only says which device it is, so that a new login finds its settings. Of both the server stores only a hash.
- **Other web pages** are kept out: `Origin` is checked, a header of the app's own is asked for each change, a request marked as coming from another site is refused before a picture is decoded, and no other site is ever allowed.
- **Guessing:** after 5 wrong passwords an address waits 30 s, doubling up to 15 minutes, also after a restart. Checks go one after the other. A right password is never refused.
- **Devices:** each browser is one, with a name. Ending its login keeps its settings. A new password ends every login. A login that was checked against the old password fails in its own transaction.
- **Only at the computer itself:** turning access on, certificates, a new password without the old one, stopping the server.
- **Never in a log:** the password, cookies, keys, or addresses with their contents.

**Not known:** whether Chrome on Android takes a root that the user installed, for a name and for an IP address; whether the router resolves the name; whether the firewall's rule needs administrator rights.

## The window and the server on one computer

- The window asks the server to prove that it knows the key before it shows its own: a keyed hash over a number it just made. The key lies in a file that only the user can read.
- The server refuses any request there that a web page sent (`Origin`), and any name but its own address.
- Requests for one thing aren't answered from another build of the server (RM49).

## What was found

**Other photo programs** (Immich, PhotoPrism, Ente, LibrePhotos, Photoview, Memories, PiGallery2, HomeGallery, Spacedrive, lap, Photofield, Urocissa, SPIS; November 2026):

- **Whole lists break.** HomeGallery sends the catalog and ends at 200,000 photos on Android. Immich froze for 10 to 20 s with 54 pictures on the page, since it keeps a reactive object for each photo of a month of 70,000. Places and selections belong in plain arrays, outside a framework's objects.
- **Firefox cuts an element off at about 17.5 million pixels.** So the place in a long list is a number of the app's own, not the page's.
- **Compress first.** Shorter names in the data took a list from 33 to 12 MB, compression alone to 1.5 MB.
- **Six connections for each server** over plain HTTP. A running video took all of them, and thumbnails stopped. Encrypted HTTP/2 has one connection for all.
- **One stream for all news.** One for each subscription uses up the connections.
- **Thumbnails** are served from the cache only. Making them while a folder opens took minutes for 10,000 photos.
- **Video:** what the browser can play is sent as it is; a wrong container is repacked; only the rest is converted, while it plays, with one FFmpeg for each. Converting ahead is out of the question for 21 TB. A video tile must let go of its player, or the browser runs out of them.
- **A picture as map tiles** made by the server (Photofield) needs few requests, but every hover, selection and mark goes back to the server.

**The app's own QML in a browser** (Qt 6.12, Emscripten 5.0.5, desktop Chromium):

- The grid's rows and cells run and lie right. The program is 27.7 MB, 9.6 MB packed. The start on a phone wasn't measured.
- Threads need a secure page with two headers (`COOP`, `COEP`), and Qt's video needs threads.
- Video didn't play: Qt takes its element off the page while it starts (`AbortError`). Not solved.
- Pictures, animations, the folder dialog and the graphics device are native code and would need another form.
- Qt loads an answer whole before it hands it over, but its WebSocket gives messages as they come. A browser can't send a ping by itself, but answers the server's.
- Qt's WebChannel is out: it shares the running window's objects, so it needs the window.

**Libraries** (tried by `cargo check`): `axum` 0.8, `hyper` 1.12, `tokio` 1.54, `rustls` 0.23. `axum::serve` can't limit the size of headers, so a loop of the app's own is needed. `h2` closes connections that cancel too many requests. Moving `ureq` to `rustls` as well changes how the image search checks certificates: online, with a wait of up to 10 s. That is measured before it is done.

## Licence

A web page with Qt in it carries Qt's licence: LGPL 3.0 with its duties, or a bought one. The owner decides that with the app's own licence (RM41).
