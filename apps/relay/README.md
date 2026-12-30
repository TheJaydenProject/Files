# files-relay

The Link relay. When two of your PCs running Files can't reach each other directly (one
is away from home, or behind a router), both connect to this relay and it pairs them.
It forwards their frames without being able to read them: a Link session is encrypted
end to end with Noise, between the two PCs. TLS to the relay is a second layer, not the
security.

The relay keeps the PCs waiting to be reached, in memory, and nothing else: no logs of
sessions, no files.

## Build

On the Linux box (any recent distribution, Rust from rustup):

```sh
git clone https://github.com/TheJaydenProject/Files
cd Files
cargo build --release -p files-relay
```

The program is `target/release/files-relay`. Copy it to `/usr/local/bin`.

## Choose your PCs

A relay on the internet should serve your PCs only. Each PC's fingerprint is in Files,
Settings > Link. Put them in a file, one a line; spaces don't matter and `#` starts a
comment:

```text
# office
ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567
# laptop
QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP
```

`--open` instead lets any PC register: only for a relay no one else can reach.

## Run

With a certificate for the relay's name (for example from Let's Encrypt), here
`relay.example.net`:

```sh
files-relay --listen 0.0.0.0:8443 \
  --tls-cert /etc/letsencrypt/live/relay.example.net/fullchain.pem \
  --tls-key /etc/letsencrypt/live/relay.example.net/privkey.pem \
  --keys /etc/files-relay/keys.txt
```

Open TCP port 8443 in the box's firewall. Then on each PC, in Files, Settings > Link, set
the relay to `wss://relay.example.net:8443`.

Behind a reverse proxy that does TLS (Caddy, nginx), leave out `--tls-cert` and
`--tls-key`, listen on `127.0.0.1`, and have the proxy pass WebSocket connections to it.

### As a service

`/etc/systemd/system/files-relay.service`:

```ini
[Unit]
Description=Files Link relay
After=network-online.target

[Service]
ExecStart=/usr/local/bin/files-relay --listen 0.0.0.0:8443 --tls-cert /etc/letsencrypt/live/relay.example.net/fullchain.pem --tls-key /etc/letsencrypt/live/relay.example.net/privkey.pem --keys /etc/files-relay/keys.txt
DynamicUser=yes
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

The service's user must be able to read the certificate and key; then
`systemctl enable --now files-relay`.

## How it works

1. A PC connects and the relay sends a random challenge.
2. The PC signs it with its Link key; the relay checks the signature (and the key file)
   and answers with the PC's id, the first 16 characters of its fingerprint.
3. A PC waiting to be reached keeps that connection open; the relay tells it which other
   PCs are waiting ("Online at the relay" in Files' tray).
4. A viewer asks for a host's id. The relay pairs the two connections and from then on
   only forwards binary frames between them, untouched. The two PCs run their own Noise
   handshake through it; each checks the other's key, and the host asks before an
   unknown PC may see and drive it.

## Capacity

1080p at 30 frames a second takes 4 to 8 Mbit/s, so a relay on a 100 Mbit/s connection
carries about 12 sessions at once.
