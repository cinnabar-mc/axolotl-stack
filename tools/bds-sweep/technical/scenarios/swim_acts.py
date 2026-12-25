"""The `swim_acts` group (backlog M7): what water mobs do when something happens to them. Axolotls and dolphins dry out in ten seconds here
instead of five and two minutes: nothing else of their definition is changed."""


def soon(entity: dict) -> None:
    for part in (entity['components'], *entity.get('component_groups', {}).values()):
        if 'minecraft:drying_out_timer' in part:
            part['minecraft:drying_out_timer']['total_time'] = 10


def extras() -> dict:
    return {'changed': {'axolotl': soon, 'dolphin': soon}}
