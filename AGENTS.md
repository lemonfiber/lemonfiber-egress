# AGENTS.md — lemonfiber-egress

> **Start at the roadmap and board on [lemonfiber.app](https://lemonfiber.app),
> rendered from the report of where every unreleased version stands. Then the
> rules** every repository shares:
> [working in the repositories](https://github.com/lemonfiber/spec/blob/main/50-governance/working-in-the-repositories.md)
> and [the rules for agents](https://github.com/lemonfiber/spec/blob/main/50-governance/ai-contributors.md).
> This file holds only what is true of this repository.

## What this repo is

The egress: the container lemonfiber writes beside a service that has no route off the host, carrying it to the hosts outside the machine its manifest names and nowhere else. Run as `egress far` and `egress join`, the same binary is the stack's end of the road to a media server on another machine, and the program beside that server. Run as `egress line`, it is the line: it stands in the stack in place of a media server lemonfiber does not run, and carries requests to that server's one address. One Rust binary crate and one distroless image carrying it. See the spec:
[`30-repos/lemonfiber-egress.md`](https://github.com/lemonfiber/spec/blob/main/30-repos/lemonfiber-egress.md).

## The one rule you cannot break here

**The egress carries only what it was handed.** It opens nothing but a tunnel to port 443 of a host `EGRESS_HOSTS` names, matched exactly, and refuses every other request without opening a connection. It refuses to start where it is handed no host or anything that is not a lowercase host name, or no address of the engine's host or anything that is not an address. It never reads what it carries: the service behind it runs its own TLS through the tunnel. A listed host is resolved first and refused where any address it stands for is not out on the internet, as the core's `lemonfiber-outward` classes it, or where any is an address of the engine's host it was handed, and the tunnel connects to the addresses that check passed, never to the name. A request that reaches any other host, port or address, or that it answers itself, is a defect however it is reached.

**The line carries to the one address it was handed.** No function under `src/line/` takes a host, a port or an address from a request or an answer: `Reaching` is made once at the start and is the only thing the running line opens a connection with. `egress line ask` runs apart from it, once, before the line stands anywhere: it asks the one address for one path, carrying nothing else, and is the only code that may do so without encryption at an address that is not this machine's, since which machine that is is what it finds out. It reaches no address of its own container, of a link alone, for many or for none, and sends nothing to a certificate it cannot trust. Nothing of the running line uses it. A request's head is judged as it was written, in `src/line/head.rs`, before anything else reads it, and what is refused there opens no connection. Every size and count is bounded, and so is every wait but the one for an answer to begin. What a request says of who asks is believed from `LINE_GUARD` alone. Nothing of a request goes into the log.

Where it is handed `LINE_THROUGH`, that place is the only one it connects to, over TLS to the one certificate it was handed, and its address is never looked up or connected to.

**The program beside a server on another machine does nothing the stack tells it but three things.** Both ends of that connection are the core's `lemonfiber-far`; `src/join.rs` and `src/far.rs` hold only what each is handed. A change that lets the stack hand that program an address, a command, a file or a version is a defect, as is one that has it listen.

## Code standards (enforced)

- `unsafe` is **forbidden**. No `unwrap`/`expect`/`panic`/`todo` in non-test code.
- **No lint suppressions in `src/`**: change the code or the rule, never `#[allow]`.
- The hosts are lemonfiber's to hand over, from the manifest of the service it carries. Nothing here names a host.
- The line's address, ports and certificate are lemonfiber's to hand over too. Nothing here names a product's port.
- Every line outside `main.rs` is covered by a test.
