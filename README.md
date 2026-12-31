# lemonfiber-egress

The egress is a small container inside a [lemonfiber](https://github.com/lemonfiber/lemonfiber)
media stack. It stands beside a service that has no route off the host, such as the
request gate or the request service, and carries it to the few hosts outside the
machine it needs, and nowhere else.

This repository builds the container image `ghcr.io/lemonfiber/egress`. You do not run
it yourself: lemonfiber writes an egress beside each service whose manifest declares
`egress`, hands it the hosts that manifest names, and the bundle pins the image.

The same image is also the line: the program that stands in a stack in place of the media
server where somebody connects their own. [What the line does](#the-line) is below. It also holds both
ends of the road to such a server [on another machine](#a-server-on-another-machine).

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

## The line

Somebody who already has a Jellyfin can connect it instead of having lemonfiber run one.
The line then stands in the stack under the media server's name, so every service there goes
on asking the address it always asked. It carries each request to the one address it was
handed, and to no other, whatever it is asked.

- **It passes requests on as they came.** Method, path, query, header fields and bodies are
  unchanged and streamed, ranges and websockets among them. It puts the server's base URL in
  front of every path, and names the server's host where its address is a name. Header
  fields meant for one connection alone are taken out, as RFC 9110 has it, and an upgrade to
  anything but a websocket is not asked for.
- **It refuses what is not a plain request for a path**, and opens no connection for it: a
  whole address, `CONNECT`, a path with a `.` or `..` step, two hosts, or a length that can
  be read two ways is answered `400`, and a head over 16 KiB or 100 fields `431`.
- **It follows no redirect.** One within that server is passed on as a path, without its host
  and its base URL. One to anywhere else is answered `502`. An answer that is no redirect
  loses a `Location` that leads elsewhere and a `Refresh` that names any address, and is
  passed on without them.
- **Only the stack's own door is believed about who asks.** From `LINE_GUARD` the fields
  `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` pass as they came. From
  anybody else they are taken off, and the address that connected is named in
  `X-Forwarded-For`. `Forwarded` and `X-Real-IP` are taken off every request.
- **Without encryption it connects only to this machine**, at an address it was handed as
  this machine's. With encryption it connects only where the certificate is the one it was
  handed the SHA-256 of, or, where it was handed none, one a public authority made out to
  the address's name, and never at one inside its own container, nor at a link-local, multicast or
  unspecified address. A name is
  resolved for each connection, those opened while it is looked up sharing the one answer, and
  connected to at the addresses that answer gave.
- **Where it cannot connect within 5 seconds, it closes the connection unanswered.** Once a
  request is passed on, it waits for as long as whoever asked does, and ends the request
  there when they leave: at once where the connection breaks, and within 30 seconds where they
  only close it, which looks the same as having nothing more to send.
- **It carries one request per connection**, and 128 at once from both ports together, of which
  one client has at most 64. A client is the address that asks, all those of one IPv6 `/64`
  being one. As many more wait up to 10 seconds for their turn, one client
  having at most half of those too. Whoever gets none is answered `503`. Whoever connects has 10
  seconds to send a whole head. Whoever sends a body is waited for 30 seconds in all, and one
  second more for each 8 KiB they sent. The connection is closed where they fall silent for 30 seconds
  while sending a body, where the server takes nothing of what is sent to it for as long, where
  the server sends nothing more of an answer it began for 5 minutes, where whoever asked reads
  nothing of an answer for 4 hours, and where nobody says anything on a websocket for 5 minutes.
- **Two clients together can still hold every place**, by asking for long answers and reading
  them slowly, which looks the same as pausing films. Everybody else is answered `503`
  meanwhile.
- **It runs in 160 MiB.** The kernel holds little of each connection. For up to sixteen answers
  of 1 MiB or more at once it grows the connection to the server to at most 2 MiB in each
  direction, so a film from a server at a distance keeps up. The two kernel settings below say
  so, and the line does not start where they say otherwise.
- **A paused film keeps one of those sixteen places**, as does every other long answer until it
  ends. One client holds at most twelve of them. Films beside it play as fast as before. While
  all sixteen are taken, one more film from a server 20 ms away gets about 3 MB/s (24 Mbit/s).
  That lasts until one of the sixteen ends, such as a paused film that is closed.
- **It holds no credential, and its log says nothing of a request.**

| | |
| --- | --- |
| Command | `egress line`, and `egress line health` as its health check, which asks the line itself and never the server. `egress line ask <path>`, run once before the line stands there, asks the address for that path and writes what answered |
| `LINE_ADDRESS` | The one address, base URL included, such as `http://192.168.1.20:8096/films` |
| `LINE_THIS_MACHINE` | This machine's addresses, separated by commas. It may be empty where the address is `https` |
| `LINE_CERTIFICATE_SHA256` | Optional, for an `https` address: the SHA-256 of the one certificate accepted there, in lower-case hexadecimal |
| `LINE_THROUGH`, `LINE_THROUGH_CERTIFICATE_SHA256` | Optional, for an `http` address on another machine: the one IP address and port every connection is opened to instead, encrypted, and the SHA-256 of the one certificate accepted there. `LINE_THIS_MACHINE` is then empty |
| `LINE_GUARD` | Optional: the one address the stack's guarded door asks from |
| `LINE_PORT`, `LINE_TLS_PORT` | The two ports it listens on, the second encrypted |
| Kernel settings | `net.ipv4.tcp_rmem=4096 131072 2097152` and `net.ipv4.tcp_wmem=4096 16384 2097152`, as `--sysctl` of its container, which needs a network of its own |
| Memory | A limit of 160 MiB |
| `LINE_CERTIFICATE` | The path of the PKCS#12, with an empty password, holding the certificate the encrypted port presents. It is read again at each handshake |
| Privilege | None. It runs as any user, with every capability dropped and a read-only root, and publishes no port |

It refuses to start where one of these but the optional ones is missing, where any does not
read or an address is not written in full, and where the address stands for the line itself.
It says which. An address that leads back here by way of another proxy, such as the stack's own
door, is not noticed: a request there goes round until no place is left, and is answered `503`.

## A server on another machine

A server on another machine that answers unencrypted is reached through a small program beside
it, which is this image too. It calls the stack, encrypted, and holds that connection open.
Both ends are the core's `lemonfiber-far`.

`egress join <code>` is the program. You do not write that command yourself: lemonfiber shows
it, with the code in it.

- **It listens on no port.** It calls the one address in the code, and says nothing there
  before the certificate is the one in the code.
- **It carries to one server**, the one in the code, which has to be on its own machine, and
  only what begins as an HTTP request for a path.
- **The stack can tell it three things**: to carry a request, to say whether the server
  answers, and to throw its key away. No address, no command and no other version.
- **Its key is made there and never leaves it.** It is kept in `/key`, where a volume belongs.
- **It shows a number** in its log, which you type where lemonfiber asks for it.
- **It does not narrow what the stack can ask of that server.** Whoever broke into the stack
  can ask it whatever lemonfiber may.
- `egress join --signed-in <code>` says that it runs only once somebody signed in there.

`egress far` is the stack's end, which lemonfiber writes into the stack. It takes the calls of
that one program and carries over them what the line asks. `egress far health` is its health
check, which asks neither the program nor the server.

| | |
| --- | --- |
| `FAR_PORT` | The port the program calls on, the only one that is published |
| `FAR_ASKED`, `FAR_LINE` | The one address and port it is asked on, and the one address the line asks from. They belong on a network with the line alone |
| `FAR_CERTIFICATE` | The path of the PKCS#12, with an empty password, holding the certificate both ports present |
| `FAR_OFFERED`, `FAR_MET` | The path of what lemonfiber offers, and of what this end met. It holds the secret and the key as hashes |
| Privilege | None, for either end: any user, every capability dropped and a read-only root |

## Building and testing

You need Rust (the version in [`rust-toolchain.toml`](rust-toolchain.toml)) and
Docker.

```sh
cargo test
docker build -t egress .
```

Images are published on the release train, and the bundle pins the digest each
tag published.
