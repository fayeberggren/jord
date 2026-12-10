use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let constants = fs::read_to_string("terrain.constants").expect("terrain constants");
    let mut rust = String::new();
    let mut glsl = String::new();
    for line in constants.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "Invalid terrain constant: {line}");
        let (name, ty, value) = (fields[0], fields[1], fields[2]);
        let (shader_type, suffix) = match ty {
            "u32" => ("uint", "u"),
            "f32" => ("float", ""),
            _ => panic!("Unknown constant type {ty}"),
        };
        rust.push_str(&format!(
            "pub const {}: {ty} = {value};\n",
            name.to_uppercase()
        ));
        glsl.push_str(&format!(
            "const {shader_type} terrain_{name} = {value}{suffix};\n"
        ));
    }
    fs::write(out.join("terrain_constants.rs"), rust).unwrap();
    fs::write(out.join("terrain_constants.glsl"), glsl).unwrap();
    let brick_edge = 16;
    let grid_edge = brick_edge + 2;
    let grid_samples = grid_edge * grid_edge;
    let packed_columns_per_word = 6;
    let packed_column_bits = 5;
    let packed_column_words =
        (grid_samples + packed_columns_per_word - 1) / packed_columns_per_word;
    let bounds_edge = brick_edge / 8;
    let bounds_offset = grid_samples;
    let bounds_words = bounds_edge * bounds_edge * 2;
    let page_words = bounds_offset + bounds_words;
    let packed_page_words = packed_column_words + bounds_words;
    let layout = [
        ("brick_edge", brick_edge),
        ("height_grid_edge", grid_edge),
        ("height_grid_sample_count", grid_samples),
        ("packed_columns_per_word", packed_columns_per_word),
        ("packed_column_bits", packed_column_bits),
        ("packed_column_word_count", packed_column_words),
        ("packed_page_word_count", packed_page_words),
        ("packed_pages_per_slab", page_words / packed_page_words),
        ("packed_height_bounds_offset", packed_column_words),
        ("height_bounds_edge", bounds_edge),
        ("height_bounds_offset", bounds_offset),
        ("page_flag_height_samples", 1 << 6),
        ("page_flag_packed_columns", 1 << 7),
        ("page_flag_current_root_reachable", 1 << 8),
        ("page_word_count", page_words),
        ("page_generation_job_capacity", 2048),
    ];
    let rust: String = layout
        .iter()
        .map(|(name, value)| format!("pub const {}: usize = {value};\n", name.to_uppercase()))
        .collect();
    let glsl: String = layout
        .iter()
        .map(|(name, value)| format!("const uint {name} = {value}u;\n"))
        .collect();
    fs::write(out.join("page_layout.rs"), rust).unwrap();
    fs::write(out.join("page_layout.glsl"), glsl).unwrap();
    let shaders: [(&str, &str, &[&str]); 15] = [
        ("scene.vert", "scene.vert", &[]),
        ("scene.frag", "scene.frag", &[]),
        (
            "scene.frag",
            "scene.unbanked.frag",
            &["-DJORD_UNBANKED_PAYLOADS"],
        ),
        (
            "scene.frag",
            "scene.banked-array.frag",
            &["-DJORD_BANKED_ORIGINAL_POOL"],
        ),
        (
            "scene.frag",
            "scene.uncached-mask.frag",
            &["-DJORD_UNCACHED_PARENT_MASKS"],
        ),
        ("page_build.comp", "page_build.comp", &[]),
        (
            "page_build.comp",
            "page_build.unbanked.comp",
            &["-DJORD_UNBANKED_PAYLOADS"],
        ),
        (
            "page_build.comp",
            "page_build.reference.comp",
            &["-DJORD_INDEPENDENT_COLUMN_EDITS"],
        ),
        ("page_requests.comp", "page_requests.comp", &[]),
        (
            "page_requests.comp",
            "page_requests.unbanked.comp",
            &["-DJORD_UNBANKED_PAYLOADS"],
        ),
        (
            "page_requests.comp",
            "page_requests.reference.comp",
            &["-DJORD_PARENT_WALK_REFERENCE"],
        ),
        (
            "trace_record.frag",
            "trace_record.frag",
            &["-DJORD_INDEPENDENT_REFERENCE"],
        ),
        ("trace_classify.comp", "trace_classify.comp", &[]),
        ("trace_replay.comp", "trace_replay.comp", &[]),
        (
            "scene.frag",
            "scene.reference.frag",
            &["-DJORD_INDEPENDENT_REFERENCE"],
        ),
    ];
    let glslc = env::var_os("GLSLC").unwrap_or_else(|| "glslc".into());
    std::thread::scope(|scope| {
        let handles: Vec<_> = shaders
            .iter()
            .map(|&(name, output, defines)| {
                let glslc = &glslc;
                let out = &out;
                scope.spawn(move || {
                    let source = format!("shaders/{name}");
                    let status = Command::new(glslc)
                        .args(["-O", "--target-env=vulkan1.1", "-I", "shaders", "-I"])
                        .arg(out)
                        .args(defines)
                        .arg(&source)
                        .arg("-o")
                        .arg(out.join(format!("{output}.spv")))
                        .status()
                        .expect("glslc is required to compile Vulkan shaders");
                    assert!(
                        status.success(),
                        "Failed to compile {source} -> {output}.spv with {defines:?}"
                    );
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
    for source in [
        "terrain.constants",
        "shaders/scene.vert",
        "shaders/scene.frag",
        "shaders/page_build.comp",
        "shaders/page_requests.comp",
        "shaders/trace_record.frag",
        "shaders/trace_classify.comp",
        "shaders/trace_replay.comp",
        "shaders/lod_policy.glsl",
        "shaders/page_scene.glsl",
        "shaders/payload_banks.glsl",
        "shaders/trace_state.glsl",
        "shaders/page_trace.glsl",
        "shaders/scene_trace.glsl",
        "shaders/trace_replay.glsl",
    ] {
        println!("cargo:rerun-if-changed={source}");
    }
    println!("cargo:rerun-if-env-changed=GLSLC");
}
