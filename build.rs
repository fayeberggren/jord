use std::{env, fs, path::PathBuf, process::Command};

const SHADERS: [&str; 11] = [
    "openness.comp",
    "trace_beams.comp",
    "trace.comp",
    "shade.comp",
    "find_edges.comp",
    "trace_edges.comp",
    "inspect.comp",
    "smaa/fullscreen.vert",
    "smaa/edges.frag",
    "smaa/weights.frag",
    "smaa/blend.frag",
];

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("terrain_constants.rs"), terrain_constants()).unwrap();
    let glslc = env::var_os("GLSLC").unwrap_or_else(|| "glslc".into());
    for name in SHADERS {
        let output = out.join(name.replace('/', "_") + ".spv");
        let status = Command::new(&glslc)
            .args(["-O", "--target-env=vulkan1.3", "-I", "shaders", "-o"])
            .arg(output)
            .arg(format!("shaders/{name}"))
            .status()
            .expect("glslc is required to compile Vulkan shaders");
        assert!(status.success(), "glslc failed for {name}");
    }
    for path in ["shaders", "terrain.constants", "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=GLSLC");
}

/// Turns each `name type value` line into a constant.
fn terrain_constants() -> String {
    let source = fs::read_to_string("terrain.constants").expect("terrain constants");
    let mut constants = String::new();
    for line in source.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [name, ty, value] = fields[..] else {
            panic!("Invalid terrain constant: {line}");
        };
        constants += &format!("pub const {}: {ty} = {value};\n", name.to_uppercase());
    }
    constants
}
