"""The website's opening shot, made in Blender from nothing but this file and
the pictures of website/screens. website/render-film.sh runs it; see README.md.

    blender -b --factory-startup -P website/film.py -- --cut wide --screens /tmp/screens --out /tmp/wide

One take of 181 frames. The camera rests on frames 0, 60, 120 and 180, where
the page's four texts are:
  0    the relay, a slab in the shape of Hawk's mark
  60   a PC and a phone, each with its line to the relay
  120  what goes through: lit where it's opened, shut in between
  180  the phone, with the PC's desktop on it
"""

import argparse
import math
import random
import re
import sys
from pathlib import Path

import bpy
from mathutils import Vector

HERE = Path(__file__).resolve().parent
LAST = 180

ACCENT = (0.0, 0.665, 0.738, 1)  # #00d5df
MARK_HEIGHT = 6.0
# The slot in the mark that everything passes through, in the SVG's units.
SLOT = (374, 318)
PC_AT = Vector((0, 11, 0))
PHONE_AT = Vector((0, -10, 0))

parser = argparse.ArgumentParser()
parser.add_argument("--cut", choices=["wide", "tall"], default="wide")
parser.add_argument("--out", required=True)
parser.add_argument("--screens", type=Path, required=True, help="where desktop.png and phone.png are")
parser.add_argument("--frames", default=f"0-{LAST}", help="e.g. 0-180, or 0,60,120")
parser.add_argument("--samples", type=int, default=64)
parser.add_argument("--percent", type=int, default=100)
parser.add_argument("--threads", type=int, default=0)
args = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :])
WIDE = args.cut == "wide"

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


# ---- materials -----------------------------------------------------------------------


def surface(name, color, metallic=0.0, roughness=0.5, coat=0.0):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    shader = next(node for node in material.node_tree.nodes if node.type == "BSDF_PRINCIPLED")
    shader.inputs["Base Color"].default_value = (*color, 1)
    shader.inputs["Metallic"].default_value = metallic
    shader.inputs["Roughness"].default_value = roughness
    shader.inputs["Coat Weight"].default_value = coat
    return material


def glow(name, color, strength, image=None):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    nodes.clear()
    emission = nodes.new("ShaderNodeEmission")
    emission.inputs["Color"].default_value = color
    emission.inputs["Strength"].default_value = strength
    if image is not None:
        texture = nodes.new("ShaderNodeTexImage")
        texture.image = bpy.data.images.load(str(image))
        texture.extension = "EXTEND"
        links.new(texture.outputs["Color"], emission.inputs["Color"])
    output = nodes.new("ShaderNodeOutputMaterial")
    links.new(emission.outputs[0], output.inputs["Surface"])
    return material


def floor_surface():
    """Wet black stone, with the hairlines of the console's grid."""
    material = surface("floor", (0.010, 0.012, 0.014), roughness=0.2, coat=0.6)
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = next(node for node in nodes if node.type == "BSDF_PRINCIPLED")

    def math_node(operation, *inputs):
        node = nodes.new("ShaderNodeMath")
        node.operation = operation
        for index, value in enumerate(inputs):
            if isinstance(value, (int, float)):
                node.inputs[index].default_value = value
            else:
                links.new(value, node.inputs[index])
        return node.outputs[0]

    where = nodes.new("ShaderNodeTexCoord").outputs["Object"]
    split = nodes.new("ShaderNodeSeparateXYZ")
    links.new(where, split.inputs[0])
    lines = []
    for axis in ("X", "Y"):
        # The distance to the nearest line, one every two units.
        beside = math_node("PINGPONG", split.outputs[axis], 1.0)
        lines.append(math_node("LESS_THAN", beside, 0.007))
    grid = math_node("MAXIMUM", *lines)
    links.new(math_node("MULTIPLY", grid, 0.05), shader.inputs["Emission Strength"])
    shader.inputs["Emission Color"].default_value = (0.6, 0.75, 0.8, 1)

    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 0.55
    noise.inputs["Detail"].default_value = 6
    links.new(where, noise.inputs["Vector"])
    links.new(math_node("ADD", math_node("MULTIPLY", noise.outputs[0], 0.3), 0.04), shader.inputs["Roughness"])
    return material


