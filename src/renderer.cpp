#define VK_NO_PROTOTYPES
#define GLFW_INCLUDE_VULKAN
#include <GLFW/glfw3.h>

#include "lod_policy.hpp"
#include "residency.hpp"
#include "renderer.hpp"
#include "terrain.hpp"
#include "voxel_hierarchy.hpp"
#include "world.hpp"
#include "world_coordinates.hpp"

#include <algorithm>
#include <array>
#include <atomic>
#include <bit>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <iostream>
#include <limits>
#include <map>
#include <mutex>
#include <numbers>
#include <optional>
#include <set>
#include <stdexcept>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace {

constexpr std::uint32_t vertex_shader_code[] =
#include "scene.vert.inc"
;

constexpr std::uint32_t fragment_shader_code[] =
#include "scene.frag.inc"
;

constexpr std::uint32_t page_build_shader_code[] =
#include "page_build.comp.inc"
;

struct RenderParameters {
    std::array<float, 4> camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    float framebuffer_height;
    float maximum_projected_error_pixels;
    std::uint32_t render_mode;
    std::uint32_t page_count;
    std::uint32_t root_count;
    std::uint32_t frame_index;
    std::uint32_t page_capacity;
    float planet_radius;
    std::uint32_t diagnostics_enabled;
};

struct GpuTraversalDiagnostics {
    std::uint32_t page_intersections;
    std::uint32_t dda_cell_steps;
    std::uint32_t hierarchy_descents;
    std::uint32_t parent_fallbacks;
    std::uint32_t refinement_requests;
    std::uint32_t frontier_overflows;
    std::uint32_t traced_rays;
    std::uint32_t finest_reached_lod;
    std::uint32_t exact_incomplete_pixels;
    std::uint32_t projected_error_violations;
    std::uint32_t maximum_projected_error_bits;
};

static_assert(offsetof(RenderParameters, framebuffer_height) == 32);
static_assert(offsetof(RenderParameters, planet_radius) == 60);
static_assert(sizeof(RenderParameters) == 68);
static_assert(sizeof(GpuTraversalDiagnostics) == 44);

struct GpuPageEntry {
    std::array<float, 4> centre_and_curvature_error;
    std::array<float, 4> x_axis_and_half_extent;
    std::array<float, 4> y_axis_and_half_extent;
    std::array<float, 4> z_axis_and_half_extent;
    std::array<float, 4> metrics;
    std::array<float, 4> logical_bounds;
    std::array<std::uint32_t, 4> data;
    std::array<std::uint32_t, 4> child_indices_0_to_3;
    std::array<std::uint32_t, 4> child_indices_4_to_7;
};

struct GpuGenerationJob {
    std::array<std::uint32_t, 4> dispatch;
    std::array<std::uint32_t, 4> origin_xz;
    std::array<std::uint32_t, 4> origin_y_revision;
    std::array<std::uint32_t, 4> edits;
    std::array<std::uint32_t, 4> child_slots_0_to_3;
    std::array<std::uint32_t, 4> child_slots_4_to_7;
    std::array<float, 4> metrics;
};

struct GpuSparseEdit {
    std::array<std::uint32_t, 4> x_y;
    std::array<std::uint32_t, 4> z_value;
};

struct GpuBatchParameters {
    std::array<std::uint32_t, 4> batch;
};

struct PendingPageBuild {
    jord::PageKey key;
    GpuGenerationJob job;
};

static_assert(sizeof(GpuPageEntry) == 144);
static_assert(sizeof(GpuGenerationJob) == 112);
static_assert(sizeof(GpuSparseEdit) == 32);
static_assert(sizeof(GpuBatchParameters) == 16);
static_assert(sizeof(jord::FilteredCell) == 16);

constexpr std::uint32_t invalid_gpu_page = std::numeric_limits<std::uint32_t>::max();
constexpr std::uint32_t gpu_page_flag_root = 1U << 0U;
constexpr std::uint32_t gpu_page_flag_empty = 1U << 1U;
constexpr std::uint32_t gpu_page_flag_uniform = 1U << 2U;
constexpr std::uint32_t gpu_page_flag_unbounded_error = 1U << 3U;
constexpr std::uint32_t gpu_page_flag_curved_top_only = 1U << 4U;
constexpr std::uint32_t gpu_page_flag_procedural_heightfield = 1U << 5U;
constexpr std::uint32_t build_mode_generate = 0;
constexpr std::uint32_t build_mode_reduce = 1;
constexpr std::uint32_t generator_empty = 0;
constexpr std::uint32_t generator_procedural = 1;
constexpr std::size_t maximum_generation_job_records = 128;
constexpr std::size_t maximum_sparse_edit_records = 8'192;
constexpr std::size_t terrain_height_grid_edge = jord::render_brick_edge + 1U;
constexpr std::size_t terrain_height_grid_sample_count =
    terrain_height_grid_edge * terrain_height_grid_edge;
// The page pool stores all bricks first, followed by one 17x17 boundary grid per slot.
constexpr std::size_t gpu_page_record_count =
    jord::render_brick_cell_count + terrain_height_grid_sample_count;
constexpr VkDeviceSize gpu_page_bytes = sizeof(jord::FilteredCell) * gpu_page_record_count;
constexpr std::uint64_t event_dispatch_interval_ns = 50'000'000;
constexpr double event_dispatch_interval_seconds = 0.05;

std::array<std::uint32_t, 2> split_words(std::int64_t coordinate)
{
    const jord::SplitCoordinate split = jord::split_coordinate(coordinate);
    return {split.low, split.high};
}

std::array<std::uint32_t, 2> split_unsigned_words(std::uint64_t value)
{
    return {
        static_cast<std::uint32_t>(value),
        static_cast<std::uint32_t>(value >> 32U),
    };
}

bool coordinate_affects_page(jord::VoxelCoordinate coordinate,
                             jord::VoxelBounds bounds)
{
    const auto axis_affects = [](std::int64_t value,
                                 std::int64_t minimum,
                                 std::int64_t maximum) {
        const std::int64_t bordered_minimum = minimum == std::numeric_limits<std::int64_t>::min()
            ? minimum
            : minimum - 1;
        return value >= bordered_minimum && value <= maximum;
    };
    return axis_affects(coordinate.x, bounds.minimum.x, bounds.maximum.x)
        && axis_affects(coordinate.y, bounds.minimum.y, bounds.maximum.y)
        && axis_affects(coordinate.z, bounds.minimum.z, bounds.maximum.z);
}

std::uint32_t selected_render_mode()
{
    const char* value = std::getenv("JORD_RENDER_DEBUG");
    if (value == nullptr) {
        return 0;
    }
    const std::string_view mode(value);
    if (mode == "exact") {
        return 1;
    }
    if (mode == "normal") {
        return 2;
    }
    if (mode == "depth") {
        return 3;
    }
    if (mode == "compare") {
        return 4;
    }
    throw std::runtime_error(
        "JORD_RENDER_DEBUG must be exact, normal, depth, or compare");
}

double selected_debug_camera_height()
{
    const char* value = std::getenv("JORD_RENDER_DEBUG_CAMERA_HEIGHT");
    if (value == nullptr) {
        return 40.0;
    }
    char* end = nullptr;
    errno = 0;
    const double height = std::strtod(value, &end);
    if (errno == ERANGE || end == value || *end != '\0' || !std::isfinite(height)) {
        throw std::runtime_error(
            "JORD_RENDER_DEBUG_CAMERA_HEIGHT must be a finite number of metres");
    }
    return height;
}

float selected_debug_camera_pitch()
{
    const char* value = std::getenv("JORD_RENDER_DEBUG_CAMERA_PITCH");
    if (value == nullptr) {
        return -15.0F * std::numbers::pi_v<float> / 180.0F;
    }
    char* end = nullptr;
    errno = 0;
    const double degrees = std::strtod(value, &end);
    if (errno == ERANGE || end == value || *end != '\0' || !std::isfinite(degrees)
        || degrees < -89.0 || degrees > 89.0) {
        throw std::runtime_error(
            "JORD_RENDER_DEBUG_CAMERA_PITCH must be between -89 and 89 degrees");
    }
    return static_cast<float>(degrees * std::numbers::pi_v<double> / 180.0);
}

bool selected_traversal_diagnostics()
{
    const char* value = std::getenv("JORD_TRAVERSAL_DIAGNOSTICS");
    if (value == nullptr || std::string_view(value) == "0") {
        return false;
    }
    if (std::string_view(value) == "1") {
        return true;
    }
    throw std::runtime_error("JORD_TRAVERSAL_DIAGNOSTICS must be 0 or 1");
}

std::optional<std::uint64_t> selected_diagnostic_camera_frames()
{
    const char* value = std::getenv("JORD_DIAGNOSTIC_CAMERA_FRAMES");
    if (value == nullptr) {
        return std::nullopt;
    }
    char* end = nullptr;
    errno = 0;
    const unsigned long long frames = std::strtoull(value, &end, 10);
    if (errno == ERANGE || end == value || *end != '\0' || frames < 2) {
        throw std::runtime_error(
            "JORD_DIAGNOSTIC_CAMERA_FRAMES must be an integer of at least 2");
    }
    return static_cast<std::uint64_t>(frames);
}

void populate_debug_world(jord::World& world)
{
    const char* value = std::getenv("JORD_RENDER_DEBUG_SCENE");
    if (value == nullptr) {
        return;
    }
    if (std::string_view(value) != "stress") {
        throw std::runtime_error("JORD_RENDER_DEBUG_SCENE must be stress");
    }

    for (std::int64_t z = 32; z < 48; ++z) {
        for (std::int64_t x = -8; x < 8; ++x) {
            if (((x + z) & 1) == 0) {
                world.set_voxel({x, 112, z}, jord::Voxel::solid);
            }
        }
    }
    for (std::int64_t y = 113; y < 177; ++y) {
        world.set_voxel({0, y, 96}, jord::Voxel::solid);
    }
    for (std::int64_t x = -32; x <= 32; ++x) {
        world.set_voxel({x, 144, 64}, jord::Voxel::solid);
    }
    for (std::int64_t step = 0; step < 32; ++step) {
        for (std::int64_t y = 0; y <= step / 4; ++y) {
            world.set_voxel({step - 16, 112 + y, step + 80}, jord::Voxel::solid);
        }
    }
    for (std::int64_t z = 80; z < 96; ++z) {
        for (std::int64_t x = 20; x < 36; ++x) {
            world.set_voxel({x, 128, z}, jord::Voxel::solid);
        }
    }
}

struct CameraMovement {
    float rightward;
    float upward;
    float forward;
    bool sprinting;
};

class PendingInput {
public:
    void set_key(int key, bool pressed)
    {
        switch (key) {
        case GLFW_KEY_A:
            left_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_D:
            right_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_SPACE:
            up_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_LEFT_SHIFT:
            left_shift_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_RIGHT_SHIFT:
            right_shift_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_W:
            forward_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_S:
            backward_.store(pressed, std::memory_order_relaxed);
            break;
        case GLFW_KEY_R:
            sprint_.store(pressed, std::memory_order_relaxed);
            break;
        default:
            break;
        }
    }

    void add_look(float rightward, float upward)
    {
        const std::lock_guard lock(look_mutex_);
        look_movements_.push_back({rightward, upward});
    }

    [[nodiscard]] CameraMovement movement() const
    {
        return {
            .rightward = static_cast<float>(right_.load(std::memory_order_relaxed))
                - static_cast<float>(left_.load(std::memory_order_relaxed)),
            .upward = static_cast<float>(up_.load(std::memory_order_relaxed))
                - static_cast<float>(left_shift_.load(std::memory_order_relaxed)
                                     || right_shift_.load(std::memory_order_relaxed)),
            .forward = static_cast<float>(forward_.load(std::memory_order_relaxed))
                - static_cast<float>(backward_.load(std::memory_order_relaxed)),
            .sprinting = sprint_.load(std::memory_order_relaxed),
        };
    }

    [[nodiscard]] std::vector<std::array<float, 2>> take_look()
    {
        const std::lock_guard lock(look_mutex_);
        std::vector<std::array<float, 2>> result;
        result.swap(look_movements_);
        return result;
    }

    void clear_look()
    {
        static_cast<void>(take_look());
    }

private:
    std::atomic_bool left_{};
    std::atomic_bool right_{};
    std::atomic_bool up_{};
    std::atomic_bool left_shift_{};
    std::atomic_bool right_shift_{};
    std::atomic_bool forward_{};
    std::atomic_bool backward_{};
    std::atomic_bool sprint_{};
    std::mutex look_mutex_;
    std::vector<std::array<float, 2>> look_movements_;
};

class FramebufferState {
public:
    struct Snapshot {
        int width;
        int height;
        std::uint64_t generation;
    };

    void update(int width, int height)
    {
        const std::lock_guard lock(mutex_);
        width_ = width;
        height_ = height;
        ++generation_;
    }

    [[nodiscard]] Snapshot snapshot() const
    {
        const std::lock_guard lock(mutex_);
        return {.width = width_, .height = height_, .generation = generation_};
    }

private:
    mutable std::mutex mutex_;
    int width_{};
    int height_{};
    std::uint64_t generation_{};
};

class Camera {
public:
    Camera(double initial_height, float initial_pitch)
        : position_{96.0, initial_height, -160.0}
        , pitch_radians_(initial_pitch)
    {
    }

    void update(CameraMovement movement, float elapsed_seconds)
    {
        const float movement_length = std::sqrt(
            movement.rightward * movement.rightward
            + movement.upward * movement.upward
            + movement.forward * movement.forward);
        if (movement_length > 0.0F) {
            const double speed = movement.sprinting ? sprint_speed : movement_speed;
            const double distance_scale = speed * elapsed_seconds / movement_length;
            const double yaw_sine = std::sin(yaw_radians_);
            const double yaw_cosine = std::cos(yaw_radians_);
            position_[0] += (movement.rightward * yaw_cosine
                             + movement.forward * yaw_sine) * distance_scale;
            position_[1] += movement.upward * distance_scale;
            position_[2] += (movement.forward * yaw_cosine
                             - movement.rightward * yaw_sine) * distance_scale;
        }

        const float target_fov = movement.sprinting ? sprint_fov_degrees : default_fov_degrees;
        const float fov_blend = 1.0F - std::exp(-fov_response * elapsed_seconds);
        vertical_fov_degrees_ = std::lerp(vertical_fov_degrees_, target_fov, fov_blend);
    }

    void look(float rightward_pixels, float upward_pixels)
    {
        constexpr float radians_per_degree = std::numbers::pi_v<float> / 180.0F;
        constexpr float pitch_limit = 89.0F * radians_per_degree;

        yaw_radians_ = std::remainder(
            yaw_radians_ + rightward_pixels * mouse_sensitivity_degrees * radians_per_degree,
            2.0F * std::numbers::pi_v<float>);
        pitch_radians_ = std::clamp(
            pitch_radians_ + upward_pixels * mouse_sensitivity_degrees * radians_per_degree,
            -pitch_limit,
            pitch_limit);
    }

    void follow_diagnostic_path(std::uint64_t frame, std::uint64_t frame_count)
    {
        const std::uint64_t motion_frames = std::max<std::uint64_t>(2, frame_count / 3);
        const double progress = static_cast<double>(std::min(frame, motion_frames - 1))
            / static_cast<double>(motion_frames - 1);
        position_ = {
            -32.0 + progress * 32.0,
            30.0 + std::sin(progress * 2.0 * std::numbers::pi_v<double>) * 2.0,
            -16.0 + progress * 21.0
                + std::sin(progress * std::numbers::pi_v<double>) * 2.0,
        };
        const std::array target{0.0, 8.0, 5.0};
        const double target_x = target[0] - position_[0];
        const double target_y = target[1] - position_[1];
        const double target_z = target[2] - position_[2];
        yaw_radians_ = static_cast<float>(std::atan2(target_x, target_z));
        pitch_radians_ = static_cast<float>(
            std::atan2(target_y, std::hypot(target_x, target_z)));
        vertical_fov_degrees_ = default_fov_degrees;
    }

