---
status: accepted
date: 2026-12-12
governs: AI-232, AI-002, AI-233, AI-036, CORE-057, AI-033
---
# 0008 Hosted models first for non-adult text-to-image

## Context
Every job runs on a route: a hosted provider's model or a local one. The earlier default was local first. Hosted models cost money per call, and each hosted provider applies its own content policy. Hosted flagship providers restrict adult material, so a user's adult work can't count on their APIs (owner decision 2026-10-20). This record supersedes 0003: it states the same decision with its reason worded about a user, and adds the narrowing of 2026-12-12 (owner decision): hosted first covers text-to-image only.

## Alternatives considered (agent summary)
- **Local first** (the earlier default), replaced by this decision.
- **Route automatically by content.** Not possible under AI-232 and AI-002: the suite never inspects content to choose a route, and never blocks or reroutes a job on content grounds.
- **Hosted first for every image operation, with ComfyUI's partner nodes as the default until direct hosted image APIs land.** Replaced 2026-12-12: hosted models differ widely in what an edit can do (a real mask, an honoured seed), so canvas edits default to local, and there is no partner-node stopgap.
- **Hosted first for non-adult text-to-image, local as an option, and you pick the model for every job.** Chosen.

## Decision
AI-232, with the defaults as settings-cascade values (CORE-057, AI-036).

## Consequences
- More work is metered and paid; the meter, optional caps and the dashboard track it (§2.6).
- Every route shows its provider's content-policy label, as information only (AI-233). The suite never tries to get around a provider's own rules: a refusal is Declined, a result of its own that is never retried or rerouted silently (AI-010).
- Adult work runs on local routes, or on hosted routes whose own terms allow it.
- If the choice is wrong, it is a change of default values, not of code paths.

## Addition (2026-12-18)
The standing decision behind this record, stated once: the suite has no content rules of its own (no filter, refusal or rewording, §0.1 "Not goals", AI-002, AI-188), labels nothing as adult (a local-only project says nothing about content, AI-256), and shows each provider's own policy as information only, never as a block, a warning before a run or a change of route (AI-233). Adult work is an ordinary use of the suite; which route it runs on is your choice, as the Decision above says.
