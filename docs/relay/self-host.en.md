# Host your own relay

The relay lets your phone reach your computer from any network. Both connect outward to the relay. Conversation content is end-to-end encrypted. Phone push delivery is a separate opt-in service.

There are two ways to run it:

- **On a public server**, reachable from any network. You need a machine with a public IP, a domain pointing at it, and Docker. Start with the next section.
- **On your own computer, over your LAN or Tailscale.** No server, domain or Docker. The phone connects only while it can reach that computer's address. See [LAN or Tailscale only](#lan-or-tailscale-only).

## One command (on a machine with no website yet)

Install Git, curl and Docker with Compose on the server. Point your domain at it and make sure ports 80 and 443 are free and reachable. Replace `relay.example.com` with the domain alone, without `https://`. Use a separate checkout of main. The v0.1.10 tag predates this script.

```sh
git clone https://github.com/majiayu000/fibo && cd fibo && sh packaging/relay/up.sh relay.example.com
```

It builds the relay, has Caddy get and renew the certificate, waits until `/healthz` answers, and prints the address and key to enter in Fibo. Then go to [step 3](#3-fill-in-two-values-in-fibo). The first run compiles the relay, which takes a while on a small machine.

- The key is made once and kept in `packaging/relay/relay.env`, outside git. Back that file up: without it, every computer needs a new key.
- Upgrade: `git pull && sh packaging/relay/up.sh`. The domain and key stay the same.
- Stop: `docker compose --env-file packaging/relay/relay.env -f packaging/relay/compose.yaml down`.
- If you already deployed by hand with the steps below, first write `relay.env` with your existing key (two lines, `RELAY_DOMAIN=` and `RELAY_REGISTRATION_KEY=`), then stop the old container and proxy. Otherwise you get a new key.

If the machine already runs nginx or Caddy, follow the manual steps instead.

## 1. Start the relay

```sh
git clone https://github.com/majiayu000/fibo && cd fibo &&
docker build -f crates/fibo-relay/Dockerfile -t fibo-relay . &&
key="$(openssl rand -hex 24)" && test -n "$key" &&
docker run -d --name fibo-relay --restart unless-stopped \
  --log-opt max-size=20m --log-opt max-file=10 \
  -p 127.0.0.1:8787:8787 \
  -e RELAY_REGISTRATION_KEY="$key" \
  -e RELAY_TRUST_PROXY=1 \
  fibo-relay &&
docker exec fibo-relay printenv RELAY_REGISTRATION_KEY   # note this key; step 3 needs it
```

- The port only listens on `127.0.0.1`; the HTTPS proxy from step 2 brings traffic in from outside. `RELAY_TRUST_PROXY=1` makes the relay rate-limit by the real client IP the proxy passes along. Don't set it if the port is exposed directly to the internet, or anyone can forge an IP and get around the limits.
- The registration key decides which computers can attach to this relay. Phones don't need it; they use their own pairing keys. Without a key anyone can attach, which is only fit for trying it out on a private network.
- Without Docker: build it as in step 2 of [LAN or Tailscale only](#lan-or-tailscale-only), then run `target/release/fibo-relay --listen 127.0.0.1:8787 --key <key>`. CI also builds a Linux x86_64 binary on every run, under `fibo-relay-linux-x86_64` on the Actions page.

## 2. Add HTTPS

The relay itself only speaks plain HTTP and WebSocket; the proxy in front of it handles certificates.

Caddy (requests certificates and forwards WebSocket on its own):

```caddy
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

With nginx you have to write the WebSocket upgrade yourself and raise the read timeout, since computers and phones stay connected for a long time:

```nginx
location / {
    proxy_pass http://127.0.0.1:8787;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header X-Real-IP $remote_addr;
    proxy_read_timeout 1h;
    access_log off;
}
```

**Don't let the proxy log phone addresses.** The path a phone connects to, `/c/<routing code>/…`, contains its routing code. If the access log records it, anyone who can read the log can keep taking up this computer's connection slots (they still can't read anything sent). For nginx, put `access_log off;` in this `location`; Caddy writes no access log by default, so remove `log` if you ever turned it on. The `/agent` path computers connect to carries no credentials since 11-09.

Check: `curl https://relay.example.com/healthz` should return `"ok":true` and `"protocol":3` or higher. This relay protocol is separate from the JSON protocol between the phone and the host.

Caddy renews certificates itself. Still watch HTTPS availability and renewal failures on their own: one successful renewal says nothing about the next. Keep the server clock correct and the certificate-validation ports reachable.

## 3. Fill in two values in Fibo

Open **Settings › Phone & remote**:

| Setting | Value |
|---|---|
| Relay address | `https://relay.example.com` |
| Relay secret | the registration key noted in step 1 |

Enable the relay, wait for **Relay connected**, then follow [Android installation and pairing](../phone-app/install.en.md) to scan the QR code. From the command line: `fibo remote --enable --relay https://relay.example.com --relay-key <key>`.

## LAN or Tailscale only

The relay can run on the computer Fibo runs on, or on any machine at home that stays on. It listens on an address the phone can reach, and Fibo is given that address with `http://`.

1. Find the address. On a LAN it is the computer's own, such as `192.168.1.20` (macOS: `ipconfig getifaddr en0`). With Tailscale on both the computer and the phone it is what `tailscale ip -4` prints, such as `100.101.102.103`.
2. Install Git, Rust and OpenSSL. Use a dedicated clone for the relay because `printf` rewrites `Cargo.toml` to keep only the packages it needs. Replace `192.168.1.20` with the address from step 1.

   ```sh
   git clone --depth 1 https://github.com/majiayu000/fibo fibo-relay && cd fibo-relay &&
   printf '[workspace]\nresolver = "2"\nmembers = ["crates/fibo-core/types", "crates/fibo-remote", "crates/fibo-relay"]\n' > Cargo.toml &&
   cargo build --release -p fibo-relay &&
   (test -e ~/.fibo-relay-key || (umask 077; openssl rand -hex 24 > ~/.fibo-relay-key)) &&
   key="$(cat ~/.fibo-relay-key)" && test -n "$key" && RELAY_REGISTRATION_KEY="$key" target/release/fibo-relay --listen 192.168.1.20:8787
   ```

   Back up `~/.fibo-relay-key`. Closing the terminal stops the relay. To restart with the same key, run only the last line from the `fibo-relay` directory. To keep it on after a restart, start it from launchd or systemd.
3. From another device on the same network, `curl http://192.168.1.20:8787/healthz` should return `"ok":true`. If it doesn't, allow `fibo-relay` through the computer's firewall.
4. In **Settings › Phone & remote**, set the relay address to `http://192.168.1.20:8787` and the relay secret to the key in `~/.fibo-relay-key`, then pair the phone as in [step 3](#3-fill-in-two-values-in-fibo). Write `http://` out: an address without it is taken as `https://`.

What to expect:

- **Leaving the network disconnects the phone.** With a LAN address it works only on that network. With a Tailscale address it works wherever Tailscale is connected on both ends. To cover both cases, put a public relay in the backup relay setting.
- **The address is in the pairing.** If the computer gets another IP, phones paired with the old one can't find it. Reserve the address on your router; Tailscale addresses normally stay the same.
- **Android allows `http://`. On iPhone, a LAN address is allowed, but `http://` to a Tailscale address has not been tested** and iOS may block it.
- **Content is still end-to-end encrypted**, exactly as with a public relay. What `http://` leaves readable to others on the network is the metadata: addresses, connection times, traffic volume, the phone's routing code, and the registration key when the computer connects. Over Tailscale, Tailscale encrypts that part too. On a network you share with people you don't trust, use Tailscale or HTTPS.
- **No phone push.** Push is only sent through an `https://` relay.
- Don't forward this port from your router to the internet. For access from outside, use the public setup with HTTPS.

## Upgrading

```sh
cd fibo && git pull
docker build -f crates/fibo-relay/Dockerfile -t fibo-relay .
docker rm -f fibo-relay   # then start it with the same docker run as step 1, using the same key
```

The relay stores nothing. After a restart, computers reconnect on their own and paired phones are unaffected.

If you deployed from this guide before 11-13, the container and image are called `mooring-relay`: remove the old container with `docker rm -f mooring-relay`, or the new one won't start because the port is taken.

This version of Fibo needs a relay speaking protocol 3 or newer. With an older relay, the app shows that the relay version is too old (protocol N, this Fibo needs 3 or newer) and stops retrying. After upgrading the relay, turn **Connect a phone** off and on again in Settings. `docker exec fibo-relay fibo-relay --version` prints the relay's version and protocol.

## What the relay can see

- It can't see: terminal screens, what you type, or approvals. These are encrypted between the computer and the phone; if the handshake fails, the connection is dropped rather than falling back to plain text.
- It can see: the IPs of computers and phones, a hash of each phone's routing code, connection times and traffic volume.
- If a phone opts in to push, the relay also receives an Expo delivery token, project ID, language, event category, short-lived random notice ID and authentication tag. It sends fixed generic messages via Expo. Notifications contain no command, path, conversation name or approval credential.

## Optional phone push delivery

Self-hosted and managed relays can both opt in. Give the registration key only to trusted computers. Use an HTTPS reverse proxy, enable [enhanced push security](https://docs.expo.dev/push-notifications/sending-notifications/#additional-security) for the Expo project, and configure APNs or FCM for the [native phone build](../../mobile/README.md#optional-phone-notifications).

Supply `RELAY_REGISTRATION_KEY`, `RELAY_EXPO_PROJECT_ID` and `RELAY_EXPO_ACCESS_TOKEN` through the deployment's secret manager. Match the project ID in the native build. Keep the access token out of client apps, images and logs. Incomplete push configuration fails startup. Remove both Expo variables and restart to return to normal relay operation.

The computer and relay negotiate tunnel protocol 4 for push. Protocol 3 remains usable for normal phone sessions. In **Me → Notifications**, opt in per computer. Each selected computer keeps the token and preferences in its private pairing record. Unpairing deletes both. An opt-out can use any supported connection to the paired computer, including a relay that cannot deliver push. Before removal or pairing replacement, the app requests a stop acknowledgement. If the result is uncertain, keep the pairing to retry on reconnect, or explicitly remove it from the phone and revoke the old pairing on the computer.

The computer must stay online. Each notice uses one secure relay, the one used for registration. Quiet hours use the phone's last synchronized UTC offset and allow only approval alerts from 23:00 through 07:59. Notices expire within five minutes. The relay checks Expo receipts and reports an unregistered token to the original computer if connected. The relay cancels queued retries when it receives the computer’s cancellation for that notice. A notification already in flight or handed to Expo or the OS may still arrive after opt-out. Neither registration nor Expo acceptance confirms delivery to a device.

## Default limits

- Each IP can hold at most 64 connections at once and open at most 120 new ones per minute; beyond that the relay returns 429. Change them with the environment variables `RELAY_LIMIT_OPEN` and `RELAY_LIMIT_PER_MINUTE`; 0 means no limit.
- One relay holds at most 10,000 computers, each with at most 256 phone connections at once.
- A phone more than 16 MB behind is disconnected; when it reconnects, it picks up from the latest screen.

The last two live in `Config` in `crates/fibo-relay/src/server.rs`; changing them means editing the source and rebuilding. There are no traffic quotas yet: for a relay open to everyone, use the registration key to control who can attach.

## Traffic per computer

Once an hour the relay writes one log line per computer that had traffic that hour, without any content:

```
usage machine=3f9a1c0b7d2e from_machine=1834221 to_machine=402117
```

`machine` is the first 12 characters of the hash of that computer's token; `from_machine` / `to_machine` are the bytes the computer sent / received that hour, its phones' traffic included. The server's actual traffic in and out is roughly twice their sum. The relay keeps no history; to total it by day or month, add up the log:

```sh
docker logs fibo-relay 2>/dev/null | awk -F'[ =]' '/^usage /{b[$3]+=$5+$7} END{for(m in b) printf "%s %.1f MB\n", m, b[m]/1e6}'
```

The log keeps growing, so pass `--log-opt max-size=20m --log-opt max-file=10` to `docker run` to rotate it (each line is about 80 bytes; with 100 computers attached that holds a little over two years of usage lines). Deleting and recreating the container also deletes the old logs, so if you want a long-term record, save the totals above regularly.

`/healthz` doesn't say how many computers are attached: anyone can reach it, and that number is only for whoever runs the relay.
