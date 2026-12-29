"""Flights of BDS for our move controls to repeat: stretches in which a flyer heads for one point, with the point.

BDS tells no waypoint. A phantom's is found from its pitch and yaw on every tick (two angles, three unknowns, five ticks
and more), a hovering mob's and a parrot's from the direction of its push once the drag is taken off.
"""
import math

FOLLOW, STEEPNESS = 0.2, 0.7


def dense(track, ticks):
    """The value on every tick of a track that has rows where it changed."""
    out, at, value = [], 0, None
    for tick in range(ticks + 1):
        while at < len(track) and track[at][0] <= tick:
            value = track[at][1]
            at += 1
        out.append(value)
    return out


def wrap(angle):
    return (angle + 180) % 360 - 180


def less(a, b, share=1.0):
    return [x - share * y for x, y in zip(a, b)]


def glide_angles(point, feet):
    # Up is positive here, as on no other actor.
    way = less(point, feet)
    across = math.hypot(way[0], way[2])
    # On a steep way this turns negative, and the phantom flies away from the point it climbs or falls to.
    flat = 1 - STEEPNESS * abs(way[1]) / max(across, 1e-9)
    return math.degrees(math.atan2(way[1], abs(flat) * across)), math.degrees(math.atan2(-way[0] * flat, way[2] * flat))


def glide_speed(pos, rot, tick):
    """The speed a phantom moved with on `tick`, from how much its climb followed its pitch."""
    step, last = less(pos[tick], pos[tick - 1]), less(pos[tick - 1], pos[tick - 2])
    climb = math.sin(math.radians(rot[tick][0]))
    return (step[1] - (1 - FOLLOW) * last[1]) / FOLLOW / (climb * abs(climb)) if climb ** 2 > 0.05 else None


def glide_stretches(pos, rot, first, last, least=8):
    """`(from, to, point)`: from `from` to `to` the phantom glided at `point`."""
    from scipy.optimize import least_squares
    found, tick = [], first
    while tick < last - 5:
        if any(pos[t] is None for t in range(tick - 2, tick + 5)):
            tick += 1
            continue

        def miss(point, ticks):
            out = []
            for t in ticks:
                pitch, yaw = glide_angles(point, pos[t - 1])
                out.append(pitch - rot[t][0])
                if abs(wrap(rot[t][1] - rot[t - 1][1])) < 3.99:
                    out.append(wrap(yaw - rot[t][1]) * 0.2)
            return out

        best = None
        for far in (2, 12):
            for turn in range(0, 360, 90):
                yaw, pitch = math.radians(rot[tick][1] + turn), math.radians(rot[tick][0])
                rise = far * math.tan(pitch) / (1 + STEEPNESS * abs(math.tan(pitch)))
                start = [pos[tick - 1][0] - far * math.sin(yaw), pos[tick - 1][1] + rise, pos[tick - 1][2] + far * math.cos(yaw)]
                tried = least_squares(miss, start, args=(range(tick, tick + 5),), max_nfev=40)
                if best is None or tried.cost < best.cost:
                    best = tried
        if best.cost > 1e-3:
            tick += 1
            continue
        point, end = best.x, tick + 4
        while end + 1 < last and pos[end + 1] is not None and abs(glide_angles(point, pos[end])[0] - rot[end + 1][0]) < 0.05:
            end += 1
            if (end - tick) % 4 == 0:
                point = least_squares(miss, point, args=(range(tick, end + 1),), max_nfev=40).x
        if end - tick >= least:
            point = least_squares(miss, point, args=(range(tick, end + 1),)).x
            found.append((tick, end, [round(float(x), 3) for x in point]))
        tick = end + 1
    return found


def glide(point, speed, feet, velocity, yaw, ticks, top=1.8):
    """The law of `mob::ai::glide` of ours: the feet and pitches of `ticks` ticks."""
    feet, velocity, out = list(feet), list(velocity), []
    for _ in range(ticks):
        velocity = [velocity[0] * 0.91, velocity[1], velocity[2] * 0.91]
        way = less(point, feet)
        flat = 1 - STEEPNESS * abs(way[1]) / max(math.hypot(way[0], way[2]), 1e-9)
        way = [way[0] * flat, way[1], way[2] * flat]
        before, old = speed, yaw
        yaw = wrap(yaw + max(-4, min(4, wrap(math.degrees(math.atan2(-way[0], way[2])) - yaw))))
        if abs(wrap(yaw - old)) < 3:
            speed += max(-0.005 * top / speed, min(0.005 * top / speed, top - speed))
        else:
            speed += max(-0.025, min(0.025, 0.2 - speed))
        climb, far = math.atan2(way[1], math.hypot(way[0], way[2])), math.hypot(*way)
        ahead = (-math.sin(math.radians(old)), math.sin(climb), math.cos(math.radians(old)))
        velocity = [v + (a * abs(w) / far * before - v) * FOLLOW for v, a, w in zip(velocity, ahead, way)]
        feet = [f + v for f, v in zip(feet, velocity)]
        out.append((feet, math.degrees(climb)))
    return out


