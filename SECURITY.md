# Security policy

Saydo runs AI agents that read files, write files, run commands and can control the desktop on your computer. Its safety boundaries are part of the product, so reports about them are very welcome.

## Supported versions

Security fixes go to the `main` branch and into the next release. Only the latest release on the [Releases page](https://github.com/HayderHekmat/saydo/releases) is supported; older releases get no fixes. Please check that a problem still exists in the latest release or on the latest `main` before you report it.

Each release lists the SHA-256 of its files in `SHA256SUMS.txt`. The files are built by the [Release workflow](.github/workflows/release.yml) on GitHub's runners, not on a developer's machine. The program is not code-signed yet.

## Report a vulnerability

Do not open a public issue, discussion or pull request for a security problem.

Report it privately through GitHub: open the [Security tab](https://github.com/HayderHekmat/saydo/security) of this repository and choose **Report a vulnerability**, or go straight to [a new private advisory](https://github.com/HayderHekmat/saydo/security/advisories/new).

Please include:

- What an attacker can do, and what they need first (a crafted file in the working folder, a malicious MCP server, network access to the UI, and so on).
- The steps to reproduce it, with the Saydo commit, the operating system and the model or local CLI in use.
- The matching receipt or lines of `.saydo/ledger.jsonl`, if they help, after removing anything private.

We will confirm the report, keep you informed in the advisory while we work on a fix, and credit you in the advisory unless you ask us not to. Please give us a reasonable time to fix the problem before you talk about it publicly.

## What counts as a vulnerability

The [Safety](README.md#safety) section of the README lists what Saydo promises. A way around any of these is in scope:

- An agent reads or writes outside its folder, including through symlinks.
- A command runs although no allowed prefix matches it.
- A secret's real value reaches the model, a receipt, a chat or the activity log.
- An agent changes `saydo.json`, `.saydo/`, `.git` or an installed skill, or starts using a skill draft without the user.
- Plan mode or an advisor writes a file, runs a command, changes shared memory, or calls an MCP tool that is not marked read-only.
- Computer use acts beyond the mode the user chose (for example, input in Observe or Dry run), or Stop, double `Esc` or the emergency switch fail to stop it.
- An entry in the hash-chained activity log can be changed or removed without `ledger verify` noticing.
- The UI or loopback proxy answers a request from another host or another website on the default local setup (both validate `Host`/`Origin` fail-closed, and outbound proxy/webhook clients enforce connect-time DNS rebinding protection via `SafeDnsResolver`), or accepts a remote request without the token.
- Content an agent reads (a file, a web page, an MCP result) makes Saydo break one of the rules above. Prompt injection that only changes what the model says, without crossing a boundary, is a model problem and not a Saydo vulnerability.

## Known limits, not vulnerabilities

These are documented in [Known limits](README.md#known-limits) and are not treated as vulnerabilities on their own:

- Remote access uses one shared token over plain HTTP. Put a TLS proxy in front on a network you do not control.
- A command whose prefix you allowed can do whatever that program can do. Allowing a shell or an interpreter (for example `powershell` or `python`) allows everything.
- In voice mode, the browser may send speech to its vendor's speech service.
- Someone who already controls your user account can read and change the working folder.

## Automated checks

`.github/workflows/security.yml` runs on every push and pull request and once a week. `cargo audit` checks `Cargo.lock` against the RustSec advisory database, and gitleaks scans the whole history for committed secrets.
