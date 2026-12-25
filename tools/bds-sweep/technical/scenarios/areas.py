"""The `areas` group: ticking areas without players."""


def extras() -> dict:
    return {'blocks': {'beat': [('repeating_command_block', 'setblock ~ ~2 ~ stone')]}}
