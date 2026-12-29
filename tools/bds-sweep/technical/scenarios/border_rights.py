"""The `border_rights` group (backlog B14): whom and what a border block lets through, how far up and down, and how wide it is."""


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 6))], 'shared': {
        'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 6))],
        'things': ['cow', 'zombie', 'villager_v2', 'bat', 'vex', 'ender_dragon', 'wither', 'boat', 'minecart', 'tnt', 'xp_orb', 'armor_stand', 'iron_golem', 'arrow', 'snowball',
                   'ender_pearl', 'fireball', 'splash_potion', 'thrown_trident', 'fishing_hook', 'wind_charge_projectile', 'shulker_bullet']}}