def fit_glide(pos, rot, first, end, point):
    """The point and the speed with which the law comes closest to `pos`, and by how much it misses at most."""
    from scipy.optimize import least_squares
    start = pos[first - 1], less(pos[first - 1], pos[first - 2]), rot[first - 1][1]

    def miss(guess):
        flown = glide(guess[:3], max(guess[3], 0.02), *start, end - first + 1)
        return [a - b for t, (feet, _) in enumerate(flown) for a, b in zip(feet, pos[first + t])]

    speed = glide_speed(pos, rot, first) or 0.4
    best = min((least_squares(miss, [*point, s], x_scale=[1, 1, 1, 0.1], max_nfev=80) for s in (max(speed, 0.05), 0.2, 0.8)), key=lambda fit: fit.cost)
    return [float(x) for x in best.x[:3]], float(best.x[3]), max(map(abs, best.fun))


def fly(point, feet, velocity, ticks, kept=1.0):
    """The law of `navigation.fly` of ours: pushed by 0.02 straight at `point`; `kept` is 0.25 once the path is done."""
    out = []
    for _ in range(ticks):
        way = less(point, feet)
        far = max(math.hypot(*way), 1e-9)
        velocity = [v * drag * kept + 0.02 * w / far for v, drag, w in zip(velocity, (0.91, 1, 0.91), way)]
        feet = [f + v for f, v in zip(feet, velocity)]
        out.append(feet)
    return out


def fly_stretches(pos, first, last, least=8):
    """`(from, to, point, kept)` of a parrot that heads for one point: as long as the law repeats it to 0.002 blocks."""
    from scipy.optimize import least_squares
    found, tick = [], first
    while tick < last - least:
        best = None
        for kept in (1.0, 0.25):
            end, point = tick + 3, None
            while end < last and all(pos[tick - 2:end + 1]):
                start = pos[tick - 1], less(pos[tick - 1], pos[tick - 2])

                def miss(guess):
                    return [a - b for t, feet in enumerate(fly(guess, *start, end - tick + 1, kept)) for a, b in zip(feet, pos[tick + t])]

                push = [d - v * drag * kept for d, v, drag in zip(less(pos[tick], pos[tick - 1]), start[1], (0.91, 1, 0.91))]
                guess = point or [p + 100 * x for p, x in zip(pos[tick - 1], push)]
                fit = least_squares(miss, guess, max_nfev=60)
                if max(map(abs, fit.fun)) > 0.002:
                    break
                point, end = [float(x) for x in fit.x], end + 1
            if point and (best is None or end > best[1] + 1):
                best = (tick, end - 1, point, kept)
        if best and best[1] - tick + 1 >= (least if best[3] == 1 else 4):
            found.append(best)
            tick = best[1] + 1
        else:
            tick += 1
    return found


def hover(point, feet, velocity, ticks, flying_speed, height, multiplier):
    """The law of hovering mobs of ours at full speed, far from the end of the path; `point` is the floor of a cell."""
    speed, out = flying_speed * multiplier, []
    for _ in range(ticks):
        way = less([point[0], point[1] + (1 - height) / 2, point[2]], feet)
        far = max(math.hypot(way[0], way[2]), 1e-9)
        push = 0.98 * flying_speed
        velocity = [velocity[0] * 0.8645 + push * speed * way[0] / far, velocity[1] * 0.95 + push * max(-speed, min(speed, way[1])),
                    velocity[2] * 0.8645 + push * speed * way[2] / far]
        feet = [f + v for f, v in zip(feet, velocity)]
        out.append(feet)
    return out


def fit_hover(pos, first, end, *mob):
    """The point a hovering mob flew at from `first` to `end`, and by how much the law misses its feet at most."""
    from scipy.optimize import least_squares
    start = pos[first - 1], less(pos[first - 1], pos[first - 2])

    def miss(guess):
        return [a - b for t, feet in enumerate(hover(guess, *start, end - first + 1, *mob)) for a, b in zip(feet, pos[first + t])]

    fits = [least_squares(miss, [pos[end][0] + ahead, 1, 8.5]) for ahead in (1, 4, 15)]
    best = min(fits, key=lambda fit: fit.cost)
    return [float(x) for x in best.x], round(float(max(map(abs, best.fun))), 4)
