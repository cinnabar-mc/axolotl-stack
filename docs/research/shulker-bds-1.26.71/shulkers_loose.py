def extras():
    kinds = ['shulker_bullet', 'thrown_trident', 'wither_skull', 'fireball', 'llama_spit']
    return {'players': ['BDSSweep'], 'properties': {'difficulty': 'normal'}, 'actors': {kind: kind for kind in kinds}}
