# sync-mpv

sync-mpv lets you watch videos together with friends, each person in their own
[mpv](https://mpv.io). When someone pauses, seeks or picks the next video, everyone
follows.

- Create a room, send the invite link, and press play. No accounts.
- The video plays from each person's own copy of a file, or from a link that mpv
  opens with [yt-dlp](https://github.com/yt-dlp/yt-dlp). The server never sees it.
- The room waits for people who are still loading or buffering. Anyone can start
  without them.
- Small differences go away with a slight change in speed, so nobody sees a jump.
- Your `mpv.conf`, scripts and key bindings keep working.
- The server is one small binary. You can run your own with Nix, Docker or Cargo.

sync-mpv is new. It works on Linux and macOS. It doesn't work on Windows.

## Install

You need mpv on every computer. For links, you also need yt-dlp.

With Nix, this runs the app with mpv and yt-dlp included:

```sh
nix run github:OWNER/sync-mpv
```

With Cargo, install mpv and yt-dlp from your system's packages first. On Linux,
you also need `pkg-config` and the development files of `fontconfig` and
`libxkbcommon`. Then run:

```sh
cargo install --locked --git https://github.com/OWNER/sync-mpv sync-mpv
```

## Watch together

1. Open sync-mpv. Type your name and the address of a server.
2. Press **Create a room**, then **Copy invite**. Send the link to your friends.
3. Your friends open the link, or paste it into sync-mpv and press **Join**.
4. Add a file or a link to the playlist. sync-mpv opens it in mpv for everyone.
5. Press play in the app or in mpv.

For a file, each person needs their own copy. sync-mpv looks for a file with the
same name in the media folders you choose in the settings. If it can't find one,
it asks you to choose the file.

On Linux, invite links open sync-mpv directly. On macOS, paste the link into the
app.

## Run a server

A server for you and your friends needs almost no resources. Any small machine
with a domain name works.

```sh
docker compose -f deploy/compose.yaml up -d
```

This runs the server behind [Caddy](https://caddyserver.com), which gets a TLS
certificate for your domain. [Self-hosting](docs/self-hosting.md) explains this,
the NixOS module, and every option.

## Develop

`nix develop` gives you the toolchain, mpv and yt-dlp. Then:

```sh
cargo run --package sync-mpv-server -- --listen 127.0.0.1:8999
cargo run --package sync-mpv
```

In the app, use `127.0.0.1:8999` as the server. Read [`AGENTS.md`](AGENTS.md)
before you change code, and [`DRAFT.md`](DRAFT.md) for how sync-mpv works.

| Crate | Content |
|---|---|
| `sync-mpv-core` | The protocol and the rules of a room, without input or output |
| `sync-mpv-server` | The server |
| `sync-mpv-player` | Starts mpv and controls it |
| `sync-mpv` | The desktop app |

## License

MIT. The app includes the Slint Material components (MIT) and Material Symbols
(Apache 2.0).
