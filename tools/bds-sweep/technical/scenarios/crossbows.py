"""The `crossbows` group (backlog M8): the piglins' lanes are in the Nether, whose ticking area comes by command."""


def extras() -> dict:
    return {'console': [(0, 'execute in nether run tickingarea add 0 0 0 48 0 112 bolts true')]}
