#define VK_NO_PROTOTYPES
#define GLFW_INCLUDE_VULKAN
#include <GLFW/glfw3.h>

#include "renderer.hpp"
#include "world.hpp"

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <limits>
#include <numbers>
#include <optional>
#include <set>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

namespace {

constexpr std::uint32_t vertex_shader_code[] =
#include "scene.vert.inc"
;

constexpr std::uint32_t fragment_shader_code[] =
#include "scene.frag.inc"
;

struct RenderParameters {
    std::array<float, 4> camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    std::array<std::int32_t, 4> volume_origin_and_edge;
};

static_assert(offsetof(RenderParameters, volume_origin_and_edge) == 32);
static_assert(sizeof(RenderParameters) == 48);

struct CameraMovement {
    float rightward;
    float upward;
    float forward;
    bool sprinting;
};

class Camera {
public:
    void update(CameraMovement movement, float elapsed_seconds)
    {
        const float movement_length = std::sqrt(
            movement.rightward * movement.rightward
            + movement.upward * movement.upward
            + movement.forward * movement.forward);
        if (movement_length > 0.0F) {
            const float speed = movement.sprinting ? sprint_speed : movement_speed;
            const float distance_scale = speed * elapsed_seconds / movement_length;
            const float yaw_sine = std::sin(yaw_radians_);
            const float yaw_cosine = std::cos(yaw_radians_);
            position_[0] += (movement.rightward * yaw_cosine
                             + movement.forward * yaw_sine) * distance_scale;
            position_[1] -= movement.upward * distance_scale;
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

    [[nodiscard]] const std::array<float, 3>& position() const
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

    std::array<float, 3> position_{2.0F, 2.0F, -4.0F};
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
    ~Application()
    {
        clean_up();
    }

    void run()
    {
        initialise_window();
        initialise_vulkan();
        previous_frame_time_ = std::chrono::steady_clock::now();

        while (glfwWindowShouldClose(window_) == GLFW_FALSE) {
            glfwPollEvents();
            update_camera();
            draw_frame();
        }

        require_success(vk_.device_wait_idle(device_), "Waiting for the Vulkan device");
    }

private:
    static constexpr int initial_width = 1280;
    static constexpr int initial_height = 720;
    static constexpr jord::ChunkPosition rendered_chunk_position{0, -1, 0};

    GLFWwindow* window_{};
    bool glfw_initialised_{};
    bool framebuffer_resized_{};
    bool mouse_captured_{};
    double previous_mouse_x_{};
    double previous_mouse_y_{};
    Camera camera_;
    std::chrono::steady_clock::time_point previous_frame_time_{};
    jord::World world_;

    VulkanFunctions vk_;
    VkInstance instance_{};
    VkSurfaceKHR surface_{};
    VkPhysicalDevice physical_device_{};
    VkDevice device_{};
    std::uint32_t graphics_family_{};
    std::uint32_t present_family_{};
    VkQueue graphics_queue_{};
    VkQueue present_queue_{};

    VkSwapchainKHR swapchain_{};
    VkFormat swapchain_format_{};
    VkExtent2D swapchain_extent_{};
    std::vector<VkImage> swapchain_images_;
    std::vector<VkImageView> swapchain_image_views_;
    VkRenderPass render_pass_{};
    VkPipelineLayout pipeline_layout_{};
    VkPipeline graphics_pipeline_{};
    std::vector<VkFramebuffer> framebuffers_;

    VkBuffer voxel_buffer_{};
    VkDeviceMemory voxel_buffer_memory_{};
    VkDescriptorSetLayout voxel_descriptor_set_layout_{};
    VkDescriptorPool voxel_descriptor_pool_{};
    VkDescriptorSet voxel_descriptor_set_{};

    VkCommandPool command_pool_{};
    VkCommandBuffer command_buffer_{};
    VkSemaphore image_available_{};
    std::vector<VkSemaphore> render_finished_;
    VkFence frame_finished_{};

    static void glfw_error_callback(int, const char* description)
    {
        std::cerr << "GLFW: " << description << '\n';
    }

    static void framebuffer_size_callback(GLFWwindow* window, int, int)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        application->framebuffer_resized_ = true;
    }

    static void key_callback(GLFWwindow* window, int key, int, int action, int)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        if (key == GLFW_KEY_ESCAPE && action == GLFW_PRESS) {
            application->set_mouse_capture(!application->mouse_captured_);
        }
    }

