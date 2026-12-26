"""The `chunks` group: a command block in each of 5 x 5 chunks, made in a mixed order, and three in one
chunk; each notes its place in the tick."""

GRID = 5
FIRST = (2, 2)          # the chunk of the grid's corner
# The order they are made in: steps of 7 through the 25.
MADE = [(n * 7) % (GRID * GRID) for n in range(GRID * GRID)]


def extras() -> dict:
    functions, blocks, spots = {}, {}, {}
    for n in MADE:
        x, z = n % GRID, n // GRID
        spots[f'c{x}{z}'] = [(FIRST[0] + x) * 16 + 8, -60, (FIRST[1] + z) * 16 + 8]
    # More of them in the middle chunk, at falling and rising coordinates.
    for name, dx, dz in [('in1', 14, 3), ('in2', 2, 14), ('in3', 5, 2)]:
        spots[name] = [(FIRST[0] + 2) * 16 + dx, -60, (FIRST[1] + 2) * 16 + dz]
    for name in spots:
        blocks[f'at_{name}'] = [('repeating_command_block', f'function tech/at_{name}')]
        functions[f'at_{name}'] = ['scoreboard players add seq t 1', f'scoreboard players operation {name} t = seq t']
    return {'functions': functions, 'blocks': blocks, 'shared': {'spots': spots}}
