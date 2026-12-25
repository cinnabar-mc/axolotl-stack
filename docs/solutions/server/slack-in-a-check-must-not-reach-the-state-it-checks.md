---
title: Slack in a check must not reach the state it checks
area: server
tags: [movement, vehicles, anti-cheat, review]
date: 2026-12-25
origin: second review of the boats and minecarts (#172)
status: current
---

## Context
The judge of a steered boat takes a reported position up to 0.05 blocks beyond its bound. It capped
the speed it remembered, but stored the whole claimed way as the boat's velocity. The server's own
step, which runs for a refused report or an input that names no vehicle, starts from that velocity
and writes its result into the bound. By sending both kinds in turn a client rowed 12.9 instead of 8
blocks a second. A test with a client that only claims cannot see this.

## What we learned
Every value the server keeps after it accepts a report is a way into the next bound. Four of them
were open at once: the velocity across, the fall (a boat could be rowed down), the better of two
surfaces each tick (a mixed road counted as ice), and time (a tick the server moved the boat was
still saved up for later reports).

## How to apply
- List what the accepting branch writes, and for each value ask where it is read again. Only the
  position may hold the slack.
- Remember one consistent state per client that may be honest (here one that feels a surface at
  once, one that feels it a report late), not the better value of both.
- Test the ways into the state in turn, not one by one: `what_a_report_may_be_off_does_not_add_up`.
