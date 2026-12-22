//! Pipelines and what they are bound to. Everything here releases itself, so its owner
//! only has to wait until the GPU has finished with it.

use crate::gpu::{Gpu, Result};
use ash::vk;
use std::sync::Arc;

/// The words of a compiled shader.
macro_rules! shader {
    ($name:literal) => {
        &ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/",
            $name,
            ".spv"
        ))))?
    };
}
pub(crate) use shader;

/// How a binding's images are read and written.
#[derive(Clone, Copy)]
pub enum Kind {
    Storage,
    Sampled(vk::Sampler),
}
impl Kind {
    fn descriptor(self) -> vk::DescriptorType {
        match self {
            Self::Storage => vk::DescriptorType::STORAGE_IMAGE,
            Self::Sampled(_) => vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
        }
    }
}

/// One descriptor set of images and the layout of the pipelines that use it.
pub struct Bindings {
    gpu: Arc<Gpu>,
    pool: vk::DescriptorPool,
    set_layout: vk::DescriptorSetLayout,
    kinds: Vec<Kind>,
    pub layout: vk::PipelineLayout,
    pub set: vk::DescriptorSet,
    pub stage: vk::ShaderStageFlags,
}
impl Bindings {
    /// `kinds` gives the images of each binding and how many there are.
    pub fn new(
        gpu: &Arc<Gpu>,
        stage: vk::ShaderStageFlags,
        kinds: &[(Kind, u32)],
        push_bytes: usize,
    ) -> Result<Self> {
        let sizes: Vec<_> = kinds
            .iter()
            .map(|(kind, count)| vk::DescriptorPoolSize {
                ty: kind.descriptor(),
                descriptor_count: *count,
            })
            .collect();
        let bindings: Vec<_> = (0..)
            .zip(kinds)
            .map(|(index, (kind, count))| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(index)
                    .descriptor_type(kind.descriptor())
                    .descriptor_count(*count)
                    .stage_flags(stage)
            })
            .collect();
        // SAFETY: create infos outlive their calls, and `result` releases what was
        // created when a later step fails.
        unsafe {
            let device = &gpu.device;
            let mut result = Self {
                gpu: gpu.clone(),
                pool: vk::DescriptorPool::null(),
                set_layout: vk::DescriptorSetLayout::null(),
                kinds: kinds.iter().map(|(kind, _)| *kind).collect(),
                layout: vk::PipelineLayout::null(),
                set: vk::DescriptorSet::null(),
                stage,
            };
            result.pool = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&sizes),
                None,
            )?;
            result.set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let set_layouts = [result.set_layout];
            result.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&[vk::PushConstantRange {
                        stage_flags: stage,
                        offset: 0,
                        size: push_bytes as u32,
                    }]),
                None,
            )?;
            result.set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(result.pool)
                    .set_layouts(&set_layouts),
            )?[0];
            Ok(result)
        }
    }

    /// Fills a binding with images, which are in `layout` when a pipeline uses them.
    ///
    /// # Safety
    /// No submitted frame uses the set, and the images outlive those that will.
    pub unsafe fn write(&self, binding: u32, images: &[vk::ImageView], layout: vk::ImageLayout) {
        let kind = self.kinds[binding as usize];
        let sampler = match kind {
            Kind::Storage => vk::Sampler::null(),
            Kind::Sampled(sampler) => sampler,
        };
        let images: Vec<_> = images
            .iter()
            .map(|image_view| vk::DescriptorImageInfo {
                sampler,
                image_view: *image_view,
                image_layout: layout,
            })
            .collect();
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(binding)
            .descriptor_type(kind.descriptor())
            .image_info(&images);
        // SAFETY: guaranteed by the caller.
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }
}
impl Drop for Bindings {
    fn drop(&mut self) {
        // SAFETY: owners drop this only after the GPU has finished with it.
        unsafe {
            let device = &self.gpu.device;
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.pool, None);
        }
    }
}

pub struct Pipeline {
    gpu: Arc<Gpu>,
    pub handle: vk::Pipeline,
}
impl Pipeline {
    /// `constant` is the value of the shader's specialisation constant 0, if it has one.
    pub fn compute(bindings: &Bindings, code: &[u32], constant: u32) -> Result<Self> {
        let gpu = &bindings.gpu;
        let entries = [vk::SpecializationMapEntry::default().size(size_of::<u32>())];
        let data = constant.to_ne_bytes();
        let constants = vk::SpecializationInfo::default()
            .map_entries(&entries)
            .data(&data);
        // SAFETY: create infos outlive their calls, and the module is only needed until
        // the pipeline exists.
        unsafe {
            let info = vk::ShaderModuleCreateInfo::default().code(code);
            let module = gpu.device.create_shader_module(&info, None)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main")
                .specialization_info(&constants);
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(bindings.layout);
            let created =
                gpu.device
                    .create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
            gpu.device.destroy_shader_module(module, None);
            Ok(Self {
                gpu: gpu.clone(),
                handle: created.map_err(|(_, error)| error)?[0],
            })
        }
    }

    /// Covers the whole of a colour attachment with a fragment shader.
    pub fn fullscreen(
        bindings: &Bindings,
        vertex: &[u32],
        fragment: &[u32],
        format: vk::Format,
    ) -> Result<Self> {
        let gpu = &bindings.gpu;
        let vertices = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let rasterisation = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let multisampling = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let attachments = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)];
        let blending = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&states);
        let formats = [format];
        let mut rendering =
            vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        // SAFETY: as in `compute`.
        unsafe {
            let module = |code: &[u32]| {
                let info = vk::ShaderModuleCreateInfo::default().code(code);
                gpu.device.create_shader_module(&info, None)
            };
            let modules = [module(vertex)?, module(fragment)?];
            let kinds = [vk::ShaderStageFlags::VERTEX, vk::ShaderStageFlags::FRAGMENT];
            let stages: [_; 2] = std::array::from_fn(|i| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(kinds[i])
                    .module(modules[i])
                    .name(c"main")
            });
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertices)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&rasterisation)
                .multisample_state(&multisampling)
                .color_blend_state(&blending)
                .dynamic_state(&dynamic)
                .layout(bindings.layout)
                .push_next(&mut rendering);
            let created =
                gpu.device
                    .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
            for module in modules {
                gpu.device.destroy_shader_module(module, None);
            }
            Ok(Self {
                gpu: gpu.clone(),
                handle: created.map_err(|(_, error)| error)?[0],
            })
        }
    }
}
impl Drop for Pipeline {
    fn drop(&mut self) {
        // SAFETY: owners drop this only after the GPU has finished with it.
        unsafe { self.gpu.device.destroy_pipeline(self.handle, None) };
    }
}

/// A sampler that blends neighbouring texels.
pub struct Sampler {
    gpu: Arc<Gpu>,
    pub handle: vk::Sampler,
}
impl Sampler {
    pub fn new(gpu: &Arc<Gpu>, at_border: vk::SamplerAddressMode) -> Result<Self> {
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(at_border)
            .address_mode_v(at_border)
            .address_mode_w(at_border);
        Ok(Self {
            // SAFETY: the create info is valid.
            handle: unsafe { gpu.device.create_sampler(&info, None)? },
            gpu: gpu.clone(),
        })
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        // SAFETY: owners drop this only after the GPU has finished with it.
        unsafe { self.gpu.device.destroy_sampler(self.handle, None) };
    }
}