    [[nodiscard]] const std::array<double, 3>& position() const
    {
        return position_;
    }

    [[nodiscard]] float vertical_fov_degrees() const
    {
        return vertical_fov_degrees_;
    }

    [[nodiscard]] float yaw_radians() const
    {
        return yaw_radians_;
    }

    [[nodiscard]] float pitch_radians() const
    {
        return pitch_radians_;
    }

private:
    static constexpr float movement_speed = 2.5F;
    static constexpr float sprint_speed = 6.0F;
    static constexpr float default_fov_degrees = 85.0F;
    static constexpr float sprint_fov_degrees = 90.0F;
    static constexpr float fov_response = 8.0F;
    static constexpr float minecraft_mouse_sensitivity_percent = 57.0F;
    static constexpr float minecraft_mouse_sensitivity =
        minecraft_mouse_sensitivity_percent / 200.0F;
    static constexpr float mouse_sensitivity_base =
        minecraft_mouse_sensitivity * 0.6F + 0.2F;
    static constexpr float mouse_sensitivity_degrees =
        mouse_sensitivity_base * mouse_sensitivity_base * mouse_sensitivity_base * 8.0F * 0.15F;

    std::array<double, 3> position_;
    float vertical_fov_degrees_{default_fov_degrees};
    float yaw_radians_{};
    float pitch_radians_{};
};

void require_success(VkResult result, std::string_view operation)
{
    if (result != VK_SUCCESS) {
        throw std::runtime_error(
            std::string(operation) + " failed with Vulkan error " + std::to_string(result));
    }
}

template<typename Function>
Function load_instance_function(VkInstance instance, const char* name)
{
    auto function = reinterpret_cast<Function>(glfwGetInstanceProcAddress(instance, name));
    if (function == nullptr) {
        throw std::runtime_error(std::string("Vulkan function is unavailable: ") + name);
    }
    return function;
}

template<typename Function>
Function load_device_function(PFN_vkGetDeviceProcAddr get_device_proc_addr,
                              VkDevice device,
                              const char* name)
{
    auto function = reinterpret_cast<Function>(get_device_proc_addr(device, name));
    if (function == nullptr) {
        throw std::runtime_error(std::string("Vulkan device function is unavailable: ") + name);
    }
    return function;
}

template<typename Structure>
Structure make_vulkan_structure(VkStructureType type)
{
    Structure structure{};
    structure.sType = type;
    return structure;
}

struct VulkanFunctions {
    PFN_vkCreateInstance create_instance{};
    PFN_vkDestroyInstance destroy_instance{};
    PFN_vkDestroySurfaceKHR destroy_surface{};
    PFN_vkEnumeratePhysicalDevices enumerate_physical_devices{};
    PFN_vkGetPhysicalDeviceFeatures get_physical_device_features{};
    PFN_vkGetPhysicalDeviceProperties get_physical_device_properties{};
    PFN_vkGetPhysicalDeviceMemoryProperties get_physical_device_memory_properties{};
    PFN_vkGetPhysicalDeviceQueueFamilyProperties get_queue_family_properties{};
    PFN_vkGetPhysicalDeviceSurfaceSupportKHR get_surface_support{};
    PFN_vkEnumerateDeviceExtensionProperties enumerate_device_extensions{};
    PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR get_surface_capabilities{};
    PFN_vkGetPhysicalDeviceSurfaceFormatsKHR get_surface_formats{};
    PFN_vkGetPhysicalDeviceSurfacePresentModesKHR get_present_modes{};
    PFN_vkCreateDevice create_device{};
    PFN_vkGetDeviceProcAddr get_device_proc_addr{};

    PFN_vkDestroyDevice destroy_device{};
    PFN_vkGetDeviceQueue get_device_queue{};
    PFN_vkCreateSwapchainKHR create_swapchain{};
    PFN_vkDestroySwapchainKHR destroy_swapchain{};
    PFN_vkGetSwapchainImagesKHR get_swapchain_images{};
    PFN_vkAcquireNextImageKHR acquire_next_image{};
    PFN_vkCreateImage create_image{};
    PFN_vkDestroyImage destroy_image{};
    PFN_vkGetImageMemoryRequirements get_image_memory_requirements{};
    PFN_vkBindImageMemory bind_image_memory{};
    PFN_vkCreateImageView create_image_view{};
    PFN_vkDestroyImageView destroy_image_view{};
    PFN_vkCreateBuffer create_buffer{};
    PFN_vkDestroyBuffer destroy_buffer{};
    PFN_vkGetBufferMemoryRequirements get_buffer_memory_requirements{};
    PFN_vkAllocateMemory allocate_memory{};
    PFN_vkFreeMemory free_memory{};
    PFN_vkBindBufferMemory bind_buffer_memory{};
    PFN_vkMapMemory map_memory{};
    PFN_vkUnmapMemory unmap_memory{};
    PFN_vkCreateDescriptorSetLayout create_descriptor_set_layout{};
    PFN_vkDestroyDescriptorSetLayout destroy_descriptor_set_layout{};
    PFN_vkCreateDescriptorPool create_descriptor_pool{};
    PFN_vkDestroyDescriptorPool destroy_descriptor_pool{};
    PFN_vkAllocateDescriptorSets allocate_descriptor_sets{};
    PFN_vkUpdateDescriptorSets update_descriptor_sets{};
    PFN_vkCreateRenderPass create_render_pass{};
    PFN_vkDestroyRenderPass destroy_render_pass{};
    PFN_vkCreateShaderModule create_shader_module{};
    PFN_vkDestroyShaderModule destroy_shader_module{};
    PFN_vkCreatePipelineLayout create_pipeline_layout{};
    PFN_vkDestroyPipelineLayout destroy_pipeline_layout{};
    PFN_vkCreateGraphicsPipelines create_graphics_pipelines{};
    PFN_vkCreateComputePipelines create_compute_pipelines{};
    PFN_vkDestroyPipeline destroy_pipeline{};
    PFN_vkCreateFramebuffer create_framebuffer{};
    PFN_vkDestroyFramebuffer destroy_framebuffer{};
    PFN_vkCreateCommandPool create_command_pool{};
    PFN_vkDestroyCommandPool destroy_command_pool{};
    PFN_vkAllocateCommandBuffers allocate_command_buffers{};
    PFN_vkResetCommandBuffer reset_command_buffer{};
    PFN_vkBeginCommandBuffer begin_command_buffer{};
    PFN_vkEndCommandBuffer end_command_buffer{};
    PFN_vkCmdBeginRenderPass cmd_begin_render_pass{};
    PFN_vkCmdEndRenderPass cmd_end_render_pass{};
    PFN_vkCmdBindPipeline cmd_bind_pipeline{};
    PFN_vkCmdBindDescriptorSets cmd_bind_descriptor_sets{};
    PFN_vkCmdSetViewport cmd_set_viewport{};
    PFN_vkCmdSetScissor cmd_set_scissor{};
    PFN_vkCmdPushConstants cmd_push_constants{};
    PFN_vkCmdDraw cmd_draw{};
    PFN_vkCmdDispatch cmd_dispatch{};
    PFN_vkCmdBlitImage cmd_blit_image{};
    PFN_vkCmdPipelineBarrier cmd_pipeline_barrier{};
    PFN_vkCreateQueryPool create_query_pool{};
    PFN_vkDestroyQueryPool destroy_query_pool{};
    PFN_vkCmdResetQueryPool cmd_reset_query_pool{};
    PFN_vkCmdWriteTimestamp cmd_write_timestamp{};
    PFN_vkGetQueryPoolResults get_query_pool_results{};
    PFN_vkCreateSemaphore create_semaphore{};
    PFN_vkDestroySemaphore destroy_semaphore{};
    PFN_vkCreateFence create_fence{};
    PFN_vkDestroyFence destroy_fence{};
    PFN_vkWaitForFences wait_for_fences{};
    PFN_vkResetFences reset_fences{};
    PFN_vkQueueSubmit queue_submit{};
    PFN_vkQueuePresentKHR queue_present{};
    PFN_vkDeviceWaitIdle device_wait_idle{};
};

struct QueueFamilies {
    std::optional<std::uint32_t> graphics;
    std::optional<std::uint32_t> present;

    [[nodiscard]] bool complete() const
    {
        return graphics.has_value() && present.has_value();
    }
};

struct SwapchainSupport {
    VkSurfaceCapabilitiesKHR capabilities{};
    std::vector<VkSurfaceFormatKHR> formats;
    std::vector<VkPresentModeKHR> present_modes;
};

class Application {
public:
    Application()
    {
        populate_debug_world(world_);
    }

    ~Application()
    {
        clean_up();
    }

    void run()
    {
        initialise_window();

        std::atomic_bool rendering_finished = false;
        std::exception_ptr rendering_error;
        // GLFW dispatch stays on the main thread while the render thread owns mutable render state.
        std::jthread rendering_thread([this, &rendering_finished, &rendering_error] {
            try {
                initialise_vulkan();
                render_until_stopped();
            } catch (...) {
                rendering_error = std::current_exception();
            }
            rendering_finished.store(true, std::memory_order_release);
            glfwPostEmptyEvent();
        });

        while (!rendering_finished.load(std::memory_order_acquire)) {
            if (glfwWindowShouldClose(window_) == GLFW_TRUE) {
                stop_rendering_.store(true, std::memory_order_relaxed);
            }
            glfwWaitEventsTimeout(event_dispatch_interval_seconds);
        }
        rendering_thread.join();

        if (rendering_error) {
            std::rethrow_exception(rendering_error);
        }
    }

private:
    static constexpr int initial_width = 1280;
    static constexpr int initial_height = 720;

    struct RenderTarget {
        VkExtent2D extent{};
        VkImage image{};
        VkDeviceMemory memory{};
        VkImageView view{};
        VkFramebuffer framebuffer{};
    };

    GLFWwindow* window_{};
    bool glfw_initialised_{};
    FramebufferState framebuffer_state_;
    std::uint64_t configured_framebuffer_generation_{};
    std::atomic_bool stop_rendering_{};
    bool mouse_captured_{};
    double previous_mouse_x_{};
    double previous_mouse_y_{};
    PendingInput pending_input_;
    std::optional<std::uint64_t> diagnostic_camera_frames_{
        selected_diagnostic_camera_frames()};
    bool traversal_diagnostics_enabled_{
        selected_traversal_diagnostics() || diagnostic_camera_frames_.has_value()};
    Camera camera_{selected_debug_camera_height(), selected_debug_camera_pitch()};
    std::chrono::steady_clock::time_point previous_frame_time_{};
    jord::World world_;
    jord::WorldCoordinateSystem coordinates_;
    std::optional<jord::ResidencyCache> residency_;
    std::vector<jord::PageKey> visible_roots_;
    std::vector<jord::PageKey> gpu_page_keys_;
    std::uint64_t frame_index_{};
    std::uint32_t render_mode_{selected_render_mode()};
    std::size_t physical_page_capacity_{};
    std::size_t maximum_page_jobs_per_frame_{};
    std::size_t previous_generated_page_count_{};
    bool submitted_diagnostic_frame_{};

    VulkanFunctions vk_;
    VkInstance instance_{};
    VkSurfaceKHR surface_{};
    VkPhysicalDevice physical_device_{};
    VkPhysicalDeviceProperties physical_device_properties_{};
    VkPhysicalDeviceMemoryProperties physical_device_memory_properties_{};
    VkDevice device_{};
    std::uint32_t graphics_family_{};
    std::uint32_t present_family_{};
    std::uint32_t timestamp_valid_bits_{};
    VkQueue graphics_queue_{};
    VkQueue present_queue_{};

    VkSwapchainKHR swapchain_{};
    VkPresentModeKHR present_mode_{VK_PRESENT_MODE_FIFO_KHR};
    VkFormat swapchain_format_{};
    VkExtent2D swapchain_extent_{};
    std::vector<VkImage> swapchain_images_;
    RenderTarget render_target_;
    VkRenderPass render_pass_{};
    VkPipelineLayout pipeline_layout_{};
    VkPipeline graphics_pipeline_{};

    VkBuffer page_pool_buffer_{};
    VkDeviceMemory page_pool_memory_{};
    VkBuffer page_table_buffer_{};
    VkDeviceMemory page_table_memory_{};
    void* mapped_page_table_{};
    VkBuffer refinement_request_buffer_{};
    VkDeviceMemory refinement_request_memory_{};
    void* mapped_refinement_requests_{};
    VkBuffer generation_job_buffer_{};
    VkDeviceMemory generation_job_memory_{};
    void* mapped_generation_jobs_{};
    VkBuffer traversal_diagnostics_buffer_{};
    VkDeviceMemory traversal_diagnostics_memory_{};
    void* mapped_traversal_diagnostics_{};
    VkDescriptorSetLayout page_descriptor_set_layout_{};
    VkDescriptorPool page_descriptor_pool_{};
    VkDescriptorSet page_descriptor_set_{};
    VkPipelineLayout compute_pipeline_layout_{};
    VkPipeline compute_pipeline_{};

    VkCommandPool command_pool_{};
    VkCommandBuffer command_buffer_{};
    VkSemaphore image_available_{};
    std::vector<VkSemaphore> render_finished_;
    VkFence frame_finished_{};
    VkQueryPool frame_timestamp_queries_{};

    static void glfw_error_callback(int, const char* description)
    {
        std::cerr << "GLFW: " << description << '\n';
    }

