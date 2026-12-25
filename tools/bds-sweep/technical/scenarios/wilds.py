"""The `wilds` group (backlog M9): wild animals without a player. The goats rest a second or two between two rams and two jumps here instead of up to
five minutes, and look for a target again after a second: nothing else of their definition is changed."""


def restless(entity: dict) -> None:
    for part in (entity['components'], *entity.get('component_groups', {}).values()):
        for name in ('minecraft:behavior.ram_attack', 'minecraft:behavior.jump_to_block'):
            if name in part:
                rest = part[name]['cooldown_range']
                part[name]['cooldown_range'] = {'min': 1, 'max': 2} if isinstance(rest, dict) else [1, 2]
        if 'minecraft:attack_cooldown' in part:
            part['minecraft:attack_cooldown']['attack_cooldown_time'] = [1, 1]


def extras() -> dict:
    return {'changed': {'goat': restless}}
