//! Counts the work of a frame.
//!
//! The renderer knows nothing of this. It calls Vulkan through a table of functions, in which this
//! replaces those that make and choose pipelines: with each one comes a second that also counts what
//! it does, and takes its place in the frame that is measured.

mod counted;
mod spirv;
mod varying;
mod work;

use ash::vk;
use counted::{Counters, counted};
use jord::gpu::{Buffer, Gpu, Result};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use work::KINDS;

/// Shaders that there is room for.
const MOST: usize = 64;

/// What the replaced functions need, which are plain functions and own nothing.
struct Twins {
    real: ash::DeviceFnV1_0,
    /// Address of the [`Counters`] of each shader.
    counters: u64,
    made: Mutex<Made>,
}
#[derive(Default)]
struct Made {
    /// What each module was made from.
    codes: HashMap<vk::ShaderModule, Vec<u32>>,
    /// The shader of each pipeline, and the pipeline that also counts.
    pipelines: HashMap<vk::Pipeline, (usize, vk::Pipeline)>,
    /// The names of the shaders.
    names: Vec<String>,
    /// Whether the frames whose commands are recorded count.
    is_counted: bool,
    /// The shaders that have counted, in this order.
    steps: Vec<usize>,
}
impl Twins {
    /// The name of a shader, and the words of the one that also counts, as number `shader`.
    fn code(&self, words: &[u32], shader: usize) -> Result<(String, Vec<u32>)> {
        let name = name(words)?;
        if shader == MOST {
            return Err("There are more shaders than counters".into());
        }
        let counters = self.counters + (shader * size_of::<Counters>()) as u64;
        match counted(words, counters) {
            Ok(words) => Ok((name, words)),
            Err(error) => Err(format!("{name}: {error}").into()),
        }
    }

    /// A pipeline like another one, but with another shader.
    ///
    /// # Safety
    /// The device is live, and the information is valid.
    unsafe fn pipeline(
        &self,
        device: vk::Device,
        mut info: vk::ComputePipelineCreateInfo<'_>,
        words: &[u32],
    ) -> std::result::Result<vk::Pipeline, vk::Result> {
        let code = vk::ShaderModuleCreateInfo::default().code(words);
        let none = std::ptr::null();
        let mut pipeline = vk::Pipeline::null();
        // SAFETY: guaranteed by the caller, and the shader needs nothing that the other one does not.
        unsafe {
            let module = &raw mut info.stage.module;
            (self.real.create_shader_module)(device, &code, none, module).result()?;
            let cache = vk::PipelineCache::null();
            let create = self.real.create_compute_pipelines;
            let result = create(device, cache, 1, &info, none, &mut pipeline);
            (self.real.destroy_shader_module)(device, info.stage.module, none);
            result.result_with_success(pipeline)
        }
    }
}
static TWINS: OnceLock<Twins> = OnceLock::new();
fn twins() -> (&'static Twins, MutexGuard<'static, Made>) {
    let twins = TWINS.get().expect("the counters come before any shader");
    (twins, twins.made.lock().unwrap())
}

pub struct Counter {
    counters: Buffer,
}
impl Counter {
    /// Has a device count, which nothing else uses yet. There can be only one in a program.
    pub fn new(gpu: &mut Arc<Gpu>) -> Result<Self> {
        let device = &mut Arc::get_mut(gpu).ok_or("The device is in use")?.device;
        let real = device.fp_v1_0().clone();
        let mut replaced = real.clone();
        replaced.create_shader_module = create_shader_module;
        replaced.create_compute_pipelines = create_compute_pipelines;
        replaced.destroy_pipeline = destroy_pipeline;
        replaced.cmd_bind_pipeline = cmd_bind_pipeline;
        *device = ash::Device::from_parts_1_3(
            device.handle(),
            replaced,
            device.fp_v1_1().clone(),
            device.fp_v1_2().clone(),
            device.fp_v1_3().clone(),
        );
        let counters = Buffer::zeroed(gpu, (MOST * size_of::<Counters>()) as u64)?;
        let twins = Twins {
            real,
            counters: counters.address,
            made: Mutex::default(),
        };
        if TWINS.set(twins).is_err() {
            return Err("Something counts already".into());
        }
        Ok(Self { counters })
    }