# ---- shapes --------------------------------------------------------------------------


def mark_path():
    """The mark's outline from the favicon, as (point, handle before, handle after)."""
    text = (HERE.parent / "public/favicon.svg").read_text()
    path = re.search(r'<path[^>]*\bd="([^"]+)"', text).group(1)
    points = []
    for command, numbers in re.findall(r"([MLCZ])([^MLCZ]*)", path):
        values = [float(number) for number in numbers.split()]
        pairs = list(zip(values[::2], values[1::2]))
        if command in "ML":
            points.append([pairs[0], None, None])
        elif command == "C":
            # A C can carry several curves, one after the other.
            for start in range(0, len(pairs), 3):
                before, after, end = pairs[start : start + 3]
                points[-1][2] = before
                points.append([end, after, None])
    return points


SCALE = MARK_HEIGHT / 696  # the mark is 696 of the SVG's units high


def on_mark(point):
    return Vector(((point[0] - 546) * SCALE, (890 - point[1]) * SCALE, 0))


def plate(name, material, depth, bevel, offset, along):
    curve = bpy.data.curves.new(name, "CURVE")
    curve.dimensions = "2D"
    curve.fill_mode = "BOTH"
    curve.resolution_u = 24
    curve.extrude = depth / 2 - bevel
    curve.bevel_depth = bevel
    curve.bevel_resolution = 3
    curve.offset = offset
    outline = mark_path()
    spline = curve.splines.new("BEZIER")
    spline.bezier_points.add(len(outline) - 1)
    spline.use_cyclic_u = True
    for target, (point, before, after) in zip(spline.bezier_points, outline):
        target.handle_left_type = target.handle_right_type = "FREE"
        target.co = on_mark(point)
        target.handle_left = on_mark(before or point)
        target.handle_right = on_mark(after or point)
    curve.materials.append(material)
    made = bpy.data.objects.new(name, curve)
    # Upright, facing -Y.
    made.rotation_euler = (math.pi / 2, 0, 0)
    made.location = (0, along, FLOAT)
    scene.collection.objects.link(made)
    return made


def box(name, size, material, bevel=0.0, parent=None, at=(0, 0, 0)):
    x, y, z = (side / 2 for side in size)
    corners = [(i * x, j * y, k * z) for i in (-1, 1) for j in (-1, 1) for k in (-1, 1)]
    faces = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(corners, [], faces)
    mesh.materials.append(material)
    made = bpy.data.objects.new(name, mesh)
    if bevel:
        edge = made.modifiers.new("edge", "BEVEL")
        edge.width, edge.segments = bevel, 3
    made.location = at
    made.parent = parent
    scene.collection.objects.link(made)
    return made


def screen(name, width, height, material, parent, at):
    """A lit rectangle facing -Y, with the picture the right way up."""
    x, z = width / 2, height / 2
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata([(-x, 0, -z), (x, 0, -z), (x, 0, z), (-x, 0, z)], [], [(0, 1, 2, 3)])
    corners = mesh.uv_layers.new()
    for loop, corner in zip(corners.data, [(0, 0), (1, 0), (1, 1), (0, 1)]):
        loop.uv = corner
    mesh.materials.append(material)
    made = bpy.data.objects.new(name, mesh)
    made.location, made.parent = at, parent
    scene.collection.objects.link(made)
    return made


def empty(name, at):
    made = bpy.data.objects.new(name, None)
    made.location = at
    scene.collection.objects.link(made)
    return made


lamps = []


