#pragma once

#include <compare>

namespace jord {

struct Vec3d {
    double x;
    double y;
    double z;

    auto operator<=>(const Vec3d&) const = default;
};

[[nodiscard]] constexpr Vec3d operator+(Vec3d left, Vec3d right)
{
    return {left.x + right.x, left.y + right.y, left.z + right.z};
}

[[nodiscard]] constexpr Vec3d operator-(Vec3d left, Vec3d right)
{
    return {left.x - right.x, left.y - right.y, left.z - right.z};
}

[[nodiscard]] constexpr Vec3d operator*(Vec3d value, double scale)
{
    return {value.x * scale, value.y * scale, value.z * scale};
}

struct HorizontalAnchor {
    double x;
    double z;
};

struct LogicalBounds {
    Vec3d minimum;
    Vec3d maximum;
};

struct CurvedBounds {
    Vec3d minimum;
    Vec3d maximum;
};

struct TangentFrame {
    Vec3d centre;
    Vec3d x_axis;
    Vec3d y_axis;
    Vec3d z_axis;
};

struct OrientedBrick {
    TangentFrame frame;
    Vec3d half_extent;
    double curvature_error;
};

class WorldCoordinateSystem {
public:
    static constexpr double default_voxel_edge_length = 1.0 / 16.0;
    static constexpr double earth_mean_radius = 6'371'000.0;

    explicit WorldCoordinateSystem(double planet_radius = earth_mean_radius);

    [[nodiscard]] constexpr double voxel_edge_length() const
    {
        return default_voxel_edge_length;
    }

    [[nodiscard]] constexpr double planet_radius() const
    {
        return planet_radius_;
    }

    [[nodiscard]] Vec3d map(HorizontalAnchor anchor, Vec3d logical_point) const;
    [[nodiscard]] TangentFrame tangent_frame(HorizontalAnchor anchor,
                                             Vec3d logical_centre) const;
    [[nodiscard]] OrientedBrick orient_brick(HorizontalAnchor anchor,
                                             LogicalBounds logical_bounds) const;
    [[nodiscard]] CurvedBounds conservative_bounds(HorizontalAnchor anchor,
                                                   LogicalBounds logical_bounds) const;
    [[nodiscard]] double horizon_angle(double elevation) const;
    [[nodiscard]] double visible_surface_radius(double observer_elevation,
                                                double surface_elevation) const;
    [[nodiscard]] bool might_be_visible(HorizontalAnchor anchor,
                                        double camera_height,
                                        LogicalBounds node_bounds,
                                        double conservative_angular_margin) const;

private:
    double planet_radius_;
};

}
