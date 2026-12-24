//! Pipelines and what they are bound to. Everything here releases itself, so its owner
//! only has to wait until the GPU has finished with it.

use crate::gpu::{Gpu, Result};
use ash::vk;
use std::sync::Arc;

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
}
impl Bindings {
    /// `kinds` gives the images of each binding and how many there are. Samplers have to outlive it.
    pub fn new(gpu: &Arc<Gpu>, kinds: &[(Kind, u32)], push_bytes: usize) -> Result<Self> {
        let stage = vk::ShaderStageFlags::COMPUTE;
        let sizes: Vec<_> = kinds
            .iter()
            .map(|(kind, count)| vk::DescriptorPoolSize {
                ty: kind.descriptor(),
                descriptor_count: *count,
            })
            .collect();
        // The driver can put samplers into the code of shaders when the layout has them.
        let samplers: Vec<_> = kinds
            .iter()
            .map(|(kind, count)| match kind {
                Kind::Storage => Vec::new(),
                Kind::Sampled(sampler) => vec![*sampler; *count as usize],
            })
            .collect();
        let bindings: Vec<_> = (0..)
            .zip(kinds.iter().zip(&samplers))
            .map(|(index, ((kind, count), samplers))| {
                let binding = vk::DescriptorSetLayoutBinding::default()
                    .binding(index)
                    .descriptor_type(kind.descriptor())
                    .descriptor_count(*count)
                    .stage_flags(stage);
                match kind {
                    Kind::Storage => binding,
                    Kind::Sampled(_) => binding.immutable_samplers(samplers),
                }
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

    /// Fills a binding with images, which are in the general layout when a pipeline uses
    /// them.
    ///
    /// # Safety
    /// No submitted frame uses the set, and the images outlive those that will.
    pub unsafe fn write(&self, binding: u32, images: &[vk::ImageView]) {
        let kind = self.kinds[binding as usize];
        let images: Vec<_> = images
            .iter()
            .map(|image_view| {
                vk::DescriptorImageInfo::default()
                    .image_view(*image_view)
                    .image_layout(vk::ImageLayout::GENERAL)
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
        Self::create(bindings, code, constant, false)
    }
    /// The same for a shader that shares out its work between subgroups, which are all full.
    pub fn in_subgroups(bindings: &Bindings, code: &[u32], constant: u32) -> Result<Self> {
        Self::create(bindings, code, constant, true)
    }
    fn create(bindings: &Bindings, code: &[u32], constant: u32, is_full: bool) -> Result<Self> {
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
            let mut size = vk::PipelineShaderStageRequiredSubgroupSizeCreateInfo::default()
                .required_subgroup_size(gpu.subgroup_size);
            let mut stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main")
                .specialization_info(&constants);
            if is_full {
                stage = stage
                    .flags(vk::PipelineShaderStageCreateFlags::REQUIRE_FULL_SUBGROUPS)
                    .push_next(&mut size);
            }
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
}
impl Drop for Pipeline {
    fn drop(&mut self) {
        // SAFETY: owners drop this only after the GPU has finished with it.
        unsafe { self.gpu.device.destroy_pipeline(self.handle, None) };
    }
}

/// Texels along the longer side of what a sampler takes the mean of, for each along the shorter one.
const LONGEST: f32 = 8.0;
/// A sampler that blends neighbouring texels, and those of two levels.
pub struct Sampler {
    gpu: Arc<Gpu>,
    pub handle: vk::Sampler,
}
impl Sampler {
    /// `beyond` says what is beside the image. If a shader asks for the mean of a long and narrow part
    /// of it, `is_exact` says whether it gets that, and not the mean of something as wide as long.
    pub fn new(gpu: &Arc<Gpu>, beyond: vk::SamplerAddressMode, is_exact: bool) -> Result<Self> {
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .max_lod(vk::LOD_CLAMP_NONE)
            .anisotropy_enable(is_exact)
            .max_anisotropy(LONGEST)
            .address_mode_u(beyond)
            .address_mode_v(beyond)
            .address_mode_w(beyond);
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
