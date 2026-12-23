use std::{env, path::PathBuf, process::Command};

const SHADERS: [&str; 12] = [
    "openness.comp",
    "trace_beams.comp",
    "trace.comp",
    "draw_glow.comp",
    "spread_glow.comp",
    "refine_glow.comp",
    "draw_dots.comp",
    "shade.comp",
    "find_edges.comp",
    "smooth_edges.comp",
    "trace_edges.comp",
    "inspect.comp",
];

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let glslc = env::var_os("GLSLC").unwrap_or_else(|| "glslc".into());
    for name in SHADERS {
        let output = out.join(format!("{name}.spv"));
        let status = Command::new(&glslc)
            .args(["-O", "--target-env=vulkan1.3", "-I", "shaders", "-o"])
            .arg(output)
            .arg(format!("shaders/{name}"))
            .status()
            .expect("glslc is required to compile Vulkan shaders");
        assert!(status.success(), "glslc failed for {name}");
    }
    for path in ["shaders", "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=GLSLC");
}