def light(name, at, towards, size, power, color=(1, 1, 1)):
    lamp = bpy.data.lights.new(name, "AREA")
    lamp.shape, lamp.size, lamp.size_y = "RECTANGLE", *size
    lamp.energy, lamp.color = power, color
    made = bpy.data.objects.new(name, lamp)
    made.location = at
    made.rotation_euler = (Vector(towards) - Vector(at)).to_track_quat("-Z", "Y").to_euler()
    # It lights and is reflected, but isn't itself in the picture.
    made.visible_camera = False
    scene.collection.objects.link(made)
    lamps.append(made)
    return made


# ---- the set -------------------------------------------------------------------------

FLOAT = 0.35  # how far the mark hovers over the floor
metal = surface("metal", (0.075, 0.085, 0.095), metallic=0.75, roughness=0.36, coat=0.25)
case = surface("case", (0.03, 0.033, 0.037), metallic=0.9, roughness=0.32)
shell = surface("shell", (0.30, 0.33, 0.36), metallic=1.0, roughness=0.3)
# Brighter than this it would only turn white.
live = glow("live", ACCENT, 7)

ground = bpy.data.meshes.new("ground")
ground.from_pydata([(-90, -90, 0), (90, -90, 0), (90, 90, 0), (-90, 90, 0)], [], [(0, 1, 2, 3)])
ground.materials.append(floor_surface())
floor = bpy.data.objects.new("ground", ground)
scene.collection.objects.link(floor)

# Two plates with the light between them: what's live wears the accent.
plate("front", metal, 0.34, 0.04, 0, -0.23)
plate("back", metal, 0.34, 0.04, 0, 0.23)
plate("seam", live, 0.13, 0.001, -0.03, 0)

HEIGHT = FLOAT + on_mark(SLOT).y  # the line's height: the slot's
LINE_X = on_mark(SLOT).x

desktop = glow("desktop", (1, 1, 1, 1), 1.6, args.screens / "desktop.png")
handheld = glow("handheld", (1, 1, 1, 1), 1.5, args.screens / "phone.png")

pc = empty("pc", (LINE_X, PC_AT.y, 0))
box("panel", (7.0, 0.14, 7.0 * 9 / 16), case, 0.04, pc, (0, 0.08, HEIGHT))
screen("view", 6.84, 6.84 * 9 / 16, desktop, pc, (0, -0.001, HEIGHT))
box("neck", (0.42, 0.14, HEIGHT - 1.9), case, 0.03, pc, (0, 0.3, (HEIGHT - 1.9) / 2))
box("foot", (2.4, 1.3, 0.07), case, 0.02, pc, (0, 0.3, 0.035))

# Held sideways, as one does to see a whole desktop.
phone = empty("phone", (LINE_X, PHONE_AT.y, HEIGHT))
PHONE = 4.4
box("body", (PHONE + 0.16, 0.15, PHONE * 1080 / 2340 + 0.16), case, 0.06, phone, (0, 0.078, 0))
screen("glass", PHONE, PHONE * 1080 / 2340, handheld, phone, (0, -0.001, 0))


HAZE = [  # towards, how wide in degrees, colour
    ((0.55, 0.83, 0.13), 28, (0.004, 0.024, 0.030)),
    ((0.86, 0.5, 0.08), 26, (0.003, 0.017, 0.022)),
    ((0.6, 0.8, 0.05), 62, (0.001, 0.005, 0.007)),
    ((1, -0.25, 0.02), 38, (0.003, 0.015, 0.020)),
    ((0.12, -1, 0.02), 32, (0.016, 0.009, 0.030)),
]