    static void cursor_position_callback(GLFWwindow* window, double x, double y)
    {
        auto* application = static_cast<Application*>(glfwGetWindowUserPointer(window));
        if (!application->mouse_captured_) {
            return;
        }

        application->camera_.look(
            static_cast<float>(x - application->previous_mouse_x_),
            static_cast<float>(application->previous_mouse_y_ - y));
        application->previous_mouse_x_ = x;
        application->previous_mouse_y_ = y;
    }

    void set_mouse_capture(bool captured)
    {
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

    [[nodiscard]] bool key_is_down(int key) const
    {
        return glfwGetKey(window_, key) == GLFW_PRESS;
    }

    void update_camera()
    {
        const auto now = std::chrono::steady_clock::now();
        const float elapsed_seconds = std::min(
            std::chrono::duration<float>(now - previous_frame_time_).count(), 0.1F);
        previous_frame_time_ = now;

        const CameraMovement movement{
            .rightward = static_cast<float>(key_is_down(GLFW_KEY_D))
                - static_cast<float>(key_is_down(GLFW_KEY_A)),
            .upward = static_cast<float>(key_is_down(GLFW_KEY_SPACE))
                - static_cast<float>(key_is_down(GLFW_KEY_LEFT_SHIFT)
                                     || key_is_down(GLFW_KEY_RIGHT_SHIFT)),
            .forward = static_cast<float>(key_is_down(GLFW_KEY_W))
                - static_cast<float>(key_is_down(GLFW_KEY_S)),
            .sprinting = key_is_down(GLFW_KEY_R),
        };
        camera_.update(movement, elapsed_seconds);
    }

    void initialise_window()
    {
        glfwSetErrorCallback(glfw_error_callback);
        glfwInitHint(GLFW_WAYLAND_LIBDECOR, GLFW_WAYLAND_DISABLE_LIBDECOR);
        if (glfwInit() != GLFW_TRUE) {
            throw std::runtime_error("Failed to initialise GLFW");
        }
        glfw_initialised_ = true;

        if (glfwVulkanSupported() != GLFW_TRUE) {
            throw std::runtime_error("GLFW could not find a Vulkan loader and driver");
        }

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
        set_mouse_capture(true);
    }

    void initialise_vulkan()
    {
        create_instance();
        load_instance_functions();
        create_surface();
        select_physical_device();
        create_logical_device();
        create_command_resources();
        create_voxel_resources();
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
            if ((properties[index].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0) {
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

            SwapchainSupport swapchain_support = query_swapchain_support(candidate);
            if (swapchain_support.formats.empty() || swapchain_support.present_modes.empty()) {
                continue;
            }

            VkPhysicalDeviceProperties properties{};
            vk_.get_physical_device_properties(candidate, &properties);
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
                "No Vulkan device supports drawing and presentation");
        }

        graphics_family_ = *best_families.graphics;
        present_family_ = *best_families.present;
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

    [[nodiscard]] VkExtent2D choose_extent(const VkSurfaceCapabilitiesKHR& capabilities) const
    {
        if (capabilities.currentExtent.width != std::numeric_limits<std::uint32_t>::max()) {
            return capabilities.currentExtent;
        }

        int width = 0;
        int height = 0;
        glfwGetFramebufferSize(window_, &width, &height);
        return {
            std::clamp(static_cast<std::uint32_t>(width),
                       capabilities.minImageExtent.width,
                       capabilities.maxImageExtent.width),
            std::clamp(static_cast<std::uint32_t>(height),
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

    [[nodiscard]] static VkPresentModeKHR choose_present_mode(
        const std::vector<VkPresentModeKHR>& present_modes)
    {
        constexpr std::array preferred_modes{
            VK_PRESENT_MODE_MAILBOX_KHR,
            VK_PRESENT_MODE_FIFO_RELAXED_KHR,
            VK_PRESENT_MODE_FIFO_KHR,
        };
        for (VkPresentModeKHR preferred : preferred_modes) {
            if (std::ranges::find(present_modes, preferred) != present_modes.end()) {
                return preferred;
            }
        }
        return VK_PRESENT_MODE_FIFO_KHR;
    }

    void create_swapchain_resources()
    {
        create_swapchain();
        create_image_views();
        create_render_pass();
        create_graphics_pipeline();
        create_framebuffers();
    }

    void create_swapchain()
    {
        SwapchainSupport support = query_swapchain_support(physical_device_);
        VkSurfaceFormatKHR surface_format = choose_surface_format(support.formats);
        swapchain_extent_ = choose_extent(support.capabilities);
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
        create_info.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;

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
        create_info.presentMode = choose_present_mode(support.present_modes);
        create_info.clipped = VK_TRUE;

        require_success(vk_.create_swapchain(device_, &create_info, nullptr, &swapchain_),
                        "Creating the swapchain");

        require_success(vk_.get_swapchain_images(device_, swapchain_, &image_count, nullptr),
                        "Counting swapchain images");
        swapchain_images_.resize(image_count);
        require_success(vk_.get_swapchain_images(
                            device_, swapchain_, &image_count, swapchain_images_.data()),
                        "Enumerating swapchain images");
    }

    void create_image_views()
    {
        swapchain_image_views_.reserve(swapchain_images_.size());
        for (VkImage image : swapchain_images_) {
            auto create_info = make_vulkan_structure<VkImageViewCreateInfo>(
                VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO);
            create_info.image = image;
            create_info.viewType = VK_IMAGE_VIEW_TYPE_2D;
            create_info.format = swapchain_format_;
            create_info.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
            create_info.subresourceRange.levelCount = 1;
            create_info.subresourceRange.layerCount = 1;

            VkImageView image_view{};
            require_success(vk_.create_image_view(device_, &create_info, nullptr, &image_view),
                            "Creating a swapchain image view");
            swapchain_image_views_.push_back(image_view);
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

    void create_voxel_resources()
    {
        VkDescriptorSetLayoutBinding binding{};
        binding.binding = 0;
        binding.descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        binding.descriptorCount = 1;
        binding.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;

        auto layout_info = make_vulkan_structure<VkDescriptorSetLayoutCreateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO);
        layout_info.bindingCount = 1;
        layout_info.pBindings = &binding;
        require_success(vk_.create_descriptor_set_layout(
                            device_, &layout_info, nullptr, &voxel_descriptor_set_layout_),
                        "Creating the voxel descriptor-set layout");

        constexpr VkDeviceSize buffer_size =
            jord::chunk_voxel_count * sizeof(std::uint32_t);
        auto buffer_info = make_vulkan_structure<VkBufferCreateInfo>(
            VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO);
        buffer_info.size = buffer_size;
        buffer_info.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
        buffer_info.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
        require_success(vk_.create_buffer(device_, &buffer_info, nullptr, &voxel_buffer_),
                        "Creating the voxel buffer");

        VkMemoryRequirements memory_requirements{};
        vk_.get_buffer_memory_requirements(device_, voxel_buffer_, &memory_requirements);
        auto allocation_info = make_vulkan_structure<VkMemoryAllocateInfo>(
            VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO);
        allocation_info.allocationSize = memory_requirements.size;
        allocation_info.memoryTypeIndex = find_memory_type(
            memory_requirements.memoryTypeBits,
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
        require_success(vk_.allocate_memory(
                            device_, &allocation_info, nullptr, &voxel_buffer_memory_),
                        "Allocating voxel-buffer memory");
        require_success(vk_.bind_buffer_memory(device_, voxel_buffer_, voxel_buffer_memory_, 0),
                        "Binding voxel-buffer memory");

        const jord::Chunk* chunk = world_.chunk_at(rendered_chunk_position);
        if (chunk == nullptr) {
            throw std::runtime_error("The rendered voxel chunk is missing");
        }

        void* mapped_memory = nullptr;
        require_success(vk_.map_memory(
                            device_, voxel_buffer_memory_, 0, buffer_size, 0, &mapped_memory),
                        "Mapping voxel-buffer memory");
        auto* destination = static_cast<std::uint32_t*>(mapped_memory);
        std::ranges::transform(chunk->voxels(), destination, [](jord::Voxel voxel) {
            return static_cast<std::uint32_t>(voxel);
        });
        vk_.unmap_memory(device_, voxel_buffer_memory_);

        VkDescriptorPoolSize pool_size{};
        pool_size.type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        pool_size.descriptorCount = 1;
        auto pool_info = make_vulkan_structure<VkDescriptorPoolCreateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO);
        pool_info.maxSets = 1;
        pool_info.poolSizeCount = 1;
        pool_info.pPoolSizes = &pool_size;
        require_success(vk_.create_descriptor_pool(
                            device_, &pool_info, nullptr, &voxel_descriptor_pool_),
                        "Creating the voxel descriptor pool");

        auto descriptor_info = make_vulkan_structure<VkDescriptorSetAllocateInfo>(
            VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO);
        descriptor_info.descriptorPool = voxel_descriptor_pool_;
        descriptor_info.descriptorSetCount = 1;
        descriptor_info.pSetLayouts = &voxel_descriptor_set_layout_;
        require_success(vk_.allocate_descriptor_sets(
                            device_, &descriptor_info, &voxel_descriptor_set_),
                        "Allocating the voxel descriptor set");

        VkDescriptorBufferInfo voxel_buffer_info{};
        voxel_buffer_info.buffer = voxel_buffer_;
        voxel_buffer_info.range = buffer_size;
        auto write = make_vulkan_structure<VkWriteDescriptorSet>(
            VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET);
        write.dstSet = voxel_descriptor_set_;
        write.dstBinding = 0;
        write.descriptorCount = 1;
        write.descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        write.pBufferInfo = &voxel_buffer_info;
        vk_.update_descriptor_sets(device_, 1, &write, 0, nullptr);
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
        colour_attachment.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;

        VkAttachmentReference colour_reference{};
        colour_reference.attachment = 0;
        colour_reference.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;

        VkSubpassDescription subpass{};
        subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
        subpass.colorAttachmentCount = 1;
        subpass.pColorAttachments = &colour_reference;

        VkSubpassDependency dependency{};
        dependency.srcSubpass = VK_SUBPASS_EXTERNAL;
        dependency.dstSubpass = 0;
        dependency.srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
        dependency.dstStageMask = dependency.srcStageMask;
        dependency.dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;

        auto create_info = make_vulkan_structure<VkRenderPassCreateInfo>(
            VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO);
        create_info.attachmentCount = 1;
        create_info.pAttachments = &colour_attachment;
        create_info.subpassCount = 1;
        create_info.pSubpasses = &subpass;
        create_info.dependencyCount = 1;
        create_info.pDependencies = &dependency;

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
        layout_create_info.pSetLayouts = &voxel_descriptor_set_layout_;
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

    void create_framebuffers()
    {
        framebuffers_.reserve(swapchain_image_views_.size());
        for (VkImageView image_view : swapchain_image_views_) {
            auto create_info = make_vulkan_structure<VkFramebufferCreateInfo>(
                VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO);
            create_info.renderPass = render_pass_;
            create_info.attachmentCount = 1;
            create_info.pAttachments = &image_view;
            create_info.width = swapchain_extent_.width;
            create_info.height = swapchain_extent_.height;
            create_info.layers = 1;

            VkFramebuffer framebuffer{};
            require_success(vk_.create_framebuffer(device_, &create_info, nullptr, &framebuffer),
                            "Creating a framebuffer");
            framebuffers_.push_back(framebuffer);
        }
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

    void record_command_buffer(std::uint32_t image_index)
    {
        require_success(vk_.reset_command_buffer(command_buffer_, 0),
                        "Resetting the command buffer");

        auto begin_info = make_vulkan_structure<VkCommandBufferBeginInfo>(
            VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO);
        require_success(vk_.begin_command_buffer(command_buffer_, &begin_info),
                        "Beginning the command buffer");

        VkClearValue clear_value{};
        clear_value.color.float32[3] = 1.0F;
        auto render_pass_info = make_vulkan_structure<VkRenderPassBeginInfo>(
            VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO);
        render_pass_info.renderPass = render_pass_;
        render_pass_info.framebuffer = framebuffers_[image_index];
        render_pass_info.renderArea.extent = swapchain_extent_;
        render_pass_info.clearValueCount = 1;
        render_pass_info.pClearValues = &clear_value;

        vk_.cmd_begin_render_pass(command_buffer_, &render_pass_info, VK_SUBPASS_CONTENTS_INLINE);
        vk_.cmd_bind_pipeline(command_buffer_, VK_PIPELINE_BIND_POINT_GRAPHICS, graphics_pipeline_);
        vk_.cmd_bind_descriptor_sets(command_buffer_,
                                     VK_PIPELINE_BIND_POINT_GRAPHICS,
                                     pipeline_layout_,
                                     0,
                                     1,
                                     &voxel_descriptor_set_,
                                     0,
                                     nullptr);

        VkViewport viewport{};
        viewport.width = static_cast<float>(swapchain_extent_.width);
        viewport.height = static_cast<float>(swapchain_extent_.height);
        viewport.maxDepth = 1.0F;
        vk_.cmd_set_viewport(command_buffer_, 0, 1, &viewport);

        VkRect2D scissor{{0, 0}, swapchain_extent_};
        vk_.cmd_set_scissor(command_buffer_, 0, 1, &scissor);

        const auto& camera_position = camera_.position();
        const RenderParameters render_parameters{
            .camera_position = {
                camera_position[0], camera_position[1], camera_position[2], 0.0F},
            .camera_yaw_radians = camera_.yaw_radians(),
            .camera_pitch_radians = camera_.pitch_radians(),
            .aspect_ratio = static_cast<float>(swapchain_extent_.width)
                / static_cast<float>(swapchain_extent_.height),
            .vertical_fov_degrees = camera_.vertical_fov_degrees(),
            .volume_origin_and_edge = {
                rendered_chunk_position.x * jord::chunk_edge_voxels,
                rendered_chunk_position.y * jord::chunk_edge_voxels,
                rendered_chunk_position.z * jord::chunk_edge_voxels,
                jord::chunk_edge_voxels,
            },
        };
        vk_.cmd_push_constants(command_buffer_,
                               pipeline_layout_,
                               VK_SHADER_STAGE_FRAGMENT_BIT,
                               0,
                               sizeof(render_parameters),
                               &render_parameters);
        vk_.cmd_draw(command_buffer_, 3, 1, 0, 0);
        vk_.cmd_end_render_pass(command_buffer_);

        require_success(vk_.end_command_buffer(command_buffer_), "Recording the command buffer");
    }

    void draw_frame()
    {
        require_success(vk_.wait_for_fences(
                            device_, 1, &frame_finished_, VK_TRUE, UINT64_MAX),
                        "Waiting for the previous frame");

        std::uint32_t image_index = 0;
        VkResult acquire_result = vk_.acquire_next_image(
            device_, swapchain_, UINT64_MAX, image_available_, VK_NULL_HANDLE, &image_index);
        if (acquire_result == VK_ERROR_OUT_OF_DATE_KHR) {
            recreate_swapchain();
            return;
        }
        if (acquire_result != VK_SUCCESS && acquire_result != VK_SUBOPTIMAL_KHR) {
            require_success(acquire_result, "Acquiring a swapchain image");
        }

        require_success(vk_.reset_fences(device_, 1, &frame_finished_),
                        "Resetting the frame fence");
        record_command_buffer(image_index);

        constexpr VkPipelineStageFlags wait_stage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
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
            || framebuffer_resized_) {
            recreate_swapchain();
        } else {
            require_success(present_result, "Presenting the frame");
        }
    }

    void recreate_swapchain()
    {
        int width = 0;
        int height = 0;
        glfwGetFramebufferSize(window_, &width, &height);
        while ((width == 0 || height == 0)
               && glfwWindowShouldClose(window_) == GLFW_FALSE) {
            glfwWaitEvents();
            glfwGetFramebufferSize(window_, &width, &height);
        }
        if (glfwWindowShouldClose(window_) == GLFW_TRUE) {
            return;
        }

        framebuffer_resized_ = false;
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

        for (VkFramebuffer framebuffer : framebuffers_) {
            vk_.destroy_framebuffer(device_, framebuffer, nullptr);
        }
        framebuffers_.clear();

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

        for (VkImageView image_view : swapchain_image_views_) {
            vk_.destroy_image_view(device_, image_view, nullptr);
        }
        swapchain_image_views_.clear();
        swapchain_images_.clear();

        if (swapchain_ != VK_NULL_HANDLE) {
            vk_.destroy_swapchain(device_, swapchain_, nullptr);
            swapchain_ = VK_NULL_HANDLE;
        }
    }

    void clean_up()
    {
        if (device_ != VK_NULL_HANDLE && vk_.device_wait_idle != nullptr) {
            vk_.device_wait_idle(device_);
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
        if (device_ != VK_NULL_HANDLE && vk_.destroy_command_pool != nullptr
            && command_pool_ != VK_NULL_HANDLE) {
            vk_.destroy_command_pool(device_, command_pool_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_descriptor_pool != nullptr
            && voxel_descriptor_pool_ != VK_NULL_HANDLE) {
            vk_.destroy_descriptor_pool(device_, voxel_descriptor_pool_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_descriptor_set_layout != nullptr
            && voxel_descriptor_set_layout_ != VK_NULL_HANDLE) {
            vk_.destroy_descriptor_set_layout(device_, voxel_descriptor_set_layout_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.destroy_buffer != nullptr
            && voxel_buffer_ != VK_NULL_HANDLE) {
            vk_.destroy_buffer(device_, voxel_buffer_, nullptr);
        }
        if (device_ != VK_NULL_HANDLE && vk_.free_memory != nullptr
            && voxel_buffer_memory_ != VK_NULL_HANDLE) {
            vk_.free_memory(device_, voxel_buffer_memory_, nullptr);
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
