---
status: accepted
date: 2026-10-12
governs: ARCH-045, ARCH-046, ARCH-047, ARCH-048, ARCH-049, ARCH-050, ARCH-052, ARCH-053, CORE-109, CORE-111
---
# 0012 Who counts as an agent: caller kinds from the process, not from the client's word

## Context
Any process running as you can connect to the core (§1.3, "Trust boundary, stated plainly"). The suite keeps yes/no confirmations when an AI agent deletes files, installs things or runs scripts, and caps that agents can't change. Both only work if the core can tell your own actions in an app from an agent's without trusting what a client says about itself. This record was written after the design review of 2026-12; the decision dates from the first design, with the `cli` and `mcp` details settled by plan 3.

## Alternatives considered (agent summary)
- **Trust the caller kind a client declares.** Rejected: any script could claim to be an app and answer its own confirmations.
- **Give the apps a secret, such as a token file.** Rejected: a file you can read can be read by every process running as you, agents included.
- **Let Claude Code's own permission prompt stand as the confirmation for its calls.** Rejected (Appendix F, `mcp_confirmation` `"core"`): no permission mode runs a marked call unanswered, but nothing promises that a person answers it on every surface.
- **Derive the kind from the client process and per-launch engine tokens, treat everything else as `cli`, an agent caller, and let only a verified app answer a confirmation.** Chosen.

## Decision
ARCH-045 to ARCH-050 decide the caller kind; ARCH-052, ARCH-053, CORE-109 and CORE-111 decide who is asked and who may answer. The rules above are the binding text.

## Consequences
- `lil` run from your own terminal is an agent caller (`cli`): its deletes, installs and scripts ask you in the shared dialog, as an agent's do (ARCH-052, CORE-109).
- A `lil-mcp` whose direct parent isn't `claude.exe`, a shell in between included, is `cli`, not `mcp` (ARCH-047); a forged or stale engine token is refused, never downgraded (ARCH-050).
- The defence is the verified connection plus a real input event in the shared dialog; the core can verify the connection, not the click (ARCH-053). Caps that agents can't change and soft deletes (CORE-110) stay as further defences.
- If it turns out wrong, every confirmation path changes with it.
