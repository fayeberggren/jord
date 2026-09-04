#include "world_coordinates.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <iostream>
#include <string_view>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

bool near(double actual, double expected, double tolerance)
{
    return std::abs(actual - expected) <= tolerance;
}

bool contains(const jord::CurvedBounds& outer, const jord::CurvedBounds& inner)
{
    return inner.minimum.x >= outer.minimum.x && inner.maximum.x <= outer.maximum.x
        && inner.minimum.y >= outer.minimum.y && inner.maximum.y <= outer.maximum.y
        && inner.minimum.z >= outer.minimum.z && inner.maximum.z <= outer.maximum.z;
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    const WorldCoordinateSystem coordinates;
    valid &= expect(near(coordinates.voxel_edge_length(), 0.0625, 0.0),
                    "One voxel must measure 1/16 metre");
    valid &= expect(near(coordinates.planet_radius(), 6'371'000.0, 0.0),
                    "The default planet radius must be Earth's mean radius");

    const HorizontalAnchor anchor{.x = 123.0, .z = -456.0};
    const Vec3d directly_above = coordinates.map(anchor, {123.0, 19.0, -456.0});
    valid &= expect(directly_above == Vec3d{0.0, 19.0, 0.0},
                    "Curvature mapping at the camera anchor must be the identity");

    constexpr double distance = 10'000.0;
    const Vec3d ten_kilometres = coordinates.map(anchor, {anchor.x + distance, 0.0, anchor.z});
    const double theta = distance / coordinates.planet_radius();
    const double expected_drop = -2.0 * coordinates.planet_radius()
        * std::pow(std::sin(theta * 0.5), 2.0);
    valid &= expect(near(ten_kilometres.x,
                         coordinates.planet_radius() * std::sin(theta),
                         1.0e-9),
                    "Curved horizontal distance must follow the reference sphere");
    valid &= expect(near(ten_kilometres.y, expected_drop, 1.0e-12),
                    "Vertical drop must use the stable half-angle expression");

    const HorizontalAnchor shifted_anchor{.x = anchor.x + 9.0e12, .z = anchor.z - 7.0e12};
    const Vec3d shifted = coordinates.map(
        shifted_anchor,
        {shifted_anchor.x + distance, 0.0, shifted_anchor.z});
    valid &= expect(near(shifted.x, ten_kilometres.x, 1.0e-3)
                        && near(shifted.y, ten_kilometres.y, 1.0e-6)
                        && near(shifted.z, ten_kilometres.z, 1.0e-3),
                    "Equal camera and world translations must preserve curved coordinates");

    const double sea_level_horizon = coordinates.horizon_angle(0.0);
    const double eye_horizon = coordinates.horizon_angle(1.7);
    const double mountain_horizon = coordinates.horizon_angle(1'000.0);
    valid &= expect(sea_level_horizon == 0.0,
                    "A sea-level point has no horizon extension of its own");
    valid &= expect(near(eye_horizon * coordinates.planet_radius(), 4'654.18, 0.1),
                    "An eye-height observer must see about 4.7 kilometres");
    valid &= expect(mountain_horizon > eye_horizon,
                    "Increasing elevation must increase the visible horizon");
    valid &= expect(near(coordinates.visible_surface_radius(-2.0, 1'000.0),
                         mountain_horizon * coordinates.planet_radius(),
                         1.0e-9),
                    "Elevated terrain must remain in range below the reference surface");

    const LogicalBounds sea_level_node{
        .minimum = {5'000.0, -10.0, -1.0},
        .maximum = {5'002.0, 0.0, 1.0},
    };
    const LogicalBounds tall_node{
        .minimum = sea_level_node.minimum,
        .maximum = {sea_level_node.maximum.x, 1'000.0, sea_level_node.maximum.z},
    };
    valid &= expect(!coordinates.might_be_visible(anchor, 1.7, sea_level_node, 0.0),
                    "Sea-level ground beyond the eye horizon must be culled");
    valid &= expect(coordinates.might_be_visible(anchor, 1.7, tall_node, 0.0),
                    "A tall node may remain visible beyond the sea-level horizon");
    valid &= expect(coordinates.might_be_visible(anchor, -2.0, sea_level_node, 0.0),
                    "Horizon culling must be disabled below the reference surface");

    const LogicalBounds parent{
        .minimum = {anchor.x + 20'000.0, -32.0, anchor.z + 15'000.0},
        .maximum = {anchor.x + 20'256.0, 224.0, anchor.z + 15'256.0},
    };
    const CurvedBounds parent_bounds = coordinates.conservative_bounds(anchor, parent);
    const Vec3d middle = (parent.minimum + parent.maximum) * 0.5;
    for (int z = 0; z < 2; ++z) {
        for (int y = 0; y < 2; ++y) {
            for (int x = 0; x < 2; ++x) {
                const LogicalBounds child{
                    .minimum = {
                        x == 0 ? parent.minimum.x : middle.x,
                        y == 0 ? parent.minimum.y : middle.y,
                        z == 0 ? parent.minimum.z : middle.z,
                    },
                    .maximum = {
                        x == 0 ? middle.x : parent.maximum.x,
                        y == 0 ? middle.y : parent.maximum.y,
                        z == 0 ? middle.z : parent.maximum.z,
                    },
                };
                valid &= expect(contains(parent_bounds,
                                         coordinates.conservative_bounds(anchor, child)),
                                "A curved parent bound must contain every curved child bound");
            }
        }
    }

    return valid ? 0 : 1;
}
