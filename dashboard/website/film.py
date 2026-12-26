"""The website's opening shot, made in Blender from nothing but this file and
two pictures from the docs. See website/README.md.

    blender -b --factory-startup -P website/film.py -- --cut wide --out /tmp/wide

One take of 181 frames. The camera rests on frames 0, 60, 120 and 180, where
the page's four texts are:
  0    the relay, a slab in the shape of Hawk's mark
  60   a PC and a phone, each with its line to the relay
  120  what goes through: lit where it's opened, shut in between
  180  the phone, with the PC's desktop on it
"""

import argparse
import math
import re
import sys
from pathlib import Path

import bpy
from mathutils import Vector

HERE = Path(__file__).resolve().parent
IMAGES = HERE.parent / "docs/images"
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
    material = surface("floor", (0.006, 0.007, 0.008), roughness=0.2, coat=0.3)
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
    links.new(math_node("MULTIPLY", grid, 0.035), shader.inputs["Emission Strength"])
    shader.inputs["Emission Color"].default_value = (0.6, 0.75, 0.8, 1)

    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 0.55
    noise.inputs["Detail"].default_value = 6
    links.new(where, noise.inputs["Vector"])
    links.new(math_node("ADD", math_node("MULTIPLY", noise.outputs[0], 0.34), 0.02), shader.inputs["Roughness"])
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
    return made


# ---- the set -------------------------------------------------------------------------

FLOAT = 0.35  # how far the mark hovers over the floor
metal = surface("metal", (0.035, 0.04, 0.045), metallic=1.0, roughness=0.3)
case = surface("case", (0.02, 0.022, 0.025), metallic=0.9, roughness=0.34)
shell = surface("shell", (0.03, 0.034, 0.038), metallic=1.0, roughness=0.26)
live = glow("live", ACCENT, 9)

ground = bpy.data.meshes.new("ground")
ground.from_pydata([(-90, -90, 0), (90, -90, 0), (90, 90, 0), (-90, 90, 0)], [], [(0, 1, 2, 3)])
ground.materials.append(floor_surface())
scene.collection.objects.link(bpy.data.objects.new("ground", ground))

# Two plates with the light between them: what's live wears the accent.
plate("front", metal, 0.34, 0.035, 0, -0.2)
plate("back", metal, 0.34, 0.035, 0, 0.2)
plate("seam", live, 0.07, 0.001, -0.035, 0)

HEIGHT = FLOAT + on_mark(SLOT).y  # the line's height: the slot's
LINE_X = on_mark(SLOT).x

# The monitor's picture is the desktop in the app's screenshot, without the
# app around it; the phone's is the whole screenshot.
desktop = glow("desktop", (1, 1, 1, 1), 1.5, IMAGES / "linux-screen.png")
handheld = glow("handheld", (1, 1, 1, 1), 1.1, IMAGES / "linux-phone.png")

pc = empty("pc", (LINE_X, PC_AT.y, 0))
box("panel", (6.6, 0.16, 3.85), case, 0.04, pc, (0, 0.09, HEIGHT))
view = screen("view", 6.4, 6.4 * 702 / 1262, desktop, pc, (0, -0.001, HEIGHT))
for loop, (u, v) in zip(view.data.uv_layers[0].data, [(9, 768), (1271, 768), (1271, 66), (9, 66)]):
    loop.uv = (u / 1280, 1 - v / 800)
box("neck", (0.5, 0.14, HEIGHT - 1.9), case, 0.03, pc, (0, 0.32, (HEIGHT - 1.9) / 2))
box("foot", (2.6, 1.3, 0.08), case, 0.02, pc, (0, 0.3, 0.04))

phone = empty("phone", (LINE_X, PHONE_AT.y, HEIGHT))
TALLNESS = 889 / 400
box("body", (1.94, 0.15, 1.8 * TALLNESS + 0.14), case, 0.05, phone, (0, 0.078, 0))
screen("glass", 1.8, 1.8 * TALLNESS, handheld, phone, (0, -0.001, 0))

