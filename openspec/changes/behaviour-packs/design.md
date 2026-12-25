# Design

## One set of tables, chosen at the start

Loot and trade tables were process-wide statics. `registry::tables::Tables` is a small copyable handle on two of them:
the embedded ones, or a merged set that is leaked once per start with packs. Game code asks `Tables::of(world)`; without
packs it is the same static as before, so nothing is copied and no lookup is added to a tick.

Component compilers check table names without a world at hand. `Tables::while_compiling` names the set for the
thread that compiles the mobs, instead of a parameter through every component.

## Nothing a pack says may stop the start

The vanilla registries are compiled with `expect`: their data is ours. What comes from packs is accepted in steps:

1. every document alone (JSON, schema, names, ranges);
2. all of a family together with the vanilla ones; if that fails, one document after the other, and those that make it
   fail are left out. The common case costs one compilation.

A vanilla entity whose replacement cannot be compiled keeps its vanilla definition, with a line in the log. Loot rolls
have bounds of their own, because nested pools multiply.

## What BDS decides and we have not measured

The order of packs and the whole-document replacement follow the pack stack of vanilla. The numbers of new items and
entities on the wire are the next free ones, in the order of their names. These are `provisional` in the row.
