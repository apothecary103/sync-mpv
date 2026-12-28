# Self-hosting

This guide shows how to run your own sync-mpv server. The server is one binary.
It keeps rooms in memory, so it has no database and no files to back up. A small
virtual machine can serve hundreds of rooms, because the server only passes short
messages and never sees the video.

You need:

- A machine that is reachable from the internet.
- A domain name that points to it, such as `watch.example.com`, for TLS.

Pick one of the ways below. Then type your domain in the app as the server address.

## Docker Compose with Caddy

This is the shortest way to get a server with TLS. [Caddy](https://caddyserver.com)
gets and renews a certificate from Let's Encrypt.

1. Point the DNS record of your domain to the machine. Open ports 80 and 443 in its
   firewall.
2. Clone the repository and go to the `deploy` folder:

   ```sh
   git clone https://github.com/OWNER/sync-mpv
   cd sync-mpv/deploy
   ```

3. Write your domain into a file named `.env`:

   ```sh
   echo SYNC_MPV_DOMAIN=watch.example.com > .env
   ```

4. Start the server:

   ```sh
   docker compose up -d
   ```

Open `https://watch.example.com` in a browser. You see a page that says the server
keeps rooms for sync-mpv. To update later, run `git pull` and then `docker compose up -d --build`.

To require a password, write it into `deploy/password` and remove the `#` from the
three marked places in `compose.yaml`.

## NixOS

The flake has a NixOS module. Add the flake to your system's inputs, then:

```nix
{
  imports = [ sync-mpv.nixosModules.default ];

  services.sync-mpv-server = {
    enable = true;
    address = "127.0.0.1";
    trustProxy = true;
  };

  services.caddy = {
    enable = true;
    virtualHosts."watch.example.com".extraConfig = ''
      reverse_proxy 127.0.0.1:8999
    '';
  };

  networking.firewall.allowedTCPPorts = [ 80 443 ];
}
```

The service runs as a dynamic user with a strict systemd sandbox.

| Option | Default | Meaning |
|---|---|---|
| `enable` | `false` | Runs the server. |
| `package` | this flake's server | The package to run. |
| `address` | `"0.0.0.0"` | The address to listen on. Use `127.0.0.1` behind a proxy on the same machine. |
| `port` | `8999` | The port to listen on. |
| `openFirewall` | `false` | Opens `port` in the firewall. Only needed without a proxy. |
| `passwordFile` | `null` | A file with a password that clients must send. systemd passes it to the service as a credential, so it can stay readable only by root. |
| `trustProxy` | `false` | Reads client addresses from `X-Forwarded-For`. Turn it on behind a proxy. |
| `downloadUrl` | `null` | A link to the app, shown on the invite page. |
| `maxRooms` | `1000` | The most rooms at the same time. |

## Docker without Compose

Build the image from the repository and run it:

```sh
docker build -t sync-mpv-server .
docker run -d --restart unless-stopped -p 8999:8999 sync-mpv-server
```

On Linux with Nix, `nix build .#sync-mpv-server-image` builds the same server as an
image file. Load it with `docker load < result`.

Without a proxy in front, clients connect over plain WebSocket. That is fine on a
local network. Over the internet, put a proxy with TLS in front, as in the next
section.

## A binary behind your own proxy

Build the server with `nix build .#sync-mpv-server` or
`cargo build --release --package sync-mpv-server`, and run it:

```sh
sync-mpv-server --listen 127.0.0.1:8999 --trust-proxy
```

Your proxy must forward WebSocket connections at `/ws`. Caddy does this by itself.
With nginx, add the upgrade headers:

```nginx
server {
    listen 443 ssl;
    server_name watch.example.com;
    # ssl_certificate and ssl_certificate_key here

    location / {
        proxy_pass http://127.0.0.1:8999;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    }
}
```

Clients send a message at least every 15 seconds, so the default timeouts of
nginx and Caddy keep connections open.

## Options

Each option is a flag or an environment variable. Flags win over variables.

| Flag | Variable | Default | Meaning |
|---|---|---|---|
| `--listen` | `SYNC_MPV_LISTEN` | `0.0.0.0:8999` | The address and port to listen on. |
| `--password-file` | `SYNC_MPV_PASSWORD_FILE` | none | A file with a password that clients must send. |
| | `SYNC_MPV_PASSWORD` | none | The password itself. Prefer a file, because other users on the machine may see environment variables. |
| `--max-rooms` | `SYNC_MPV_MAX_ROOMS` | `1000` | The most rooms at the same time. |
| `--keep-empty-rooms` | `SYNC_MPV_KEEP_EMPTY_ROOMS` | `600` | How many seconds a room stays after everyone left. |
| `--trust-proxy` | `SYNC_MPV_TRUST_PROXY=1` | off | Reads client addresses from `X-Forwarded-For`. |
| `--download-url` | `SYNC_MPV_DOWNLOAD_URL` | none | A link to the app, shown on the invite page. |

`RUST_LOG` sets how much the server logs, such as `RUST_LOG=debug`. The default
is `info`.

Only turn on `--trust-proxy` if a proxy is in front of the server. Otherwise a
client can send a false address in `X-Forwarded-For` and get around the limit on
wrong room codes.

## Passwords

Without a password, anyone who knows your server's address can create rooms. They
still can't join your rooms without the code. With a password, the server refuses
every client that doesn't send it. Members type it in the app's settings, under
**Server password**.

## Monitoring

`GET /health` answers with status 200 and the number of rooms and members:

```text
ok
rooms 3
members 7
```

## Limits

The server protects itself without any setup. It closes connections that send
more than 10 messages per second over time, that send nothing for 60 seconds, or
that read too slowly. An address that tries 20 wrong room codes in 10 minutes has
to wait. `DRAFT.md` lists every limit.

## Restarts

A restart ends all rooms. The apps try to reconnect, see that the room is gone,
and go back to the home screen with a message. Someone then creates a new room
and sends a new invite.
