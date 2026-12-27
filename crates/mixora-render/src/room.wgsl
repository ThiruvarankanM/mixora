
// The rooms of virtual sets. Follows composite.wgsl.
// Widths of the picture are the unit; people stand at a depth of 1. X goes right, y down.
const BACK: f32 = 2.0;
const SIDE: f32 = 1.3;
const FLOOR: f32 = 0.45;
const CEILING: f32 = -0.62;

const DAYLIGHT: f32 = 1.0;
const STAGE: f32 = 2.0;

const ON_BACK: u32 = 0u;
const ON_SIDE: u32 = 1u;
const ON_FLOOR: u32 = 2u;
const ON_CEILING: u32 = 3u;

struct Hit {
    at: vec3<f32>,
    // Size of a pixel there.
    pixel: f32,
    on: u32,
}

fn eye() -> vec3<f32> {
    return vec3<f32>(layer.correction.x, layer.correction.y * layer.output.y / layer.output.x, layer.correction.z);
}

fn towards(uv: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(uv.x - 0.5, (uv.y - 0.5) * layer.output.y / layer.output.x, 1.0);
}

fn look(from_: vec3<f32>, way: vec3<f32>) -> Hit {
    var far = BACK - from_.z;
    var on = ON_BACK;
    if abs(way.x) > 0.0001 {
        let side = (sign(way.x) * SIDE - from_.x) / way.x;
        if side > 0.0 && side < far {
            far = side;
            on = ON_SIDE;
        }
    }
    if abs(way.y) > 0.0001 {
        let level = select(CEILING, FLOOR, way.y > 0.0);
        let flat = (level - from_.y) / way.y;
        if flat > 0.0 && flat < far {
            far = flat;
            on = select(ON_CEILING, ON_FLOOR, way.y > 0.0);
        }
    }
    return Hit(from_ + way * far, far / layer.output.x, on);
}

// One inside a band this wide on both sides of zero, with a soft edge.
fn band(away: f32, wide: f32, soft: f32) -> f32 {
    return 1.0 - smoothstep(wide - soft, wide + soft, abs(away));
}

// How far it is to the nearest of the lines `step` apart.
fn nearest(at: f32, step: f32) -> f32 {
    return (fract(at / step) - 0.5) * step;
}

fn news(hit: Hit) -> vec3<f32> {
    let accent = layer.color.rgb;
    let p = hit.at;
    if hit.on == ON_CEILING {
        let lamp = band(nearest(p.x, 0.5), 0.05, 0.01) * band(nearest(p.z, 0.4), 0.14, 0.01);
        return mix(vec3<f32>(0.015, 0.02, 0.035), vec3<f32>(0.85, 0.92, 1.0), lamp);
    }
    if hit.on == ON_FLOOR {
        return vec3<f32>(0.02, 0.026, 0.045) + accent * 0.05 * smoothstep(0.6, 2.0, p.z);
    }
    let along = select(p.x, p.z, hit.on == ON_SIDE);
    let strip = nearest(along, 0.44);
    let height = (p.y - CEILING) / (FLOOR - CEILING);
    var color = mix(vec3<f32>(0.05, 0.08, 0.16), vec3<f32>(0.015, 0.025, 0.06), height);
    // Panels between the strips of light.
    let row = nearest(p.y + 0.02, 0.22);
    let seam = band(abs(row) - 0.0, 0.0012, hit.pixel);
    color *= 1.0 - 0.5 * seam;
    color += accent * 0.05 * (0.5 + 0.5 * sin(floor(along / 0.44) * 2.4 + floor((p.y + 0.02) / 0.22) * 1.7));
    color += accent * 0.45 * exp(-abs(strip) * 26.0);
    let light = band(strip, 0.006, hit.pixel);
    color = mix(color, mix(accent, vec3<f32>(1.0), 0.65), light);
    return color * select(1.0, 0.6, hit.on == ON_SIDE);
}

fn daylight(hit: Hit) -> vec3<f32> {
    let accent = layer.color.rgb;
    let p = hit.at;
    let wall = vec3<f32>(0.86, 0.84, 0.8);
    if hit.on == ON_CEILING {
        return vec3<f32>(0.93, 0.92, 0.9);
    }
    if hit.on == ON_FLOOR {
        let plank = floor(p.x / 0.11);
        let shade = 0.88 + 0.12 * fract(sin(plank * 12.9898) * 43758.547);
        let seam = band(nearest(p.x + 0.055, 0.11), 0.0015, hit.pixel);
        let wood = vec3<f32>(0.6, 0.44, 0.3) * shade * (1.0 - 0.35 * seam);
        return wood + vec3<f32>(0.16, 0.16, 0.15) * smoothstep(1.0, 2.0, p.z);
    }
    if hit.on == ON_SIDE {
        return wall * mix(0.72, 0.86, smoothstep(0.0, 2.0, p.z));
    }
    let across = nearest(p.x + 0.29, 0.58);
    let up = p.y + 0.12;
    let opening = band(across, 0.21, hit.pixel) * band(up, 0.38, hit.pixel);
    let sky = mix(vec3<f32>(0.55, 0.76, 0.96), vec3<f32>(0.96, 0.98, 1.0), smoothstep(-0.5, 0.26, p.y));
    let bars = max(band(across, 0.006, hit.pixel), band(up + 0.1, 0.006, hit.pixel));
    let frame_ = band(across, 0.225, hit.pixel) * band(up, 0.395, hit.pixel);
    var color = wall * (0.93 - 0.1 * abs(p.x));
    // A painted line runs along the foot of the wall.
    color = mix(color, accent, band(p.y - 0.36, 0.012, hit.pixel));
    color = mix(color, vec3<f32>(0.98), frame_);
    return mix(color, sky, opening * (1.0 - bars));
}

