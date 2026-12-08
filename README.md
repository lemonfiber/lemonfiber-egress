# lemonfiber-egress

The egress is a small container inside a [lemonfiber](https://github.com/lemonfiber/lemonfiber)
media stack. It stands beside a service that has no route off the host, such as the
request gate or the request service, and carries it to the few hosts outside the
machine it needs, and nowhere else.

This repository builds the container image `ghcr.io/lemonfiber/egress`. You do not run
it yourself: lemonfiber writes an egress beside each service whose manifest declares
`egress`, hands it the hosts that manifest names, and the bundle pins the image.

## Why it exists

A service the household reaches, or one holding another service's key, is safest with
no way off the machine. Some still need one host or two: the request service lists
titles from TheMovieDB, and the request gate checks a Plex token at plex.tv. The egress
is that one way out, held to those hosts.

## What it does

It listens on port 3128 as an HTTPS proxy. A request for a tunnel to port 443 of a
host it was handed is opened, and the service runs its own TLS through it, so the
egress reads nothing it carries. Every other request, a tunnel anywhere else, a plain
request, or one it cannot read, is refused with `403` and no connection is opened. A
tunnel to a listed host that does not answer is refused with `502`.

A listed host is resolved before its tunnel is opened. Where any address it stands for
is not out on the internet (this machine, a private or link-local network, a
unique-local, unspecified or multicast address, or an IPv6 address carrying one of
those), the tunnel is refused with `403` and the answer says which address. Otherwise
the tunnel connects to the addresses just checked, never to the name again, so a name
that changes its answer in between cannot carry the service inside. The ranges are the
ones lemonfiber's own check on a name refuses, read from the core's
`lemonfiber-outward`.

## How the stack runs it

| | |
| --- | --- |
| Settings | `EGRESS_HOSTS`: the hosts it carries to, separated by commas, each a lowercase host name of two labels or more. `EGRESS_HOST_ADDRESSES`: the addresses of the engine's host, separated by commas, none of which a tunnel is carried to. Both required: the egress refuses to start without either, or with anything that is not such a name or an address |
| Privilege | None. It runs as a non-root user with every capability dropped and a read-only root |
| Networks | A network of its own that reaches off the host, and one it shares with the service it carries alone |
| Health check | `egress health`, which asks the egress in its own container and counts its refusal as the answer |
| Its version | `egress version` prints `egress` and its version |

## Building and testing

You need Rust (the version in [`rust-toolchain.toml`](rust-toolchain.toml)) and
Docker.

```sh
cargo test
docker build -t egress .
```

Images are published on the release train, and the bundle pins the digest each
tag published.
