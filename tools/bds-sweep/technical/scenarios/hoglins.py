"""The `hoglins` group (backlog M8): lanes in the Nether, whose ticking area comes by command."""


def extras() -> dict:
    return {'console': [(0, 'execute in nether run tickingarea add 0 0 0 127 0 175 shun true')]}
