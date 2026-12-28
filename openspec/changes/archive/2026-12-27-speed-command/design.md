# Design

A flight is a velocity for every input, not a scaled flying speed, and the server's copy of such a player follows its client instead of simulating it. The options and reasons are in [decision 0163](../../../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md).

The speed is a component of the player. It goes along to another dimension and ends with the session.
