---
id: BR-59
title: Send opt-in per-habit SMS follow-ups
status: backlog
priority: none
assignee: jpsyx
labels: [feature]
estimate:
project: PROJ-4
milestone: MS-15
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-59: Send opt-in per-habit SMS follow-ups

## Description

Configure automated SMS messages that check, at the end of the day, whether
certain high-priority habits were completed. This is opt-in per habit. The user
must explicitly say which habits get an SMS follow-up and at what time.
Example: configure "No caffeine" for an SMS, sent only if a receiver server is
configured, asking whether the day was caffeine-free. Based on the response,
the agent knows how to mark the habit.

Receiver SMS today is inbound: authenticated `POST /sms` jobs that an agent
answers. This task is outbound follow-up for chosen habits, gated on a
configured receiver, and it is not the same work as durable receiver jobs.

## Acceptance criteria

- [ ] A habit can be configured for SMS follow-up, including the send time. Habits without that config never get an SMS.
- [ ] Follow-up SMS is sent only if a receiver server is configured.
- [ ] At the configured time, an incomplete opted-in habit can trigger an SMS asking whether it was done.
- [ ] The agent marks the habit from the user's response.
- [ ] Default habits stay without SMS follow-up.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `docs/features.md` section "Habits and receiver servers" — receiver enablement, Twilio from-number, and authenticated `POST /sms`. Outbound habit SMS must require that a receiver is configured.
- `src/server/receiver/http/sms.rs` — inbound SMS webhook. Replies to a habit follow-up will arrive on this path and then need habit-aware handling.
- `src/tasks/complete/` — marking from the SMS answer should use native completion or an equivalent habit status write.
- `docs/product-manager/projects/PROJ-1-rearchitect-receiver-processing.md` — durable inbound SMS jobs. Habit follow-up can reuse delivery, but it is a different product concern from job durability.
- `docs/product-manager/tasks/BR-60-add-optional-indeterminate-habit-status.md` — SMS is most useful for habits that may still be unanswered at the chosen time, including indeterminate ones.

### Log

- 2026-12-26 created as part of PROJ-4.
