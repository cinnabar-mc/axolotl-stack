"""Round 5: infested blocks broken by the scripted survival player, for the
`scenarios` job on the circuit layout (`circuits.LAYOUT`).

The player stands two blocks south of an infested block at x=1, looking at
it, and breaks it (`mine`, the order the `mining` job gives) with a bare hand
or a tool; the block and the actors in the cell (the silverfish it lets out)
are read every tick.

- `infested_break`: every infested block by hand; infested stone with a
  wooden pickaxe, with a silk touch pickaxe, and with `doTileDrops` off;
  each on peaceful (the sweep world's difficulty) and on normal.
- `infested_creative`: the same breaks by a creative player (every kind once,
  infested stone five times), with silk touch, with `doTileDrops` off and on
  peaceful, and survival breaks in the same run as the control.
- `infested_destroy`: every kind removed by `/setblock ... destroy` and
  `/fill ... destroy`, infested stone replaced by stone with `destroy`, and
  each command without `destroy` as the control; with `doTileDrops` on and
  off and on peaceful, three times each.
- `infested_blast` (on the TNT layout, `tnt.LAYOUT`): a TNT or a creeper
  (set off by its spawn event, normal and charged) beside infested blocks;
  stone as the control, `doTileDrops` off, `mobGriefing` off, peaceful.
"""

from __future__ import annotations

from circuits import RB, at, key, put, timeline, wait

BOX = {'box': [[-1, -1, -2], [20, 4, 3]]}
BLOCKS = ['minecraft:infested_stone', 'minecraft:infested_cobblestone', 'minecraft:infested_stone_bricks',
          'minecraft:infested_mossy_stone_bricks', 'minecraft:infested_cracked_stone_bricks',
          'minecraft:infested_chiseled_stone_bricks', 'minecraft:infested_deepslate']
WOODEN = 'minecraft:wooden_pickaxe'
SILK = 'minecraft:diamond_pickaxe'


def broken(fam: str, name, block: str, hand: str | None, difficulty: str, before: list | None = None,
           ench: str = '') -> dict:
    give = (f'replaceitem entity {{player}} slot.weapon.mainhand 0 {hand} 1' if hand
            else 'replaceitem entity {player} slot.weapon.mainhand 0 minecraft:air')
    steps = [['build', [[at(1), block, {}, True]]],
             ['cmd', f'difficulty {difficulty}', at(1)],
             ['cmd', 'gamemode survival {player}', at(1)],
             ['cmd', give, at(1)]]
    if ench:
        steps.append(['cmd', f'enchant {{player}} {ench}', at(1)])
    steps += [['cmd', step, at(1)] for step in before or []]
    steps += [['cmd', 'tp {player} {cx} {y} {cz} 180 25', at(1, 0, 2)], wait(10)]
    line = timeline(160, [[2, ['mine', at(1), 3]], [120, ['stop']]], [at(1)])
    line.append(BOX)
    steps.append(line)
    if before:
        steps.append(['cmd', 'gamerule dotiledrops true', at(1)])
    steps.append(['cmd', 'difficulty peaceful', at(1)])
    return {'key': key(fam, [*name, difficulty]), 'family': fam, 'steps': steps}


def infested_break() -> list[dict]:
    fam = 'infested_break'
    items = []
    stone = 'minecraft:infested_stone'
    for difficulty in ('peaceful', 'normal'):
        items += [broken(fam, [block, 'hand'], block, None, difficulty) for block in BLOCKS]
        items.append(broken(fam, [stone, 'wooden_pickaxe'], stone, WOODEN, difficulty))
        items.append(broken(fam, [stone, 'silk_touch'], stone, SILK, difficulty, ench='silk_touch 1'))
        items.append(broken(fam, [stone, 'no_tile_drops'], stone, None, difficulty,
                            before=['gamerule dotiledrops false']))
    return items


def creative(name, block: str, hand: str | None = None, ench: str = '', mode: str = 'creative',
             difficulty: str = 'normal', drops: bool = True) -> dict:
    """One break by the scripted player in game mode `mode`: a creative break
    is over with its first input, a survival one takes longer."""
    fam = 'infested_creative'
    steps = [['build', [[at(1), block, {}, True]]],
             ['cmd', f'difficulty {difficulty}', at(1)],
             ['cmd', f'gamemode {mode} {{player}}', at(1)],
             ['cmd', f'replaceitem entity {{player}} slot.weapon.mainhand 0 {hand or "minecraft:air"}', at(1)]]
    if ench:
        steps.append(['cmd', f'enchant {{player}} {ench}', at(1)])
    steps += [['cmd', f'gamerule dotiledrops {str(drops).lower()}', at(1)],
              ['cmd', 'tp {player} {cx} {y} {cz} 180 25', at(1, 0, 2)], wait(10)]
    line = timeline(40 if mode == 'creative' else 60, [[2, ['mine', at(1), 3]], [30, ['stop']]], [at(1)])
    line.append(BOX)
    steps += [line, ['cmd', 'gamerule dotiledrops true', at(1)], ['cmd', 'gamemode creative {player}', at(1)],
              ['cmd', 'difficulty peaceful', at(1)]]
    return {'key': key(fam, [*name, mode, difficulty, 'drops' if drops else 'no_drops']), 'family': fam,
            'steps': steps}


