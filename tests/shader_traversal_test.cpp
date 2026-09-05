#include <fstream>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <string>
#include <string_view>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

std::string function_body(std::string_view source, std::string_view signature)
{
    const std::size_t signature_position = source.find(signature);
    if (signature_position == std::string_view::npos) {
        throw std::runtime_error("Required shader function is absent");
    }
    const std::size_t opening = source.find('{', signature_position + signature.size());
    if (opening == std::string_view::npos) {
        throw std::runtime_error("Shader function has no body");
    }
    std::size_t depth = 0;
    for (std::size_t position = opening; position < source.size(); ++position) {
        if (source[position] == '{') {
            ++depth;
        } else if (source[position] == '}' && --depth == 0) {
            return std::string(source.substr(opening + 1, position - opening - 1));
        }
    }
    throw std::runtime_error("Shader function body is unterminated");
}

std::size_t count_occurrences(std::string_view text, std::string_view needle)
{
    std::size_t count = 0;
    for (std::size_t position = 0;
         (position = text.find(needle, position)) != std::string_view::npos;
         position += needle.size()) {
        ++count;
    }
    return count;
}

}

int main()
{
    std::ifstream input(JORD_SCENE_SHADER);
    std::ostringstream contents;
    contents << input.rdbuf();
    const std::string source = contents.str();
    std::ifstream build_input(JORD_PAGE_BUILD_SHADER);
    std::ostringstream build_contents;
    build_contents << build_input.rdbuf();
    const std::string build_source = build_contents.str();

    bool valid = expect(input.good() || input.eof(),
                        "The production scene shader must be readable by its contract test");
    try {
        valid &= expect(source.find("layout(constant_id = 0)") != std::string::npos
                            && source.find("render_parameters.render_mode") == std::string::npos,
                        "The selected render path must be fixed before GPU pipeline compilation");
        valid &= expect(build_source.find("write_reduced_height_grid") == std::string::npos
                            && build_source.find("reduced_height_code") == std::string::npos,
                        "Loading children must not replace an existing parent's height samples");
        valid &= expect(build_source.find("precise float result") != std::string::npos
                            && build_source.find("terrain_lerp") != std::string::npos
                            && build_source.find("page_audit.words") != std::string::npos,
                        "Packed terrain must retain canonical arithmetic and the CPU/GPU voxel audit");
        const std::string perceptual = function_body(source, "Hit perceptual_hit(Ray ray)");
        valid &= expect(count_occurrences(perceptual, "trace_hierarchy(") == 1,
                        "Normal perceptual rendering must invoke one shared hierarchy traversal");
        valid &= expect(perceptual.find("trace_scene(") == std::string::npos,
                        "Normal perceptual rendering must not retain the dual trace_scene path");

        const std::string exact = function_body(
            source, "ExactReference supersampled_exact_reference(vec2 position)");
        valid &= expect(exact.find("trace_hierarchy(") != std::string::npos
                            && exact.find("true") != std::string::npos,
                        "Exact comparison rendering must select the exact hierarchy path");

        const std::string hierarchy = function_body(
            source, "TraversalResult trace_hierarchy(Ray ray, bool exact_mode)");
        valid &= expect(hierarchy.find("current == root ? invalid_page : page.data.w")
                            != std::string::npos,
                        "A selected root must stop ascent even if an older parent remains resident");
        valid &= expect(hierarchy.find("completed_child") != std::string::npos
                            && hierarchy.find("invalid_page : page.data.w") != std::string::npos
                            && source.find("frontier_push") == std::string::npos,
                        "Hierarchy traversal must resume through parent links without per-ray queues");
        valid &= expect(hierarchy.find("parent_fallback") == std::string::npos
                            && hierarchy.find("request_refinement") != std::string::npos,
                        "Missing fine pages must request refinement without fabricated parent surfaces");
        valid &= expect(hierarchy.find("intersect_parent_octant") != std::string::npos
                            && hierarchy.find("position < 8u") != std::string::npos,
                        "Procedural refinement must test every potentially intersected child octant");
        valid &= expect(hierarchy.find("page_flag_empty") != std::string::npos
                            && hierarchy.find("if (!candidate.hit)") != std::string::npos
                            && hierarchy.find("page_flag_uniform") != std::string::npos,
                        "Exact empty paths and exact uniform pages must stop hierarchy descent");

        const std::string coarse = function_body(
            source, "void trace_coarse_curved_terrain(PageEntry page, Ray ray, inout Hit result)");
        valid &= expect(coarse.find("trace_coarse_fixed_point") != std::string::npos,
                        "Coarse terrain misses must try the page-local fixed-point trace");
        valid &= expect(coarse.find("if (!inside_horizontal)") != std::string::npos
                            && coarse.find("have_above_sample = false") != std::string::npos,
                        "Coarse terrain brackets must not cross a horizontal page boundary");

        const std::string fixed_point = function_body(
            source, "void trace_coarse_fixed_point(PageEntry page, Ray ray, inout Hit result)");
        valid &= expect(fixed_point.find("terrain_elevation + surface_uncertainty")
                                != std::string::npos
                            && fixed_point.find("terrain_elevation - surface_uncertainty")
                                != std::string::npos,
                        "Fixed-point terrain tracing must retain vertically overlapping pages");
        valid &= expect(fixed_point.find("clamp(terrain_elevation") != std::string::npos,
                        "Fixed-point terrain tracing must remain inside the page elevation band");
        valid &= expect(fixed_point.find("owns_approximation") != std::string::npos
                            && fixed_point.find("result.unsafe_approximation")
                                != std::string::npos,
                        "Fixed-point overlap outside a page band must remain refinement-only");
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        valid = false;
    }
    return valid ? 0 : 1;
}
