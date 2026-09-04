#include "terrain.hpp"

#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <limits>
#include <stdexcept>

namespace jord {
namespace {

struct NoiseAxis {
    SplitCoordinate lattice;
    float fraction;
};

std::uint32_t avalanche(std::uint32_t value)
{
    value ^= value >> 16U;
    value *= 0x7feb352dU;
    value ^= value >> 15U;
    value *= 0x846ca68bU;
    value ^= value >> 16U;
    return value;
}

std::uint32_t lattice_hash(SplitCoordinate x,
                           SplitCoordinate z,
                           std::uint32_t seed)
{
    std::uint32_t hash = avalanche(seed ^ 0x9e3779b9U ^ x.low);
    hash = avalanche(hash ^ x.high ^ 0x85ebca6bU);
    hash = avalanche(hash ^ z.low ^ 0xc2b2ae35U);
    return avalanche(hash ^ z.high ^ 0x27d4eb2fU);
}

float gradient_dot(std::uint32_t hash, float x, float z)
{
    constexpr float diagonal = 0.7071067811865475244F;
    switch (hash & 7U) {
    case 0:
        return x;
    case 1:
        return -x;
    case 2:
        return z;
    case 3:
        return -z;
    case 4:
        return diagonal * (x + z);
    case 5:
        return diagonal * (x - z);
    case 6:
        return diagonal * (-x + z);
    case 7:
        return diagonal * (-x - z);
    }
    return 0.0F;
}

float quintic(float value)
{
    return value * value * value
        * (value * (value * 6.0F - 15.0F) + 10.0F);
}

NoiseAxis noise_axis(SplitCoordinate coordinate,
                     float displacement,
                     std::uint32_t wavelength_shift)
{
    if (wavelength_shift == 0 || wavelength_shift >= 32) {
        throw std::logic_error("Terrain noise wavelengths must fit one 32-bit word");
    }
    const std::uint32_t wavelength = 1U << wavelength_shift;
    const std::uint32_t mask = wavelength - 1U;
    float position = (static_cast<float>(coordinate.low & mask) + 0.5F + displacement)
        / static_cast<float>(wavelength);
    const auto lattice_adjustment = static_cast<std::int32_t>(std::floor(position));
    position -= static_cast<float>(lattice_adjustment);
    return {
        .lattice = add_split_coordinate(
            floor_shift_split_coordinate(coordinate, wavelength_shift),
            lattice_adjustment),
        .fraction = position,
    };
}

float noise2(SplitCoordinate x,
             SplitCoordinate z,
             float displacement_x,
             float displacement_z,
             std::uint32_t wavelength_shift,
             std::uint32_t seed)
{
    const NoiseAxis x_axis = noise_axis(x, displacement_x, wavelength_shift);
    const NoiseAxis z_axis = noise_axis(z, displacement_z, wavelength_shift);
    const SplitCoordinate next_x = add_split_coordinate(x_axis.lattice, 1);
    const SplitCoordinate next_z = add_split_coordinate(z_axis.lattice, 1);
    const float x_fade = quintic(x_axis.fraction);
    const float z_fade = quintic(z_axis.fraction);

    const float lower_left = gradient_dot(
        lattice_hash(x_axis.lattice, z_axis.lattice, seed),
        x_axis.fraction,
        z_axis.fraction);
    const float lower_right = gradient_dot(
        lattice_hash(next_x, z_axis.lattice, seed),
        x_axis.fraction - 1.0F,
        z_axis.fraction);
    const float upper_left = gradient_dot(
        lattice_hash(x_axis.lattice, next_z, seed),
        x_axis.fraction,
        z_axis.fraction - 1.0F);
    const float upper_right = gradient_dot(
        lattice_hash(next_x, next_z, seed),
        x_axis.fraction - 1.0F,
        z_axis.fraction - 1.0F);
    const float lower = std::lerp(lower_left, lower_right, x_fade);
    const float upper = std::lerp(upper_left, upper_right, x_fade);
    return std::clamp(std::lerp(lower, upper, z_fade) * 1.4142135623730950488F,
                      -1.0F,
                      1.0F);
}

float smoothstep(float lower, float upper, float value)
{
    const float interpolation = std::clamp((value - lower) / (upper - lower), 0.0F, 1.0F);
    return interpolation * interpolation * (3.0F - 2.0F * interpolation);
}

}

SplitCoordinate split_coordinate(std::int64_t coordinate)
{
    const std::uint64_t bits = std::bit_cast<std::uint64_t>(coordinate);
    return {
        .low = static_cast<std::uint32_t>(bits),
        .high = static_cast<std::uint32_t>(bits >> 32U),
    };
}

std::int64_t join_split_coordinate(SplitCoordinate coordinate)
{
    const std::uint64_t bits = static_cast<std::uint64_t>(coordinate.low)
        | (static_cast<std::uint64_t>(coordinate.high) << 32U);
    return std::bit_cast<std::int64_t>(bits);
}

SplitCoordinate add_split_coordinate(SplitCoordinate coordinate, std::int32_t offset)
{
    if (offset >= 0) {
        const std::uint32_t magnitude = static_cast<std::uint32_t>(offset);
        const std::uint32_t low = coordinate.low + magnitude;
        return {
            .low = low,
            .high = coordinate.high + static_cast<std::uint32_t>(low < coordinate.low),
        };
    }
    const std::uint32_t magnitude = 0U - static_cast<std::uint32_t>(offset);
    const std::uint32_t low = coordinate.low - magnitude;
    return {
        .low = low,
        .high = coordinate.high - static_cast<std::uint32_t>(coordinate.low < magnitude),
    };
}

SplitCoordinate floor_shift_split_coordinate(SplitCoordinate coordinate,
                                             std::uint32_t shift)
{
    if (shift == 0) {
        return coordinate;
    }
    if (shift >= 32) {
        throw std::logic_error("Terrain lattice shifts must be between zero and 31 bits");
    }
    const std::uint32_t sign_extension = (coordinate.high & 0x80000000U) == 0
        ? 0U
        : (~0U << (32U - shift));
    return {
        .low = (coordinate.low >> shift) | (coordinate.high << (32U - shift)),
        .high = (coordinate.high >> shift) | sign_extension,
    };
}

float terrain_height_voxels(SplitCoordinate x,
                            SplitCoordinate z,
                            std::uint32_t seed)
{
    const float warp_x = terrain_constants::warp_amplitude_voxels
        * noise2(x,
                 z,
                 0.0F,
                 0.0F,
                 terrain_constants::wavelength_128m_shift,
                 seed ^ terrain_constants::warp_seed_x);
    const float warp_z = terrain_constants::warp_amplitude_voxels
        * noise2(x,
                 z,
                 0.0F,
                 0.0F,
                 terrain_constants::wavelength_128m_shift,
                 seed ^ terrain_constants::warp_seed_z);
    const float broad = 0.70F
            * noise2(x,
                     z,
                     warp_x,
                     warp_z,
                     terrain_constants::wavelength_128m_shift,
                     seed ^ terrain_constants::broad_seed_0)
        + 0.30F
            * noise2(x,
                     z,
                     warp_x,
                     warp_z,
                     terrain_constants::wavelength_64m_shift,
                     seed ^ terrain_constants::broad_seed_1);
    float ridge = 1.0F
        - std::abs(noise2(x,
                          z,
                          warp_x,
                          warp_z,
                          terrain_constants::wavelength_32m_shift,
                          seed ^ terrain_constants::ridge_seed));
    ridge *= ridge;
    const float ridge_mask = smoothstep(-0.25F, 0.55F, broad);
    const float detail = noise2(x,
                                z,
                                warp_x,
                                warp_z,
                                terrain_constants::wavelength_8m_shift,
                                seed ^ terrain_constants::detail_seed);
    return terrain_constants::base_height_voxels
        + broad * terrain_constants::broad_amplitude_voxels
        + ridge * ridge_mask * terrain_constants::ridge_amplitude_voxels
        + detail * terrain_constants::detail_amplitude_voxels;
}

float terrain_lod_omitted_error_metres(std::uint32_t lod)
{
    constexpr float voxels_per_metre = 16.0F;
    if (lod <= terrain_constants::wavelength_8m_shift) {
        return 0.0F;
    }
    if (lod <= terrain_constants::wavelength_32m_shift) {
        return terrain_constants::detail_amplitude_voxels / voxels_per_metre;
    }
    if (lod <= terrain_constants::wavelength_64m_shift) {
        return (terrain_constants::ridge_amplitude_voxels
                + terrain_constants::detail_amplitude_voxels)
            / voxels_per_metre;
    }
    if (lod <= terrain_constants::wavelength_128m_shift) {
        return (0.30F * terrain_constants::broad_amplitude_voxels
                + terrain_constants::ridge_amplitude_voxels
                + terrain_constants::detail_amplitude_voxels)
            / voxels_per_metre;
    }
    return std::max(terrain_constants::maximum_height_voxels
                        - terrain_constants::base_height_voxels,
                    terrain_constants::base_height_voxels
                        - terrain_constants::minimum_height_voxels)
        / voxels_per_metre;
}

float terrain_lod_surface_uncertainty_metres(std::uint32_t lod)
{
    constexpr float voxels_per_metre = 16.0F;
    constexpr float height_span_metres =
        (terrain_constants::maximum_height_voxels
         - terrain_constants::minimum_height_voxels)
        / voxels_per_metre;
    constexpr float height_quantization_step = height_span_metres / 255.0F;
    const float interpolation_error = lod <= terrain_constants::wavelength_128m_shift
        ? std::min(std::ldexp(1.0F / voxels_per_metre, static_cast<int>(lod))
                       * std::sqrt(3.0F),
                   height_span_metres)
        : 0.0F;
    return terrain_lod_omitted_error_metres(lod)
        + interpolation_error
        + height_quantization_step;
}

}