fn stage(hit: Hit) -> vec3<f32> {
    let accent = layer.color.rgb;
    let p = hit.at;
    if hit.on == ON_CEILING {
        return vec3<f32>(0.008);
    }
    if hit.on == ON_FLOOR {
        let away = length(vec2<f32>(p.x, (p.z - 1.45) * 0.8));
        let seam = band(nearest(p.x + 0.07, 0.14), 0.0015, hit.pixel);
        let wood = vec3<f32>(0.13, 0.08, 0.05) * (1.0 - 0.4 * seam);
        return wood * (0.35 + 2.4 * exp(-away * away * 4.0));
    }
    let along = select(p.x, p.z, hit.on == ON_SIDE);
    let fold = 0.5 + 0.5 * sin(along * 46.0 + 1.3 * sin(along * 11.0));
    let cloth = accent * mix(0.1, 0.42, fold * fold);
    var light = 0.18;
    for (var lamp = -1.0; lamp <= 1.0; lamp += 1.0) {
        let spot = vec2<f32>(along - lamp * 0.62, (p.y + 0.12) * 0.75);
        light += 1.1 * exp(-dot(spot, spot) * 13.0);
    }
    return cloth * light * select(1.0, 0.35, hit.on == ON_SIDE);
}

fn painted(hit: Hit) -> vec3<f32> {
    let room = layer.correction.w;
    if room == DAYLIGHT {
        return daylight(hit);
    }
    if room == STAGE {
        return stage(hit);
    }
    return news(hit);
}

@fragment
fn fs_room(in: VertexOut) -> @location(0) vec4<f32> {
    let way = towards(in.uv);
    let hit = look(eye(), way);
    var color = painted(hit);
    if hit.on == ON_FLOOR {
        // The floor mirrors the room, more so when seen at a flat angle.
        let mirror = look(hit.at, vec3<f32>(way.x, -way.y, way.z));
        let shine = 0.12 + 0.35 * pow(1.0 - clamp(abs(way.y) * 1.6, 0.0, 1.0), 4.0);
        color += painted(mirror) * shine * select(1.0, 0.35, layer.correction.w == DAYLIGHT);
    }
    // Corners are a little darker.
    let foot = min(FLOOR - hit.at.y, SIDE - abs(hit.at.x));
    if hit.on == ON_BACK {
        color *= 0.7 + 0.3 * smoothstep(0.0, 0.12, foot);
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

const DESK_FRONT: f32 = 0.8;
const DESK_DEPTH: f32 = 0.16;
const DESK_TOP: f32 = 0.14;
const DESK_HALF: f32 = 0.34;

@fragment
fn fs_desk(in: VertexOut) -> @location(0) vec4<f32> {
    let accent = layer.color.rgb;
    let from_ = eye();
    let way = towards(in.uv);
    let front = DESK_FRONT - from_.z;
    let bright = layer.correction.w == DAYLIGHT;
    let body = select(vec3<f32>(0.045, 0.055, 0.085), vec3<f32>(0.93, 0.92, 0.9), bright);
    let top = select(vec3<f32>(0.16, 0.19, 0.26), vec3<f32>(0.62, 0.45, 0.3), bright);
    let pixel = max(front, 0.0) / layer.output.x;
    let p = from_ + way * front;
    let level = (DESK_TOP - from_.y) / way.y;
    let deep = from_ + way * level;

    var color = vec4<f32>(0.0);
    if front > 0.0 && p.y >= DESK_TOP {
        var face = body * (1.15 - 0.7 * (p.y - DESK_TOP));
        face += accent * 0.3 * exp(-abs(p.y - DESK_TOP - 0.035) * 60.0);
        face = mix(face, mix(accent, vec3<f32>(1.0), 0.35), band(p.y - DESK_TOP - 0.035, 0.004, pixel));
        face = mix(face, top * 1.25, band(p.y - DESK_TOP, 0.009, pixel));
        color = vec4<f32>(face, 1.0 - smoothstep(-pixel, pixel, abs(p.x) - DESK_HALF));
    } else if front > 0.0 && way.y > 0.0 && level > 0.0 && deep.z < DESK_FRONT + 2.0 * DESK_DEPTH {
        let soft = level / layer.output.x;
        let across = 1.0 - smoothstep(-soft, soft, abs(deep.x) - DESK_HALF);
        let back = DESK_FRONT + DESK_DEPTH;
        let behind = 1.0 - smoothstep(-soft / way.y, soft / way.y, deep.z - back);
        color = vec4<f32>(top * (0.85 + 0.9 * (deep.z - DESK_FRONT)), across * behind);
    }
    // An end of the desk, when the camera is beside it.
    let end = sign(from_.x) * DESK_HALF;
    if front > 0.0 && abs(from_.x) > DESK_HALF && way.x * from_.x < 0.0 {
        let side = from_ + way * ((end - from_.x) / way.x);
        if side.z >= DESK_FRONT && side.z <= DESK_FRONT + DESK_DEPTH && side.y >= DESK_TOP && color.a < 1.0 {
            color = vec4<f32>(body * 0.7, 1.0);
        }
    }
    return vec4<f32>(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), color.a);
}