def night():
    """Black overhead, and a little light along the horizon for what's dark to
    stand out against."""
    scene.world = bpy.data.worlds.new("night")
    scene.world.use_nodes = True
    nodes, links = scene.world.node_tree.nodes, scene.world.node_tree.links
    background = next(node for node in nodes if node.type == "BACKGROUND")
    split = nodes.new("ShaderNodeSeparateXYZ")
    links.new(nodes.new("ShaderNodeTexCoord").outputs["Generated"], split.inputs[0])
    ramp = nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.interpolation = "EASE"
    low, high = ramp.color_ramp.elements
    low.position, low.color = 0.0, (0.0105, 0.0165, 0.0205, 1)
    high.position, high.color = 0.34, (0.0009, 0.0012, 0.0016, 1)
    links.new(split.outputs["Z"], ramp.inputs[0])
    # And a haze behind what each of the shots is about.
    sky = ramp.outputs[0]
    for towards, size, color in HAZE:
        near = nodes.new("ShaderNodeVectorMath")
        near.operation = "DOT_PRODUCT"
        links.new(nodes.new("ShaderNodeTexCoord").outputs["Generated"], near.inputs[0])
        near.inputs[1].default_value = Vector(towards).normalized()
        falloff = nodes.new("ShaderNodeMapRange")
        falloff.interpolation_type = "SMOOTHERSTEP"
        falloff.inputs["From Min"].default_value = math.cos(math.radians(size))
        falloff.inputs["From Max"].default_value = 1
        links.new(near.outputs["Value"], falloff.inputs["Value"])
        added = nodes.new("ShaderNodeMix")
        added.data_type, added.blend_type = "RGBA", "ADD"
        added.clamp_factor = True
        links.new(falloff.outputs[0], added.inputs["Factor"])
        links.new(sky, added.inputs["A"])
        added.inputs["B"].default_value = (*color, 1)
        sky = added.outputs["Result"]
    links.new(sky, background.inputs["Color"])


night()
# Long soft lights, close to the mark's own planes: a flat side is only seen
# by what slides along it.
light("over", (0, -3.5, 13), (0, 0, 2), (16, 3), 1100, (0.86, 0.94, 1))
light("front", (-8.5, -7, 8.5), (1.4, 0, 2.6), (1.6, 9), 1900, (0.9, 0.96, 1))
light("edge", (9.5, 4.5, 6), (1.5, 0, 3.4), (0.8, 10), 2600, (0.45, 0.93, 1))
light("back", (-8, 7, 6), (0, 0, 3.4), (0.8, 9), 900, (0.6, 0.95, 1))
sweep = light("sweep", (-9, -9, 5), (0, 0, 3.4), (0.35, 8), 900)
# The floor mirrors what stands on it, not the lamps.
apart = bpy.data.collections.new("all but the floor")
apart.objects.link(floor)
apart.collection_objects[0].light_linking.link_state = "EXCLUDE"
for lamp in lamps:
    lamp.light_linking.receiver_collection = apart


def dust():
    """A little of it in the air: what's near or far of the focus goes soft."""
    rng = random.Random(7)
    mesh = bpy.data.meshes.new("mote")
    side = 0.011
    mesh.from_pydata(
        [(side, 0, 0), (-side, 0, 0), (0, side, 0), (0, -side, 0), (0, 0, side), (0, 0, -side)],
        [],
        [(0, 2, 4), (2, 1, 4), (1, 3, 4), (3, 0, 4), (2, 0, 5), (1, 2, 5), (3, 1, 5), (0, 3, 5)],
    )
    mesh.materials.append(glow("mote", (0.35, 0.75, 0.85, 1), 0.55))
    for index in range(420):
        mote = bpy.data.objects.new(f"mote{index}", mesh)
        mote.location = (rng.uniform(-15, 13), rng.uniform(-13, 14), rng.uniform(0.2, 9))
        mote.scale = (rng.uniform(0.5, 1.5),) * 3
        scene.collection.objects.link(mote)


dust()


# ---- what passes through -------------------------------------------------------------

# Each packet is a lit core and the two halves of a box that shuts around it.
SIDE = 0.34
packets = []
for index in range(26):
    core = box(f"core{index}", (SIDE * 0.6,) * 3, live)
    halves = [box(f"half{index}{side}", (SIDE, SIDE / 2 - 0.004, SIDE), shell, 0.012) for side in "ab"]
    packets.append((core, halves))

START, END = PC_AT.y - 0.3, PHONE_AT.y + 0.4


def smooth(low, high, value):
    value = min(1, max(0, (value - low) / (high - low)))
    return value * value * (3 - 2 * value)