    /// Says whether frames count from now on.
    pub fn count(&self, is_counted: bool) {
        let (_, mut made) = twins();
        made.is_counted = is_counted;
    }
    /// What each shader has done in the frames that counted, in the order in which they first ran.
    ///
    /// # Safety
    /// These frames have finished.
    pub unsafe fn done(&self) -> Vec<(String, Counters)> {
        let (_, made) = twins();
        // SAFETY: the buffer has room for them, and the caller guarantees that nothing writes to it.
        let all = unsafe {
            std::slice::from_raw_parts(self.counters.mapped.as_ptr().cast::<Counters>(), MOST)
        };
        let done = |&step: &usize| (made.names[step].clone(), all[step]);
        made.steps.iter().map(done).collect()
    }
}

/// Prints a table with a row for each step and one for all of them, for each of so many pixels.
/// O(steps).
pub fn print(steps: &[(String, Counters)], pixels: f64) {
    const HEADS: [&str; KINDS + 1] = [
        "lane ops",
        "group ops",
        "samples",
        "texels",
        "shared",
        "read B",
        "written B",
        "invocations",
    ];
    let row = |name: &str, cells: [String; KINDS + 1]| {
        let cells = cells.map(|cell| format!("{cell:>12}")).concat();
        println!("{name:14}{cells}");
    };
    let mean = |count: u64| format!("{:.2}", count as f64 / pixels);
    row("per pixel", HEADS.map(str::to_owned));
    let mut total = Counters::default();
    for (name, counters) in steps {
        row(name, counters.map(mean));
        for (total, more) in total.iter_mut().zip(counters) {
            *total += more;
        }
    }
    row("all", total.map(mean));
}

/// The name of the shader that was compiled to these words. O(bytes of all shaders).
fn name(words: &[u32]) -> Result<String> {
    for entry in std::fs::read_dir(env!("OUT_DIR"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "spv")
            && ash::util::read_spv(&mut std::fs::File::open(&path)?)? == words
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return Ok(name.trim_end_matches(".comp.spv").to_owned());
        }
    }
    Err("A shader is not among those that were compiled with this program".into())
}

unsafe extern "system" fn create_shader_module(
    device: vk::Device,
    info: *const vk::ShaderModuleCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    module: *mut vk::ShaderModule,
) -> vk::Result {
    let (twins, mut made) = twins();
    // SAFETY: guaranteed by the caller.
    unsafe {
        let result = (twins.real.create_shader_module)(device, info, allocator, module);
        if result == vk::Result::SUCCESS {
            let words = std::slice::from_raw_parts((*info).p_code, (*info).code_size / 4);
            // Another module may have had the same handle before.
            made.codes.insert(*module, words.to_vec());
        }
        result
    }
}

unsafe extern "system" fn create_compute_pipelines(
    device: vk::Device,
    cache: vk::PipelineCache,
    count: u32,
    infos: *const vk::ComputePipelineCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let (twins, mut made) = twins();
    // SAFETY: guaranteed by the caller.
    unsafe {
        let create = twins.real.create_compute_pipelines;
        let result = create(device, cache, count, infos, allocator, pipelines);
        if result != vk::Result::SUCCESS {
            return result;
        }
        for index in 0..count as usize {
            let info = *infos.add(index);
            let shader = made.names.len();
            let (name, words) = match twins.code(&made.codes[&info.stage.module], shader) {
                Ok(both) => both,
                // Vulkan has no way to say what is wrong.
                Err(error) => {
                    eprintln!("{error}");
                    return vk::Result::ERROR_UNKNOWN;
                }
            };
            let twin = match twins.pipeline(device, info, &words) {
                Ok(twin) => twin,
                Err(error) => return error,
            };
            made.pipelines.insert(*pipelines.add(index), (shader, twin));
            made.names.push(name);
        }
        result
    }
}

