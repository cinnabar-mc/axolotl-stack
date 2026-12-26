---
status: accepted
date: 2026-12-25
decision-makers: [project owner]
---

# Let plugins show forms as the client's own JSON, and check every answer against the form

## Context and Problem Statement

Vanilla shows forms (buttons, two choices, settings) for behaviour-pack scripts. We run no scripts; our plugins are WebAssembly
components. They need forms for menus, warps and settings. How does a plugin describe one, and what does it get back from a
client that may be lying?

## Considered Options

- Typed records in the WIT world for every kind of form and field
- The JSON a Bedrock client reads, checked by the host
- A general import that sends any packet

## Decision Outcome

Chosen option: the second. `player.show-form(json)` returns the form's id; `on-form-response(player, form-id, answer)` brings
the answer as JSON, or says that the form was closed, or that the client was busy with another screen and never showed it (a form asked for in
chat arrives while the chat is still open).

- The format is Mojang's and public, plugin authors know it, and libraries that build it exist. A new kind of field needs no new
  version of our API to be drawn, only a line in the check of its answer.
- The host reads the form when it is shown, so it knows what may be answered. A button the form lacks, a number outside its slider
  or a second answer never reaches a plugin: it hears of a closed form. No plugin has to remember that check.
- The API becomes `0.3.0`: a component must export every function of the world, so a new callback breaks built plugins, which are
  refused at load with a message ([0009](0009-plugin-calls-are-synchronous-and-time-bounded.md) keeps calls synchronous, so an
  answer is a callback).

Typed records would let the compiler check a form, but put about ten types into the contract and a version bump behind each
client update. A library over the JSON can offer the same types later. An import for any packet would hand plugins the wire
format and skip every check.

### Consequences

- Good, because plugins get forms with three functions.
- Bad, because every plugin has to be built again for `0.3.0`.
- Bad, because kinds of fields we do not know are refused, though a newer client could draw them.
- `close-forms` closes the forms of all plugins: the packet names none.

### What a plugin shows besides forms

Toasts, data-driven screens, shapes, volumes, sounds, rendering settings and property overrides are typed calls, not JSON: there is
no text format of Mojang's for them, only packets. The host gives the ids, checks every value and answers with what is wrong. The
general import that sends any packet stays rejected for the reason above. They belong to `0.3.0`, which no release has.

Protocol 2259 (Bedrock 1.26.70) removed volumes and made the data of screens named variables with a number, a truth or a text. The
contract follows the packets, and is `0.4.0` since.

### Confirmation

`openspec/specs/plugin-host/spec.md` ("Plugins show forms", "Form answers are checked") and its tests.
