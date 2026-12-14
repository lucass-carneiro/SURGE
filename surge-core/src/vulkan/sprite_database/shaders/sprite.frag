#version 460
#extension GL_EXT_nonuniform_qualifier : require

layout(set = 1, binding = 0) uniform sampler smp;
layout(set = 1, binding = 1) uniform texture2D textures[];

layout(location = 0) in vec2 uv;
layout(location = 1) in vec4 color;
layout(location = 2) flat in uint material;
layout(location = 3) flat in vec4 clip;

layout(location = 0) out vec4 out_color;

void main() {
    // Sample before the clip test: implicit derivatives are undefined after a discard that only
    // some fragments of a primitive take, and texture() needs them for LOD and anisotropy.
    vec4 texel = texture(
        sampler2D(
            textures[nonuniformEXT(material)],
            smp
        ),
        uv
    );

    // Half-open: a pixel centre is inside when clip.xy <= p < clip.zw. Written as "keep if
    // inside" and negated, so a NaN bound, if one ever got here, discards instead of drawing.
    bool inside = all(greaterThanEqual(gl_FragCoord.xy, clip.xy))
               && all(lessThan(gl_FragCoord.xy, clip.zw));
    if (!inside) {
        discard;
    }

    out_color = texel * color;
}