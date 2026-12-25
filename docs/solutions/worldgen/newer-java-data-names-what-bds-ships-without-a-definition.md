---
title: The data generator of the newest Java server says what BDS's undefined features are
area: worldgen
tags: [bedrock, java, data-generator, sulfur_caves, built-in features]
date: 2026-12-25
origin: PR #227
status: current
---

## Context
BDS's packs name features they do not define (`sulfur_pool`, `sulfur_spring_trail_to_surface_feature`) and ship others that
nothing refers to (`random_sulfur_spring_with_tuff_feature`). Our versions of the first were guesses, the second were never placed.

## What we learned
Java 26.3 has `sulfur_pool` and `rooted_sulfur_spring` as plain data. The spring's weights (200 : 90 : 20 : 5 for its four sizes) are those
of the pack's unused feature (20,000 : 9,000 : 2,000 : 500), which shows that the trail is a root system and places it. The same run
gives the climate points of the biomes.

## How to use it
`java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --server --reports --output <dir>` takes seconds and needs the JDK
of that version (25 for 26.3). Compare names, parts and weights with the packs first: equal weights are evidence, an equal name is not.
What it says about BDS stays `provisional` until measured.
