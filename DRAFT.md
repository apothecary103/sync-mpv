# sync-mpv

This is the specification of sync-mpv. It says what the program does and why. The code follows it. If they disagree, one of them has a bug.

## 1. Purpose

sync-mpv lets a group of people watch the same video at the same time, each in their own mpv. When one person pauses, seeks or picks the next video, everyone else follows.

Each person needs the app, mpv, and the media. The media is either a file that each person has, or a link that mpv can open with yt-dlp. The server never sees the media. It only passes small messages between the members of a room.

## 2. Principles

1. **It works the first time.** A new user types a name, creates a room and sends a link. No accounts, no config files, no ports to open on the user's computer.
2. **mpv stays mpv.** The app starts its own mpv and leaves the user's `mpv.conf`, scripts and key bindings alone. The user controls playback with mpv's own keys, or with the app.
3. **The server decides.** The server holds the one true playback state of each room. Clients ask for changes and follow what the server says. Two members who act at the same time can't split the room.
4. **One slow member doesn't stop everyone forever.** The room waits for members who load or buffer, but anyone can start without them.
5. **Self-hosting is one command.** The server is one small binary with no database and no files to keep. It runs with Nix, Docker or plain Cargo.
6. **Errors say what to do.** Every message that a user sees names the problem and the next step, in plain words.
7. **Nothing runs while idle.** No timers tick while nothing plays. The app does not poll mpv while paused.
8. **Input from others is untrusted.** Room members, links and file names never reach a shell, and the app refuses sources that make mpv read local files or devices.

## 3. Parts

| Crate | What it is |
|---|---|
| `sync-mpv-core` | The protocol, the room rules, the client session, the clock and the follower. No input or output. |
| `sync-mpv-server` | The server: rooms in memory, WebSocket at `/ws`, invite pages, `/health`. |
| `sync-mpv-player` | Starts mpv and controls it over JSON IPC. |
| `sync-mpv` | The desktop app, written with Slint and Material Design 3. |

`sync-mpv-core` takes the current time as an argument and returns the messages to send. This keeps every rule testable without a network, a clock or mpv.

## 4. Protocol

Each message is one JSON object in one WebSocket text frame. The `type` field names the message. Positions are in seconds. Times are in milliseconds since the Unix epoch.

### 4.1 Joining

1. The client opens `ws://host/ws` or `wss://host/ws`.
2. The client sends `hello` with the protocol version, a name, an optional password, and either `create` or `join` with a room code.
3. The server answers `welcome` with the member's id, a snapshot of the room and the server time. Or it answers `refused` with one of these reasons: `version`, `password`, `no_room`, `full`, `name`, `too_many_attempts`.

`PROTOCOL_VERSION` is 1. A client with another version gets `refused` and a message that tells the user to update.

### 4.2 Room codes

A room code has 8 characters from a 32-character alphabet without `0`, `O`, `1` and `I`. It shows as `XXXX-XXXX`. That is 40 bits, so codes can't be guessed in practice, especially with the attempt limit in section 9.

An invite is any of these:

- The code, with or without the dash, in any case.
- `https://host/join/CODE`, the invite page.
- `sync-mpv://join/host/CODE`, which the invite page opens.

### 4.3 Messages from the client

| Message | Meaning |
|---|---|
| `ping` | Clock sample request. The server answers `pong` with its time. |
| `playback` | `play` from a position, `pause` at a position, or `seek` to a position. `play` has `start`: `when_ready` or `now`. |
| `playlist` | `add`, `remove`, `move` or `select` an item. |
| `status` | The member's status (`idle`, `loading`, `ready`, `buffering`) and what they have loaded. |
| `ended` | The current item reached its end. |
| `chat` | A chat message. |

### 4.4 Messages from the server

| Message | Meaning |
|---|---|
| `playback` | The new playback state: `paused`, `waiting` or `playing`, with a position, the time `at` which it was true, a revision and the cause. |
| `playlist` | The whole playlist and the current item. |
| `joined`, `left`, `member_changed` | Changes to the member list. |
| `chat` | A chat message with the sender and time. |
| `error` | A message the client sent was not valid. The connection stays open. |

The position of a playing room at server time `t` is `position + (t - at) / 1000`.

### 4.5 Sources

A playlist item is either a link or a file.

- A link must start with `http://` or `https://`. Other schemes such as `file://`, `lavfi://`, `av://` and `edl://` make mpv read local files or devices, so the server refuses them and the client checks again.
- A file has a bare name and a size. Each client looks for a file with that name in the folders the user chose. It prefers a file with the same size. If nothing matches, the app asks the user to choose the file.

## 5. Room rules

- **Play waits.** `play` with `when_ready` puts the room in `waiting` while any member is `loading` or `buffering`. When they are all ready, the room starts playing. `play` with `now` starts at once.
- **Buffering pauses.** If a member starts buffering while the room plays, the room waits for them, then plays again.
- **Late joiners don't stop the room.** A member who joins while the room plays doesn't make the room wait while they load and catch up for the first time.
- **Selecting an item** pauses at 0 and marks every member who isn't idle as `loading`.
- **The end of an item** moves to the next item and waits for everyone. Only the first `ended` for an item counts.
- **An empty room** stays for 10 minutes by default, so that a member who loses their connection can come back.

