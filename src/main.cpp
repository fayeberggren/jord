#include <vulkan/vulkan_core.h>

#include <cstdint>
#include <iostream>

int main()
{
    std::uint32_t api_version = VK_API_VERSION_1_0;

    if (vkEnumerateInstanceVersion(&api_version) != VK_SUCCESS) {
        std::cerr << "Failed to query the Vulkan loader.\n";
        return 1;
    }

    std::cout << "Jord is ready for Vulkan "
              << VK_VERSION_MAJOR(api_version) << '.'
              << VK_VERSION_MINOR(api_version) << '.'
              << VK_VERSION_PATCH(api_version) << ".\n";
}
