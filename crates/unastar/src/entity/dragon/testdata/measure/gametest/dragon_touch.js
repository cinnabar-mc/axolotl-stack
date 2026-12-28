// A dragon set beside a player and, mirrored, a cow: what it does to them in its first ticks (it starts north, at yaw 0).
export const scenarios = {};
for (const up of [0, 3]) for (const along of [9, 7.5, 6, 4, 2, 0, -3, -6]) for (const across of [0, 3, 5, 7, 9]) {
  scenarios[`touch ${along} ${across} ${up}`] = {
    walls: false, size: [32, 12, 32], difficulty: 'Normal', rules: { mobGriefing: false },
    run: async (a) => {
      const player = a.player([16 + across, 1, 16 - along]);
      const cow = across ? a.spawn('cow', [16 - across, 1, 16 - along], { label: 'cow' }) : undefined;
      for (const one of [player, cow]) one?.addEffect('slow_falling', 400, { showParticles: false });
      player.addEffect('health_boost', 400, { amplifier: 20, showParticles: false });
      await a.wait(3);
      const y = 4 + up;
      player.teleport(a.middle([16 + across, y, 16 - along])); cow?.teleport(a.middle([16 - across, y, 16 - along]));
      const dragon = a.spawn('ender_dragon', [16, 4, 16], { label: 'dragon' });
      a.note('put', [along, across, up]);
      await a.wait(12);
      dragon.remove();
    },
  };
}