## 6. Keeping time

### 6.1 Clock

The client estimates the difference between its clock and the server's with ping and pong. It sends 5 pings 400 ms apart after joining, then one every 15 seconds. It keeps the last 8 samples and uses the one with the shortest round trip, because that sample has the least network delay in it.

### 6.2 Following

While the room plays, the client compares mpv's position with the room's position once a second.

| Drift | What the client does |
|---|---|
| 1.0 s or more | Seeks to the room's position. |
| 0.08 s up to 1.0 s | Changes mpv's speed by `0.2 × drift`, at least 1% and at most 5%, until the drift is under 0.02 s. |
| Under 0.08 s | Nothing, or keeps the current correction until the drift is under 0.02 s. |

A speed change of 5% or less is hard to hear, so small drift goes away without a jump. While paused, the client seeks if it is more than 0.15 s away from the room's position.

### 6.3 Telling own changes from the user's

mpv does not say who paused or seeked. The session remembers each pause and seek it asked for. When mpv reports a change that matches one, the session takes it as an echo and sends nothing. A seek matches if it lands within 0.5 s, and the session forgets a pending seek after 5 seconds. Any other change came from the user, and the session sends it to the server.

When mpv pauses by itself at the end of a file, the session sends `ended` instead of `pause`.

## 7. Player

The app starts mpv with a socket pair and `--input-ipc-client=fd://N`. This doesn't need a socket path, so it doesn't conflict with `input-ipc-server` in the user's `mpv.conf`. The app also passes the options that sync needs, which win over `mpv.conf`:

```text
--idle=yes --force-window=yes --keep-open=always --keep-open-pause=yes
--hr-seek=yes --resume-playback=no --save-position-on-quit=no
--loop-playlist=no --loop-file=no
```

The app observes `pause`, `paused-for-cache` and `eof-reached`, and reads `time-pos` only while the room plays. If the user closes mpv, the app shows it and offers to open it again.

## 8. App

The app has three screens: home, connecting and room. Settings open over any screen.

- **Home** asks for a name, a server and an optional invite. Create and join are the only actions.
- **Room** shows what plays now, the playlist, the members with their status, and the chat. Below 860 pixels wide, the panels stack.
- **Settings** hold the name, server, password, mpv program, media folders, an accent color and whether to show chat on the video.

The theme follows the system's light or dark mode. Colors come from the accent with Material Color Utilities. The type scale is a desktop version of the Material 3 scale, described in `crates/sync-mpv/material-1.1.0/PATCHES.md`.

If the connection drops, the app reconnects with a delay that grows from 1 to 30 seconds, and keeps the loaded video. The app saves settings as JSON in the user's config folder. If the file is broken, the app moves it aside and starts with defaults.

An invite passed as the first argument joins that room, which is how `sync-mpv://` links work on Linux.

## 9. Server

The server keeps all rooms in memory. If it restarts, rooms are gone and clients reconnect into new ones.

| Limit | Value |
|---|---|
| Message size | 16 KiB |
| Messages per connection | 10 per second, bursts of 40 |
| Time to send `hello` | 10 s |
| Time without any message | 60 s |
| Queued messages per client | 256, then the client is dropped |
| Wrong room codes per address | 20 per 10 minutes |
| Members per room | 50 |
| Playlist items | 500 |
| Rooms | 1000, configurable |

The password, if set, is compared in constant time. The server reads `X-Forwarded-For` only with `--trust-proxy`, and then uses the last address in it.

Configuration comes from flags or `SYNC_MPV_*` environment variables. See `docs/self-hosting.md`.

## 10. Not in scope

- Accounts, room ownership and permissions. Everyone in a room is equal.
- Sending media through the server.
- Voice and video chat.
- Windows. mpv control uses Unix socket pairs.

## 11. Build order

1. Protocol, room rules, clock, follower and session in `sync-mpv-core`. **[tested]** with unit tests.
2. Server with rooms, limits, invite pages and `/health`. **[tested]** with unit tests and integration tests over real WebSockets on localhost.
3. mpv control. **[tested]** against mpv 0.42 on macOS with two ignored tests that need mpv.
4. App: home, room, settings, reconnect. **[tested]** on macOS by hand: create a room, join from an invite link, find the file in a media folder, play, seek and pause with a second member. After play, mpv was at 1.12, 2.12 and 3.16 seconds at 1, 2 and 3 seconds. After a seek to 15, it was at 15.68 0.6 seconds later.
5. Nix packages, NixOS module, Docker image and compose example. **[tested]** `nix build` of both packages on macOS and evaluation of the NixOS module. The Dockerfile and the Linux packages are built in CI, not on a developer machine yet.
6. Open `sync-mpv://` links on macOS. Not started. On macOS, users paste the invite link into the app.
