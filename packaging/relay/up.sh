#!/bin/sh
# Starts a relay with HTTPS on this machine, or updates the one it started:
#   sh packaging/relay/up.sh relay.example.com
# Needs Docker with Compose, a domain pointing here, and free ports 80 and 443. The
# registration key is made on the first run and kept in relay.env beside this file.
set -eu
umask 077
cd "$(dirname "$0")"
domain="${1:-}"
if [ -z "$domain" ] && [ -f relay.env ]; then
  domain="$(sed -n 's/^RELAY_DOMAIN=//p' relay.env)"
fi
case "$domain" in
  '' | *[!A-Za-z0-9.-]*)
    echo "usage: sh packaging/relay/up.sh <domain>   (just the name, no https://)" >&2
    exit 2 ;;
esac
docker compose version >/dev/null 2>&1 || {
  echo "Docker with Compose is needed: https://docs.docker.com/engine/install/" >&2
  exit 1
}

key=""
[ ! -f relay.env ] || key="$(sed -n 's/^RELAY_REGISTRATION_KEY=//p' relay.env)"
if [ -f relay.env ] && [ -z "$key" ]; then
  echo "relay.env has no RELAY_REGISTRATION_KEY; a new key would lock out every computer. Fix or remove that file." >&2
  exit 1
fi
[ -n "$key" ] || key="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
printf 'RELAY_DOMAIN=%s\nRELAY_REGISTRATION_KEY=%s\n' "$domain" "$key" > relay.env.new
mv relay.env.new relay.env

docker compose --env-file relay.env up -d --build --remove-orphans

echo "Waiting for https://$domain (the first certificate can take a minute)"
# localhost gets a certificate from Caddy's own authority, which nothing else trusts.
insecure=""
[ "$domain" != localhost ] || insecure="-k"
tries=0
until curl -fsS $insecure --max-time 5 "https://$domain/healthz" 2>/dev/null | grep -q '"ok":true'; do
  tries=$((tries + 1))
  if [ "$tries" -ge 45 ]; then
    echo "https://$domain/healthz does not answer. Check that the domain points here and that ports 80 and 443 are open, then read:" >&2
    echo "  docker compose --env-file $(pwd)/relay.env -f $(pwd)/compose.yaml logs caddy" >&2
    exit 1
  fi
  sleep 2
done
cat <<DONE

The relay is up. In Fibo, open Settings > Phone & remote and fill in:
  Relay address  https://$domain
  Relay secret   $key
The secret lets a computer onto this relay; give it only to people you trust.
DONE
