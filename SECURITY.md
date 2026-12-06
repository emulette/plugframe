# Security policy

## Supported versions

Only the latest published release receives security fixes. Fixes ship in a new release of every affected crate; a
plugin built with plugframe gets them once it is rebuilt with that release and shipped again.

## Reporting a vulnerability

Do not report vulnerabilities in public issues, pull requests or discussions.

Report them privately through
[GitHub private vulnerability reporting](https://github.com/emulette/plugframe/security/advisories/new), or by email to
emu@muzium.kr. Include:

- the affected crate and version, OS and architecture, and the plugin format and host where it applies;
- what an attacker controls and what they gain;
- a minimal reproduction, such as a state or preset file, a plugin or a program, and the output or crash you see.

The maintainer aims to acknowledge a report within 7 days and keeps you informed as it is investigated and fixed. Once a
fix is released, the vulnerability is published as a GitHub security advisory, and submitted to the RustSec advisory
database where it applies, crediting you unless you prefer otherwise. Please keep the report private until then.

## Scope

In scope:

- Unsoundness reachable from a safe public API.
- Memory corruption, code execution or unbounded resource use in a plugin built with plugframe, caused by data a host or
  user hands it: a saved state, from a session or a preset file, settings as text, parameter text, and what the format
  adapters receive from a host.
- `cargo plugframe` fetching or running a validator or SDK other than the pinned one, such as a way around its commit or
  SHA-256 checks.
- The release workflow or the published crates, such as a way to publish code that is not in the tagged revision.

Out of scope:

- A plugin's own code, including what it does with data plugframe hands it.
- Bugs in hosts, in the format SDKs or in the validators. Report them to their vendors.
- Distribution signing, notarization and PACE signing, which belong to the plugin's distributor.
- Vulnerabilities in dependencies with no plugframe-specific impact. Report them upstream or to RustSec.
