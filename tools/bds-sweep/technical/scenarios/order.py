"""The pack of the `order` group: instruments that run at different points of a tick, each noting the
first tick in which it sees each change. `now` counts the script's callbacks, `seq` the instruments
of one tick."""

ORIGIN = (32, -60, 32)

# What to see: the test of `execute`, with `{name}` for the offsets below.
AT = {
    'coral': (1, 0, 1), 'sand': (3, 5, 1), 'landed': (3, 0, 1), 'lamp': (7, 0, 1), 'pushed': (1, 2, 4),
    'left': (1, 1, 4), 'furnace': (4, 0, 4), 'item': (7, 1, 4), 'water': (11, 0, 4), 'tnt': (13, 0, 1),
    'wheat1': (1, 0, 8), 'wheat2': (3, 0, 8), 'wheat3': (5, 0, 8), 'shot': (9, 1, 8), 'plate': (10, 0, 1),
    'comparator': (10, 0, 11),
    'console1': (13, 0, 8), 'console2': (14, 0, 8), 'console3': (15, 0, 8),
}
SEEN = {
    'coral': 'if block {coral} dead_tube_coral_block', 'sand': 'if block {sand} air', 'landed': 'if block {landed} sand',
    'lamp': 'if block {lamp} lit_redstone_lamp', 'left': 'unless block {left} stone', 'pushed': 'if block {pushed} stone',
    'furnace': 'if block {furnace} lit_furnace',
    'item': 'if score ready t matches 1.. positioned {item} unless entity @e[type=item,r=2.9]',
    'water': 'unless block {water} air',
    'tnt': 'if score ready t matches 1.. positioned {tnt} unless entity @e[type=tnt,r=3]',
    'wheat1': 'unless block {wheat1} wheat ["growth"=0]', 'wheat2': 'unless block {wheat2} wheat ["growth"=0]',
    'wheat3': 'unless block {wheat3} wheat ["growth"=0]',
    'shot': 'positioned {shot} if entity @e[type=item,r=2]',
    'plate': 'unless block {plate} wooden_pressure_plate ["redstone_signal"=0]',
    'comparator': 'if block {comparator} powered_comparator',
    'console1': 'if block {console1} stone', 'console2': 'if block {console2} stone',
    'console3': 'if block {console3} stone',
}
INSTRUMENTS = ['script', 'function', 'block_here', 'block_late', 'block_west', 'block_east', 'cart_here', 'cart_east']


def spot(name: str) -> str:
    return ' '.join(str(a + b) for a, b in zip(ORIGIN, AT[name]))


def extras() -> dict:
    functions = {}
    for who in INSTRUMENTS:
        lines = ['scoreboard players add seq t 1', f'scoreboard players operation order.{who} t = seq t']
        for name, test in SEEN.items():
            text = test.format(**{key: spot(key) for key in AT})
            lines.append(f'execute if score armed t matches 1.. if score {who}.{name} t matches 0 {text} '
                         f'run scoreboard players operation {who}.{name} t = now t')
        functions[f'see_{who}'] = lines
    commands = {f'see_{who}': f'function tech/see_{who}' for who in INSTRUMENTS if who[:5] in ('block', 'cart_')}
    return {
        'functions': functions, 'tick': ['see_function'],
        'blocks': {name: [('repeating_command_block', line), ('chain_command_block', DIRECT)]
                   for name, line in commands.items() if 'block' in name},
        'carts': {name: line for name, line in commands.items() if 'cart' in name},
        'shared': {'at': AT, 'instruments': INSTRUMENTS, 'names': list(SEEN), 'origin': ORIGIN},
        'console': [(3.6 + 0.33 * n, f'setblock {spot(name)} stone') for n, name in
                    enumerate(name for name in AT if name.startswith('console'))],
    }


# Whether `function` in a command block runs at once: the block chained to it copies the counter.
DIRECT = 'scoreboard players operation direct t = seq t'
