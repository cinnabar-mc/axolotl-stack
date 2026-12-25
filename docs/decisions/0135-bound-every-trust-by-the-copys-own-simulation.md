---
status: proposed
date: 2026-12-25
decision-makers: [project owner (delegated)]
---

# Bound every trust by the copy's own simulation

## Context and Problem Statement

The server judges a player's inputs against its own simulated copy
([0040](0040-judge-player-movement-with-a-shared-simulation.md)) and trusts those the simulation does
not cover: a slower client, blocks and gear no BDS run has confirmed, crawl spaces, riptide spins, the
first input after a join. A trusted input used to hand the copy the client's reported velocity (up to 4
blocks a tick on each axis) and ground contact, and the next input started from them. A client that fell
a little short on every input and reported a high velocity moved 82 blocks a second and climbed 80, on
plain stone and without a correction. This is a hole of ours, not a BDS behaviour. How far may a trusted
input be believed? And as every input is a tick of movement, how many may a client send?

## Decision Drivers

- A client gains nothing by reporting false positions, velocities or landings, in any mix of trusts.
- An honest player is never corrected for something the server does not simulate, nor more often than
  before: eating, hunger, enchanted boots, knockbacks and effects it hears of late.
- One rule, so that a trust added later is safe without thinking of every attack again.

## Considered Options

1. **Keep the copy's own velocity** in a trusted input.
2. **Scale the reported velocity down** to the copy's for the slower client, and keep the other trusts'
   reach of 1.5 blocks sideways and 4 up.
3. **Judge everything:** simulate the enchantments and blocks by best guess.
4. **Simulate every input, and follow the client as far as the copy could have come itself** with what
   the trust is about; judge the rest.

## Decision Outcome

Chosen option: 4. Each trust names what it adds to the copy's own move (`Allowance`): a push, a top
speed, a climb. The copy goes to the nearest place to the client within that, if the player's box fits
along the way, and keeps the velocity the simulation leaves of such a move. An input within the
allowance is taken; what is left over is judged as usual.

What a client has not heard of yet is part of what it can be: near a trust the copy also tries the input
without the last knockback, with it now, with the effects of before, and with the keys let
go, and takes the one that fits. A knockback it does not show within 20
inputs is played on the copy after all and judged. While one plays out, a client's position and
reported velocity count only as far as other keys, or none, and its gear could have brought them.

**What the server does to a player is no trust.** A riptide trident's throw used to be one: the client
said it spun, and the copy followed. The server throws and releases tridents itself, so it gives the
copy the velocity (`PlayerMotion::give`), as for a knockback, and judges the client against it. Nothing
given is faster than 4 blocks a tick, or a throw every ten inputs of a glide adds up to 600 a second.

**A client's angles are ones a head can have.** The rules of a glide are measured from -60 to 60 degrees; at
a pitch of -320 they dive by the sine, climb by the sign, and give 20 blocks a tick for nothing. BDS does the
same (measured since: `pitch_m320_glide`), which is no reason to copy it. It neither
refuses nor clamps a swimmer's pitch of 120 but steers by its sine, so a pitch out of range counts as the one
from -90 to 90 with the same sine. Clamping it would have corrected that swimmer, and disconnecting is more
than BDS does. A yaw counts as sent within a turn, as BDS walks by it, and is wrapped past that.

**A player gets the inputs of the time that went by** (`movement::pace`): 20 a second, and up to 100 at
once for one that was silent, which is as long as a silent connection lives. The time of a tick in which the
server stood still counts on top, for as many ticks as reading its inputs takes at a quarter of the 64
packets a tick, then it is gone. Going by what was read instead (48 inputs, or 64 packets) held honest
clients that send other packets too, or let one store time with junk. An input past that is not
played, in anything a played one decides (falls, food, breaks, jumps), and is answered with a
correction. BDS answers a burst of 15 at once; whether it
stops a client that goes on so is not measured. This is a limit on what a client may send, which
[0114](0114-choose-rules-and-protection-not-single-switches.md) keeps closed in every tier.
Alternatives were to drop such inputs unseen (an honest client after a long lag would then never learn
where it is), to disconnect, and one input a server tick (corrects everybody whose packets come in pairs).

### Consequences

- Good, because in a search over 51 places the best mix of lies, impossible angles, hits, teleports, rockets and throws gets
  no farther with a trust than an honest player gets there or a client gets without one.
- Good, because honest players are corrected in no more of 100 random worlds than before, whatever they do of 13
  things, and one that is hit while it eats 90 times where it was 199. (Measured again on 2026-12-25 with the sprint
  the server reads; the numbers before that came from inputs no client sends.) Nine of those 1,300 runs are
  corrected 1 to 27 inputs earlier than before, all of them hit while eating, and 54 later or never; one that hears
  of a hit late is corrected again a few times more, 511 for 510 and 883 for 879. And less often in made-up play in the 21 places both rules know: 117,729 corrections against 132,526 in
  12 million inputs, most of them knockbacks heard of late.
- Good, because the decision left `unastar` for `unastar-rules`, where the attacks and honest players run in
  seconds.
- Bad, because the limits of leather boots in powder snow are guesses (the parity row's `provisional`):
  one too low corrects honest players, one too high helps a cheat a little.
- Bad, because a client that is trusted where a knockback reaches it can put it off for a second, once in
  ten: the server cannot tell it from one that hears of it late.
- Bad, because a client that saves up five seconds of inputs by standing still can play them at once.
- Bad, because an input near a trust that does not agree at once is simulated up to two dozen times. An
  honest player's costs half as much again on average (about 5 µs in the test worlds), and the most a
  client can force is 22 µs instead of 3.

### Confirmation

`crates/unastar-rules/src/movement/server/` has the tests: a lie for each trust, the search for the best
hostile sequence (`attack.rs`), and honest clients; `movement/pace.rs` those of the inputs. `crates/bds-sweep/tests/` replays every BDS trace and
100 random worlds through the same code. A new trust adds an `Allowance` and a place to the search.

## Pros and Cons of the Options

### 1. Keep the copy's own velocity

- Good, because it is one line.
- Bad, because it corrects honest players: one that eats keeps the copy's faster walk and falls behind it.

### 2. Scale the slower client's velocity down

- Good, because it closes the largest hole with little code.
- Bad, because the other trusts still reach 30 blocks a second sideways and 80 up, and their claims only
  need a free end.

### 3. Judge everything

- Good, because nothing is left to trust.
- Bad, because nobody has measured the enchantments and spins on BDS, and every wrong guess corrects an
  honest player.

## More Information

Depth strider, soul speed and swift sneak were trusts of this kind until BDS was recorded with them
(2026-12-25, `corpus-gear.json`). Now they are simulated and judged. That is the way out of a trust: measure
it, and take it away. It costs players who hear of a hit late the corrections anyone gets on plain stone,
which the trust had spared them.

The glitch register is decision 0114's: whether BDS itself takes slightly short positions with a large
reported velocity is a scenario for it, and changes nothing here.