def place_packets(frame):
    spacing = 1 / len(packets)
    for index, (core, halves) in enumerate(packets):
        # Uneven, like traffic, but the same every time.
        jitter = math.sin(index * 12.9898) * 0.28 * spacing
        along = (index * spacing + jitter + frame / LAST * 0.62) % 1
        y = START + (END - START) * along
        # Shut soon after the PC, opened just before the phone.
        shut = smooth(4.6, 6.0, START - y) * smooth(1.6, 2.7, y - END)
        size = smooth(0, 0.5, START - y) * smooth(0, 0.35, y - END)
        # Nothing moves before the PC wakes, from it outwards; and all have
        # arrived by the end.
        size *= smooth(along, along + 0.25, (frame - 32) / 24) * (1 - smooth(142, 156, frame))
        core.location = (LINE_X, y, HEIGHT)
        core.scale = (size,) * 3
        for side, half in zip((-1, 1), halves):
            gap = SIDE / 4 + (1 - shut) * 0.3
            half.location = (LINE_X, y + side * gap, HEIGHT)
            half.scale = (size,) * 3


# ---- the camera ----------------------------------------------------------------------

lens = bpy.data.cameras.new("camera")
camera = bpy.data.objects.new("camera", lens)
scene.collection.objects.link(camera)
scene.camera = camera
lens.sensor_fit = "HORIZONTAL" if WIDE else "VERTICAL"
lens.dof.use_dof = True
lens.dof.aperture_fstop = 1.1

X, Z = LINE_X, HEIGHT
# Frame: where it is, what it looks at, focal length, and how far the subject
# sits off the middle, to leave the texts their place.
if WIDE:
    SHOTS = {
        0: ((-7.2, -12.4, 1.0), (0.3, 0, 3.6), 35, (-0.19, 0.0)),
        28: ((-12, -13.4, 2.6), (0.1, 0.2, 3.5), 34, (-0.13, 0.03)),
        60: ((-23, -13.5, 7.8), (0, 0, 2.9), 31, (0.0, 0.12)),
        92: ((-11.5, 1.5, 5.4), (X, 2.9, Z - 0.1), 33, (-0.02, 0.09)),
        120: ((-5.6, 5.6, Z + 1.0), (X, 3.4, Z - 0.05), 30, (0.0, 0.12)),
        138: ((X - 0.5, 4.3, Z + 0.5), (X, -2, Z + 0.04), 24, (0, 0.02)),
        152: ((X, 0.2, Z + 0.12), (X, -6, Z + 0.02), 24, (0, 0)),
        180: ((X - 1.5, -2.6, Z + 0.45), (X, -10, Z), 33, (-0.17, 0.055)),
    }
else:
    SHOTS = {
        0: ((-6.2, -17.5, 1.3), (0.1, 0, 3.4), 30, (0, -0.13)),
        28: ((-11, -17, 3.0), (0, 0.4, 3.3), 30, (0, -0.13)),
        60: ((-13.5, -27.5, 14), (0.3, 0, 2.4), 24, (0, -0.14)),
        92: ((-14, 0.5, 6.6), (X, 2.2, Z), 26, (0, -0.12)),
        120: ((-8.4, 5.0, Z + 1.5), (X, 1.9, Z), 24, (0, -0.12)),
        138: ((X - 0.5, 4.3, Z + 0.5), (X, -2, Z + 0.04), 22, (0, -0.03)),
        152: ((X, 0.2, Z + 0.12), (X, -6, Z + 0.02), 21, (0, -0.03)),
        180: ((X - 0.9, -1.0, Z + 0.35), (X, -10, Z), 20.5, (0, -0.13)),
    }


