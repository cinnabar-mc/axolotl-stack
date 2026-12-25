"""The `chunks_player` group: a command block in each of 7 x 7 chunks around a player, made in a mixed
order; each notes its place in the tick."""

GRID = 7
# The player stands in the middle chunk, (0, 0).
MADE = [(n * 10) % (GRID * GRID) for n in range(GRID * GRID)]


def extras() -> dict:
    spots = {f'{n % GRID - 3},{n // GRID - 3}': [(n % GRID - 3) * 16 + 8, -60, (n // GRID - 3) * 16 + 8] for n in MADE}
    names = {spot: f'c{i}' for i, spot in enumerate(spots)}
    return {
        'functions': {f'at_{name}': ['scoreboard players add seq t 1', f'scoreboard players operation {name} t = seq t']
                      for name in names.values()},
        'blocks': {f'at_{name}': [('repeating_command_block', f'function tech/at_{name}')] for name in names.values()},
        'shared': {'spots': {name: [spot, spots[spot]] for spot, name in names.items()}},
        'players': ['BDSSweep'],
    }