scene.world = bpy.data.worlds.new("night")
scene.world.use_nodes = True
background = next(node for node in scene.world.node_tree.nodes if node.type == "BACKGROUND")
background.inputs["Color"].default_value = (0.0012, 0.0016, 0.002, 1)

light("over", (0, -2, 15), (0, 0, 0), (14, 5), 380, (0.86, 0.94, 1))
light("edge", (-11, 5, 7), (0, 0, 3.5), (0.7, 9), 900, (0.35, 0.95, 1))
light("fill", (12, -10, 6), (0, 0, 3), (1.2, 8), 520, (1, 0.96, 0.92))
sweep = light("sweep", (-9, -9, 5), (0, 0, 3.4), (0.5, 7), 620)
light("behind", (6, 24, 9), (0, 8, 3), (12, 1), 500, (0.7, 0.9, 1))


# ---- what passes through -------------------------------------------------------------

# Each packet is a lit core and the two halves of a box that shuts around it.
SIDE = 0.27
packets = []
for index in range(34):
    core = box(f"core{index}", (SIDE * 0.62,) * 3, live)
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
        shut = smooth(3.1, 4.6, START - y) * smooth(1.6, 2.7, y - END)
        size = smooth(0, 0.5, START - y) * smooth(0, 0.35, y - END)
        core.location = (LINE_X, y, HEIGHT)
        core.scale = (size,) * 3
        for side, half in zip((-1, 1), halves):
            gap = SIDE / 4 + (1 - shut) * 0.34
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
        0: ((-4.6, -8.6, 1.5), (0.2, 0, 3.5), 34, (-0.17, 0.02)),
        28: ((-9.5, -11.5, 3.4), (0.1, 0.4, 3.4), 33, (-0.13, 0.02)),
        60: ((-19.5, -10.5, 8.6), (-0.4, 0.3, 2.7), 33, (-0.1, 0.09)),
        92: ((-7.6, 6.4, 6.2), (X, 2.4, Z - 0.1), 32, (-0.1, 0.0)),
        120: ((X - 2.1, 5.3, Z + 0.95), (X + 0.15, 0.4, Z - 0.1), 30, (-0.14, 0.0)),
        136: ((X - 0.16, 2.9, Z + 0.34), (X, -2, Z + 0.04), 24, (0, 0)),
        150: ((X - 0.02, 0.1, Z + 0.3), (X, -6, Z + 0.05), 24, (0, 0)),
        180: ((X - 0.2, -4.2, Z + 0.15), (X, -10, Z), 38, (-0.2, 0)),
    }
else:
    SHOTS = {
        0: ((-4.2, -12.5, 1.7), (0, 0, 3.3), 30, (0, -0.13)),
        28: ((-9.5, -14.5, 3.6), (0, 0.4, 3.3), 30, (0, -0.13)),
        60: ((-24, -17, 12.5), (0, 0.4, 2.2), 31, (0, -0.12)),
        92: ((-8.5, 7.6, 6.8), (X, 2.4, Z), 27, (0, -0.1)),
        120: ((X - 2.1, 6.2, Z + 1.1), (X + 0.1, 0.4, Z), 25, (0, -0.1)),
        136: ((X - 0.16, 2.9, Z + 0.34), (X, -2, Z + 0.04), 22, (0, -0.03)),
        150: ((X - 0.02, 0.1, Z + 0.3), (X, -6, Z + 0.05), 22, (0, 0)),
        180: ((X - 0.1, -2.6, Z + 0.1), (X, -10, Z), 34, (0, -0.15)),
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
    pc.rotation_euler.z = -0.62 * (1 - smooth(66, 96, frame))
    phone.rotation_euler.z = -0.78 + (math.pi + 0.78) * smooth(72, 112, frame)
    sweep.location.x = -9 + 15 * smooth(0, 60, frame)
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