def between(values, frame):
    """A smooth curve through the shots (monotone cubic: it never overshoots)."""
    keys = sorted(values)
    if frame <= keys[0]:
        return values[keys[0]]
    if frame >= keys[-1]:
        return values[keys[-1]]
    slopes = {}
    steps = [(values[b] - values[a]) / (b - a) for a, b in zip(keys, keys[1:])]
    # At rest at both ends, and nearly so where a text is read.
    for index, key in enumerate(keys):
        if index in (0, len(keys) - 1) or steps[index - 1] * steps[index] <= 0:
            slopes[key] = 0
        else:
            slopes[key] = 2 / (1 / steps[index - 1] + 1 / steps[index])
        if key in (60, 120):
            slopes[key] *= 0.35
    low = max(key for key in keys if key <= frame)
    high = min(key for key in keys if key > frame)
    span, t = high - low, (frame - low) / (high - low)
    return (
        (2 * t**3 - 3 * t**2 + 1) * values[low]
        + (t**3 - 2 * t**2 + t) * span * slopes[low]
        + (-2 * t**3 + 3 * t**2) * values[high]
        + (t**3 - t**2) * span * slopes[high]
    )


def set_frame(frame):
    def at(part, axis=None):
        return between({key: shot[part] if axis is None else shot[part][axis] for key, shot in SHOTS.items()}, frame)

    camera.location = [at(0, axis) for axis in range(3)]
    looks_at = Vector([at(1, axis) for axis in range(3)])
    camera.rotation_euler = (looks_at - camera.location).to_track_quat("-Z", "Y").to_euler()
    lens.lens = at(2)
    lens.shift_x, lens.shift_y = at(3, 0), at(3, 1)
    # Close by, only what's looked at is sharp; from afar, everything.
    lens.dof.focus_distance = (looks_at - camera.location).length

    # The PC and the phone turn to the camera as it goes by, and back to the
    # line while nobody looks.
    pc.rotation_euler.z = -0.72 * (1 - smooth(66, 92, frame)) - 0.42 * smooth(80, 104, frame)
    phone.rotation_euler.z = -0.95 + (math.pi + 0.95) * smooth(72, 112, frame)
    # First there's the relay alone. The PC comes up out of the floor with its
    # screen lighting, and the phone from the side.
    up = smooth(6, 40, frame)
    pc.location.y = PC_AT.y + 5 * (1 - up)
    pc.location.z = PC_AT.z - 9 * (1 - up)
    phone.location.x = LINE_X + 10 * (1 - smooth(22, 56, frame))
    for material, strength, wakes in ((desktop, 1.6, 12), (handheld, 1.5, 34)):
        lit = next(node for node in material.node_tree.nodes if node.type == "EMISSION")
        lit.inputs["Strength"].default_value = strength * smooth(wakes, wakes + 12, frame)
    sweep.location.x = -10 + 18 * smooth(0, 56, frame)
    sweep.rotation_euler = (Vector((0, 0, 3.4)) - sweep.location).to_track_quat("-Z", "Y").to_euler()
    place_packets(frame)


# ---- render --------------------------------------------------------------------------

render = scene.render
render.engine = "CYCLES"
render.resolution_x, render.resolution_y = (1600, 900) if WIDE else (720, 1440)
render.resolution_percentage = args.percent
render.image_settings.file_format = "PNG"
render.image_settings.color_depth = "16"
render.use_persistent_data = True
if args.threads:
    render.threads_mode, render.threads = "FIXED", args.threads
cycles = scene.cycles
cycles.samples = args.samples
cycles.use_adaptive_sampling = True
cycles.use_denoising = True
cycles.denoiser = "OPENIMAGEDENOISE"
cycles.max_bounces, cycles.diffuse_bounces, cycles.glossy_bounces = 5, 2, 4
cycles.sample_clamp_indirect = 4
scene.view_settings.view_transform = "AgX"
scene.view_settings.look = "AgX - Medium High Contrast"

frames = []
for part in args.frames.split(","):
    first, _, last = part.partition("-")
    frames += range(int(first), int(last or first) + 1)
for frame in frames:
    target = Path(args.out) / f"{frame:03}.png"
    if target.exists():
        continue  # so a render that was stopped goes on where it was
    set_frame(frame)
    render.filepath = str(target)
    bpy.ops.render.render(write_still=True)
    print(f"frame {frame} done", flush=True)