    static void framebuffer_size_callback(GLFWwindow* window, int width, int height)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        application->framebuffer_state_.update(width, height);
    }

    static void key_callback(GLFWwindow* window, int key, int, int action, int)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        if (key == GLFW_KEY_ESCAPE && action == GLFW_PRESS) {
            application->set_mouse_capture(!application->mouse_captured_);
        }
        if (action == GLFW_PRESS || action == GLFW_RELEASE) {
            application->pending_input_.set_key(key, action == GLFW_PRESS);
        }
    }

    static void cursor_position_callback(GLFWwindow* window, double x, double y)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        if (!application->mouse_captured_) {
            return;
        }

        application->pending_input_.add_look(
            static_cast<float>(x - application->previous_mouse_x_),
            static_cast<float>(application->previous_mouse_y_ - y));
        application->previous_mouse_x_ = x;
        application->previous_mouse_y_ = y;
    }

    void set_mouse_capture(bool captured)
    {
        pending_input_.clear_look();
        if (captured) {
            glfwGetCursorPos(window_, &previous_mouse_x_, &previous_mouse_y_);
            mouse_captured_ = true;
            glfwSetInputMode(window_, GLFW_CURSOR, GLFW_CURSOR_DISABLED);
            if (glfwRawMouseMotionSupported() == GLFW_TRUE) {
                glfwSetInputMode(window_, GLFW_RAW_MOUSE_MOTION, GLFW_TRUE);
            }
            return;
        }

        mouse_captured_ = false;
        if (glfwRawMouseMotionSupported() == GLFW_TRUE) {
            glfwSetInputMode(window_, GLFW_RAW_MOUSE_MOTION, GLFW_FALSE);
        }
        glfwSetInputMode(window_, GLFW_CURSOR, GLFW_CURSOR_NORMAL);
    }

    void update_camera()
    {
        if (diagnostic_camera_frames_.has_value()) {
            pending_input_.clear_look();
            camera_.follow_diagnostic_path(frame_index_, *diagnostic_camera_frames_);
            return;
        }
        const auto now = std::chrono::steady_clock::now();
        const float elapsed_seconds = std::min(
            std::chrono::duration<float>(now - previous_frame_time_).count(), 0.1F);
        previous_frame_time_ = now;

        for (const auto& look : pending_input_.take_look()) {
            camera_.look(look[0], look[1]);
        }
        camera_.update(pending_input_.movement(), elapsed_seconds);
    }

    void initialise_window()
    {
        glfwSetErrorCallback(glfw_error_callback);
        glfwInitHint(GLFW_WAYLAND_LIBDECOR, GLFW_WAYLAND_DISABLE_LIBDECOR);
        if (glfwInit() != GLFW_TRUE) {
            throw std::runtime_error("Failed to initialise GLFW");
        }
        glfw_initialised_ = true;

        glfwWindowHint(GLFW_CLIENT_API, GLFW_NO_API);
        glfwWindowHint(GLFW_RESIZABLE, GLFW_TRUE);
        glfwWindowHint(GLFW_DECORATED, GLFW_FALSE);
        window_ = glfwCreateWindow(initial_width, initial_height, "Jord", nullptr, nullptr);
        if (window_ == nullptr) {
            throw std::runtime_error("Failed to create the Jord window");
        }

        glfwSetWindowUserPointer(window_, this);
        glfwSetFramebufferSizeCallback(window_, framebuffer_size_callback);
        glfwSetKeyCallback(window_, key_callback);
        glfwSetCursorPosCallback(window_, cursor_position_callback);
        int framebuffer_width = 0;
        int framebuffer_height = 0;
        glfwGetFramebufferSize(window_, &framebuffer_width, &framebuffer_height);
        framebuffer_state_.update(framebuffer_width, framebuffer_height);
        set_mouse_capture(true);
    }

    void render_until_stopped()
    {
        previous_frame_time_ = std::chrono::steady_clock::now();
        while (!stop_rendering_.load(std::memory_order_relaxed)) {
            update_camera();
            if (!draw_frame()) {
                break;
            }
            if (diagnostic_camera_frames_.has_value()
                && frame_index_ >= *diagnostic_camera_frames_) {
                break;
            }
        }
        require_success(vk_.device_wait_idle(device_), "Waiting for the Vulkan device");
        report_traversal_diagnostics(true);
    }

    void initialise_vulkan()
    {
        if (glfwVulkanSupported() != GLFW_TRUE) {
            throw std::runtime_error("GLFW could not find a Vulkan loader and driver");
        }
        create_instance();
        load_instance_functions();
        create_surface();
        select_physical_device();
        create_logical_device();
        create_command_resources();
        create_page_resources();
        create_swapchain_resources();
        create_synchronisation_objects();
    }

    void create_instance()
    {
        vk_.create_instance = load_instance_function<PFN_vkCreateInstance>(nullptr, "vkCreateInstance");

        std::uint32_t extension_count = 0;
        const char** required_extensions = glfwGetRequiredInstanceExtensions(&extension_count);
        if (required_extensions == nullptr || extension_count == 0) {
            throw std::runtime_error("GLFW did not provide Vulkan surface extensions");
        }

        auto application_info = make_vulkan_structure<VkApplicationInfo>(
            VK_STRUCTURE_TYPE_APPLICATION_INFO);
        application_info.pApplicationName = "Jord";
        application_info.applicationVersion = VK_MAKE_API_VERSION(0, 0, 1, 0);
        application_info.pEngineName = "Jord";
        application_info.engineVersion = VK_MAKE_API_VERSION(0, 0, 1, 0);
        application_info.apiVersion = VK_API_VERSION_1_0;

        auto create_info = make_vulkan_structure<VkInstanceCreateInfo>(
            VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO);
        create_info.pApplicationInfo = &application_info;
        create_info.enabledExtensionCount = extension_count;
        create_info.ppEnabledExtensionNames = required_extensions;

        require_success(vk_.create_instance(&create_info, nullptr, &instance_),
                        "Creating the Vulkan instance");
    }

    void load_instance_functions()
    {
        vk_.destroy_instance = load_instance_function<PFN_vkDestroyInstance>(instance_, "vkDestroyInstance");
        vk_.destroy_surface = load_instance_function<PFN_vkDestroySurfaceKHR>(instance_, "vkDestroySurfaceKHR");
        vk_.enumerate_physical_devices = load_instance_function<PFN_vkEnumeratePhysicalDevices>(instance_, "vkEnumeratePhysicalDevices");
        vk_.get_physical_device_features = load_instance_function<PFN_vkGetPhysicalDeviceFeatures>(instance_, "vkGetPhysicalDeviceFeatures");
        vk_.get_physical_device_properties = load_instance_function<PFN_vkGetPhysicalDeviceProperties>(instance_, "vkGetPhysicalDeviceProperties");
        vk_.get_physical_device_memory_properties = load_instance_function<PFN_vkGetPhysicalDeviceMemoryProperties>(instance_, "vkGetPhysicalDeviceMemoryProperties");
        vk_.get_queue_family_properties = load_instance_function<PFN_vkGetPhysicalDeviceQueueFamilyProperties>(instance_, "vkGetPhysicalDeviceQueueFamilyProperties");
        vk_.get_surface_support = load_instance_function<PFN_vkGetPhysicalDeviceSurfaceSupportKHR>(instance_, "vkGetPhysicalDeviceSurfaceSupportKHR");
        vk_.enumerate_device_extensions = load_instance_function<PFN_vkEnumerateDeviceExtensionProperties>(instance_, "vkEnumerateDeviceExtensionProperties");
        vk_.get_surface_capabilities = load_instance_function<PFN_vkGetPhysicalDeviceSurfaceCapabilitiesKHR>(instance_, "vkGetPhysicalDeviceSurfaceCapabilitiesKHR");
        vk_.get_surface_formats = load_instance_function<PFN_vkGetPhysicalDeviceSurfaceFormatsKHR>(instance_, "vkGetPhysicalDeviceSurfaceFormatsKHR");
        vk_.get_present_modes = load_instance_function<PFN_vkGetPhysicalDeviceSurfacePresentModesKHR>(instance_, "vkGetPhysicalDeviceSurfacePresentModesKHR");
        vk_.create_device = load_instance_function<PFN_vkCreateDevice>(instance_, "vkCreateDevice");
        vk_.get_device_proc_addr = load_instance_function<PFN_vkGetDeviceProcAddr>(instance_, "vkGetDeviceProcAddr");
    }

    void create_surface()
    {
        require_success(glfwCreateWindowSurface(instance_, window_, nullptr, &surface_),
                        "Creating the window surface");
    }

    [[nodiscard]] QueueFamilies find_queue_families(VkPhysicalDevice physical_device) const
    {
        std::uint32_t family_count = 0;
        vk_.get_queue_family_properties(physical_device, &family_count, nullptr);
        std::vector<VkQueueFamilyProperties> properties(family_count);
        vk_.get_queue_family_properties(physical_device, &family_count, properties.data());

        QueueFamilies families;
        for (std::uint32_t index = 0; index < family_count; ++index) {
            constexpr VkQueueFlags required_queue_flags =
                VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT;
            if ((properties[index].queueFlags & required_queue_flags)
                == required_queue_flags) {
                families.graphics = index;
            }

            VkBool32 supports_present = VK_FALSE;
            require_success(vk_.get_surface_support(
                                physical_device, index, surface_, &supports_present),
                            "Querying queue presentation support");
            if (supports_present == VK_TRUE) {
                families.present = index;
            }

            if (families.complete()) {
                break;
            }
        }
        return families;
    }

    [[nodiscard]] bool supports_swapchain(VkPhysicalDevice physical_device) const
    {
        std::uint32_t extension_count = 0;
        require_success(vk_.enumerate_device_extensions(
                            physical_device, nullptr, &extension_count, nullptr),
                        "Counting device extensions");
        std::vector<VkExtensionProperties> extensions(extension_count);
        require_success(vk_.enumerate_device_extensions(
                            physical_device, nullptr, &extension_count, extensions.data()),
                        "Enumerating device extensions");

        return std::ranges::any_of(extensions, [](const VkExtensionProperties& extension) {
            return std::strcmp(extension.extensionName, VK_KHR_SWAPCHAIN_EXTENSION_NAME) == 0;
        });
    }

    [[nodiscard]] SwapchainSupport query_swapchain_support(VkPhysicalDevice physical_device) const
    {
        SwapchainSupport support;
        require_success(vk_.get_surface_capabilities(
                            physical_device, surface_, &support.capabilities),
                        "Querying surface capabilities");

        std::uint32_t format_count = 0;
        require_success(vk_.get_surface_formats(
                            physical_device, surface_, &format_count, nullptr),
                        "Counting surface formats");
        support.formats.resize(format_count);
        if (format_count > 0) {
            require_success(vk_.get_surface_formats(
                                physical_device, surface_, &format_count, support.formats.data()),
                            "Enumerating surface formats");
        }

        std::uint32_t present_mode_count = 0;
        require_success(vk_.get_present_modes(
                            physical_device, surface_, &present_mode_count, nullptr),
                        "Counting presentation modes");
        support.present_modes.resize(present_mode_count);
        if (present_mode_count > 0) {
            require_success(vk_.get_present_modes(
                                physical_device,
                                surface_,
                                &present_mode_count,
                                support.present_modes.data()),
                            "Enumerating presentation modes");
        }
        return support;
    }

    void select_physical_device()
    {
        std::uint32_t device_count = 0;
        require_success(vk_.enumerate_physical_devices(instance_, &device_count, nullptr),
                        "Counting Vulkan devices");
        if (device_count == 0) {
            throw std::runtime_error("No Vulkan device is available");
        }

        std::vector<VkPhysicalDevice> devices(device_count);
        require_success(vk_.enumerate_physical_devices(instance_, &device_count, devices.data()),
                        "Enumerating Vulkan devices");

        std::uint32_t best_score = 0;
        QueueFamilies best_families;
        for (VkPhysicalDevice candidate : devices) {
            QueueFamilies families = find_queue_families(candidate);
            if (!families.complete()
                || !supports_swapchain(candidate)) {
                continue;
            }

            VkPhysicalDeviceFeatures features{};
            vk_.get_physical_device_features(candidate, &features);
            if (features.fragmentStoresAndAtomics != VK_TRUE) {
                continue;
            }

            SwapchainSupport swapchain_support = query_swapchain_support(candidate);
            if (swapchain_support.formats.empty() || swapchain_support.present_modes.empty()) {
                continue;
            }

            VkPhysicalDeviceProperties properties{};
            vk_.get_physical_device_properties(candidate, &properties);
            const VkPhysicalDeviceLimits& limits = properties.limits;
            if (limits.maxComputeWorkGroupInvocations < 64
                || limits.maxComputeWorkGroupSize[0] < 8
                || limits.maxComputeWorkGroupSize[1] < 8
                || limits.maxComputeWorkGroupCount[2] == 0
                || limits.maxComputeSharedMemorySize < sizeof(float) * 4U * 10U * 10U
                || limits.maxPushConstantsSize < sizeof(GpuBatchParameters)
                || limits.maxStorageBufferRange < gpu_page_bytes) {
                continue;
            }
            std::uint32_t score = properties.limits.maxImageDimension2D;
            if (properties.deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU) {
                score += 100'000;
            }

            if (physical_device_ == VK_NULL_HANDLE || score > best_score) {
                physical_device_ = candidate;
                best_score = score;
                best_families = families;
            }
        }

        if (physical_device_ == VK_NULL_HANDLE) {
            throw std::runtime_error(
                "No Vulkan device supports drawing, page generation, request atomics, and presentation");
        }

        graphics_family_ = *best_families.graphics;
        present_family_ = *best_families.present;
        vk_.get_physical_device_properties(physical_device_, &physical_device_properties_);
        vk_.get_physical_device_memory_properties(
            physical_device_, &physical_device_memory_properties_);
    }

    void create_logical_device()
    {
        const std::set<std::uint32_t> unique_families{graphics_family_, present_family_};
        constexpr float queue_priority = 1.0F;
        std::vector<VkDeviceQueueCreateInfo> queue_create_infos;
        queue_create_infos.reserve(unique_families.size());
        for (std::uint32_t family : unique_families) {
            auto queue_create_info = make_vulkan_structure<VkDeviceQueueCreateInfo>(
                VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO);
            queue_create_info.queueFamilyIndex = family;
            queue_create_info.queueCount = 1;
            queue_create_info.pQueuePriorities = &queue_priority;
            queue_create_infos.push_back(queue_create_info);
        }

        constexpr std::array device_extensions{VK_KHR_SWAPCHAIN_EXTENSION_NAME};
        VkPhysicalDeviceFeatures features{};
        features.fragmentStoresAndAtomics = VK_TRUE;
        auto create_info = make_vulkan_structure<VkDeviceCreateInfo>(
            VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO);
        create_info.queueCreateInfoCount = static_cast<std::uint32_t>(queue_create_infos.size());
        create_info.pQueueCreateInfos = queue_create_infos.data();
        create_info.enabledExtensionCount = static_cast<std::uint32_t>(device_extensions.size());
        create_info.ppEnabledExtensionNames = device_extensions.data();
        create_info.pEnabledFeatures = &features;

        require_success(vk_.create_device(physical_device_, &create_info, nullptr, &device_),
                        "Creating the logical device");
        load_device_functions();
        vk_.get_device_queue(device_, graphics_family_, 0, &graphics_queue_);
        vk_.get_device_queue(device_, present_family_, 0, &present_queue_);
    }

    void load_device_functions()
    {
#define LOAD_DEVICE(member, type, name) \
        vk_.member = load_device_function<type>(vk_.get_device_proc_addr, device_, name)
        LOAD_DEVICE(destroy_device, PFN_vkDestroyDevice, "vkDestroyDevice");
        LOAD_DEVICE(get_device_queue, PFN_vkGetDeviceQueue, "vkGetDeviceQueue");
        LOAD_DEVICE(create_swapchain, PFN_vkCreateSwapchainKHR, "vkCreateSwapchainKHR");
        LOAD_DEVICE(destroy_swapchain, PFN_vkDestroySwapchainKHR, "vkDestroySwapchainKHR");
        LOAD_DEVICE(get_swapchain_images, PFN_vkGetSwapchainImagesKHR, "vkGetSwapchainImagesKHR");
        LOAD_DEVICE(acquire_next_image, PFN_vkAcquireNextImageKHR, "vkAcquireNextImageKHR");
        LOAD_DEVICE(create_image, PFN_vkCreateImage, "vkCreateImage");
        LOAD_DEVICE(destroy_image, PFN_vkDestroyImage, "vkDestroyImage");
        LOAD_DEVICE(get_image_memory_requirements, PFN_vkGetImageMemoryRequirements, "vkGetImageMemoryRequirements");
        LOAD_DEVICE(bind_image_memory, PFN_vkBindImageMemory, "vkBindImageMemory");
        LOAD_DEVICE(create_image_view, PFN_vkCreateImageView, "vkCreateImageView");
        LOAD_DEVICE(destroy_image_view, PFN_vkDestroyImageView, "vkDestroyImageView");
        LOAD_DEVICE(create_buffer, PFN_vkCreateBuffer, "vkCreateBuffer");
        LOAD_DEVICE(destroy_buffer, PFN_vkDestroyBuffer, "vkDestroyBuffer");
        LOAD_DEVICE(get_buffer_memory_requirements, PFN_vkGetBufferMemoryRequirements, "vkGetBufferMemoryRequirements");
        LOAD_DEVICE(allocate_memory, PFN_vkAllocateMemory, "vkAllocateMemory");
        LOAD_DEVICE(free_memory, PFN_vkFreeMemory, "vkFreeMemory");
        LOAD_DEVICE(bind_buffer_memory, PFN_vkBindBufferMemory, "vkBindBufferMemory");
        LOAD_DEVICE(map_memory, PFN_vkMapMemory, "vkMapMemory");
        LOAD_DEVICE(unmap_memory, PFN_vkUnmapMemory, "vkUnmapMemory");
        LOAD_DEVICE(create_descriptor_set_layout, PFN_vkCreateDescriptorSetLayout, "vkCreateDescriptorSetLayout");
        LOAD_DEVICE(destroy_descriptor_set_layout, PFN_vkDestroyDescriptorSetLayout, "vkDestroyDescriptorSetLayout");
        LOAD_DEVICE(create_descriptor_pool, PFN_vkCreateDescriptorPool, "vkCreateDescriptorPool");
        LOAD_DEVICE(destroy_descriptor_pool, PFN_vkDestroyDescriptorPool, "vkDestroyDescriptorPool");
        LOAD_DEVICE(allocate_descriptor_sets, PFN_vkAllocateDescriptorSets, "vkAllocateDescriptorSets");
        LOAD_DEVICE(update_descriptor_sets, PFN_vkUpdateDescriptorSets, "vkUpdateDescriptorSets");
        LOAD_DEVICE(create_render_pass, PFN_vkCreateRenderPass, "vkCreateRenderPass");
        LOAD_DEVICE(destroy_render_pass, PFN_vkDestroyRenderPass, "vkDestroyRenderPass");
        LOAD_DEVICE(create_shader_module, PFN_vkCreateShaderModule, "vkCreateShaderModule");
        LOAD_DEVICE(destroy_shader_module, PFN_vkDestroyShaderModule, "vkDestroyShaderModule");
        LOAD_DEVICE(create_pipeline_layout, PFN_vkCreatePipelineLayout, "vkCreatePipelineLayout");
        LOAD_DEVICE(destroy_pipeline_layout, PFN_vkDestroyPipelineLayout, "vkDestroyPipelineLayout");
        LOAD_DEVICE(create_graphics_pipelines, PFN_vkCreateGraphicsPipelines, "vkCreateGraphicsPipelines");
        LOAD_DEVICE(create_compute_pipelines, PFN_vkCreateComputePipelines, "vkCreateComputePipelines");
        LOAD_DEVICE(destroy_pipeline, PFN_vkDestroyPipeline, "vkDestroyPipeline");
        LOAD_DEVICE(create_framebuffer, PFN_vkCreateFramebuffer, "vkCreateFramebuffer");
        LOAD_DEVICE(destroy_framebuffer, PFN_vkDestroyFramebuffer, "vkDestroyFramebuffer");
        LOAD_DEVICE(create_command_pool, PFN_vkCreateCommandPool, "vkCreateCommandPool");
        LOAD_DEVICE(destroy_command_pool, PFN_vkDestroyCommandPool, "vkDestroyCommandPool");
        LOAD_DEVICE(allocate_command_buffers, PFN_vkAllocateCommandBuffers, "vkAllocateCommandBuffers");
        LOAD_DEVICE(reset_command_buffer, PFN_vkResetCommandBuffer, "vkResetCommandBuffer");
        LOAD_DEVICE(begin_command_buffer, PFN_vkBeginCommandBuffer, "vkBeginCommandBuffer");
        LOAD_DEVICE(end_command_buffer, PFN_vkEndCommandBuffer, "vkEndCommandBuffer");
        LOAD_DEVICE(cmd_begin_render_pass, PFN_vkCmdBeginRenderPass, "vkCmdBeginRenderPass");
        LOAD_DEVICE(cmd_end_render_pass, PFN_vkCmdEndRenderPass, "vkCmdEndRenderPass");
        LOAD_DEVICE(cmd_bind_pipeline, PFN_vkCmdBindPipeline, "vkCmdBindPipeline");
        LOAD_DEVICE(cmd_bind_descriptor_sets, PFN_vkCmdBindDescriptorSets, "vkCmdBindDescriptorSets");
        LOAD_DEVICE(cmd_set_viewport, PFN_vkCmdSetViewport, "vkCmdSetViewport");
        LOAD_DEVICE(cmd_set_scissor, PFN_vkCmdSetScissor, "vkCmdSetScissor");
        LOAD_DEVICE(cmd_push_constants, PFN_vkCmdPushConstants, "vkCmdPushConstants");
        LOAD_DEVICE(cmd_draw, PFN_vkCmdDraw, "vkCmdDraw");
        LOAD_DEVICE(cmd_dispatch, PFN_vkCmdDispatch, "vkCmdDispatch");
        LOAD_DEVICE(cmd_blit_image, PFN_vkCmdBlitImage, "vkCmdBlitImage");
        LOAD_DEVICE(cmd_pipeline_barrier, PFN_vkCmdPipelineBarrier, "vkCmdPipelineBarrier");
        LOAD_DEVICE(create_query_pool, PFN_vkCreateQueryPool, "vkCreateQueryPool");
        LOAD_DEVICE(destroy_query_pool, PFN_vkDestroyQueryPool, "vkDestroyQueryPool");
        LOAD_DEVICE(cmd_reset_query_pool, PFN_vkCmdResetQueryPool, "vkCmdResetQueryPool");
        LOAD_DEVICE(cmd_write_timestamp, PFN_vkCmdWriteTimestamp, "vkCmdWriteTimestamp");
        LOAD_DEVICE(get_query_pool_results, PFN_vkGetQueryPoolResults, "vkGetQueryPoolResults");
        LOAD_DEVICE(create_semaphore, PFN_vkCreateSemaphore, "vkCreateSemaphore");
        LOAD_DEVICE(destroy_semaphore, PFN_vkDestroySemaphore, "vkDestroySemaphore");
        LOAD_DEVICE(create_fence, PFN_vkCreateFence, "vkCreateFence");
        LOAD_DEVICE(destroy_fence, PFN_vkDestroyFence, "vkDestroyFence");
        LOAD_DEVICE(wait_for_fences, PFN_vkWaitForFences, "vkWaitForFences");
        LOAD_DEVICE(reset_fences, PFN_vkResetFences, "vkResetFences");
        LOAD_DEVICE(queue_submit, PFN_vkQueueSubmit, "vkQueueSubmit");
        LOAD_DEVICE(queue_present, PFN_vkQueuePresentKHR, "vkQueuePresentKHR");
        LOAD_DEVICE(device_wait_idle, PFN_vkDeviceWaitIdle, "vkDeviceWaitIdle");
#undef LOAD_DEVICE
    }

    [[nodiscard]] static VkSurfaceFormatKHR choose_surface_format(
        const std::vector<VkSurfaceFormatKHR>& formats)
    {
        const auto preferred = std::ranges::find_if(formats, [](const VkSurfaceFormatKHR& format) {
            return format.format == VK_FORMAT_B8G8R8A8_SRGB
                && format.colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR;
        });
        return preferred != formats.end() ? *preferred : formats.front();
    }

    [[nodiscard]] static VkExtent2D choose_extent(
        const VkSurfaceCapabilitiesKHR& capabilities,
        FramebufferState::Snapshot framebuffer)
    {
        if (capabilities.currentExtent.width != std::numeric_limits<std::uint32_t>::max()) {
            return capabilities.currentExtent;
        }

        return {
            std::clamp(static_cast<std::uint32_t>(framebuffer.width),
                       capabilities.minImageExtent.width,
                       capabilities.maxImageExtent.width),
            std::clamp(static_cast<std::uint32_t>(framebuffer.height),
                       capabilities.minImageExtent.height,
                       capabilities.maxImageExtent.height),
        };
    }

    [[nodiscard]] static VkCompositeAlphaFlagBitsKHR choose_composite_alpha(
        VkCompositeAlphaFlagsKHR supported)
    {
        constexpr std::array choices{
            VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
            VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR,
            VK_COMPOSITE_ALPHA_POST_MULTIPLIED_BIT_KHR,
            VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR,
        };
        for (VkCompositeAlphaFlagBitsKHR choice : choices) {
            if ((supported & static_cast<VkCompositeAlphaFlagsKHR>(choice)) != 0) {
                return choice;
            }
        }
        throw std::runtime_error("The window surface has no supported composite alpha mode");
    }

    [[nodiscard]] static VkPresentModeKHR choose_present_mode()
    {
        return VK_PRESENT_MODE_FIFO_KHR;
    }

    [[nodiscard]] static VkExtent2D choose_render_extent(VkExtent2D output_extent)
    {
        constexpr std::uint32_t maximum_width = 1280;
        constexpr std::uint32_t maximum_height = 720;
        const double scale = std::min({
            1.0,
            static_cast<double>(maximum_width) / output_extent.width,
            static_cast<double>(maximum_height) / output_extent.height,
        });
        return {
            std::max(1U, static_cast<std::uint32_t>(output_extent.width * scale)),
            std::max(1U, static_cast<std::uint32_t>(output_extent.height * scale)),
        };
    }

    void create_swapchain_resources()
    {
        create_swapchain();
        create_render_pass();
        create_render_target();
        create_graphics_pipeline();
    }

    void create_swapchain()
    {
        SwapchainSupport support = query_swapchain_support(physical_device_);
        VkSurfaceFormatKHR surface_format = choose_surface_format(support.formats);
        const FramebufferState::Snapshot framebuffer = framebuffer_state_.snapshot();
        swapchain_extent_ = choose_extent(support.capabilities, framebuffer);
        swapchain_format_ = surface_format.format;

        std::uint32_t image_count = support.capabilities.minImageCount + 1;
        if (support.capabilities.maxImageCount > 0) {
            image_count = std::min(image_count, support.capabilities.maxImageCount);
        }

        auto create_info = make_vulkan_structure<VkSwapchainCreateInfoKHR>(
            VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR);
        create_info.surface = surface_;
        create_info.minImageCount = image_count;
        create_info.imageFormat = surface_format.format;
        create_info.imageColorSpace = surface_format.colorSpace;
        create_info.imageExtent = swapchain_extent_;
        create_info.imageArrayLayers = 1;
        if ((support.capabilities.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT) == 0) {
            throw std::runtime_error(
                "The window surface cannot receive the upscaled render target");
        }
        create_info.imageUsage = VK_IMAGE_USAGE_TRANSFER_DST_BIT;

        const std::array queue_family_indices{graphics_family_, present_family_};
        if (graphics_family_ != present_family_) {
            create_info.imageSharingMode = VK_SHARING_MODE_CONCURRENT;
            create_info.queueFamilyIndexCount = static_cast<std::uint32_t>(queue_family_indices.size());
            create_info.pQueueFamilyIndices = queue_family_indices.data();
        } else {
            create_info.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE;
        }

        create_info.preTransform = support.capabilities.currentTransform;
        create_info.compositeAlpha = choose_composite_alpha(support.capabilities.supportedCompositeAlpha);
        present_mode_ = choose_present_mode();
        create_info.presentMode = present_mode_;
        create_info.clipped = VK_TRUE;

        require_success(vk_.create_swapchain(device_, &create_info, nullptr, &swapchain_),
                        "Creating the swapchain");

        const char* present_mode_name = present_mode_ == VK_PRESENT_MODE_MAILBOX_KHR
            ? "mailbox"
            : present_mode_ == VK_PRESENT_MODE_FIFO_RELAXED_KHR ? "adaptive-fifo" : "fifo";
        std::cerr << "Jord: presentation mode " << present_mode_name << '\n';

        require_success(vk_.get_swapchain_images(device_, swapchain_, &image_count, nullptr),
                        "Counting swapchain images");
        swapchain_images_.resize(image_count);
        require_success(vk_.get_swapchain_images(
                            device_, swapchain_, &image_count, swapchain_images_.data()),
                        "Enumerating swapchain images");
        configured_framebuffer_generation_ = framebuffer.generation;
    }

    void create_render_target()
    {
        render_target_.extent = choose_render_extent(swapchain_extent_);

        auto image_info = make_vulkan_structure<VkImageCreateInfo>(
            VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO);
        image_info.imageType = VK_IMAGE_TYPE_2D;
        image_info.format = swapchain_format_;
        image_info.extent = {
            render_target_.extent.width,
            render_target_.extent.height,
            1,
        };
        image_info.mipLevels = 1;
        image_info.arrayLayers = 1;
        image_info.samples = VK_SAMPLE_COUNT_1_BIT;
        image_info.tiling = VK_IMAGE_TILING_OPTIMAL;
        image_info.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT
            | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
        image_info.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
        image_info.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
        require_success(vk_.create_image(
                            device_, &image_info, nullptr, &render_target_.image),
                        "Creating the bounded render target");

        VkMemoryRequirements requirements{};
        vk_.get_image_memory_requirements(
            device_, render_target_.image, &requirements);
        auto allocation_info = make_vulkan_structure<VkMemoryAllocateInfo>(
            VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO);
        allocation_info.allocationSize = requirements.size;
        allocation_info.memoryTypeIndex = find_memory_type(
            requirements.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
        require_success(vk_.allocate_memory(
                            device_, &allocation_info, nullptr, &render_target_.memory),
                        "Allocating the bounded render target");
        require_success(vk_.bind_image_memory(
                            device_, render_target_.image, render_target_.memory, 0),
                        "Binding the bounded render target");

        auto view_info = make_vulkan_structure<VkImageViewCreateInfo>(
            VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO);
        view_info.image = render_target_.image;
        view_info.viewType = VK_IMAGE_VIEW_TYPE_2D;
        view_info.format = swapchain_format_;
        view_info.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        view_info.subresourceRange.levelCount = 1;
        view_info.subresourceRange.layerCount = 1;
        require_success(vk_.create_image_view(
                            device_, &view_info, nullptr, &render_target_.view),
                        "Creating the bounded render-target view");

        auto framebuffer_info = make_vulkan_structure<VkFramebufferCreateInfo>(
            VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO);
        framebuffer_info.renderPass = render_pass_;
        framebuffer_info.attachmentCount = 1;
        framebuffer_info.pAttachments = &render_target_.view;
        framebuffer_info.width = render_target_.extent.width;
        framebuffer_info.height = render_target_.extent.height;
        framebuffer_info.layers = 1;
        require_success(vk_.create_framebuffer(
                            device_, &framebuffer_info, nullptr, &render_target_.framebuffer),
                        "Creating the bounded render-target framebuffer");

        if (render_target_.extent.width != swapchain_extent_.width
            || render_target_.extent.height != swapchain_extent_.height) {
            std::clog << "Jord: rendering at " << render_target_.extent.width << 'x'
                      << render_target_.extent.height << " for "
                      << swapchain_extent_.width << 'x' << swapchain_extent_.height
                      << " output\n";
        }
    }

    [[nodiscard]] std::uint32_t find_memory_type(
        std::uint32_t supported_types,
        VkMemoryPropertyFlags required_properties) const
    {
        VkPhysicalDeviceMemoryProperties memory_properties{};
        vk_.get_physical_device_memory_properties(physical_device_, &memory_properties);
        for (std::uint32_t index = 0; index < memory_properties.memoryTypeCount; ++index) {
            if ((supported_types & (1U << index)) != 0
                && (memory_properties.memoryTypes[index].propertyFlags & required_properties)
                    == required_properties) {
                return index;
            }
        }
        throw std::runtime_error("No suitable Vulkan memory type is available");
    }

    void create_storage_buffer(VkDeviceSize size,
                               VkMemoryPropertyFlags memory_properties,
                               VkBuffer& buffer,
                               VkDeviceMemory& memory,
                               void** mapped,
                               std::string_view description)
    {
        auto buffer_info = make_vulkan_structure<VkBufferCreateInfo>(
            VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO);
        buffer_info.size = size;
        buffer_info.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
        buffer_info.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
        require_success(vk_.create_buffer(device_, &buffer_info, nullptr, &buffer),
                        "Creating " + std::string(description));

        VkMemoryRequirements requirements{};
        vk_.get_buffer_memory_requirements(device_, buffer, &requirements);
        auto allocation_info = make_vulkan_structure<VkMemoryAllocateInfo>(
            VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO);
        allocation_info.allocationSize = requirements.size;
        allocation_info.memoryTypeIndex = find_memory_type(
            requirements.memoryTypeBits, memory_properties);
        require_success(vk_.allocate_memory(device_, &allocation_info, nullptr, &memory),
                        "Allocating " + std::string(description));
        require_success(vk_.bind_buffer_memory(device_, buffer, memory, 0),
                        "Binding " + std::string(description));
        if (mapped != nullptr) {
            require_success(vk_.map_memory(device_, memory, 0, size, 0, mapped),
                            "Mapping " + std::string(description));
        }
    }

    [[nodiscard]] std::size_t choose_physical_page_capacity() const
    {
        VkDeviceSize largest_device_heap = 0;
        for (std::uint32_t index = 0;
             index < physical_device_memory_properties_.memoryHeapCount;
             ++index) {
            const VkMemoryHeap& heap = physical_device_memory_properties_.memoryHeaps[index];
            if ((heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT) != 0) {
                largest_device_heap = std::max(largest_device_heap, heap.size);
            }
        }
        constexpr VkDeviceSize maximum_budget = 256U * 1024U * 1024U;
        const VkDeviceSize target_budget = std::clamp(
            largest_device_heap / 64U, gpu_page_bytes, maximum_budget);
        const VkDeviceSize range_limited_pages =
            physical_device_properties_.limits.maxStorageBufferRange / gpu_page_bytes;
        const VkDeviceSize page_capacity = std::min(
            target_budget / gpu_page_bytes, range_limited_pages);
        if (page_capacity == 0) {
            throw std::runtime_error(
                "The Vulkan storage-buffer range cannot contain one voxel page");
        }
        return static_cast<std::size_t>(page_capacity);
    }

    void create_compute_pipeline()
    {
        VkShaderModule shader = create_shader_module(page_build_shader_code,
                                                     sizeof(page_build_shader_code));
        auto stage = make_vulkan_structure<VkPipelineShaderStageCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO);
        stage.stage = VK_SHADER_STAGE_COMPUTE_BIT;
        stage.module = shader;
        stage.pName = "main";

        VkPushConstantRange push_constant_range{};
        push_constant_range.stageFlags = VK_SHADER_STAGE_COMPUTE_BIT;
        push_constant_range.size = sizeof(GpuBatchParameters);
        auto layout_info = make_vulkan_structure<VkPipelineLayoutCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO);
        layout_info.setLayoutCount = 1;
        layout_info.pSetLayouts = &page_descriptor_set_layout_;
        layout_info.pushConstantRangeCount = 1;
        layout_info.pPushConstantRanges = &push_constant_range;
        require_success(vk_.create_pipeline_layout(
                            device_, &layout_info, nullptr, &compute_pipeline_layout_),
                        "Creating the page-build pipeline layout");

        auto pipeline_info = make_vulkan_structure<VkComputePipelineCreateInfo>(
            VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO);
        pipeline_info.stage = stage;
        pipeline_info.layout = compute_pipeline_layout_;
        const VkResult result = vk_.create_compute_pipelines(
            device_, VK_NULL_HANDLE, 1, &pipeline_info, nullptr, &compute_pipeline_);
        vk_.destroy_shader_module(device_, shader, nullptr);
        require_success(result, "Creating the page-build compute pipeline");
    }

    void create_page_resources()
    {
        const std::size_t page_capacity = choose_physical_page_capacity();
        physical_page_capacity_ = page_capacity;
        maximum_page_jobs_per_frame_ = std::min<std::size_t>({
            std::max<std::size_t>(page_capacity / 32U, 64U),
            maximum_generation_job_records,
            page_capacity,
            physical_device_properties_.limits.maxComputeWorkGroupCount[2],
        });
        residency_.emplace(jord::ResidencyConfig{
            .physical_page_capacity = page_capacity,
            .request_capacity = page_capacity * 8U,
            .bytes_per_page = gpu_page_bytes,
        });

        const VkDeviceSize page_pool_size = residency_->pool_byte_budget();
        const VkDeviceSize page_table_size = page_capacity * sizeof(GpuPageEntry);
        const VkDeviceSize refinement_request_size = page_capacity * sizeof(std::uint32_t);
        const VkDeviceSize generation_job_size =
            maximum_generation_job_records * sizeof(GpuGenerationJob);
        const VkDeviceSize generation_queue_size = generation_job_size
            + maximum_sparse_edit_records * sizeof(GpuSparseEdit);
        constexpr VkDeviceSize traversal_diagnostics_size = sizeof(GpuTraversalDiagnostics);
        create_storage_buffer(page_pool_size,
                              VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
                              page_pool_buffer_,
                              page_pool_memory_,
                              nullptr,
                              "the physical voxel page pool");
        create_storage_buffer(page_table_size,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                                  | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                              page_table_buffer_,
                              page_table_memory_,
                              &mapped_page_table_,
                              "the voxel page table");
        create_storage_buffer(refinement_request_size,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                                  | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                              refinement_request_buffer_,
                              refinement_request_memory_,
                              &mapped_refinement_requests_,
                              "the refinement request masks");
        create_storage_buffer(generation_queue_size,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                                  | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                              generation_job_buffer_,
                              generation_job_memory_,
                              &mapped_generation_jobs_,
                              "the bounded page-generation and sparse-edit queue");
        create_storage_buffer(traversal_diagnostics_size,
                              VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                                  | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                              traversal_diagnostics_buffer_,
                              traversal_diagnostics_memory_,
                              &mapped_traversal_diagnostics_,
                              "the optional traversal diagnostic counters");
        std::array<VkDescriptorSetLayoutBinding, 5> bindings{};
        for (std::uint32_t index = 0; index < bindings.size(); ++index) {
            bindings[index].binding = index;
            bindings[index].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
            bindings[index].descriptorCount = 1;
        }
        bindings[0].stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT | VK_SHADER_STAGE_COMPUTE_BIT;
        bindings[1].stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
        bindings[2].stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
        bindings[3].stageFlags = VK_SHADER_STAGE_COMPUTE_BIT;
        bindings[4].stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;

        auto layout_info = make_vulkan_structure<VkDescriptorSetLayoutCreateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO);
        layout_info.bindingCount = static_cast<std::uint32_t>(bindings.size());
        layout_info.pBindings = bindings.data();
        require_success(vk_.create_descriptor_set_layout(
                            device_, &layout_info, nullptr, &page_descriptor_set_layout_),
                        "Creating the voxel-page descriptor-set layout");

        VkDescriptorPoolSize pool_size{};
        pool_size.type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        pool_size.descriptorCount = static_cast<std::uint32_t>(bindings.size());
        auto pool_info = make_vulkan_structure<VkDescriptorPoolCreateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO);
        pool_info.maxSets = 1;
        pool_info.poolSizeCount = 1;
        pool_info.pPoolSizes = &pool_size;
        require_success(vk_.create_descriptor_pool(
                            device_, &pool_info, nullptr, &page_descriptor_pool_),
                        "Creating the voxel-page descriptor pool");

        auto descriptor_info = make_vulkan_structure<VkDescriptorSetAllocateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO);
        descriptor_info.descriptorPool = page_descriptor_pool_;
        descriptor_info.descriptorSetCount = 1;
        descriptor_info.pSetLayouts = &page_descriptor_set_layout_;
        require_success(vk_.allocate_descriptor_sets(
                            device_, &descriptor_info, &page_descriptor_set_),
                        "Allocating the voxel-page descriptor set");

        const std::array buffers{
            VkDescriptorBufferInfo{page_pool_buffer_, 0, page_pool_size},
            VkDescriptorBufferInfo{page_table_buffer_, 0, page_table_size},
            VkDescriptorBufferInfo{
                refinement_request_buffer_, 0, refinement_request_size},
            VkDescriptorBufferInfo{generation_job_buffer_, 0, generation_queue_size},
            VkDescriptorBufferInfo{
                traversal_diagnostics_buffer_, 0, traversal_diagnostics_size},
        };
        std::array<VkWriteDescriptorSet, 5> writes;
        for (std::uint32_t index = 0; index < writes.size(); ++index) {
            writes[index] = make_vulkan_structure<VkWriteDescriptorSet>(
                VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET);
            writes[index].dstSet = page_descriptor_set_;
            writes[index].dstBinding = index;
            writes[index].descriptorCount = 1;
            writes[index].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
            writes[index].pBufferInfo = &buffers[index];
        }
        vk_.update_descriptor_sets(
            device_, static_cast<std::uint32_t>(writes.size()), writes.data(), 0, nullptr);
        create_compute_pipeline();

        std::fill_n(static_cast<std::uint32_t*>(mapped_refinement_requests_),
                    page_capacity,
                    0U);
        *static_cast<GpuTraversalDiagnostics*>(mapped_traversal_diagnostics_) = {
            .finest_reached_lod = jord::maximum_lod,
        };
        std::clog << "Jord: " << physical_device_properties_.deviceName << ", "
                  << page_capacity << " voxel pages, "
                  << residency_->pool_byte_budget() / (1024U * 1024U) << " MiB page pool\n";
    }

    void create_render_pass()
    {
        VkAttachmentDescription colour_attachment{};
        colour_attachment.format = swapchain_format_;
        colour_attachment.samples = VK_SAMPLE_COUNT_1_BIT;
        colour_attachment.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
        colour_attachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
        colour_attachment.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        colour_attachment.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
        colour_attachment.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
        colour_attachment.finalLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;

        VkAttachmentReference colour_reference{};
        colour_reference.attachment = 0;
        colour_reference.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;

        VkSubpassDescription subpass{};
        subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
        subpass.colorAttachmentCount = 1;
        subpass.pColorAttachments = &colour_reference;

        std::array<VkSubpassDependency, 2> dependencies{};
        dependencies[0].srcSubpass = VK_SUBPASS_EXTERNAL;
        dependencies[0].dstSubpass = 0;
        dependencies[0].srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
        dependencies[0].dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
        dependencies[0].dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
        dependencies[1].srcSubpass = 0;
        dependencies[1].dstSubpass = VK_SUBPASS_EXTERNAL;
        dependencies[1].srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
        dependencies[1].dstStageMask = VK_PIPELINE_STAGE_TRANSFER_BIT;
        dependencies[1].srcAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
        dependencies[1].dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;

        auto create_info = make_vulkan_structure<VkRenderPassCreateInfo>(
            VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO);
        create_info.attachmentCount = 1;
        create_info.pAttachments = &colour_attachment;
        create_info.subpassCount = 1;
        create_info.pSubpasses = &subpass;
        create_info.dependencyCount = static_cast<std::uint32_t>(dependencies.size());
        create_info.pDependencies = dependencies.data();

        require_success(vk_.create_render_pass(device_, &create_info, nullptr, &render_pass_),
                        "Creating the render pass");
    }

    [[nodiscard]] VkShaderModule create_shader_module(const std::uint32_t* code,
                                                       std::size_t size) const
    {
        auto create_info = make_vulkan_structure<VkShaderModuleCreateInfo>(
            VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO);
        create_info.codeSize = size;
        create_info.pCode = code;

        VkShaderModule shader_module{};
        require_success(vk_.create_shader_module(device_, &create_info, nullptr, &shader_module),
                        "Creating a shader module");
        return shader_module;
    }

    void create_graphics_pipeline()
    {
        VkShaderModule vertex_shader = create_shader_module(vertex_shader_code,
                                                            sizeof(vertex_shader_code));
        VkShaderModule fragment_shader = create_shader_module(fragment_shader_code,
                                                              sizeof(fragment_shader_code));

        auto vertex_stage = make_vulkan_structure<VkPipelineShaderStageCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO);
        vertex_stage.stage = VK_SHADER_STAGE_VERTEX_BIT;
        vertex_stage.module = vertex_shader;
        vertex_stage.pName = "main";

        auto fragment_stage = make_vulkan_structure<VkPipelineShaderStageCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO);
        fragment_stage.stage = VK_SHADER_STAGE_FRAGMENT_BIT;
        fragment_stage.module = fragment_shader;
        fragment_stage.pName = "main";
        const std::array shader_stages{vertex_stage, fragment_stage};

        auto vertex_input = make_vulkan_structure<VkPipelineVertexInputStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO);
        auto input_assembly = make_vulkan_structure<VkPipelineInputAssemblyStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO);
        input_assembly.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;

        auto viewport_state = make_vulkan_structure<VkPipelineViewportStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO);
        viewport_state.viewportCount = 1;
        viewport_state.scissorCount = 1;

        auto rasterizer = make_vulkan_structure<VkPipelineRasterizationStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO);
        rasterizer.polygonMode = VK_POLYGON_MODE_FILL;
        rasterizer.cullMode = VK_CULL_MODE_NONE;
        rasterizer.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
        rasterizer.lineWidth = 1.0F;

        auto multisampling = make_vulkan_structure<VkPipelineMultisampleStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO);
        multisampling.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;

        VkPipelineColorBlendAttachmentState colour_blend_attachment{};
        colour_blend_attachment.colorWriteMask = VK_COLOR_COMPONENT_R_BIT
            | VK_COLOR_COMPONENT_G_BIT
            | VK_COLOR_COMPONENT_B_BIT
            | VK_COLOR_COMPONENT_A_BIT;

        auto colour_blending = make_vulkan_structure<VkPipelineColorBlendStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO);
        colour_blending.attachmentCount = 1;
        colour_blending.pAttachments = &colour_blend_attachment;

        constexpr std::array dynamic_states{VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
        auto dynamic_state = make_vulkan_structure<VkPipelineDynamicStateCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO);
        dynamic_state.dynamicStateCount = static_cast<std::uint32_t>(dynamic_states.size());
        dynamic_state.pDynamicStates = dynamic_states.data();

        VkPushConstantRange push_constant_range{};
        push_constant_range.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
        push_constant_range.size = sizeof(RenderParameters);

        auto layout_create_info = make_vulkan_structure<VkPipelineLayoutCreateInfo>(
            VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO);
        layout_create_info.setLayoutCount = 1;
        layout_create_info.pSetLayouts = &page_descriptor_set_layout_;
        layout_create_info.pushConstantRangeCount = 1;
        layout_create_info.pPushConstantRanges = &push_constant_range;
        require_success(vk_.create_pipeline_layout(
                            device_, &layout_create_info, nullptr, &pipeline_layout_),
                        "Creating the pipeline layout");

        auto pipeline_create_info = make_vulkan_structure<VkGraphicsPipelineCreateInfo>(
            VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO);
        pipeline_create_info.stageCount = static_cast<std::uint32_t>(shader_stages.size());
        pipeline_create_info.pStages = shader_stages.data();
        pipeline_create_info.pVertexInputState = &vertex_input;
        pipeline_create_info.pInputAssemblyState = &input_assembly;
        pipeline_create_info.pViewportState = &viewport_state;
        pipeline_create_info.pRasterizationState = &rasterizer;
        pipeline_create_info.pMultisampleState = &multisampling;
        pipeline_create_info.pColorBlendState = &colour_blending;
        pipeline_create_info.pDynamicState = &dynamic_state;
        pipeline_create_info.layout = pipeline_layout_;
        pipeline_create_info.renderPass = render_pass_;
        pipeline_create_info.subpass = 0;

        VkResult result = vk_.create_graphics_pipelines(
            device_, VK_NULL_HANDLE, 1, &pipeline_create_info, nullptr, &graphics_pipeline_);
        vk_.destroy_shader_module(device_, fragment_shader, nullptr);
        vk_.destroy_shader_module(device_, vertex_shader, nullptr);
        require_success(result, "Creating the graphics pipeline");
    }

    void create_command_resources()
    {
        auto pool_create_info = make_vulkan_structure<VkCommandPoolCreateInfo>(
            VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO);
        pool_create_info.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
        pool_create_info.queueFamilyIndex = graphics_family_;
        require_success(vk_.create_command_pool(
                            device_, &pool_create_info, nullptr, &command_pool_),
                        "Creating the command pool");

        auto allocate_info = make_vulkan_structure<VkCommandBufferAllocateInfo>(
            VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO);
        allocate_info.commandPool = command_pool_;
        allocate_info.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
        allocate_info.commandBufferCount = 1;
        require_success(vk_.allocate_command_buffers(device_, &allocate_info, &command_buffer_),
                        "Allocating the command buffer");
    }

    void create_synchronisation_objects()
    {
        if (traversal_diagnostics_enabled_) {
            std::uint32_t queue_family_count = 0;
            vk_.get_queue_family_properties(
                physical_device_, &queue_family_count, nullptr);
            std::vector<VkQueueFamilyProperties> queue_families(queue_family_count);
            vk_.get_queue_family_properties(
                physical_device_, &queue_family_count, queue_families.data());
            timestamp_valid_bits_ = queue_families.at(graphics_family_).timestampValidBits;
            if (timestamp_valid_bits_ == 0) {
                throw std::runtime_error(
                    "The graphics queue does not support traversal timestamp diagnostics");
            }
            auto query_info = make_vulkan_structure<VkQueryPoolCreateInfo>(
                VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO);
            query_info.queryType = VK_QUERY_TYPE_TIMESTAMP;
            query_info.queryCount = 2;
            require_success(vk_.create_query_pool(
                                device_, &query_info, nullptr, &frame_timestamp_queries_),
                            "Creating traversal timestamp queries");
        }
        auto semaphore_create_info = make_vulkan_structure<VkSemaphoreCreateInfo>(
            VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO);
        require_success(vk_.create_semaphore(
                            device_, &semaphore_create_info, nullptr, &image_available_),
                        "Creating the image-available semaphore");
        create_render_finished_semaphores();

        auto fence_create_info = make_vulkan_structure<VkFenceCreateInfo>(
            VK_STRUCTURE_TYPE_FENCE_CREATE_INFO);
        fence_create_info.flags = VK_FENCE_CREATE_SIGNALED_BIT;
        require_success(vk_.create_fence(device_, &fence_create_info, nullptr, &frame_finished_),
                        "Creating the frame fence");
    }

    void create_render_finished_semaphores()
    {
        auto create_info = make_vulkan_structure<VkSemaphoreCreateInfo>(
            VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO);
        render_finished_.reserve(swapchain_images_.size());
        for (std::size_t index = 0; index < swapchain_images_.size(); ++index) {
            VkSemaphore semaphore{};
            require_success(vk_.create_semaphore(device_, &create_info, nullptr, &semaphore),
                            "Creating a render-finished semaphore");
            render_finished_.push_back(semaphore);
        }
    }

    [[nodiscard]] jord::LogicalBounds logical_bounds_in_metres(jord::PageKey key) const
    {
        const jord::VoxelBounds bounds = jord::page_bounds(key);
        const double scale = coordinates_.voxel_edge_length();
        return {
            .minimum = {static_cast<double>(bounds.minimum.x) * scale,
                        static_cast<double>(bounds.minimum.y) * scale,
                        static_cast<double>(bounds.minimum.z) * scale},
            .maximum = {static_cast<double>(bounds.maximum.x) * scale,
                        static_cast<double>(bounds.maximum.y) * scale,
                        static_cast<double>(bounds.maximum.z) * scale},
        };
    }

    [[nodiscard]] std::array<double, 2> generated_surface_height_range() const
    {
        const jord::TerrainHeightEnvelope envelope = jord::terrain_height_envelope_voxels();
        const double voxel_edge = coordinates_.voxel_edge_length();
        if (world_.terrain_generation() == jord::TerrainGeneration::procedural) {
            return {
                static_cast<double>(envelope.minimum) * voxel_edge,
                static_cast<double>(envelope.maximum) * voxel_edge,
            };
        }
        return {0.0, 0.0};
    }

    [[nodiscard]] double maximum_render_height() const
    {
        double maximum_height = generated_surface_height_range()[1];
        const double voxel_edge = coordinates_.voxel_edge_length();
        for (const auto& [position, voxel] : world_.edits()) {
            if (voxel == jord::Voxel::solid) {
                maximum_height = std::max(
                    maximum_height,
                    (static_cast<double>(position.y) + 1.0) * voxel_edge);
            }
        }
        return maximum_height;
    }

    [[nodiscard]] std::vector<jord::PageKey> select_visible_roots() const
    {
        const auto& camera_position = camera_.position();
        const jord::HorizontalAnchor anchor{
            .x = camera_position[0],
            .z = camera_position[2],
        };
        const double camera_height = camera_position[1];
        const auto [minimum_height, maximum_height] = generated_surface_height_range();
        const double culling_maximum_height = maximum_render_height();
        const double visible_radius = coordinates_.visible_surface_radius(
            camera_height, culling_maximum_height);
        const std::size_t page_capacity = residency_->pool_byte_budget() / gpu_page_bytes;
        const std::size_t root_budget = std::max<std::size_t>(
            1,
            std::min({std::size_t{64},
                      page_capacity / 4,
                      maximum_page_jobs_per_frame_}));

        std::uint32_t root_lod = 0;
        while (root_lod < jord::maximum_lod) {
            const double page_width = std::exp2(static_cast<double>(root_lod));
            const double pages_across = std::ceil(2.0 * visible_radius / page_width) + 3.0;
            const double vertical_pages = std::ceil(
                (maximum_height - minimum_height) / page_width) + 2.0;
            if (pages_across * pages_across * vertical_pages
                <= static_cast<double>(root_budget)) {
                break;
            }
            ++root_lod;
        }
        const double page_width = std::exp2(static_cast<double>(root_lod));
        const double selection_radius = std::max(visible_radius, page_width * 0.5);
        const auto page_axis = [page_width](double position) {
            return static_cast<std::int64_t>(std::floor(position / page_width));
        };
        const std::int64_t minimum_x = page_axis(anchor.x - selection_radius - page_width);
        const std::int64_t maximum_x = page_axis(anchor.x + selection_radius + page_width);
        const std::int64_t minimum_z = page_axis(anchor.z - selection_radius - page_width);
        const std::int64_t maximum_z = page_axis(anchor.z + selection_radius + page_width);
        const std::int64_t minimum_y = page_axis(minimum_height);
        const std::int64_t maximum_y = page_axis(maximum_height);

        std::vector<jord::PageKey> roots;
        for (std::int64_t z = minimum_z; z <= maximum_z; ++z) {
            for (std::int64_t x = minimum_x; x <= maximum_x; ++x) {
                for (std::int64_t y = minimum_y; y <= maximum_y; ++y) {
                    const jord::PageKey key{.lod = root_lod, .x = x, .y = y, .z = z};
                    const jord::LogicalBounds bounds = logical_bounds_in_metres(key);
                    const double angular_margin = std::sqrt(2.0) * page_width
                        / coordinates_.planet_radius();
                    if (coordinates_.might_be_visible(
                            anchor, camera_height, bounds, angular_margin)) {
                        roots.push_back(key);
                    }
                }
            }
        }
        for (const auto& [position, voxel] : world_.edits()) {
            static_cast<void>(voxel);
            const jord::PageKey key{
                .lod = root_lod,
                .x = page_axis(static_cast<double>(position.x)
                               * coordinates_.voxel_edge_length()),
                .y = page_axis(static_cast<double>(position.y)
                               * coordinates_.voxel_edge_length()),
                .z = page_axis(static_cast<double>(position.z)
                               * coordinates_.voxel_edge_length()),
            };
            const jord::LogicalBounds bounds = logical_bounds_in_metres(key);
            const double angular_margin = std::sqrt(2.0) * page_width
                / coordinates_.planet_radius();
            if (coordinates_.might_be_visible(
                    anchor, camera_height, bounds, angular_margin)) {
                roots.push_back(key);
            }
        }
        if (roots.empty()) {
            roots.push_back({
                .lod = root_lod,
                .x = page_axis(anchor.x),
                .y = page_axis((minimum_height + maximum_height) * 0.5),
                .z = page_axis(anchor.z),
            });
        }
        std::ranges::sort(roots);
        const auto unique_end = std::ranges::unique(roots).begin();
        roots.erase(unique_end, roots.end());
        return roots;
    }

    [[nodiscard]] static jord::ParentLink parent_link_for(jord::PageKey child)
    {
        const auto floor_divide_by_two = [](std::int64_t value) {
            return value / 2 - static_cast<std::int64_t>(value % 2 < 0);
        };
        const jord::PageKey parent{
            .lod = child.lod + 1,
            .x = floor_divide_by_two(child.x),
            .y = floor_divide_by_two(child.y),
            .z = floor_divide_by_two(child.z),
        };
        const std::uint8_t ordinal = static_cast<std::uint8_t>(
            (child.x - parent.x * 2)
            | ((child.y - parent.y * 2) << 1)
            | ((child.z - parent.z * 2) << 2));
        return {.parent = parent, .child_ordinal = ordinal};
    }

    [[nodiscard]] jord::ResidentPageDescription page_description(
        jord::PageKey key,
        jord::ParentLink parent = {})
    {
        const jord::WorldGenerator generator(world_);
        const std::uint64_t revision = generator.revision_for(jord::page_bounds(key));
        jord::ResidentPageDescription description{
            .key = key,
            .revision = revision,
            .child_revisions = {},
            .parent = parent,
        };
        if (key.lod > 0) {
            const auto children = jord::child_page_keys(key);
            for (std::size_t ordinal = 0; ordinal < children.size(); ++ordinal) {
                description.child_revisions[ordinal] = generator.revision_for(
                    jord::page_bounds(children[ordinal]));
            }
        }
        return description;
    }

    void read_refinement_requests()
    {
        auto* request_masks = static_cast<std::uint32_t*>(mapped_refinement_requests_);
        for (std::size_t parent_index = 0;
             parent_index < gpu_page_keys_.size();
             ++parent_index) {
            const std::uint32_t request_mask = request_masks[parent_index];
            request_masks[parent_index] = 0U;
            const jord::PageKey parent = gpu_page_keys_[parent_index];
            if ((request_mask & (1U << 31U)) != 0U) {
                residency_->touch(parent);
            }
            if (parent.lod == 0) {
                continue;
            }
            const auto children = jord::child_page_keys(parent);
            for (std::size_t ordinal = 0; ordinal < children.size(); ++ordinal) {
                if ((request_mask & (1U << ordinal)) != 0U) {
                    residency_->touch(children[ordinal]);
                    residency_->submit_request(children[ordinal]);
                }
            }
        }
    }

    [[nodiscard]] PendingPageBuild make_page_build(
        jord::PageKey key,
        std::vector<GpuSparseEdit>& edit_records)
    {
        PendingPageBuild build{.key = key, .job = {}};
        build.job.child_slots_0_to_3.fill(invalid_gpu_page);
        build.job.child_slots_4_to_7.fill(invalid_gpu_page);
        const auto output_slot = residency_->physical_slot(key);
        if (!output_slot.has_value()) {
            throw std::logic_error("A GPU page build has no physical allocation");
        }

        const jord::VoxelBounds bounds = jord::page_bounds(key);
        const auto origin_x = split_words(bounds.minimum.x);
        const auto origin_y = split_words(bounds.minimum.y);
        const auto origin_z = split_words(bounds.minimum.z);
        const auto revision = split_unsigned_words(world_.revision());
        build.job.dispatch = {
            build_mode_generate,
            static_cast<std::uint32_t>(*output_slot),
            key.lod,
            world_.terrain_generation() == jord::TerrainGeneration::procedural
                ? generator_procedural
                : generator_empty,
        };
        build.job.origin_xz = {origin_x[0], origin_x[1], origin_z[0], origin_z[1]};
        build.job.origin_y_revision = {
            origin_y[0], origin_y[1], revision[0], revision[1]};
        build.job.edits[0] = static_cast<std::uint32_t>(edit_records.size());
        build.job.edits[2] = world_.world_seed();
        build.job.metrics[0] = static_cast<float>(
            static_cast<double>(jord::cell_edge_voxels(key.lod))
            * coordinates_.voxel_edge_length());
        build.job.metrics[1] = jord::terrain_lod_omitted_error_metres(key.lod);

        if (key.lod > 0) {
            const auto children = jord::child_page_keys(key);
            bool all_children_resident = true;
            for (std::size_t ordinal = 0; ordinal < children.size(); ++ordinal) {
                const auto slot = residency_->physical_slot(children[ordinal]);
                if (!slot.has_value()) {
                    all_children_resident = false;
                    break;
                }
                if (ordinal < 4) {
                    build.job.child_slots_0_to_3[ordinal] =
                        static_cast<std::uint32_t>(*slot);
                } else {
                    build.job.child_slots_4_to_7[ordinal - 4] =
                        static_cast<std::uint32_t>(*slot);
                }
            }
            if (all_children_resident) {
                build.job.dispatch[0] = build_mode_reduce;
                build.job.metrics[0] = static_cast<float>(
                    static_cast<double>(jord::cell_edge_voxels(key.lod - 1))
                    * coordinates_.voxel_edge_length());
                return build;
            }
            build.job.child_slots_0_to_3.fill(invalid_gpu_page);
            build.job.child_slots_4_to_7.fill(invalid_gpu_page);
        }

        for (const auto& [position, voxel] : world_.edits()) {
            if (!coordinate_affects_page(position, bounds)) {
                continue;
            }
            if (edit_records.size() >= maximum_sparse_edit_records) {
                throw std::runtime_error("The sparse voxel-edit queue is full");
            }
            const auto x = split_words(position.x);
            const auto y = split_words(position.y);
            const auto z = split_words(position.z);
            edit_records.push_back({
                .x_y = {x[0], x[1], y[0], y[1]},
                .z_value = {z[0], z[1], static_cast<std::uint32_t>(voxel), 0U},
            });
        }
        build.job.edits[1] = static_cast<std::uint32_t>(edit_records.size())
            - build.job.edits[0];
        return build;
    }

    [[nodiscard]] std::vector<PendingPageBuild> prepare_page_builds()
    {
        const auto& camera_position = camera_.position();
        const double voxels_per_metre = 1.0 / coordinates_.voxel_edge_length();
        ++frame_index_;
        residency_->begin_frame({
            .voxel_x = camera_position[0] * voxels_per_metre,
            .voxel_z = camera_position[2] * voxels_per_metre,
        });
        read_refinement_requests();

        const std::vector<jord::PageKey> selected_roots = select_visible_roots();
        std::vector<jord::PageKey> missing_roots;
        std::vector<jord::ResidentPageDescription> root_descriptions;
        root_descriptions.reserve(selected_roots.size());
        for (jord::PageKey key : selected_roots) {
            residency_->touch(key);
            root_descriptions.push_back(page_description(key));
            if (!residency_->contains(key)) {
                missing_roots.push_back(key);
            }
        }
        if (!residency_->publish(root_descriptions)) {
            throw std::runtime_error("The bounded page pool cannot retain the visible root pages");
        }
        visible_roots_ = selected_roots;

        const std::size_t request_budget = maximum_page_jobs_per_frame_ > missing_roots.size()
            ? (maximum_page_jobs_per_frame_ - missing_roots.size()) / 2U
            : 0U;
        const auto generation_requests = residency_->take_generation_jobs(request_budget);
        std::vector<jord::ResidentPageDescription> requested_descriptions;
        requested_descriptions.reserve(generation_requests.size());
        for (jord::PageKey key : generation_requests) {
            if (residency_->contains(key)) {
                continue;
            }
            const jord::ParentLink parent = parent_link_for(key);
            if (!parent.parent.has_value() || !residency_->contains(*parent.parent)) {
                continue;
            }
            requested_descriptions.push_back(page_description(key, parent));
        }
        const std::vector<jord::PageKey> requested_keys =
            residency_->admit(requested_descriptions);

        std::vector<PendingPageBuild> builds;
        builds.reserve(missing_roots.size() + requested_keys.size());
        std::vector<GpuSparseEdit> edit_records;
        for (jord::PageKey key : missing_roots) {
            builds.push_back(make_page_build(key, edit_records));
        }
        for (jord::PageKey key : requested_keys) {
            builds.push_back(make_page_build(key, edit_records));
        }

        std::set<jord::PageKey> rebuilt_parents;
        for (jord::PageKey child : requested_keys) {
            const jord::ParentLink parent = parent_link_for(child);
            if (!parent.parent.has_value() || !residency_->contains(*parent.parent)
                || rebuilt_parents.contains(*parent.parent)) {
                continue;
            }
            bool all_children_resident = true;
            for (jord::PageKey sibling : jord::child_page_keys(*parent.parent)) {
                all_children_resident &= residency_->contains(sibling);
            }
            if (all_children_resident && builds.size() < maximum_page_jobs_per_frame_) {
                PendingPageBuild parent_build = make_page_build(*parent.parent, edit_records);
                if (parent_build.job.dispatch[0] == build_mode_reduce) {
                    builds.push_back(parent_build);
                    rebuilt_parents.insert(*parent.parent);
                }
            }
        }

        std::ranges::stable_sort(builds, [](const PendingPageBuild& left,
                                            const PendingPageBuild& right) {
            if (left.job.dispatch[0] != right.job.dispatch[0]) {
                return left.job.dispatch[0] < right.job.dispatch[0];
            }
            return left.key.lod < right.key.lod;
        });
        auto* gpu_jobs = static_cast<GpuGenerationJob*>(mapped_generation_jobs_);
        for (std::size_t index = 0; index < builds.size(); ++index) {
            gpu_jobs[index] = builds[index].job;
        }
        auto* gpu_edits = reinterpret_cast<GpuSparseEdit*>(
            gpu_jobs + maximum_generation_job_records);
        std::ranges::copy(edit_records, gpu_edits);
        return builds;
    }

    void update_gpu_page_table()
    {
        std::vector<jord::PageTableEntry> table = residency_->page_table();
        std::ranges::stable_sort(table, [&](const jord::PageTableEntry& left,
                                            const jord::PageTableEntry& right) {
            const bool left_root = std::ranges::find(visible_roots_, left.key)
                != visible_roots_.end();
            const bool right_root = std::ranges::find(visible_roots_, right.key)
                != visible_roots_.end();
            return left_root && !right_root;
        });
        std::map<jord::PageKey, std::uint32_t> indices;
        gpu_page_keys_.clear();
        gpu_page_keys_.reserve(table.size());
        for (std::uint32_t index = 0; index < table.size(); ++index) {
            indices.emplace(table[index].key, index);
            gpu_page_keys_.push_back(table[index].key);
        }

        auto* destination = static_cast<GpuPageEntry*>(mapped_page_table_);
        const auto& camera_position = camera_.position();
        const jord::HorizontalAnchor anchor{
            .x = camera_position[0],
            .z = camera_position[2],
        };
        for (std::size_t index = 0; index < table.size(); ++index) {
            const jord::PageTableEntry& source = table[index];
            GpuPageEntry entry{};
            entry.child_indices_0_to_3.fill(invalid_gpu_page);
            entry.child_indices_4_to_7.fill(invalid_gpu_page);
            const jord::LogicalBounds logical_bounds = logical_bounds_in_metres(source.key);
            const jord::OrientedBrick brick = coordinates_.orient_brick(anchor, logical_bounds);
            entry.centre_and_curvature_error = {
                static_cast<float>(brick.frame.centre.x),
                static_cast<float>(brick.frame.centre.y),
                static_cast<float>(brick.frame.centre.z),
                static_cast<float>(brick.curvature_error),
            };
            entry.x_axis_and_half_extent = {
                static_cast<float>(brick.frame.x_axis.x),
                static_cast<float>(brick.frame.x_axis.y),
                static_cast<float>(brick.frame.x_axis.z),
                static_cast<float>(brick.half_extent.x),
            };
            entry.y_axis_and_half_extent = {
                static_cast<float>(brick.frame.y_axis.x),
                static_cast<float>(brick.frame.y_axis.y),
                static_cast<float>(brick.frame.y_axis.z),
                static_cast<float>(brick.half_extent.y),
            };
            entry.z_axis_and_half_extent = {
                static_cast<float>(brick.frame.z_axis.x),
                static_cast<float>(brick.frame.z_axis.y),
                static_cast<float>(brick.frame.z_axis.z),
                static_cast<float>(brick.half_extent.z),
            };

            const jord::VoxelBounds voxel_bounds = jord::page_bounds(source.key);
            const jord::TerrainHeightEnvelope envelope = jord::terrain_height_envelope_voxels();
            const auto guaranteed_solid_y = static_cast<std::int64_t>(
                std::floor(envelope.minimum - 0.5F));
            const auto possible_solid_y = static_cast<std::int64_t>(
                std::floor(envelope.maximum - 0.5F));
            const bool has_edits = std::ranges::any_of(
                world_.edits(),
                [&](const auto& edit) {
                    return coordinate_affects_page(edit.first, voxel_bounds);
                });
            const bool every_uniform = world_.terrain_generation()
                    == jord::TerrainGeneration::procedural
                && voxel_bounds.maximum.y - 1 <= guaranteed_solid_y
                && !has_edits;
            const bool every_empty = (world_.terrain_generation()
                                           == jord::TerrainGeneration::empty
                                       || voxel_bounds.minimum.y > possible_solid_y)
                && !has_edits;
            const float cell_edge_metres = static_cast<float>(
                static_cast<double>(jord::cell_edge_voxels(source.key.lod))
                * coordinates_.voxel_edge_length());
            const float maximum_error = source.key.lod == 0 || every_empty || every_uniform
                ? 0.0F
                : jord::terrain_lod_omitted_error_metres(source.key.lod)
                    + cell_edge_metres * static_cast<float>(std::sqrt(3.0));
            entry.metrics = {maximum_error,
                             jord::terrain_lod_omitted_error_metres(source.key.lod),
                             jord::terrain_lod_surface_uncertainty_metres(source.key.lod),
                             0.0F};
            entry.logical_bounds = {
                static_cast<float>(logical_bounds.minimum.x - anchor.x),
                static_cast<float>(logical_bounds.minimum.z - anchor.z),
                static_cast<float>(logical_bounds.maximum.x - logical_bounds.minimum.x),
                static_cast<float>(logical_bounds.maximum.y),
            };
            std::uint32_t flags = 0;
            if (std::ranges::find(visible_roots_, source.key) != visible_roots_.end()) {
                flags |= gpu_page_flag_root;
            }
            if (every_empty) {
                flags |= gpu_page_flag_empty;
            }
            if (every_uniform) {
                flags |= gpu_page_flag_uniform;
            }
            if (has_edits) {
                flags |= gpu_page_flag_unbounded_error;
            }
            if (world_.terrain_generation() == jord::TerrainGeneration::procedural) {
                flags |= gpu_page_flag_procedural_heightfield;
            }
            entry.data = {
                static_cast<std::uint32_t>(source.physical_slot),
                source.key.lod,
                flags,
                static_cast<std::uint32_t>(source.revision),
            };
            if (source.key.lod > 0) {
                const auto children = jord::child_page_keys(source.key);
                for (std::size_t ordinal = 0; ordinal < children.size(); ++ordinal) {
                    if (!source.child_slots[ordinal].has_value()) {
                        continue;
                    }
                    const auto child_index = indices.find(children[ordinal]);
                    if (child_index == indices.end()) {
                        continue;
                    }
                    if (ordinal < 4) {
                        entry.child_indices_0_to_3[ordinal] = child_index->second;
                    } else {
                        entry.child_indices_4_to_7[ordinal - 4] = child_index->second;
                    }
                }
            }
            destination[index] = entry;
        }
    }

    void record_page_builds(std::span<const PendingPageBuild> builds)
    {
        VkMemoryBarrier host_barrier{};
        host_barrier.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
        host_barrier.srcAccessMask = VK_ACCESS_HOST_WRITE_BIT;
        host_barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
        vk_.cmd_pipeline_barrier(command_buffer_,
                                 VK_PIPELINE_STAGE_HOST_BIT,
                                 VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT
                                     | VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                                 0,
                                 1,
                                 &host_barrier,
                                 0,
                                 nullptr,
                                 0,
                                 nullptr);
        if (builds.empty()) {
            return;
        }

        vk_.cmd_bind_pipeline(command_buffer_, VK_PIPELINE_BIND_POINT_COMPUTE, compute_pipeline_);
        vk_.cmd_bind_descriptor_sets(command_buffer_,
                                     VK_PIPELINE_BIND_POINT_COMPUTE,
                                     compute_pipeline_layout_,
                                     0,
                                     1,
                                     &page_descriptor_set_,
                                     0,
                                     nullptr);
        std::size_t first_job = 0;
        while (first_job < builds.size()) {
            std::size_t stage_end = first_job + 1;
            while (stage_end < builds.size()
                   && builds[stage_end].job.dispatch[0]
                       == builds[first_job].job.dispatch[0]
                   && (builds[first_job].job.dispatch[0] == build_mode_generate
                       || builds[stage_end].key.lod == builds[first_job].key.lod)) {
                ++stage_end;
            }
            const GpuBatchParameters batch{
                .batch = {static_cast<std::uint32_t>(first_job),
                          static_cast<std::uint32_t>(physical_page_capacity_),
                          0U,
                          0U},
            };
            vk_.cmd_push_constants(command_buffer_,
                                   compute_pipeline_layout_,
                                   VK_SHADER_STAGE_COMPUTE_BIT,
                                   0,
                                   sizeof(batch),
                                   &batch);
            vk_.cmd_dispatch(command_buffer_,
                             2,
                             2,
                             static_cast<std::uint32_t>(stage_end - first_job));
            first_job = stage_end;
            if (first_job == builds.size()) {
                break;
            }
            VkMemoryBarrier page_barrier{};
            page_barrier.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
            page_barrier.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
            page_barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
            vk_.cmd_pipeline_barrier(command_buffer_,
                                     VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                                     VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                                     0,
                                     1,
                                     &page_barrier,
                                     0,
                                     nullptr,
                                     0,
                                     nullptr);
        }

        VkMemoryBarrier render_barrier{};
        render_barrier.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
        render_barrier.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
        render_barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
        vk_.cmd_pipeline_barrier(command_buffer_,
                                 VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                                 VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                                 0,
                                 1,
                                 &render_barrier,
                                 0,
                                 nullptr,
                                 0,
                                 nullptr);
    }

    void record_command_buffer(std::uint32_t image_index,
                               std::span<const PendingPageBuild> page_builds)
    {
        require_success(vk_.reset_command_buffer(command_buffer_, 0),
                        "Resetting the command buffer");

        auto begin_info = make_vulkan_structure<VkCommandBufferBeginInfo>(
            VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO);
        require_success(vk_.begin_command_buffer(command_buffer_, &begin_info),
                        "Beginning the command buffer");
        if (traversal_diagnostics_enabled_) {
            vk_.cmd_reset_query_pool(command_buffer_, frame_timestamp_queries_, 0, 2);
            vk_.cmd_write_timestamp(command_buffer_,
                                    VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                                    frame_timestamp_queries_,
                                    0);
        }

        record_page_builds(page_builds);

        VkClearValue clear_value{};
        clear_value.color.float32[3] = 1.0F;
        auto render_pass_info = make_vulkan_structure<VkRenderPassBeginInfo>(
            VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO);
        render_pass_info.renderPass = render_pass_;
        render_pass_info.framebuffer = render_target_.framebuffer;
        render_pass_info.renderArea.extent = render_target_.extent;
        render_pass_info.clearValueCount = 1;
        render_pass_info.pClearValues = &clear_value;

        vk_.cmd_begin_render_pass(command_buffer_, &render_pass_info, VK_SUBPASS_CONTENTS_INLINE);
        vk_.cmd_bind_pipeline(command_buffer_, VK_PIPELINE_BIND_POINT_GRAPHICS, graphics_pipeline_);
        vk_.cmd_bind_descriptor_sets(command_buffer_,
                                     VK_PIPELINE_BIND_POINT_GRAPHICS,
                                     pipeline_layout_,
                                     0,
                                     1,
                                     &page_descriptor_set_,
                                     0,
                                     nullptr);

        VkViewport viewport{};
        viewport.width = static_cast<float>(render_target_.extent.width);
        viewport.height = static_cast<float>(render_target_.extent.height);
        viewport.maxDepth = 1.0F;
        vk_.cmd_set_viewport(command_buffer_, 0, 1, &viewport);

        VkRect2D scissor{{0, 0}, render_target_.extent};
        vk_.cmd_set_scissor(command_buffer_, 0, 1, &scissor);

        const auto& camera_position = camera_.position();
        const std::uint32_t root_count = static_cast<std::uint32_t>(std::ranges::count_if(
            residency_->page_table(),
            [&](const jord::PageTableEntry& entry) {
                return std::ranges::find(visible_roots_, entry.key) != visible_roots_.end();
            }));
        const RenderParameters render_parameters{
            .camera_position = {
                0.0F, static_cast<float>(camera_position[1]), 0.0F, 0.0F},
            .camera_yaw_radians = camera_.yaw_radians(),
            .camera_pitch_radians = camera_.pitch_radians(),
            .aspect_ratio = static_cast<float>(render_target_.extent.width)
                / static_cast<float>(render_target_.extent.height),
            .vertical_fov_degrees = camera_.vertical_fov_degrees(),
            .framebuffer_height = static_cast<float>(render_target_.extent.height),
            .maximum_projected_error_pixels = static_cast<float>(
                jord::lod_maximum_projected_error_pixels),
            .render_mode = render_mode_,
            .page_count = static_cast<std::uint32_t>(gpu_page_keys_.size()),
            .root_count = root_count,
            .frame_index = static_cast<std::uint32_t>(frame_index_),
            .page_capacity = static_cast<std::uint32_t>(physical_page_capacity_),
            .planet_radius = static_cast<float>(coordinates_.planet_radius()),
            .diagnostics_enabled = static_cast<std::uint32_t>(
                traversal_diagnostics_enabled_),
        };
        vk_.cmd_push_constants(command_buffer_,
                               pipeline_layout_,
                               VK_SHADER_STAGE_FRAGMENT_BIT,
                               0,
                               sizeof(render_parameters),
                               &render_parameters);
        vk_.cmd_draw(command_buffer_, 3, 1, 0, 0);
        vk_.cmd_end_render_pass(command_buffer_);

        VkImageMemoryBarrier output_barrier{};
        output_barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER;
        output_barrier.srcAccessMask = 0;
        output_barrier.dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        output_barrier.oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
        output_barrier.newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        output_barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        output_barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        output_barrier.image = swapchain_images_[image_index];
        output_barrier.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        output_barrier.subresourceRange.levelCount = 1;
        output_barrier.subresourceRange.layerCount = 1;
        vk_.cmd_pipeline_barrier(command_buffer_,
                                 VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                                 VK_PIPELINE_STAGE_TRANSFER_BIT,
                                 0,
                                 0,
                                 nullptr,
                                 0,
                                 nullptr,
                                 1,
                                 &output_barrier);

        VkImageBlit blit{};
        blit.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        blit.srcSubresource.layerCount = 1;
        blit.srcOffsets[1] = {
            static_cast<std::int32_t>(render_target_.extent.width),
            static_cast<std::int32_t>(render_target_.extent.height),
            1,
        };
        blit.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        blit.dstSubresource.layerCount = 1;
        blit.dstOffsets[1] = {
            static_cast<std::int32_t>(swapchain_extent_.width),
            static_cast<std::int32_t>(swapchain_extent_.height),
            1,
        };
        vk_.cmd_blit_image(command_buffer_,
                           render_target_.image,
                           VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                           swapchain_images_[image_index],
                           VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                           1,
                           &blit,
                           VK_FILTER_LINEAR);

        output_barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        output_barrier.dstAccessMask = 0;
        output_barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        output_barrier.newLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
        vk_.cmd_pipeline_barrier(command_buffer_,
                                 VK_PIPELINE_STAGE_TRANSFER_BIT,
                                 VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                                 0,
                                 0,
                                 nullptr,
                                 0,
                                 nullptr,
                                 1,
                                 &output_barrier);
        if (traversal_diagnostics_enabled_) {
            vk_.cmd_write_timestamp(command_buffer_,
                                    VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                                    frame_timestamp_queries_,
                                    1);
        }

        require_success(vk_.end_command_buffer(command_buffer_), "Recording the command buffer");
    }

    [[nodiscard]] bool wait_for_previous_frame()
    {
        for (;;) {
            const VkResult result = vk_.wait_for_fences(
                device_, 1, &frame_finished_, VK_TRUE, event_dispatch_interval_ns);
            if (result == VK_SUCCESS) {
                return true;
            }
            if (result != VK_TIMEOUT) {
                require_success(result, "Waiting for the previous frame");
            }
            if (stop_rendering_.load(std::memory_order_relaxed)) {
                return false;
            }
        }
    }

    [[nodiscard]] VkResult wait_for_device_idle_responsively()
    {
        if (window_ == nullptr || glfw_initialised_ == false) {
            return vk_.device_wait_idle(device_);
        }

        std::atomic_bool complete = false;
        VkResult result = VK_SUCCESS;
        std::jthread waiter([this, &complete, &result] {
            result = vk_.device_wait_idle(device_);
            complete.store(true, std::memory_order_release);
            glfwPostEmptyEvent();
        });
        while (!complete.load(std::memory_order_acquire)) {
            glfwWaitEventsTimeout(event_dispatch_interval_seconds);
        }
        return result;
    }

    [[nodiscard]] std::pair<std::size_t, std::size_t> audit_surface_pages(
        std::int64_t radius) const
    {
        if (world_.terrain_generation() != jord::TerrainGeneration::procedural) {
            return {};
        }
        const auto floor_divide = [](std::int64_t numerator, std::int64_t denominator) {
            const std::int64_t quotient = numerator / denominator;
            return quotient - static_cast<std::int64_t>(numerator % denominator < 0);
        };
        const double voxels_per_metre = 1.0 / coordinates_.voxel_edge_length();
        const std::int64_t camera_voxel_x = static_cast<std::int64_t>(
            std::floor(camera_.position()[0] * voxels_per_metre));
        const std::int64_t camera_voxel_z = static_cast<std::int64_t>(
            std::floor(camera_.position()[2] * voxels_per_metre));
        const std::int64_t camera_page_x = floor_divide(
            camera_voxel_x, jord::render_brick_edge);
        const std::int64_t camera_page_z = floor_divide(
            camera_voxel_z, jord::render_brick_edge);
        std::size_t resident = 0;
        std::size_t total = 0;
        for (std::int64_t z = -radius; z < radius; ++z) {
            for (std::int64_t x = -radius; x < radius; ++x) {
                const std::int64_t page_x = camera_page_x + x;
                const std::int64_t page_z = camera_page_z + z;
                const std::int64_t sample_x = page_x * jord::render_brick_edge
                    + jord::render_brick_edge / 2;
                const std::int64_t sample_z = page_z * jord::render_brick_edge
                    + jord::render_brick_edge / 2;
                const float height = jord::terrain_height_voxels(
                    jord::split_coordinate(sample_x),
                    jord::split_coordinate(sample_z),
                    world_.world_seed());
                const std::int64_t surface_y = static_cast<std::int64_t>(
                    std::floor(height - 0.5F));
                const jord::PageKey surface_page{
                    .lod = 0,
                    .x = page_x,
                    .y = floor_divide(surface_y, jord::render_brick_edge),
                    .z = page_z,
                };
                resident += static_cast<std::size_t>(residency_->contains(surface_page));
                ++total;
            }
        }
        return {resident, total};
    }

    void report_traversal_diagnostics(bool force)
    {
        if (!traversal_diagnostics_enabled_ || !submitted_diagnostic_frame_
            || (!force && frame_index_ % 60U != 0U)) {
            return;
        }
        std::array<std::uint64_t, 2> timestamps{};
        require_success(vk_.get_query_pool_results(device_,
                                                   frame_timestamp_queries_,
                                                   0,
                                                   2,
                                                   sizeof(timestamps),
                                                   timestamps.data(),
                                                   sizeof(std::uint64_t),
                                                   VK_QUERY_RESULT_64_BIT),
                        "Reading traversal timestamp queries");
        std::uint64_t timestamp_delta = timestamps[1] - timestamps[0];
        if (timestamp_valid_bits_ < 64) {
            timestamp_delta &= (std::uint64_t{1} << timestamp_valid_bits_) - 1U;
        }
        const double gpu_frame_ms = static_cast<double>(timestamp_delta)
            * static_cast<double>(physical_device_properties_.limits.timestampPeriod)
            / 1'000'000.0;
        const auto counters = *static_cast<const GpuTraversalDiagnostics*>(
            mapped_traversal_diagnostics_);
        const auto audit_8 = audit_surface_pages(8);
        const auto audit_16 = audit_surface_pages(16);
        const float maximum_projected_error = std::bit_cast<float>(
            counters.maximum_projected_error_bits);
        std::cerr << "Jord traversal: frame " << frame_index_
                  << ", sampled rays " << counters.traced_rays
                  << ", page intersections " << counters.page_intersections
                  << ", DDA steps " << counters.dda_cell_steps
                  << ", descents " << counters.hierarchy_descents
                  << ", parent fallbacks " << counters.parent_fallbacks
                  << ", refinement requests " << counters.refinement_requests
                  << ", frontier overflows " << counters.frontier_overflows
                  << ", feedback overflow 0"
                  << ", generated pages " << previous_generated_page_count_
                  << ", resident pages " << residency_->resident_count()
                  << ", finest reached LOD " << counters.finest_reached_lod
                  << ", exact incomplete pixels " << counters.exact_incomplete_pixels
                  << ", projected error violations "
                  << counters.projected_error_violations
                  << ", sampled maximum projected error "
                  << maximum_projected_error << " px"
                  << ", GPU frame " << gpu_frame_ms << " ms"
                  << ", surface radius 8 " << audit_8.first << '/' << audit_8.second
                  << ", surface radius 16 " << audit_16.first << '/' << audit_16.second
                  << ", pixel sample stride 8\n";
    }

    void reset_traversal_diagnostics()
    {
        *static_cast<GpuTraversalDiagnostics*>(mapped_traversal_diagnostics_) = {
            .finest_reached_lod = jord::maximum_lod,
        };
    }

    [[nodiscard]] bool draw_frame()
    {
        if (!wait_for_previous_frame()) {
            return false;
        }
        report_traversal_diagnostics(false);
        if (traversal_diagnostics_enabled_) {
            reset_traversal_diagnostics();
        }

        std::uint32_t image_index = 0;
        VkResult acquire_result = vk_.acquire_next_image(
            device_,
            swapchain_,
            event_dispatch_interval_ns,
            image_available_,
            VK_NULL_HANDLE,
            &image_index);
        if (acquire_result == VK_TIMEOUT || acquire_result == VK_NOT_READY) {
            return !stop_rendering_.load(std::memory_order_relaxed);
        }
        if (acquire_result == VK_ERROR_OUT_OF_DATE_KHR) {
            recreate_swapchain();
            return !stop_rendering_.load(std::memory_order_relaxed);
        }
        if (acquire_result != VK_SUCCESS && acquire_result != VK_SUBOPTIMAL_KHR) {
            require_success(acquire_result, "Acquiring a swapchain image");
        }

        const std::vector<PendingPageBuild> page_builds = prepare_page_builds();
        previous_generated_page_count_ = page_builds.size();
        update_gpu_page_table();
        if (render_mode_ != 0 && frame_index_ % 120U == 0) {
            std::uint32_t finest_lod = jord::maximum_lod;
            for (const jord::PageKey& key : gpu_page_keys_) {
                finest_lod = std::min(finest_lod, key.lod);
            }
            std::cerr << "Jord debug: " << residency_->resident_count()
                      << " resident pages, " << page_builds.size()
                      << " builds, finest LOD " << finest_lod << '\n';
        }
        require_success(vk_.reset_fences(device_, 1, &frame_finished_),
                        "Resetting the frame fence");
        record_command_buffer(image_index, page_builds);

        constexpr VkPipelineStageFlags wait_stage = VK_PIPELINE_STAGE_TRANSFER_BIT;
        auto submit_info = make_vulkan_structure<VkSubmitInfo>(VK_STRUCTURE_TYPE_SUBMIT_INFO);
        submit_info.waitSemaphoreCount = 1;
        submit_info.pWaitSemaphores = &image_available_;
        submit_info.pWaitDstStageMask = &wait_stage;
        submit_info.commandBufferCount = 1;
        submit_info.pCommandBuffers = &command_buffer_;
        submit_info.signalSemaphoreCount = 1;
        submit_info.pSignalSemaphores = &render_finished_[image_index];
        require_success(vk_.queue_submit(graphics_queue_, 1, &submit_info, frame_finished_),
                        "Submitting the frame");
        submitted_diagnostic_frame_ = traversal_diagnostics_enabled_;

        auto present_info = make_vulkan_structure<VkPresentInfoKHR>(
            VK_STRUCTURE_TYPE_PRESENT_INFO_KHR);
        present_info.waitSemaphoreCount = 1;
        present_info.pWaitSemaphores = &render_finished_[image_index];
        present_info.swapchainCount = 1;
        present_info.pSwapchains = &swapchain_;
        present_info.pImageIndices = &image_index;
        VkResult present_result = vk_.queue_present(present_queue_, &present_info);

        if (present_result == VK_ERROR_OUT_OF_DATE_KHR
            || present_result == VK_SUBOPTIMAL_KHR
            || acquire_result == VK_SUBOPTIMAL_KHR
            || framebuffer_state_.snapshot().generation != configured_framebuffer_generation_) {
            recreate_swapchain();
        } else {
            require_success(present_result, "Presenting the frame");
        }
        return !stop_rendering_.load(std::memory_order_relaxed);
    }

    void recreate_swapchain()
    {
        FramebufferState::Snapshot framebuffer = framebuffer_state_.snapshot();
        while ((framebuffer.width == 0 || framebuffer.height == 0)
               && !stop_rendering_.load(std::memory_order_relaxed)) {
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
            framebuffer = framebuffer_state_.snapshot();
        }
        if (stop_rendering_.load(std::memory_order_relaxed)) {
            return;
        }

        require_success(vk_.device_wait_idle(device_), "Waiting to rebuild the swapchain");
        clean_up_swapchain();
        create_swapchain_resources();
        create_render_finished_semaphores();
    }

    void clean_up_swapchain()
    {
        for (VkSemaphore semaphore : render_finished_) {
            vk_.destroy_semaphore(device_, semaphore, nullptr);
        }
        render_finished_.clear();

        if (render_target_.framebuffer != VK_NULL_HANDLE) {
            vk_.destroy_framebuffer(device_, render_target_.framebuffer, nullptr);
            render_target_.framebuffer = VK_NULL_HANDLE;
        }

        if (graphics_pipeline_ != VK_NULL_HANDLE) {
            vk_.destroy_pipeline(device_, graphics_pipeline_, nullptr);
            graphics_pipeline_ = VK_NULL_HANDLE;
        }
        if (pipeline_layout_ != VK_NULL_HANDLE) {
            vk_.destroy_pipeline_layout(device_, pipeline_layout_, nullptr);
            pipeline_layout_ = VK_NULL_HANDLE;
        }
        if (render_pass_ != VK_NULL_HANDLE) {
            vk_.destroy_render_pass(device_, render_pass_, nullptr);
            render_pass_ = VK_NULL_HANDLE;
        }

        if (render_target_.view != VK_NULL_HANDLE) {
            vk_.destroy_image_view(device_, render_target_.view, nullptr);
            render_target_.view = VK_NULL_HANDLE;
        }
        if (render_target_.image != VK_NULL_HANDLE) {
            vk_.destroy_image(device_, render_target_.image, nullptr);
            render_target_.image = VK_NULL_HANDLE;
        }
        if (render_target_.memory != VK_NULL_HANDLE) {
            vk_.free_memory(device_, render_target_.memory, nullptr);
            render_target_.memory = VK_NULL_HANDLE;
        }
        render_target_.extent = {};
        swapchain_images_.clear();

        if (swapchain_ != VK_NULL_HANDLE) {
            vk_.destroy_swapchain(device_, swapchain_, nullptr);
            swapchain_ = VK_NULL_HANDLE;
        }
    }

    void clean_up()
    {
        if (device_ != VK_NULL_HANDLE && vk_.device_wait_idle != nullptr) {
            static_cast<void>(wait_for_device_idle_responsively());
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_swapchain != nullptr) {
            clean_up_swapchain();
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_semaphore != nullptr) {
            if (image_available_ != VK_NULL_HANDLE) {
                vk_.destroy_semaphore(device_, image_available_, nullptr);
            }
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_fence != nullptr
            && frame_finished_ != VK_NULL_HANDLE) {
            vk_.destroy_fence(device_, frame_finished_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_query_pool != nullptr
            && frame_timestamp_queries_ != VK_NULL_HANDLE) {
            vk_.destroy_query_pool(device_, frame_timestamp_queries_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_command_pool != nullptr
            && command_pool_ != VK_NULL_HANDLE) {
            vk_.destroy_command_pool(device_, command_pool_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_pipeline != nullptr
            && compute_pipeline_ != VK_NULL_HANDLE) {
            vk_.destroy_pipeline(device_, compute_pipeline_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_pipeline_layout != nullptr
            && compute_pipeline_layout_ != VK_NULL_HANDLE) {
            vk_.destroy_pipeline_layout(device_, compute_pipeline_layout_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_descriptor_pool != nullptr
            && page_descriptor_pool_ != VK_NULL_HANDLE) {
            vk_.destroy_descriptor_pool(device_, page_descriptor_pool_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_descriptor_set_layout != nullptr
            && page_descriptor_set_layout_ != VK_NULL_HANDLE) {
            vk_.destroy_descriptor_set_layout(device_, page_descriptor_set_layout_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.unmap_memory != nullptr) {
            if (mapped_page_table_ != nullptr) {
                vk_.unmap_memory(device_, page_table_memory_);
            }
            if (mapped_refinement_requests_ != nullptr) {
                vk_.unmap_memory(device_, refinement_request_memory_);
            }
            if (mapped_generation_jobs_ != nullptr) {
                vk_.unmap_memory(device_, generation_job_memory_);
            }
            if (mapped_traversal_diagnostics_ != nullptr) {
                vk_.unmap_memory(device_, traversal_diagnostics_memory_);
            }
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_buffer != nullptr) {
            for (VkBuffer buffer : {page_pool_buffer_,
                                    page_table_buffer_,
                                    refinement_request_buffer_,
                                    generation_job_buffer_,
                                    traversal_diagnostics_buffer_}) {
                if (buffer != VK_NULL_HANDLE) {
                    vk_.destroy_buffer(device_, buffer, nullptr);
                }
            }
        }
        if (device_ != VK_NULL_HANDLE && vk_.free_memory != nullptr) {
            for (VkDeviceMemory memory : {page_pool_memory_,
                                          page_table_memory_,
                                          refinement_request_memory_,
                                          generation_job_memory_,
                                          traversal_diagnostics_memory_}) {
                if (memory != VK_NULL_HANDLE) {
                    vk_.free_memory(device_, memory, nullptr);
                }
            }
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_device != nullptr) {
            vk_.destroy_device(device_, nullptr);
        }
        if (instance_ != VK_NULL_HANDLE && surface_ != VK_NULL_HANDLE
            && vk_.destroy_surface != nullptr) {
            vk_.destroy_surface(instance_, surface_, nullptr);
        }
        if (instance_ != VK_NULL_HANDLE && vk_.destroy_instance != nullptr) {
            vk_.destroy_instance(instance_, nullptr);
        }
        if (window_ != nullptr) {
            glfwDestroyWindow(window_);
        }
        if (glfw_initialised_) {
            glfwTerminate();
        }
    }
};

} // namespace

int jord::run_application()
{
    try {
        Application application;
        application.run();
    } catch (const std::exception& error) {
        std::cerr << "Jord: " << error.what() << '\n';
        return 1;
    }
    return 0;
}
