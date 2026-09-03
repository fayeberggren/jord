#version 450

layout(location = 0) flat in int object_kind;
layout(location = 0) out vec4 fragment_colour;

void main()
{
    float brightness = float(object_kind);
    fragment_colour = vec4(vec3(brightness), 1.0);
}