unsafe extern "system" fn destroy_pipeline(
    device: vk::Device,
    pipeline: vk::Pipeline,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let (twins, mut made) = twins();
    let twin = made.pipelines.remove(&pipeline).map(|(_, twin)| twin);
    for pipeline in [Some(pipeline), twin].into_iter().flatten() {
        // SAFETY: guaranteed by the caller, as the twin is only used where the other one is.
        unsafe { (twins.real.destroy_pipeline)(device, pipeline, allocator) };
    }
}

unsafe extern "system" fn cmd_bind_pipeline(
    commands: vk::CommandBuffer,
    point: vk::PipelineBindPoint,
    pipeline: vk::Pipeline,
) {
    let (twins, mut made) = twins();
    let (step, twin) = made.pipelines[&pipeline];
    if made.is_counted && !made.steps.contains(&step) {
        made.steps.push(step);
    }
    let chosen = if made.is_counted { twin } else { pipeline };
    // SAFETY: guaranteed by the caller. Both pipelines have the same layout.
    unsafe { (twins.real.cmd_bind_pipeline)(commands, point, chosen) };
}

#[cfg(test)]
mod tests {
    use super::{
        counted::counted,
        spirv::Module,
        varying::Varying,
        work::{Kind, Work, work},
    };
    use std::{io::Write, process::Stdio};

    fn compiled(source: &str) -> Vec<u32> {
        let glslc = std::env::var_os("GLSLC").unwrap_or_else(|| "glslc".into());
        let mut compiler = std::process::Command::new(glslc)
            .args(["-O", "--target-env=vulkan1.3", "-fshader-stage=compute"])
            .args(["-o", "-", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = compiler.stdin.take().unwrap();
        input.write_all(source.as_bytes()).unwrap();
        drop(input);
        let output = compiler.wait_with_output().unwrap();
        assert!(output.status.success());
        ash::util::read_spv(&mut std::io::Cursor::new(output.stdout)).unwrap()
    }

    /// The work of a shader if each of its blocks runs once.
    fn once(words: &[u32]) -> Work {
        let module = Module::new(words).unwrap();
        let varying = Varying::new(&module).unwrap();
        let mut total = Work::default();
        for (index, block) in module.blocks.iter().enumerate() {
            for instruction in &module.instructions[block.instructions.clone()] {
                let work = work(&module, &varying, instruction, index).unwrap();
                total = std::array::from_fn(|kind| total[kind] + work[kind]);
            }
        }
        total
    }

    #[test]
    fn all_shaders_can_count() {
        let mut shaders = 0;
        for name in std::fs::read_dir("shaders").unwrap() {
            let name = name.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".comp") {
                let path = format!("{}/{name}.spv", env!("OUT_DIR"));
                let words = std::fs::File::open(path).unwrap();
                let words = ash::util::read_spv(&mut { words }).unwrap();
                counted(&words, 0).unwrap_or_else(|error| panic!("{name}: {error}"));
                shaders += 1;
            }
        }
        assert!(shaders > 0);
    }

    #[test]
    fn work_counts_once_for_a_group_where_all_get_the_same() {
        // What a loop leaves differs if the invocations leave it at different times, even though all
        // that are still in it count the same.
        let shader = |limit: &str| {
            compiled(&format!(
                "#version 460
                layout(local_size_x = 64) in;
                layout(binding = 0) buffer Numbers {{ float numbers[]; }};
                void main() {{
                    uint count = 0u;
                    while (numbers[count] > 0.5 && count < {limit}) {{ ++count; }}
                    numbers[gl_WorkGroupID.x] = sqrt(float(count));
                }}"
            ))
        };
        let [same, different] =
            ["gl_WorkGroupID.x", "gl_LocalInvocationID.x"].map(|limit| once(&shader(limit)));
        let lane = Kind::Lane as usize;
        // Comparing with the limit, and a conversion and a root after the loop.
        assert_eq!((same[lane], different[lane]), (0, 1 + 1 + 4));
        assert_eq!(same[Kind::Read as usize], 0);
        assert_eq!(same[Kind::Written as usize], 4);
    }
}