def infested_creative() -> list[dict]:
    stone = BLOCKS[0]
    items = [creative([stone, 'hand', n], stone) for n in range(5)]
    items += [creative([block, 'hand', 0], block) for block in BLOCKS[1:]]
    for n in range(3):
        items.append(creative([stone, 'silk_touch', n], stone, SILK, 'silk_touch 1'))
        items.append(creative([stone, 'pickaxe', n], stone, SILK))
        items.append(creative([stone, 'hand', n], stone, drops=False))
        items.append(creative([stone, 'hand', n], stone, difficulty='peaceful'))
        # The control: the diamond pickaxe breaks it in survival too.
        items.append(creative([stone, 'pickaxe', n], stone, SILK, mode='survival'))
        items.append(creative([stone, 'pickaxe', n], stone, SILK, mode='survival', drops=False))
    return items


def rules(difficulty: str, drops: bool, griefing: bool = True) -> list:
    return [['cmd', f'difficulty {difficulty}', at(0)], ['cmd', f'gamerule dotiledrops {str(drops).lower()}', at(0)],
            ['cmd', f'gamerule mobgriefing {str(griefing).lower()}', at(0)]]


RESTORE = [['cmd', 'gamerule dotiledrops true', at(0)], ['cmd', 'gamerule mobgriefing true', at(0)],
           ['cmd', 'difficulty peaceful', at(0)]]


def infested_destroy() -> list[dict]:
    fam = 'infested_destroy'
    air = 'minecraft:air'
    items = []
    for difficulty, drops in (('normal', True), ('normal', False), ('peaceful', True)):
        for n in range(3):
            for block in BLOCKS:
                ways = {'setblock_destroy': ['setblock', at(1), air, {}, 'destroy'],
                        'fill_destroy': ['cmd', 'fill {x} {y} {z} {x} {y} {z} air destroy', at(1)]}
                if block == BLOCKS[0]:
                    ways |= {'setblock_replace': ['setblock', at(1), air, {}, 'replace'],
                             'setblock_stone_destroy': ['setblock', at(1), 'minecraft:stone', {}, 'destroy']}
                for way, event in ways.items():
                    line = timeline(20, [[2, event]], [at(1)])
                    line.append(BOX)
                    items.append({'key': key(fam, [block, way, n, difficulty, 'drops' if drops else 'no_drops']),
                                  'family': fam, 'steps': [['build', [[at(1), block, {}, True]]],
                                                           *rules(difficulty, drops), wait(4), line, *RESTORE]})
    return items


BLAST_BOX = {'box': [[-6, -3, -6], [6, 6, 6]]}
# Around the explosion at the cell's origin: beside it, two off, on a corner.
AROUND = [at(1), at(-1), at(0, 0, 1), at(2), at(-2), at(1, 1), at(-1, 0, -1), at(1, 0, 1)]


def infested_blast() -> list[dict]:
    fam = 'infested_blast'
    items = []

    def blast(name, source: str, block: str, difficulty='normal', drops=True, griefing=True) -> dict:
        build = [[o, block, {}, True] for o in AROUND]
        if source == 'tnt':
            build.append([at(0), 'minecraft:tnt', {'explode_bit': False}, True])
            events = [[2, put(at(0, 0, -1), RB)]]
        else:
            event = 'minecraft:start_exploding_forced'
            events = [[2, ['cmd', f'summon minecraft:creeper {{cx}} {{y}} {{cz}} 0 0 {event}', at(0)]]]
            if source == 'charged':
                events.append([3, ['cmd', 'event entity @e[type=creeper,x={cx},y={y},z={cz},r=2] '
                                          'minecraft:become_charged', at(0)]])
        line = timeline(105, events, AROUND)
        line.append(BLAST_BOX)
        return {'key': key(fam, [source, block, *name, difficulty, 'drops' if drops else 'no_drops',
                                 'griefing' if griefing else 'no_griefing']), 'family': fam,
                'steps': [['build', build], *rules(difficulty, drops, griefing), wait(4), line, *RESTORE]}

    stone = BLOCKS[0]
    for source in ('tnt', 'creeper'):
        items += [blast([n], source, stone) for n in range(4)]
        items += [blast([0], source, block) for block in BLOCKS[1:]]
    items += [blast([n], 'charged', stone) for n in range(2)]
    items += [blast([0], source, 'minecraft:stone') for source in ('tnt', 'creeper')]
    for n in range(3):
        for source in ('tnt', 'creeper'):
            items.append(blast([n], source, stone, drops=False))
            items.append(blast([n], source, stone, difficulty='peaceful') if source == 'tnt' else
                         blast([n], source, stone, griefing=False))
    return items


FAMILIES = {'infested_break': infested_break, 'infested_creative': infested_creative,
            'infested_destroy': infested_destroy, 'infested_blast': infested_blast}
