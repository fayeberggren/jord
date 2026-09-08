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
    let bounds_edge = brick_edge / 8;
    let bounds_offset = grid_samples;
    let layout = [
        ("brick_edge", brick_edge),
        ("height_grid_edge", grid_edge),
        ("height_grid_sample_count", grid_samples),
        ("height_bounds_edge", bounds_edge),
        ("height_bounds_offset", bounds_offset),
        ("page_flag_height_samples", 1 << 6),
        (
            "page_word_count",
            bounds_offset + bounds_edge * bounds_edge * 2,
        ),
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
    for name in [
        "scene.vert",
        "scene.frag",
        "page_build.comp",
        "page_requests.comp",
    ] {
        let source = format!("shaders/{name}");
        let status = Command::new(env::var_os("GLSLC").unwrap_or_else(|| "glslc".into()))
            .args(["-O", "--target-env=vulkan1.1", "-I", "shaders", "-I"])
            .arg(&out)
            .arg(&source)
            .arg("-o")
            .arg(out.join(format!("{name}.spv")))
            .status()
            .expect("glslc is required to compile Vulkan shaders");
        assert!(status.success(), "Failed to compile {source}");
        println!("cargo:rerun-if-changed={source}");
    }
    for source in [
        "terrain.constants",
        "shaders/lod_policy.glsl",
        "shaders/page_scene.glsl",
    ] {
        println!("cargo:rerun-if-changed={source}");
    }
    println!("cargo:rerun-if-env-changed=GLSLC");
}
